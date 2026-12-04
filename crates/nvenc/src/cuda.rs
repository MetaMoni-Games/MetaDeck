use std::ffi::c_void;
use std::mem;
use std::ptr;

use tracing::error;
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::core::{Interface, PCSTR, s, w};

use crate::error::{NvencError, Result};

pub(crate) const CUDA_LIBRARY_NAME: &str = "nvcuda.dll";

const CUDA_SUCCESS: CuResult = 0;
const CU_CTX_SCHED_BLOCKING_SYNC: u32 = 4;
const CU_GRAPHICS_REGISTER_FLAGS_NONE: u32 = 0;
const CU_MEMORYTYPE_DEVICE: u32 = 2;
const CU_MEMORYTYPE_ARRAY: u32 = 3;
const PLANAR_ELEMENT_SIZE_BYTES: u32 = 16;
const PLANAR_BYTES_PER_SAMPLE: usize = 2;
const PLANAR_PLANES: usize = 3;

type CuResult = i32;
type CuDevice = i32;
type CuContext = *mut c_void;
type CuDevicePtr = u64;
type CuGraphicsResource = *mut c_void;
type CuArray = *mut c_void;
type CuStream = *mut c_void;

#[repr(C)]
struct CudaMemcpy2d {
    src_x_in_bytes: usize,
    src_y: usize,
    src_memory_type: u32,
    src_host: *const c_void,
    src_device: CuDevicePtr,
    src_array: CuArray,
    src_pitch: usize,
    dst_x_in_bytes: usize,
    dst_y: usize,
    dst_memory_type: u32,
    dst_host: *mut c_void,
    dst_device: CuDevicePtr,
    dst_array: CuArray,
    dst_pitch: usize,
    width_in_bytes: usize,
    height: usize,
}

type CuInitFn = unsafe extern "system" fn(u32) -> CuResult;
type CuD3d11GetDeviceFn = unsafe extern "system" fn(*mut CuDevice, *mut c_void) -> CuResult;
type CuCtxCreateFn = unsafe extern "system" fn(*mut CuContext, u32, CuDevice) -> CuResult;
type CuCtxDestroyFn = unsafe extern "system" fn(CuContext) -> CuResult;
type CuCtxPushCurrentFn = unsafe extern "system" fn(CuContext) -> CuResult;
type CuCtxPopCurrentFn = unsafe extern "system" fn(*mut CuContext) -> CuResult;
type CuMemAllocPitchFn =
    unsafe extern "system" fn(*mut CuDevicePtr, *mut usize, usize, usize, u32) -> CuResult;
type CuMemFreeFn = unsafe extern "system" fn(CuDevicePtr) -> CuResult;
type CuGraphicsD3d11RegisterResourceFn =
    unsafe extern "system" fn(*mut CuGraphicsResource, *mut c_void, u32) -> CuResult;
type CuGraphicsUnregisterResourceFn = unsafe extern "system" fn(CuGraphicsResource) -> CuResult;
type CuGraphicsMapResourcesFn =
    unsafe extern "system" fn(u32, *mut CuGraphicsResource, CuStream) -> CuResult;
type CuGraphicsSubResourceGetMappedArrayFn =
    unsafe extern "system" fn(*mut CuArray, CuGraphicsResource, u32, u32) -> CuResult;
type CuMemcpy2dFn = unsafe extern "system" fn(*const CudaMemcpy2d) -> CuResult;

struct CudaFunctions {
    init: CuInitFn,
    d3d11_get_device: CuD3d11GetDeviceFn,
    ctx_create: CuCtxCreateFn,
    ctx_destroy: CuCtxDestroyFn,
    ctx_push_current: CuCtxPushCurrentFn,
    ctx_pop_current: CuCtxPopCurrentFn,
    mem_alloc_pitch: CuMemAllocPitchFn,
    mem_free: CuMemFreeFn,
    graphics_d3d11_register_resource: CuGraphicsD3d11RegisterResourceFn,
    graphics_unregister_resource: CuGraphicsUnregisterResourceFn,
    graphics_map_resources: CuGraphicsMapResourcesFn,
    graphics_unmap_resources: CuGraphicsMapResourcesFn,
    graphics_sub_resource_get_mapped_array: CuGraphicsSubResourceGetMappedArrayFn,
    memcpy_2d: CuMemcpy2dFn,
}

fn export<T: Copy>(module: HMODULE, name: PCSTR) -> Option<T> {
    let address = unsafe { GetProcAddress(module, name) }?;
    assert_eq!(
        mem::size_of::<T>(),
        mem::size_of_val(&address),
        "a CUDA export is a function pointer"
    );
    Some(unsafe { mem::transmute_copy::<unsafe extern "system" fn() -> isize, T>(&address) })
}

impl CudaFunctions {
    fn load(module: HMODULE) -> Option<Self> {
        Some(Self {
            init: export(module, s!("cuInit"))?,
            d3d11_get_device: export(module, s!("cuD3D11GetDevice"))?,
            ctx_create: export(module, s!("cuCtxCreate_v2"))?,
            ctx_destroy: export(module, s!("cuCtxDestroy_v2"))?,
            ctx_push_current: export(module, s!("cuCtxPushCurrent_v2"))?,
            ctx_pop_current: export(module, s!("cuCtxPopCurrent_v2"))?,
            mem_alloc_pitch: export(module, s!("cuMemAllocPitch_v2"))?,
            mem_free: export(module, s!("cuMemFree_v2"))?,
            graphics_d3d11_register_resource: export(
                module,
                s!("cuGraphicsD3D11RegisterResource"),
            )?,
            graphics_unregister_resource: export(module, s!("cuGraphicsUnregisterResource"))?,
            graphics_map_resources: export(module, s!("cuGraphicsMapResources"))?,
            graphics_unmap_resources: export(module, s!("cuGraphicsUnmapResources"))?,
            graphics_sub_resource_get_mapped_array: export(
                module,
                s!("cuGraphicsSubResourceGetMappedArray"),
            )?,
            memcpy_2d: export(module, s!("cuMemcpy2D_v2"))?,
        })
    }
}

fn check(call: &'static str, result: CuResult) -> Result<()> {
    if result == CUDA_SUCCESS {
        Ok(())
    } else {
        error!("NvEnc: {call}() failed: error {result}");
        Err(NvencError::Cuda { call, result })
    }
}

pub(crate) struct CudaInterop {
    module: HMODULE,
    functions: CudaFunctions,
    context: CuContext,
    input: CuGraphicsResource,
    surface: CuDevicePtr,
    surface_pitch: usize,
    width: u32,
    height: u32,
    texture: Option<ID3D11Texture2D>,
}

struct PushedContext<'a> {
    interop: &'a CudaInterop,
}

impl Drop for PushedContext<'_> {
    fn drop(&mut self) {
        let mut popped: CuContext = ptr::null_mut();
        let result = unsafe { (self.interop.functions.ctx_pop_current)(&mut popped) };
        if result != CUDA_SUCCESS {
            error!("NvEnc: cuCtxPopCurrent() failed: error {result}");
        }
    }
}

impl CudaInterop {
    pub(crate) fn new(device: &ID3D11Device) -> Result<Self> {
        let module =
            unsafe { LoadLibraryExW(w!("nvcuda.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                .map_err(|source| NvencError::LibraryLoad {
                    library: CUDA_LIBRARY_NAME,
                    source,
                })?;
        let Some(functions) = CudaFunctions::load(module) else {
            error!("NvEnc: missing CUDA functions in {CUDA_LIBRARY_NAME}");
            if let Err(free_error) = unsafe { FreeLibrary(module) } {
                error!("NvEnc: FreeLibrary({CUDA_LIBRARY_NAME}) failed: {free_error}");
            }
            return Err(NvencError::MissingExport {
                export: CUDA_LIBRARY_NAME,
            });
        };
        let mut interop = Self {
            module,
            functions,
            context: ptr::null_mut(),
            input: ptr::null_mut(),
            surface: 0,
            surface_pitch: 0,
            width: 0,
            height: 0,
            texture: None,
        };
        interop.create_context(device).inspect_err(|_| {
            error!("NvEnc: couldn't create CUDA interop context");
        })?;
        Ok(interop)
    }

    fn create_context(&mut self, device: &ID3D11Device) -> Result<()> {
        let adapter = device
            .cast::<IDXGIDevice>()
            .and_then(|dxgi_device| unsafe { dxgi_device.GetAdapter() })
            .map_err(|source| {
                error!("NvEnc: couldn't get DXGI adapter for CUDA interop");
                NvencError::Direct3D {
                    call: "IDXGIDevice::GetAdapter",
                    source,
                }
            })?;
        check("cuInit", unsafe { (self.functions.init)(0) })?;
        let mut cuda_device: CuDevice = 0;
        check("cuD3D11GetDevice", unsafe {
            (self.functions.d3d11_get_device)(&mut cuda_device, adapter.as_raw())
        })?;
        check("cuCtxCreate", unsafe {
            (self.functions.ctx_create)(&mut self.context, CU_CTX_SCHED_BLOCKING_SYNC, cuda_device)
        })?;
        let mut popped: CuContext = ptr::null_mut();
        check("cuCtxPopCurrent", unsafe {
            (self.functions.ctx_pop_current)(&mut popped)
        })
    }

    pub(crate) fn context(&self) -> *mut c_void {
        self.context
    }

    pub(crate) fn surface(&self) -> *mut c_void {
        self.surface as usize as *mut c_void
    }

    pub(crate) fn surface_pitch(&self) -> u32 {
        u32::try_from(self.surface_pitch).expect("a CUDA pitch fits in 32 bits")
    }

    fn push_context(&self) -> Result<PushedContext<'_>> {
        check("cuCtxPushCurrent", unsafe {
            (self.functions.ctx_push_current)(self.context)
        })?;
        Ok(PushedContext { interop: self })
    }

    pub(crate) fn register_input(
        &mut self,
        texture: &ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> Result<()> {
        self.texture = Some(texture.clone());
        self.width = width;
        self.height = height;
        let functions = &self.functions;
        let pushed = check("cuCtxPushCurrent", unsafe {
            (functions.ctx_push_current)(self.context)
        });
        pushed?;
        let mut input: CuGraphicsResource = ptr::null_mut();
        let registered = check("cuGraphicsD3D11RegisterResource", unsafe {
            (functions.graphics_d3d11_register_resource)(
                &mut input,
                texture.as_raw(),
                CU_GRAPHICS_REGISTER_FLAGS_NONE,
            )
        });
        if registered.is_ok() {
            self.input = input;
        }
        let allocated = registered.and_then(|()| {
            let mut surface: CuDevicePtr = 0;
            let mut pitch: usize = 0;
            let result = check("cuMemAllocPitch", unsafe {
                (functions.mem_alloc_pitch)(
                    &mut surface,
                    &mut pitch,
                    width as usize * PLANAR_BYTES_PER_SAMPLE,
                    height as usize * PLANAR_PLANES,
                    PLANAR_ELEMENT_SIZE_BYTES,
                )
            });
            if result.is_ok() {
                self.surface = surface;
                self.surface_pitch = pitch;
            }
            result
        });
        let mut popped: CuContext = ptr::null_mut();
        let result = unsafe { (self.functions.ctx_pop_current)(&mut popped) };
        if result != CUDA_SUCCESS {
            error!("NvEnc: cuCtxPopCurrent() failed: error {result}");
        }
        allocated
    }

    pub(crate) fn synchronize(&self) -> Result<()> {
        let _pushed = self.push_context()?;
        let mut input = self.input;
        check("cuGraphicsMapResources", unsafe {
            (self.functions.graphics_map_resources)(1, &mut input, ptr::null_mut())
        })?;
        let copied = self.copy_mapped_input(input);
        let unmapped = check("cuGraphicsUnmapResources", unsafe {
            (self.functions.graphics_unmap_resources)(1, &mut input, ptr::null_mut())
        });
        copied.and(unmapped)
    }

    fn copy_mapped_input(&self, input: CuGraphicsResource) -> Result<()> {
        let mut array: CuArray = ptr::null_mut();
        check("cuGraphicsSubResourceGetMappedArray", unsafe {
            (self.functions.graphics_sub_resource_get_mapped_array)(&mut array, input, 0, 0)
        })?;
        let copy = CudaMemcpy2d {
            src_x_in_bytes: 0,
            src_y: 0,
            src_memory_type: CU_MEMORYTYPE_ARRAY,
            src_host: ptr::null(),
            src_device: 0,
            src_array: array,
            src_pitch: 0,
            dst_x_in_bytes: 0,
            dst_y: 0,
            dst_memory_type: CU_MEMORYTYPE_DEVICE,
            dst_host: ptr::null_mut(),
            dst_device: self.surface,
            dst_array: ptr::null_mut(),
            dst_pitch: self.surface_pitch,
            width_in_bytes: self.width as usize * PLANAR_BYTES_PER_SAMPLE,
            height: self.height as usize * PLANAR_PLANES,
        };
        check("cuMemcpy2D", unsafe { (self.functions.memcpy_2d)(&copy) })
    }
}

impl Drop for CudaInterop {
    fn drop(&mut self) {
        if !self.context.is_null() {
            let pushed = unsafe { (self.functions.ctx_push_current)(self.context) };
            if pushed == CUDA_SUCCESS {
                if !self.input.is_null() {
                    let result =
                        unsafe { (self.functions.graphics_unregister_resource)(self.input) };
                    if result != CUDA_SUCCESS {
                        error!("NvEnc: cuGraphicsUnregisterResource() failed: error {result}");
                    }
                    self.input = ptr::null_mut();
                }
                if self.surface != 0 {
                    let result = unsafe { (self.functions.mem_free)(self.surface) };
                    if result != CUDA_SUCCESS {
                        error!("NvEnc: cuMemFree() failed: error {result}");
                    }
                    self.surface = 0;
                }
                let mut popped: CuContext = ptr::null_mut();
                let result = unsafe { (self.functions.ctx_pop_current)(&mut popped) };
                if result != CUDA_SUCCESS {
                    error!("NvEnc: cuCtxPopCurrent() failed: error {result}");
                }
            } else {
                error!("NvEnc: cuCtxPushCurrent() failed: error {pushed}");
            }
            let result = unsafe { (self.functions.ctx_destroy)(self.context) };
            if result != CUDA_SUCCESS {
                error!("NvEnc: cuCtxDestroy() failed: error {result}");
            }
            self.context = ptr::null_mut();
        }
        if let Err(error) = unsafe { FreeLibrary(self.module) } {
            error!("NvEnc: FreeLibrary({CUDA_LIBRARY_NAME}) failed: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_parameters_have_the_layout_of_cuda_memcpy2d() {
        assert_eq!(mem::size_of::<CudaMemcpy2d>(), 128);
        assert_eq!(mem::offset_of!(CudaMemcpy2d, src_memory_type), 16);
        assert_eq!(mem::offset_of!(CudaMemcpy2d, src_host), 24);
        assert_eq!(mem::offset_of!(CudaMemcpy2d, dst_memory_type), 72);
        assert_eq!(mem::offset_of!(CudaMemcpy2d, width_in_bytes), 112);
    }
}
