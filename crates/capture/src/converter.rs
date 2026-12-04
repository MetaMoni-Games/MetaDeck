use std::collections::HashMap;
use std::sync::{Arc, Weak};

use tracing::{error, warn};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RTV_DIMENSION_TEXTURE2D,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT,
    ID3D11Buffer, ID3D11Device, ID3D11Device1, ID3D11PixelShader, ID3D11RenderTargetView,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM,
    DXGI_FORMAT_R8G8B8A8_UINT, DXGI_FORMAT_R10G10B10A2_UINT, DXGI_FORMAT_R16_UINT,
    DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGIKeyedMutex;
use windows::core::Interface;

use crate::colorspace::{ColorVectors, SunshineColorspace};
use crate::d3d_helpers::{
    BlendMode, create_blend_state, create_constant_buffer, create_linear_sampler, hresult_code,
    pack_f32_pair_buffer, pack_i32_buffer,
};
use crate::device::GpuDevice;
use crate::duplicator::DisplayInfo;
use crate::error::{CaptureError, Result};
use crate::frame::{Frame, SharedImage};
use crate::layout::OutputLayout;
use crate::output_format::{Fp16Policy, OutputFormat};
use crate::rotation::Rotation;
use crate::shader_plan::{PixelShaders, PlaneShaders, ShaderPlan};
use crate::shaders::{CompiledShaders, shared_shaders};

const BLACK_TEXTURE_SIZE: u32 = 32;
const FULL_BLEND_SAMPLE_MASK: u32 = 0xFFFF_FFFF;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConverterConfig {
    pub display_width: i32,
    pub display_height: i32,
    pub rotation: Rotation,
    pub output_width: u32,
    pub output_height: u32,
    pub format: OutputFormat,
    pub colorspace: SunshineColorspace,
    pub fp16: Fp16Policy,
}

impl ConverterConfig {
    pub fn for_display(
        display: &DisplayInfo,
        output_width: u32,
        output_height: u32,
        format: OutputFormat,
        colorspace: SunshineColorspace,
        fp16_sdr_gamma_encoded: bool,
    ) -> ConverterConfig {
        ConverterConfig {
            display_width: display.width,
            display_height: display.height,
            rotation: display.rotation,
            output_width,
            output_height,
            format,
            colorspace,
            fp16: Fp16Policy {
                hdr_display: display.hdr,
                gamma_encoded_sdr: fp16_sdr_gamma_encoded,
            },
        }
    }
}

struct PlaneProgram {
    vertex: ID3D11VertexShader,
    standard: ID3D11PixelShader,
    fp16: ID3D11PixelShader,
}

struct ImageContext {
    capture_texture_identity: usize,
    input_view: ID3D11ShaderResourceView,
    mutex: IDXGIKeyedMutex,
    image: Weak<SharedImage>,
}

struct RenderTargetFormats {
    y_or_yuv: DXGI_FORMAT,
    uv: Option<DXGI_FORMAT>,
    simple_clear: bool,
}

fn render_target_formats(format: OutputFormat) -> RenderTargetFormats {
    match format {
        OutputFormat::Nv12 => RenderTargetFormats {
            y_or_yuv: DXGI_FORMAT_R8_UNORM,
            uv: Some(DXGI_FORMAT_R8G8_UNORM),
            simple_clear: true,
        },
        OutputFormat::P010 => RenderTargetFormats {
            y_or_yuv: DXGI_FORMAT_R16_UNORM,
            uv: Some(DXGI_FORMAT_R16G16_UNORM),
            simple_clear: true,
        },
        OutputFormat::Ayuv => RenderTargetFormats {
            y_or_yuv: DXGI_FORMAT_R8G8B8A8_UINT,
            uv: None,
            simple_clear: false,
        },
        OutputFormat::Yuv444Planar16 => RenderTargetFormats {
            y_or_yuv: DXGI_FORMAT_R16_UINT,
            uv: None,
            simple_clear: false,
        },
        OutputFormat::Y410 => RenderTargetFormats {
            y_or_yuv: DXGI_FORMAT_R10G10B10A2_UINT,
            uv: None,
            simple_clear: false,
        },
    }
}

fn create_plane_program(
    device: &ID3D11Device,
    shaders: &CompiledShaders,
    plane: &PlaneShaders,
) -> Result<PlaneProgram> {
    let PixelShaders { standard, fp16 } = plane.pixel;
    Ok(PlaneProgram {
        vertex: shaders.create_vertex_shader(device, plane.vertex)?,
        standard: shaders.create_pixel_shader(device, standard)?,
        fp16: shaders.create_pixel_shader(device, fp16)?,
    })
}

fn create_render_target(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
    format: DXGI_FORMAT,
) -> Result<ID3D11RenderTargetView> {
    let desc = D3D11_RENDER_TARGET_VIEW_DESC {
        Format: format,
        ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };

    let mut view: Option<ID3D11RenderTargetView> = None;
    unsafe { device.CreateRenderTargetView(texture, Some(&desc), Some(&mut view)) }.map_err(
        |source| {
            error!(
                "Failed to create render target view: 0x{:08X}",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "CreateRenderTargetView(output)",
                source,
            }
        },
    )?;
    view.ok_or_else(|| CaptureError::Invalid("CreateRenderTargetView returned null".into()))
}

fn validate_output_texture(texture: &ID3D11Texture2D, config: &ConverterConfig) -> Result<()> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };

    if desc.Format != config.format.dxgi_format() {
        return Err(CaptureError::Invalid(format!(
            "output texture format {} does not match {:?}",
            desc.Format.0, config.format
        )));
    }
    if desc.Width != config.output_width
        || desc.Height != config.format.texture_height(config.output_height)
    {
        return Err(CaptureError::Invalid(format!(
            "output texture is {}x{} but {:?} output {}x{} needs {}x{}",
            desc.Width,
            desc.Height,
            config.format,
            config.output_width,
            config.output_height,
            config.output_width,
            config.format.texture_height(config.output_height)
        )));
    }
    Ok(())
}

pub struct Converter {
    device: GpuDevice,
    config: ConverterConfig,
    layout: OutputLayout,
    output_texture: ID3D11Texture2D,
    y_or_yuv_program: PlaneProgram,
    uv_program: Option<PlaneProgram>,
    color_matrix: Option<ID3D11Buffer>,
    out_y_or_yuv_rtv: ID3D11RenderTargetView,
    out_uv_rtv: Option<ID3D11RenderTargetView>,
    rtvs_cleared: bool,
    image_contexts: HashMap<u32, ImageContext>,
}

impl Converter {
    pub fn new(
        device: &GpuDevice,
        output_texture: &ID3D11Texture2D,
        config: ConverterConfig,
    ) -> Result<Converter> {
        validate_output_texture(output_texture, &config)?;

        let shaders = shared_shaders()?;
        let gpu = device.device();
        let context = device.context();

        let blend_disable = create_blend_state(gpu, BlendMode::Disabled)?;
        let sampler_linear = create_linear_sampler(gpu)?;

        unsafe {
            context.OMSetBlendState(&blend_disable, None, FULL_BLEND_SAMPLE_MASK);
            context.PSSetSamplers(0, Some(&[Some(sampler_linear.clone())]));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        }

        let layout = OutputLayout::new(
            config.display_width,
            config.display_height,
            config.output_width as i32,
            config.output_height as i32,
        );

        let transfer = config.fp16.select_transfer(config.format);
        if transfer == crate::output_format::Fp16Transfer::GammaEncoded {
            tracing::info!("Treating FP16 SDR capture as gamma-encoded (fp16_sdr_gamma_encoded)");
        }

        let plan = ShaderPlan::select(config.format, layout.downscaling, transfer);
        let y_or_yuv_program = create_plane_program(gpu, shaders, &plan.y_or_yuv)?;
        let uv_program = match &plan.uv {
            Some(plane) => Some(create_plane_program(gpu, shaders, plane)?),
            None => None,
        };

        let subsample_offset = create_constant_buffer(
            gpu,
            &pack_f32_pair_buffer(layout.subsample_offset[0], layout.subsample_offset[1]),
        )?;
        unsafe { context.VSSetConstantBuffers(0, Some(&[Some(subsample_offset)])) };

        let rotation =
            create_constant_buffer(gpu, &pack_i32_buffer(-config.rotation.texture_steps()))?;
        unsafe { context.VSSetConstantBuffers(1, Some(&[Some(rotation)])) };

        let formats = render_target_formats(config.format);
        let out_y_or_yuv_rtv = create_render_target(gpu, output_texture, formats.y_or_yuv)?;
        let out_uv_rtv = match formats.uv {
            Some(uv_format) => Some(create_render_target(gpu, output_texture, uv_format)?),
            None => None,
        };

        let mut converter = Converter {
            device: device.clone(),
            config,
            layout,
            output_texture: output_texture.clone(),
            y_or_yuv_program,
            uv_program,
            color_matrix: None,
            out_y_or_yuv_rtv,
            out_uv_rtv,
            rtvs_cleared: false,
            image_contexts: HashMap::new(),
        };

        converter.apply_colorspace(config.colorspace)?;

        if formats.simple_clear {
            let y_black = [0.0f32; 4];
            unsafe {
                context.ClearRenderTargetView(&converter.out_y_or_yuv_rtv, &y_black);
            }
            if let Some(uv_rtv) = &converter.out_uv_rtv {
                let uv_black = [0.5f32; 4];
                unsafe { context.ClearRenderTargetView(uv_rtv, &uv_black) };
            }
            converter.rtvs_cleared = true;
        }

        Ok(converter)
    }

    pub fn config(&self) -> &ConverterConfig {
        &self.config
    }

    pub fn layout(&self) -> &OutputLayout {
        &self.layout
    }

    pub fn output_texture(&self) -> &ID3D11Texture2D {
        &self.output_texture
    }

    pub fn device(&self) -> &GpuDevice {
        &self.device
    }

    pub fn apply_colorspace(&mut self, colorspace: SunshineColorspace) -> Result<()> {
        let vectors = ColorVectors::from_colorspace(
            &colorspace,
            self.config.format.uses_unorm_color_vectors(),
        );

        let color_matrix = create_constant_buffer(self.device.device(), &vectors.to_bytes())
            .inspect_err(|_| warn!("Failed to create color matrix"))?;

        let context = self.device.context();
        unsafe {
            context.VSSetConstantBuffers(3, Some(&[Some(color_matrix.clone())]));
            context.PSSetConstantBuffers(0, Some(&[Some(color_matrix.clone())]));
        }
        self.color_matrix = Some(color_matrix);
        self.config.colorspace = colorspace;
        Ok(())
    }

    fn create_black_texture_view(&self) -> Option<ID3D11ShaderResourceView> {
        let gpu = self.device.device();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: BLACK_TEXTURE_SIZE,
            Height: BLACK_TEXTURE_SIZE,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };

        let pixels = vec![0u8; (4 * BLACK_TEXTURE_SIZE * BLACK_TEXTURE_SIZE) as usize];
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: 4 * BLACK_TEXTURE_SIZE,
            SysMemSlicePitch: 0,
        };

        let mut texture: Option<ID3D11Texture2D> = None;
        if let Err(source) = unsafe { gpu.CreateTexture2D(&desc, Some(&data), Some(&mut texture)) }
        {
            error!(
                "Failed to create black texture: 0x{:08X}",
                hresult_code(&source)
            );
            return None;
        }
        let texture = texture?;

        let mut view: Option<ID3D11ShaderResourceView> = None;
        if let Err(source) =
            unsafe { gpu.CreateShaderResourceView(&texture, None, Some(&mut view)) }
        {
            error!(
                "Failed to create black texture resource view: 0x{:08X}",
                hresult_code(&source)
            );
            return None;
        }
        view
    }

    fn initialize_image_context(&mut self, frame: &Frame) -> Result<()> {
        let shared = frame.shared_texture().ok_or_else(|| {
            CaptureError::Invalid("frame has no shared texture to convert".into())
        })?;

        if let Some(existing) = self.image_contexts.get(&frame.id())
            && existing.capture_texture_identity == shared.identity
        {
            return Ok(());
        }
        self.image_contexts.remove(&frame.id());

        let device1: ID3D11Device1 = self.device.device().cast().map_err(|source| {
            error!(
                "Failed to query ID3D11Device1 [0x{:08X}]",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "ID3D11Device::cast<ID3D11Device1>",
                source,
            }
        })?;

        let encoder_texture: ID3D11Texture2D =
            unsafe { device1.OpenSharedResource1(shared.handle) }.map_err(|source| {
                error!(
                    "Failed to open shared image texture [0x{:08X}]",
                    hresult_code(&source)
                );
                CaptureError::Windows {
                    context: "OpenSharedResource1",
                    source,
                }
            })?;

        let mutex: IDXGIKeyedMutex = encoder_texture.cast().map_err(|source| {
            error!(
                "Failed to query IDXGIKeyedMutex [0x{:08X}]",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "ID3D11Texture2D::cast<IDXGIKeyedMutex>",
                source,
            }
        })?;

        let mut input_view: Option<ID3D11ShaderResourceView> = None;
        unsafe {
            self.device.device().CreateShaderResourceView(
                &encoder_texture,
                None,
                Some(&mut input_view),
            )
        }
        .map_err(|source| {
            error!(
                "Failed to create shader resource view for encoding [0x{:08X}]",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "CreateShaderResourceView(encoder input)",
                source,
            }
        })?;
        let input_view = input_view.ok_or_else(|| {
            CaptureError::Invalid("CreateShaderResourceView returned null".into())
        })?;

        self.image_contexts.insert(
            frame.id(),
            ImageContext {
                capture_texture_identity: shared.identity,
                input_view,
                mutex,
                image: Arc::downgrade(frame.image()),
            },
        );
        Ok(())
    }

    fn draw(
        &self,
        input: &ID3D11ShaderResourceView,
        y_or_yuv_viewports: &[crate::layout::Viewport; 3],
        uv_viewport: &crate::layout::Viewport,
        fp16_input: bool,
    ) {
        let context = self.device.context();
        let y_program = &self.y_or_yuv_program;

        let viewport_count = self.config.format.planar_viewport_count() as usize;
        let mut viewports = [D3D11_VIEWPORT::default(); 3];
        for (target, viewport) in viewports.iter_mut().zip(y_or_yuv_viewports.iter()) {
            *target = (*viewport).into();
        }

        unsafe {
            context.PSSetShaderResources(0, Some(&[Some(input.clone())]));

            context.OMSetRenderTargets(Some(&[Some(self.out_y_or_yuv_rtv.clone())]), None);
            context.VSSetShader(&y_program.vertex, None);
            context.PSSetShader(
                if fp16_input {
                    &y_program.fp16
                } else {
                    &y_program.standard
                },
                None,
            );
            context.RSSetViewports(Some(&viewports[..viewport_count]));
            context.Draw(3 * viewport_count as u32, 0);

            if let (Some(uv_rtv), Some(uv_program)) = (&self.out_uv_rtv, &self.uv_program) {
                context.OMSetRenderTargets(Some(&[Some(uv_rtv.clone())]), None);
                context.VSSetShader(&uv_program.vertex, None);
                context.PSSetShader(
                    if fp16_input {
                        &uv_program.fp16
                    } else {
                        &uv_program.standard
                    },
                    None,
                );
                context.RSSetViewports(Some(&[(*uv_viewport).into()]));
                context.Draw(3, 0);
            }
        }
    }

    pub fn convert(&mut self, frame: &Frame) -> Result<()> {
        self.image_contexts
            .retain(|_, context| context.image.strong_count() > 0);

        if frame.is_blank() {
            return Ok(());
        }

        self.initialize_image_context(frame)?;

        let fp16_input = frame.format() == DXGI_FORMAT_R16G16B16A16_FLOAT;
        let (input_view, mutex) = {
            let context = self
                .image_contexts
                .get(&frame.id())
                .ok_or_else(|| CaptureError::Invalid("image context was not created".into()))?;
            (context.input_view.clone(), context.mutex.clone())
        };

        unsafe { mutex.AcquireSync(0, u32::MAX) }.map_err(|source| {
            error!(
                "Failed to acquire encoder mutex [0x{:08X}]",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "IDXGIKeyedMutex::AcquireSync(encoder)",
                source,
            }
        })?;

        if !self.rtvs_cleared {
            if let Some(black) = self.create_black_texture_view() {
                self.draw(
                    &black,
                    &self.layout.y_or_yuv_for_clear,
                    &self.layout.uv_for_clear,
                    fp16_input,
                );
            }
            self.rtvs_cleared = true;
        }

        self.draw(
            &input_view,
            &self.layout.y_or_yuv,
            &self.layout.uv,
            fp16_input,
        );

        let _ = unsafe { mutex.ReleaseSync(0) };

        unsafe {
            self.device.context().PSSetShaderResources(0, Some(&[None]));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send<T: Send>() {}

    #[test]
    fn converter_can_move_to_the_encode_thread() {
        assert_send::<Converter>();
        assert_send::<ConverterConfig>();
    }

    #[test]
    fn render_target_formats_follow_sunshine() {
        let nv12 = render_target_formats(OutputFormat::Nv12);
        assert_eq!(nv12.y_or_yuv, DXGI_FORMAT_R8_UNORM);
        assert_eq!(nv12.uv, Some(DXGI_FORMAT_R8G8_UNORM));
        assert!(nv12.simple_clear);

        let p010 = render_target_formats(OutputFormat::P010);
        assert_eq!(p010.y_or_yuv, DXGI_FORMAT_R16_UNORM);
        assert_eq!(p010.uv, Some(DXGI_FORMAT_R16G16_UNORM));
        assert!(p010.simple_clear);

        let ayuv = render_target_formats(OutputFormat::Ayuv);
        assert_eq!(ayuv.y_or_yuv, DXGI_FORMAT_R8G8B8A8_UINT);
        assert_eq!(ayuv.uv, None);
        assert!(!ayuv.simple_clear);

        let planar = render_target_formats(OutputFormat::Yuv444Planar16);
        assert_eq!(planar.y_or_yuv, DXGI_FORMAT_R16_UINT);
        assert!(!planar.simple_clear);

        let y410 = render_target_formats(OutputFormat::Y410);
        assert_eq!(y410.y_or_yuv, DXGI_FORMAT_R10G10B10A2_UINT);
        assert!(!y410.simple_clear);
    }
}
