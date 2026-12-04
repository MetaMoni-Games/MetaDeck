use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MAP_VIRTUAL_KEY_TYPE, MAPVK_VK_TO_VSC,
    MAPVK_VK_TO_VSC_EX, MapVirtualKeyW, VIRTUAL_KEY, VK_APPS, VK_DELETE, VK_DIVIDE, VK_DOWN,
    VK_END, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_NEXT, VK_PAUSE, VK_PRIOR, VK_RCONTROL,
    VK_RIGHT, VK_RMENU, VK_RWIN, VK_UP,
};

use crate::key_layout;
use crate::moonlight::SS_KBE_FLAG_NON_NORMALIZED;

const EXTENDED_PREFIX_MASK: u32 = 0xFF00;
const EXTENDED_PREFIX: u32 = 0xE000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardEvent {
    pub key_code: u16,
    pub pressed: bool,
    pub extended: bool,
    pub uses_normalized_key_code: bool,
    pub prefer_native_scan_code: bool,
}

impl KeyboardEvent {
    pub fn from_platform(
        modcode: u16,
        release: bool,
        flags: u8,
        extended: bool,
        always_send_scancodes: bool,
    ) -> Self {
        Self {
            key_code: modcode,
            pressed: !release,
            extended,
            uses_normalized_key_code: flags & SS_KBE_FLAG_NON_NORMALIZED == 0,
            prefer_native_scan_code: always_send_scancodes,
        }
    }
}

#[derive(Clone, Copy)]
pub struct KeyLookup {
    pub map_virtual_key: fn(u32, MAP_VIRTUAL_KEY_TYPE) -> u32,
}

fn map_virtual_key_win32(code: u32, map_type: MAP_VIRTUAL_KEY_TYPE) -> u32 {
    unsafe { MapVirtualKeyW(code, map_type) }
}

pub const WIN32_KEY_LOOKUP: KeyLookup = KeyLookup {
    map_virtual_key: map_virtual_key_win32,
};

pub fn is_listed_extended_key(key_code: u16) -> bool {
    matches!(
        VIRTUAL_KEY(key_code),
        VK_LWIN
            | VK_RWIN
            | VK_RMENU
            | VK_RCONTROL
            | VK_INSERT
            | VK_DELETE
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_UP
            | VK_DOWN
            | VK_LEFT
            | VK_RIGHT
            | VK_DIVIDE
            | VK_APPS
    )
}

pub fn extended_key(key_code: u16, lookup: &KeyLookup) -> bool {
    if is_listed_extended_key(key_code) {
        return true;
    }
    (lookup.map_virtual_key)(u32::from(key_code), MAPVK_VK_TO_VSC_EX) & EXTENDED_PREFIX_MASK
        == EXTENDED_PREFIX
}

pub fn can_map_virtual_key_to_scan_code(key_code: u16) -> bool {
    let key = VIRTUAL_KEY(key_code);
    key != VK_LWIN && key != VK_RWIN && key != VK_PAUSE
}

pub fn keyboard_input(event: &KeyboardEvent, lookup: &KeyLookup) -> INPUT {
    let mut virtual_key = event.key_code;
    let mut scan_code = 0u16;
    let mut flags = 0u32;

    if event.uses_normalized_key_code {
        scan_code = key_layout::us_english_scan_code(event.key_code);
    } else if event.prefer_native_scan_code && can_map_virtual_key_to_scan_code(event.key_code) {
        scan_code = (lookup.map_virtual_key)(u32::from(event.key_code), MAPVK_VK_TO_VSC) as u16;
    }
    if scan_code != 0 {
        virtual_key = 0;
        flags |= KEYEVENTF_SCANCODE.0;
    }
    if event.extended || extended_key(event.key_code, lookup) {
        flags |= KEYEVENTF_EXTENDEDKEY.0;
    }
    if !event.pressed {
        flags |= KEYEVENTF_KEYUP.0;
    }
    keyboard_record(virtual_key, scan_code, flags)
}

fn keyboard_record(virtual_key: u16, scan_code: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(virtual_key),
                wScan: scan_code,
                dwFlags: KEYBD_EVENT_FLAGS(flags),
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

pub fn text_inputs(text: &str) -> Vec<INPUT> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut inputs = Vec::with_capacity(units.len() * 2);
    for unit in &units {
        inputs.push(keyboard_record(0, *unit, KEYEVENTF_UNICODE.0));
    }
    for unit in &units {
        inputs.push(keyboard_record(
            0,
            *unit,
            KEYEVENTF_UNICODE.0 | KEYEVENTF_KEYUP.0,
        ));
    }
    inputs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_prefix(_code: u32, _map_type: MAP_VIRTUAL_KEY_TYPE) -> u32 {
        0
    }

    fn fake_scan_codes(code: u32, map_type: MAP_VIRTUAL_KEY_TYPE) -> u32 {
        if map_type == MAPVK_VK_TO_VSC_EX {
            return match code {
                0xB3 => 0xE022,
                _ => 0x0030,
            };
        }
        match code {
            0xBA => 0x28,
            0x41 => 0x1E,
            _ => 0,
        }
    }

    const PLAIN: KeyLookup = KeyLookup {
        map_virtual_key: no_prefix,
    };
    const FAKE: KeyLookup = KeyLookup {
        map_virtual_key: fake_scan_codes,
    };
    const SCAN: u32 = KEYEVENTF_SCANCODE.0;
    const EXT: u32 = KEYEVENTF_EXTENDEDKEY.0;
    const UP: u32 = KEYEVENTF_KEYUP.0;

    fn event(
        key_code: u16,
        pressed: bool,
        extended: bool,
        normalized: bool,
        native: bool,
    ) -> KeyboardEvent {
        KeyboardEvent {
            key_code,
            pressed,
            extended,
            uses_normalized_key_code: normalized,
            prefer_native_scan_code: native,
        }
    }

    fn fields(input: &INPUT) -> (u16, u16, u32) {
        assert_eq!(input.r#type, INPUT_KEYBOARD);
        let keyboard = unsafe { input.Anonymous.ki };
        (keyboard.wVk.0, keyboard.wScan, keyboard.dwFlags.0)
    }

    #[test]
    fn normalized_key_uses_the_us_english_table() {
        let input = keyboard_input(&event(0x41, true, false, true, true), &PLAIN);
        assert_eq!(fields(&input), (0, 30, SCAN));
    }

    #[test]
    fn release_adds_keyup() {
        let input = keyboard_input(&event(0x41, false, false, true, false), &PLAIN);
        assert_eq!(fields(&input), (0, 30, SCAN | UP));
    }

    #[test]
    fn normalized_key_without_table_entry_is_sent_as_virtual_key() {
        let input = keyboard_input(&event(0x13, true, false, true, true), &PLAIN);
        assert_eq!(fields(&input), (0x13, 0, 0));
    }

    #[test]
    fn non_normalized_key_without_native_preference_is_sent_as_virtual_key() {
        let input = keyboard_input(&event(0xBA, true, false, false, false), &FAKE);
        assert_eq!(fields(&input), (0xBA, 0, 0));
    }

    #[test]
    fn non_normalized_key_with_native_preference_uses_map_virtual_key() {
        let input = keyboard_input(&event(0xBA, true, false, false, true), &FAKE);
        assert_eq!(fields(&input), (0, 0x28, SCAN));
    }

    #[test]
    fn native_scan_code_is_not_used_for_windows_and_pause_keys() {
        for key in [VK_LWIN.0, VK_RWIN.0, VK_PAUSE.0] {
            assert!(!can_map_virtual_key_to_scan_code(key));
        }
        assert!(can_map_virtual_key_to_scan_code(0x41));
        let input = keyboard_input(&event(VK_PAUSE.0, true, false, false, true), &FAKE);
        assert_eq!(fields(&input).1, 0);
    }

    #[test]
    fn unmapped_native_key_stays_a_virtual_key() {
        let input = keyboard_input(&event(0x42, true, false, false, true), &FAKE);
        assert_eq!(fields(&input), (0x42, 0, 0));
    }

    #[test]
    fn listed_keys_are_extended_regardless_of_scan_code_lookup() {
        for key in [
            VK_LWIN,
            VK_RWIN,
            VK_RMENU,
            VK_RCONTROL,
            VK_INSERT,
            VK_DELETE,
            VK_HOME,
            VK_END,
            VK_PRIOR,
            VK_NEXT,
            VK_UP,
            VK_DOWN,
            VK_LEFT,
            VK_RIGHT,
            VK_DIVIDE,
            VK_APPS,
        ] {
            assert!(extended_key(key.0, &PLAIN), "key {:#x}", key.0);
        }
    }

    #[test]
    fn other_keys_are_extended_when_windows_reports_the_e0_prefix() {
        assert!(extended_key(0xB3, &FAKE));
        assert!(!extended_key(0x41, &FAKE));
        assert!(!extended_key(0x41, &PLAIN));
    }

    #[test]
    fn extended_flag_is_added_for_listed_keys_and_client_hints() {
        let left = keyboard_input(&event(VK_LEFT.0, true, false, true, false), &PLAIN);
        assert_eq!(fields(&left), (0, 75, SCAN | EXT));
        let numpad_enter = keyboard_input(&event(0x0D, true, true, true, false), &PLAIN);
        assert_eq!(fields(&numpad_enter), (0, 28, SCAN | EXT));
        let hinted_virtual_key = keyboard_input(&event(0x13, false, true, true, false), &PLAIN);
        assert_eq!(fields(&hinted_virtual_key), (0x13, 0, EXT | UP));
    }

    #[test]
    fn platform_flags_select_normalization() {
        let normalized = KeyboardEvent::from_platform(0x41, false, 0, false, true);
        assert!(normalized.pressed && normalized.uses_normalized_key_code);
        assert!(normalized.prefer_native_scan_code);
        let raw = KeyboardEvent::from_platform(0x41, true, SS_KBE_FLAG_NON_NORMALIZED, true, false);
        assert!(!raw.pressed && !raw.uses_normalized_key_code && raw.extended);
        assert!(!raw.prefer_native_scan_code);
    }

    #[test]
    fn text_is_sent_as_all_downs_then_all_ups() {
        let inputs = text_inputs("ab");
        let sequence: Vec<(u16, u32)> = inputs
            .iter()
            .map(|input| (fields(input).1, fields(input).2))
            .collect();
        let down = KEYEVENTF_UNICODE.0;
        let up = KEYEVENTF_UNICODE.0 | UP;
        assert_eq!(
            sequence,
            vec![(0x61, down), (0x62, down), (0x61, up), (0x62, up)]
        );
        assert_eq!(fields(&inputs[0]).0, 0);
    }

    #[test]
    fn text_handles_hangul_and_surrogate_pairs() {
        assert_eq!(text_inputs("한").len(), 2);
        let astral = text_inputs("😀");
        assert_eq!(astral.len(), 4);
        assert_eq!(fields(&astral[0]).1, 0xD83D);
        assert_eq!(fields(&astral[1]).1, 0xDE00);
        assert_eq!(fields(&astral[2]).1, 0xD83D);
    }

    #[test]
    fn empty_text_produces_no_input() {
        assert!(text_inputs("").is_empty());
    }

    #[test]
    fn this_machine_reports_the_e0_prefix_for_the_windows_key() {
        let raw = (WIN32_KEY_LOOKUP.map_virtual_key)(u32::from(VK_LWIN.0), MAPVK_VK_TO_VSC_EX);
        assert_eq!(raw & EXTENDED_PREFIX_MASK, EXTENDED_PREFIX);
    }
}
