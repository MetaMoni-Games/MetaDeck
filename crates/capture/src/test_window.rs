use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HGDIOBJ};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassW, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos, TranslateMessage, UnregisterClassW,
    WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::w;

const CLASS_NAME: windows::core::PCWSTR = w!("MetaDeckCaptureTestWindow");
const NUDGE_INTERVAL: Duration = Duration::from_millis(40);

pub struct TestWindow {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl TestWindow {
    pub fn show(color: [u8; 3], size: i32) -> TestWindow {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let thread = thread::spawn(move || run_window(&thread_stop, color, size));
        TestWindow {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn run_window(stop: &AtomicBool, color: [u8; 3], size: i32) {
    let instance = unsafe { GetModuleHandleW(None) }
        .map(|module| HINSTANCE(module.0))
        .unwrap_or_default();
    let colorref =
        COLORREF(u32::from(color[0]) | (u32::from(color[1]) << 8) | (u32::from(color[2]) << 16));
    let brush = unsafe { CreateSolidBrush(colorref) };

    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: instance,
        hbrBackground: brush,
        lpszClassName: CLASS_NAME,
        ..Default::default()
    };
    unsafe { RegisterClassW(&class) };

    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS_NAME,
            w!(""),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            size,
            size,
            None,
            None,
            Some(instance),
            None,
        )
    };

    let mut offset = 0;
    while !stop.load(Ordering::SeqCst) {
        let mut message = MSG::default();
        while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }

        if let Ok(window) = &window {
            offset = 1 - offset;
            let _ = unsafe {
                SetWindowPos(
                    *window,
                    None,
                    offset,
                    0,
                    size,
                    size,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                )
            };
        }
        thread::sleep(NUDGE_INTERVAL);
    }

    if let Ok(window) = window {
        let _ = unsafe { DestroyWindow(window) };
    }
    let _ = unsafe { UnregisterClassW(CLASS_NAME, Some(instance)) };
    let _ = unsafe { DeleteObject(HGDIOBJ(brush.0)) };
}
