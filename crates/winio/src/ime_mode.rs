use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::Ime::{
    IME_CMODE_CHARCODE, IME_CMODE_EUDC, IME_CMODE_FIXED, IME_CMODE_FULLSHAPE,
    IME_CMODE_HANJACONVERT, IME_CMODE_KATAKANA, IME_CMODE_NATIVE, IME_CMODE_NOCONVERSION,
    IME_CMODE_RESERVED, IME_CMODE_ROMAN, IME_CMODE_SOFTKBD, IME_CMODE_SYMBOL, ImmGetDefaultIMEWnd,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_IME_CONTROL,
};

use crate::keyboard::{KeyboardEvent, WIN32_KEY_LOOKUP, keyboard_input};
use crate::send_input::send_inputs;

pub const VK_IME_OFF: u16 = 0x1A;
pub const HAN_ENG_KEY: u16 = 0xA5;
pub const REPLY_TIMEOUT_MS: u32 = 200;
pub const SWITCH_POLL_MS: u64 = 10;
pub const SWITCH_POLLS: u32 = 15;
const IMC_GETCONVERSIONMODE: u32 = 0x0001;
const IMC_GETOPENSTATUS: u32 = 0x0005;
const CONVERSION_BITS: u32 = IME_CMODE_NATIVE.0
    | IME_CMODE_KATAKANA.0
    | IME_CMODE_FULLSHAPE.0
    | IME_CMODE_ROMAN.0
    | IME_CMODE_CHARCODE.0
    | IME_CMODE_HANJACONVERT.0
    | IME_CMODE_SOFTKBD.0
    | IME_CMODE_NOCONVERSION.0
    | IME_CMODE_EUDC.0
    | IME_CMODE_SYMBOL.0
    | IME_CMODE_FIXED.0
    | IME_CMODE_RESERVED.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImeMode {
    pub open: bool,
    pub conversion: usize,
}

impl ImeMode {
    pub fn readable(self) -> bool {
        self.conversion & !(CONVERSION_BITS as usize) == 0
    }

    pub fn types_native(self) -> bool {
        self.open && self.conversion & IME_CMODE_NATIVE.0 as usize != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadFailure {
    NoFocusWindow,
    NoInputMethodWindow,
    NoAnswer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LatinSwitch {
    Switched { from: ImeMode, polls: u32 },
    AlreadyLatin { mode: ImeMode },
    StillNative { from: ImeMode },
    NotFollowed { from: ImeMode },
    Unreadable { mode: ImeMode },
    Failed(ReadFailure),
}

pub trait InputMethod {
    fn mode(&mut self) -> Result<ImeMode, ReadFailure>;
    fn toggle(&mut self);
    fn pause(&mut self);
}

pub fn switch_to_latin(input_method: &mut impl InputMethod) -> LatinSwitch {
    let from = match input_method.mode() {
        Ok(mode) => mode,
        Err(failure) => return LatinSwitch::Failed(failure),
    };
    if !from.readable() {
        return LatinSwitch::Unreadable { mode: from };
    }
    if !from.types_native() {
        return LatinSwitch::AlreadyLatin { mode: from };
    }
    input_method.toggle();
    let mut moved = false;
    for polls in 1..=SWITCH_POLLS {
        input_method.pause();
        if let Ok(mode) = input_method.mode() {
            moved |= mode != from;
            if mode.readable() && !mode.types_native() {
                return LatinSwitch::Switched { from, polls };
            }
        }
    }
    if moved {
        return LatinSwitch::StillNative { from };
    }
    input_method.toggle();
    LatinSwitch::NotFollowed { from }
}

fn ime_control(ime: HWND, command: u32, value: usize) -> Option<usize> {
    let mut reply = 0usize;
    let answered = unsafe {
        SendMessageTimeoutW(
            ime,
            WM_IME_CONTROL,
            WPARAM(command as usize),
            LPARAM(value as isize),
            SMTO_ABORTIFHUNG,
            REPLY_TIMEOUT_MS,
            Some(&mut reply),
        )
    };
    (answered.0 != 0).then_some(reply)
}

pub fn window_mode(window: HWND) -> Result<ImeMode, ReadFailure> {
    if window.is_invalid() {
        return Err(ReadFailure::NoFocusWindow);
    }
    let ime = unsafe { ImmGetDefaultIMEWnd(window) };
    if ime.is_invalid() {
        return Err(ReadFailure::NoInputMethodWindow);
    }
    let open = ime_control(ime, IMC_GETOPENSTATUS, 0).ok_or(ReadFailure::NoAnswer)?;
    let conversion = ime_control(ime, IMC_GETCONVERSIONMODE, 0).ok_or(ReadFailure::NoAnswer)?;
    Ok(ImeMode {
        open: open != 0,
        conversion,
    })
}

pub fn focus_window() -> HWND {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..GUITHREADINFO::default()
    };
    if unsafe { GetGUIThreadInfo(0, &mut info) }.is_ok() && !info.hwndFocus.is_invalid() {
        return info.hwndFocus;
    }
    unsafe { GetForegroundWindow() }
}

pub fn window_class(window: HWND) -> String {
    let mut name = [0u16; 128];
    let length = unsafe { GetClassNameW(window, &mut name) }.max(0) as usize;
    String::from_utf16_lossy(&name[..length.min(name.len())])
}

pub struct FocusInputMethod {
    window: HWND,
    always_send_scancodes: bool,
}

impl FocusInputMethod {
    pub fn new(always_send_scancodes: bool) -> Self {
        Self {
            window: focus_window(),
            always_send_scancodes,
        }
    }

    pub fn class(&self) -> String {
        window_class(self.window)
    }
}

impl InputMethod for FocusInputMethod {
    fn mode(&mut self) -> Result<ImeMode, ReadFailure> {
        window_mode(self.window)
    }

    fn toggle(&mut self) {
        let inputs = [false, true].map(|release| {
            let event = KeyboardEvent::from_platform(
                HAN_ENG_KEY,
                release,
                0,
                false,
                self.always_send_scancodes,
            );
            keyboard_input(&event, &WIN32_KEY_LOOKUP)
        });
        send_inputs(&inputs, "submit the Han/Eng key for the IME off key");
    }

    fn pause(&mut self) {
        std::thread::sleep(Duration::from_millis(SWITCH_POLL_MS));
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::Input::Ime::IMC_SETCONVERSIONMODE;
    use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
    };
    use windows::core::w;

    use super::*;

    const KOREAN_LANGUAGE: usize = 0x0412;
    const IMC_SETOPENSTATUS: u32 = 0x0006;

    fn mode(open: bool, conversion: usize) -> ImeMode {
        ImeMode { open, conversion }
    }

    struct Fake {
        modes: Vec<Result<ImeMode, ReadFailure>>,
        reads: usize,
        toggles: u32,
        pauses: u32,
    }

    impl Fake {
        fn new(modes: Vec<Result<ImeMode, ReadFailure>>) -> Self {
            Self {
                modes,
                reads: 0,
                toggles: 0,
                pauses: 0,
            }
        }
    }

    impl InputMethod for Fake {
        fn mode(&mut self) -> Result<ImeMode, ReadFailure> {
            let index = self.reads.min(self.modes.len() - 1);
            self.reads += 1;
            self.modes[index]
        }

        fn toggle(&mut self) {
            self.toggles += 1;
        }

        fn pause(&mut self) {
            self.pauses += 1;
        }
    }

    #[test]
    fn hangul_needs_an_open_input_method_and_the_native_bit() {
        assert!(mode(true, 0x1).types_native());
        assert!(mode(true, 0x9).types_native());
        assert!(!mode(false, 0x9).types_native());
        assert!(!mode(false, 0x1).types_native());
        assert!(!mode(true, 0x0).types_native());
        assert!(!mode(true, 0x8).types_native());
    }

    #[test]
    fn a_conversion_value_with_unknown_bits_is_not_a_mode() {
        assert!(mode(true, 0x0).readable());
        assert!(mode(true, 0x9).readable());
        assert!(mode(true, 0xF000_0FFB).readable());
        assert!(!mode(true, 0xFFFF).readable());
        assert!(!mode(true, 0x4).readable());
        assert!(!mode(true, usize::MAX).readable());
    }

    #[test]
    fn a_window_in_hangul_gets_one_han_eng_key_and_is_watched_until_it_changes() {
        let mut by_conversion = Fake::new(vec![
            Ok(mode(true, 0x1)),
            Ok(mode(true, 0x1)),
            Ok(mode(true, 0x0)),
        ]);
        assert_eq!(
            switch_to_latin(&mut by_conversion),
            LatinSwitch::Switched {
                from: mode(true, 0x1),
                polls: 2
            }
        );
        assert_eq!((by_conversion.toggles, by_conversion.pauses), (1, 2));
        let mut by_open_status = Fake::new(vec![Ok(mode(true, 0x9)), Ok(mode(false, 0x9))]);
        assert_eq!(
            switch_to_latin(&mut by_open_status),
            LatinSwitch::Switched {
                from: mode(true, 0x9),
                polls: 1
            }
        );
        assert_eq!(by_open_status.toggles, 1);
    }

    #[test]
    fn a_window_that_types_latin_letters_gets_no_key() {
        for latin in [mode(false, 0x9), mode(true, 0x0), mode(false, 0x0)] {
            let mut fake = Fake::new(vec![Ok(latin)]);
            assert_eq!(
                switch_to_latin(&mut fake),
                LatinSwitch::AlreadyLatin { mode: latin }
            );
            assert_eq!((fake.toggles, fake.pauses, fake.reads), (0, 0, 1));
        }
    }

    #[test]
    fn a_window_whose_report_never_moves_gets_the_key_undone() {
        let mut fake = Fake::new(vec![Ok(mode(true, 0x1))]);
        assert_eq!(
            switch_to_latin(&mut fake),
            LatinSwitch::NotFollowed {
                from: mode(true, 0x1)
            }
        );
        assert_eq!((fake.toggles, fake.pauses), (2, SWITCH_POLLS));
    }

    #[test]
    fn a_window_whose_report_moves_but_stays_hangul_keeps_the_one_key() {
        let mut fake = Fake::new(vec![Ok(mode(true, 0x1)), Ok(mode(true, 0x9))]);
        assert_eq!(
            switch_to_latin(&mut fake),
            LatinSwitch::StillNative {
                from: mode(true, 0x1)
            }
        );
        assert_eq!(fake.toggles, 1);
    }

    #[test]
    fn an_unreadable_or_missing_input_method_gets_no_key() {
        let mut garbage = Fake::new(vec![Ok(mode(true, 0xFFFF))]);
        assert_eq!(
            switch_to_latin(&mut garbage),
            LatinSwitch::Unreadable {
                mode: mode(true, 0xFFFF)
            }
        );
        assert_eq!(garbage.toggles, 0);
        for failure in [
            ReadFailure::NoFocusWindow,
            ReadFailure::NoInputMethodWindow,
            ReadFailure::NoAnswer,
        ] {
            let mut fake = Fake::new(vec![Err(failure)]);
            assert_eq!(switch_to_latin(&mut fake), LatinSwitch::Failed(failure));
            assert_eq!(fake.toggles, 0);
        }
    }

    #[test]
    fn a_read_that_fails_while_waiting_does_not_count_as_switched() {
        let mut fake = Fake::new(vec![
            Ok(mode(true, 0x1)),
            Err(ReadFailure::NoAnswer),
            Ok(mode(true, 0xFFFF)),
            Ok(mode(true, 0x0)),
        ]);
        assert_eq!(
            switch_to_latin(&mut fake),
            LatinSwitch::Switched {
                from: mode(true, 0x1),
                polls: 3
            }
        );
    }

    #[test]
    fn no_window_is_reported_without_a_message() {
        assert_eq!(
            window_mode(HWND::default()),
            Err(ReadFailure::NoFocusWindow)
        );
    }

    #[test]
    fn the_mode_of_a_window_is_read_as_open_status_and_conversion() {
        let layout = unsafe { GetKeyboardLayout(0) }.0 as usize & 0xFFFF;
        if layout != KOREAN_LANGUAGE {
            eprintln!("keyboard layout {layout:#06x} is not Korean; nothing to read");
            return;
        }
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("ime_mode test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                10,
                10,
                None,
                None,
                None,
                None,
            )
        }
        .expect("a hidden test window");
        assert_eq!(window_class(window), "Static");
        let ime = unsafe { ImmGetDefaultIMEWnd(window) };
        assert!(ime_control(ime, IMC_SETOPENSTATUS, 1).is_some());
        assert!(ime_control(ime, IMC_SETCONVERSIONMODE, 1).is_some());
        let hangul = window_mode(window).expect("the test window has an input method");
        assert_eq!(hangul, mode(true, 0x1));
        assert!(hangul.types_native());
        assert!(ime_control(ime, IMC_SETCONVERSIONMODE, 0).is_some());
        assert!(ime_control(ime, IMC_SETOPENSTATUS, 0).is_some());
        let latin = window_mode(window).expect("the test window has an input method");
        assert_eq!(latin, mode(false, 0x0));
        assert!(!latin.types_native());
        unsafe { DestroyWindow(window) }.expect("the test window closes");
    }
}
