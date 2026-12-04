use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tracing::{error, info};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11BlendState, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8X8_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_UNKNOWN,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_OUTDUPL_POINTER_SHAPE_INFO, IDXGIKeyedMutex, IDXGIResource,
};
use windows::core::Interface;

use crate::capture_status::{Capture, CursorMode, Stop};
use crate::config::CaptureConfig;
use crate::cursor_layer::CursorLayer;
use crate::cursor_shape::{
    PointerShape, ShapeType, make_cursor_alpha_image, make_cursor_xor_image,
};
use crate::d3d_helpers::{
    BlendMode, create_blend_state, create_constant_buffer, create_linear_sampler, hresult_code,
    pack_f32_buffer, pack_i32_buffer,
};
use crate::device::{AdapterInfo, DeviceRole, GpuDevice};
use crate::display_target::DisplayTarget;
use crate::dxgi_names::dxgi_format_to_string;
use crate::error::{CaptureError, Result};
use crate::frame::{Frame, FrameChange, SharedImage};
use crate::framerate::Rational;
use crate::gpu_priority::raise_gpu_scheduling_priority;
use crate::hdr::{HdrMetadata, log_output_colorspace, output_hdr_metadata, output_is_hdr};
use crate::image_pool::{CAPTURE_BUFFER_SIZE, ImagePool, TRIM_TIMEOUT};
use crate::output_duplication::{OutputDuplication, ReleaseStatus};
use crate::process_state::init_process_once;
use crate::qpc::instant_from_qpc;
use crate::rotation::Rotation;
use crate::shaders::{ShaderId, shared_shaders};
use crate::timer::HighPrecisionTimer;

pub const SUPPORTED_CAPTURE_FORMATS: [DXGI_FORMAT; 4] = [
    DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_B8G8R8X8_UNORM,
    DXGI_FORMAT_R8G8B8A8_UNORM,
];

const CURSOR_WHITE_MULTIPLIER: f32 = 300.0 / 80.0;
const OLD_SURFACE_LIFETIME: Duration = Duration::from_secs(10);
const POOL_RETRY_DELAY: Duration = Duration::from_millis(1);
const FULL_BLEND_SAMPLE_MASK: u32 = 0xFFFF_FFFF;
const INVERT_BLEND_SAMPLE_MASK: u32 = 0x00FF_FFFF;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DisplayInfo {
    pub width: i32,
    pub height: i32,
    pub width_before_rotation: i32,
    pub height_before_rotation: i32,
    pub rotation: Rotation,
    pub offset_x: i32,
    pub offset_y: i32,
    pub env_width: i32,
    pub env_height: i32,
    pub refresh_rate: Rational,
    pub refresh_rate_rounded: u32,
    pub hdr: bool,
}

#[derive(Clone, Debug)]
pub struct InterruptHandle {
    flag: Arc<AtomicBool>,
}

impl InterruptHandle {
    pub fn interrupt(&self) {
        self.flag.store(true, Ordering::SeqCst);
    }

    pub fn clear(&self) {
        self.flag.store(false, Ordering::SeqCst);
    }

    pub fn is_interrupted(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }
}

enum LastFrame {
    None,
    Surface(ID3D11Texture2D),
    Image(Arc<SharedImage>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LastFrameAction {
    Nothing,
    ReplaceSurfaceWithImage,
    ReplaceImageWithSurface,
    CopySourceToImage,
    CopySourceToSurface,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutFrameAction {
    ForwardLastImage,
    CopyLastSurfaceAndBlendCursor,
    DummyFallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LastFrameKind {
    None,
    Surface,
    Image,
}

fn plan_frame_actions(
    capture_format_known: bool,
    has_new_source: bool,
    last_frame: LastFrameKind,
    blend_cursor: bool,
) -> (LastFrameAction, OutFrameAction) {
    if !capture_format_known {
        return (LastFrameAction::Nothing, OutFrameAction::DummyFallback);
    }

    if has_new_source {
        return if blend_cursor {
            (
                LastFrameAction::CopySourceToSurface,
                OutFrameAction::CopyLastSurfaceAndBlendCursor,
            )
        } else {
            (
                LastFrameAction::CopySourceToImage,
                OutFrameAction::ForwardLastImage,
            )
        };
    }

    if last_frame == LastFrameKind::None {
        return (LastFrameAction::Nothing, OutFrameAction::DummyFallback);
    }

    if blend_cursor {
        let last_action = if last_frame == LastFrameKind::Image {
            LastFrameAction::ReplaceImageWithSurface
        } else {
            LastFrameAction::Nothing
        };
        (last_action, OutFrameAction::CopyLastSurfaceAndBlendCursor)
    } else {
        let last_action = if last_frame == LastFrameKind::Surface {
            LastFrameAction::ReplaceSurfaceWithImage
        } else {
            LastFrameAction::Nothing
        };
        (last_action, OutFrameAction::ForwardLastImage)
    }
}

struct ImageLock {
    image: Arc<SharedImage>,
    texture: ID3D11Texture2D,
    render_target: ID3D11RenderTargetView,
    mutex: IDXGIKeyedMutex,
}

impl Drop for ImageLock {
    fn drop(&mut self) {
        let _ = unsafe { self.mutex.ReleaseSync(0) };
    }
}

struct ProcessedPointer {
    frame_timestamp: Option<Instant>,
    frame_update: bool,
    source: Option<ID3D11Texture2D>,
    blend_cursor: bool,
}

pub struct Duplicator {
    target: DisplayTarget,
    device: GpuDevice,
    info: DisplayInfo,
    capture_format: DXGI_FORMAT,
    dup: OutputDuplication,
    cursor_vs: ID3D11VertexShader,
    cursor_ps: ID3D11PixelShader,
    blend_alpha: ID3D11BlendState,
    blend_invert: ID3D11BlendState,
    blend_disable: ID3D11BlendState,
    cursor_alpha: CursorLayer,
    cursor_xor: CursorLayer,
    old_surface: Option<(ID3D11Texture2D, Instant)>,
    last_frame: LastFrame,
    pool: ImagePool<SharedImage>,
    next_image_id: AtomicU32,
    interrupt: Arc<AtomicBool>,
    pending_stop: Option<Stop>,
    pub(crate) timer: HighPrecisionTimer,
    pub(crate) client_frame_rate: u32,
    pub(crate) client_frame_rate_strict: Option<Rational>,
    config: CaptureConfig,
}

impl Duplicator {
    pub fn new(config: &CaptureConfig) -> Result<Duplicator> {
        init_process_once();

        let shaders = shared_shaders()?;

        let target = DisplayTarget::select(&config.adapter_name, &config.output_name)?;
        let device =
            GpuDevice::from_duplication_test(&target.adapter, target.tested_device.clone())?;

        device.log_adapter();
        info!(
            "\nCapture size       : {}x{}\nOffset             : {}x{}\nVirtual Desktop    : {}x{}",
            target.width,
            target.height,
            target.offset_x,
            target.offset_y,
            target.env_width,
            target.env_height
        );

        raise_gpu_scheduling_priority(
            device.adapter().luid(),
            device.adapter().vendor_id,
            config.nv_realtime_hags,
        );

        let client_frame_rate_strict = if config.framerate_x100 > 0 {
            Some(crate::framerate::framerate_x100_to_rational(
                config.framerate_x100,
            ))
        } else {
            None
        };

        log_output_colorspace(&target.output);

        let timer = HighPrecisionTimer::new();
        if !timer.is_valid() {
            error!("Uninitialized high precision timer");
            return Err(CaptureError::Invalid(
                "high precision timer is unavailable".into(),
            ));
        }

        let dup =
            OutputDuplication::new(&target.output, device.device(), &SUPPORTED_CAPTURE_FORMATS)?;

        let dup_desc = dup.desc();
        OutputDuplication::log_desc(&dup_desc);

        let refresh_rate = Rational::new(
            dup_desc.ModeDesc.RefreshRate.Numerator,
            dup_desc.ModeDesc.RefreshRate.Denominator,
        );
        let refresh_rate_decimal = if refresh_rate.denominator == 0 {
            0.0
        } else {
            refresh_rate.to_f64()
        };
        info!("Display refresh rate [{refresh_rate_decimal}Hz]");
        match client_frame_rate_strict {
            Some(strict) => info!(
                "Requested frame rate [{}/{} exactly {} fps]",
                strict.numerator,
                strict.denominator,
                strict.to_f64()
            ),
            None => info!("Requested frame rate [{}fps]", config.framerate),
        }
        let refresh_rate_rounded = refresh_rate_decimal.round() as u32;

        let hdr = output_is_hdr(&target.output);

        let info = DisplayInfo {
            width: target.width,
            height: target.height,
            width_before_rotation: target.width_before_rotation,
            height_before_rotation: target.height_before_rotation,
            rotation: target.rotation,
            offset_x: target.offset_x,
            offset_y: target.offset_y,
            env_width: target.env_width,
            env_height: target.env_height,
            refresh_rate,
            refresh_rate_rounded,
            hdr,
        };

        let gpu = device.device();
        let context = device.context();

        let sampler_linear = create_linear_sampler(gpu)?;
        let cursor_vs = shaders.create_vertex_shader(gpu, ShaderId::CursorVs)?;

        let rotation_buffer =
            create_constant_buffer(gpu, &pack_i32_buffer(info.rotation.texture_steps()))?;
        unsafe { context.VSSetConstantBuffers(2, Some(&[Some(rotation_buffer)])) };

        let cursor_ps = if config.hdr_requested && hdr {
            let shader = shaders.create_pixel_shader(gpu, ShaderId::CursorPsNormalizeWhite)?;
            let white_multiplier =
                create_constant_buffer(gpu, &pack_f32_buffer(CURSOR_WHITE_MULTIPLIER))?;
            unsafe { context.PSSetConstantBuffers(1, Some(&[Some(white_multiplier)])) };
            shader
        } else {
            shaders.create_pixel_shader(gpu, ShaderId::CursorPs)?
        };

        let blend_alpha = create_blend_state(gpu, BlendMode::Alpha)?;
        let blend_invert = create_blend_state(gpu, BlendMode::Invert)?;
        let blend_disable = create_blend_state(gpu, BlendMode::Disabled)?;

        unsafe {
            context.OMSetBlendState(&blend_disable, None, FULL_BLEND_SAMPLE_MASK);
            context.PSSetSamplers(0, Some(&[Some(sampler_linear)]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }

        Ok(Duplicator {
            target,
            device,
            info,
            capture_format: DXGI_FORMAT_UNKNOWN,
            dup,
            cursor_vs,
            cursor_ps,
            blend_alpha,
            blend_invert,
            blend_disable,
            cursor_alpha: CursorLayer::default(),
            cursor_xor: CursorLayer::default(),
            old_surface: None,
            last_frame: LastFrame::None,
            pool: ImagePool::new(CAPTURE_BUFFER_SIZE, TRIM_TIMEOUT),
            next_image_id: AtomicU32::new(0),
            interrupt: Arc::new(AtomicBool::new(false)),
            pending_stop: None,
            timer,
            client_frame_rate: config.framerate,
            client_frame_rate_strict,
            config: config.clone(),
        })
    }

    pub fn info(&self) -> &DisplayInfo {
        &self.info
    }

    pub fn config(&self) -> &CaptureConfig {
        &self.config
    }

    pub fn capture_device(&self) -> &GpuDevice {
        &self.device
    }

    pub fn adapter_info(&self) -> &AdapterInfo {
        self.device.adapter()
    }

    pub fn output_name(&self) -> &str {
        &self.target.device_name
    }

    pub fn capture_format(&self) -> DXGI_FORMAT {
        self.capture_format
    }

    pub fn create_encode_device(&self) -> Result<GpuDevice> {
        GpuDevice::new(&self.target.adapter, DeviceRole::Encode)
    }

    pub fn is_hdr(&self) -> bool {
        output_is_hdr(&self.target.output)
    }

    pub fn hdr_metadata(&self) -> Option<HdrMetadata> {
        output_hdr_metadata(&self.target.output)
    }

    pub fn is_current(&self) -> bool {
        self.target.is_current()
    }

    pub fn interrupt_handle(&self) -> InterruptHandle {
        InterruptHandle {
            flag: self.interrupt.clone(),
        }
    }

    pub fn dummy_frame(&self) -> Result<Frame> {
        let image = Arc::new(self.alloc_image());
        image.complete(self.device.device(), self.capture_format, true)?;
        Ok(Frame::new(image, None, FrameChange::Image))
    }

    fn alloc_image(&self) -> SharedImage {
        SharedImage::new(
            self.next_image_id.fetch_add(1, Ordering::SeqCst),
            self.target.width_before_rotation as u32,
            self.target.height_before_rotation as u32,
        )
    }

    pub fn snapshot(&mut self, timeout: Duration, cursor: CursorMode) -> Capture {
        self.snapshot_step(timeout, cursor).into()
    }

    pub(crate) fn snapshot_step(
        &mut self,
        timeout: Duration,
        cursor: CursorMode,
    ) -> std::result::Result<Frame, Stop> {
        if let Some(stop) = self.pending_stop.take() {
            return Err(stop);
        }

        let acquired = self.dup.next_frame(timeout).map_err(Stop::from)?;
        let outcome = self.process_acquired(&acquired.info, acquired.resource.as_ref(), cursor);
        drop(acquired);

        match self.dup.release_frame() {
            ReleaseStatus::Ok => outcome,
            ReleaseStatus::Reinit => match outcome {
                Ok(frame) => {
                    self.pending_stop = Some(Stop::Reinit);
                    Ok(frame)
                }
                Err(stop) => Err(stop),
            },
            ReleaseStatus::Error(release_error) => match outcome {
                Ok(frame) => {
                    self.pending_stop = Some(Stop::Error(release_error));
                    Ok(frame)
                }
                Err(stop) => Err(stop),
            },
        }
    }

    fn process_acquired(
        &mut self,
        frame_info: &windows::Win32::Graphics::Dxgi::DXGI_OUTDUPL_FRAME_INFO,
        resource: Option<&IDXGIResource>,
        cursor: CursorMode,
    ) -> std::result::Result<Frame, Stop> {
        let pointer = self.process_pointer(frame_info, resource, cursor)?;

        let last_kind = match self.last_frame {
            LastFrame::None => LastFrameKind::None,
            LastFrame::Surface(_) => LastFrameKind::Surface,
            LastFrame::Image(_) => LastFrameKind::Image,
        };
        let (last_action, out_action) = plan_frame_actions(
            self.capture_format != DXGI_FORMAT_UNKNOWN,
            pointer.source.is_some(),
            last_kind,
            pointer.blend_cursor,
        );

        self.run_last_frame_action(last_action, pointer.source.as_ref())?;
        let image = self.run_out_frame_action(out_action, pointer.blend_cursor)?;

        if let Some((_, timestamp)) = &self.old_surface
            && *timestamp + OLD_SURFACE_LIFETIME < Instant::now()
        {
            self.old_surface = None;
        }

        let change = if pointer.frame_update {
            FrameChange::Image
        } else {
            FrameChange::CursorOnly
        };
        Ok(Frame::new(image, pointer.frame_timestamp, change))
    }

    fn process_pointer(
        &mut self,
        frame_info: &windows::Win32::Graphics::Dxgi::DXGI_OUTDUPL_FRAME_INFO,
        resource: Option<&IDXGIResource>,
        cursor: CursorMode,
    ) -> std::result::Result<ProcessedPointer, Stop> {
        let mouse_update_flag =
            frame_info.LastMouseUpdateTime != 0 || frame_info.PointerShapeBufferSize > 0;
        let frame_update_flag = frame_info.LastPresentTime != 0;
        if !(mouse_update_flag || frame_update_flag) {
            return Err(Stop::Timeout);
        }

        let qpc_displayed = frame_info
            .LastPresentTime
            .max(frame_info.LastMouseUpdateTime);
        let frame_timestamp = if qpc_displayed != 0 {
            Some(instant_from_qpc(qpc_displayed))
        } else {
            None
        };

        if frame_info.PointerShapeBufferSize > 0 {
            self.update_pointer_shape(frame_info.PointerShapeBufferSize)?;
        }

        if frame_info.LastMouseUpdateTime != 0 {
            let position = &frame_info.PointerPosition;
            let visible = position.Visible.as_bool();
            for layer in [&mut self.cursor_alpha, &mut self.cursor_xor] {
                layer.geometry.set_position(
                    position.Position.x,
                    position.Position.y,
                    self.target.width,
                    self.target.height,
                    self.target.rotation,
                    visible,
                );
            }
        }

        let blend_cursor = (self.cursor_alpha.geometry.visible || self.cursor_xor.geometry.visible)
            && cursor == CursorMode::Show;

        let mut source: Option<ID3D11Texture2D> = None;
        if frame_update_flag {
            let texture: ID3D11Texture2D = resource
                .ok_or_else(|| {
                    Stop::Error(CaptureError::Invalid(
                        "AcquireNextFrame returned no desktop resource".into(),
                    ))
                })?
                .cast()
                .map_err(|source| {
                    error!("Couldn't query interface [0x{:08X}]", hresult_code(&source));
                    Stop::Error(CaptureError::Windows {
                        context: "IDXGIResource::cast<ID3D11Texture2D>",
                        source,
                    })
                })?;

            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { texture.GetDesc(&mut desc) };

            if desc.Width as i32 != self.target.width_before_rotation
                || desc.Height as i32 != self.target.height_before_rotation
            {
                info!(
                    "Capture size changed [{}x{} -> {}x{}]",
                    self.target.width, self.target.height, desc.Width, desc.Height
                );
                return Err(Stop::Reinit);
            }

            if self.capture_format == DXGI_FORMAT_UNKNOWN {
                self.capture_format = desc.Format;
                info!(
                    "Capture format [{}]",
                    dxgi_format_to_string(self.capture_format)
                );
            }

            if self.capture_format != desc.Format {
                info!(
                    "Capture format changed [{} -> {}]",
                    dxgi_format_to_string(self.capture_format),
                    dxgi_format_to_string(desc.Format)
                );
                return Err(Stop::Reinit);
            }

            source = Some(texture);
        }

        Ok(ProcessedPointer {
            frame_timestamp,
            frame_update: frame_update_flag,
            source,
            blend_cursor,
        })
    }

    fn update_pointer_shape(&mut self, buffer_size: u32) -> std::result::Result<(), Stop> {
        let mut shape_info = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
        let mut buffer = vec![0u8; buffer_size as usize];
        let mut required = 0u32;

        unsafe {
            self.dup.raw().GetFramePointerShape(
                buffer_size,
                buffer.as_mut_ptr().cast(),
                &mut required,
                &mut shape_info,
            )
        }
        .map_err(|source| {
            error!(
                "Failed to get new pointer shape [0x{:08X}]",
                hresult_code(&source)
            );
            Stop::Error(CaptureError::Windows {
                context: "GetFramePointerShape",
                source,
            })
        })?;

        let shape = PointerShape {
            shape_type: ShapeType::from_dxgi(shape_info.Type),
            width: shape_info.Width,
            height: shape_info.Height,
            pitch: shape_info.Pitch,
        };

        let alpha_image = make_cursor_alpha_image(&buffer, shape);
        let xor_image = make_cursor_xor_image(&buffer, shape);

        let gpu = self.device.device();
        self.cursor_alpha.set_texture(gpu, &alpha_image, &shape)?;
        self.cursor_xor.set_texture(gpu, &xor_image, &shape)?;
        Ok(())
    }

    fn pull_free_image(&mut self) -> std::result::Result<Arc<SharedImage>, Stop> {
        let width = self.target.width_before_rotation as u32;
        let height = self.target.height_before_rotation as u32;
        let next_image_id = &self.next_image_id;
        let interrupt = &self.interrupt;

        self.pool
            .pull_free(
                || {
                    Arc::new(SharedImage::new(
                        next_image_id.fetch_add(1, Ordering::SeqCst),
                        width,
                        height,
                    ))
                },
                || !interrupt.load(Ordering::SeqCst),
                || thread::sleep(POOL_RETRY_DELAY),
            )
            .ok_or(Stop::Interrupted)
    }

    fn lock_image(
        &self,
        image: &Arc<SharedImage>,
        dummy: bool,
    ) -> std::result::Result<ImageLock, Stop> {
        image.complete(self.device.device(), self.capture_format, dummy)?;

        let (texture, render_target, mutex) = {
            let state = image.lock_state();
            let resources = state.resources.as_ref().ok_or_else(|| {
                Stop::Error(CaptureError::Invalid("image has no resources".into()))
            })?;
            (
                resources.texture.clone(),
                resources.render_target.clone(),
                resources.keyed_mutex.clone(),
            )
        };

        unsafe { mutex.AcquireSync(0, u32::MAX) }.map_err(|source| {
            error!(
                "Failed to acquire texture mutex [0x{:08X}]",
                hresult_code(&source)
            );
            error!("Failed to lock capture texture");
            Stop::Error(CaptureError::Windows {
                context: "IDXGIKeyedMutex::AcquireSync",
                source,
            })
        })?;

        image.lock_state().blank = false;

        Ok(ImageLock {
            image: image.clone(),
            texture,
            render_target,
            mutex,
        })
    }

    fn create_surface(&mut self) -> std::result::Result<ID3D11Texture2D, Stop> {
        if let Some((surface, _)) = self.old_surface.take() {
            return Ok(surface);
        }

        let desc = D3D11_TEXTURE2D_DESC {
            Width: self.target.width_before_rotation as u32,
            Height: self.target.height_before_rotation as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: self.capture_format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: 0,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };

        let mut surface: Option<ID3D11Texture2D> = None;
        unsafe {
            self.device
                .device()
                .CreateTexture2D(&desc, None, Some(&mut surface))
        }
        .map_err(|source| {
            error!(
                "Failed to create frame copy texture [0x{:08X}]",
                hresult_code(&source)
            );
            Stop::Error(CaptureError::Windows {
                context: "CreateTexture2D(frame copy)",
                source,
            })
        })?;
        surface.ok_or_else(|| {
            Stop::Error(CaptureError::Invalid(
                "CreateTexture2D returned null".into(),
            ))
        })
    }

    fn run_last_frame_action(
        &mut self,
        action: LastFrameAction,
        source: Option<&ID3D11Texture2D>,
    ) -> std::result::Result<(), Stop> {
        let logical_error = || {
            Stop::Error(CaptureError::Invalid(
                "logical error in last frame handling".into(),
            ))
        };

        match action {
            LastFrameAction::Nothing => Ok(()),

            LastFrameAction::ReplaceSurfaceWithImage => {
                let LastFrame::Surface(surface) = &self.last_frame else {
                    return Err(logical_error());
                };
                let surface = surface.clone();

                let image = self.pull_free_image()?;
                let lock = self.lock_image(&image, false)?;
                unsafe { self.device.context().CopyResource(&lock.texture, &surface) };
                drop(lock);

                self.old_surface = Some((surface, Instant::now()));
                self.last_frame = LastFrame::Image(image);
                Ok(())
            }

            LastFrameAction::ReplaceImageWithSurface => {
                let LastFrame::Image(image) = &self.last_frame else {
                    return Err(logical_error());
                };
                let image = image.clone();

                let lock = self.lock_image(&image, false)?;
                self.last_frame = LastFrame::None;
                let surface = self.create_surface()?;
                unsafe { self.device.context().CopyResource(&surface, &lock.texture) };
                drop(lock);

                self.last_frame = LastFrame::Surface(surface);
                Ok(())
            }

            LastFrameAction::CopySourceToImage => {
                let source = source.ok_or_else(logical_error)?;
                self.last_frame = LastFrame::None;

                let image = self.pull_free_image()?;
                let lock = self.lock_image(&image, false)?;
                unsafe { self.device.context().CopyResource(&lock.texture, source) };
                drop(lock);

                self.last_frame = LastFrame::Image(image);
                Ok(())
            }

            LastFrameAction::CopySourceToSurface => {
                let source = source.ok_or_else(logical_error)?;
                if !matches!(self.last_frame, LastFrame::Surface(_)) {
                    self.last_frame = LastFrame::None;
                    let surface = self.create_surface()?;
                    self.last_frame = LastFrame::Surface(surface);
                }
                let LastFrame::Surface(surface) = &self.last_frame else {
                    return Err(logical_error());
                };
                unsafe { self.device.context().CopyResource(surface, source) };
                Ok(())
            }
        }
    }

    fn run_out_frame_action(
        &mut self,
        action: OutFrameAction,
        blend_cursor: bool,
    ) -> std::result::Result<Arc<SharedImage>, Stop> {
        let logical_error = || {
            Stop::Error(CaptureError::Invalid(
                "logical error in output frame handling".into(),
            ))
        };

        match action {
            OutFrameAction::ForwardLastImage => match &self.last_frame {
                LastFrame::Image(image) => Ok(image.clone()),
                _ => Err(logical_error()),
            },

            OutFrameAction::CopyLastSurfaceAndBlendCursor => {
                let LastFrame::Surface(surface) = &self.last_frame else {
                    return Err(logical_error());
                };
                let surface = surface.clone();
                if !blend_cursor {
                    return Err(logical_error());
                }

                let image = self.pull_free_image()?;
                let lock = self.lock_image(&image, false)?;
                unsafe { self.device.context().CopyResource(&lock.texture, &surface) };
                self.blend_cursor(&lock.render_target);
                drop(lock);
                Ok(image)
            }

            OutFrameAction::DummyFallback => {
                let image = self.pull_free_image()?;

                let reclear_dummy = {
                    let state = image.lock_state();
                    !state.blank && state.resources.is_some()
                };

                let lock = self.lock_image(&image, true)?;

                if reclear_dummy {
                    let rgb_black = [0.0f32; 4];
                    unsafe {
                        self.device
                            .context()
                            .ClearRenderTargetView(&lock.render_target, &rgb_black)
                    };
                }

                if blend_cursor {
                    self.blend_cursor(&lock.render_target);
                }

                let image = lock.image.clone();
                drop(lock);
                Ok(image)
            }
        }
    }

    fn blend_cursor(&self, render_target: &ID3D11RenderTargetView) {
        let context = self.device.context();
        unsafe {
            context.VSSetShader(&self.cursor_vs, None);
            context.PSSetShader(&self.cursor_ps, None);
            context.OMSetRenderTargets(Some(&[Some(render_target.clone())]), None);

            if self.cursor_alpha.texture.is_some() {
                context.OMSetBlendState(&self.blend_alpha, None, FULL_BLEND_SAMPLE_MASK);
                context.PSSetShaderResources(
                    0,
                    Some(std::slice::from_ref(&self.cursor_alpha.input_res)),
                );
                context.RSSetViewports(Some(&[self.cursor_alpha.geometry.viewport().into()]));
                context.Draw(3, 0);
            }

            if self.cursor_xor.texture.is_some() {
                context.OMSetBlendState(&self.blend_invert, None, INVERT_BLEND_SAMPLE_MASK);
                context.PSSetShaderResources(
                    0,
                    Some(std::slice::from_ref(&self.cursor_xor.input_res)),
                );
                context.RSSetViewports(Some(&[self.cursor_xor.geometry.viewport().into()]));
                context.Draw(3, 0);
            }

            context.OMSetBlendState(&self.blend_disable, None, FULL_BLEND_SAMPLE_MASK);

            context.OMSetRenderTargets(Some(&[None]), None);
            context.RSSetViewports(None);
            context.PSSetShaderResources(0, Some(&[None]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send<T: Send>() {}

    #[test]
    fn duplicator_and_frames_can_move_between_threads() {
        assert_send::<Duplicator>();
        assert_send::<Frame>();
        assert_send::<DisplayInfo>();
        assert_send::<InterruptHandle>();
        assert_send::<Capture>();
    }

    #[test]
    fn unknown_capture_format_always_falls_back_to_a_dummy_image() {
        for has_source in [false, true] {
            for blend in [false, true] {
                assert_eq!(
                    plan_frame_actions(false, has_source, LastFrameKind::Image, blend),
                    (LastFrameAction::Nothing, OutFrameAction::DummyFallback)
                );
            }
        }
    }

    #[test]
    fn new_frame_without_cursor_is_copied_to_an_image_and_forwarded() {
        assert_eq!(
            plan_frame_actions(true, true, LastFrameKind::None, false),
            (
                LastFrameAction::CopySourceToImage,
                OutFrameAction::ForwardLastImage
            )
        );
    }

    #[test]
    fn new_frame_with_cursor_is_kept_as_a_surface_and_blended() {
        assert_eq!(
            plan_frame_actions(true, true, LastFrameKind::Image, true),
            (
                LastFrameAction::CopySourceToSurface,
                OutFrameAction::CopyLastSurfaceAndBlendCursor
            )
        );
    }

    #[test]
    fn cursor_only_update_converts_the_last_image_to_a_surface_when_blending() {
        assert_eq!(
            plan_frame_actions(true, false, LastFrameKind::Image, true),
            (
                LastFrameAction::ReplaceImageWithSurface,
                OutFrameAction::CopyLastSurfaceAndBlendCursor
            )
        );
        assert_eq!(
            plan_frame_actions(true, false, LastFrameKind::Surface, true),
            (
                LastFrameAction::Nothing,
                OutFrameAction::CopyLastSurfaceAndBlendCursor
            )
        );
    }

    #[test]
    fn cursor_only_update_converts_the_surface_back_to_an_image_when_not_blending() {
        assert_eq!(
            plan_frame_actions(true, false, LastFrameKind::Surface, false),
            (
                LastFrameAction::ReplaceSurfaceWithImage,
                OutFrameAction::ForwardLastImage
            )
        );
        assert_eq!(
            plan_frame_actions(true, false, LastFrameKind::Image, false),
            (LastFrameAction::Nothing, OutFrameAction::ForwardLastImage)
        );
    }

    #[test]
    fn cursor_only_update_before_any_frame_yields_a_dummy_image() {
        for blend in [false, true] {
            assert_eq!(
                plan_frame_actions(true, false, LastFrameKind::None, blend),
                (LastFrameAction::Nothing, OutFrameAction::DummyFallback)
            );
        }
    }

    #[test]
    fn supported_capture_formats_match_sunshine_order() {
        assert_eq!(SUPPORTED_CAPTURE_FORMATS[0], DXGI_FORMAT_R16G16B16A16_FLOAT);
        assert_eq!(SUPPORTED_CAPTURE_FORMATS[1], DXGI_FORMAT_B8G8R8A8_UNORM);
        assert_eq!(SUPPORTED_CAPTURE_FORMATS[2], DXGI_FORMAT_B8G8R8X8_UNORM);
        assert_eq!(SUPPORTED_CAPTURE_FORMATS[3], DXGI_FORMAT_R8G8B8A8_UNORM);
    }
}
