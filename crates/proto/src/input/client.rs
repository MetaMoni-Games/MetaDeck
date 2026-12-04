use std::sync::{Arc, Mutex, MutexGuard};

use crate::input::gamepad::{GamepadSlots, SlotMask};
use crate::input::keyboard::ClientKeys;
use crate::input::mouse::ClientMouse;
use crate::input::touch_port::StreamTouchPort;

pub(crate) type SharedClient = Arc<Mutex<ClientInput>>;

#[derive(Default)]
pub(crate) struct ClientInput {
    pub(crate) gamepads: GamepadSlots,
    pub(crate) keys: ClientKeys,
    pub(crate) mouse: ClientMouse,
    pub(crate) touch_port: StreamTouchPort,
}

impl ClientInput {
    pub(crate) fn shared(mask: SlotMask) -> SharedClient {
        Arc::new(Mutex::new(Self {
            gamepads: GamepadSlots::with_mask(mask),
            ..Self::default()
        }))
    }
}

pub(crate) fn lock(client: &Mutex<ClientInput>) -> MutexGuard<'_, ClientInput> {
    client
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}
