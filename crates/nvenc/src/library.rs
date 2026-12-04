use std::mem;

use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{PCSTR, s, w};

use crate::bindings::{NV_ENCODE_API_FUNCTION_LIST, NV_ENCODE_API_FUNCTION_LIST_VER, NVENCSTATUS};
use crate::error::{NvencError, NvencStatus, Result};
use crate::version::decode_driver_version;

pub(crate) const LIBRARY_NAME: &str = "nvEncodeAPI64.dll";

type GetMaxSupportedVersionFn = unsafe extern "system" fn(*mut u32) -> NVENCSTATUS;
type CreateInstanceFn = unsafe extern "system" fn(*mut NV_ENCODE_API_FUNCTION_LIST) -> NVENCSTATUS;

pub(crate) struct Library {
    module: HMODULE,
}

impl Library {
    pub(crate) fn open() -> Result<Self> {
        let module =
            unsafe { LoadLibraryExW(w!("nvEncodeAPI64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .map_err(|source| NvencError::LibraryLoad {
                    library: LIBRARY_NAME,
                    source,
                })?;
        Ok(Self { module })
    }

    fn export(
        &self,
        name: PCSTR,
        label: &'static str,
    ) -> Result<unsafe extern "system" fn() -> isize> {
        unsafe { GetProcAddress(self.module, name) }
            .ok_or(NvencError::MissingExport { export: label })
    }

    pub(crate) fn max_supported_version(&self) -> Result<u32> {
        let export = self.export(
            s!("NvEncodeAPIGetMaxSupportedVersion"),
            "NvEncodeAPIGetMaxSupportedVersion",
        )?;
        let get_max_version = unsafe {
            mem::transmute::<unsafe extern "system" fn() -> isize, GetMaxSupportedVersionFn>(export)
        };
        let mut packed_max_version: u32 = 0;
        let status = unsafe { get_max_version(&mut packed_max_version) };
        if status != NVENCSTATUS::NV_ENC_SUCCESS {
            return Err(NvencError::VersionQuery(NvencStatus(status)));
        }
        Ok(decode_driver_version(packed_max_version))
    }

    pub(crate) fn create_instance(&self) -> Result<Box<NV_ENCODE_API_FUNCTION_LIST>> {
        let export = self.export(s!("NvEncodeAPICreateInstance"), "NvEncodeAPICreateInstance")?;
        let create_instance = unsafe {
            mem::transmute::<unsafe extern "system" fn() -> isize, CreateInstanceFn>(export)
        };
        let mut functions = Box::new(NV_ENCODE_API_FUNCTION_LIST {
            version: NV_ENCODE_API_FUNCTION_LIST_VER,
            ..Default::default()
        });
        let status = unsafe { create_instance(&mut *functions) };
        if status != NVENCSTATUS::NV_ENC_SUCCESS {
            return Err(NvencError::Api {
                call: "NvEncodeAPICreateInstance",
                status: NvencStatus(status),
            });
        }
        Ok(functions)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        if let Err(error) = unsafe { FreeLibrary(self.module) } {
            tracing::warn!("NvEnc: FreeLibrary({LIBRARY_NAME}) failed: {error}");
        }
    }
}
