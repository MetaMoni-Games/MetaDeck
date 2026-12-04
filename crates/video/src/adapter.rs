use meta_deck_capture::{AdapterInfo, DeviceRole, GpuDevice};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory4};

use crate::error::{Result, VideoError};

pub fn create_encode_device(adapter: &AdapterInfo) -> Result<GpuDevice> {
    let factory: IDXGIFactory4 =
        unsafe { CreateDXGIFactory1() }.map_err(|source| VideoError::Windows {
            call: "CreateDXGIFactory1",
            source,
        })?;
    let adapter: IDXGIAdapter1 =
        unsafe { factory.EnumAdapterByLuid(adapter.luid()) }.map_err(|source| {
            VideoError::Windows {
                call: "IDXGIFactory4::EnumAdapterByLuid",
                source,
            }
        })?;
    Ok(GpuDevice::new(&adapter, DeviceRole::Encode)?)
}
