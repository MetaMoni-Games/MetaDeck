use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use meta_deck_platform::buttons::{BACK, HOME, MAX_GAMEPADS as PLATFORM_MAX_GAMEPADS};
use meta_deck_platform::{
    FeedbackSender, GamepadArrival, GamepadBattery, GamepadId, GamepadMotion, GamepadState,
    GamepadTouch, InputPlatform,
};
use tracing::{info, warn};

use crate::input::config::InputConfig;
use crate::input::packet::{
    ControllerBatteryPacket, ControllerMotionPacket, ControllerTouchPacket,
    LI_TOUCH_EVENT_CANCEL_ALL, MultiControllerPacket,
};
use crate::input::touch_port::clamp;

const MASK_BITS: usize = i16::BITS as usize;
pub const MAX_GAMEPADS: usize = if PLATFORM_MAX_GAMEPADS < MASK_BITS {
    PLATFORM_MAX_GAMEPADS
} else {
    MASK_BITS
};
const HOME_HOLD_DURATION: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum BackButtonState {
    #[default]
    None,
    Up,
}

#[derive(Debug, Clone, Copy)]
struct GamepadSlot {
    id: i32,
    state: GamepadState,
    back_button_state: BackButtonState,
    press_home_due: Option<Instant>,
    release_home_due: Option<Instant>,
}

impl Default for GamepadSlot {
    fn default() -> Self {
        Self {
            id: -1,
            state: GamepadState::default(),
            back_button_state: BackButtonState::None,
            press_home_due: None,
            release_home_due: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SlotMask {
    used: Arc<Mutex<[bool; MAX_GAMEPADS]>>,
}

impl SlotMask {
    fn guard(&self) -> std::sync::MutexGuard<'_, [bool; MAX_GAMEPADS]> {
        self.used
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn acquire(&self) -> Option<usize> {
        let mut used = self.guard();
        let id = used.iter().position(|taken| !taken)?;
        used[id] = true;
        Some(id)
    }

    fn release(&self, id: i32) {
        let Ok(index) = usize::try_from(id) else {
            return;
        };
        if let Some(entry) = self.guard().get_mut(index) {
            *entry = false;
        }
    }
}

#[derive(Debug, Default)]
pub struct GamepadSlots {
    slots: [GamepadSlot; MAX_GAMEPADS],
    mask: SlotMask,
}

fn client_index(controller_number: i32) -> Option<usize> {
    usize::try_from(controller_number)
        .ok()
        .filter(|index| *index < MAX_GAMEPADS)
}

fn free_gamepad(platform: &mut dyn InputPlatform, mask: &SlotMask, id: i32) {
    platform.gamepad_update(id, &GamepadState::default());
    platform.free_gamepad(id);
    mask.release(id);
}

impl GamepadSlots {
    pub fn with_mask(mask: SlotMask) -> Self {
        Self {
            slots: [GamepadSlot::default(); MAX_GAMEPADS],
            mask,
        }
    }

    pub fn slot_id(&self, client_index: u8) -> Option<i32> {
        self.slots
            .get(usize::from(client_index))
            .map(|slot| slot.id)
            .filter(|id| *id >= 0)
    }

    pub fn allocated_count(&self) -> usize {
        self.slots.iter().filter(|slot| slot.id >= 0).count()
    }

    pub fn alloc_gamepad(
        &mut self,
        platform: &mut dyn InputPlatform,
        feedback: &FeedbackSender,
        controller_number: i32,
        arrival: GamepadArrival,
    ) -> i32 {
        let Some(index) = client_index(controller_number) else {
            warn!(controller_number, "ControllerNumber out of range");
            return -1;
        };

        let slot = &mut self.slots[index];
        if slot.id >= 0 {
            let gamepad_id = GamepadId {
                global_index: slot.id,
                client_relative_index: index as u8,
            };
            if let Err(reason) = platform.rebind_gamepad(gamepad_id, feedback.clone()) {
                warn!(%reason, "Failed to rebind retained controller [{controller_number}]");
                return -1;
            }
            info!("Rebound retained controller feedback after arrival [{controller_number}]");
            return slot.id;
        }

        let Some(id) = self.mask.acquire() else {
            return -1;
        };

        let gamepad_id = GamepadId {
            global_index: id as i32,
            client_relative_index: index as u8,
        };
        if let Err(reason) = platform.alloc_gamepad(gamepad_id, &arrival, feedback.clone()) {
            warn!(controller_number, %reason, "Failed to allocate virtual gamepad");
            self.mask.release(id as i32);
            return -1;
        }

        slot.id = id as i32;
        slot.id
    }

    pub fn arrival(
        &mut self,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        feedback: &FeedbackSender,
        controller_number: u8,
        arrival: GamepadArrival,
    ) {
        if !config.gamepads_enabled() {
            return;
        }
        self.alloc_gamepad(platform, feedback, i32::from(controller_number), arrival);
    }

    pub fn multi_controller(
        &mut self,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        feedback: &FeedbackSender,
        packet: &MultiControllerPacket,
        now: Instant,
    ) {
        if !config.gamepads_enabled() {
            return;
        }

        let controller_number = i32::from(packet.controller_number);
        let Some(index) = client_index(controller_number) else {
            warn!(controller_number, "ControllerNumber out of range");
            return;
        };

        let active = i32::from(packet.active_gamepad_mask) & (1 << index) != 0;
        let allocated = self.slots[index].id >= 0;

        if active && !allocated {
            if self.alloc_gamepad(
                platform,
                feedback,
                controller_number,
                GamepadArrival::default(),
            ) < 0
            {
                return;
            }
        } else if !active && allocated {
            let id = self.slots[index].id;
            free_gamepad(platform, &self.mask, id);
            self.slots[index].id = -1;
            return;
        }

        let slot = &mut self.slots[index];
        if slot.id < 0 {
            warn!(controller_number, "ControllerNumber not allocated");
            return;
        }

        let mut gamepad_state = GamepadState {
            button_flags: u32::from(packet.button_flags) | (u32::from(packet.button_flags2) << 16),
            lt: packet.left_trigger,
            rt: packet.right_trigger,
            ls_x: packet.left_stick_x,
            ls_y: packet.left_stick_y,
            rs_x: packet.right_stick_x,
            rs_y: packet.right_stick_y,
        };

        let button_flags_new = gamepad_state.button_flags;
        match slot.back_button_state {
            BackButtonState::Up => {
                if BACK & button_flags_new == 0 {
                    slot.back_button_state = BackButtonState::None;
                }
                gamepad_state.button_flags &= !BACK;
            }
            BackButtonState::None => {}
        }

        let changed = gamepad_state.button_flags ^ slot.state.button_flags;
        let button_flags_new = gamepad_state.button_flags;

        if BACK & changed != 0 {
            if BACK & button_flags_new != 0 {
                if let Some(timeout) = config.back_button_timeout {
                    slot.press_home_due = Some(now + timeout);
                }
            } else if slot.press_home_due.is_some() {
                slot.press_home_due = None;
            }
        }

        platform.gamepad_update(slot.id, &gamepad_state);
        slot.state = gamepad_state;
    }

    pub fn touch(
        &self,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        packet: &ControllerTouchPacket,
    ) {
        if !config.gamepads_enabled() {
            return;
        }
        let Some(gamepad_id) = self.lookup(packet.controller_number) else {
            return;
        };

        platform.gamepad_touch(&GamepadTouch {
            id: gamepad_id,
            event_type: packet.event_type,
            pointer_id: packet.pointer_id,
            x: clamp(packet.x, 0.0, 1.0),
            y: clamp(packet.y, 0.0, 1.0),
            pressure: clamp(packet.pressure, 0.0, 1.0),
        });
    }

    pub fn motion(
        &self,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        packet: &ControllerMotionPacket,
    ) {
        if !config.gamepads_enabled() {
            return;
        }
        let Some(gamepad_id) = self.lookup(packet.controller_number) else {
            return;
        };

        platform.gamepad_motion(&GamepadMotion {
            id: gamepad_id,
            motion_type: packet.motion_type,
            x: packet.x,
            y: packet.y,
            z: packet.z,
        });
    }

    pub fn battery(
        &self,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        packet: &ControllerBatteryPacket,
    ) {
        if !config.gamepads_enabled() {
            return;
        }
        let Some(gamepad_id) = self.lookup(packet.controller_number) else {
            return;
        };

        platform.gamepad_battery(&GamepadBattery {
            id: gamepad_id,
            state: packet.battery_state,
            percentage: packet.battery_percentage,
        });
    }

    pub fn poll(&mut self, platform: &mut dyn InputPlatform, now: Instant) {
        for slot in &mut self.slots {
            if let Some(due) = slot.press_home_due
                && due <= now
            {
                slot.press_home_due = None;
                slot.back_button_state = BackButtonState::Up;
                slot.state.button_flags &= !BACK;
                if slot.id >= 0 {
                    platform.gamepad_update(slot.id, &slot.state);
                }

                slot.state.button_flags |= HOME;
                if slot.id >= 0 {
                    platform.gamepad_update(slot.id, &slot.state);
                }
                slot.release_home_due = Some(now + HOME_HOLD_DURATION);
            }

            if let Some(due) = slot.release_home_due
                && due <= now
            {
                slot.release_home_due = None;
                slot.state.button_flags &= !HOME;
                if slot.id >= 0 {
                    platform.gamepad_update(slot.id, &slot.state);
                }
            }
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.slots
            .iter()
            .flat_map(|slot| [slot.press_home_due, slot.release_home_due])
            .flatten()
            .min()
    }

    pub fn reset(&mut self, platform: &mut dyn InputPlatform) {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            slot.press_home_due = None;
            if slot.id >= 0 {
                platform.gamepad_update(slot.id, &GamepadState::default());
                platform.gamepad_touch(&GamepadTouch {
                    id: GamepadId {
                        global_index: slot.id,
                        client_relative_index: index as u8,
                    },
                    event_type: LI_TOUCH_EVENT_CANCEL_ALL,
                    pointer_id: 0,
                    x: 0.0,
                    y: 0.0,
                    pressure: 0.0,
                });
            }
            slot.state = GamepadState::default();
            slot.back_button_state = BackButtonState::None;
        }
    }

    pub fn rebind_all(&mut self, platform: &mut dyn InputPlatform, feedback: &FeedbackSender) {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.id < 0 {
                continue;
            }
            let gamepad_id = GamepadId {
                global_index: slot.id,
                client_relative_index: index as u8,
            };
            if platform
                .rebind_gamepad(gamepad_id, feedback.clone())
                .is_err()
            {
                self.mask.release(slot.id);
                slot.id = -1;
            }
        }
    }

    pub fn destroy_all(&mut self, platform: &mut dyn InputPlatform) {
        for slot in &mut self.slots {
            slot.press_home_due = None;
            slot.release_home_due = None;
            if slot.id >= 0 {
                free_gamepad(platform, &self.mask, slot.id);
                slot.id = -1;
            }
            slot.state = GamepadState::default();
            slot.back_button_state = BackButtonState::None;
        }
    }

    fn lookup(&self, controller_number: u8) -> Option<GamepadId> {
        let Some(index) = client_index(i32::from(controller_number)) else {
            warn!(controller_number, "ControllerNumber out of range");
            return None;
        };
        let slot = &self.slots[index];
        if slot.id < 0 {
            warn!(controller_number, "ControllerNumber not allocated");
            return None;
        }
        Some(GamepadId {
            global_index: slot.id,
            client_relative_index: controller_number,
        })
    }
}
