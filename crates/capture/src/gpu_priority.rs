use std::ffi::c_void;

use tracing::{error, info, warn};
use windows::Win32::Foundation::{HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_INC_BASE_PRIORITY_NAME, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::core::{Owned, PCWSTR, s};

const NVIDIA_VENDOR_ID: u32 = 0x10DE;
const KMTQAITYPE_WDDM_2_7_CAPS: u32 = 70;

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
enum SchedulingPriorityClass {
    Idle = 0,
    BelowNormal = 1,
    Normal = 2,
    AboveNormal = 3,
    High = 4,
    Realtime = 5,
}

#[repr(C)]
struct OpenAdapterFromLuid {
    adapter_luid: LUID,
    adapter: u32,
}

#[repr(C)]
struct QueryAdapterInfo {
    adapter: u32,
    info_type: u32,
    private_driver_data: *mut c_void,
    private_driver_data_size: u32,
}

#[repr(C)]
struct CloseAdapter {
    adapter: u32,
}

type SetProcessSchedulingPriorityClassFn = unsafe extern "system" fn(HANDLE, i32) -> i32;
type OpenAdapterFromLuidFn = unsafe extern "system" fn(*mut OpenAdapterFromLuid) -> i32;
type QueryAdapterInfoFn = unsafe extern "system" fn(*mut QueryAdapterInfo) -> i32;
type CloseAdapterFn = unsafe extern "system" fn(*mut CloseAdapter) -> i32;

const HW_SCH_ENABLED_BIT: u32 = 1 << 1;

fn raise_base_priority_privilege() {
    let mut token = HANDLE::default();
    let opened = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
    };
    if opened.is_err() {
        return;
    }
    let token = unsafe { Owned::new(token) };

    let mut luid = LUID::default();
    let looked_up =
        unsafe { LookupPrivilegeValueW(PCWSTR::null(), SE_INC_BASE_PRIORITY_NAME, &mut luid) };
    if looked_up.is_err() {
        return;
    }

    let mut privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        ..Default::default()
    };
    privileges.Privileges[0].Luid = luid;
    privileges.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;

    let adjusted = unsafe {
        AdjustTokenPrivileges(
            *token,
            false,
            Some(&privileges),
            std::mem::size_of::<TOKEN_PRIVILEGES>() as u32,
            None,
            None,
        )
    };
    if adjusted.is_err() {
        warn!("Could not set privilege to increase GPU priority");
    }
}

fn check_hags(
    adapter_luid: LUID,
    open_adapter: Option<OpenAdapterFromLuidFn>,
    query_adapter_info: Option<QueryAdapterInfoFn>,
    close_adapter: Option<CloseAdapterFn>,
) -> bool {
    let (Some(open_adapter), Some(query_adapter_info), Some(close_adapter)) =
        (open_adapter, query_adapter_info, close_adapter)
    else {
        error!("Couldn't load d3dkmt functions from gdi32.dll to determine GPU HAGS status");
        return false;
    };

    let mut adapter = OpenAdapterFromLuid {
        adapter_luid,
        adapter: 0,
    };
    if unsafe { open_adapter(&mut adapter) } < 0 {
        error!("D3DKMTOpenAdapterFromLuid() failed while trying to determine GPU HAGS status");
        return false;
    }

    let mut caps: u32 = 0;
    let mut query = QueryAdapterInfo {
        adapter: adapter.adapter,
        info_type: KMTQAITYPE_WDDM_2_7_CAPS,
        private_driver_data: (&mut caps as *mut u32).cast::<c_void>(),
        private_driver_data_size: std::mem::size_of::<u32>() as u32,
    };

    let result = if unsafe { query_adapter_info(&mut query) } >= 0 {
        caps & HW_SCH_ENABLED_BIT != 0
    } else {
        warn!("D3DKMTQueryAdapterInfo() failed while trying to determine GPU HAGS status");
        false
    };

    let mut close = CloseAdapter {
        adapter: adapter.adapter,
    };
    if unsafe { close_adapter(&mut close) } < 0 {
        error!("D3DKMTCloseAdapter() failed while trying to determine GPU HAGS status");
    }

    result
}

fn load_gdi32_function<T: Copy>(name: windows::core::PCSTR) -> Option<T> {
    assert_eq!(
        std::mem::size_of::<T>(),
        std::mem::size_of::<unsafe extern "system" fn() -> isize>(),
        "gdi32 exports are loaded as function pointers only"
    );
    let gdi32 = unsafe { GetModuleHandleA(s!("GDI32")) }.ok()?;
    let address = unsafe { GetProcAddress(gdi32, name) }?;
    Some(unsafe { std::mem::transmute_copy::<unsafe extern "system" fn() -> isize, T>(&address) })
}

pub fn raise_gpu_scheduling_priority(adapter_luid: LUID, vendor_id: u32, nv_realtime_hags: bool) {
    raise_base_priority_privilege();

    let set_priority = load_gdi32_function::<SetProcessSchedulingPriorityClassFn>(s!(
        "D3DKMTSetProcessSchedulingPriorityClass"
    ));
    let Some(set_priority) = set_priority else {
        error!(
            "Couldn't load D3DKMTSetProcessSchedulingPriorityClass function from gdi32.dll to adjust GPU priority"
        );
        return;
    };

    let hags_enabled = check_hags(
        adapter_luid,
        load_gdi32_function::<OpenAdapterFromLuidFn>(s!("D3DKMTOpenAdapterFromLuid")),
        load_gdi32_function::<QueryAdapterInfoFn>(s!("D3DKMTQueryAdapterInfo")),
        load_gdi32_function::<CloseAdapterFn>(s!("D3DKMTCloseAdapter")),
    );

    let mut priority = SchedulingPriorityClass::Realtime;
    if vendor_id == NVIDIA_VENDOR_ID && hags_enabled && !nv_realtime_hags {
        priority = SchedulingPriorityClass::High;
    }

    info!(
        "Active GPU has HAGS {}",
        if hags_enabled { "enabled" } else { "disabled" }
    );
    info!(
        "Using {} GPU priority",
        if priority == SchedulingPriorityClass::High {
            "high"
        } else {
            "realtime"
        }
    );

    let status = unsafe { set_priority(GetCurrentProcess(), priority as i32) };
    if status < 0 {
        warn!(
            "Failed to adjust GPU priority. Please run application as administrator for optimal performance."
        );
    }
}
