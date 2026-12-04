use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard, OnceLock};

use tracing::{debug, error, info, warn};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Dwm::DwmEnableMMCSS;
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::NetworkManagement::WiFi::{
    WLAN_INTERFACE_INFO_LIST, WLAN_INTF_OPCODE, wlan_interface_state_connected,
    wlan_intf_opcode_media_streaming_mode,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, SetPriorityClass,
};
use windows::Win32::UI::Accessibility::MOUSEKEYS;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, MKF_AVAILABLE, MKF_MOUSEKEYSON, SM_MOUSEPRESENT, SPI_GETMOUSEKEYS,
    SPI_SETMOUSEKEYS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::GUID;

use crate::dynlib::Library;
use crate::nvprefs::NvprefsInterface;

const WLAN_CLIENT_VERSION_MAJOR: u32 = 2;
const WLAN_CLIENT_VERSION_MINOR: u32 = 0;
const MOUSE_KEYS_MAX_SPEED: u32 = 10;
const MOUSE_KEYS_TIME_TO_MAX_SPEED: u32 = 1000;
const ERROR_SUCCESS: u32 = 0;

type WlanOpenHandle = unsafe extern "system" fn(u32, *const c_void, *mut u32, *mut HANDLE) -> u32;
type WlanCloseHandle = unsafe extern "system" fn(HANDLE, *const c_void) -> u32;
type WlanFreeMemory = unsafe extern "system" fn(*const c_void);
type WlanEnumInterfaces =
    unsafe extern "system" fn(HANDLE, *const c_void, *mut *mut WLAN_INTERFACE_INFO_LIST) -> u32;
type WlanSetInterface = unsafe extern "system" fn(
    HANDLE,
    *const GUID,
    WLAN_INTF_OPCODE,
    u32,
    *const c_void,
    *const c_void,
) -> u32;
type NtQueryTimerResolution = unsafe extern "system" fn(*mut u32, *mut u32, *mut u32) -> i32;
type NtSetTimerResolution = unsafe extern "system" fn(u32, u8, *mut u32) -> i32;

pub struct WlanApi {
    _library: Library,
    open_handle: WlanOpenHandle,
    close_handle: WlanCloseHandle,
    free_memory: WlanFreeMemory,
    enum_interfaces: WlanEnumInterfaces,
    set_interface: WlanSetInterface,
}

static WLAN_API: OnceLock<Option<WlanApi>> = OnceLock::new();

fn load_wlan_api() -> Option<WlanApi> {
    let Some(library) = Library::load_system("wlanapi.dll") else {
        debug!("wlanapi.dll is not available on this OS");
        return None;
    };

    let open_handle: Option<WlanOpenHandle> = unsafe { library.function("WlanOpenHandle") };
    let close_handle: Option<WlanCloseHandle> = unsafe { library.function("WlanCloseHandle") };
    let free_memory: Option<WlanFreeMemory> = unsafe { library.function("WlanFreeMemory") };
    let enum_interfaces: Option<WlanEnumInterfaces> =
        unsafe { library.function("WlanEnumInterfaces") };
    let set_interface: Option<WlanSetInterface> = unsafe { library.function("WlanSetInterface") };

    let (
        Some(open_handle),
        Some(close_handle),
        Some(free_memory),
        Some(enum_interfaces),
        Some(set_interface),
    ) = (
        open_handle,
        close_handle,
        free_memory,
        enum_interfaces,
        set_interface,
    )
    else {
        error!("wlanapi.dll is missing exports?");
        return None;
    };

    Some(WlanApi {
        _library: library,
        open_handle,
        close_handle,
        free_memory,
        enum_interfaces,
        set_interface,
    })
}

pub fn wlan_api() -> Option<&'static WlanApi> {
    WLAN_API.get_or_init(load_wlan_api).as_ref()
}

struct WlanSession {
    api: &'static WlanApi,
    handle: HANDLE,
}

unsafe impl Send for WlanSession {}

impl WlanSession {
    fn enable_media_streaming(api: &'static WlanApi) -> Option<Self> {
        let mut negotiated_version: u32 = 0;
        let mut handle = HANDLE::default();
        let client_version = (WLAN_CLIENT_VERSION_MINOR << 16) | WLAN_CLIENT_VERSION_MAJOR;
        let opened = unsafe {
            (api.open_handle)(
                client_version,
                std::ptr::null(),
                &mut negotiated_version,
                &mut handle,
            )
        };
        if opened != ERROR_SUCCESS {
            return None;
        }

        let mut interface_list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        let enumerated =
            unsafe { (api.enum_interfaces)(handle, std::ptr::null(), &mut interface_list) };
        if enumerated != ERROR_SUCCESS {
            unsafe { (api.close_handle)(handle, std::ptr::null()) };
            return None;
        }

        let list = unsafe { &*interface_list };
        let interfaces = unsafe {
            std::slice::from_raw_parts(list.InterfaceInfo.as_ptr(), list.dwNumberOfItems as usize)
        };
        for (index, interface) in interfaces.iter().enumerate() {
            if interface.isState == wlan_interface_state_connected {
                let value: i32 = 1;
                let status = unsafe {
                    (api.set_interface)(
                        handle,
                        &interface.InterfaceGuid,
                        wlan_intf_opcode_media_streaming_mode,
                        std::mem::size_of::<i32>() as u32,
                        (&value as *const i32).cast::<c_void>(),
                        std::ptr::null(),
                    )
                };
                if status == ERROR_SUCCESS {
                    info!("WLAN interface {} is now in low latency mode", index);
                }
            }
        }

        unsafe { (api.free_memory)(interface_list.cast::<c_void>()) };
        Some(Self { api, handle })
    }
}

impl Drop for WlanSession {
    fn drop(&mut self) {
        unsafe { (self.api.close_handle)(self.handle, std::ptr::null()) };
    }
}

struct NtTimerApi {
    _library: Library,
    query: NtQueryTimerResolution,
    set: NtSetTimerResolution,
}

static NT_TIMER_API: OnceLock<Option<NtTimerApi>> = OnceLock::new();

fn load_nt_timer_api() -> Option<NtTimerApi> {
    let library = Library::load_system("ntdll.dll")?;
    let query: NtQueryTimerResolution = unsafe { library.function("NtQueryTimerResolution") }?;
    let set: NtSetTimerResolution = unsafe { library.function("NtSetTimerResolution") }?;
    Some(NtTimerApi {
        _library: library,
        query,
        set,
    })
}

fn nt_set_timer_resolution(use_maximum: bool) -> bool {
    let Some(api) = NT_TIMER_API.get_or_init(load_nt_timer_api).as_ref() else {
        return false;
    };
    let mut maximum: u32 = 0;
    let mut minimum: u32 = 0;
    let mut current: u32 = 0;
    if unsafe { (api.query)(&mut minimum, &mut maximum, &mut current) } < 0 {
        return false;
    }
    let desired = if use_maximum { maximum } else { minimum };
    unsafe { (api.set)(desired, 1, &mut current) >= 0 }
}

pub fn nt_set_timer_resolution_max() -> bool {
    nt_set_timer_resolution(true)
}

pub fn nt_set_timer_resolution_min() -> bool {
    nt_set_timer_resolution(false)
}

pub fn mouse_keys_state() -> Option<MOUSEKEYS> {
    let mut state = MOUSEKEYS {
        cbSize: std::mem::size_of::<MOUSEKEYS>() as u32,
        ..Default::default()
    };
    let queried = unsafe {
        SystemParametersInfoW(
            SPI_GETMOUSEKEYS,
            0,
            Some((&mut state as *mut MOUSEKEYS).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    match queried {
        Ok(()) => Some(state),
        Err(err) => {
            warn!(
                "Unable to get current state of Mouse Keys: {}",
                err.code().0 & 0xFFFF
            );
            None
        }
    }
}

struct MouseKeysRestore {
    previous: Option<MOUSEKEYS>,
    enabled: bool,
}

static MOUSE_KEYS: Mutex<MouseKeysRestore> = Mutex::new(MouseKeysRestore {
    previous: None,
    enabled: false,
});

fn mouse_keys_restore() -> MutexGuard<'static, MouseKeysRestore> {
    MOUSE_KEYS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn enable_mouse_keys() {
    if unsafe { GetSystemMetrics(SM_MOUSEPRESENT) } != 0 {
        return;
    }
    if let Some(previous) = set_mouse_keys_on() {
        let mut restore = mouse_keys_restore();
        if !restore.enabled {
            restore.previous = Some(previous);
        }
        restore.enabled = true;
    }
}

fn restore_enabled_mouse_keys() {
    let mut restore = mouse_keys_restore();
    if !restore.enabled {
        return;
    }
    restore.enabled = false;
    if let Some(previous) = restore.previous {
        restore_mouse_keys(previous);
    }
}

fn set_mouse_keys_on() -> Option<MOUSEKEYS> {
    info!(
        "A mouse was not detected. Sunshine will enable Mouse Keys while streaming to force the mouse cursor to appear."
    );

    let previous = mouse_keys_state()?;
    let mut new_state = MOUSEKEYS {
        cbSize: std::mem::size_of::<MOUSEKEYS>() as u32,
        dwFlags: MKF_MOUSEKEYSON | MKF_AVAILABLE,
        iMaxSpeed: MOUSE_KEYS_MAX_SPEED,
        iTimeToMaxSpeed: MOUSE_KEYS_TIME_TO_MAX_SPEED,
        ..Default::default()
    };
    let set = unsafe {
        SystemParametersInfoW(
            SPI_SETMOUSEKEYS,
            0,
            Some((&mut new_state as *mut MOUSEKEYS).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    match set {
        Ok(()) => Some(previous),
        Err(err) => {
            warn!("Unable to enable Mouse Keys: {}", err.code().0 & 0xFFFF);
            None
        }
    }
}

fn restore_mouse_keys(mut previous: MOUSEKEYS) {
    let restored = unsafe {
        SystemParametersInfoW(
            SPI_SETMOUSEKEYS,
            0,
            Some((&mut previous as *mut MOUSEKEYS).cast::<c_void>()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if let Err(err) = restored {
        warn!(
            "Unable to restore original state of Mouse Keys: {}",
            err.code().0 & 0xFFFF
        );
    }
}

pub fn promote_process_priority() {
    let _ = unsafe { SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS) };
}

pub fn demote_process_priority() {
    let _ = unsafe { SetPriorityClass(GetCurrentProcess(), NORMAL_PRIORITY_CLASS) };
}

pub struct StreamingGuard {
    used_nt_set_timer_resolution: bool,
    wlan_session: Option<WlanSession>,
    stopped: bool,
}

pub fn streaming_will_start(nvprefs: Option<&mut NvprefsInterface>) -> StreamingGuard {
    let _ = wlan_api();

    let _ = unsafe { DwmEnableMMCSS(true) };

    let used_nt_set_timer_resolution = if nt_set_timer_resolution_max() {
        true
    } else {
        error!("NtSetTimerResolution() failed, falling back to timeBeginPeriod()");
        unsafe { timeBeginPeriod(1) };
        false
    };

    promote_process_priority();

    if let Some(nvprefs) = nvprefs {
        nvprefs.apply_profiles();
    }

    let wlan_session = wlan_api().and_then(WlanSession::enable_media_streaming);
    enable_mouse_keys();

    StreamingGuard {
        used_nt_set_timer_resolution,
        wlan_session,
        stopped: false,
    }
}

impl StreamingGuard {
    pub fn streaming_will_stop(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;

        demote_process_priority();

        if self.used_nt_set_timer_resolution {
            self.used_nt_set_timer_resolution = false;
            if !nt_set_timer_resolution_min() {
                error!(
                    "nt_set_timer_resolution_min() failed even though nt_set_timer_resolution_max() succeeded"
                );
            }
        } else {
            unsafe { timeEndPeriod(1) };
        }

        let _ = unsafe { DwmEnableMMCSS(false) };

        self.wlan_session = None;

        restore_enabled_mouse_keys();
    }
}

impl Drop for StreamingGuard {
    fn drop(&mut self) {
        self.streaming_will_stop();
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Threading::GetPriorityClass;

    use std::sync::Mutex;

    use super::*;

    static PROCESS_STATE_LOCK: Mutex<()> = Mutex::new(());

    type StateGuards = (
        std::sync::MutexGuard<'static, ()>,
        std::sync::MutexGuard<'static, ()>,
    );

    fn lock_process_state() -> StateGuards {
        let launch = crate::process::LAUNCH_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = PROCESS_STATE_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (launch, state)
    }

    #[test]
    fn process_priority_is_promoted_and_demoted() {
        let _guard = lock_process_state();
        promote_process_priority();
        assert_eq!(
            unsafe { GetPriorityClass(GetCurrentProcess()) },
            HIGH_PRIORITY_CLASS.0
        );
        demote_process_priority();
        assert_eq!(
            unsafe { GetPriorityClass(GetCurrentProcess()) },
            NORMAL_PRIORITY_CLASS.0
        );
    }

    #[test]
    fn nt_timer_resolution_round_trips() {
        let _guard = lock_process_state();
        assert!(nt_set_timer_resolution_max());
        assert!(nt_set_timer_resolution_min());
    }

    #[test]
    fn timer_resolution_max_makes_sleep_precise() {
        let _guard = lock_process_state();
        assert!(nt_set_timer_resolution_max());
        let started = std::time::Instant::now();
        for _ in 0..10 {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let elapsed = started.elapsed();
        assert!(nt_set_timer_resolution_min());
        assert!(
            elapsed < std::time::Duration::from_millis(120),
            "{elapsed:?}"
        );
    }

    #[test]
    fn wlan_api_loads_or_is_absent() {
        let _ = wlan_api();
    }

    #[test]
    fn mouse_keys_state_is_readable() {
        let state = mouse_keys_state().expect("SPI_GETMOUSEKEYS");
        assert_eq!(state.cbSize as usize, std::mem::size_of::<MOUSEKEYS>());
    }
}
