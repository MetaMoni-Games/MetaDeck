use std::ffi::c_void;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::Win32::UI::Controls::{
    CreateSyntheticPointerDevice, DestroySyntheticPointerDevice, HSYNTHETICPOINTERDEVICE,
    POINTER_FEEDBACK_DEFAULT, POINTER_TYPE_INFO,
};
use windows::Win32::UI::Input::Pointer::{InjectSyntheticPointerInput, POINTER_FLAGS};
use windows::Win32::UI::WindowsAndMessaging::POINTER_INPUT_TYPE;
use windows::core::s;

use crate::desktop_retry;
use crate::stop_signal::StopSignal;

pub const SYNTHETIC_POINTER_REPEAT_INTERVAL: Duration = Duration::from_millis(50);

pub fn synthetic_pointer_available() -> bool {
    let Ok(user32) = (unsafe { GetModuleHandleA(s!("user32.dll")) }) else {
        return false;
    };
    [
        s!("CreateSyntheticPointerDevice"),
        s!("InjectSyntheticPointerInput"),
        s!("DestroySyntheticPointerDevice"),
    ]
    .into_iter()
    .all(|name| unsafe { GetProcAddress(user32, name) }.is_some())
}

pub fn set_flags(flags: &mut POINTER_FLAGS, set: POINTER_FLAGS) {
    flags.0 |= set.0;
}

pub fn clear_flags(flags: &mut POINTER_FLAGS, clear: POINTER_FLAGS) {
    flags.0 &= !clear.0;
}

pub fn has_flags(flags: POINTER_FLAGS, check: POINTER_FLAGS) -> bool {
    flags.0 & check.0 == check.0
}

struct SyntheticDevice {
    raw: isize,
}

impl SyntheticDevice {
    fn create(
        pointer_type: POINTER_INPUT_TYPE,
        max_contacts: u32,
    ) -> Result<Self, windows::core::Error> {
        let handle = unsafe {
            CreateSyntheticPointerDevice(pointer_type, max_contacts, POINTER_FEEDBACK_DEFAULT)
        }?;
        Ok(Self {
            raw: handle.0 as isize,
        })
    }

    fn handle(&self) -> HSYNTHETICPOINTERDEVICE {
        HSYNTHETICPOINTERDEVICE(self.raw as *mut c_void)
    }

    fn inject(&self, frame: &[POINTER_TYPE_INFO]) -> Result<(), windows::core::Error> {
        desktop_retry::submit_with_desktop_retry(|| unsafe {
            InjectSyntheticPointerInput(self.handle(), frame)
        })
    }
}

impl Drop for SyntheticDevice {
    fn drop(&mut self) {
        unsafe { DestroySyntheticPointerDevice(self.handle()) };
    }
}

pub type Injector<'a> = dyn FnMut(&[POINTER_TYPE_INFO]) -> bool + 'a;

pub trait PointerState: Send + 'static {
    fn repeat_frame(&self) -> Option<Vec<POINTER_TYPE_INFO>>;
}

struct DeviceInner<S> {
    state: S,
    device: Option<SyntheticDevice>,
}

pub struct PointerDevice<S: PointerState> {
    inner: Arc<Mutex<DeviceInner<S>>>,
    stop: Arc<StopSignal>,
    worker: Option<JoinHandle<()>>,
    label: &'static str,
}

fn lock<S>(inner: &Mutex<DeviceInner<S>>) -> MutexGuard<'_, DeviceInner<S>> {
    inner
        .lock()
        .expect("pointer device mutex is never poisoned by its own code")
}

fn inject_logged(device: &SyntheticDevice, frame: &[POINTER_TYPE_INFO], label: &str) -> bool {
    match device.inject(frame) {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!("submit Windows {} input: {}", label, error);
            false
        }
    }
}

impl<S: PointerState> PointerDevice<S> {
    pub fn create(
        pointer_type: POINTER_INPUT_TYPE,
        max_contacts: u32,
        state: S,
        label: &'static str,
    ) -> Result<Self, windows::core::Error> {
        let device = SyntheticDevice::create(pointer_type, max_contacts)?;
        let inner = Arc::new(Mutex::new(DeviceInner {
            state,
            device: Some(device),
        }));
        let stop = Arc::new(StopSignal::new());
        let worker = {
            let inner = Arc::clone(&inner);
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name(format!("pointer::{label}"))
                .spawn(move || {
                    while !stop.wait_timeout(SYNTHETIC_POINTER_REPEAT_INTERVAL) {
                        let guard = lock(&inner);
                        let Some(device) = guard.device.as_ref() else {
                            continue;
                        };
                        if let Some(frame) = guard.state.repeat_frame() {
                            inject_logged(device, &frame, label);
                        }
                    }
                })
                .ok()
        };
        Ok(Self {
            inner,
            stop,
            worker,
            label,
        })
    }

    pub fn with<R>(&self, action: impl FnOnce(&mut S, &mut Injector<'_>) -> R) -> Option<R> {
        let mut guard = lock(&self.inner);
        let DeviceInner { state, device } = &mut *guard;
        let device = device.as_ref()?;
        let label = self.label;
        let mut inject = |frame: &[POINTER_TYPE_INFO]| inject_logged(device, frame, label);
        Some(action(state, &mut inject))
    }

    pub fn close(&mut self) {
        self.stop.raise();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        lock(&self.inner).device = None;
    }
}

impl<S: PointerState> Drop for PointerDevice<S> {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::Pointer::{POINTER_FLAG_DOWN, POINTER_FLAG_UPDATE};

    #[test]
    fn flag_helpers_set_clear_and_check_bits() {
        let mut flags = POINTER_FLAGS(0);
        set_flags(&mut flags, POINTER_FLAG_DOWN);
        set_flags(&mut flags, POINTER_FLAG_UPDATE);
        assert!(has_flags(flags, POINTER_FLAG_DOWN));
        clear_flags(&mut flags, POINTER_FLAG_DOWN);
        assert!(!has_flags(flags, POINTER_FLAG_DOWN));
        assert!(has_flags(flags, POINTER_FLAG_UPDATE));
    }

    #[test]
    fn this_machine_exposes_the_synthetic_pointer_api() {
        assert!(synthetic_pointer_available());
    }

    #[test]
    fn repeat_interval_is_fifty_milliseconds() {
        assert_eq!(SYNTHETIC_POINTER_REPEAT_INTERVAL, Duration::from_millis(50));
    }
}
