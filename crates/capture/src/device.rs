use tracing::{error, info, warn};
use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_9_1, D3D_FEATURE_LEVEL_9_2,
    D3D_FEATURE_LEVEL_9_3, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter1, IDXGIDevice, IDXGIDevice1};
use windows::core::Interface;

use crate::d3d_helpers::hresult_code;
use crate::error::{CaptureError, Result, windows_error};

pub const FEATURE_LEVELS: [D3D_FEATURE_LEVEL; 7] = [
    D3D_FEATURE_LEVEL_11_1,
    D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_9_3,
    D3D_FEATURE_LEVEL_9_2,
    D3D_FEATURE_LEVEL_9_1,
];

const GPU_THREAD_PRIORITY: i32 = 7;
const MAXIMUM_FRAME_LATENCY: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceRole {
    Capture,
    Encode,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    pub description: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub dedicated_video_memory: usize,
    pub dedicated_system_memory: usize,
    pub shared_system_memory: usize,
    pub luid_low: u32,
    pub luid_high: i32,
}

impl AdapterInfo {
    pub fn from_adapter(adapter: &IDXGIAdapter1) -> Result<AdapterInfo> {
        let desc =
            unsafe { adapter.GetDesc1() }.map_err(windows_error("IDXGIAdapter1::GetDesc1"))?;
        Ok(AdapterInfo {
            description: wide_to_string(&desc.Description),
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            dedicated_video_memory: desc.DedicatedVideoMemory,
            dedicated_system_memory: desc.DedicatedSystemMemory,
            shared_system_memory: desc.SharedSystemMemory,
            luid_low: desc.AdapterLuid.LowPart,
            luid_high: desc.AdapterLuid.HighPart,
        })
    }

    pub fn luid(&self) -> LUID {
        LUID {
            LowPart: self.luid_low,
            HighPart: self.luid_high,
        }
    }
}

pub fn wide_to_string(wide: &[u16]) -> String {
    let end = wide
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

#[derive(Clone, Debug)]
pub struct GpuDevice {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    feature_level: D3D_FEATURE_LEVEL,
    adapter: AdapterInfo,
}

impl GpuDevice {
    pub fn new(adapter: &IDXGIAdapter1, role: DeviceRole) -> Result<GpuDevice> {
        let flags = match role {
            DeviceRole::Capture => D3D11_CREATE_DEVICE_FLAG(0),
            DeviceRole::Encode => D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        };

        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut feature_level = D3D_FEATURE_LEVEL::default();
        unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                Some(&FEATURE_LEVELS),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut feature_level),
                Some(&mut context),
            )
        }
        .map_err(|source| {
            match role {
                DeviceRole::Capture => {
                    error!(
                        "Failed to create D3D11 device [0x{:08X}]",
                        hresult_code(&source)
                    )
                }
                DeviceRole::Encode => error!(
                    "Failed to create encoder D3D11 device [0x{:08X}]",
                    hresult_code(&source)
                ),
            }
            CaptureError::Windows {
                context: "D3D11CreateDevice",
                source,
            }
        })?;

        let (Some(device), Some(context)) = (device, context) else {
            return Err(CaptureError::Invalid(
                "D3D11CreateDevice returned no device or context".into(),
            ));
        };

        let adapter_info = AdapterInfo::from_adapter(adapter)?;
        let gpu_device = GpuDevice {
            device,
            context,
            feature_level,
            adapter: adapter_info,
        };

        gpu_device.apply_priorities(role)?;
        Ok(gpu_device)
    }

    pub(crate) fn from_duplication_test(
        adapter: &IDXGIAdapter1,
        device: ID3D11Device,
    ) -> Result<GpuDevice> {
        let context = unsafe { device.GetImmediateContext() }
            .map_err(windows_error("ID3D11Device::GetImmediateContext"))?;
        let feature_level = unsafe { device.GetFeatureLevel() };
        let gpu_device = GpuDevice {
            device,
            context,
            feature_level,
            adapter: AdapterInfo::from_adapter(adapter)?,
        };

        gpu_device.apply_priorities(DeviceRole::Capture)?;
        Ok(gpu_device)
    }

    fn apply_priorities(&self, role: DeviceRole) -> Result<()> {
        let dxgi_device: IDXGIDevice = self.device.cast().map_err(|source| {
            warn!(
                "Failed to query DXGI interface from device [0x{:08X}]",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "ID3D11Device::cast<IDXGIDevice>",
                source,
            }
        })?;

        if unsafe { dxgi_device.SetGPUThreadPriority(GPU_THREAD_PRIORITY) }.is_err() {
            match role {
                DeviceRole::Capture => warn!(
                    "Failed to increase capture GPU thread priority. Please run application as administrator for optimal performance."
                ),
                DeviceRole::Encode => warn!(
                    "Failed to increase encoding GPU thread priority. Please run application as administrator for optimal performance."
                ),
            }
        }

        if role == DeviceRole::Capture {
            let dxgi_device1: IDXGIDevice1 = self.device.cast().map_err(|source| {
                error!(
                    "Failed to query DXGI interface from device [0x{:08X}]",
                    hresult_code(&source)
                );
                CaptureError::Windows {
                    context: "ID3D11Device::cast<IDXGIDevice1>",
                    source,
                }
            })?;
            if let Err(source) =
                unsafe { dxgi_device1.SetMaximumFrameLatency(MAXIMUM_FRAME_LATENCY) }
            {
                warn!(
                    "Failed to set maximum frame latency [0x{:08X}]",
                    hresult_code(&source)
                );
            }
        }

        Ok(())
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub fn context(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    pub fn feature_level(&self) -> D3D_FEATURE_LEVEL {
        self.feature_level
    }

    pub fn adapter(&self) -> &AdapterInfo {
        &self.adapter
    }

    pub fn log_adapter(&self) {
        info!(
            "\nDevice Description : {}\nDevice Vendor ID   : 0x{:X}\nDevice Device ID   : 0x{:X}\nDevice Video Mem   : {} MiB\nDevice Sys Mem     : {} MiB\nShare Sys Mem      : {} MiB\nFeature Level      : 0x{:X}",
            self.adapter.description,
            self.adapter.vendor_id,
            self.adapter.device_id,
            self.adapter.dedicated_video_memory / 1_048_576,
            self.adapter.dedicated_system_memory / 1_048_576,
            self.adapter.shared_system_memory / 1_048_576,
            self.feature_level.0,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_strings_stop_at_the_first_nul() {
        let mut buffer = [0u16; 8];
        for (index, unit) in "GPU".encode_utf16().enumerate() {
            buffer[index] = unit;
        }
        assert_eq!(wide_to_string(&buffer), "GPU");
        assert_eq!(wide_to_string(&[0x41, 0x42]), "AB");
    }

    #[test]
    fn feature_levels_match_sunshine_order() {
        assert_eq!(FEATURE_LEVELS.len(), 7);
        assert_eq!(FEATURE_LEVELS[0], D3D_FEATURE_LEVEL_11_1);
        assert_eq!(FEATURE_LEVELS[6], D3D_FEATURE_LEVEL_9_1);
    }
}
