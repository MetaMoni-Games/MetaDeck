use tracing::{debug, error};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::core::{Interface, PCWSTR, w};

use crate::constants::{AMF_ALREADY_INITIALIZED, AMF_DX11_1, AMF_NOT_SUPPORTED, AMF_OK};
use crate::error::{AmfError, AmfStatus, Result};
use crate::ffi::{AmfComponent, AmfContext};
use crate::library::Library;
use crate::variant;

const DEVICE_SURFACE_CACHE_SIZE: PCWSTR = w!("DeviceSurfaceCacheSize");
const DEVICE_SURFACE_CACHE_SIZE_VALUE: i64 = 50;

pub struct AmfDevice {
    context: *mut AmfContext,
    library: Library,
}

unsafe impl Send for AmfDevice {}

impl AmfDevice {
    pub fn from_d3d11(device: &ID3D11Device, debug_log: bool) -> Result<Self> {
        let library = Library::load()?;
        library.configure_trace(debug_log);

        let factory = library.factory();
        let mut context = std::ptr::null_mut();
        let status = unsafe { ((*(*factory).vtbl).create_context)(factory, &mut context) };
        if status != AMF_OK || context.is_null() {
            error!("CreateContext() failed with error {}.", AmfStatus(status));
            library.unregister_trace_writer();
            return Err(AmfError::Call {
                call: "CreateContext()",
                status: AmfStatus(status),
            });
        }
        let amf_device = Self { context, library };

        unsafe {
            ((*(*context).vtbl).set_property)(
                context,
                DEVICE_SURFACE_CACHE_SIZE.as_ptr(),
                variant::int64(DEVICE_SURFACE_CACHE_SIZE_VALUE),
            );
        }

        let dx_version = i32::try_from(AMF_DX11_1).expect("AMF_DX_VERSION fits in i32");
        let status =
            unsafe { ((*(*context).vtbl).init_dx11)(context, device.as_raw(), dx_version) };
        if status != AMF_OK && status != AMF_ALREADY_INITIALIZED {
            if status == AMF_NOT_SUPPORTED {
                error!("AMF via D3D11 is not supported on the given device.");
                return Err(AmfError::D3d11NotSupported);
            }
            error!(
                "AMF failed to initialise on the given D3D11 device: {}.",
                AmfStatus(status)
            );
            return Err(AmfError::D3d11InitFailed(AmfStatus(status)));
        }
        debug!("AMF via D3D11.");
        Ok(amf_device)
    }

    pub fn version(&self) -> u64 {
        self.library.version()
    }

    pub(crate) fn context(&self) -> *mut AmfContext {
        self.context
    }

    pub(crate) fn create_component(
        &self,
        id: PCWSTR,
    ) -> std::result::Result<*mut AmfComponent, i32> {
        let factory = self.library.factory();
        let mut component = std::ptr::null_mut();
        let status = unsafe {
            ((*(*factory).vtbl).create_component)(
                factory,
                self.context,
                id.as_ptr(),
                &mut component,
            )
        };
        if status == AMF_OK && !component.is_null() {
            Ok(component)
        } else {
            Err(status)
        }
    }
}

impl Drop for AmfDevice {
    fn drop(&mut self) {
        unsafe {
            ((*(*self.context).vtbl).terminate)(self.context);
            ((*(*self.context).vtbl).release)(self.context);
        }
        self.library.unregister_trace_writer();
    }
}
