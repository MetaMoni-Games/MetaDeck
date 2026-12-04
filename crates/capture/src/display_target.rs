use std::thread;
use std::time::Duration;

use tracing::{debug, error, warn};
use windows::Win32::Foundation::{E_ACCESSDENIED, HMODULE, POINT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_NOT_FOUND, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput,
    IDXGIOutput1,
};
use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::Interface;

use crate::d3d_helpers::hresult_code;
use crate::device::{FEATURE_LEVELS, wide_to_string};
use crate::error::{CaptureError, Result, windows_error};
use crate::process_state::{request_display_awake_once, sync_thread_desktop};
use crate::rotation::Rotation;

const DUPLICATION_RETRY_DELAY: Duration = Duration::from_millis(200);
const OUTPUT_SEARCH_TRIES: u32 = 2;
const DISPLAY_POWER_ON_DELAY: Duration = Duration::from_millis(500);

#[derive(Clone, Debug)]
pub struct DisplayTarget {
    pub(crate) factory: IDXGIFactory1,
    pub(crate) adapter: IDXGIAdapter1,
    pub(crate) output: IDXGIOutput,
    pub(crate) tested_device: ID3D11Device,
    pub device_name: String,
    pub offset_x: i32,
    pub offset_y: i32,
    pub width: i32,
    pub height: i32,
    pub width_before_rotation: i32,
    pub height_before_rotation: i32,
    pub rotation: Rotation,
    pub env_width: i32,
    pub env_height: i32,
}

fn create_factory() -> Result<IDXGIFactory1> {
    unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }.map_err(|source| {
        error!(
            "Failed to create DXGIFactory1 [0x{:08X}]",
            hresult_code(&source)
        );
        CaptureError::Windows {
            context: "CreateDXGIFactory1",
            source,
        }
    })
}

pub(crate) fn primary_monitor() -> HMONITOR {
    unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) }
}

pub(crate) fn enumerate_adapters(factory: &IDXGIFactory1) -> Vec<IDXGIAdapter1> {
    let mut adapters = Vec::new();
    let mut index = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
        adapters.push(adapter);
        index += 1;
    }
    adapters
}

pub(crate) fn enumerate_outputs(adapter: &IDXGIAdapter1) -> Vec<IDXGIOutput> {
    let mut outputs = Vec::new();
    let mut index = 0u32;
    loop {
        match unsafe { adapter.EnumOutputs(index) } {
            Ok(output) => outputs.push(output),
            Err(source) if source.code() == DXGI_ERROR_NOT_FOUND => break,
            Err(_) => break,
        }
        index += 1;
    }
    outputs
}

pub fn test_dxgi_duplication(
    adapter: &IDXGIAdapter1,
    output: &IDXGIOutput,
    enumeration_only: bool,
) -> bool {
    duplication_test_device(adapter, output, enumeration_only).is_some()
}

fn duplication_test_device(
    adapter: &IDXGIAdapter1,
    output: &IDXGIOutput,
    enumeration_only: bool,
) -> Option<ID3D11Device> {
    let mut device: Option<ID3D11Device> = None;
    let created = unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            Some(&FEATURE_LEVELS),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )
    };
    let device = match (created, device) {
        (Ok(()), Some(device)) => device,
        (Err(source), _) => {
            error!(
                "Failed to create D3D11 device for DD test [0x{:08X}]",
                hresult_code(&source)
            );
            return None;
        }
        (Ok(()), None) => {
            error!("Failed to create D3D11 device for DD test [no device returned]");
            return None;
        }
    };

    let Ok(output1) = output.cast::<IDXGIOutput1>() else {
        error!("Failed to query IDXGIOutput1 from the output");
        return None;
    };

    let mut last_code = 0u32;
    for _ in 0..2 {
        if !enumeration_only {
            sync_thread_desktop();
        }

        let duplicated = unsafe { output1.DuplicateOutput(&device) };
        match duplicated {
            Ok(_) => return Some(device),
            Err(source) => {
                last_code = hresult_code(&source);
                if enumeration_only && source.code() == E_ACCESSDENIED {
                    break;
                }
                thread::sleep(DUPLICATION_RETRY_DELAY);
            }
        }
    }

    error!("DuplicateOutput() test failed [0x{last_code:08X}]");
    None
}

impl DisplayTarget {
    pub fn select(adapter_name: &str, output_name: &str) -> Result<DisplayTarget> {
        let factory = create_factory()?;

        if output_name.is_empty() {
            let primary = primary_monitor();
            match DisplayTarget::search(&factory, adapter_name, output_name, Some(primary)) {
                Err(CaptureError::NoOutput) => {
                    warn!("Primary output is not capturable, using the first capturable output");
                }
                other => return other,
            }
        }

        DisplayTarget::search(&factory, adapter_name, output_name, None)
    }

    fn search(
        factory: &IDXGIFactory1,
        adapter_name: &str,
        output_name: &str,
        required_monitor: Option<HMONITOR>,
    ) -> Result<DisplayTarget> {
        for attempt in 0..OUTPUT_SEARCH_TRIES {
            for adapter in enumerate_adapters(factory) {
                let adapter_desc = unsafe { adapter.GetDesc1() }
                    .map_err(windows_error("IDXGIAdapter1::GetDesc1"))?;

                if !adapter_name.is_empty()
                    && wide_to_string(&adapter_desc.Description) != adapter_name
                {
                    continue;
                }

                for output in enumerate_outputs(&adapter) {
                    let desc = unsafe { output.GetDesc() }
                        .map_err(windows_error("IDXGIOutput::GetDesc"))?;
                    let device_name = wide_to_string(&desc.DeviceName);

                    if !output_name.is_empty() && device_name != output_name {
                        continue;
                    }

                    if let Some(monitor) = required_monitor
                        && desc.Monitor != monitor
                    {
                        continue;
                    }

                    if !desc.AttachedToDesktop.as_bool() {
                        continue;
                    }
                    if let Some(tested_device) = duplication_test_device(&adapter, &output, false) {
                        return Ok(DisplayTarget::from_desc(
                            factory.clone(),
                            adapter,
                            output,
                            tested_device,
                            device_name,
                            &desc,
                        ));
                    }
                }
            }

            if attempt == 0 {
                request_display_awake_once();
                thread::sleep(DISPLAY_POWER_ON_DELAY);
            }
        }

        error!("Failed to locate an output device");
        Err(CaptureError::NoOutput)
    }

    fn from_desc(
        factory: IDXGIFactory1,
        adapter: IDXGIAdapter1,
        output: IDXGIOutput,
        tested_device: ID3D11Device,
        device_name: String,
        desc: &windows::Win32::Graphics::Dxgi::DXGI_OUTPUT_DESC,
    ) -> DisplayTarget {
        let env_width = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) };
        let env_height = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) };

        let mut offset_x = desc.DesktopCoordinates.left;
        let mut offset_y = desc.DesktopCoordinates.top;
        let width = desc.DesktopCoordinates.right - offset_x;
        let height = desc.DesktopCoordinates.bottom - offset_y;

        let rotation = Rotation::from_dxgi(desc.Rotation);
        let (width_before_rotation, height_before_rotation) = if rotation.is_quarter_turn() {
            (height, width)
        } else {
            (width, height)
        };

        offset_x -= unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        offset_y -= unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };

        DisplayTarget {
            factory,
            adapter,
            output,
            tested_device,
            device_name,
            offset_x,
            offset_y,
            width,
            height,
            width_before_rotation,
            height_before_rotation,
            rotation,
            env_width,
            env_height,
        }
    }

    pub fn is_current(&self) -> bool {
        unsafe { self.factory.IsCurrent() }.as_bool()
    }

    pub fn adapter(&self) -> &IDXGIAdapter1 {
        &self.adapter
    }

    pub fn output(&self) -> &IDXGIOutput {
        &self.output
    }
}

pub fn adapter_vendor_ids() -> Vec<u32> {
    let Ok(factory) = create_factory() else {
        return Vec::new();
    };
    enumerate_adapters(&factory)
        .iter()
        .filter_map(|adapter| unsafe { adapter.GetDesc1() }.ok())
        .map(|desc| desc.VendorId)
        .collect()
}

pub fn display_names() -> Vec<String> {
    debug!("Detecting monitors...");

    sync_thread_desktop();

    let Ok(factory) = create_factory() else {
        return Vec::new();
    };

    let mut names = Vec::new();
    for adapter in enumerate_adapters(&factory) {
        let Ok(adapter_desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };

        debug!(
            "\n====== ADAPTER =====\nDevice Name      : {}\nDevice Vendor ID : 0x{:X}\nDevice Device ID : 0x{:X}\nDevice Video Mem : {} MiB\nDevice Sys Mem   : {} MiB\nShare Sys Mem    : {} MiB\n\n    ====== OUTPUT ======",
            wide_to_string(&adapter_desc.Description),
            adapter_desc.VendorId,
            adapter_desc.DeviceId,
            adapter_desc.DedicatedVideoMemory / 1_048_576,
            adapter_desc.DedicatedSystemMemory / 1_048_576,
            adapter_desc.SharedSystemMemory / 1_048_576,
        );

        for output in enumerate_outputs(&adapter) {
            let Ok(desc) = (unsafe { output.GetDesc() }) else {
                continue;
            };
            let device_name = wide_to_string(&desc.DeviceName);
            let width = desc.DesktopCoordinates.right - desc.DesktopCoordinates.left;
            let height = desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top;

            debug!(
                "\n    Output Name       : {}\n    AttachedToDesktop : {}\n    Resolution        : {}x{}\n",
                device_name,
                if desc.AttachedToDesktop.as_bool() {
                    "yes"
                } else {
                    "no"
                },
                width,
                height
            );

            if desc.AttachedToDesktop.as_bool() && test_dxgi_duplication(&adapter, &output, true) {
                names.push(device_name);
            }
        }
    }

    names
}
