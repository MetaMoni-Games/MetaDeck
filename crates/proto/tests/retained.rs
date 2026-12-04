use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use meta_deck_platform::{
    Feedback, FeedbackSender, GamepadArrival, GamepadBattery, GamepadId, GamepadMotion,
    GamepadState, GamepadTouch, InputPlatform, PenInput, PlatformCaps, TouchInput, TouchPort,
};
use meta_deck_proto::input::packet::{
    KEY_DOWN_EVENT_MAGIC, KEY_UP_EVENT_MAGIC, SCROLL_MAGIC_GEN5, SS_CONTROLLER_ARRIVAL_MAGIC,
};
use meta_deck_proto::{
    DisplayGeometry, InputConfig, InputEvent, InputHandler, InputStore, StreamTouchPort,
};

#[derive(Debug, Clone, PartialEq)]
enum Call {
    Alloc(GamepadId),
    Rebind(GamepadId),
    Free(i32),
    Update(i32, GamepadState),
    Touch(GamepadTouch),
    Key(u16, bool),
    Scroll(i32),
}

#[derive(Clone, Default)]
struct Shared {
    calls: Arc<Mutex<Vec<Call>>>,
    senders: Arc<Mutex<Vec<(i32, FeedbackSender)>>>,
    fail_rebind: Arc<AtomicBool>,
    factory_runs: Arc<AtomicUsize>,
}

impl Shared {
    fn calls(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }

    fn sender(&self, global_index: i32) -> FeedbackSender {
        self.senders
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(index, _)| *index == global_index)
            .map(|(_, sender)| sender.clone())
            .expect("a sender was registered for the gamepad")
    }

    fn store(&self) -> InputStore {
        let shared = self.clone();
        InputStore::new(Box::new(move || {
            shared.factory_runs.fetch_add(1, Ordering::SeqCst);
            Box::new(Recorder { shared })
        }))
    }
}

struct Recorder {
    shared: Shared,
}

impl InputPlatform for Recorder {
    fn mouse_location(&mut self) -> Option<(i32, i32)> {
        None
    }
    fn move_mouse(&mut self, _delta_x: i32, _delta_y: i32) {}
    fn move_mouse_in_port(&mut self, _touch_port: &TouchPort, _delta_x: i32, _delta_y: i32) {}
    fn abs_mouse(&mut self, _touch_port: &TouchPort, _x: f32, _y: f32) {}
    fn button_mouse(&mut self, _button: i32, _release: bool) {}
    fn scroll(&mut self, distance: i32) {
        self.shared
            .calls
            .lock()
            .unwrap()
            .push(Call::Scroll(distance));
    }
    fn hscroll(&mut self, _distance: i32) {}
    fn keyboard_update(&mut self, modcode: u16, release: bool, _flags: u8, _extended: bool) {
        self.shared
            .calls
            .lock()
            .unwrap()
            .push(Call::Key(modcode, release));
    }
    fn unicode(&mut self, _utf8: &[u8]) {}
    fn touch_update(&mut self, _touch_port: &TouchPort, _touch: &TouchInput) {}
    fn pen_update(&mut self, _touch_port: &TouchPort, _pen: &PenInput) {}

    fn alloc_gamepad(
        &mut self,
        id: GamepadId,
        _arrival: &GamepadArrival,
        feedback: FeedbackSender,
    ) -> Result<(), String> {
        self.shared.calls.lock().unwrap().push(Call::Alloc(id));
        self.shared
            .senders
            .lock()
            .unwrap()
            .push((id.global_index, feedback));
        Ok(())
    }

    fn rebind_gamepad(&mut self, id: GamepadId, feedback: FeedbackSender) -> Result<(), String> {
        if self.shared.fail_rebind.load(Ordering::SeqCst) {
            return Err(String::from("gamepad is not attached"));
        }
        self.shared.calls.lock().unwrap().push(Call::Rebind(id));
        self.shared
            .senders
            .lock()
            .unwrap()
            .push((id.global_index, feedback));
        Ok(())
    }

    fn free_gamepad(&mut self, global_index: i32) {
        self.shared
            .calls
            .lock()
            .unwrap()
            .push(Call::Free(global_index));
    }

    fn gamepad_update(&mut self, global_index: i32, state: &GamepadState) {
        self.shared
            .calls
            .lock()
            .unwrap()
            .push(Call::Update(global_index, *state));
    }

    fn gamepad_touch(&mut self, touch: &GamepadTouch) {
        self.shared.calls.lock().unwrap().push(Call::Touch(*touch));
    }

    fn gamepad_motion(&mut self, _motion: &GamepadMotion) {}
    fn gamepad_battery(&mut self, _battery: &GamepadBattery) {}

    fn capabilities(&self) -> PlatformCaps {
        PlatformCaps::default()
    }
}

fn arrival(number: u8) -> Vec<u8> {
    let mut bytes = vec![0u8; 16];
    bytes[..4].copy_from_slice(&12u32.to_be_bytes());
    bytes[4..8].copy_from_slice(&SS_CONTROLLER_ARRIVAL_MAGIC.to_le_bytes());
    bytes[8] = number;
    bytes[9] = 1;
    bytes
}

fn keyboard(release: bool, vk: u8) -> Vec<u8> {
    let magic = if release {
        KEY_UP_EVENT_MAGIC
    } else {
        KEY_DOWN_EVENT_MAGIC
    };
    let mut bytes = vec![0u8; 14];
    bytes[..4].copy_from_slice(&10u32.to_be_bytes());
    bytes[4..8].copy_from_slice(&magic.to_le_bytes());
    let key_code = ((0x80u16 << 8) | u16::from(vk)) as i16;
    bytes[9..11].copy_from_slice(&key_code.to_le_bytes());
    bytes
}

fn scroll(amount: i16) -> Vec<u8> {
    let mut bytes = vec![0u8; 14];
    bytes[..4].copy_from_slice(&10u32.to_be_bytes());
    bytes[4..8].copy_from_slice(&SCROLL_MAGIC_GEN5.to_le_bytes());
    bytes[8..10].copy_from_slice(&amount.to_be_bytes());
    bytes[10..12].copy_from_slice(&amount.to_be_bytes());
    bytes
}

fn touch_port() -> StreamTouchPort {
    StreamTouchPort::from_display(
        &DisplayGeometry {
            width: 3840,
            height: 2160,
            env_width: 3840,
            env_height: 2160,
            ..DisplayGeometry::default()
        },
        1920,
        1080,
    )
}

fn session(store: &InputStore, client: &str) -> (InputHandler, Receiver<Feedback>) {
    session_with(store, client, InputConfig::default())
}

fn session_with(
    store: &InputStore,
    client: &str,
    config: InputConfig,
) -> (InputHandler, Receiver<Feedback>) {
    let (sender, receiver) = mpsc::channel();
    (store.alloc(client, config, sender), receiver)
}

fn end_session(mut handler: InputHandler) {
    handler.reset();
    drop(handler);
}

fn pad(global_index: i32, client_relative_index: u8) -> GamepadId {
    GamepadId {
        global_index,
        client_relative_index,
    }
}

fn neutralize(global_index: i32, client_relative_index: u8) -> Vec<Call> {
    vec![
        Call::Update(global_index, GamepadState::default()),
        Call::Touch(GamepadTouch {
            id: pad(global_index, client_relative_index),
            event_type: meta_deck_proto::input::packet::LI_TOUCH_EVENT_CANCEL_ALL,
            pointer_id: 0,
            x: 0.0,
            y: 0.0,
            pressure: 0.0,
        }),
    ]
}

fn feedback() -> Feedback {
    Feedback::Rumble {
        id: 0,
        low_freq: 1,
        high_freq: 2,
    }
}

#[test]
fn pads_survive_the_end_of_a_session_and_are_rebound_for_the_same_client() {
    let shared = Shared::default();
    let store = shared.store();

    let (mut first, first_feedback) = session(&store, "client-a");
    first
        .handle_packet(&arrival(0), Instant::now())
        .expect("arrival");
    assert_eq!(shared.calls(), vec![Call::Alloc(pad(0, 0))]);

    end_session(first);
    assert_eq!(shared.calls(), neutralize(0, 0));
    assert_eq!(store.retained_sessions(), 1);

    let (second, second_feedback) = session(&store, "client-a");
    assert_eq!(second.gamepad_slot(0), Some(0));
    assert_eq!(shared.calls(), vec![Call::Rebind(pad(0, 0))]);
    assert_eq!(shared.factory_runs.load(Ordering::SeqCst), 1);

    shared.sender(0).send(feedback()).expect("send");
    assert_eq!(second_feedback.try_recv(), Ok(feedback()));
    assert!(first_feedback.try_recv().is_err());
    drop(second);
    assert_eq!(shared.calls(), Vec::new());
}

#[test]
fn an_arrival_on_a_retained_slot_rebinds_instead_of_allocating() {
    let shared = Shared::default();
    let store = shared.store();
    let (mut first, _first_feedback) = session(&store, "client-a");
    first
        .handle_packet(&arrival(0), Instant::now())
        .expect("arrival");
    end_session(first);
    shared.calls();

    let (mut second, second_feedback) = session(&store, "client-a");
    shared.calls();
    second
        .handle_packet(&arrival(0), Instant::now())
        .expect("arrival");
    assert_eq!(shared.calls(), vec![Call::Rebind(pad(0, 0))]);
    shared.sender(0).send(feedback()).expect("send");
    assert_eq!(second_feedback.try_recv(), Ok(feedback()));
}

#[test]
fn clients_do_not_share_pads_but_share_the_global_slot_mask() {
    let shared = Shared::default();
    let store = shared.store();

    let (mut a, _a_feedback) = session(&store, "client-a");
    a.handle_packet(&arrival(0), Instant::now())
        .expect("arrival");
    end_session(a);
    shared.calls();

    let (mut b, _b_feedback) = session(&store, "client-b");
    assert_eq!(b.gamepad_slot(0), None);
    assert_eq!(shared.calls(), Vec::new());
    b.handle_packet(&arrival(0), Instant::now())
        .expect("arrival");
    assert_eq!(shared.calls(), vec![Call::Alloc(pad(1, 0))]);
    assert_eq!(store.retained_sessions(), 2);
    drop(b);
}

#[test]
fn terminating_one_client_frees_only_its_pads() {
    let shared = Shared::default();
    let store = shared.store();
    for client in ["client-a", "client-b"] {
        let (mut handler, _feedback) = session(&store, client);
        handler
            .handle_packet(&arrival(0), Instant::now())
            .expect("arrival");
        end_session(handler);
    }
    shared.calls();

    store.terminate_gamepads_for("client-a");
    assert_eq!(
        shared.calls(),
        vec![Call::Update(0, GamepadState::default()), Call::Free(0)]
    );
    assert_eq!(store.retained_sessions(), 1);

    let (mut again, _feedback) = session(&store, "client-a");
    assert_eq!(again.gamepad_slot(0), None);
    again
        .handle_packet(&arrival(0), Instant::now())
        .expect("arrival");
    assert_eq!(shared.calls(), vec![Call::Alloc(pad(0, 0))]);
    drop(again);

    let (resumed, _feedback) = session(&store, "client-b");
    assert_eq!(resumed.gamepad_slot(0), Some(1));
}

#[test]
fn terminating_everything_frees_every_pad_and_forgets_the_sessions() {
    let shared = Shared::default();
    let store = shared.store();
    for client in ["client-a", "client-b"] {
        let (mut handler, _feedback) = session(&store, client);
        handler
            .handle_packet(&arrival(0), Instant::now())
            .expect("arrival");
        end_session(handler);
    }
    shared.calls();

    store.terminate_gamepads();
    let calls = shared.calls();
    assert_eq!(calls.len(), 4);
    assert!(calls.contains(&Call::Free(0)));
    assert!(calls.contains(&Call::Free(1)));
    assert_eq!(store.retained_sessions(), 0);

    store.terminate_gamepads();
    assert_eq!(shared.calls(), Vec::new());
}

#[test]
fn a_failed_rebind_drops_the_slot_and_releases_its_global_index() {
    let shared = Shared::default();
    let store = shared.store();
    let (mut first, _feedback) = session(&store, "client-a");
    first
        .handle_packet(&arrival(0), Instant::now())
        .expect("arrival");
    end_session(first);
    shared.calls();

    shared.fail_rebind.store(true, Ordering::SeqCst);
    let (mut second, _feedback) = session(&store, "client-a");
    assert_eq!(second.gamepad_slot(0), None);
    assert_eq!(shared.calls(), Vec::new());

    shared.fail_rebind.store(false, Ordering::SeqCst);
    second
        .handle_packet(&arrival(0), Instant::now())
        .expect("arrival");
    assert_eq!(shared.calls(), vec![Call::Alloc(pad(0, 0))]);
}

#[test]
fn shortcut_flags_survive_a_resume_of_the_same_client() {
    let shared = Shared::default();
    let store = shared.store();
    let now = Instant::now();

    let (mut first, _feedback) = session(&store, "client-a");
    for vk in [0xA2, 0xA4, 0xA0] {
        first
            .handle_packet(&keyboard(false, vk), now)
            .expect("modifier down");
    }
    end_session(first);
    assert_eq!(
        shared
            .calls()
            .into_iter()
            .filter(|call| matches!(call, Call::Key(_, true)))
            .count(),
        3
    );

    let (mut resumed, _feedback) = session(&store, "client-a");
    resumed
        .handle_packet(&keyboard(false, 0x70), now)
        .expect("F1 down");
    assert_eq!(resumed.take_events(), vec![InputEvent::SwitchDisplay(0)]);
    assert_eq!(shared.calls(), Vec::new());
    drop(resumed);

    let (mut other, _feedback) = session(&store, "client-b");
    other
        .handle_packet(&keyboard(false, 0x70), now)
        .expect("F1 down");
    assert!(other.take_events().is_empty());
    assert_eq!(shared.calls(), vec![Call::Key(0x70, false)]);
}

#[test]
fn coarse_scroll_remainder_survives_a_resume_of_the_same_client() {
    let shared = Shared::default();
    let store = shared.store();
    let coarse = InputConfig {
        high_resolution_scrolling: false,
        ..InputConfig::default()
    };
    let now = Instant::now();

    let (mut first, _feedback) = session_with(&store, "client-a", coarse.clone());
    first.handle_packet(&scroll(60), now).expect("scroll");
    end_session(first);
    assert_eq!(shared.calls(), Vec::new());

    let (mut resumed, _feedback) = session_with(&store, "client-a", coarse.clone());
    resumed.handle_packet(&scroll(60), now).expect("scroll");
    assert_eq!(shared.calls(), vec![Call::Scroll(120)]);
    drop(resumed);

    let (mut other, _feedback) = session_with(&store, "client-b", coarse);
    other.handle_packet(&scroll(60), now).expect("scroll");
    assert_eq!(shared.calls(), Vec::new());
}

#[test]
fn the_touch_port_survives_until_the_resumed_stream_sends_a_new_one() {
    let shared = Shared::default();
    let store = shared.store();

    let (mut first, _feedback) = session(&store, "client-a");
    first.set_touch_port(touch_port());
    end_session(first);

    let (resumed, _feedback) = session(&store, "client-a");
    assert_eq!(resumed.touch_port(), touch_port());
    drop(resumed);

    let (other, _feedback) = session(&store, "client-b");
    assert!(!other.touch_port().is_initialized());
}

#[test]
fn dropping_the_store_destroys_the_retained_pads() {
    let shared = Shared::default();
    let store = shared.store();
    let (mut handler, _feedback) = session(&store, "client-a");
    handler
        .handle_packet(&arrival(0), Instant::now())
        .expect("arrival");
    end_session(handler);
    shared.calls();

    drop(store);
    assert_eq!(
        shared.calls(),
        vec![Call::Update(0, GamepadState::default()), Call::Free(0)]
    );
}
