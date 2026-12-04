use std::collections::VecDeque;
use std::time::{Duration, Instant};

use meta_deck_platform::{FeedbackSender, GamepadArrival, InputPlatform, PenInput, TouchInput};
use tracing::{trace, warn};

use crate::input::batch::{self, BatchResult};
use crate::input::client::{self, ClientInput, SharedClient};
use crate::input::config::InputConfig;
use crate::input::error::InputError;
use crate::input::event::InputEvent;
use crate::input::gamepad::SlotMask;
use crate::input::keyboard::KeyboardState;
use crate::input::mouse::MouseState;
use crate::input::packet::{self, InputPacket, PenPacket, TouchPacket};
use crate::input::touch_port::{StreamTouchPort, clamp};

pub const PACKETS_PER_TURN: usize = 32;
const CONNECT_WIGGLE_DELAY: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClientOwnership {
    Owned,
    Retained,
}

pub struct InputHandler {
    platform: Box<dyn InputPlatform>,
    config: InputConfig,
    feedback: FeedbackSender,
    keyboard: KeyboardState,
    mouse: MouseState,
    client: SharedClient,
    ownership: ClientOwnership,
    queue: VecDeque<Vec<u8>>,
    events: Vec<InputEvent>,
    connect_wiggle_due: Option<Instant>,
}

impl InputHandler {
    pub fn new(
        platform: Box<dyn InputPlatform>,
        config: InputConfig,
        feedback: FeedbackSender,
    ) -> Self {
        Self::with_client(
            platform,
            config,
            feedback,
            ClientInput::shared(SlotMask::default()),
            ClientOwnership::Owned,
        )
    }

    pub(crate) fn retained(
        platform: Box<dyn InputPlatform>,
        config: InputConfig,
        feedback: FeedbackSender,
        client: SharedClient,
    ) -> Self {
        Self::with_client(
            platform,
            config,
            feedback,
            client,
            ClientOwnership::Retained,
        )
    }

    fn with_client(
        platform: Box<dyn InputPlatform>,
        config: InputConfig,
        feedback: FeedbackSender,
        client: SharedClient,
        ownership: ClientOwnership,
    ) -> Self {
        Self {
            platform,
            config,
            feedback,
            keyboard: KeyboardState::default(),
            mouse: MouseState::default(),
            client,
            ownership,
            queue: VecDeque::new(),
            events: Vec::new(),
            connect_wiggle_due: None,
        }
    }

    pub(crate) fn rebind_gamepads(&mut self) {
        client::lock(&self.client)
            .gamepads
            .rebind_all(self.platform.as_mut(), &self.feedback);
    }

    pub fn config(&self) -> &InputConfig {
        &self.config
    }

    pub fn touch_port(&self) -> StreamTouchPort {
        client::lock(&self.client).touch_port
    }

    pub fn set_touch_port(&mut self, touch_port: StreamTouchPort) {
        client::lock(&self.client).touch_port = touch_port;
    }

    pub fn client_connected(&mut self, now: Instant) {
        self.connect_wiggle_due = Some(now + CONNECT_WIGGLE_DELAY);
    }

    pub fn gamepad_slot(&self, client_index: u8) -> Option<i32> {
        client::lock(&self.client).gamepads.slot_id(client_index)
    }

    pub fn allocated_gamepads(&self) -> usize {
        client::lock(&self.client).gamepads.allocated_count()
    }

    pub fn queued_packets(&self) -> usize {
        self.queue.len()
    }

    pub fn take_events(&mut self) -> Vec<InputEvent> {
        std::mem::take(&mut self.events)
    }

    pub fn queue_packet(&mut self, payload: Vec<u8>) -> Result<(), InputError> {
        if let Err(error) = packet::validate(&payload) {
            warn!(%error, "Dropping malformed input packet");
            return Err(error);
        }
        self.queue.push_back(payload);
        Ok(())
    }

    pub fn process_queued(&mut self, now: Instant) -> usize {
        let mut processed = 0;
        while processed < PACKETS_PER_TURN && self.process_next(now) {
            processed += 1;
        }
        processed
    }

    pub fn handle_packet(&mut self, payload: &[u8], now: Instant) -> Result<(), InputError> {
        self.queue_packet(payload.to_vec())?;
        while self.process_queued(now) == PACKETS_PER_TURN {}
        Ok(())
    }

    pub fn tick(&mut self, now: Instant) {
        {
            let mut guard = client::lock(&self.client);
            let client = &mut *guard;
            self.mouse
                .poll(&mut client.mouse, self.platform.as_mut(), now);
            self.keyboard
                .poll(self.platform.as_mut(), &self.config, now);
            client.gamepads.poll(self.platform.as_mut(), now);
        }

        if let Some(due) = self.connect_wiggle_due
            && due <= now
        {
            self.connect_wiggle_due = None;
            self.platform.move_mouse(1, 1);
            self.platform.move_mouse(-1, -1);
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let client = client::lock(&self.client);
        [
            self.keyboard.next_deadline(),
            client.mouse.next_deadline(),
            client.gamepads.next_deadline(),
            self.connect_wiggle_due,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    pub fn reset(&mut self) {
        let mut client = client::lock(&self.client);
        self.keyboard.cancel_repeat();
        client.mouse.cancel_pending_release();

        self.mouse.release_all(self.platform.as_mut());
        self.keyboard
            .release_all(self.platform.as_mut(), &self.config);
        client.gamepads.reset(self.platform.as_mut());
    }

    pub fn terminate_gamepads(&mut self) {
        client::lock(&self.client)
            .gamepads
            .destroy_all(self.platform.as_mut());
    }

    fn process_next(&mut self, now: Instant) -> bool {
        let Some(mut payload) = self.queue.pop_front() else {
            return false;
        };

        let mut index = 0;
        while index < self.queue.len() {
            match batch::batch(&mut payload, &self.queue[index]) {
                BatchResult::TerminateBatch => break,
                BatchResult::Batched => {
                    self.queue.remove(index);
                }
                BatchResult::NotBatchable => index += 1,
            }
        }

        match InputPacket::parse(&payload) {
            Ok(packet) => {
                trace!(?packet, "Input packet");
                self.dispatch(packet, now);
            }
            Err(error) => warn!(%error, "Dropping malformed input packet"),
        }
        true
    }

    fn dispatch(&mut self, packet: InputPacket<'_>, now: Instant) {
        let platform = self.platform.as_mut();
        let mut guard = client::lock(&self.client);
        let client = &mut *guard;
        match packet {
            InputPacket::RelativeMouse { delta_x, delta_y } => {
                client.mouse.relative_move(
                    platform,
                    &self.config,
                    &client.touch_port,
                    delta_x,
                    delta_y,
                );
            }
            InputPacket::AbsoluteMouse {
                x,
                y,
                width,
                height,
            } => {
                client.mouse.absolute_move(
                    platform,
                    &self.config,
                    &client.touch_port,
                    (x, y),
                    (width, height),
                );
            }
            InputPacket::MouseButton { release, button } => {
                self.mouse.button(
                    &mut client.mouse,
                    platform,
                    &self.config,
                    button,
                    release,
                    now,
                );
            }
            InputPacket::Scroll { amount } => {
                client.mouse.scroll(platform, &self.config, amount);
            }
            InputPacket::HorizontalScroll { amount } => {
                client
                    .mouse
                    .horizontal_scroll(platform, &self.config, amount);
            }
            InputPacket::Keyboard(keyboard) => {
                self.keyboard.handle(
                    &mut client.keys,
                    platform,
                    &self.config,
                    &keyboard,
                    now,
                    &mut self.events,
                );
            }
            InputPacket::Unicode { text } => {
                if self.config.keyboard {
                    platform.unicode(text);
                }
            }
            InputPacket::MultiController(controller) => {
                client.gamepads.multi_controller(
                    platform,
                    &self.config,
                    &self.feedback,
                    &controller,
                    now,
                );
            }
            InputPacket::Touch(touch) => {
                Self::touch(platform, &self.config, &client.touch_port, &touch);
            }
            InputPacket::Pen(pen) => {
                Self::pen(platform, &self.config, &client.touch_port, &pen);
            }
            InputPacket::ControllerArrival(arrival) => {
                client.gamepads.arrival(
                    platform,
                    &self.config,
                    &self.feedback,
                    arrival.controller_number,
                    GamepadArrival {
                        kind: arrival.controller_type,
                        capabilities: arrival.capabilities,
                        supported_buttons: arrival.supported_button_flags,
                    },
                );
            }
            InputPacket::ControllerTouch(touch) => {
                client.gamepads.touch(platform, &self.config, &touch);
            }
            InputPacket::ControllerMotion(motion) => {
                client.gamepads.motion(platform, &self.config, &motion);
            }
            InputPacket::ControllerBattery(battery) => {
                client.gamepads.battery(platform, &self.config, &battery);
            }
            InputPacket::Unhandled { magic } => {
                trace!(
                    magic = format_args!("{magic:#010x}"),
                    "Ignoring unhandled input packet type"
                );
            }
        }
    }

    fn touch(
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        touch_port: &StreamTouchPort,
        packet: &TouchPacket,
    ) {
        if !config.mouse {
            return;
        }
        let Some(pointer) = touch_port.prepare_absolute_pointer(
            packet.x,
            packet.y,
            packet.rotation,
            packet.contact_area_major,
            packet.contact_area_minor,
        ) else {
            return;
        };

        platform.touch_update(
            &pointer.touch_port,
            &TouchInput {
                event_type: packet.event_type,
                rotation: pointer.rotation,
                pointer_id: packet.pointer_id,
                x: pointer.coords.0,
                y: pointer.coords.1,
                pressure_or_distance: clamp(packet.pressure_or_distance, 0.0, 1.0),
                contact_area_major: pointer.contact_area.0,
                contact_area_minor: pointer.contact_area.1,
            },
        );
    }

    fn pen(
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        touch_port: &StreamTouchPort,
        packet: &PenPacket,
    ) {
        if !config.mouse {
            return;
        }
        let Some(pointer) = touch_port.prepare_absolute_pointer(
            packet.x,
            packet.y,
            packet.rotation,
            packet.contact_area_major,
            packet.contact_area_minor,
        ) else {
            return;
        };

        platform.pen_update(
            &pointer.touch_port,
            &PenInput {
                event_type: packet.event_type,
                tool_type: packet.tool_type,
                pen_buttons: packet.pen_buttons,
                tilt: packet.tilt,
                rotation: pointer.rotation,
                x: pointer.coords.0,
                y: pointer.coords.1,
                pressure_or_distance: clamp(packet.pressure_or_distance, 0.0, 1.0),
                contact_area_major: pointer.contact_area.0,
                contact_area_minor: pointer.contact_area.1,
            },
        );
    }
}

impl Drop for InputHandler {
    fn drop(&mut self) {
        if self.ownership == ClientOwnership::Owned {
            client::lock(&self.client)
                .gamepads
                .destroy_all(self.platform.as_mut());
        }
    }
}
