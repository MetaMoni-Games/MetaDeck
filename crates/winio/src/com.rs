use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, COINIT_SPEED_OVER_MEMORY, CoInitializeEx, CoUninitialize,
};

pub(crate) struct ComGuard;

impl ComGuard {
    pub(crate) fn new() -> Self {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED | COINIT_SPEED_OVER_MEMORY) };
        ComGuard
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}
