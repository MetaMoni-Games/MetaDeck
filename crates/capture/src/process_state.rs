use std::sync::Once;

use tracing::{debug, error};
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, SetThreadExecutionState};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_ACCESS_FLAGS, DF_ALLOWOTHERACCOUNTHOOK, OpenInputDesktop,
    SetThreadDesktop,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};

const GENERIC_ALL: u32 = 0x1000_0000;

pub fn init_process_once() {
    static INIT: Once = Once::new();
    INIT.call_once(|| {
        let result =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if let Err(source) = result {
            debug!("SetProcessDpiAwarenessContext was not applied: {source}");
        }
    });
}

pub fn sync_thread_desktop() {
    let desktop = unsafe {
        OpenInputDesktop(
            DF_ALLOWOTHERACCOUNTHOOK,
            false,
            DESKTOP_ACCESS_FLAGS(GENERIC_ALL),
        )
    };
    let desktop = match desktop {
        Ok(desktop) => desktop,
        Err(source) => {
            error!("Failed to Open Input Desktop [0x{:08X}]", source.code().0);
            return;
        }
    };

    if let Err(source) = unsafe { SetThreadDesktop(desktop) } {
        error!(
            "Failed to sync desktop to thread [0x{:08X}]",
            source.code().0
        );
    }

    let _ = unsafe { CloseDesktop(desktop) };
}

#[derive(Debug)]
pub struct DisplayRequiredGuard {
    _private: (),
}

impl DisplayRequiredGuard {
    pub fn acquire() -> DisplayRequiredGuard {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED) };
        DisplayRequiredGuard { _private: () }
    }
}

impl Drop for DisplayRequiredGuard {
    fn drop(&mut self) {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
    }
}

pub fn request_display_awake_once() {
    unsafe { SetThreadExecutionState(ES_DISPLAY_REQUIRED) };
}
