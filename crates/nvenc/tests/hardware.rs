use std::time::{Duration, Instant};

use meta_deck_nvenc::{
    ChromaSampling, Codec, Colorspace, DynamicRange, Encoder, NvencError, NvencOptions,
    PixelFormat, StreamEncoder, VideoConfig,
};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_FLAG, D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RENDER_TARGET_VIEW_DESC_0,
    D3D11_RTV_DIMENSION_TEXTURE2D, D3D11_SDK_VERSION, D3D11_TEX2D_RTV, D3D11CreateDevice,
    ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8G8B8A8_UINT,
    DXGI_FORMAT_R16_UINT, DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1};
use windows::core::Interface;

const NVIDIA_VENDOR_ID: u32 = 0x10de;

struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}

fn init_logging() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("debug")),
        )
        .with_test_writer()
        .try_init();
}

fn nvidia_gpu() -> Option<Gpu> {
    init_logging();
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut index = 0;
    loop {
        let adapter = unsafe { factory.EnumAdapters1(index) }.ok()?;
        let desc = unsafe { adapter.GetDesc1() }.ok()?;
        if desc.VendorId == NVIDIA_VENDOR_ID {
            let name = String::from_utf16_lossy(&desc.Description);
            eprintln!("using adapter {}", name.trim_end_matches('\0'));
            let adapter: IDXGIAdapter = adapter.cast().ok()?;
            let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            unsafe {
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_FLAG(0),
                    Some(&feature_levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            }
            .ok()?;
            return Some(Gpu {
                device: device?,
                context: context?,
            });
        }
        index += 1;
    }
}

struct Case {
    name: &'static str,
    codec: Codec,
    width: u32,
    height: u32,
    framerate: u32,
    dynamic_range: DynamicRange,
    chroma_sampling: ChromaSampling,
    slices_per_frame: u32,
    intra_refresh: bool,
    hdr_display: bool,
}

impl Case {
    fn new(name: &'static str, codec: Codec, width: u32, height: u32) -> Self {
        Self {
            name,
            codec,
            width,
            height,
            framerate: 60,
            dynamic_range: DynamicRange::Sdr8Bit,
            chroma_sampling: ChromaSampling::Yuv420,
            slices_per_frame: 1,
            intra_refresh: false,
            hdr_display: false,
        }
    }

    fn ten_bit_hdr(mut self) -> Self {
        self.dynamic_range = DynamicRange::Hdr10Bit;
        self.hdr_display = true;
        self
    }

    fn yuv444(mut self) -> Self {
        self.chroma_sampling = ChromaSampling::Yuv444;
        self
    }

    fn slices(mut self, slices_per_frame: u32) -> Self {
        self.slices_per_frame = slices_per_frame;
        self
    }

    fn intra_refresh(mut self) -> Self {
        self.intra_refresh = true;
        self
    }

    fn video_config(&self) -> VideoConfig {
        let bitrate_kbps = if self.width >= 3840 { 80_000 } else { 20_000 };
        let mut video = VideoConfig::new(
            self.width,
            self.height,
            self.framerate,
            bitrate_kbps,
            self.codec,
        );
        video.encoder_csc_mode = 0;
        video.dynamic_range = self.dynamic_range;
        video.chroma_sampling = self.chroma_sampling;
        video.slices_per_frame = self.slices_per_frame;
        video.intra_refresh = self.intra_refresh;
        video
    }
}

fn clear_views(
    gpu: &Gpu,
    texture: &ID3D11Texture2D,
    primary: DXGI_FORMAT,
    secondary: Option<DXGI_FORMAT>,
    primary_value: [f32; 4],
    secondary_value: [f32; 4],
) -> windows::core::Result<()> {
    let create_view = |format: DXGI_FORMAT| -> windows::core::Result<ID3D11RenderTargetView> {
        let desc = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: format,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
            },
        };
        let mut view: Option<ID3D11RenderTargetView> = None;
        unsafe {
            gpu.device
                .CreateRenderTargetView(texture, Some(&desc), Some(&mut view))
        }?;
        Ok(view.expect("CreateRenderTargetView succeeded without returning a view"))
    };

    let primary_view = create_view(primary)?;
    unsafe {
        gpu.context
            .ClearRenderTargetView(&primary_view, &primary_value)
    };
    if let Some(secondary) = secondary {
        let secondary_view = create_view(secondary)?;
        unsafe {
            gpu.context
                .ClearRenderTargetView(&secondary_view, &secondary_value)
        };
    }
    Ok(())
}

fn clear_input(
    gpu: &Gpu,
    texture: &ID3D11Texture2D,
    format: PixelFormat,
    step: u32,
) -> windows::core::Result<()> {
    let luma = 0.1 + (step % 8) as f32 * 0.1;
    let chroma_u = 0.3 + (step % 5) as f32 * 0.1;
    let chroma_v = 0.7 - (step % 3) as f32 * 0.1;
    match format {
        PixelFormat::Nv12 => clear_views(
            gpu,
            texture,
            DXGI_FORMAT_R8_UNORM,
            Some(DXGI_FORMAT_R8G8_UNORM),
            [luma, 0.0, 0.0, 0.0],
            [chroma_u, chroma_v, 0.0, 0.0],
        ),
        PixelFormat::P010 => clear_views(
            gpu,
            texture,
            DXGI_FORMAT_R16_UNORM,
            Some(DXGI_FORMAT_R16G16_UNORM),
            [luma, 0.0, 0.0, 0.0],
            [chroma_u, chroma_v, 0.0, 0.0],
        ),
        PixelFormat::Ayuv => clear_views(
            gpu,
            texture,
            DXGI_FORMAT_R8G8B8A8_UINT,
            None,
            [chroma_v * 255.0, chroma_u * 255.0, luma * 255.0, 255.0],
            [0.0; 4],
        ),
        PixelFormat::Yuv444p16 => clear_views(
            gpu,
            texture,
            DXGI_FORMAT_R16_UINT,
            None,
            [(luma * 1023.0).round() * 64.0, 0.0, 0.0, 0.0],
            [0.0; 4],
        ),
    }
}

fn annex_b_nal_headers(data: &[u8]) -> Vec<u8> {
    let mut headers = Vec::new();
    let mut index = 0;
    while index + 3 < data.len() {
        if data[index] == 0 && data[index + 1] == 0 && data[index + 2] == 1 {
            headers.push(data[index + 3]);
            index += 3;
        } else {
            index += 1;
        }
    }
    headers
}

fn h264_nal_types(data: &[u8]) -> Vec<u8> {
    annex_b_nal_headers(data)
        .into_iter()
        .map(|header| header & 0x1f)
        .collect()
}

fn hevc_nal_types(data: &[u8]) -> Vec<u8> {
    annex_b_nal_headers(data)
        .into_iter()
        .map(|header| (header >> 1) & 0x3f)
        .collect()
}

fn av1_obu_types(data: &[u8]) -> Vec<u8> {
    let mut types = Vec::new();
    let mut index = 0;
    while index < data.len() {
        let header = data[index];
        let obu_type = (header >> 3) & 0x0f;
        let has_extension = header & 0x04 != 0;
        let has_size = header & 0x02 != 0;
        if !has_size {
            break;
        }
        types.push(obu_type);
        let mut position = index + 1 + usize::from(has_extension);
        let mut size: usize = 0;
        let mut shift = 0;
        loop {
            let Some(&byte) = data.get(position) else {
                return types;
            };
            position += 1;
            size |= usize::from(byte & 0x7f) << shift;
            shift += 7;
            if byte & 0x80 == 0 {
                break;
            }
        }
        index = position + size;
    }
    types
}

const H264_SLICE_NON_IDR: u8 = 1;
const H264_SLICE_IDR: u8 = 5;
const H264_SPS: u8 = 7;
const H264_PPS: u8 = 8;
const HEVC_VPS: u8 = 32;
const HEVC_SPS: u8 = 33;
const HEVC_PPS: u8 = 34;
const AV1_SEQUENCE_HEADER: u8 = 1;
const AV1_TEMPORAL_DELIMITER: u8 = 2;
const AV1_FRAME: u8 = 6;
const AV1_TILE_GROUP: u8 = 4;

fn is_hevc_vcl(nal_type: u8) -> bool {
    nal_type <= 31
}

fn is_hevc_idr(nal_type: u8) -> bool {
    nal_type == 19 || nal_type == 20
}

fn check_keyframe_headers(codec: Codec, data: &[u8]) -> Result<(), String> {
    match codec {
        Codec::H264 => {
            let types = h264_nal_types(data);
            if types.first() != Some(&H264_SPS)
                || !types.contains(&H264_PPS)
                || !types.contains(&H264_SLICE_IDR)
            {
                return Err(format!(
                    "H.264 IDR NAL types {types:?}, expected SPS/PPS/IDR slice"
                ));
            }
        }
        Codec::Hevc => {
            let types = hevc_nal_types(data);
            if types.first() != Some(&HEVC_VPS)
                || !types.contains(&HEVC_SPS)
                || !types.contains(&HEVC_PPS)
                || !types.iter().any(|nal_type| is_hevc_idr(*nal_type))
            {
                return Err(format!(
                    "HEVC IDR NAL types {types:?}, expected VPS/SPS/PPS/IDR slice"
                ));
            }
        }
        Codec::Av1 => {
            let types = av1_obu_types(data);
            if types.first() != Some(&AV1_TEMPORAL_DELIMITER)
                || types.get(1) != Some(&AV1_SEQUENCE_HEADER)
                || !(types.contains(&AV1_FRAME) || types.contains(&AV1_TILE_GROUP))
            {
                return Err(format!(
                    "AV1 keyframe OBU types {types:?}, expected temporal delimiter, sequence header, frame"
                ));
            }
        }
    }
    Ok(())
}

fn check_inter_frame(codec: Codec, data: &[u8]) -> Result<(), String> {
    match codec {
        Codec::H264 => {
            let types = h264_nal_types(data);
            if types.first() != Some(&H264_SLICE_NON_IDR) {
                return Err(format!(
                    "H.264 inter frame NAL types {types:?}, expected non-IDR slice"
                ));
            }
        }
        Codec::Hevc => {
            let types = hevc_nal_types(data);
            let first = types.first().copied().unwrap_or(u8::MAX);
            if !is_hevc_vcl(first) || is_hevc_idr(first) {
                return Err(format!(
                    "HEVC inter frame NAL types {types:?}, expected trail slice"
                ));
            }
        }
        Codec::Av1 => {
            let types = av1_obu_types(data);
            if types.first() != Some(&AV1_TEMPORAL_DELIMITER)
                || !(types.contains(&AV1_FRAME) || types.contains(&AV1_TILE_GROUP))
            {
                return Err(format!(
                    "AV1 inter frame OBU types {types:?}, expected delimiter, frame"
                ));
            }
        }
    }
    Ok(())
}

fn slice_count(codec: Codec, data: &[u8]) -> usize {
    match codec {
        Codec::H264 => h264_nal_types(data)
            .into_iter()
            .filter(|nal_type| *nal_type == H264_SLICE_IDR || *nal_type == H264_SLICE_NON_IDR)
            .count(),
        Codec::Hevc => hevc_nal_types(data)
            .into_iter()
            .filter(|nal_type| is_hevc_vcl(*nal_type))
            .count(),
        Codec::Av1 => 0,
    }
}

struct Measurement {
    create: Duration,
    encode_average: Duration,
    encode_max: Duration,
    first_frame_bytes: usize,
    inter_frame_bytes: usize,
    rfi_enabled: bool,
}

fn run_case(gpu: &Gpu, case: &Case) -> Result<Measurement, String> {
    let video = case.video_config();
    let colorspace = Colorspace::from_client_config(&video, case.hdr_display);
    let options = NvencOptions::default();

    let create_start = Instant::now();
    let mut encoder = Encoder::new(&gpu.device, &video, colorspace, &options)
        .map_err(|error| format!("create failed: {error}"))?;
    let create = create_start.elapsed();

    let pixel_format = encoder.pixel_format();
    let expected_format = PixelFormat::from_stream(colorspace.bit_depth, video.chroma_sampling);
    if pixel_format != expected_format {
        return Err(format!(
            "pixel format {pixel_format:?}, expected {expected_format:?}"
        ));
    }
    if encoder.width() != case.width || encoder.height() != case.height {
        return Err("encoder dimensions differ from the request".to_owned());
    }

    let texture = encoder.input_texture().clone();
    let mut total = Duration::ZERO;
    let mut maximum = Duration::ZERO;
    let mut first_frame_bytes = 0;
    let mut inter_frame_bytes = 0;
    let rfi_enabled = encoder.reference_frame_invalidation_enabled();

    let mut encode = |encoder: &mut Encoder,
                      frame_index: u64,
                      force_idr: bool|
     -> Result<meta_deck_nvenc::EncodedFrame, String> {
        clear_input(gpu, &texture, pixel_format, frame_index as u32)
            .map_err(|error| format!("clearing the input texture failed: {error}"))?;
        let start = Instant::now();
        let frame = encoder
            .encode_frame(frame_index, force_idr)
            .map_err(|error| format!("encode of frame {frame_index} failed: {error}"))?;
        let elapsed = start.elapsed();
        total += elapsed;
        maximum = maximum.max(elapsed);
        if frame.frame_index != frame_index {
            return Err(format!(
                "frame index {} returned for submitted {frame_index}",
                frame.frame_index
            ));
        }
        if frame.data.is_empty() {
            return Err(format!("frame {frame_index} has an empty bitstream"));
        }
        Ok(frame)
    };

    let mut frames_encoded: u32 = 0;
    for frame_index in 0..9u64 {
        let force_idr = frame_index == 5;
        let frame = encode(&mut encoder, frame_index, force_idr)?;
        frames_encoded += 1;
        let expect_idr = frame_index == 0 || force_idr;
        if frame.idr != expect_idr {
            return Err(format!(
                "frame {frame_index} idr flag {}, expected {expect_idr}",
                frame.idr
            ));
        }
        if frame.after_ref_frame_invalidation {
            return Err(format!(
                "frame {frame_index} claims a reference frame invalidation"
            ));
        }
        if expect_idr {
            check_keyframe_headers(case.codec, &frame.data)
                .map_err(|error| format!("frame {frame_index}: {error}"))?;
            if frame_index == 0 {
                first_frame_bytes = frame.data.len();
                let slices = slice_count(case.codec, &frame.data);
                let requested = case.slices_per_frame as usize;
                let split_frame_allowed =
                    matches!(case.codec, Codec::H264 | Codec::Hevc) && case.width >= 3840;
                let slices_ok = if split_frame_allowed {
                    slices >= requested
                } else {
                    slices == requested
                };
                if case.codec != Codec::Av1 && !slices_ok {
                    return Err(format!(
                        "first frame has {slices} slices, expected {requested}"
                    ));
                }
            }
        } else {
            check_inter_frame(case.codec, &frame.data)
                .map_err(|error| format!("frame {frame_index}: {error}"))?;
            inter_frame_bytes = frame.data.len();
        }
    }

    let rfi_expected = rfi_enabled && !(case.codec == Codec::H264 && case.intra_refresh);
    let small_invalidation = encoder.invalidate_ref_frames(7, 7);
    if small_invalidation != rfi_expected {
        return Err(format!(
            "small invalidation returned {small_invalidation}, expected {rfi_expected}"
        ));
    }

    let idr_after_failed_invalidation = rfi_enabled && !small_invalidation;
    let frame = encode(&mut encoder, 9, idr_after_failed_invalidation)?;
    frames_encoded += 1;
    if frame.after_ref_frame_invalidation != rfi_enabled {
        return Err(format!(
            "frame 9 after_ref_frame_invalidation {}, expected {rfi_enabled}",
            frame.after_ref_frame_invalidation
        ));
    }
    if frame.idr != idr_after_failed_invalidation {
        return Err(format!(
            "frame 9 idr flag {}, expected {idr_after_failed_invalidation}",
            frame.idr
        ));
    }
    if frame.idr {
        check_keyframe_headers(case.codec, &frame.data)
            .map_err(|error| format!("frame 9: {error}"))?;
    } else {
        check_inter_frame(case.codec, &frame.data).map_err(|error| format!("frame 9: {error}"))?;
    }

    let frame = encode(&mut encoder, 10, false)?;
    frames_encoded += 1;
    if frame.after_ref_frame_invalidation {
        return Err("frame 10 still reports a reference frame invalidation".to_owned());
    }

    if encoder.invalidate_ref_frames(0, 10) {
        return Err("an invalidation range larger than the DPB must request an IDR".to_owned());
    }

    let frame = encode(&mut encoder, 11, true)?;
    frames_encoded += 1;
    if !frame.idr {
        return Err("forced IDR after a rejected invalidation was not an IDR".to_owned());
    }
    check_keyframe_headers(case.codec, &frame.data)
        .map_err(|error| format!("frame 11: {error}"))?;

    Ok(Measurement {
        create,
        encode_average: total / frames_encoded,
        encode_max: maximum,
        first_frame_bytes,
        inter_frame_bytes,
        rfi_enabled,
    })
}

#[test]
fn hardware_encode_matrix() {
    let Some(gpu) = nvidia_gpu() else {
        eprintln!("no NVIDIA GPU present, skipping the NVENC hardware matrix");
        return;
    };

    let cases = [
        Case::new("h264 1080p60 nv12", Codec::H264, 1920, 1080),
        Case::new("hevc 1080p60 nv12", Codec::Hevc, 1920, 1080),
        Case::new("av1 1080p60 nv12", Codec::Av1, 1920, 1080),
        Case::new("h264 2160p60 nv12", Codec::H264, 3840, 2160),
        Case::new("hevc 2160p60 nv12", Codec::Hevc, 3840, 2160),
        Case::new("av1 2160p60 nv12", Codec::Av1, 3840, 2160),
        Case::new("hevc 1080p60 p010 hdr", Codec::Hevc, 1920, 1080).ten_bit_hdr(),
        Case::new("av1 1080p60 p010 hdr", Codec::Av1, 1920, 1080).ten_bit_hdr(),
        Case::new("hevc 2160p60 p010 hdr", Codec::Hevc, 3840, 2160).ten_bit_hdr(),
        Case::new("h264 1080p60 ayuv 4:4:4", Codec::H264, 1920, 1080).yuv444(),
        Case::new("hevc 1080p60 ayuv 4:4:4", Codec::Hevc, 1920, 1080).yuv444(),
        Case::new("hevc 1080p60 yuv444p16 cuda", Codec::Hevc, 1920, 1080)
            .ten_bit_hdr()
            .yuv444(),
        Case::new("hevc 2160p60 yuv444p16 cuda", Codec::Hevc, 3840, 2160)
            .ten_bit_hdr()
            .yuv444(),
        Case::new("h264 1080p60 4 slices", Codec::H264, 1920, 1080).slices(4),
        Case::new("hevc 1080p60 4 slices", Codec::Hevc, 1920, 1080).slices(4),
        Case::new("h264 1080p60 intra refresh", Codec::H264, 1920, 1080).intra_refresh(),
        Case::new("hevc 1080p60 intra refresh", Codec::Hevc, 1920, 1080).intra_refresh(),
    ];

    let mut failures = Vec::new();
    for case in &cases {
        match run_case(&gpu, case) {
            Ok(measurement) => eprintln!(
                "PASS {:<30} create {:>7.1} ms, encode avg {:>6.2} ms max {:>6.2} ms, idr {:>7} B, p {:>6} B, rfi {}",
                case.name,
                measurement.create.as_secs_f64() * 1000.0,
                measurement.encode_average.as_secs_f64() * 1000.0,
                measurement.encode_max.as_secs_f64() * 1000.0,
                measurement.first_frame_bytes,
                measurement.inter_frame_bytes,
                measurement.rfi_enabled,
            ),
            Err(error) => {
                eprintln!("FAIL {:<30} {error}", case.name);
                failures.push(format!("{}: {error}", case.name));
            }
        }
    }
    assert!(failures.is_empty(), "hardware cases failed: {failures:#?}");
}

#[test]
fn hardware_stream_encoder_forces_idr_on_request_and_failed_invalidation() {
    let Some(gpu) = nvidia_gpu() else {
        eprintln!("no NVIDIA GPU present, skipping the StreamEncoder check");
        return;
    };
    let case = Case::new("hevc stream encoder", Codec::Hevc, 1920, 1080);
    let video = case.video_config();
    let colorspace = Colorspace::from_client_config(&video, false);
    let encoder = Encoder::new(&gpu.device, &video, colorspace, &NvencOptions::default())
        .expect("HEVC 1080p session on the NVIDIA GPU");
    let texture = encoder.input_texture().clone();
    let pixel_format = encoder.pixel_format();
    let mut stream = StreamEncoder::new(encoder);

    let mut next_frame = 0u64;
    let mut encode = |stream: &mut StreamEncoder| {
        clear_input(&gpu, &texture, pixel_format, next_frame as u32)
            .expect("clearing the NV12 input texture");
        let frame = stream
            .encode_frame(next_frame)
            .expect("encoding a solid colour frame");
        next_frame += 1;
        frame
    };

    assert!(
        encode(&mut stream).idr,
        "the first frame must be an IDR frame"
    );
    for _ in 0..4 {
        assert!(
            !encode(&mut stream).idr,
            "inter frames must not be IDR frames"
        );
    }

    stream.request_idr_frame();
    assert!(stream.idr_requested());
    assert!(
        encode(&mut stream).idr,
        "a requested IDR frame must be an IDR frame"
    );
    assert!(
        !stream.idr_requested(),
        "the request is consumed by the encode"
    );
    assert!(!encode(&mut stream).idr);

    stream.request_idr_frame();
    stream.request_normal_frame();
    assert!(
        !encode(&mut stream).idr,
        "request_normal_frame cancels a pending IDR request"
    );

    stream.invalidate_ref_frames(0, 3);
    assert!(
        stream.idr_requested(),
        "a rejected invalidation falls back to an IDR frame"
    );
    let frame = encode(&mut stream);
    assert!(frame.idr);
    assert!(frame.after_ref_frame_invalidation);

    stream.teardown_async();
}

#[test]
fn hardware_rejects_unsupported_modes() {
    let Some(gpu) = nvidia_gpu() else {
        eprintln!("no NVIDIA GPU present, skipping the NVENC rejection checks");
        return;
    };
    let options = NvencOptions::default();

    let oversized = Case::new("oversized", Codec::H264, 16384, 16384).video_config();
    let colorspace = Colorspace::from_client_config(&oversized, false);
    let result = Encoder::new(&gpu.device, &oversized, colorspace, &options);
    assert!(
        matches!(result, Err(NvencError::ResolutionUnsupported { .. })),
        "oversized resolution must be rejected, got {:?}",
        result.err()
    );

    let ten_bit_h264 = Case::new("h264 10-bit", Codec::H264, 1920, 1080).ten_bit_hdr();
    let video = ten_bit_h264.video_config();
    let colorspace = Colorspace::from_client_config(&video, true);
    let result = Encoder::new(&gpu.device, &video, colorspace, &options);
    assert!(
        matches!(result, Err(NvencError::TenBitUnsupported)),
        "H.264 10-bit must be rejected, got {:?}",
        result.err()
    );

    let yuv444_av1 = Case::new("av1 4:4:4", Codec::Av1, 1920, 1080).yuv444();
    let video = yuv444_av1.video_config();
    let colorspace = Colorspace::from_client_config(&video, false);
    let result = Encoder::new(&gpu.device, &video, colorspace, &options);
    assert!(
        matches!(result, Err(NvencError::Yuv444Unsupported)),
        "AV1 4:4:4 must be rejected, got {:?}",
        result.err()
    );

    let ten_bit_yuv444_av1 = Case::new("av1 10-bit 4:4:4", Codec::Av1, 1920, 1080)
        .ten_bit_hdr()
        .yuv444();
    let video = ten_bit_yuv444_av1.video_config();
    let colorspace = Colorspace::from_client_config(&video, true);
    let result = Encoder::new(&gpu.device, &video, colorspace, &options);
    assert!(
        matches!(result, Err(NvencError::Yuv444Unsupported)),
        "AV1 10-bit 4:4:4 must be rejected through the CUDA path too, got {:?}",
        result.err()
    );
}
