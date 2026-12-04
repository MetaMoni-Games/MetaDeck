use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

use crate::capture_status::{Capture, CursorMode};
use crate::colorspace::{Colorspace, SunshineColorspace};
use crate::config::CaptureConfig;
use crate::converter::{Converter, ConverterConfig};
use crate::device::GpuDevice;
use crate::display_target::display_names;
use crate::duplicator::Duplicator;
use crate::error::CaptureError;
use crate::frame::{Frame, FrameChange, SharedImage};
use crate::output_format::{Fp16Policy, OutputFormat};
use crate::rotation::Rotation;
use crate::test_window::TestWindow;

const NVIDIA_VENDOR_ID: u32 = 0x10DE;

static HARDWARE_LOCK: Mutex<()> = Mutex::new(());

const DISPLAY_WAKE_DELAY: Duration = Duration::from_millis(500);

static DISPLAY_WAKE: std::sync::Once = std::sync::Once::new();

fn lock_hardware() -> MutexGuard<'static, ()> {
    let guard = HARDWARE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    DISPLAY_WAKE.call_once(|| {
        crate::process_state::request_display_awake_once();
        std::thread::sleep(DISPLAY_WAKE_DELAY);
    });
    guard
}

fn try_duplicator() -> Option<Duplicator> {
    let mut config = CaptureConfig::for_stream(60);
    config.nv_realtime_hags = false;
    match Duplicator::new(&config) {
        Ok(duplicator) => Some(duplicator),
        Err(CaptureError::NoOutput) => {
            eprintln!("skipping hardware test: no capturable display is available");
            None
        }
        Err(error) => panic!("Duplicator::new failed: {error}"),
    }
}

fn try_create_output_texture(
    device: &GpuDevice,
    format: OutputFormat,
    width: u32,
    height: u32,
) -> Option<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: format.texture_height(height),
        MipLevels: 1,
        ArraySize: 1,
        Format: format.dxgi_format(),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .device()
            .CreateTexture2D(&desc, None, Some(&mut texture))
    }
    .ok()?;
    texture
}

fn create_output_texture(
    device: &GpuDevice,
    format: OutputFormat,
    width: u32,
    height: u32,
) -> ID3D11Texture2D {
    try_create_output_texture(device, format, width, height)
        .unwrap_or_else(|| panic!("creating the {format:?} output texture failed"))
}

struct ReadBack {
    bytes: Vec<u8>,
    row_pitch: usize,
    height: usize,
}

fn read_back(device: &GpuDevice, texture: &ID3D11Texture2D) -> ReadBack {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        ..desc
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .device()
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
    }
    .unwrap_or_else(|error| panic!("creating the staging texture failed: {error}"));
    let staging = staging.expect("CreateTexture2D succeeded so a texture was returned");

    let context = device.context();
    unsafe { context.CopyResource(&staging, texture) };

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
        .unwrap_or_else(|error| panic!("mapping the staging texture failed: {error}"));

    let row_pitch = mapped.RowPitch as usize;
    let total = row_pitch * desc.Height as usize * 3 / 2;
    let plane_bytes = row_pitch * desc.Height as usize;
    let copy_len = match desc.Format {
        DXGI_FORMAT_NV12 | DXGI_FORMAT_P010 => total,
        _ => plane_bytes,
    };
    let bytes = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), copy_len) }.to_vec();
    unsafe { context.Unmap(&staging, 0) };

    ReadBack {
        bytes,
        row_pitch,
        height: desc.Height as usize,
    }
}

struct Planes420 {
    y: Vec<u16>,
    uv: Vec<u16>,
    width: usize,
}

impl Planes420 {
    fn y_at(&self, x: usize, y: usize) -> u16 {
        self.y[y * self.width + x]
    }

    fn uv_at(&self, x: usize, y: usize) -> (u16, u16) {
        let index = (y * (self.width / 2) + x) * 2;
        (self.uv[index], self.uv[index + 1])
    }
}

fn decode_420(read: &ReadBack, width: usize, bytes_per_sample: usize) -> Planes420 {
    let height = read.height;
    let sample = |row: usize, column: usize| -> u16 {
        let offset = row * read.row_pitch + column * bytes_per_sample;
        if bytes_per_sample == 1 {
            u16::from(read.bytes[offset])
        } else {
            u16::from_le_bytes([read.bytes[offset], read.bytes[offset + 1]])
        }
    };

    let mut y = Vec::with_capacity(width * height);
    for row in 0..height {
        for column in 0..width {
            y.push(sample(row, column));
        }
    }

    let mut uv = Vec::with_capacity(width * height / 2);
    for row in 0..height / 2 {
        for column in 0..width {
            uv.push(sample(height + row, column));
        }
    }

    Planes420 { y, uv, width }
}

fn synthetic_frame(
    device: &GpuDevice,
    width: u32,
    height: u32,
    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    color: [f32; 4],
) -> Frame {
    let image = Arc::new(SharedImage::new(1, width, height));
    image
        .complete(device.device(), format, false)
        .expect("creating the shared capture image failed");

    let (render_target, mutex) = {
        let state = image.lock_state();
        let resources = state
            .resources
            .as_ref()
            .expect("complete() created resources");
        (
            resources.render_target.clone(),
            resources.keyed_mutex.clone(),
        )
    };

    unsafe { mutex.AcquireSync(0, u32::MAX) }.expect("acquiring the capture-side mutex failed");
    unsafe {
        device
            .context()
            .ClearRenderTargetView(&render_target, &color)
    };
    unsafe { mutex.ReleaseSync(0) }.expect("releasing the capture-side mutex failed");
    image.lock_state().blank = false;

    Frame::new(image, Some(Instant::now()), FrameChange::Image)
}

fn stored_rgb(device: &GpuDevice, frame: &Frame) -> [f64; 3] {
    let texture = frame.texture().expect("synthetic frame has a texture");
    let mutex = frame
        .image()
        .lock_state()
        .resources
        .as_ref()
        .expect("synthetic frame has resources")
        .keyed_mutex
        .clone();
    unsafe { mutex.AcquireSync(0, u32::MAX) }.expect("acquiring the capture-side mutex failed");
    let read = read_back(device, &texture);
    unsafe { mutex.ReleaseSync(0) }.expect("releasing the capture-side mutex failed");
    let (blue, green, red) = (read.bytes[0], read.bytes[1], read.bytes[2]);
    [
        f64::from(red) / 255.0,
        f64::from(green) / 255.0,
        f64::from(blue) / 255.0,
    ]
}

fn expected_code(kr: f64, kb: f64, rgb: [f64; 3], full_range: bool, bits: u32) -> [f64; 3] {
    let kg = 1.0 - kr - kb;
    let [r, g, b] = rgb;
    let luma = kr * r + kg * g + kb * b;
    let cb = (b - luma) / (2.0 * (1.0 - kb));
    let cr = (r - luma) / (2.0 * (1.0 - kr));
    let scale = f64::from(1u32 << (bits - 8));
    if full_range {
        let max = f64::from((1u32 << bits) - 1);
        let mid = f64::from(1u32 << (bits - 1));
        [luma * max, cb * max + mid, cr * max + mid]
    } else {
        [
            luma * 219.0 * scale + 16.0 * scale,
            cb * 224.0 * scale + 128.0 * scale,
            cr * 224.0 * scale + 128.0 * scale,
        ]
    }
}

fn rec709_limited(bit_depth: u32) -> SunshineColorspace {
    SunshineColorspace {
        colorspace: Colorspace::Rec709,
        full_range: false,
        bit_depth,
    }
}

fn converter_config(
    display_width: i32,
    display_height: i32,
    output_width: u32,
    output_height: u32,
    format: OutputFormat,
    colorspace: SunshineColorspace,
    fp16: Fp16Policy,
) -> ConverterConfig {
    ConverterConfig {
        display_width,
        display_height,
        rotation: Rotation::Unspecified,
        output_width,
        output_height,
        format,
        colorspace,
        fp16,
    }
}

const SDR_POLICY: Fp16Policy = Fp16Policy {
    hdr_display: false,
    gamma_encoded_sdr: false,
};

const TEST_COLORS: [[f64; 3]; 6] = [
    [1.0, 1.0, 1.0],
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.25, 0.5, 0.75],
];

fn quantized(rgb: [f64; 3]) -> [f64; 3] {
    [
        (rgb[0] * 255.0).round() / 255.0,
        (rgb[1] * 255.0).round() / 255.0,
        (rgb[2] * 255.0).round() / 255.0,
    ]
}

const WINDOW_COLOR: [u8; 3] = [255, 0, 255];

fn assert_close(actual: f64, expected: f64, tolerance: f64, what: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{what}: actual {actual} expected {expected} (tolerance {tolerance})"
    );
}

fn nvidia_adapter_drives_an_output() -> bool {
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return false;
    };
    let mut index = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
        let is_nvidia =
            unsafe { adapter.GetDesc1() }.is_ok_and(|desc| desc.VendorId == NVIDIA_VENDOR_ID);
        if is_nvidia && unsafe { adapter.EnumOutputs(0) }.is_ok() {
            return true;
        }
        index += 1;
    }
    false
}

#[test]
fn output_is_selected_on_the_nvidia_adapter() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };

    let adapter = duplicator.adapter_info();
    eprintln!(
        "adapter {} vendor 0x{:X} output {} {}x{} refresh {}/{} hdr {}",
        adapter.description,
        adapter.vendor_id,
        duplicator.output_name(),
        duplicator.info().width,
        duplicator.info().height,
        duplicator.info().refresh_rate.numerator,
        duplicator.info().refresh_rate.denominator,
        duplicator.info().hdr
    );
    if nvidia_adapter_drives_an_output() {
        assert_eq!(
            adapter.vendor_id, NVIDIA_VENDOR_ID,
            "{}",
            adapter.description
        );
    } else {
        eprintln!("no NVIDIA adapter drives an output on this PC, the vendor check is skipped");
    }
    assert!(duplicator.info().width > 0 && duplicator.info().height > 0);
    assert!(duplicator.info().refresh_rate_rounded > 0);
}

#[test]
fn display_names_contains_the_primary_output() {
    let _guard = lock_hardware();
    let names = display_names();
    let Some(duplicator) = try_duplicator() else {
        return;
    };
    assert!(
        names.iter().any(|name| name == duplicator.output_name()),
        "{names:?} does not contain {}",
        duplicator.output_name()
    );
}

#[test]
fn snapshot_returns_a_desktop_frame() {
    let _guard = lock_hardware();
    let Some(mut duplicator) = try_duplicator() else {
        return;
    };
    let _window = TestWindow::show(WINDOW_COLOR, 64);

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut frames = Vec::new();
    while Instant::now() < deadline && frames.len() < 3 {
        match duplicator.snapshot(Duration::from_millis(200), CursorMode::Show) {
            Capture::Frame(frame) => {
                let real = !frame.is_dummy();
                frames.push(frame);
                if real && frames.len() >= 3 {
                    break;
                }
            }
            Capture::Timeout => {}
            other => panic!("unexpected capture status {other:?}"),
        }
    }

    assert!(!frames.is_empty(), "no frame arrived within 5 seconds");
    let real_frames = frames.iter().filter(|frame| !frame.is_dummy()).count();
    eprintln!("grabbed {} frame(s), {real_frames} real", frames.len());
    assert!(
        real_frames >= 1,
        "only dummy frames arrived while the desktop was updating"
    );

    let info = *duplicator.info();
    for frame in &frames {
        assert_eq!(frame.width() as i32, info.width_before_rotation);
        assert_eq!(frame.height() as i32, info.height_before_rotation);
        assert!(!frame.is_blank());
        assert!(frame.texture().is_some());
        if !frame.is_dummy() {
            assert_eq!(frame.format(), duplicator.capture_format());
            assert!(
                crate::duplicator::SUPPORTED_CAPTURE_FORMATS.contains(&frame.format()),
                "unexpected capture format {}",
                frame.format().0
            );
        }
        if let Some(timestamp) = frame.timestamp() {
            assert!(timestamp <= Instant::now());
        }
    }
    assert!(
        frames
            .iter()
            .any(|frame| !frame.is_dummy() && frame.change() == FrameChange::Image)
    );
}

#[test]
fn capture_loop_delivers_the_first_frame_and_paces_idle_time() {
    let _guard = lock_hardware();
    let Some(mut duplicator) = try_duplicator() else {
        return;
    };

    let mut capture_loop = duplicator.capture_loop();
    let rate = capture_loop.frame_rate();
    assert!((rate.to_f64() - 60.0).abs() < 0.1, "adjusted rate {rate:?}");

    let deadline = Instant::now() + Duration::from_secs(4);
    let mut frames = 0;
    let mut timeouts = 0;
    while Instant::now() < deadline && frames < 5 {
        match capture_loop.next(CursorMode::Show) {
            Capture::Frame(_) => frames += 1,
            Capture::Timeout => timeouts += 1,
            other => panic!("unexpected capture status {other:?}"),
        }
    }
    eprintln!("capture loop frames {frames} timeouts {timeouts}");
    assert!(frames >= 1, "the capture loop produced no frame");
}

#[test]
fn dummy_frame_is_blank_and_converts_without_drawing() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };

    let dummy = duplicator
        .dummy_frame()
        .expect("dummy frame creation failed");
    assert!(dummy.is_dummy());
    assert_eq!(
        dummy.width() as i32,
        duplicator.info().width_before_rotation
    );

    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");
    let texture = create_output_texture(&encode_device, OutputFormat::Nv12, 640, 360);
    let config = converter_config(
        duplicator.info().width,
        duplicator.info().height,
        640,
        360,
        OutputFormat::Nv12,
        rec709_limited(8),
        SDR_POLICY,
    );
    let mut converter =
        Converter::new(&encode_device, &texture, config).expect("converter creation failed");
    converter
        .convert(&dummy)
        .expect("converting a dummy frame failed");

    let planes = decode_420(&read_back(&encode_device, &texture), 640, 1);
    assert!(
        planes.y.iter().all(|value| *value == 0),
        "Y plane is cleared to 0"
    );
    assert!(
        planes.uv.iter().all(|value| (127..=128).contains(value)),
        "UV plane is cleared to 0.5"
    );
}

#[test]
#[ignore = "needs an unobstructed top-left corner of the live desktop; run with --ignored"]
fn real_desktop_frame_converts_to_nv12_and_p010() {
    let _guard = lock_hardware();
    let Some(mut duplicator) = try_duplicator() else {
        return;
    };
    let _window = TestWindow::show(WINDOW_COLOR, 64);

    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");
    let info = *duplicator.info();
    let (out_width, out_height) = (1920u32, 1080u32);

    let nv12_texture =
        create_output_texture(&encode_device, OutputFormat::Nv12, out_width, out_height);
    let mut nv12 = Converter::new(
        &encode_device,
        &nv12_texture,
        ConverterConfig::for_display(
            &info,
            out_width,
            out_height,
            OutputFormat::Nv12,
            rec709_limited(8),
            false,
        ),
    )
    .expect("NV12 converter creation failed");

    let p010_texture =
        create_output_texture(&encode_device, OutputFormat::P010, out_width, out_height);
    let mut p010 = Converter::new(
        &encode_device,
        &p010_texture,
        ConverterConfig::for_display(
            &info,
            out_width,
            out_height,
            OutputFormat::P010,
            rec709_limited(10),
            false,
        ),
    )
    .expect("P010 converter creation failed");

    let magenta = quantized([
        f64::from(WINDOW_COLOR[0]) / 255.0,
        f64::from(WINDOW_COLOR[1]) / 255.0,
        f64::from(WINDOW_COLOR[2]) / 255.0,
    ]);
    let expected_8 = expected_code(0.2126, 0.0722, magenta, false, 8);
    let expected_10 = expected_code(0.2126, 0.0722, magenta, false, 10);

    let deadline = Instant::now() + Duration::from_secs(8);
    let mut verified = false;
    let mut real_frames = 0;
    while Instant::now() < deadline && !verified {
        let Capture::Frame(frame) =
            duplicator.snapshot(Duration::from_millis(200), CursorMode::Show)
        else {
            continue;
        };
        if frame.is_dummy() {
            continue;
        }
        real_frames += 1;

        nv12.convert(&frame).expect("NV12 conversion failed");
        p010.convert(&frame).expect("P010 conversion failed");

        let nv12_planes = decode_420(
            &read_back(&encode_device, &nv12_texture),
            out_width as usize,
            1,
        );
        let p010_planes = decode_420(
            &read_back(&encode_device, &p010_texture),
            out_width as usize,
            2,
        );

        let y_min = *nv12_planes.y.iter().min().expect("Y plane is not empty");
        let y_max = *nv12_planes.y.iter().max().expect("Y plane is not empty");
        assert!(
            y_min >= 16 && y_max <= 235,
            "NV12 luma {y_min}..{y_max} outside limited range"
        );
        assert!(
            nv12_planes
                .uv
                .iter()
                .all(|value| (16..=240).contains(value)),
            "NV12 chroma outside limited range"
        );

        let p_min = p010_planes
            .y
            .iter()
            .map(|value| value >> 6)
            .min()
            .expect("Y plane is not empty");
        let p_max = p010_planes
            .y
            .iter()
            .map(|value| value >> 6)
            .max()
            .expect("Y plane is not empty");
        assert!(
            p_min >= 64 && p_max <= 940,
            "P010 luma {p_min}..{p_max} outside limited range"
        );
        assert!(
            p010_planes
                .uv
                .iter()
                .all(|value| (64..=960).contains(&(*value >> 6))),
            "P010 chroma outside limited range"
        );

        let window_seen = (f64::from(nv12_planes.y_at(10, 10)) - expected_8[0]).abs() <= 1.01;
        if window_seen {
            let (u, v) = nv12_planes.uv_at(5, 5);
            assert_close(f64::from(u), expected_8[1], 1.01, "desktop window U (NV12)");
            assert_close(f64::from(v), expected_8[2], 1.01, "desktop window V (NV12)");

            assert_close(
                f64::from(p010_planes.y_at(10, 10) >> 6),
                expected_10[0],
                1.6,
                "desktop window Y (P010)",
            );
            let (u10, v10) = p010_planes.uv_at(5, 5);
            assert_close(
                f64::from(u10 >> 6),
                expected_10[1],
                1.6,
                "desktop window U (P010)",
            );
            assert_close(
                f64::from(v10 >> 6),
                expected_10[2],
                1.6,
                "desktop window V (P010)",
            );
            verified = true;
        }
    }

    eprintln!("real desktop frames converted: {real_frames}");
    assert!(
        verified,
        "the magenta test window never appeared in a converted desktop frame ({real_frames} real frames seen)"
    );
}

#[test]
fn nv12_synthetic_colors_match_the_bt709_limited_matrix() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };
    let capture_device = duplicator.capture_device();
    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");

    for rgb in TEST_COLORS {
        let frame = synthetic_frame(
            capture_device,
            256,
            144,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32, 1.0],
        );
        let texture = create_output_texture(&encode_device, OutputFormat::Nv12, 256, 144);
        let mut converter = Converter::new(
            &encode_device,
            &texture,
            converter_config(
                256,
                144,
                256,
                144,
                OutputFormat::Nv12,
                rec709_limited(8),
                SDR_POLICY,
            ),
        )
        .expect("converter creation failed");
        converter.convert(&frame).expect("conversion failed");

        let planes = decode_420(&read_back(&encode_device, &texture), 256, 1);
        let expected = expected_code(0.2126, 0.0722, stored_rgb(capture_device, &frame), false, 8);
        for (x, y) in [(10usize, 10usize), (128, 72), (245, 135)] {
            assert_close(
                f64::from(planes.y_at(x, y)),
                expected[0],
                1.01,
                &format!("Y of {rgb:?}"),
            );
            let (u, v) = planes.uv_at(x / 2, y / 2);
            assert_close(f64::from(u), expected[1], 1.01, &format!("U of {rgb:?}"));
            assert_close(f64::from(v), expected[2], 1.01, &format!("V of {rgb:?}"));
        }
    }
}

#[test]
fn p010_synthetic_colors_match_the_bt709_limited_matrix() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };
    let capture_device = duplicator.capture_device();
    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");

    for rgb in TEST_COLORS {
        let frame = synthetic_frame(
            capture_device,
            256,
            144,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32, 1.0],
        );
        let texture = create_output_texture(&encode_device, OutputFormat::P010, 256, 144);
        let mut converter = Converter::new(
            &encode_device,
            &texture,
            converter_config(
                256,
                144,
                256,
                144,
                OutputFormat::P010,
                rec709_limited(10),
                SDR_POLICY,
            ),
        )
        .expect("converter creation failed");
        converter.convert(&frame).expect("conversion failed");

        let planes = decode_420(&read_back(&encode_device, &texture), 256, 2);
        let expected = expected_code(
            0.2126,
            0.0722,
            stored_rgb(capture_device, &frame),
            false,
            10,
        );
        let (x, y) = (100usize, 60usize);
        assert_close(
            f64::from(planes.y_at(x, y) >> 6),
            expected[0],
            1.01,
            &format!("10-bit Y of {rgb:?}"),
        );
        let (u, v) = planes.uv_at(x / 2, y / 2);
        assert_close(
            f64::from(u >> 6),
            expected[1],
            1.01,
            &format!("10-bit U of {rgb:?}"),
        );
        assert_close(
            f64::from(v >> 6),
            expected[2],
            1.01,
            &format!("10-bit V of {rgb:?}"),
        );
    }
}

#[test]
fn nv12_full_range_rec601_and_bt2020_use_their_matrices() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };
    let capture_device = duplicator.capture_device();
    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");

    let cases = [
        (Colorspace::Rec601, 0.299, 0.114),
        (Colorspace::Rec709, 0.2126, 0.0722),
        (Colorspace::Bt2020Sdr, 0.2627, 0.0593),
    ];
    let rgb = [0.25f64, 0.5, 0.75];
    for (colorspace, kr, kb) in cases {
        let frame = synthetic_frame(
            capture_device,
            128,
            72,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32, 1.0],
        );
        let texture = create_output_texture(&encode_device, OutputFormat::Nv12, 128, 72);
        let mut converter = Converter::new(
            &encode_device,
            &texture,
            converter_config(
                128,
                72,
                128,
                72,
                OutputFormat::Nv12,
                SunshineColorspace {
                    colorspace,
                    full_range: true,
                    bit_depth: 8,
                },
                SDR_POLICY,
            ),
        )
        .expect("converter creation failed");
        converter.convert(&frame).expect("conversion failed");

        let planes = decode_420(&read_back(&encode_device, &texture), 128, 1);
        let expected = expected_code(kr, kb, stored_rgb(capture_device, &frame), true, 8);
        assert_close(
            f64::from(planes.y_at(60, 30)),
            expected[0],
            1.01,
            &format!("{colorspace:?} Y"),
        );
        let (u, v) = planes.uv_at(30, 15);
        assert_close(
            f64::from(u),
            expected[1],
            1.01,
            &format!("{colorspace:?} U"),
        );
        assert_close(
            f64::from(v),
            expected[2],
            1.01,
            &format!("{colorspace:?} V"),
        );
    }
}

#[test]
fn letterbox_bars_stay_black_and_content_is_centred() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };
    let capture_device = duplicator.capture_device();
    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");

    let frame = synthetic_frame(
        capture_device,
        256,
        144,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        [1.0, 1.0, 1.0, 1.0],
    );
    let texture = create_output_texture(&encode_device, OutputFormat::Nv12, 200, 200);
    let mut converter = Converter::new(
        &encode_device,
        &texture,
        converter_config(
            256,
            144,
            200,
            200,
            OutputFormat::Nv12,
            rec709_limited(8),
            SDR_POLICY,
        ),
    )
    .expect("converter creation failed");
    assert!(converter.layout().downscaling);
    converter.convert(&frame).expect("conversion failed");

    let planes = decode_420(&read_back(&encode_device, &texture), 200, 1);
    let content_top = converter.layout().y_or_yuv[0].y;
    let content_height = converter.layout().y_or_yuv[0].height;
    assert_close(f64::from(content_top), 43.75, 0.01, "content top");
    assert_close(f64::from(content_height), 112.5, 0.01, "content height");

    assert_eq!(planes.y_at(100, 5), 0, "top bar luma is the cleared value");
    assert_eq!(
        planes.y_at(100, 195),
        0,
        "bottom bar luma is the cleared value"
    );
    let (bar_u, bar_v) = planes.uv_at(50, 2);
    assert_close(f64::from(bar_u), 128.0, 1.01, "top bar U");
    assert_close(f64::from(bar_v), 128.0, 1.01, "top bar V");
    assert_eq!(planes.y_at(100, 100), 235, "content is white");
    let (content_u, content_v) = planes.uv_at(50, 50);
    assert_close(f64::from(content_u), 128.0, 1.01, "white U");
    assert_close(f64::from(content_v), 128.0, 1.01, "white V");
}

#[test]
fn downscaling_path_keeps_flat_colors() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };
    let capture_device = duplicator.capture_device();
    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");

    let rgb = [0.25f64, 0.5, 0.75];
    let frame = synthetic_frame(
        capture_device,
        512,
        288,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        [rgb[0] as f32, rgb[1] as f32, rgb[2] as f32, 1.0],
    );
    let texture = create_output_texture(&encode_device, OutputFormat::Nv12, 256, 144);
    let mut converter = Converter::new(
        &encode_device,
        &texture,
        converter_config(
            512,
            288,
            256,
            144,
            OutputFormat::Nv12,
            rec709_limited(8),
            SDR_POLICY,
        ),
    )
    .expect("converter creation failed");
    assert!(converter.layout().downscaling);
    converter.convert(&frame).expect("conversion failed");

    let planes = decode_420(&read_back(&encode_device, &texture), 256, 1);
    let expected = expected_code(0.2126, 0.0722, stored_rgb(capture_device, &frame), false, 8);
    assert_close(
        f64::from(planes.y_at(120, 70)),
        expected[0],
        1.01,
        "downscaled Y",
    );
    let (u, v) = planes.uv_at(60, 35);
    assert_close(f64::from(u), expected[1], 1.01, "downscaled U");
    assert_close(f64::from(v), expected[2], 1.01, "downscaled V");
}

#[test]
fn fp16_linear_capture_gets_the_srgb_curve_in_sdr() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };
    let capture_device = duplicator.capture_device();
    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");

    let linear = 0.5f64;
    let frame = synthetic_frame(
        capture_device,
        128,
        72,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        [linear as f32, linear as f32, linear as f32, 1.0],
    );
    let texture = create_output_texture(&encode_device, OutputFormat::Nv12, 128, 72);
    let mut converter = Converter::new(
        &encode_device,
        &texture,
        converter_config(
            128,
            72,
            128,
            72,
            OutputFormat::Nv12,
            rec709_limited(8),
            SDR_POLICY,
        ),
    )
    .expect("converter creation failed");
    converter.convert(&frame).expect("conversion failed");

    let planes = decode_420(&read_back(&encode_device, &texture), 128, 1);
    let encoded = if linear < 0.0031308 {
        12.92 * linear
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    let expected_luma = 16.0 + 219.0 * encoded;
    assert_close(
        f64::from(planes.y_at(60, 30)),
        expected_luma,
        1.6,
        "sRGB encoded luma",
    );
    let (u, v) = planes.uv_at(30, 15);
    assert_close(f64::from(u), 128.0, 1.01, "neutral U");
    assert_close(f64::from(v), 128.0, 1.01, "neutral V");
}

#[test]
fn fp16_hdr_white_is_encoded_with_the_pq_curve_in_p010() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };
    let capture_device = duplicator.capture_device();
    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");

    let scrgb = 1.0f64;
    let frame = synthetic_frame(
        capture_device,
        128,
        72,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        [scrgb as f32, scrgb as f32, scrgb as f32, 1.0],
    );
    let texture = create_output_texture(&encode_device, OutputFormat::P010, 128, 72);
    let mut converter = Converter::new(
        &encode_device,
        &texture,
        converter_config(
            128,
            72,
            128,
            72,
            OutputFormat::P010,
            SunshineColorspace {
                colorspace: Colorspace::Bt2020,
                full_range: false,
                bit_depth: 10,
            },
            Fp16Policy {
                hdr_display: true,
                gamma_encoded_sdr: false,
            },
        ),
    )
    .expect("converter creation failed");
    converter.convert(&frame).expect("conversion failed");

    let planes = decode_420(&read_back(&encode_device, &texture), 128, 2);

    let nits = scrgb * 80.0;
    let m1 = 2610.0 / 4096.0 / 4.0;
    let m2 = 2523.0 / 4096.0 * 128.0;
    let c1 = 3424.0 / 4096.0;
    let c2 = 2413.0 / 4096.0 * 32.0;
    let c3 = 2392.0 / 4096.0 * 32.0;
    let lp = (nits / 10000.0f64).powf(m1);
    let pq = ((c1 + c2 * lp) / (1.0 + c3 * lp)).powf(m2);
    let expected_luma = 64.0 + 876.0 * pq;

    assert_close(
        f64::from(planes.y_at(60, 30) >> 6),
        expected_luma,
        2.0,
        "PQ encoded 10-bit luma of 80 nits",
    );
    let (u, v) = planes.uv_at(30, 15);
    assert_close(f64::from(u >> 6), 512.0, 1.5, "neutral 10-bit U");
    assert_close(f64::from(v >> 6), 512.0, 1.5, "neutral 10-bit V");
}

#[test]
fn packed_and_planar_444_formats_encode_white_correctly() {
    let _guard = lock_hardware();
    let Some(duplicator) = try_duplicator() else {
        return;
    };
    let capture_device = duplicator.capture_device();
    let encode_device = duplicator
        .create_encode_device()
        .expect("encode device creation failed");

    let frame = synthetic_frame(
        capture_device,
        64,
        32,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        [1.0, 1.0, 1.0, 1.0],
    );

    let Some(ayuv_texture) = try_create_output_texture(&encode_device, OutputFormat::Ayuv, 64, 32)
    else {
        eprintln!(
            "{} cannot render to AYUV, 4:4:4 output is only used with NVENC; skipping",
            encode_device.adapter().description
        );
        return;
    };
    let mut ayuv = Converter::new(
        &encode_device,
        &ayuv_texture,
        converter_config(
            64,
            32,
            64,
            32,
            OutputFormat::Ayuv,
            rec709_limited(8),
            SDR_POLICY,
        ),
    )
    .expect("AYUV converter creation failed");
    ayuv.convert(&frame).expect("AYUV conversion failed");
    let read = read_back(&encode_device, &ayuv_texture);
    let offset = 10 * read.row_pitch + 20 * 4;
    assert_eq!(
        &read.bytes[offset..offset + 4],
        &[128, 128, 235, 0],
        "AYUV bytes are V U Y A"
    );

    match try_create_output_texture(&encode_device, OutputFormat::Y410, 64, 32) {
        Some(y410_texture) => {
            let mut y410 = Converter::new(
                &encode_device,
                &y410_texture,
                converter_config(
                    64,
                    32,
                    64,
                    32,
                    OutputFormat::Y410,
                    rec709_limited(10),
                    SDR_POLICY,
                ),
            )
            .expect("Y410 converter creation failed");
            y410.convert(&frame).expect("Y410 conversion failed");
            let read = read_back(&encode_device, &y410_texture);
            let offset = 10 * read.row_pitch + 20 * 4;
            let word = u32::from_le_bytes([
                read.bytes[offset],
                read.bytes[offset + 1],
                read.bytes[offset + 2],
                read.bytes[offset + 3],
            ]);
            assert_eq!(word & 0x3FF, 512, "Y410 U");
            assert_eq!((word >> 10) & 0x3FF, 940, "Y410 Y");
            assert_eq!((word >> 20) & 0x3FF, 512, "Y410 V");
        }
        None => eprintln!("Y410 render target textures are not supported by this adapter"),
    }

    let planar_texture =
        create_output_texture(&encode_device, OutputFormat::Yuv444Planar16, 64, 32);
    let mut planar = Converter::new(
        &encode_device,
        &planar_texture,
        converter_config(
            64,
            32,
            64,
            32,
            OutputFormat::Yuv444Planar16,
            rec709_limited(10),
            SDR_POLICY,
        ),
    )
    .expect("planar converter creation failed");
    planar.convert(&frame).expect("planar conversion failed");
    let read = read_back(&encode_device, &planar_texture);
    let sample = |plane: usize, x: usize, y: usize| -> u16 {
        let offset = (plane * 32 + y) * read.row_pitch + x * 2;
        u16::from_le_bytes([read.bytes[offset], read.bytes[offset + 1]])
    };
    assert_eq!(sample(0, 20, 10) >> 6, 940, "planar Y");
    assert_eq!(sample(1, 20, 10) >> 6, 512, "planar U");
    assert_eq!(sample(2, 20, 10) >> 6, 512, "planar V");
}
