use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

const PIN_EDIT_ID: i32 = 100;
const NAME_EDIT_ID: i32 = 101;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinPromptRequest {
    pub device_name: String,
    pub address: String,
    pub pin_length: u32,
    pub name_limit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinPromptOutcome {
    Entered { pin: String, name: String },
    Rejected,
    Dismissed,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinPromptVisibility {
    Shown,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PinPromptLabels {
    title: &'static str,
    pin: &'static str,
    device_name: &'static str,
    send: &'static str,
    cancel_pairing: &'static str,
    warning: &'static str,
    warning_message: &'static str,
    unknown_device: &'static str,
    unknown_address: &'static str,
}

const ENGLISH_LABELS: PinPromptLabels = PinPromptLabels {
    title: "PIN Pairing",
    pin: "PIN",
    device_name: "Device Name",
    send: "Send",
    cancel_pairing: "Cancel selected pairing request",
    warning: "Warning!",
    warning_message: "Make sure you have access to the client you are pairing with. This software can give total control to your computer, so be careful!",
    unknown_device: "Unknown device",
    unknown_address: "Unknown address",
};

const KOREAN_LABELS: PinPromptLabels = PinPromptLabels {
    title: "PIN 번호로 연결",
    pin: "PIN",
    device_name: "기기 이름",
    send: "보내기",
    cancel_pairing: "선택한 페어링 요청 취소",
    warning: "경고!",
    warning_message: "페어링하려는 클라이언트에 대한 액세스 권한이 있는지 확인하세요. 이 소프트웨어는 컴퓨터를 완전히 제어할 수 있으므로 주의하세요!",
    unknown_device: "알 수 없는 장치",
    unknown_address: "알 수 없는 주소",
};

fn device_line(request: &PinPromptRequest, labels: &PinPromptLabels) -> String {
    let name = if request.device_name.is_empty() {
        labels.unknown_device
    } else {
        &request.device_name
    };
    let address = if request.address.is_empty() {
        labels.unknown_address
    } else {
        &request.address
    };
    format!("{name} \u{2014} {address}")
}

fn is_complete_pin(text: &str, pin_length: u32) -> bool {
    text.len() == pin_length as usize && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[derive(Debug, Default)]
struct Shared {
    window: AtomicIsize,
    closed: AtomicBool,
}

#[derive(Debug)]
pub struct PinPrompt {
    shared: Arc<Shared>,
}

impl PinPrompt {
    pub fn open(
        request: PinPromptRequest,
        visibility: PinPromptVisibility,
        on_outcome: impl FnOnce(PinPromptOutcome) + Send + 'static,
    ) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let thread_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("pin-prompt".to_owned())
            .spawn(move || on_outcome(win::run(&request, visibility, &thread_shared)))?;
        Ok(Self { shared })
    }

    pub fn enter(&self, pin: &str, name: &str) -> bool {
        win::enter(self.shared.window.load(Ordering::SeqCst), pin, name)
    }

    pub fn close(&self) {
        self.shared.closed.store(true, Ordering::SeqCst);
        win::post_close(self.shared.window.load(Ordering::SeqCst));
    }
}

impl Drop for PinPrompt {
    fn drop(&mut self) {
        self.close();
    }
}

mod template {
    const DIALOG_WIDTH: i16 = 280;
    const MARGIN: i16 = 7;
    const LABEL_HEIGHT: i16 = 8;
    const LABEL_WIDTH: i16 = 70;
    const LABEL_DROP: i16 = 3;
    const FIELD_LEFT: i16 = 81;
    const FIELD_HEIGHT: i16 = 14;
    const PIN_WIDTH: i16 = 50;
    const BUTTON_WIDTH: i16 = 50;
    const RELATED_GAP: i16 = 4;
    const WARNING_LINES: i16 = 4;

    const ATOM_BUTTON: u16 = 0x0080;
    const ATOM_EDIT: u16 = 0x0081;
    const ATOM_STATIC: u16 = 0x0082;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Rect {
        pub x: i16,
        pub y: i16,
        pub width: i16,
        pub height: i16,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ControlClass {
        Button,
        Edit,
        Static,
    }

    impl ControlClass {
        fn atom(self) -> u16 {
            match self {
                Self::Button => ATOM_BUTTON,
                Self::Edit => ATOM_EDIT,
                Self::Static => ATOM_STATIC,
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Control {
        pub class: ControlClass,
        pub id: u16,
        pub style: u32,
        pub ex_style: u32,
        pub rect: Rect,
        pub text: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Font {
        pub point_size: u16,
        pub face: String,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Layout {
        pub dialog: Rect,
        pub device: Rect,
        pub pin_label: Rect,
        pub pin: Rect,
        pub name_label: Rect,
        pub name: Rect,
        pub send: Rect,
        pub cancel_pairing: Rect,
        pub warning: Rect,
    }

    pub fn layout() -> Layout {
        let inner_width = DIALOG_WIDTH - 2 * MARGIN;
        let field_width = DIALOG_WIDTH - MARGIN - FIELD_LEFT;
        let device_top = MARGIN;
        let pin_top = device_top + LABEL_HEIGHT + MARGIN;
        let name_top = pin_top + FIELD_HEIGHT + RELATED_GAP;
        let button_top = name_top + FIELD_HEIGHT + MARGIN;
        let warning_top = button_top + FIELD_HEIGHT + MARGIN;
        let cancel_left = FIELD_LEFT + BUTTON_WIDTH + RELATED_GAP;
        Layout {
            dialog: Rect {
                x: 0,
                y: 0,
                width: DIALOG_WIDTH,
                height: warning_top + WARNING_LINES * LABEL_HEIGHT + MARGIN,
            },
            device: Rect {
                x: MARGIN,
                y: device_top,
                width: inner_width,
                height: LABEL_HEIGHT,
            },
            pin_label: Rect {
                x: MARGIN,
                y: pin_top + LABEL_DROP,
                width: LABEL_WIDTH,
                height: LABEL_HEIGHT,
            },
            pin: Rect {
                x: FIELD_LEFT,
                y: pin_top,
                width: PIN_WIDTH,
                height: FIELD_HEIGHT,
            },
            name_label: Rect {
                x: MARGIN,
                y: name_top + LABEL_DROP,
                width: LABEL_WIDTH,
                height: LABEL_HEIGHT,
            },
            name: Rect {
                x: FIELD_LEFT,
                y: name_top,
                width: field_width,
                height: FIELD_HEIGHT,
            },
            send: Rect {
                x: FIELD_LEFT,
                y: button_top,
                width: BUTTON_WIDTH,
                height: FIELD_HEIGHT,
            },
            cancel_pairing: Rect {
                x: cancel_left,
                y: button_top,
                width: DIALOG_WIDTH - MARGIN - cancel_left,
                height: FIELD_HEIGHT,
            },
            warning: Rect {
                x: MARGIN,
                y: warning_top,
                width: inner_width,
                height: WARNING_LINES * LABEL_HEIGHT,
            },
        }
    }

    fn push_u32(words: &mut Vec<u16>, value: u32) {
        words.push(value as u16);
        words.push((value >> 16) as u16);
    }

    fn push_text(words: &mut Vec<u16>, text: &str) {
        words.extend(text.encode_utf16().filter(|&unit| unit != 0));
        words.push(0);
    }

    fn push_rect(words: &mut Vec<u16>, rect: Rect) {
        for value in [rect.x, rect.y, rect.width, rect.height] {
            words.push(value as u16);
        }
    }

    pub fn build(
        style: u32,
        ex_style: u32,
        rect: Rect,
        title: &str,
        font: Option<&Font>,
        controls: &[Control],
    ) -> Vec<u16> {
        let mut words: Vec<u16> = Vec::new();
        push_u32(&mut words, style);
        push_u32(&mut words, ex_style);
        words.push(u16::try_from(controls.len()).expect("a handful of controls"));
        push_rect(&mut words, rect);
        words.push(0);
        words.push(0);
        push_text(&mut words, title);
        if let Some(font) = font {
            words.push(font.point_size);
            push_text(&mut words, &font.face);
        }
        for control in controls {
            if !words.len().is_multiple_of(2) {
                words.push(0);
            }
            push_u32(&mut words, control.style);
            push_u32(&mut words, control.ex_style);
            push_rect(&mut words, control.rect);
            words.push(control.id);
            words.push(0xFFFF);
            words.push(control.class.atom());
            push_text(&mut words, &control.text);
            words.push(0);
        }
        words
    }
}

mod win {
    use std::cell::{Cell, RefCell};
    use std::sync::atomic::Ordering;

    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::SystemServices::{LANG_KOREAN, SS_NOPREFIX};
    use windows::Win32::UI::Controls::EM_SETLIMITTEXT;
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetThreadDpiAwarenessContext,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CreateDialogIndirectParamW, DLGTEMPLATE, DS_CENTER,
        DS_MODALFRAME, DS_SETFONT, DestroyWindow, DispatchMessageW, EN_CHANGE, ES_AUTOHSCROLL,
        ES_NUMBER, GWLP_USERDATA, GetDlgItem, GetDlgItemTextW, GetMessageW, GetWindowLongPtrW,
        IDABORT, IDCANCEL, IDCLOSE, IDOK, IsDialogMessageW, MSG, NONCLIENTMETRICSW, PostMessageW,
        SPI_GETNONCLIENTMETRICS, SW_SHOWNOACTIVATE, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        SendDlgItemMessageW, SetDlgItemTextW, SetWindowLongPtrW, ShowWindow, SystemParametersInfoW,
        TranslateMessage, WM_APP, WM_COMMAND, WM_INITDIALOG, WM_NCDESTROY, WS_CAPTION, WS_CHILD,
        WS_DISABLED, WS_EX_CLIENTEDGE, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    };

    use windows::core::HSTRING;

    use super::template::{self, Control, ControlClass, Font};
    use super::{
        ENGLISH_LABELS, KOREAN_LABELS, NAME_EDIT_ID, PIN_EDIT_ID, PinPromptLabels,
        PinPromptOutcome, PinPromptRequest, PinPromptVisibility, Shared, device_line,
        is_complete_pin,
    };

    const STATIC_ID: u16 = 0xFFFF;
    const POINTS_PER_INCH: i32 = 72;
    const PRIMARY_LANGUAGE_MASK: u16 = 0x3ff;

    struct State<'a> {
        request: &'a PinPromptRequest,
        shared: &'a Shared,
        entry: RefCell<Option<(String, String)>>,
        result: Cell<Option<i32>>,
    }

    pub(super) fn labels() -> PinPromptLabels {
        let language = unsafe { GetUserDefaultUILanguage() };
        if u32::from(language & PRIMARY_LANGUAGE_MASK) == LANG_KOREAN {
            KOREAN_LABELS
        } else {
            ENGLISH_LABELS
        }
    }

    fn message_font() -> Option<Font> {
        let mut metrics = NONCLIENTMETRICSW {
            cbSize: size_of::<NONCLIENTMETRICSW>() as u32,
            ..Default::default()
        };
        let queried = unsafe {
            SystemParametersInfoW(
                SPI_GETNONCLIENTMETRICS,
                metrics.cbSize,
                Some((&raw mut metrics).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        if let Err(error) = queried {
            tracing::debug!(
                "The message font is unknown, the PIN prompt uses the system font: {error}"
            );
            return None;
        }
        let font = metrics.lfMessageFont;
        let dpi = i32::try_from(unsafe { GetDpiForSystem() }).ok()?;
        let pixels = font.lfHeight.checked_abs()?;
        if dpi == 0 || pixels == 0 {
            return None;
        }
        let point_size = u16::try_from((pixels * POINTS_PER_INCH + dpi / 2) / dpi).ok()?;
        let end = font
            .lfFaceName
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(font.lfFaceName.len());
        Some(Font {
            point_size,
            face: String::from_utf16_lossy(&font.lfFaceName[..end]),
        })
    }

    fn controls(request: &PinPromptRequest, labels: &PinPromptLabels) -> Vec<Control> {
        let layout = template::layout();
        let visible = WS_CHILD.0 | WS_VISIBLE.0;
        let label = |rect, text: String| Control {
            class: ControlClass::Static,
            id: STATIC_ID,
            style: visible | SS_NOPREFIX.0,
            ex_style: 0,
            rect,
            text,
        };
        let edit = |id: i32, rect, style: u32, text: String| Control {
            class: ControlClass::Edit,
            id: id as u16,
            style: visible | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32 | style,
            ex_style: WS_EX_CLIENTEDGE.0,
            rect,
            text,
        };
        let button = |id: i32, rect, style: u32, text: &str| Control {
            class: ControlClass::Button,
            id: id as u16,
            style: visible | WS_TABSTOP.0 | style,
            ex_style: 0,
            rect,
            text: text.to_owned(),
        };
        vec![
            label(layout.device, device_line(request, labels)),
            label(layout.pin_label, labels.pin.to_owned()),
            edit(PIN_EDIT_ID, layout.pin, ES_NUMBER as u32, String::new()),
            label(layout.name_label, labels.device_name.to_owned()),
            edit(NAME_EDIT_ID, layout.name, 0, request.device_name.clone()),
            button(
                IDOK.0,
                layout.send,
                BS_DEFPUSHBUTTON as u32 | WS_DISABLED.0,
                labels.send,
            ),
            button(
                IDABORT.0,
                layout.cancel_pairing,
                BS_PUSHBUTTON as u32,
                labels.cancel_pairing,
            ),
            label(
                layout.warning,
                format!("{} {}", labels.warning, labels.warning_message),
            ),
        ]
    }

    fn dialog_template(request: &PinPromptRequest) -> Vec<u16> {
        let labels = labels();
        let font = message_font();
        let mut style =
            WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0 | (DS_MODALFRAME | DS_CENTER) as u32;
        if font.is_some() {
            style |= DS_SETFONT as u32;
        }
        template::build(
            style,
            WS_EX_TOPMOST.0,
            template::layout().dialog,
            labels.title,
            font.as_ref(),
            &controls(request, &labels),
        )
    }

    fn item_text(window: HWND, id: i32, limit: u32) -> String {
        let mut buffer: Vec<u16> = vec![0; limit as usize + 1];
        let length = unsafe { GetDlgItemTextW(window, id, &mut buffer) } as usize;
        String::from_utf16_lossy(&buffer[..length.min(buffer.len())])
    }

    fn state<'a>(window: HWND) -> Option<&'a State<'a>> {
        let pointer = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const State;
        unsafe { pointer.as_ref() }
    }

    fn command(window: HWND, state: &State, id: i32, notification: u32) {
        let pin_length = state.request.pin_length;
        if id == PIN_EDIT_ID && notification == EN_CHANGE {
            let complete = is_complete_pin(&item_text(window, PIN_EDIT_ID, pin_length), pin_length);
            if let Ok(send) = unsafe { GetDlgItem(Some(window), IDOK.0) } {
                let _ = unsafe { EnableWindow(send, complete) };
            }
        } else if id == IDOK.0 {
            let pin = item_text(window, PIN_EDIT_ID, pin_length);
            if is_complete_pin(&pin, pin_length) {
                let name = item_text(window, NAME_EDIT_ID, state.request.name_limit);
                *state.entry.borrow_mut() = Some((pin, name));
                state.result.set(Some(IDOK.0));
            }
        } else if id == IDCANCEL.0 || id == IDABORT.0 {
            state.result.set(Some(id));
        }
    }

    unsafe extern "system" fn dialog_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        match message {
            WM_INITDIALOG => {
                unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, lparam.0) };
                let Some(state) = state(window) else {
                    return 0;
                };
                for (id, limit) in [
                    (PIN_EDIT_ID, state.request.pin_length),
                    (NAME_EDIT_ID, state.request.name_limit),
                ] {
                    unsafe {
                        SendDlgItemMessageW(
                            window,
                            id,
                            EM_SETLIMITTEXT,
                            WPARAM(limit as usize),
                            LPARAM(0),
                        )
                    };
                }
                state
                    .shared
                    .window
                    .store(window.0 as isize, Ordering::SeqCst);
                if state.shared.closed.load(Ordering::SeqCst) {
                    state.result.set(Some(IDCLOSE.0));
                }
                0
            }
            WM_COMMAND => {
                if let Some(state) = state(window) {
                    let id = (wparam.0 & 0xffff) as i32;
                    let notification = ((wparam.0 >> 16) & 0xffff) as u32;
                    command(window, state, id, notification);
                }
                1
            }
            WM_APP => {
                if let Some(state) = state(window) {
                    state.result.set(Some(IDCLOSE.0));
                }
                1
            }
            WM_NCDESTROY => {
                if let Some(state) = state(window) {
                    state.shared.window.store(0, Ordering::SeqCst);
                }
                unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) };
                0
            }
            _ => 0,
        }
    }

    fn pump(window: HWND, state: &State) {
        let mut message = MSG::default();
        while state.result.get().is_none() {
            if unsafe { GetMessageW(&raw mut message, None, 0, 0) }.0 <= 0 {
                return;
            }
            if !unsafe { IsDialogMessageW(window, &raw const message) }.as_bool() {
                let _ = unsafe { TranslateMessage(&raw const message) };
                unsafe { DispatchMessageW(&raw const message) };
            }
        }
    }

    pub(super) fn run(
        request: &PinPromptRequest,
        visibility: PinPromptVisibility,
        shared: &Shared,
    ) -> PinPromptOutcome {
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let template = dialog_template(request);
        let state = State {
            request,
            shared,
            entry: RefCell::new(None),
            result: Cell::new(None),
        };
        let created = unsafe { GetModuleHandleW(None) }.and_then(|module| unsafe {
            CreateDialogIndirectParamW(
                Some(module.into()),
                template.as_ptr().cast::<DLGTEMPLATE>(),
                None,
                Some(dialog_proc),
                LPARAM((&raw const state) as isize),
            )
        });
        let window = match created {
            Ok(window) => window,
            Err(error) => {
                tracing::warn!("The PIN prompt was not created: {error}");
                return PinPromptOutcome::Dismissed;
            }
        };
        if visibility == PinPromptVisibility::Shown {
            let _ = unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
        }
        pump(window, &state);
        if let Err(error) = unsafe { DestroyWindow(window) } {
            tracing::warn!("The PIN prompt was not destroyed: {error}");
        }
        shared.window.store(0, Ordering::SeqCst);
        let entry = state.entry.borrow_mut().take();
        match (state.result.get(), entry) {
            (Some(code), Some((pin, name))) if code == IDOK.0 => {
                PinPromptOutcome::Entered { pin, name }
            }
            (Some(code), _) if code == IDABORT.0 => PinPromptOutcome::Rejected,
            (Some(code), _) if code == IDCLOSE.0 => PinPromptOutcome::Closed,
            _ => PinPromptOutcome::Dismissed,
        }
    }

    pub(super) fn enter(window: isize, pin: &str, name: &str) -> bool {
        if window == 0 {
            return false;
        }
        let window = HWND(window as *mut core::ffi::c_void);
        let typed = [(PIN_EDIT_ID, pin), (NAME_EDIT_ID, name)]
            .into_iter()
            .all(|(id, text)| unsafe { SetDlgItemTextW(window, id, &HSTRING::from(text)) }.is_ok());
        let send = WPARAM(IDOK.0 as usize);
        typed && unsafe { PostMessageW(Some(window), WM_COMMAND, send, LPARAM(0)) }.is_ok()
    }

    pub(super) fn post_close(window: isize) {
        if window == 0 {
            return;
        }
        let window = HWND(window as *mut core::ffi::c_void);
        if let Err(error) = unsafe { PostMessageW(Some(window), WM_APP, WPARAM(0), LPARAM(0)) } {
            tracing::debug!("The PIN prompt was already gone: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetDlgItem, IDABORT, IDCANCEL, IDOK, PostMessageW, SetDlgItemTextW, WM_COMMAND,
    };
    use windows::core::HSTRING;

    use super::*;

    const WAIT: Duration = Duration::from_secs(10);

    fn request() -> PinPromptRequest {
        PinPromptRequest {
            device_name: "roth".to_owned(),
            address: "192.0.2.17".to_owned(),
            pin_length: 4,
            name_limit: 42,
        }
    }

    fn open(request: PinPromptRequest) -> (PinPrompt, Receiver<PinPromptOutcome>, HWND) {
        let (sender, receiver) = channel();
        let prompt = PinPrompt::open(request, PinPromptVisibility::Hidden, move |outcome| {
            let _ = sender.send(outcome);
        })
        .expect("prompt thread");
        let deadline = Instant::now() + WAIT;
        let mut window = 0;
        while window == 0 && Instant::now() < deadline {
            window = prompt.shared.window.load(Ordering::SeqCst);
            std::thread::yield_now();
        }
        assert_ne!(window, 0, "the dialog did not open");
        (prompt, receiver, HWND(window as *mut core::ffi::c_void))
    }

    fn set_text(window: HWND, id: i32, text: &str) {
        unsafe { SetDlgItemTextW(window, id, &HSTRING::from(text)) }.expect("set text");
    }

    fn click(window: HWND, id: i32) {
        unsafe { PostMessageW(Some(window), WM_COMMAND, WPARAM(id as usize), LPARAM(0)) }
            .expect("post");
    }

    fn send_enabled(window: HWND) -> bool {
        let send = unsafe { GetDlgItem(Some(window), IDOK.0) }.expect("send button");
        unsafe { IsWindowEnabled(send) }.as_bool()
    }

    #[test]
    fn device_line_names_the_device_and_its_address() {
        assert_eq!(
            device_line(&request(), &ENGLISH_LABELS),
            "roth \u{2014} 192.0.2.17"
        );
        let unknown = PinPromptRequest {
            device_name: String::new(),
            address: String::new(),
            ..request()
        };
        assert_eq!(
            device_line(&unknown, &ENGLISH_LABELS),
            "Unknown device \u{2014} Unknown address"
        );
    }

    #[test]
    fn a_pin_is_complete_with_exactly_the_asked_digits() {
        assert!(is_complete_pin("6727", 4));
        assert!(!is_complete_pin("672", 4));
        assert!(!is_complete_pin("67270", 4));
        assert!(!is_complete_pin("67a7", 4));
        assert!(!is_complete_pin("", 4));
    }

    #[test]
    fn template_items_start_on_dword_boundaries() {
        let controls = [
            template::Control {
                class: template::ControlClass::Static,
                id: 0xFFFF,
                style: 1,
                ex_style: 2,
                rect: template::Rect {
                    x: 1,
                    y: 2,
                    width: 3,
                    height: 4,
                },
                text: "ab".to_owned(),
            },
            template::Control {
                class: template::ControlClass::Edit,
                id: 100,
                style: 0x5001_0080,
                ex_style: 0x200,
                rect: template::Rect {
                    x: 5,
                    y: 6,
                    width: 7,
                    height: 8,
                },
                text: String::new(),
            },
        ];
        let font = template::Font {
            point_size: 9,
            face: "F".to_owned(),
        };
        let words = template::build(
            0x1234_5678,
            8,
            template::Rect {
                x: 0,
                y: 0,
                width: 280,
                height: 121,
            },
            "T",
            Some(&font),
            &controls,
        );
        let expected: Vec<u16> = vec![
            0x5678, 0x1234, 8, 0, 2, 0, 0, 280, 121, 0, 0, 0x54, 0, 9, 0x46, 0, 1, 0, 2, 0, 1, 2,
            3, 4, 0xFFFF, 0xFFFF, 0x0082, 0x61, 0x62, 0, 0, 0, 0x0080, 0x5001, 0x200, 0, 5, 6, 7,
            8, 100, 0xFFFF, 0x0081, 0, 0,
        ];
        assert_eq!(words, expected);
    }

    #[test]
    fn the_layout_stays_inside_the_dialog() {
        let layout = template::layout();
        for rect in [
            layout.device,
            layout.pin_label,
            layout.pin,
            layout.name_label,
            layout.name,
            layout.send,
            layout.cancel_pairing,
            layout.warning,
        ] {
            assert!(rect.x >= 7 && rect.y >= 7, "{rect:?}");
            assert!(rect.x + rect.width <= layout.dialog.width - 7, "{rect:?}");
            assert!(rect.y + rect.height <= layout.dialog.height - 7, "{rect:?}");
        }
        assert_eq!(
            layout.warning.y + layout.warning.height,
            layout.dialog.height - 7
        );
    }

    #[test]
    fn a_typed_pin_and_name_come_back() {
        let (_prompt, outcomes, window) = open(request());
        assert!(!send_enabled(window));
        set_text(window, PIN_EDIT_ID, "672");
        assert!(!send_enabled(window));
        click(window, IDOK.0);
        set_text(window, PIN_EDIT_ID, "6727");
        assert!(send_enabled(window));
        set_text(window, NAME_EDIT_ID, "Phone");
        click(window, IDOK.0);
        assert_eq!(
            outcomes.recv_timeout(WAIT).expect("outcome"),
            PinPromptOutcome::Entered {
                pin: "6727".to_owned(),
                name: "Phone".to_owned(),
            }
        );
    }

    #[test]
    fn the_name_starts_as_the_device_name() {
        let (_prompt, outcomes, window) = open(request());
        set_text(window, PIN_EDIT_ID, "0042");
        click(window, IDOK.0);
        assert_eq!(
            outcomes.recv_timeout(WAIT).expect("outcome"),
            PinPromptOutcome::Entered {
                pin: "0042".to_owned(),
                name: "roth".to_owned(),
            }
        );
    }

    #[test]
    fn closing_the_window_dismisses_and_the_other_button_rejects() {
        let (_prompt, outcomes, window) = open(request());
        click(window, IDCANCEL.0);
        assert_eq!(
            outcomes.recv_timeout(WAIT).expect("outcome"),
            PinPromptOutcome::Dismissed
        );
        let (_prompt, outcomes, window) = open(request());
        click(window, IDABORT.0);
        assert_eq!(
            outcomes.recv_timeout(WAIT).expect("outcome"),
            PinPromptOutcome::Rejected
        );
    }

    #[test]
    fn the_host_closes_an_open_prompt() {
        let (prompt, outcomes, _window) = open(request());
        prompt.close();
        assert_eq!(
            outcomes.recv_timeout(WAIT).expect("outcome"),
            PinPromptOutcome::Closed
        );
        assert_eq!(prompt.shared.window.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn dropping_the_handle_closes_the_prompt() {
        let (sender, receiver) = channel();
        let prompt = PinPrompt::open(request(), PinPromptVisibility::Hidden, move |outcome| {
            let _ = sender.send(outcome);
        })
        .expect("prompt thread");
        drop(prompt);
        assert_eq!(
            receiver.recv_timeout(WAIT).expect("outcome"),
            PinPromptOutcome::Closed
        );
    }

    #[test]
    fn the_handle_enters_a_pin_once_the_window_is_open() {
        let (prompt, outcomes, _window) = open(request());
        assert!(prompt.enter("1234", "Tablet"));
        assert_eq!(
            outcomes.recv_timeout(WAIT).expect("outcome"),
            PinPromptOutcome::Entered {
                pin: "1234".to_owned(),
                name: "Tablet".to_owned(),
            }
        );
        assert!(!prompt.enter("1234", "Tablet"));
    }

    #[test]
    fn the_labels_follow_the_ui_language() {
        let labels = win::labels();
        assert!(labels == ENGLISH_LABELS || labels == KOREAN_LABELS);
    }
}
