use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use meta_deck_platform::buttons::MAX_GAMEPADS;
use meta_deck_platform::{
    Feedback, FeedbackSender, GamepadArrival, GamepadBattery, GamepadId, GamepadMotion,
    GamepadState, GamepadTouch,
};
use vigem_client::{Client, TargetId, XRequestNotification, Xbox360Wired};

use crate::ds4_report::{Ds4ReportEx, Ds4TouchSlots};
use crate::gamepad_select::{
    GamepadKind, SelectionRules, capability_warnings, select_gamepad, selection_message,
};
use crate::moonlight::{LI_MOTION_TYPE_ACCEL, LI_MOTION_TYPE_GYRO};
use crate::rumble::{LightbarFilter, RumbleFilter};
use crate::stop_signal::StopSignal;
use crate::vigem_raw::{self, BusHandle, Ds4Output};
use crate::x360_mapping::x360_gamepad;

pub const MOTION_REPORT_RATE_HZ: u16 = 100;
pub const DS4_REPEAT_INTERVAL: Duration = Duration::from_millis(100);

struct FeedbackRoute {
    sender: FeedbackSender,
    client_relative_index: u8,
    rumble: RumbleFilter,
    lightbar: LightbarFilter,
}

type SharedRoute = Arc<Mutex<FeedbackRoute>>;

fn new_route(sender: FeedbackSender, client_relative_index: u8) -> SharedRoute {
    Arc::new(Mutex::new(FeedbackRoute {
        sender,
        client_relative_index,
        rumble: RumbleFilter::default(),
        lightbar: LightbarFilter::default(),
    }))
}

fn lock_route(route: &Mutex<FeedbackRoute>) -> MutexGuard<'_, FeedbackRoute> {
    route
        .lock()
        .expect("feedback route mutex is never poisoned by its own code")
}

struct X360Pad {
    target: Option<Xbox360Wired<Arc<Client>>>,
    notifier: Option<JoinHandle<()>>,
    route: SharedRoute,
}

impl Drop for X360Pad {
    fn drop(&mut self) {
        if let Some(mut target) = self.target.take()
            && let Err(error) = target.unplug()
        {
            tracing::warn!("Couldn't detach gamepad from ViGEm [{}]", error);
        }
        if let Some(handle) = self.notifier.take() {
            let _ = handle.join();
        }
    }
}

struct Ds4Shared {
    report: Ds4ReportEx,
    touch_slots: Ds4TouchSlots,
    last_report_at: Instant,
    repeating: bool,
}

struct Ds4Pad {
    client: Arc<Client>,
    serial_no: u32,
    shared: Arc<Mutex<Ds4Shared>>,
    stop: Arc<StopSignal>,
    repeater: Option<JoinHandle<()>>,
    notifier: Option<JoinHandle<()>>,
    route: SharedRoute,
}

fn lock_shared(shared: &Mutex<Ds4Shared>) -> MutexGuard<'_, Ds4Shared> {
    shared
        .lock()
        .expect("ds4 state mutex is never poisoned by its own code")
}

impl Drop for Ds4Pad {
    fn drop(&mut self) {
        self.stop.raise();
        if let Some(handle) = self.repeater.take() {
            let _ = handle.join();
        }
        if let Err(error) = vigem_raw::unplug(BusHandle::of(&self.client), self.serial_no) {
            tracing::warn!("Couldn't detach gamepad from ViGEm [{}]", error);
        }
        if let Some(handle) = self.notifier.take() {
            let _ = handle.join();
        }
    }
}

enum Pad {
    X360(X360Pad),
    Ds4(Ds4Pad),
}

fn slot_index(global_index: i32) -> Option<usize> {
    usize::try_from(global_index)
        .ok()
        .filter(|index| *index < MAX_GAMEPADS)
}

fn spawn_rumble_thread(notification: XRequestNotification, route: SharedRoute) -> JoinHandle<()> {
    notification.spawn_thread(move |_, data| {
        tracing::debug!(
            "largeMotor: {} smallMotor: {}",
            data.large_motor,
            data.small_motor
        );
        let mut route = lock_route(&route);
        let id = u16::from(route.client_relative_index);
        if let Some((low_freq, high_freq)) = route.rumble.filter(data.large_motor, data.small_motor)
        {
            let _ = route.sender.send(Feedback::Rumble {
                id,
                low_freq,
                high_freq,
            });
        }
    })
}

fn request_motion_events(feedback: &FeedbackSender, client_relative_index: u8) {
    for motion_type in [LI_MOTION_TYPE_ACCEL, LI_MOTION_TYPE_GYRO] {
        let _ = feedback.send(Feedback::SetMotionEventState {
            id: u16::from(client_relative_index),
            motion_type,
            report_rate: MOTION_REPORT_RATE_HZ,
        });
    }
}

fn forward_ds4_output(output: Ds4Output, route: &mut FeedbackRoute) {
    tracing::debug!(
        "largeMotor: {} smallMotor: {} LED: {:#04x} {:#04x} {:#04x}",
        output.large_motor,
        output.small_motor,
        output.red,
        output.green,
        output.blue
    );
    let id = u16::from(route.client_relative_index);
    if let Some((low_freq, high_freq)) = route.rumble.filter(output.large_motor, output.small_motor)
    {
        let _ = route.sender.send(Feedback::Rumble {
            id,
            low_freq,
            high_freq,
        });
    }
    if let Some((r, g, b)) = route.lightbar.filter(output.red, output.green, output.blue) {
        let _ = route.sender.send(Feedback::SetRgbLed { id, r, g, b });
    }
}

pub struct GamepadBus {
    rules: SelectionRules,
    back_as_touchpad_click: bool,
    client: Option<Arc<Client>>,
    pads: Vec<Option<Pad>>,
}

impl GamepadBus {
    pub fn new(rules: SelectionRules, back_as_touchpad_click: bool) -> Self {
        let mut pads = Vec::with_capacity(MAX_GAMEPADS);
        pads.resize_with(MAX_GAMEPADS, || None);
        Self {
            rules,
            back_as_touchpad_click,
            client: None,
            pads,
        }
    }

    pub fn probe() -> bool {
        match Client::connect() {
            Ok(_) => true,
            Err(_) => {
                tracing::warn!(
                    "ViGEmBus is not installed or running, so its limited Xbox 360 and DualShock 4 gamepad support is unavailable"
                );
                false
            }
        }
    }

    pub fn active_gamepads(&self) -> usize {
        self.pads.iter().flatten().count()
    }

    fn ensure_client(&mut self) -> Result<Arc<Client>, String> {
        if let Some(client) = &self.client {
            return Ok(Arc::clone(client));
        }
        tracing::debug!("Connecting to ViGEmBus driver");
        match Client::connect() {
            Ok(client) => {
                let client = Arc::new(client);
                self.client = Some(Arc::clone(&client));
                Ok(client)
            }
            Err(error) => {
                tracing::warn!(
                    "Couldn't setup connection to ViGEm for gamepad support [{}]",
                    error
                );
                Err(format!("ViGEmBus is not installed or running ({error})"))
            }
        }
    }

    pub fn alloc(
        &mut self,
        id: GamepadId,
        arrival: &GamepadArrival,
        feedback: FeedbackSender,
    ) -> Result<(), String> {
        let Some(index) = slot_index(id.global_index) else {
            tracing::warn!("Invalid gamepad index: {}", id.global_index);
            return Err(format!("gamepad index {} is out of range", id.global_index));
        };
        let client = self.ensure_client()?;

        let (kind, reason) = select_gamepad(&self.rules, arrival);
        tracing::info!("{}", selection_message(id.global_index, kind, reason));
        for warning in capability_warnings(id.global_index, kind, arrival.capabilities) {
            tracing::warn!("{}", warning);
        }

        if self.pads[index].take().is_some() {
            tracing::warn!(
                "Gamepad {} was still attached and has been replaced",
                id.global_index
            );
        }

        let pad = match kind {
            GamepadKind::X360 => Pad::X360(add_x360(client, id, feedback)?),
            GamepadKind::Ds4 => Pad::Ds4(add_ds4(client, id, feedback)?),
        };
        self.pads[index] = Some(pad);
        Ok(())
    }

    pub fn free(&mut self, global_index: i32) {
        let Some(index) = slot_index(global_index) else {
            return;
        };
        self.pads[index] = None;
        if self.client.is_some() && self.active_gamepads() == 0 {
            tracing::debug!("Disconnecting from ViGEmBus driver");
            self.client = None;
        }
    }

    pub fn rebind(&mut self, id: GamepadId, feedback: FeedbackSender) -> Result<(), String> {
        let not_attached = || format!("gamepad {} is not attached", id.global_index);
        let (route, is_ds4) = match self.pad_mut(id.global_index) {
            Some(Pad::X360(pad)) if pad.target.is_some() => (Arc::clone(&pad.route), false),
            Some(Pad::Ds4(pad)) => (Arc::clone(&pad.route), true),
            _ => return Err(not_attached()),
        };
        {
            let mut route = lock_route(&route);
            route.sender = feedback.clone();
            route.client_relative_index = id.client_relative_index;
            route.rumble = RumbleFilter::default();
            route.lightbar = LightbarFilter::default();
        }
        if is_ds4 {
            request_motion_events(&feedback, id.client_relative_index);
        }
        Ok(())
    }

    pub fn update(&mut self, global_index: i32, state: &GamepadState) {
        let back_as_touchpad_click = self.back_as_touchpad_click;
        match self.pad_mut(global_index) {
            Some(Pad::X360(pad)) => {
                if let Some(target) = pad.target.as_mut()
                    && let Err(error) = target.update(&x360_gamepad(state))
                {
                    tracing::warn!("Couldn't send gamepad input to ViGEm [{}]", error);
                }
            }
            Some(Pad::Ds4(pad)) => {
                let mut shared = lock_shared(&pad.shared);
                shared.report.update_state(state, back_as_touchpad_click);
                submit_ds4(&pad.client, pad.serial_no, &mut shared);
            }
            None => {}
        }
    }

    pub fn touch(&mut self, touch: &GamepadTouch) {
        if let Some(Pad::Ds4(pad)) = self.pad_mut(touch.id.global_index) {
            let mut shared = lock_shared(&pad.shared);
            let Ds4Shared {
                report,
                touch_slots,
                ..
            } = &mut *shared;
            if touch_slots.update(report, touch) {
                submit_ds4(&pad.client, pad.serial_no, &mut shared);
            }
        }
    }

    pub fn motion(&mut self, motion: &GamepadMotion) {
        if let Some(Pad::Ds4(pad)) = self.pad_mut(motion.id.global_index) {
            let mut shared = lock_shared(&pad.shared);
            shared
                .report
                .update_motion(motion.motion_type, motion.x, motion.y, motion.z);
            submit_ds4(&pad.client, pad.serial_no, &mut shared);
        }
    }

    pub fn battery(&mut self, battery: &GamepadBattery) {
        if let Some(Pad::Ds4(pad)) = self.pad_mut(battery.id.global_index) {
            let mut shared = lock_shared(&pad.shared);
            shared.report.update_battery(battery);
            submit_ds4(&pad.client, pad.serial_no, &mut shared);
        }
    }

    fn pad_mut(&mut self, global_index: i32) -> Option<&mut Pad> {
        let index = slot_index(global_index)?;
        self.pads[index].as_mut()
    }
}

fn add_x360(
    client: Arc<Client>,
    id: GamepadId,
    feedback: FeedbackSender,
) -> Result<X360Pad, String> {
    let mut target = Xbox360Wired::new(client, TargetId::XBOX360_WIRED);
    if let Err(error) = target.plugin() {
        tracing::error!("Couldn't add Gamepad to ViGEm connection [{}]", error);
        return Err(format!("couldn't add gamepad to ViGEm ({error})"));
    }
    if let Err(error) = target.wait_ready() {
        tracing::error!("Couldn't add Gamepad to ViGEm connection [{}]", error);
        return Err(format!("couldn't add gamepad to ViGEm ({error})"));
    }

    let route = new_route(feedback, id.client_relative_index);
    let notifier = match target.request_notification() {
        Ok(notification) => Some(spawn_rumble_thread(notification, Arc::clone(&route))),
        Err(error) => {
            tracing::warn!(
                "Couldn't register notifications for rumble support [{}]",
                error
            );
            None
        }
    };
    Ok(X360Pad {
        target: Some(target),
        notifier,
        route,
    })
}

fn add_ds4(client: Arc<Client>, id: GamepadId, feedback: FeedbackSender) -> Result<Ds4Pad, String> {
    let bus = BusHandle::of(&client);
    let serial_no = match vigem_raw::plugin_ds4(bus) {
        Ok(serial_no) => serial_no,
        Err(error) => {
            tracing::error!("Couldn't add Gamepad to ViGEm connection [{}]", error);
            return Err(format!("couldn't add gamepad to ViGEm ({error})"));
        }
    };

    request_motion_events(&feedback, id.client_relative_index);

    let route = new_route(feedback, id.client_relative_index);
    let notifier = {
        let route = Arc::clone(&route);
        vigem_raw::spawn_ds4_notification_thread(Arc::clone(&client), serial_no, move |output| {
            forward_ds4_output(output, &mut lock_route(&route));
        })
    };

    let shared = Arc::new(Mutex::new(Ds4Shared {
        report: Ds4ReportEx::with_initial_motion(),
        touch_slots: Ds4TouchSlots::default(),
        last_report_at: Instant::now(),
        repeating: false,
    }));
    let stop = Arc::new(StopSignal::new());
    let repeater = {
        let shared = Arc::clone(&shared);
        let stop = Arc::clone(&stop);
        let client = Arc::clone(&client);
        std::thread::Builder::new()
            .name(format!("ds4::repeat{}", id.global_index))
            .spawn(move || run_ds4_repeater(&client, serial_no, &shared, &stop))
            .ok()
    };

    Ok(Ds4Pad {
        client,
        serial_no,
        shared,
        stop,
        repeater,
        notifier: Some(notifier),
        route,
    })
}

fn run_ds4_repeater(client: &Client, serial_no: u32, shared: &Mutex<Ds4Shared>, stop: &StopSignal) {
    loop {
        let wait = {
            let state = lock_shared(shared);
            if state.repeating {
                DS4_REPEAT_INTERVAL.saturating_sub(state.last_report_at.elapsed())
            } else {
                DS4_REPEAT_INTERVAL
            }
        };
        if stop.wait_timeout(wait) {
            return;
        }
        let mut state = lock_shared(shared);
        if state.repeating && state.last_report_at.elapsed() >= DS4_REPEAT_INTERVAL {
            submit_ds4(client, serial_no, &mut state);
        }
    }
}

fn submit_ds4(client: &Client, serial_no: u32, shared: &mut Ds4Shared) {
    shared.repeating = false;
    let now = Instant::now();
    let elapsed = now.duration_since(shared.last_report_at);
    shared
        .report
        .advance_timestamp(i64::try_from(elapsed.as_nanos()).unwrap_or(i64::MAX));
    let buffer = shared.report.to_report_buffer();
    if let Err(error) = vigem_raw::submit_ds4_report_ex(BusHandle::of(client), serial_no, buffer) {
        tracing::warn!("Couldn't send gamepad input to ViGEm [{}]", error);
        return;
    }
    shared.last_report_at = now;
    shared.repeating = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn arrival() -> GamepadArrival {
        GamepadArrival {
            kind: 0,
            capabilities: 0,
            supported_buttons: 0,
        }
    }

    fn bus() -> GamepadBus {
        GamepadBus::new(SelectionRules::default(), true)
    }

    #[test]
    fn slot_indices_are_bounded_by_the_gamepad_limit() {
        assert_eq!(slot_index(0), Some(0));
        assert_eq!(slot_index(15), Some(15));
        assert_eq!(slot_index(16), None);
        assert_eq!(slot_index(-1), None);
    }

    #[test]
    fn out_of_range_allocation_is_rejected_before_touching_the_driver() {
        let (sender, _receiver) = mpsc::channel();
        let mut bus = bus();
        let id = GamepadId {
            global_index: 99,
            client_relative_index: 0,
        };
        assert!(bus.alloc(id, &arrival(), sender).is_err());
        assert_eq!(bus.active_gamepads(), 0);
    }

    #[test]
    fn calls_on_unallocated_slots_are_harmless() {
        let mut bus = bus();
        let id = GamepadId {
            global_index: 3,
            client_relative_index: 0,
        };
        bus.update(3, &GamepadState::default());
        bus.update(-4, &GamepadState::default());
        bus.touch(&GamepadTouch {
            id,
            ..GamepadTouch::default()
        });
        bus.motion(&GamepadMotion {
            id,
            ..GamepadMotion::default()
        });
        bus.battery(&GamepadBattery {
            id,
            ..GamepadBattery::default()
        });
        bus.free(3);
        bus.free(1000);
        assert_eq!(bus.active_gamepads(), 0);
    }

    #[test]
    fn ds4_output_is_forwarded_as_rumble_and_lightbar_without_duplicates() {
        let (sender, receiver) = mpsc::channel();
        let route = new_route(sender, 2);
        let output = Ds4Output {
            large_motor: 10,
            small_motor: 20,
            red: 1,
            green: 2,
            blue: 3,
        };
        forward_ds4_output(output, &mut lock_route(&route));
        forward_ds4_output(output, &mut lock_route(&route));
        let messages: Vec<Feedback> = receiver.try_iter().collect();
        assert_eq!(
            messages,
            vec![
                Feedback::Rumble {
                    id: 2,
                    low_freq: 10 * 256,
                    high_freq: 20 * 256
                },
                Feedback::SetRgbLed {
                    id: 2,
                    r: 1,
                    g: 2,
                    b: 3
                },
            ]
        );
    }

    #[test]
    fn rebinding_an_empty_or_out_of_range_slot_fails() {
        let (sender, _receiver) = mpsc::channel();
        let mut bus = bus();
        let empty = GamepadId {
            global_index: 2,
            client_relative_index: 1,
        };
        assert!(bus.rebind(empty, sender.clone()).is_err());
        let out_of_range = GamepadId {
            global_index: 99,
            client_relative_index: 0,
        };
        assert!(bus.rebind(out_of_range, sender).is_err());
    }

    #[test]
    fn a_route_keeps_working_after_its_queue_is_swapped() {
        let (first, first_receiver) = mpsc::channel();
        let (second, second_receiver) = mpsc::channel();
        let route = new_route(first, 0);
        let output = Ds4Output {
            large_motor: 5,
            small_motor: 6,
            red: 0,
            green: 0,
            blue: 0,
        };
        forward_ds4_output(output, &mut lock_route(&route));
        assert_eq!(first_receiver.try_iter().count(), 1);
        {
            let mut guard = lock_route(&route);
            guard.sender = second;
            guard.client_relative_index = 3;
            guard.rumble = RumbleFilter::default();
            guard.lightbar = LightbarFilter::default();
        }
        forward_ds4_output(output, &mut lock_route(&route));
        assert!(first_receiver.try_recv().is_err());
        assert_eq!(
            second_receiver.try_iter().collect::<Vec<_>>(),
            vec![Feedback::Rumble {
                id: 3,
                low_freq: 5 * 256,
                high_freq: 6 * 256
            }]
        );
    }

    #[test]
    fn silent_initial_ds4_output_sends_nothing() {
        let (sender, receiver) = mpsc::channel();
        let route = new_route(sender, 0);
        let output = Ds4Output {
            large_motor: 0,
            small_motor: 0,
            red: 0,
            green: 0,
            blue: 0,
        };
        forward_ds4_output(output, &mut lock_route(&route));
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn allocation_without_vigem_bus_fails_cleanly() {
        if Client::connect().is_ok() {
            eprintln!("ViGEmBus is installed on this machine, skipping the missing-driver test");
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let mut bus = bus();
        let id = GamepadId {
            global_index: 0,
            client_relative_index: 0,
        };
        let error = bus
            .alloc(id, &arrival(), sender)
            .expect_err("no driver, no gamepad");
        assert!(error.contains("ViGEmBus"), "unexpected error text: {error}");
        assert_eq!(bus.active_gamepads(), 0);
        assert!(receiver.try_recv().is_err());
        assert!(!GamepadBus::probe());
    }
}
