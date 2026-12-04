use std::collections::BTreeMap;
use std::time::Instant;

use meta_deck_platform::InputPlatform;
use tracing::debug;

use crate::input::config::InputConfig;
use crate::input::event::InputEvent;
use crate::input::packet::{
    KeyboardPacket, MODIFIER_ALT, MODIFIER_CTRL, MODIFIER_EXTENDED, MODIFIER_SHIFT,
};

const VKEY_SHIFT: u16 = 0x10;
const VKEY_LSHIFT: u16 = 0xA0;
const VKEY_RSHIFT: u16 = 0xA1;
const VKEY_CONTROL: u16 = 0x11;
const VKEY_LCONTROL: u16 = 0xA2;
const VKEY_RCONTROL: u16 = 0xA3;
const VKEY_MENU: u16 = 0x12;
const VKEY_LMENU: u16 = 0xA4;
const VKEY_RMENU: u16 = 0xA5;

const VK_F1: u16 = 0x70;
const VK_F13: u16 = 0x7C;
const VKEY_N: u16 = 0x4E;

const SHORTCUT_CTRL: u32 = 0x1;
const SHORTCUT_ALT: u32 = 0x2;
const SHORTCUT_SHIFT: u32 = 0x4;
const SHORTCUT_ALL: u32 = SHORTCUT_CTRL | SHORTCUT_ALT | SHORTCUT_SHIFT;

#[derive(Debug, Clone, Copy, Default)]
struct ModifierState {
    generic_pressed: bool,
    left_pressed: bool,
    right_pressed: bool,
}

impl ModifierState {
    fn any_pressed(&self) -> bool {
        self.generic_pressed || self.left_pressed || self.right_pressed
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct KeyPressState {
    pressed: bool,
    extended: bool,
}

#[derive(Debug, Clone, Copy)]
struct KeyRepeat {
    due: Instant,
    key_code: u16,
    flags: u8,
    synthetic_modifiers: u8,
}

#[derive(Debug, Default)]
pub struct KeyboardState {
    key_press: BTreeMap<u32, KeyPressState>,
    repeat: Option<KeyRepeat>,
}

#[derive(Debug, Default)]
pub struct ClientKeys {
    shift_keys: ModifierState,
    control_keys: ModifierState,
    alt_keys: ModifierState,
    shortcut_flags: u32,
}

fn make_kpid(vk: u16, flags: u8) -> u32 {
    (u32::from(vk) << 8) | u32::from(flags)
}

fn vk_from_kpid(kpid: u32) -> u16 {
    (kpid >> 8) as u16
}

fn flags_from_kpid(kpid: u32) -> u8 {
    (kpid & 0xFF) as u8
}

fn is_modifier(key_code: u16) -> bool {
    matches!(
        key_code,
        VKEY_SHIFT
            | VKEY_LSHIFT
            | VKEY_RSHIFT
            | VKEY_CONTROL
            | VKEY_LCONTROL
            | VKEY_RCONTROL
            | VKEY_MENU
            | VKEY_LMENU
            | VKEY_RMENU
    )
}

fn emit_keyboard_update(
    platform: &mut dyn InputPlatform,
    key_code: u16,
    release: bool,
    flags: u8,
    extended: bool,
) {
    platform.keyboard_update(key_code, release, flags, extended);
}

fn send_key_and_modifiers(
    platform: &mut dyn InputPlatform,
    config: &InputConfig,
    key_code: u16,
    release: bool,
    flags: u8,
    synthetic_modifiers: u8,
    extended: bool,
) {
    if !release {
        if synthetic_modifiers & MODIFIER_SHIFT != 0 {
            emit_keyboard_update(platform, VKEY_SHIFT, false, flags, false);
        }
        if synthetic_modifiers & MODIFIER_CTRL != 0 {
            emit_keyboard_update(platform, VKEY_CONTROL, false, flags, false);
        }
        if synthetic_modifiers & MODIFIER_ALT != 0 {
            emit_keyboard_update(platform, VKEY_MENU, false, flags, false);
        }
    }

    let mapped = config.map_keycode(key_code as i16) as u16;
    emit_keyboard_update(platform, mapped, release, flags, extended);

    if !release {
        if synthetic_modifiers & MODIFIER_SHIFT != 0 {
            emit_keyboard_update(platform, VKEY_SHIFT, true, flags, false);
        }
        if synthetic_modifiers & MODIFIER_CTRL != 0 {
            emit_keyboard_update(platform, VKEY_CONTROL, true, flags, false);
        }
        if synthetic_modifiers & MODIFIER_ALT != 0 {
            emit_keyboard_update(platform, VKEY_MENU, true, flags, false);
        }
    }
}

fn apply_shortcut(key_code: u16, events: &mut Vec<InputEvent>) -> bool {
    debug!(key_code = format_args!("{key_code:#04x}"), "Apply shortcut");

    if (VK_F1..=VK_F13).contains(&key_code) {
        events.push(InputEvent::SwitchDisplay(u32::from(key_code - VK_F1)));
        return true;
    }

    if key_code == VKEY_N {
        events.push(InputEvent::ToggleCursor);
        return true;
    }

    false
}

impl KeyboardState {
    pub fn handle(
        &mut self,
        client: &mut ClientKeys,
        platform: &mut dyn InputPlatform,
        config: &InputConfig,
        packet: &KeyboardPacket,
        now: Instant,
        events: &mut Vec<InputEvent>,
    ) {
        if !config.keyboard {
            return;
        }

        let release = packet.release;
        let key_code = (packet.key_code & 0x00FF) as u16;

        client.update_modifier_state(key_code, release);

        let mut modifiers = i32::from(packet.modifiers);
        if config.key_rightalt_to_key_win
            && client.alt_keys.right_pressed
            && !client.alt_keys.left_pressed
        {
            modifiers &= !i32::from(MODIFIER_ALT);
        }

        let mut synthetic_modifiers = 0u8;
        if !release && !is_modifier(key_code) {
            if client.shortcut_flags & SHORTCUT_SHIFT == 0
                && modifiers & i32::from(MODIFIER_SHIFT) != 0
            {
                synthetic_modifiers |= MODIFIER_SHIFT;
            }
            if client.shortcut_flags & SHORTCUT_CTRL == 0
                && modifiers & i32::from(MODIFIER_CTRL) != 0
            {
                synthetic_modifiers |= MODIFIER_CTRL;
            }
            if client.shortcut_flags & SHORTCUT_ALT == 0 && modifiers & i32::from(MODIFIER_ALT) != 0
            {
                synthetic_modifiers |= MODIFIER_ALT;
            }
        }

        let kpid = make_kpid(key_code, packet.flags);
        let mut state = self.key_press.get(&kpid).copied().unwrap_or_default();

        if !state.pressed {
            if release {
                return;
            }

            if client.shortcut_flags == SHORTCUT_ALL && apply_shortcut(key_code, events) {
                return;
            }

            state.extended = modifiers & i32::from(MODIFIER_EXTENDED) != 0;

            self.repeat = None;
            if !config.key_repeat_delay.is_zero() {
                self.repeat = Some(KeyRepeat {
                    due: now + config.key_repeat_delay,
                    key_code,
                    flags: packet.flags,
                    synthetic_modifiers,
                });
            }
        } else if !release {
            return;
        }

        state.pressed = !release;
        self.key_press.insert(kpid, state);

        send_key_and_modifiers(
            platform,
            config,
            key_code,
            release,
            packet.flags,
            synthetic_modifiers,
            state.extended,
        );

        client.update_shortcut_flags(key_code, release);
    }

    pub fn poll(&mut self, platform: &mut dyn InputPlatform, config: &InputConfig, now: Instant) {
        let Some(repeat) = self.repeat else {
            return;
        };
        if repeat.due > now {
            return;
        }

        let state = self
            .key_press
            .get(&make_kpid(repeat.key_code, repeat.flags))
            .copied()
            .unwrap_or_default();
        if !state.pressed {
            self.repeat = None;
            return;
        }

        send_key_and_modifiers(
            platform,
            config,
            repeat.key_code,
            false,
            repeat.flags,
            repeat.synthetic_modifiers,
            state.extended,
        );

        self.repeat = Some(KeyRepeat {
            due: now + config.key_repeat_period,
            ..repeat
        });
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        self.repeat.map(|repeat| repeat.due)
    }

    pub fn cancel_repeat(&mut self) {
        self.repeat = None;
    }

    pub fn release_all(&mut self, platform: &mut dyn InputPlatform, config: &InputConfig) {
        for (kpid, state) in &mut self.key_press {
            if state.pressed {
                let mapped = config.map_keycode((vk_from_kpid(*kpid) & 0x00FF) as i16) as u16;
                emit_keyboard_update(
                    platform,
                    mapped,
                    true,
                    flags_from_kpid(*kpid),
                    state.extended,
                );
                state.pressed = false;
            }
        }
    }
}

impl ClientKeys {
    fn update_modifier_state(&mut self, key_code: u16, release: bool) {
        let pressed = !release;
        match key_code {
            VKEY_SHIFT => self.shift_keys.generic_pressed = pressed,
            VKEY_LSHIFT => self.shift_keys.left_pressed = pressed,
            VKEY_RSHIFT => self.shift_keys.right_pressed = pressed,
            VKEY_CONTROL => self.control_keys.generic_pressed = pressed,
            VKEY_LCONTROL => self.control_keys.left_pressed = pressed,
            VKEY_RCONTROL => self.control_keys.right_pressed = pressed,
            VKEY_MENU => self.alt_keys.generic_pressed = pressed,
            VKEY_LMENU => self.alt_keys.left_pressed = pressed,
            VKEY_RMENU => self.alt_keys.right_pressed = pressed,
            _ => {}
        }
    }

    fn update_shortcut_flags(&mut self, key_code: u16, release: bool) {
        match key_code {
            VKEY_SHIFT | VKEY_LSHIFT | VKEY_RSHIFT => {
                if release {
                    if !self.shift_keys.any_pressed() {
                        self.shortcut_flags &= !SHORTCUT_SHIFT;
                    }
                } else {
                    self.shortcut_flags |= SHORTCUT_SHIFT;
                }
            }
            VKEY_CONTROL | VKEY_LCONTROL | VKEY_RCONTROL => {
                if release {
                    if !self.control_keys.any_pressed() {
                        self.shortcut_flags &= !SHORTCUT_CTRL;
                    }
                } else {
                    self.shortcut_flags |= SHORTCUT_CTRL;
                }
            }
            VKEY_MENU | VKEY_LMENU | VKEY_RMENU => {
                if release {
                    if !self.alt_keys.any_pressed() {
                        self.shortcut_flags &= !SHORTCUT_ALT;
                    }
                } else {
                    self.shortcut_flags |= SHORTCUT_ALT;
                }
            }
            _ => {}
        }
    }
}
