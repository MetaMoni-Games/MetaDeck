use meta_deck_platform::GamepadState;
use meta_deck_platform::buttons;
use vigem_client::{XButtons, XGamepad};

pub fn x360_buttons(flags: u32) -> u16 {
    let mapping = [
        (buttons::DPAD_UP, XButtons::UP),
        (buttons::DPAD_DOWN, XButtons::DOWN),
        (buttons::DPAD_LEFT, XButtons::LEFT),
        (buttons::DPAD_RIGHT, XButtons::RIGHT),
        (buttons::START, XButtons::START),
        (buttons::BACK, XButtons::BACK),
        (buttons::LEFT_STICK, XButtons::LTHUMB),
        (buttons::RIGHT_STICK, XButtons::RTHUMB),
        (buttons::LEFT_BUTTON, XButtons::LB),
        (buttons::RIGHT_BUTTON, XButtons::RB),
        (buttons::HOME | buttons::MISC_BUTTON, XButtons::GUIDE),
        (buttons::A, XButtons::A),
        (buttons::B, XButtons::B),
        (buttons::X, XButtons::X),
        (buttons::Y, XButtons::Y),
    ];
    let mut result = 0u16;
    for (flag, x360_button) in mapping {
        if flags & flag != 0 {
            result |= x360_button;
        }
    }
    result
}

pub fn x360_gamepad(state: &GamepadState) -> XGamepad {
    XGamepad {
        buttons: XButtons(x360_buttons(state.button_flags)),
        left_trigger: state.lt,
        right_trigger: state.rt,
        thumb_lx: state.ls_x,
        thumb_ly: state.ls_y,
        thumb_rx: state.rs_x,
        thumb_ry: state.rs_y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_button_maps_to_its_xinput_bit() {
        let cases = [
            (buttons::DPAD_UP, 0x0001),
            (buttons::DPAD_DOWN, 0x0002),
            (buttons::DPAD_LEFT, 0x0004),
            (buttons::DPAD_RIGHT, 0x0008),
            (buttons::START, 0x0010),
            (buttons::BACK, 0x0020),
            (buttons::LEFT_STICK, 0x0040),
            (buttons::RIGHT_STICK, 0x0080),
            (buttons::LEFT_BUTTON, 0x0100),
            (buttons::RIGHT_BUTTON, 0x0200),
            (buttons::HOME, 0x0400),
            (buttons::A, 0x1000),
            (buttons::B, 0x2000),
            (buttons::X, 0x4000),
            (buttons::Y, 0x8000),
        ];
        for (flag, expected) in cases {
            assert_eq!(x360_buttons(flag), expected, "flag {flag:#x}");
        }
    }

    #[test]
    fn misc_button_acts_as_guide() {
        assert_eq!(x360_buttons(buttons::MISC_BUTTON), 0x0400);
        assert_eq!(x360_buttons(buttons::HOME | buttons::MISC_BUTTON), 0x0400);
    }

    #[test]
    fn buttons_without_an_x360_equivalent_are_dropped() {
        let unmapped = buttons::PADDLE1
            | buttons::PADDLE2
            | buttons::PADDLE3
            | buttons::PADDLE4
            | buttons::TOUCHPAD_BUTTON;
        assert_eq!(x360_buttons(unmapped), 0);
    }

    #[test]
    fn combined_flags_or_together() {
        assert_eq!(
            x360_buttons(buttons::A | buttons::DPAD_UP | buttons::RIGHT_BUTTON),
            0x1000 | 0x0001 | 0x0200
        );
        assert_eq!(x360_buttons(0), 0);
    }

    #[test]
    fn gamepad_report_copies_triggers_and_sticks_unchanged() {
        let state = GamepadState {
            button_flags: buttons::A,
            lt: 12,
            rt: 250,
            ls_x: -32768,
            ls_y: 32767,
            rs_x: 123,
            rs_y: -456,
        };
        let report = x360_gamepad(&state);
        assert_eq!(report.buttons.raw, 0x1000);
        assert_eq!(report.left_trigger, 12);
        assert_eq!(report.right_trigger, 250);
        assert_eq!(report.thumb_lx, -32768);
        assert_eq!(report.thumb_ly, 32767);
        assert_eq!(report.thumb_rx, 123);
        assert_eq!(report.thumb_ry, -456);
    }
}
