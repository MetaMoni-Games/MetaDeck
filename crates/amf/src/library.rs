use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
    LoadLibraryExW, LoadLibraryW,
};
use windows::core::{PCWSTR, w};

use crate::constants::{
    AMF_DLL_NAME, AMF_DLL_NAMEA, AMF_INIT_FUNCTION_NAME, AMF_INIT_FUNCTION_NAME_PCSTR, AMF_OK,
    AMF_QUERY_VERSION_FUNCTION_NAME, AMF_QUERY_VERSION_FUNCTION_NAME_PCSTR, AMF_TRACE_DEBUG,
    AMF_TRACE_ERROR, AMF_TRACE_WARNING, AMF_TRACE_WRITER_CONSOLE, AMF_TRACE_WRITER_DEBUG_OUTPUT,
};
use crate::error::{AmfError, AmfStatus, Result};
use crate::ffi::{
    AmfFactory, AmfInitFn, AmfQueryVersionFn, AmfTrace, AmfTraceWriter, AmfTraceWriterVtbl, Wchar,
};
use crate::version::{amf_full_version, make_full_version};

pub(crate) const FFMPEG_AMF_WRITER_ID: PCWSTR = w!("ffmpeg_amf");

pub struct Library {
    module: HMODULE,
    factory: *mut AmfFactory,
    version: u64,
}

unsafe impl Send for Library {}

impl Library {
    pub fn load() -> Result<Self> {
        let module = unsafe {
            LoadLibraryExW(
                AMF_DLL_NAME,
                None,
                LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .map_err(|_| AmfError::LibraryMissing(AMF_DLL_NAMEA))?;
        let mut library = Self {
            module,
            factory: std::ptr::null_mut(),
            version: 0,
        };

        let init = unsafe { GetProcAddress(module, AMF_INIT_FUNCTION_NAME_PCSTR) }.ok_or(
            AmfError::MissingExport {
                library: AMF_DLL_NAMEA,
                function: AMF_INIT_FUNCTION_NAME,
            },
        )?;
        let init: AmfInitFn = unsafe { std::mem::transmute(init) };

        let query_version =
            unsafe { GetProcAddress(module, AMF_QUERY_VERSION_FUNCTION_NAME_PCSTR) }.ok_or(
                AmfError::MissingExport {
                    library: AMF_DLL_NAMEA,
                    function: AMF_QUERY_VERSION_FUNCTION_NAME,
                },
            )?;
        let query_version: AmfQueryVersionFn = unsafe { std::mem::transmute(query_version) };

        let mut version = 0u64;
        let status = unsafe { query_version(&mut version) };
        if status != AMF_OK {
            return Err(AmfError::Call {
                call: AMF_QUERY_VERSION_FUNCTION_NAME,
                status: AmfStatus(status),
            });
        }
        library.version = version;

        let mut factory = std::ptr::null_mut();
        let status = unsafe { init(amf_full_version(), &mut factory) };
        if status != AMF_OK {
            return Err(AmfError::Call {
                call: AMF_INIT_FUNCTION_NAME,
                status: AmfStatus(status),
            });
        }
        if factory.is_null() {
            return Err(AmfError::NullResult(AMF_INIT_FUNCTION_NAME));
        }
        library.factory = factory;
        Ok(library)
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub(crate) fn factory(&self) -> *mut AmfFactory {
        self.factory
    }

    pub(crate) fn trace(&self) -> Option<*mut AmfTrace> {
        let mut trace = std::ptr::null_mut();
        let status = unsafe { ((*(*self.factory).vtbl).get_trace)(self.factory, &mut trace) };
        (status == AMF_OK && !trace.is_null()).then_some(trace)
    }

    pub(crate) fn configure_trace(&self, debug_log: bool) {
        let Some(trace) = self.trace() else {
            return;
        };
        let (mut level, enable_log) = if debug_log {
            (AMF_TRACE_DEBUG, true)
        } else {
            (AMF_TRACE_ERROR, false)
        };
        if self.version == make_full_version(1, 4, 35, 0) {
            level = AMF_TRACE_WARNING;
        }
        let level = i32::try_from(level).expect("trace levels are small");
        let vtbl = unsafe { &*(*trace).vtbl };
        unsafe {
            (vtbl.enable_writer)(trace, AMF_TRACE_WRITER_CONSOLE.as_ptr(), 0);
            (vtbl.set_global_level)(trace, level);
            (vtbl.register_writer)(
                trace,
                FFMPEG_AMF_WRITER_ID.as_ptr(),
                std::ptr::addr_of!(TRACE_WRITER.0).cast_mut(),
                1,
            );
            (vtbl.set_writer_level)(trace, FFMPEG_AMF_WRITER_ID.as_ptr(), level);
            (vtbl.enable_writer)(trace, FFMPEG_AMF_WRITER_ID.as_ptr(), u8::from(enable_log));
            (vtbl.set_writer_level)(trace, AMF_TRACE_WRITER_DEBUG_OUTPUT.as_ptr(), level);
            (vtbl.enable_writer)(
                trace,
                AMF_TRACE_WRITER_DEBUG_OUTPUT.as_ptr(),
                u8::from(enable_log),
            );
        }
    }

    pub(crate) fn unregister_trace_writer(&self) {
        if let Some(trace) = self.trace() {
            unsafe { ((*(*trace).vtbl).unregister_writer)(trace, FFMPEG_AMF_WRITER_ID.as_ptr()) };
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        if let Err(error) = unsafe { FreeLibrary(self.module) } {
            tracing::warn!("FreeLibrary({AMF_DLL_NAMEA}) failed: {error}");
        }
    }
}

struct StaticTraceWriter(AmfTraceWriter);

unsafe impl Sync for StaticTraceWriter {}

static TRACE_WRITER_VTBL: AmfTraceWriterVtbl = AmfTraceWriterVtbl {
    write: trace_writer_write,
    flush: trace_writer_flush,
};

static TRACE_WRITER: StaticTraceWriter = StaticTraceWriter(AmfTraceWriter {
    vtbl: &TRACE_WRITER_VTBL,
});

fn wide_to_string(text: *const Wchar) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe { PCWSTR(text).to_string() }.unwrap_or_default()
}

unsafe extern "C" fn trace_writer_write(
    _writer: *mut AmfTraceWriter,
    scope: *const Wchar,
    message: *const Wchar,
) {
    let scope = wide_to_string(scope);
    let message = wide_to_string(message);
    tracing::trace!("{scope}: {}", message.trim_end());
}

unsafe extern "C" fn trace_writer_flush(_writer: *mut AmfTraceWriter) {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VersionQuery {
    Version(u64),
    LoadFailed,
    MissingExport,
    QueryFailed(AmfStatus),
}

pub fn query_runtime_version() -> VersionQuery {
    let Ok(module) = (unsafe { LoadLibraryW(AMF_DLL_NAME) }) else {
        return VersionQuery::LoadFailed;
    };
    let result = match unsafe { GetProcAddress(module, AMF_QUERY_VERSION_FUNCTION_NAME_PCSTR) } {
        Some(function) => {
            let function: AmfQueryVersionFn = unsafe { std::mem::transmute(function) };
            let mut version = 0u64;
            let status = unsafe { function(&mut version) };
            if status == AMF_OK {
                VersionQuery::Version(version)
            } else {
                VersionQuery::QueryFailed(AmfStatus(status))
            }
        }
        None => VersionQuery::MissingExport,
    };
    if let Err(error) = unsafe { FreeLibrary(module) } {
        tracing::warn!("FreeLibrary({AMF_DLL_NAMEA}) failed: {error}");
    }
    result
}
