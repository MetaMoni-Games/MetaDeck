use std::time::Instant;

use meta_deck_amf::{
    AmdOptions, AmfEncoder, AmfStreamEncoder, EncodeRequest, VersionParts, VersionQuery,
    query_runtime_version,
};
use meta_deck_codec::{Codec, Colorspace, ColorspaceKind, DynamicRange, PixelFormat, VideoConfig};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_RENDER_TARGET_VIEW_DESC,
    D3D11_RENDER_TARGET_VIEW_DESC_0, D3D11_RTV_DIMENSION_TEXTURE2D, D3D11_SDK_VERSION,
    D3D11_TEX2D_RTV, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R16_UNORM,
    DXGI_FORMAT_R16G16_UNORM,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1};
use windows::core::Interface;

const AMD_VENDOR_ID: u32 = 0x1002;
const FRAMES: u64 = 120;
const MID_STREAM_IDR: u64 = 60;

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

fn amd_gpu() -> Option<Gpu> {
    init_logging();
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }.ok()?;
    let mut index = 0;
    loop {
        let adapter = unsafe { factory.EnumAdapters1(index) }.ok()?;
        let desc = unsafe { adapter.GetDesc1() }.ok()?;
        let has_output = unsafe { adapter.EnumOutputs(0) }.is_ok();
        if desc.VendorId == AMD_VENDOR_ID && has_output {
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
                    D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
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

fn clear_views(
    gpu: &Gpu,
    texture: &ID3D11Texture2D,
    formats: [DXGI_FORMAT; 2],
    values: [[f32; 4]; 2],
) {
    for (format, value) in formats.into_iter().zip(values) {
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
        }
        .expect("render target view on the encoder input");
        let view = view.expect("CreateRenderTargetView returned a view");
        unsafe { gpu.context.ClearRenderTargetView(&view, &value) };
    }
}

fn clear_input(gpu: &Gpu, texture: &ID3D11Texture2D, format: PixelFormat, step: u64) {
    let luma = 0.1 + (step % 8) as f32 * 0.1;
    let chroma_u = 0.3 + (step % 5) as f32 * 0.1;
    let chroma_v = 0.7 - (step % 3) as f32 * 0.1;
    let formats = match format {
        PixelFormat::P010 => [DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM],
        _ => [DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM],
    };
    clear_views(
        gpu,
        texture,
        formats,
        [[luma, 0.0, 0.0, 0.0], [chroma_u, chroma_v, 0.0, 0.0]],
    );
}

fn run_case(gpu: &Gpu, name: &str, video: VideoConfig, colorspace: Colorspace) -> bool {
    let options = AmdOptions::default();
    let request = EncodeRequest {
        video: &video,
        colorspace,
        options: &options,
        ref_frames_restrict: true,
        max_bitrate_kbps: 0,
        hdr: None,
    };
    let created = Instant::now();
    let encoder = match AmfEncoder::new(&gpu.device, &request) {
        Ok(encoder) => encoder,
        Err(error) => {
            eprintln!("{name}: could not create the encoder: {error}");
            return false;
        }
    };
    let create_ms = created.elapsed().as_secs_f64() * 1000.0;
    let format = PixelFormat::from_stream(colorspace.bit_depth, video.chroma_sampling);
    let texture = encoder.input_texture().clone();
    let query_timeout = encoder.query_timeout_supported();
    let extradata = encoder.extradata().len();
    let mut stream = AmfStreamEncoder::new(encoder);

    let mut total_bytes = 0usize;
    let mut times = Vec::new();
    let mut idr_frames = Vec::new();
    let mut indices = Vec::new();
    for frame in 1..=FRAMES {
        clear_input(gpu, &texture, format, frame);
        if frame == 1 || frame == MID_STREAM_IDR {
            stream.request_idr_frame();
        }
        let start = Instant::now();
        let packets = stream
            .encode_frame(frame)
            .unwrap_or_else(|error| panic!("{name}: encode frame {frame}: {error}"));
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        stream.request_normal_frame();
        assert_eq!(packets.len(), 1, "{name}: one packet per frame");
        for packet in packets {
            assert!(!packet.data.is_empty(), "{name}: empty packet");
            total_bytes += packet.data.len();
            indices.push(packet.frame_index);
            if packet.idr {
                idr_frames.push(packet.frame_index);
            }
        }
    }
    drop(stream);

    let average = times.iter().sum::<f64>() / times.len() as f64;
    let max = times.iter().cloned().fold(0.0, f64::max);
    eprintln!(
        "{name}: create {create_ms:.0} ms, query timeout {query_timeout}, extradata {extradata} B, \
         {} packets {} kB, encode avg {average:.2} ms max {max:.2} ms, IDR at {idr_frames:?}",
        indices.len(),
        total_bytes / 1024
    );
    assert_eq!(
        indices,
        (1..=FRAMES).collect::<Vec<_>>(),
        "{name}: frame indices"
    );
    assert_eq!(idr_frames.first(), Some(&1), "{name}: first packet is IDR");
    assert!(
        idr_frames.contains(&MID_STREAM_IDR),
        "{name}: requested IDR at {MID_STREAM_IDR}"
    );
    true
}

fn sdr(full_range: bool) -> Colorspace {
    Colorspace {
        kind: ColorspaceKind::Rec709,
        full_range,
        bit_depth: 8,
    }
}

fn video(codec: Codec, width: u32, height: u32) -> VideoConfig {
    let mut video = VideoConfig::new(width, height, 60, 20_000, codec);
    video.encoder_csc_mode = 3;
    video
}

#[test]
fn amf_runtime_version_is_readable() {
    match query_runtime_version() {
        VersionQuery::Version(version) => {
            eprintln!("AMF runtime {}", VersionParts::from_full(version));
        }
        other => eprintln!("AMF runtime not available: {other:?}"),
    }
}

#[test]
fn amf_encodes_h264_hevc_av1_on_this_gpu() {
    let Some(gpu) = amd_gpu() else {
        eprintln!("no AMD adapter with an output, skipping");
        return;
    };
    let mut passed = Vec::new();
    for (name, codec, width, height) in [
        ("H.264 1080p60", Codec::H264, 1920, 1080),
        ("HEVC 1080p60", Codec::Hevc, 1920, 1080),
        ("AV1 1080p60", Codec::Av1, 1920, 1080),
        ("H.264 1600x2560", Codec::H264, 1600, 2560),
        ("HEVC 2560x1600", Codec::Hevc, 2560, 1600),
        ("AV1 2560x1600", Codec::Av1, 2560, 1600),
        ("HEVC 2160p60", Codec::Hevc, 3840, 2160),
    ] {
        if run_case(&gpu, name, video(codec, width, height), sdr(true)) {
            passed.push(name);
        }
    }
    let mut hevc10 = video(Codec::Hevc, 1920, 1080);
    hevc10.dynamic_range = DynamicRange::Hdr10Bit;
    let ten_bit = Colorspace {
        kind: ColorspaceKind::Bt2020Sdr,
        full_range: false,
        bit_depth: 10,
    };
    if run_case(&gpu, "HEVC Main10 1080p60", hevc10.clone(), ten_bit) {
        passed.push("HEVC Main10 1080p60");
    }
    let mut av110 = hevc10;
    av110.codec = Codec::Av1;
    if run_case(&gpu, "AV1 10-bit 1080p60", av110, ten_bit) {
        passed.push("AV1 10-bit 1080p60");
    }
    eprintln!("passed: {passed:?}");
    assert!(passed.contains(&"H.264 1080p60"), "H.264 must work on AMF");
}
