use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicI64, Ordering};
use std::thread;
use std::time::Duration;

use meta_deck_codec::{Codec, Colorspace, EncodedFrame, PixelFormat, VideoConfig};
use tracing::{error, info, warn};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_SAMPLE_DESC,
};
use windows::core::{GUID, Interface, PCWSTR, w};

use crate::codec_init::{ComponentApi, InitOutcome, init_av1, init_h264, init_hevc};
use crate::constants::{
    AMF_EOF, AMF_INPUT_FULL, AMF_MEMORY_HOST, AMF_OK, AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE,
    AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE_INTRA_ONLY, AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE_KEY,
    AMF_VIDEO_ENCODER_AV1_FORCE_INSERT_SEQUENCE_HEADER, AMF_VIDEO_ENCODER_AV1_INPUT_HDR_METADATA,
    AMF_VIDEO_ENCODER_AV1_OUTPUT_FRAME_TYPE, AMF_VIDEO_ENCODER_AV1_OUTPUT_FRAME_TYPE_KEY,
    AMF_VIDEO_ENCODER_AV1_STATISTICS_FEEDBACK, AMF_VIDEO_ENCODER_FORCE_PICTURE_TYPE,
    AMF_VIDEO_ENCODER_HEVC_FORCE_PICTURE_TYPE, AMF_VIDEO_ENCODER_HEVC_INPUT_HDR_METADATA,
    AMF_VIDEO_ENCODER_HEVC_INSERT_AUD, AMF_VIDEO_ENCODER_HEVC_INSERT_HEADER,
    AMF_VIDEO_ENCODER_HEVC_OUTPUT_DATA_TYPE, AMF_VIDEO_ENCODER_HEVC_OUTPUT_DATA_TYPE_IDR,
    AMF_VIDEO_ENCODER_HEVC_PICTURE_TYPE_I, AMF_VIDEO_ENCODER_HEVC_PICTURE_TYPE_IDR,
    AMF_VIDEO_ENCODER_HEVC_STATISTICS_FEEDBACK, AMF_VIDEO_ENCODER_INPUT_HDR_METADATA,
    AMF_VIDEO_ENCODER_INSERT_AUD, AMF_VIDEO_ENCODER_INSERT_PPS, AMF_VIDEO_ENCODER_INSERT_SPS,
    AMF_VIDEO_ENCODER_OUTPUT_DATA_TYPE, AMF_VIDEO_ENCODER_OUTPUT_DATA_TYPE_IDR,
    AMF_VIDEO_ENCODER_PICTURE_TYPE_I, AMF_VIDEO_ENCODER_PICTURE_TYPE_IDR,
    AMF_VIDEO_ENCODER_STATISTICS_FEEDBACK, AMFVideoEncoder_AV1, AMFVideoEncoder_HEVC,
    AMFVideoEncoderVCE_AVC, AVCOL_TRC_SMPTE2084, IID_AMFBuffer, IID_AMFInterface,
};
use crate::device::AmfDevice;
use crate::error::{AmfError, AmfStatus, Result};
use crate::ffi::{
    AmfBuffer, AmfComponent, AmfData, AmfHdrMetadata, AmfInterface, AmfSurface, AmfVariant,
};
use crate::hdr::{HdrInput, amf_hdr_metadata};
use crate::options::{AmdOptions, CodecOptions};
use crate::params::SessionParams;
use crate::variant;
use crate::version::make_full_version;

const PTS_PROP: &str = "PtsProp";
const HDR_METADATA_PROPERTY: PCWSTR = w!("av_frame_hdrmeta");
const AMF_TEXTURE_ARRAY_INDEX_GUID: GUID = GUID::from_values(
    0x28115527,
    0xe7c3,
    0x4b66,
    [0x99, 0xd3, 0x4f, 0x2a, 0xe6, 0xb4, 0x7f, 0xaf],
);
const TEXTURE_ARRAY_INDEX: i32 = 0;
const POLL_INTERVAL: Duration = Duration::from_millis(1);
const OUTPUT_DELAY: i64 = 0;

static NEXT_ENCODER_INDEX: AtomicI64 = AtomicI64::new(0);

pub fn codec_encoder_name(codec: Codec) -> &'static str {
    match codec {
        Codec::H264 => "h264_amf",
        Codec::Hevc => "hevc_amf",
        Codec::Av1 => "av1_amf",
    }
}

fn codec_component_id(codec: Codec) -> PCWSTR {
    match codec {
        Codec::H264 => AMFVideoEncoderVCE_AVC,
        Codec::Hevc => AMFVideoEncoder_HEVC,
        Codec::Av1 => AMFVideoEncoder_AV1,
    }
}

fn dxgi_format(pixel_format: PixelFormat) -> DXGI_FORMAT {
    match pixel_format {
        PixelFormat::P010 => DXGI_FORMAT_P010,
        _ => DXGI_FORMAT_NV12,
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

struct Component {
    raw: *mut AmfComponent,
}

impl Component {
    fn vtbl(&self) -> &crate::ffi::AmfComponentVtbl {
        unsafe { &*(*self.raw).vtbl }
    }
}

impl Drop for Component {
    fn drop(&mut self) {
        unsafe {
            (self.vtbl().terminate)(self.raw);
            (self.vtbl().release)(self.raw);
        }
    }
}

impl ComponentApi for Component {
    fn set_property(&mut self, name: PCWSTR, value: AmfVariant) -> i32 {
        unsafe { (self.vtbl().set_property)(self.raw, name.as_ptr(), value) }
    }

    fn get_property(&mut self, name: PCWSTR) -> (i32, AmfVariant) {
        let mut value = variant::empty();
        let status = unsafe { (self.vtbl().get_property)(self.raw, name.as_ptr(), &mut value) };
        (status, value)
    }

    fn caps_property(&mut self, name: PCWSTR) -> Option<(i32, AmfVariant)> {
        let mut caps = std::ptr::null_mut();
        unsafe { (self.vtbl().get_caps)(self.raw, &mut caps) };
        if caps.is_null() {
            return None;
        }
        let mut value = variant::empty();
        let status = unsafe { ((*(*caps).vtbl).get_property)(caps, name.as_ptr(), &mut value) };
        unsafe { ((*(*caps).vtbl).release)(caps) };
        Some((status, value))
    }

    fn init(&mut self, format: i64, width: i32, height: i32) -> i32 {
        let format = i32::try_from(format).expect("AMF_SURFACE_FORMAT fits in i32");
        unsafe { (self.vtbl().init)(self.raw, format, width, height) }
    }

    fn buffer_property(&mut self, name: PCWSTR) -> Result<Vec<u8>> {
        let (status, value) = self.get_property(name);
        if status != AMF_OK {
            error!(
                "GetProperty(AMF_VIDEO_ENCODER_EXTRADATA) failed with error {}",
                AmfStatus(status)
            );
            return Err(AmfError::Call {
                call: "GetProperty(AMF_VIDEO_ENCODER_EXTRADATA)",
                status: AmfStatus(status),
            });
        }
        let interface = variant::as_interface(&value);
        if interface.is_null() {
            error!("GetProperty(AMF_VIDEO_ENCODER_EXTRADATA) returned NULL");
            return Err(AmfError::NullResult(
                "GetProperty(AMF_VIDEO_ENCODER_EXTRADATA)",
            ));
        }
        let mut buffer: *mut AmfBuffer = std::ptr::null_mut();
        let status = unsafe {
            ((*(*interface).vtbl).query_interface)(
                interface,
                &IID_AMFBuffer,
                (&mut buffer as *mut *mut AmfBuffer).cast::<*mut c_void>(),
            )
        };
        if status != AMF_OK || buffer.is_null() {
            unsafe { ((*(*interface).vtbl).release)(interface) };
            error!(
                "QueryInterface(IID_AMFBuffer) failed with error {}",
                AmfStatus(status)
            );
            return Err(AmfError::Call {
                call: "QueryInterface(IID_AMFBuffer)",
                status: AmfStatus(status),
            });
        }
        let bytes = buffer_bytes(buffer);
        unsafe {
            ((*(*buffer).vtbl).release)(buffer);
            ((*(*interface).vtbl).release)(interface);
        }
        Ok(bytes)
    }
}

fn buffer_bytes(buffer: *mut AmfBuffer) -> Vec<u8> {
    unsafe {
        let vtbl = &*(*buffer).vtbl;
        let size = (vtbl.get_size)(buffer);
        let native = (vtbl.get_native)(buffer).cast::<u8>();
        if native.is_null() || size == 0 {
            return Vec::new();
        }
        std::slice::from_raw_parts(native, size).to_vec()
    }
}

fn surface_set(surface: *mut AmfSurface, name: PCWSTR, value: AmfVariant) -> i32 {
    unsafe { ((*(*surface).vtbl).set_property)(surface, name.as_ptr(), value) }
}

fn buffer_get(buffer: *mut AmfBuffer, name: PCWSTR) -> (i32, AmfVariant) {
    let mut value = variant::empty();
    let status = unsafe { ((*(*buffer).vtbl).get_property)(buffer, name.as_ptr(), &mut value) };
    (status, value)
}

type QueryInterface<T> =
    unsafe extern "system" fn(*mut T, *const crate::ffi::AmfGuid, *mut *mut c_void) -> i32;

fn as_interface<T>(
    object: *mut T,
    query: QueryInterface<T>,
) -> std::result::Result<*mut AmfInterface, i32> {
    let mut interface: *mut AmfInterface = std::ptr::null_mut();
    let status = unsafe {
        query(
            object,
            &IID_AMFInterface,
            (&mut interface as *mut *mut AmfInterface).cast::<*mut c_void>(),
        )
    };
    if status == AMF_OK && !interface.is_null() {
        Ok(interface)
    } else {
        Err(status)
    }
}

fn release_interface(interface: *mut AmfInterface) {
    unsafe { ((*(*interface).vtbl).release)(interface) };
}

pub struct EncodeRequest<'a> {
    pub video: &'a VideoConfig,
    pub colorspace: Colorspace,
    pub options: &'a AmdOptions,
    pub ref_frames_restrict: bool,
    pub max_bitrate_kbps: i32,
    pub hdr: Option<HdrInput>,
}

pub struct AmfEncoder {
    component: Component,
    device: AmfDevice,
    input_texture: ID3D11Texture2D,
    codec: Codec,
    width: i32,
    height: i32,
    pts_property_name: Vec<u16>,
    query_timeout_supported: bool,
    hwsurfaces_in_queue: i64,
    hwsurfaces_in_queue_max: i64,
    submitted_frame: i64,
    encoded_frame: i64,
    timestamps: VecDeque<i64>,
    output_list: VecDeque<EncodedFrame>,
    forced_idr: bool,
    aud: i64,
    color_trc: i64,
    hdr_metadata: Option<AmfHdrMetadata>,
    extradata: Vec<u8>,
}

unsafe impl Send for AmfEncoder {}

fn create_input_texture(device: &ID3D11Device, params: &SessionParams) -> Result<ID3D11Texture2D> {
    let description = D3D11_TEXTURE2D_DESC {
        Width: u32::try_from(params.width).expect("width is positive"),
        Height: u32::try_from(params.height).expect("height is positive"),
        MipLevels: 1,
        ArraySize: 1,
        Format: dxgi_format(params.pixel_format),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&description, None, Some(&mut texture)) }.map_err(
        |source| {
            error!("Could not create the texture ({:x})", source.code().0);
            AmfError::Windows {
                call: "ID3D11Device::CreateTexture2D",
                source,
            }
        },
    )?;
    texture.ok_or(AmfError::NullResult("ID3D11Device::CreateTexture2D"))
}

impl AmfEncoder {
    pub fn new(device: &ID3D11Device, request: &EncodeRequest<'_>) -> Result<Self> {
        let codec = request.video.codec;
        let params = SessionParams::new(
            request.video,
            &request.colorspace,
            request.options.coder,
            request.ref_frames_restrict,
            request.max_bitrate_kbps,
        )?;
        let name = codec_encoder_name(codec);
        let mut retries = 0;
        loop {
            let options =
                CodecOptions::sunshine(codec, request.options, request.video, retries > 0);
            match Self::open(device, &params, &options, request) {
                Ok(encoder) => return Ok(encoder),
                Err(source) if CodecOptions::has_fallback(codec) && retries == 0 => {
                    info!(
                        "Retrying with fallback configuration options for [{name}] after error: {source}"
                    );
                    retries += 1;
                }
                Err(source) => {
                    error!("Could not open codec [{name}]: {source}");
                    return Err(source);
                }
            }
        }
    }

    fn open(
        device: &ID3D11Device,
        params: &SessionParams,
        options: &CodecOptions,
        request: &EncodeRequest<'_>,
    ) -> Result<Self> {
        let input_texture = create_input_texture(device, params)?;
        let amf_device = AmfDevice::from_d3d11(device, request.options.debug_log)?;

        let mut hwsurfaces_in_queue_max = options.hwsurfaces_in_queue_max;
        if options.pa_lookahead_buffer_depth >= hwsurfaces_in_queue_max {
            warn!(
                "async_depth ({hwsurfaces_in_queue_max}) too small for lookahead ({}), increasing to ({})",
                options.pa_lookahead_buffer_depth,
                options.pa_lookahead_buffer_depth + 1
            );
            hwsurfaces_in_queue_max = options.pa_lookahead_buffer_depth + 1;
        }

        let index = NEXT_ENCODER_INDEX.fetch_add(1, Ordering::SeqCst);
        let pts_property_name = wide(&format!("{PTS_PROP}{index}"));

        if params.pixel_format == PixelFormat::P010
            && amf_device.version() < make_full_version(1, 4, 32, 0)
        {
            error!("10-bit encoder is not supported by AMD GPU drivers versions lower than 23.30.");
            return Err(AmfError::TenBitDriverTooOld);
        }

        let component_id = codec_component_id(params.codec);
        let raw = amf_device
            .create_component(component_id)
            .map_err(|status| {
                let id = unsafe { component_id.to_string() }.unwrap_or_default();
                error!(
                    "CreateComponent({id}) failed with error {}",
                    AmfStatus(status)
                );
                AmfError::Call {
                    call: "CreateComponent()",
                    status: AmfStatus(status),
                }
            })?;
        let mut component = Component { raw };

        let outcome: InitOutcome = match params.codec {
            Codec::H264 => init_h264(&mut component, params, options)?,
            Codec::Hevc => init_hevc(&mut component, params, options)?,
            Codec::Av1 => init_av1(&mut component, params, options)?,
        };

        let hdr_metadata = (params.color.transfer_function == AVCOL_TRC_SMPTE2084)
            .then_some(request.hdr)
            .flatten()
            .map(|input| amf_hdr_metadata(&input));

        Ok(Self {
            component,
            device: amf_device,
            input_texture,
            codec: params.codec,
            width: params.width,
            height: params.height,
            pts_property_name,
            query_timeout_supported: outcome.query_timeout_supported,
            hwsurfaces_in_queue: 0,
            hwsurfaces_in_queue_max,
            submitted_frame: 0,
            encoded_frame: 0,
            timestamps: VecDeque::new(),
            output_list: VecDeque::new(),
            forced_idr: options.forced_idr,
            aud: options.aud,
            color_trc: params.color.transfer_function,
            hdr_metadata,
            extradata: outcome.extradata,
        })
    }

    pub fn input_texture(&self) -> &ID3D11Texture2D {
        &self.input_texture
    }

    pub fn extradata(&self) -> &[u8] {
        &self.extradata
    }

    pub fn runtime_version(&self) -> u64 {
        self.device.version()
    }

    pub fn query_timeout_supported(&self) -> bool {
        self.query_timeout_supported
    }

    fn wrap_input_surface(&mut self) -> Result<*mut AmfSurface> {
        let index = TEXTURE_ARRAY_INDEX;
        unsafe {
            self.input_texture.SetPrivateData(
                &AMF_TEXTURE_ARRAY_INDEX_GUID,
                std::mem::size_of_val(&index) as u32,
                Some(std::ptr::from_ref(&index).cast::<c_void>()),
            )
        }
        .map_err(|source| AmfError::Windows {
            call: "ID3D11Texture2D::SetPrivateData",
            source,
        })?;
        let context = self.device.context();
        let mut surface = std::ptr::null_mut();
        let status = unsafe {
            ((*(*context).vtbl).create_surface_from_dx11_native)(
                context,
                self.input_texture.as_raw(),
                &mut surface,
                std::ptr::null_mut(),
            )
        };
        if status != AMF_OK || surface.is_null() {
            error!(
                "CreateSurfaceFromDX11Native() failed  with error {}",
                AmfStatus(status)
            );
            return Err(AmfError::Call {
                call: "CreateSurfaceFromDX11Native()",
                status: AmfStatus(status),
            });
        }
        Ok(surface)
    }

    fn attach_hdr_metadata(&mut self, surface: *mut AmfSurface) -> Result<()> {
        if self.color_trc != AVCOL_TRC_SMPTE2084 {
            return Ok(());
        }
        let context = self.device.context();
        let mut buffer = std::ptr::null_mut();
        let memory_type = i32::try_from(AMF_MEMORY_HOST).expect("AMF_MEMORY_TYPE fits in i32");
        let status = unsafe {
            ((*(*context).vtbl).alloc_buffer)(
                context,
                memory_type,
                std::mem::size_of::<AmfHdrMetadata>(),
                &mut buffer,
            )
        };
        if status != AMF_OK || buffer.is_null() {
            return Ok(());
        }
        let result = self.fill_hdr_buffer(surface, buffer);
        unsafe { ((*(*buffer).vtbl).release)(buffer) };
        result
    }

    fn fill_hdr_buffer(&mut self, surface: *mut AmfSurface, buffer: *mut AmfBuffer) -> Result<()> {
        let Some(metadata) = self.hdr_metadata else {
            return Ok(());
        };
        unsafe {
            let native = ((*(*buffer).vtbl).get_native)(buffer).cast::<AmfHdrMetadata>();
            if !native.is_null() {
                native.write_unaligned(metadata);
            }
        }
        let encoder_property = match self.codec {
            Codec::H264 => AMF_VIDEO_ENCODER_INPUT_HDR_METADATA,
            Codec::Hevc => AMF_VIDEO_ENCODER_HEVC_INPUT_HDR_METADATA,
            Codec::Av1 => AMF_VIDEO_ENCODER_AV1_INPUT_HDR_METADATA,
        };
        if let Ok(interface) = as_interface(buffer, unsafe { (*(*buffer).vtbl).query_interface }) {
            self.component
                .set_property(encoder_property, variant::interface(interface));
            release_interface(interface);
        }
        let status = match as_interface(buffer, unsafe { (*(*buffer).vtbl).query_interface }) {
            Ok(interface) => {
                let status = surface_set(
                    surface,
                    HDR_METADATA_PROPERTY,
                    variant::interface(interface),
                );
                release_interface(interface);
                status
            }
            Err(status) => status,
        };
        if status != AMF_OK {
            error!(
                "SetProperty failed for \"av_frame_hdrmeta\" with error {}",
                AmfStatus(status)
            );
            return Err(AmfError::Call {
                call: "SetProperty(av_frame_hdrmeta)",
                status: AmfStatus(status),
            });
        }
        Ok(())
    }

    fn set_frame_properties(&mut self, surface: *mut AmfSurface, idr: bool) {
        match self.codec {
            Codec::H264 => {
                surface_set(
                    surface,
                    AMF_VIDEO_ENCODER_STATISTICS_FEEDBACK,
                    variant::boolean(true),
                );
                surface_set(
                    surface,
                    AMF_VIDEO_ENCODER_INSERT_AUD,
                    variant::int64(i64::from(self.aud != 0)),
                );
                if idr {
                    if self.forced_idr {
                        surface_set(surface, AMF_VIDEO_ENCODER_INSERT_SPS, variant::int64(1));
                        surface_set(surface, AMF_VIDEO_ENCODER_INSERT_PPS, variant::int64(1));
                        surface_set(
                            surface,
                            AMF_VIDEO_ENCODER_FORCE_PICTURE_TYPE,
                            variant::int64(AMF_VIDEO_ENCODER_PICTURE_TYPE_IDR),
                        );
                    } else {
                        surface_set(
                            surface,
                            AMF_VIDEO_ENCODER_FORCE_PICTURE_TYPE,
                            variant::int64(AMF_VIDEO_ENCODER_PICTURE_TYPE_I),
                        );
                    }
                }
            }
            Codec::Hevc => {
                surface_set(
                    surface,
                    AMF_VIDEO_ENCODER_HEVC_STATISTICS_FEEDBACK,
                    variant::boolean(true),
                );
                surface_set(
                    surface,
                    AMF_VIDEO_ENCODER_HEVC_INSERT_AUD,
                    variant::int64(i64::from(self.aud != 0)),
                );
                if idr {
                    if self.forced_idr {
                        surface_set(
                            surface,
                            AMF_VIDEO_ENCODER_HEVC_INSERT_HEADER,
                            variant::int64(1),
                        );
                        surface_set(
                            surface,
                            AMF_VIDEO_ENCODER_HEVC_FORCE_PICTURE_TYPE,
                            variant::int64(AMF_VIDEO_ENCODER_HEVC_PICTURE_TYPE_IDR),
                        );
                    } else {
                        surface_set(
                            surface,
                            AMF_VIDEO_ENCODER_HEVC_FORCE_PICTURE_TYPE,
                            variant::int64(AMF_VIDEO_ENCODER_HEVC_PICTURE_TYPE_I),
                        );
                    }
                }
            }
            Codec::Av1 => {
                surface_set(
                    surface,
                    AMF_VIDEO_ENCODER_AV1_STATISTICS_FEEDBACK,
                    variant::boolean(true),
                );
                if idr {
                    if self.forced_idr {
                        surface_set(
                            surface,
                            AMF_VIDEO_ENCODER_AV1_FORCE_INSERT_SEQUENCE_HEADER,
                            variant::int64(1),
                        );
                        surface_set(
                            surface,
                            AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE,
                            variant::int64(AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE_KEY),
                        );
                    } else {
                        surface_set(
                            surface,
                            AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE,
                            variant::int64(AMF_VIDEO_ENCODER_AV1_FORCE_FRAME_TYPE_INTRA_ONLY),
                        );
                    }
                }
            }
        }
    }

    fn submit_input(&mut self, surface: *mut AmfSurface) -> i32 {
        unsafe {
            (self.component.vtbl().submit_input)(self.component.raw, surface.cast::<AmfData>())
        }
    }

    fn release_surface(surface: *mut AmfSurface) {
        unsafe { ((*(*surface).vtbl).release)(surface) };
    }

    fn query_output(&mut self) -> (i32, Option<*mut AmfBuffer>) {
        let mut data: *mut AmfData = std::ptr::null_mut();
        let status = unsafe { (self.component.vtbl().query_output)(self.component.raw, &mut data) };
        if data.is_null() {
            return (status, None);
        }
        let mut buffer: *mut AmfBuffer = std::ptr::null_mut();
        unsafe {
            ((*(*data).vtbl).query_interface)(
                data,
                &IID_AMFBuffer,
                (&mut buffer as *mut *mut AmfBuffer).cast::<*mut c_void>(),
            );
            ((*(*data).vtbl).release)(data);
        }
        self.hwsurfaces_in_queue -= 1;
        self.encoded_frame += 1;
        (status, (!buffer.is_null()).then_some(buffer))
    }

    fn copy_buffer(&mut self, buffer: *mut AmfBuffer) -> Result<EncodedFrame> {
        let data = buffer_bytes(buffer);
        let idr = match self.codec {
            Codec::H264 => {
                let (_, value) = buffer_get(buffer, AMF_VIDEO_ENCODER_OUTPUT_DATA_TYPE);
                variant::as_int64(&value) == AMF_VIDEO_ENCODER_OUTPUT_DATA_TYPE_IDR
            }
            Codec::Hevc => {
                let (_, value) = buffer_get(buffer, AMF_VIDEO_ENCODER_HEVC_OUTPUT_DATA_TYPE);
                variant::as_int64(&value) == AMF_VIDEO_ENCODER_HEVC_OUTPUT_DATA_TYPE_IDR
            }
            Codec::Av1 => {
                let (_, value) = buffer_get(buffer, AMF_VIDEO_ENCODER_AV1_OUTPUT_FRAME_TYPE);
                variant::as_int64(&value) == AMF_VIDEO_ENCODER_AV1_OUTPUT_FRAME_TYPE_KEY
            }
        };
        let (_, pts) = buffer_get(buffer, PCWSTR(self.pts_property_name.as_ptr()));
        let pts = variant::as_int64(&pts);
        if self.timestamps.pop_front().is_none() {
            error!("timestamp_list is empty");
            return Err(AmfError::NoPacket {
                frame_index: u64::try_from(pts).unwrap_or_default(),
            });
        }
        Ok(EncodedFrame {
            data,
            frame_index: u64::try_from(pts).unwrap_or_default(),
            idr,
            after_ref_frame_invalidation: false,
        })
    }

    fn wait(&self) {
        if !self.query_timeout_supported {
            thread::sleep(POLL_INTERVAL);
        }
    }

    fn submit_frame(&mut self, pts: i64, idr: bool) -> Result<Option<*mut AmfSurface>> {
        let surface = self.wrap_input_surface()?;
        self.hwsurfaces_in_queue += 1;
        unsafe { ((*(*surface).vtbl).set_crop)(surface, 0, 0, self.width, self.height) };
        if let Err(source) = self.attach_hdr_metadata(surface) {
            Self::release_surface(surface);
            return Err(source);
        }
        unsafe { ((*(*surface).vtbl).set_pts)(surface, pts) };
        surface_set(
            surface,
            PCWSTR(self.pts_property_name.as_ptr()),
            variant::int64(pts),
        );
        self.set_frame_properties(surface, idr);

        let status = self.submit_input(surface);
        if status == AMF_INPUT_FULL {
            return Ok(Some(surface));
        }
        Self::release_surface(surface);
        if status != AMF_OK {
            error!("SubmitInput() failed with error {}", AmfStatus(status));
            return Err(AmfError::Call {
                call: "SubmitInput()",
                status: AmfStatus(status),
            });
        }
        self.submitted_frame += 1;
        self.timestamps.push_back(pts);
        Ok(None)
    }

    fn take_buffer(&mut self, buffer: *mut AmfBuffer) -> Result<EncodedFrame> {
        let copied = self.copy_buffer(buffer);
        unsafe { ((*(*buffer).vtbl).release)(buffer) };
        copied
    }

    fn receive_packet(&mut self, frame: &mut Option<(i64, bool)>) -> Result<Option<EncodedFrame>> {
        if let Some(packet) = self.output_list.pop_front() {
            return Ok(Some(packet));
        }

        let mut resubmit = None;
        let mut pts = 0;
        match frame.take() {
            Some((frame_pts, idr)) => {
                pts = frame_pts;
                resubmit = self.submit_frame(frame_pts, idr)?;
            }
            None => {
                if self.submitted_frame <= self.encoded_frame + OUTPUT_DELAY {
                    return Ok(None);
                }
            }
        }

        let mut packet = None;
        let mut status;
        loop {
            let (query, buffer) = self.query_output();
            status = query;
            if let Some(buffer) = buffer {
                match self.take_buffer(buffer) {
                    Ok(copied) => packet = Some(copied),
                    Err(source) => {
                        if let Some(surface) = resubmit {
                            Self::release_surface(surface);
                        }
                        error!("amf_copy_buffer() failed with error {source}");
                        return Err(source);
                    }
                }
                break;
            }
            if self.hwsurfaces_in_queue >= self.hwsurfaces_in_queue_max || resubmit.is_some() {
                self.wait();
                continue;
            }
            break;
        }

        if status == AMF_EOF || packet.is_none() {
            if let Some(surface) = resubmit {
                Self::release_surface(surface);
            }
            return Ok(None);
        }
        if let Some(surface) = resubmit {
            self.resubmit(surface, pts)?;
        }
        Ok(packet)
    }

    pub fn encode_frame(&mut self, frame_index: u64, idr: bool) -> Result<Vec<EncodedFrame>> {
        let pts = i64::try_from(frame_index).unwrap_or(i64::MAX);
        let mut frame = Some((pts, idr));
        let mut packets = Vec::new();
        while let Some(packet) = self.receive_packet(&mut frame)? {
            if idr && !packet.idr {
                error!("Encoder did not produce IDR frame when requested!");
            }
            packets.push(packet);
        }
        Ok(packets)
    }

    fn resubmit(&mut self, surface: *mut AmfSurface, pts: i64) -> Result<()> {
        let mut status;
        loop {
            status = self.submit_input(surface);
            if status != AMF_INPUT_FULL {
                break;
            }
            self.wait();
            let (_, buffer) = self.query_output();
            if let Some(buffer) = buffer {
                match self.take_buffer(buffer) {
                    Ok(packet) => self.output_list.push_back(packet),
                    Err(source) => {
                        Self::release_surface(surface);
                        return Err(source);
                    }
                }
            }
        }
        Self::release_surface(surface);
        if status != AMF_OK {
            error!("SubmitInput() failed with error {}", AmfStatus(status));
            return Err(AmfError::Call {
                call: "SubmitInput()",
                status: AmfStatus(status),
            });
        }
        self.timestamps.push_back(pts);
        self.submitted_frame += 1;
        Ok(())
    }

    fn drain(&mut self) {
        let drain = self.component.vtbl().drain;
        let mut status = unsafe { drain(self.component.raw) };
        let mut delayed_drain = status == AMF_INPUT_FULL;
        let mut eof = status == AMF_OK;
        if !delayed_drain && status != AMF_OK {
            error!("Drain() failed with error {}", AmfStatus(status));
            return;
        }
        loop {
            let (query, buffer) = self.query_output();
            if let Some(buffer) = buffer {
                unsafe { ((*(*buffer).vtbl).release)(buffer) };
                self.timestamps.pop_front();
                if delayed_drain {
                    status = unsafe { drain(self.component.raw) };
                    if status == AMF_INPUT_FULL {
                        warn!(
                            "Data acquired but delayed drain submission got AMF_INPUT_FULL- should not happen"
                        );
                    } else {
                        delayed_drain = false;
                        eof = true;
                        if status != AMF_OK {
                            error!("Repeated Drain() failed with error {}", AmfStatus(status));
                            return;
                        }
                    }
                }
                continue;
            }
            if query == AMF_EOF {
                return;
            }
            if delayed_drain || eof || self.hwsurfaces_in_queue >= self.hwsurfaces_in_queue_max {
                self.wait();
                continue;
            }
            return;
        }
    }
}

impl Drop for AmfEncoder {
    fn drop(&mut self) {
        if self.submitted_frame > 0 {
            self.drain();
        }
    }
}

pub struct AmfStreamEncoder {
    encoder: AmfEncoder,
    force_idr: bool,
}

impl AmfStreamEncoder {
    pub fn new(encoder: AmfEncoder) -> Self {
        Self {
            encoder,
            force_idr: false,
        }
    }

    pub fn encoder(&self) -> &AmfEncoder {
        &self.encoder
    }

    pub fn request_idr_frame(&mut self) {
        self.force_idr = true;
    }

    pub fn request_normal_frame(&mut self) {
        self.force_idr = false;
    }

    pub fn idr_requested(&self) -> bool {
        self.force_idr
    }

    pub fn invalidate_ref_frames(&mut self, _first_frame: u64, _last_frame: u64) {
        error!("Encoder doesn't support reference frame invalidation");
        self.request_idr_frame();
    }

    pub fn encode_frame(&mut self, frame_index: u64) -> Result<Vec<EncodedFrame>> {
        self.encoder.encode_frame(frame_index, self.force_idr)
    }
}
