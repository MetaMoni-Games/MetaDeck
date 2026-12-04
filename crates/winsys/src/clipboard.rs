use std::cell::RefCell;
use std::time::Duration;

const MAX_ATTEMPTS_TO_OPEN_CLIPBOARD: u32 = 5;
const SLEEP_BETWEEN_ATTEMPTS: Duration = Duration::from_millis(5);

pub fn replace_crlf_by_lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

pub fn replace_lf_by_crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

pub fn text_from_utf16(units: &[u16]) -> String {
    let end = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    replace_crlf_by_lf(&String::from_utf16_lossy(&units[..end]))
}

type Callback = Box<dyn Fn(String) + Send>;

thread_local! {
    static ON_CHANGE: RefCell<Option<Callback>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardInjector {
    window: isize,
}

impl ClipboardInjector {
    pub fn inject(&self, text: String) -> bool {
        win::post_text(self.window, text)
    }
}

pub fn spawn_watcher(
    on_change: impl Fn(String) + Send + 'static,
) -> std::io::Result<ClipboardInjector> {
    let (ready_sender, ready_receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("clipboard-watcher".to_owned())
        .spawn(move || {
            ON_CHANGE.with(|slot| *slot.borrow_mut() = Some(Box::new(on_change)));
            if let Err(error) = win::run(&ready_sender) {
                tracing::error!("Clipboard watcher stopped: {error}");
                let _ = ready_sender.send(Err(error.to_string()));
            }
        })?;
    match ready_receiver.recv() {
        Ok(Ok(window)) => Ok(ClipboardInjector { window }),
        Ok(Err(error)) => Err(std::io::Error::other(error)),
        Err(_) => Err(std::io::Error::other("the clipboard watcher thread ended")),
    }
}

mod win {
    use std::sync::mpsc::Sender;

    use super::{
        MAX_ATTEMPTS_TO_OPEN_CLIPBOARD, ON_CHANGE, SLEEP_BETWEEN_ATTEMPTS, replace_lf_by_crlf,
        text_from_utf16,
    };
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Security::{ImpersonateAnonymousToken, RevertToSelf};
    use windows::Win32::System::DataExchange::{
        AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
        IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
    };
    use windows::Win32::System::Ole::CF_UNICODETEXT;
    use windows::Win32::System::Threading::GetCurrentThread;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE, MSG,
        PostMessageW, RegisterClassW, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP,
        WM_CLIPBOARDUPDATE, WNDCLASSW,
    };
    use windows::core::{PCWSTR, w};

    const WM_INJECT_TEXT: u32 = WM_APP;

    struct OpenedClipboard;

    impl OpenedClipboard {
        fn open(owner: HWND) -> Option<Self> {
            for attempt in 0..MAX_ATTEMPTS_TO_OPEN_CLIPBOARD {
                if attempt > 0 {
                    std::thread::sleep(SLEEP_BETWEEN_ATTEMPTS);
                }
                if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
                    return Some(Self);
                }
            }
            None
        }
    }

    impl Drop for OpenedClipboard {
        fn drop(&mut self) {
            let impersonated = unsafe { ImpersonateAnonymousToken(GetCurrentThread()) }.is_ok();
            let _ = unsafe { CloseClipboard() };
            if impersonated {
                let _ = unsafe { RevertToSelf() };
            }
        }
    }

    fn read_text(owner: HWND) -> Option<String> {
        if unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32) }.is_err() {
            return None;
        }
        let Some(_clipboard) = OpenedClipboard::open(owner) else {
            tracing::warn!("Couldn't open the clipboard.");
            return None;
        };
        let handle = match unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) } {
            Ok(handle) => handle,
            Err(error) => {
                tracing::warn!("Couldn't get data from the clipboard: {error}");
                return None;
            }
        };
        let global = HGLOBAL(handle.0);
        let locked = unsafe { GlobalLock(global) } as *const u16;
        if locked.is_null() {
            tracing::warn!("Couldn't lock clipboard data");
            return None;
        }
        let units = unsafe { GlobalSize(global) } / 2;
        let text = text_from_utf16(unsafe { std::slice::from_raw_parts(locked, units) });
        let _ = unsafe { GlobalUnlock(global) };
        Some(text)
    }

    fn inject_text(owner: HWND, text: &str) {
        let units: Vec<u16> = replace_lf_by_crlf(text).encode_utf16().collect();
        let Some(_clipboard) = OpenedClipboard::open(owner) else {
            tracing::warn!("Couldn't open the clipboard.");
            return;
        };
        if let Err(error) = unsafe { EmptyClipboard() } {
            tracing::warn!("EmptyClipboard() failed: {error}");
        }
        let bytes = (units.len() + 1) * std::mem::size_of::<u16>();
        let global = match unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes) } {
            Ok(global) => global,
            Err(_) => {
                tracing::warn!("Couldn't allocate global memory.");
                return;
            }
        };
        let locked = unsafe { GlobalLock(global) } as *mut u16;
        if locked.is_null() {
            tracing::warn!("Couldn't lock global memory.");
            let _ = unsafe { GlobalFree(Some(global)) };
            return;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(units.as_ptr(), locked, units.len());
            *locked.add(units.len()) = 0;
            let _ = GlobalUnlock(global);
        }
        if let Err(error) =
            unsafe { SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(global.0))) }
        {
            tracing::warn!("SetClipboardData() failed: {error}");
            let _ = unsafe { GlobalFree(Some(global)) };
        }
    }

    #[cfg(test)]
    pub(super) fn clipboard_accessible() -> bool {
        let opened = unsafe { OpenClipboard(None) }.is_ok();
        if opened {
            let _ = unsafe { CloseClipboard() };
        }
        opened
    }

    pub(super) fn post_text(window: isize, text: String) -> bool {
        let boxed = Box::into_raw(Box::new(text));
        let posted = unsafe {
            PostMessageW(
                Some(HWND(window as *mut core::ffi::c_void)),
                WM_INJECT_TEXT,
                WPARAM(0),
                LPARAM(boxed as isize),
            )
        };
        match posted {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!("Could not hand the text to the clipboard window: {error}");
                drop(unsafe { Box::from_raw(boxed) });
                false
            }
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_INJECT_TEXT {
            let text = unsafe { Box::from_raw(lparam.0 as *mut String) };
            inject_text(hwnd, &text);
            return LRESULT(0);
        }
        if message == WM_CLIPBOARDUPDATE {
            if let Some(text) = read_text(hwnd) {
                ON_CHANGE.with(|slot| {
                    if let Some(callback) = slot.borrow().as_ref() {
                        callback(text);
                    }
                });
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    pub(super) fn run(ready: &Sender<Result<isize, String>>) -> windows::core::Result<()> {
        let instance = unsafe { GetModuleHandleW(PCWSTR::null()) }?;
        let class_name = w!("MetaDeckClipboardWindow");
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            )
        }?;
        if let Err(error) = unsafe { AddClipboardFormatListener(hwnd) } {
            tracing::warn!("AddClipboardFormatListener() failed: {error}");
            return Err(error);
        }
        tracing::info!("Clipboard watcher started");
        let _ = ready.send(Ok(hwnd.0 as isize));
        let mut message = MSG::default();
        loop {
            let result = unsafe { GetMessageW(&mut message, None, 0, 0) };
            if result.0 <= 0 {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_become_lf_like_remoting() {
        assert_eq!(replace_crlf_by_lf("a\r\nb\r\n"), "a\nb\n");
    }

    #[test]
    fn injected_line_breaks_become_crlf_like_remoting() {
        assert_eq!(replace_lf_by_crlf("a\nb\n"), "a\r\nb\r\n");
        assert_eq!(replace_lf_by_crlf("a\r\nb"), "a\r\r\nb");
    }

    #[test]
    fn injected_text_reaches_the_clipboard_and_comes_back() {
        let _ = tracing_subscriber::fmt().with_test_writer().try_init();
        if !win::clipboard_accessible() {
            eprintln!("the clipboard cannot be opened (locked workstation?), skipping");
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let injector = spawn_watcher(move |text| {
            let _ = sender.send(text);
        })
        .expect("clipboard watcher starts in a desktop session");
        let marker = format!("meta-deck clipboard test {}\nline two", std::process::id());
        assert!(injector.inject(marker.clone()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if let Ok(text) = receiver.recv_timeout(std::time::Duration::from_millis(200)) {
                eprintln!("clipboard update: {text:?}");
                if text == marker {
                    return;
                }
            }
        }
        panic!("the injected text did not come back through WM_CLIPBOARDUPDATE");
    }

    #[test]
    fn utf16_text_stops_at_the_terminator() {
        let units: Vec<u16> = "한글 A\r\nB".encode_utf16().chain([0, 65, 66]).collect();
        assert_eq!(text_from_utf16(&units), "한글 A\nB");
    }
}
