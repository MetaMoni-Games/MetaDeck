use std::ffi::c_void;

pub type AmfResult = i32;
pub type AmfLong = i32;
pub type AmfBool = u8;
pub type Wchar = u16;
pub type Slot = *const c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AmfGuid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AmfSize {
    pub width: i32,
    pub height: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AmfRate {
    pub num: u32,
    pub den: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union AmfVariantValue {
    pub bool_value: AmfBool,
    pub int64_value: i64,
    pub interface: *mut AmfInterface,
    pub size_value: AmfSize,
    pub rate_value: AmfRate,
    pub raw: [u64; 2],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AmfVariant {
    pub kind: i32,
    pub value: AmfVariantValue,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AmfHdrMetadata {
    pub red_primary: [u16; 2],
    pub green_primary: [u16; 2],
    pub blue_primary: [u16; 2],
    pub white_point: [u16; 2],
    pub max_mastering_luminance: u32,
    pub min_mastering_luminance: u32,
    pub max_content_light_level: u16,
    pub max_frame_average_light_level: u16,
}

macro_rules! amf_interface {
    ($object:ident, $vtbl:ident { $($field:ident : $ty:ty),* $(,)? }) => {
        #[repr(C)]
        pub struct $object {
            pub vtbl: *const $vtbl,
        }

        #[repr(C)]
        pub struct $vtbl {
            $(pub $field: $ty),*
        }

        #[cfg(test)]
        impl $vtbl {
            pub const FIELD_NAMES: &'static [&'static str] = &[$(stringify!($field)),*];
        }
    };
}

type AcquireFn<T> = unsafe extern "system" fn(this: *mut T) -> AmfLong;
type ReleaseFn<T> = unsafe extern "system" fn(this: *mut T) -> AmfLong;
type QueryInterfaceFn<T> = unsafe extern "system" fn(
    this: *mut T,
    interface_id: *const AmfGuid,
    interface: *mut *mut c_void,
) -> AmfResult;
type SetPropertyFn<T> =
    unsafe extern "system" fn(this: *mut T, name: *const Wchar, value: AmfVariant) -> AmfResult;
type GetPropertyFn<T> = unsafe extern "system" fn(
    this: *mut T,
    name: *const Wchar,
    value: *mut AmfVariant,
) -> AmfResult;

amf_interface!(AmfInterface, AmfInterfaceVtbl {
    acquire: AcquireFn<AmfInterface>,
    release: ReleaseFn<AmfInterface>,
    query_interface: QueryInterfaceFn<AmfInterface>,
});

amf_interface!(AmfFactory, AmfFactoryVtbl {
    create_context: unsafe extern "system" fn(this: *mut AmfFactory, context: *mut *mut AmfContext) -> AmfResult,
    create_component: unsafe extern "system" fn(
        this: *mut AmfFactory,
        context: *mut AmfContext,
        id: *const Wchar,
        component: *mut *mut AmfComponent,
    ) -> AmfResult,
    set_cache_folder: Slot,
    get_cache_folder: Slot,
    get_debug: Slot,
    get_trace: unsafe extern "system" fn(this: *mut AmfFactory, trace: *mut *mut AmfTrace) -> AmfResult,
    get_programs: Slot,
});

amf_interface!(AmfContext, AmfContextVtbl {
    acquire: AcquireFn<AmfContext>,
    release: ReleaseFn<AmfContext>,
    query_interface: QueryInterfaceFn<AmfContext>,
    set_property: SetPropertyFn<AmfContext>,
    get_property: GetPropertyFn<AmfContext>,
    has_property: Slot,
    get_property_count: Slot,
    get_property_at: Slot,
    clear: Slot,
    add_to: Slot,
    copy_to: Slot,
    add_observer: Slot,
    remove_observer: Slot,
    terminate: unsafe extern "system" fn(this: *mut AmfContext) -> AmfResult,
    init_dx9: Slot,
    get_dx9_device: Slot,
    lock_dx9: Slot,
    unlock_dx9: Slot,
    init_dx11: unsafe extern "system" fn(this: *mut AmfContext, device: *mut c_void, version: i32) -> AmfResult,
    get_dx11_device: Slot,
    lock_dx11: Slot,
    unlock_dx11: Slot,
    init_open_cl: Slot,
    get_open_cl_context: Slot,
    get_open_cl_command_queue: Slot,
    get_open_cl_device_id: Slot,
    get_open_cl_compute_factory: Slot,
    init_open_cl_ex: Slot,
    lock_open_cl: Slot,
    unlock_open_cl: Slot,
    init_open_gl: Slot,
    get_open_gl_context: Slot,
    get_open_gl_drawable: Slot,
    lock_open_gl: Slot,
    unlock_open_gl: Slot,
    init_xv: Slot,
    get_xv_device: Slot,
    lock_xv: Slot,
    unlock_xv: Slot,
    init_gralloc: Slot,
    get_gralloc_device: Slot,
    lock_gralloc: Slot,
    unlock_gralloc: Slot,
    alloc_buffer: unsafe extern "system" fn(
        this: *mut AmfContext,
        memory_type: i32,
        size: usize,
        buffer: *mut *mut AmfBuffer,
    ) -> AmfResult,
    alloc_surface: Slot,
    alloc_audio_buffer: Slot,
    create_buffer_from_host_native: Slot,
    create_surface_from_host_native: Slot,
    create_surface_from_dx9_native: Slot,
    create_surface_from_dx11_native: unsafe extern "system" fn(
        this: *mut AmfContext,
        texture: *mut c_void,
        surface: *mut *mut AmfSurface,
        observer: *mut c_void,
    ) -> AmfResult,
    create_surface_from_open_gl_native: Slot,
    create_surface_from_gralloc_native: Slot,
    create_surface_from_open_cl_native: Slot,
    create_buffer_from_open_cl_native: Slot,
    get_compute: Slot,
});

amf_interface!(AmfComponent, AmfComponentVtbl {
    acquire: AcquireFn<AmfComponent>,
    release: ReleaseFn<AmfComponent>,
    query_interface: QueryInterfaceFn<AmfComponent>,
    set_property: SetPropertyFn<AmfComponent>,
    get_property: GetPropertyFn<AmfComponent>,
    has_property: Slot,
    get_property_count: Slot,
    get_property_at: Slot,
    clear: Slot,
    add_to: Slot,
    copy_to: Slot,
    add_observer: Slot,
    remove_observer: Slot,
    get_properties_info_count: Slot,
    get_property_info: Slot,
    get_property_info_at: Slot,
    validate_property: Slot,
    init: unsafe extern "system" fn(this: *mut AmfComponent, format: i32, width: i32, height: i32) -> AmfResult,
    re_init: Slot,
    terminate: unsafe extern "system" fn(this: *mut AmfComponent) -> AmfResult,
    drain: unsafe extern "system" fn(this: *mut AmfComponent) -> AmfResult,
    flush: Slot,
    submit_input: unsafe extern "system" fn(this: *mut AmfComponent, data: *mut AmfData) -> AmfResult,
    query_output: unsafe extern "system" fn(this: *mut AmfComponent, data: *mut *mut AmfData) -> AmfResult,
    get_context: Slot,
    set_output_data_allocator_cb: Slot,
    get_caps: unsafe extern "system" fn(this: *mut AmfComponent, caps: *mut *mut AmfCaps) -> AmfResult,
    optimize: Slot,
});

amf_interface!(AmfCaps, AmfCapsVtbl {
    acquire: AcquireFn<AmfCaps>,
    release: ReleaseFn<AmfCaps>,
    query_interface: QueryInterfaceFn<AmfCaps>,
    set_property: SetPropertyFn<AmfCaps>,
    get_property: GetPropertyFn<AmfCaps>,
    has_property: Slot,
    get_property_count: Slot,
    get_property_at: Slot,
    clear: Slot,
    add_to: Slot,
    copy_to: Slot,
    add_observer: Slot,
    remove_observer: Slot,
    get_acceleration_type: Slot,
    get_input_caps: Slot,
    get_output_caps: Slot,
});

amf_interface!(AmfData, AmfDataVtbl {
    acquire: AcquireFn<AmfData>,
    release: ReleaseFn<AmfData>,
    query_interface: QueryInterfaceFn<AmfData>,
    set_property: SetPropertyFn<AmfData>,
    get_property: GetPropertyFn<AmfData>,
    has_property: Slot,
    get_property_count: Slot,
    get_property_at: Slot,
    clear: Slot,
    add_to: Slot,
    copy_to: Slot,
    add_observer: Slot,
    remove_observer: Slot,
    get_memory_type: Slot,
    duplicate: Slot,
    convert: Slot,
    interop: Slot,
    get_data_type: Slot,
    is_reusable: Slot,
    set_pts: Slot,
    get_pts: Slot,
    set_duration: Slot,
    get_duration: Slot,
});

amf_interface!(AmfBuffer, AmfBufferVtbl {
    acquire: AcquireFn<AmfBuffer>,
    release: ReleaseFn<AmfBuffer>,
    query_interface: QueryInterfaceFn<AmfBuffer>,
    set_property: SetPropertyFn<AmfBuffer>,
    get_property: GetPropertyFn<AmfBuffer>,
    has_property: Slot,
    get_property_count: Slot,
    get_property_at: Slot,
    clear: Slot,
    add_to: Slot,
    copy_to: Slot,
    add_observer: Slot,
    remove_observer: Slot,
    get_memory_type: Slot,
    duplicate: Slot,
    convert: Slot,
    interop: Slot,
    get_data_type: Slot,
    is_reusable: Slot,
    set_pts: Slot,
    get_pts: Slot,
    set_duration: Slot,
    get_duration: Slot,
    set_size: Slot,
    get_size: unsafe extern "system" fn(this: *mut AmfBuffer) -> usize,
    get_native: unsafe extern "system" fn(this: *mut AmfBuffer) -> *mut c_void,
    add_observer_buffer: Slot,
    remove_observer_buffer: Slot,
});

amf_interface!(AmfSurface, AmfSurfaceVtbl {
    acquire: AcquireFn<AmfSurface>,
    release: ReleaseFn<AmfSurface>,
    query_interface: QueryInterfaceFn<AmfSurface>,
    set_property: SetPropertyFn<AmfSurface>,
    get_property: GetPropertyFn<AmfSurface>,
    has_property: Slot,
    get_property_count: Slot,
    get_property_at: Slot,
    clear: Slot,
    add_to: Slot,
    copy_to: Slot,
    add_observer: Slot,
    remove_observer: Slot,
    get_memory_type: Slot,
    duplicate: Slot,
    convert: Slot,
    interop: Slot,
    get_data_type: Slot,
    is_reusable: Slot,
    set_pts: unsafe extern "system" fn(this: *mut AmfSurface, pts: i64),
    get_pts: Slot,
    set_duration: Slot,
    get_duration: Slot,
    get_format: Slot,
    get_planes_count: Slot,
    get_plane_at: Slot,
    get_plane: Slot,
    get_frame_type: Slot,
    set_frame_type: Slot,
    set_crop: unsafe extern "system" fn(this: *mut AmfSurface, x: i32, y: i32, width: i32, height: i32) -> AmfResult,
    copy_surface_region: Slot,
    add_observer_surface: Slot,
    remove_observer_surface: Slot,
});

amf_interface!(AmfTrace, AmfTraceVtbl {
    trace_w: Slot,
    trace: Slot,
    set_global_level: unsafe extern "system" fn(this: *mut AmfTrace, level: i32) -> i32,
    get_global_level: Slot,
    enable_writer: unsafe extern "system" fn(this: *mut AmfTrace, writer_id: *const Wchar, enable: AmfBool) -> AmfBool,
    writer_enabled: Slot,
    trace_enable_async: Slot,
    trace_flush: Slot,
    set_path: Slot,
    get_path: Slot,
    set_writer_level: unsafe extern "system" fn(this: *mut AmfTrace, writer_id: *const Wchar, level: i32) -> i32,
    get_writer_level: Slot,
    set_writer_level_for_scope: Slot,
    get_writer_level_for_scope: Slot,
    get_indentation: Slot,
    indent: Slot,
    register_writer: unsafe extern "system" fn(
        this: *mut AmfTrace,
        writer_id: *const Wchar,
        writer: *mut AmfTraceWriter,
        enable: AmfBool,
    ),
    unregister_writer: unsafe extern "system" fn(this: *mut AmfTrace, writer_id: *const Wchar),
    get_result_text: unsafe extern "system" fn(this: *mut AmfTrace, result: AmfResult) -> *const Wchar,
    surface_get_format_name: Slot,
    surface_get_format_by_name: Slot,
    get_memory_type_name: Slot,
    get_memory_type_by_name: Slot,
    get_sample_format_name: Slot,
    get_sample_format_by_name: Slot,
});

amf_interface!(AmfTraceWriter, AmfTraceWriterVtbl {
    write: unsafe extern "C" fn(this: *mut AmfTraceWriter, scope: *const Wchar, message: *const Wchar),
    flush: unsafe extern "C" fn(this: *mut AmfTraceWriter),
});

pub type AmfInitFn = unsafe extern "C" fn(version: u64, factory: *mut *mut AmfFactory) -> AmfResult;
pub type AmfQueryVersionFn = unsafe extern "C" fn(version: *mut u64) -> AmfResult;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variant_layout_matches_the_c_struct() {
        assert_eq!(std::mem::size_of::<AmfVariant>(), 24);
        assert_eq!(std::mem::align_of::<AmfVariant>(), 8);
        assert_eq!(std::mem::offset_of!(AmfVariant, value), 8);
    }

    #[test]
    fn hdr_metadata_layout_matches_the_c_struct() {
        assert_eq!(std::mem::size_of::<AmfHdrMetadata>(), 28);
        assert_eq!(
            std::mem::offset_of!(AmfHdrMetadata, max_mastering_luminance),
            16
        );
        assert_eq!(
            std::mem::offset_of!(AmfHdrMetadata, max_content_light_level),
            24
        );
    }

    #[test]
    fn guid_layout_matches_the_c_struct() {
        assert_eq!(std::mem::size_of::<AmfGuid>(), 16);
    }

    fn header_vtable(header: &str, vtable: &str) -> Vec<String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("vendor/amf/public/include")
            .join(header);
        let text = std::fs::read_to_string(&path).expect("AMF header in vendor/amf");
        let start_marker = format!("typedef struct {vtable}");
        let start = text.find(&start_marker).expect("vtable typedef in header");
        let end_marker = format!("}} {vtable};");
        let end = start
            + text[start..]
                .find(&end_marker)
                .expect("end of vtable typedef");
        let mut names = Vec::new();
        let mut skipping = false;
        for line in text[start..end].lines() {
            let line = line.trim();
            if line.starts_with("#if defined(_WIN32)") {
                continue;
            }
            if line.starts_with("#else") {
                skipping = true;
                continue;
            }
            if line.starts_with("#endif") {
                skipping = false;
                continue;
            }
            if skipping || line.starts_with("//") {
                continue;
            }
            for convention in ["AMF_STD_CALL", "AMF_CDECL_CALL"] {
                if let Some(position) = line.find(&format!("({convention} *")) {
                    let rest = &line[position + convention.len() + 3..];
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    names.push(name);
                }
            }
        }
        names
    }

    fn normalized(name: &str) -> String {
        name.chars()
            .filter(|c| *c != '_')
            .flat_map(char::to_lowercase)
            .collect()
    }

    fn assert_vtable(header: &str, vtable: &str, fields: &[&str]) {
        let expected: Vec<String> = header_vtable(header, vtable)
            .iter()
            .map(|name| normalized(name))
            .collect();
        let actual: Vec<String> = fields.iter().map(|name| normalized(name)).collect();
        assert_eq!(actual, expected, "{vtable} in {header}");
    }

    #[test]
    fn vtables_follow_the_amf_headers() {
        assert_vtable(
            "core/Interface.h",
            "AMFInterfaceVtbl",
            AmfInterfaceVtbl::FIELD_NAMES,
        );
        assert_vtable(
            "core/Factory.h",
            "AMFFactoryVtbl",
            AmfFactoryVtbl::FIELD_NAMES,
        );
        assert_vtable(
            "core/Context.h",
            "AMFContextVtbl",
            AmfContextVtbl::FIELD_NAMES,
        );
        assert_vtable(
            "components/Component.h",
            "AMFComponentVtbl",
            AmfComponentVtbl::FIELD_NAMES,
        );
        assert_vtable(
            "components/ComponentCaps.h",
            "AMFCapsVtbl",
            AmfCapsVtbl::FIELD_NAMES,
        );
        assert_vtable("core/Data.h", "AMFDataVtbl", AmfDataVtbl::FIELD_NAMES);
        assert_vtable("core/Buffer.h", "AMFBufferVtbl", AmfBufferVtbl::FIELD_NAMES);
        assert_vtable(
            "core/Surface.h",
            "AMFSurfaceVtbl",
            AmfSurfaceVtbl::FIELD_NAMES,
        );
        assert_vtable("core/Trace.h", "AMFTraceVtbl", AmfTraceVtbl::FIELD_NAMES);
        assert_vtable(
            "core/Trace.h",
            "AMFTraceWriterVtbl",
            AmfTraceWriterVtbl::FIELD_NAMES,
        );
    }

    #[test]
    fn vtable_sizes_match_their_field_lists() {
        let pointer = std::mem::size_of::<usize>();
        assert_eq!(
            std::mem::size_of::<AmfContextVtbl>(),
            AmfContextVtbl::FIELD_NAMES.len() * pointer
        );
        assert_eq!(
            std::mem::size_of::<AmfComponentVtbl>(),
            AmfComponentVtbl::FIELD_NAMES.len() * pointer
        );
        assert_eq!(
            std::mem::size_of::<AmfSurfaceVtbl>(),
            AmfSurfaceVtbl::FIELD_NAMES.len() * pointer
        );
        assert_eq!(
            std::mem::size_of::<AmfBufferVtbl>(),
            AmfBufferVtbl::FIELD_NAMES.len() * pointer
        );
        assert_eq!(
            std::mem::size_of::<AmfTraceVtbl>(),
            AmfTraceVtbl::FIELD_NAMES.len() * pointer
        );
    }
}
