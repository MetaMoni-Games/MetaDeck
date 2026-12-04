use std::ffi::c_void;
use std::fmt;
use std::mem::size_of;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::thread::JoinHandle;

use vigem_client::Client;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, ERROR_OPERATION_ABORTED, HANDLE,
};
use windows::Win32::Storage::FileSystem::{FILE_READ_DATA, FILE_WRITE_DATA};
use windows::Win32::System::IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Ioctl::{FILE_DEVICE_BUS_EXTENDER, METHOD_BUFFERED};
use windows::Win32::System::Threading::CreateEventW;
use windows::core::PCWSTR;

pub const IOCTL_VIGEM_BASE: u32 = 0x801;
pub const VIGEM_TARGETS_MAX: u32 = u16::MAX as u32;
pub const DUALSHOCK4_WIRED_TARGET_TYPE: i32 = 2;
pub const DS4_VENDOR_ID: u16 = 0x054C;
pub const DS4_PRODUCT_ID: u16 = 0x05C4;
pub const DS4_REPORT_EX_SIZE: usize = 63;

const fn busenum_ioctl(access: u32, index: u32) -> u32 {
    (FILE_DEVICE_BUS_EXTENDER << 16) | (access << 14) | (index << 2) | METHOD_BUFFERED
}

const fn busenum_w_ioctl(index: u32) -> u32 {
    busenum_ioctl(FILE_WRITE_DATA.0, index)
}

const fn busenum_rw_ioctl(index: u32) -> u32 {
    busenum_ioctl(FILE_WRITE_DATA.0 | FILE_READ_DATA.0, index)
}

pub const IOCTL_VIGEM_PLUGIN_TARGET: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE);
pub const IOCTL_VIGEM_UNPLUG_TARGET: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x001);
pub const IOCTL_VIGEM_CHECK_VERSION: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x002);
pub const IOCTL_VIGEM_WAIT_DEVICE_READY: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x003);
pub const IOCTL_XUSB_REQUEST_NOTIFICATION: u32 = busenum_rw_ioctl(IOCTL_VIGEM_BASE + 0x200);
pub const IOCTL_XUSB_SUBMIT_REPORT: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x201);
pub const IOCTL_DS4_SUBMIT_REPORT: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x202);
pub const IOCTL_DS4_REQUEST_NOTIFICATION: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x203);

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginTarget {
    pub size: u32,
    pub serial_no: u32,
    pub target_type: i32,
    pub vendor_id: u16,
    pub product_id: u16,
}

impl PluginTarget {
    pub fn ds4(serial_no: u32) -> Self {
        Self {
            size: size_of::<Self>() as u32,
            serial_no,
            target_type: DUALSHOCK4_WIRED_TARGET_TYPE,
            vendor_id: DS4_VENDOR_ID,
            product_id: DS4_PRODUCT_ID,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnplugTarget {
    pub size: u32,
    pub serial_no: u32,
}

impl UnplugTarget {
    pub fn new(serial_no: u32) -> Self {
        Self {
            size: size_of::<Self>() as u32,
            serial_no,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WaitDeviceReady {
    pub size: u32,
    pub serial_no: u32,
}

impl WaitDeviceReady {
    pub fn new(serial_no: u32) -> Self {
        Self {
            size: size_of::<Self>() as u32,
            serial_no,
        }
    }
}

#[repr(C, packed)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ds4SubmitReportEx {
    pub size: u32,
    pub serial_no: u32,
    pub report: [u8; DS4_REPORT_EX_SIZE],
}

impl Ds4SubmitReportEx {
    pub fn new(serial_no: u32, report: [u8; DS4_REPORT_EX_SIZE]) -> Self {
        Self {
            size: size_of::<Self>() as u32,
            serial_no,
            report,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ds4RequestNotification {
    pub size: u32,
    pub serial_no: u32,
    pub small_motor: u8,
    pub large_motor: u8,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl Ds4RequestNotification {
    pub fn new(serial_no: u32) -> Self {
        Self {
            size: size_of::<Self>() as u32,
            serial_no,
            small_motor: 0,
            large_motor: 0,
            red: 0,
            green: 0,
            blue: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ds4Output {
    pub large_motor: u8,
    pub small_motor: u8,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

impl From<&Ds4RequestNotification> for Ds4Output {
    fn from(request: &Ds4RequestNotification) -> Self {
        Self {
            large_motor: request.large_motor,
            small_motor: request.small_motor,
            red: request.red,
            green: request.green,
            blue: request.blue,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawVigemError {
    Io(u32),
    NoFreeSlot,
    InvalidTarget,
    NotSupported,
}

impl fmt::Display for RawVigemError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RawVigemError::Io(code) => write!(formatter, "win error: {code}"),
            RawVigemError::NoFreeSlot => formatter.write_str("no free slot"),
            RawVigemError::InvalidTarget => formatter.write_str("invalid target"),
            RawVigemError::NotSupported => formatter.write_str("not supported by the driver"),
        }
    }
}

impl std::error::Error for RawVigemError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusHandle(isize);

impl BusHandle {
    pub fn of(client: &Client) -> Self {
        Self(client.as_raw_handle() as isize)
    }

    fn handle(self) -> HANDLE {
        HANDLE(self.0 as *mut c_void)
    }
}

fn win32_code(error: &windows::core::Error) -> u32 {
    (error.code().0 as u32) & 0xFFFF
}

fn io_control(
    bus: BusHandle,
    code: u32,
    input: *const c_void,
    input_size: u32,
    output: *mut c_void,
    output_size: u32,
) -> Result<(), u32> {
    let event = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
        .map_err(|error| win32_code(&error))?;
    let mut overlapped = OVERLAPPED {
        hEvent: event,
        ..OVERLAPPED::default()
    };
    let mut transferred = 0u32;
    let _ = unsafe {
        DeviceIoControl(
            bus.handle(),
            code,
            (!input.is_null()).then_some(input),
            input_size,
            (!output.is_null()).then_some(output),
            output_size,
            Some(&mut transferred),
            Some(&mut overlapped),
        )
    };
    let result = unsafe { GetOverlappedResult(bus.handle(), &overlapped, &mut transferred, true) };
    let _ = unsafe { CloseHandle(event) };
    result.map_err(|error| win32_code(&error))
}

fn io_control_in<T>(bus: BusHandle, code: u32, input: &T) -> Result<(), u32> {
    io_control(
        bus,
        code,
        std::ptr::from_ref(input).cast(),
        size_of::<T>() as u32,
        std::ptr::null_mut(),
        0,
    )
}

pub fn plugin_ds4(bus: BusHandle) -> Result<u32, RawVigemError> {
    for serial_no in 1..=VIGEM_TARGETS_MAX {
        let plugin = PluginTarget::ds4(serial_no);
        if io_control_in(bus, IOCTL_VIGEM_PLUGIN_TARGET, &plugin).is_ok() {
            let _ = io_control_in(
                bus,
                IOCTL_VIGEM_WAIT_DEVICE_READY,
                &WaitDeviceReady::new(serial_no),
            );
            return Ok(serial_no);
        }
    }
    Err(RawVigemError::NoFreeSlot)
}

pub fn unplug(bus: BusHandle, serial_no: u32) -> Result<(), RawVigemError> {
    io_control_in(
        bus,
        IOCTL_VIGEM_UNPLUG_TARGET,
        &UnplugTarget::new(serial_no),
    )
    .map_err(RawVigemError::Io)
}

pub fn submit_ds4_report_ex(
    bus: BusHandle,
    serial_no: u32,
    report: [u8; DS4_REPORT_EX_SIZE],
) -> Result<(), RawVigemError> {
    let submit = Ds4SubmitReportEx::new(serial_no, report);
    match io_control_in(bus, IOCTL_DS4_SUBMIT_REPORT, &submit) {
        Ok(()) => Ok(()),
        Err(code) if code == ERROR_ACCESS_DENIED.0 => Err(RawVigemError::InvalidTarget),
        Err(code) if code == ERROR_INVALID_PARAMETER.0 => Err(RawVigemError::NotSupported),
        Err(_) => Ok(()),
    }
}

pub fn request_ds4_notification(bus: BusHandle, serial_no: u32) -> Result<Ds4Output, u32> {
    let mut request = Ds4RequestNotification::new(serial_no);
    let size = size_of::<Ds4RequestNotification>() as u32;
    io_control(
        bus,
        IOCTL_DS4_REQUEST_NOTIFICATION,
        std::ptr::from_ref(&request).cast(),
        size,
        std::ptr::from_mut(&mut request).cast(),
        size,
    )?;
    Ok(Ds4Output::from(&request))
}

pub fn is_notification_end(code: u32) -> bool {
    code == ERROR_ACCESS_DENIED.0 || code == ERROR_OPERATION_ABORTED.0
}

pub fn spawn_ds4_notification_thread(
    client: Arc<Client>,
    serial_no: u32,
    mut on_output: impl FnMut(Ds4Output) + Send + 'static,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let bus = BusHandle::of(&client);
        loop {
            match request_ds4_notification(bus, serial_no) {
                Ok(output) => on_output(output),
                Err(code) if is_notification_end(code) => break,
                Err(code) => {
                    tracing::warn!("DS4 notification request ended with win error {}", code);
                    break;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ioctl_codes_match_the_known_vigem_client_values() {
        assert_eq!(IOCTL_VIGEM_PLUGIN_TARGET, 0x2AA004);
        assert_eq!(IOCTL_VIGEM_UNPLUG_TARGET, 0x2AA008);
        assert_eq!(IOCTL_VIGEM_CHECK_VERSION, 0x2AA00C);
        assert_eq!(IOCTL_VIGEM_WAIT_DEVICE_READY, 0x2AA010);
        assert_eq!(IOCTL_XUSB_REQUEST_NOTIFICATION, 0x2AE804);
        assert_eq!(IOCTL_XUSB_SUBMIT_REPORT, 0x2AA808);
        assert_eq!(IOCTL_DS4_SUBMIT_REPORT, 0x2AA80C);
    }

    #[test]
    fn ds4_notification_ioctl_follows_the_submit_report_index() {
        assert_eq!(IOCTL_DS4_REQUEST_NOTIFICATION, 0x2AA810);
        assert_eq!(IOCTL_DS4_REQUEST_NOTIFICATION, IOCTL_DS4_SUBMIT_REPORT + 4);
    }

    #[test]
    fn structure_sizes_match_the_driver_headers() {
        assert_eq!(size_of::<PluginTarget>(), 16);
        assert_eq!(size_of::<UnplugTarget>(), 8);
        assert_eq!(size_of::<WaitDeviceReady>(), 8);
        assert_eq!(size_of::<Ds4SubmitReportEx>(), 8 + 63);
        assert_eq!(size_of::<Ds4RequestNotification>(), 16);
    }

    #[test]
    fn plugin_request_describes_a_dualshock4() {
        let plugin = PluginTarget::ds4(3);
        assert_eq!(plugin.size, 16);
        assert_eq!(plugin.serial_no, 3);
        assert_eq!(plugin.target_type, 2);
        assert_eq!({ plugin.vendor_id }, 0x054C);
        assert_eq!({ plugin.product_id }, 0x05C4);
    }

    #[test]
    fn submit_request_carries_size_serial_and_report() {
        let mut report = [0u8; DS4_REPORT_EX_SIZE];
        report[0] = 0x80;
        report[62] = 0x7F;
        let submit = Ds4SubmitReportEx::new(9, report);
        let bytes: [u8; 71] = unsafe { std::mem::transmute(submit) };
        assert_eq!(&bytes[0..4], &71u32.to_le_bytes());
        assert_eq!(&bytes[4..8], &9u32.to_le_bytes());
        assert_eq!(bytes[8], 0x80);
        assert_eq!(bytes[70], 0x7F);
    }

    #[test]
    fn notification_request_orders_small_motor_before_large_motor() {
        let mut request = Ds4RequestNotification::new(4);
        request.small_motor = 1;
        request.large_motor = 2;
        request.red = 3;
        request.green = 4;
        request.blue = 5;
        let bytes: [u8; 16] = unsafe { std::mem::transmute(request) };
        assert_eq!(&bytes[0..4], &16u32.to_le_bytes());
        assert_eq!(&bytes[4..8], &4u32.to_le_bytes());
        assert_eq!(&bytes[8..13], &[1, 2, 3, 4, 5]);
        let output = Ds4Output::from(&request);
        assert_eq!(output.large_motor, 2);
        assert_eq!(output.small_motor, 1);
        assert_eq!((output.red, output.green, output.blue), (3, 4, 5));
    }

    #[test]
    fn notification_ends_on_abort_or_access_denied_only() {
        assert!(is_notification_end(995));
        assert!(is_notification_end(5));
        assert!(!is_notification_end(87));
    }

    #[test]
    fn target_limits_match_the_client() {
        assert_eq!(VIGEM_TARGETS_MAX, 65535);
        assert_eq!(IOCTL_VIGEM_BASE, 0x801);
    }
}
