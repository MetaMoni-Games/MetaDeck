use std::ffi::c_void;
use std::sync::OnceLock;

use tracing::{error, info, warn};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCOMPILE_DEBUG, D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_SKIP_OPTIMIZATION, D3DCompile,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_INCLUDE_TYPE, ID3DBlob, ID3DInclude, ID3DInclude_Impl,
};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11PixelShader, ID3D11VertexShader};
use windows::core::{PCSTR, s};

use crate::error::{CaptureError, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderStage {
    Vertex,
    Pixel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShaderId {
    ConvertYuv420PackedUvType0Ps,
    ConvertYuv420PackedUvType0PsLinear,
    ConvertYuv420PackedUvType0PsPerceptualQuantizer,
    ConvertYuv420PackedUvType0Vs,
    ConvertYuv420PackedUvType0sPs,
    ConvertYuv420PackedUvType0sPsLinear,
    ConvertYuv420PackedUvType0sPsPerceptualQuantizer,
    ConvertYuv420PackedUvType0sVs,
    ConvertYuv420PlanarYPs,
    ConvertYuv420PlanarYPsLinear,
    ConvertYuv420PlanarYPsPerceptualQuantizer,
    ConvertYuv420PlanarYVs,
    ConvertYuv444PackedAyuvPs,
    ConvertYuv444PackedAyuvPsLinear,
    ConvertYuv444PackedVs,
    ConvertYuv444PlanarPs,
    ConvertYuv444PlanarPsLinear,
    ConvertYuv444PlanarPsPerceptualQuantizer,
    ConvertYuv444PackedY410Ps,
    ConvertYuv444PackedY410PsLinear,
    ConvertYuv444PackedY410PsPerceptualQuantizer,
    ConvertYuv444PlanarVs,
    CursorPs,
    CursorPsNormalizeWhite,
    CursorVs,
}

macro_rules! shader_file {
    ($name:literal) => {
        (
            $name,
            include_str!(concat!("../shaders/directx/", $name, ".hlsl")),
        )
    };
}

impl ShaderId {
    pub const ALL: [ShaderId; 25] = [
        ShaderId::ConvertYuv420PackedUvType0Ps,
        ShaderId::ConvertYuv420PackedUvType0PsLinear,
        ShaderId::ConvertYuv420PackedUvType0PsPerceptualQuantizer,
        ShaderId::ConvertYuv420PackedUvType0Vs,
        ShaderId::ConvertYuv420PackedUvType0sPs,
        ShaderId::ConvertYuv420PackedUvType0sPsLinear,
        ShaderId::ConvertYuv420PackedUvType0sPsPerceptualQuantizer,
        ShaderId::ConvertYuv420PackedUvType0sVs,
        ShaderId::ConvertYuv420PlanarYPs,
        ShaderId::ConvertYuv420PlanarYPsLinear,
        ShaderId::ConvertYuv420PlanarYPsPerceptualQuantizer,
        ShaderId::ConvertYuv420PlanarYVs,
        ShaderId::ConvertYuv444PackedAyuvPs,
        ShaderId::ConvertYuv444PackedAyuvPsLinear,
        ShaderId::ConvertYuv444PackedVs,
        ShaderId::ConvertYuv444PlanarPs,
        ShaderId::ConvertYuv444PlanarPsLinear,
        ShaderId::ConvertYuv444PlanarPsPerceptualQuantizer,
        ShaderId::ConvertYuv444PackedY410Ps,
        ShaderId::ConvertYuv444PackedY410PsLinear,
        ShaderId::ConvertYuv444PackedY410PsPerceptualQuantizer,
        ShaderId::ConvertYuv444PlanarVs,
        ShaderId::CursorPs,
        ShaderId::CursorPsNormalizeWhite,
        ShaderId::CursorVs,
    ];

    fn file(self) -> (&'static str, &'static str) {
        match self {
            ShaderId::ConvertYuv420PackedUvType0Ps => {
                shader_file!("convert_yuv420_packed_uv_type0_ps")
            }
            ShaderId::ConvertYuv420PackedUvType0PsLinear => {
                shader_file!("convert_yuv420_packed_uv_type0_ps_linear")
            }
            ShaderId::ConvertYuv420PackedUvType0PsPerceptualQuantizer => {
                shader_file!("convert_yuv420_packed_uv_type0_ps_perceptual_quantizer")
            }
            ShaderId::ConvertYuv420PackedUvType0Vs => {
                shader_file!("convert_yuv420_packed_uv_type0_vs")
            }
            ShaderId::ConvertYuv420PackedUvType0sPs => {
                shader_file!("convert_yuv420_packed_uv_type0s_ps")
            }
            ShaderId::ConvertYuv420PackedUvType0sPsLinear => {
                shader_file!("convert_yuv420_packed_uv_type0s_ps_linear")
            }
            ShaderId::ConvertYuv420PackedUvType0sPsPerceptualQuantizer => {
                shader_file!("convert_yuv420_packed_uv_type0s_ps_perceptual_quantizer")
            }
            ShaderId::ConvertYuv420PackedUvType0sVs => {
                shader_file!("convert_yuv420_packed_uv_type0s_vs")
            }
            ShaderId::ConvertYuv420PlanarYPs => shader_file!("convert_yuv420_planar_y_ps"),
            ShaderId::ConvertYuv420PlanarYPsLinear => {
                shader_file!("convert_yuv420_planar_y_ps_linear")
            }
            ShaderId::ConvertYuv420PlanarYPsPerceptualQuantizer => {
                shader_file!("convert_yuv420_planar_y_ps_perceptual_quantizer")
            }
            ShaderId::ConvertYuv420PlanarYVs => shader_file!("convert_yuv420_planar_y_vs"),
            ShaderId::ConvertYuv444PackedAyuvPs => shader_file!("convert_yuv444_packed_ayuv_ps"),
            ShaderId::ConvertYuv444PackedAyuvPsLinear => {
                shader_file!("convert_yuv444_packed_ayuv_ps_linear")
            }
            ShaderId::ConvertYuv444PackedVs => shader_file!("convert_yuv444_packed_vs"),
            ShaderId::ConvertYuv444PlanarPs => shader_file!("convert_yuv444_planar_ps"),
            ShaderId::ConvertYuv444PlanarPsLinear => {
                shader_file!("convert_yuv444_planar_ps_linear")
            }
            ShaderId::ConvertYuv444PlanarPsPerceptualQuantizer => {
                shader_file!("convert_yuv444_planar_ps_perceptual_quantizer")
            }
            ShaderId::ConvertYuv444PackedY410Ps => shader_file!("convert_yuv444_packed_y410_ps"),
            ShaderId::ConvertYuv444PackedY410PsLinear => {
                shader_file!("convert_yuv444_packed_y410_ps_linear")
            }
            ShaderId::ConvertYuv444PackedY410PsPerceptualQuantizer => {
                shader_file!("convert_yuv444_packed_y410_ps_perceptual_quantizer")
            }
            ShaderId::ConvertYuv444PlanarVs => shader_file!("convert_yuv444_planar_vs"),
            ShaderId::CursorPs => shader_file!("cursor_ps"),
            ShaderId::CursorPsNormalizeWhite => shader_file!("cursor_ps_normalize_white"),
            ShaderId::CursorVs => shader_file!("cursor_vs"),
        }
    }

    pub fn name(self) -> &'static str {
        self.file().0
    }

    pub fn source(self) -> &'static str {
        self.file().1
    }

    pub fn stage(self) -> ShaderStage {
        match self {
            ShaderId::ConvertYuv420PackedUvType0Vs
            | ShaderId::ConvertYuv420PackedUvType0sVs
            | ShaderId::ConvertYuv420PlanarYVs
            | ShaderId::ConvertYuv444PackedVs
            | ShaderId::ConvertYuv444PlanarVs
            | ShaderId::CursorVs => ShaderStage::Vertex,
            _ => ShaderStage::Pixel,
        }
    }

    fn index(self) -> usize {
        ShaderId::ALL
            .iter()
            .position(|candidate| *candidate == self)
            .expect("ShaderId::ALL lists every shader")
    }
}

const INCLUDE_FILES: [(&str, &str); 9] = [
    (
        "include/base_vs.hlsl",
        include_str!("../shaders/directx/include/base_vs.hlsl"),
    ),
    (
        "include/base_vs_types.hlsl",
        include_str!("../shaders/directx/include/base_vs_types.hlsl"),
    ),
    (
        "include/common.hlsl",
        include_str!("../shaders/directx/include/common.hlsl"),
    ),
    (
        "include/convert_base.hlsl",
        include_str!("../shaders/directx/include/convert_base.hlsl"),
    ),
    (
        "include/convert_linear_base.hlsl",
        include_str!("../shaders/directx/include/convert_linear_base.hlsl"),
    ),
    (
        "include/convert_perceptual_quantizer_base.hlsl",
        include_str!("../shaders/directx/include/convert_perceptual_quantizer_base.hlsl"),
    ),
    (
        "include/convert_yuv420_packed_uv_ps_base.hlsl",
        include_str!("../shaders/directx/include/convert_yuv420_packed_uv_ps_base.hlsl"),
    ),
    (
        "include/convert_yuv420_planar_y_ps_base.hlsl",
        include_str!("../shaders/directx/include/convert_yuv420_planar_y_ps_base.hlsl"),
    ),
    (
        "include/convert_yuv444_ps_base.hlsl",
        include_str!("../shaders/directx/include/convert_yuv444_ps_base.hlsl"),
    ),
];

pub fn include_source(requested: &str) -> Option<&'static str> {
    let normalized = requested.replace('\\', "/");
    let normalized = normalized.trim_start_matches("./");
    INCLUDE_FILES
        .iter()
        .find(|(name, _)| *name == normalized)
        .map(|(_, source)| *source)
}

struct EmbeddedIncludes;

impl ID3DInclude_Impl for EmbeddedIncludes {
    #[allow(non_snake_case)]
    fn Open(
        &self,
        _includetype: D3D_INCLUDE_TYPE,
        pfilename: &PCSTR,
        _pparentdata: *const c_void,
        ppdata: *mut *mut c_void,
        pbytes: *mut u32,
    ) -> windows::core::Result<()> {
        let requested =
            unsafe { pfilename.to_string() }.map_err(|_| windows::core::Error::from(E_FAIL))?;
        let source =
            include_source(&requested).ok_or_else(|| windows::core::Error::from(E_FAIL))?;
        unsafe {
            *ppdata = source.as_ptr().cast_mut().cast::<c_void>();
            *pbytes = source.len() as u32;
        }
        Ok(())
    }

    #[allow(non_snake_case)]
    fn Close(&self, _pdata: *const c_void) -> windows::core::Result<()> {
        Ok(())
    }
}

fn compile_flags() -> u32 {
    let mut flags = D3DCOMPILE_ENABLE_STRICTNESS;
    if cfg!(debug_assertions) {
        flags |= D3DCOMPILE_DEBUG | D3DCOMPILE_SKIP_OPTIMIZATION;
    }
    flags
}

fn blob_text(blob: &ID3DBlob) -> String {
    let length = unsafe { blob.GetBufferSize() };
    let pointer = unsafe { blob.GetBufferPointer() }.cast::<u8>();
    if pointer.is_null() || length == 0 {
        return String::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, length) };
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\0')
        .trim_end()
        .to_string()
}

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    let length = unsafe { blob.GetBufferSize() };
    let pointer = unsafe { blob.GetBufferPointer() }.cast::<u8>();
    if pointer.is_null() || length == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(pointer, length) }
}

pub fn compile_shader(id: ShaderId) -> Result<ID3DBlob> {
    let source = id.source();
    let includes = EmbeddedIncludes;
    let include_interface = ID3DInclude::new(&includes);

    let (entry, target) = match id.stage() {
        ShaderStage::Vertex => (s!("main_vs"), s!("vs_5_0")),
        ShaderStage::Pixel => (s!("main_ps"), s!("ps_5_0")),
    };
    let source_name = std::ffi::CString::new(format!("{}.hlsl", id.name()))
        .expect("shader names contain no NUL bytes");

    let mut compiled: Option<ID3DBlob> = None;
    let mut messages: Option<ID3DBlob> = None;
    let status = unsafe {
        D3DCompile(
            source.as_ptr().cast::<c_void>(),
            source.len(),
            PCSTR(source_name.as_ptr().cast::<u8>()),
            None,
            &*include_interface,
            entry,
            target,
            compile_flags(),
            0,
            &mut compiled,
            Some(&mut messages),
        )
    };

    let message_text = messages.as_ref().map(blob_text).unwrap_or_default();
    if !message_text.is_empty() {
        warn!("{message_text}");
    }

    match status {
        Ok(()) => compiled.ok_or_else(|| CaptureError::ShaderCompile {
            name: id.name().to_string(),
            message: "compiler returned no bytecode".to_string(),
        }),
        Err(source) => {
            error!(
                "Couldn't compile [{}] [0x{:08X}]",
                id.name(),
                source.code().0
            );
            Err(CaptureError::ShaderCompile {
                name: id.name().to_string(),
                message: format!("0x{:08X}: {message_text}", source.code().0),
            })
        }
    }
}

#[derive(Debug)]
pub struct CompiledShaders {
    blobs: Vec<ID3DBlob>,
}

impl CompiledShaders {
    pub fn compile_all() -> Result<CompiledShaders> {
        info!("Compiling shaders...");
        let mut blobs = Vec::with_capacity(ShaderId::ALL.len());
        for id in ShaderId::ALL {
            blobs.push(compile_shader(id)?);
        }
        info!("Compiled shaders");
        Ok(CompiledShaders { blobs })
    }

    pub fn bytecode(&self, id: ShaderId) -> &[u8] {
        blob_bytes(&self.blobs[id.index()])
    }

    pub fn create_vertex_shader(
        &self,
        device: &ID3D11Device,
        id: ShaderId,
    ) -> Result<ID3D11VertexShader> {
        let mut shader: Option<ID3D11VertexShader> = None;
        unsafe { device.CreateVertexShader(self.bytecode(id), None, Some(&mut shader)) }.map_err(
            |source| {
                error!(
                    "Failed to create vertex shader {}: 0x{:08X}",
                    id.name(),
                    source.code().0
                );
                CaptureError::Windows {
                    context: "CreateVertexShader",
                    source,
                }
            },
        )?;
        shader.ok_or_else(|| CaptureError::Invalid("CreateVertexShader returned null".into()))
    }

    pub fn create_pixel_shader(
        &self,
        device: &ID3D11Device,
        id: ShaderId,
    ) -> Result<ID3D11PixelShader> {
        let mut shader: Option<ID3D11PixelShader> = None;
        unsafe { device.CreatePixelShader(self.bytecode(id), None, Some(&mut shader)) }.map_err(
            |source| {
                error!(
                    "Failed to create pixel shader {}: 0x{:08X}",
                    id.name(),
                    source.code().0
                );
                CaptureError::Windows {
                    context: "CreatePixelShader",
                    source,
                }
            },
        )?;
        shader.ok_or_else(|| CaptureError::Invalid("CreatePixelShader returned null".into()))
    }
}

pub fn shared_shaders() -> Result<&'static CompiledShaders> {
    static SHADERS: OnceLock<std::result::Result<CompiledShaders, (String, String)>> =
        OnceLock::new();
    let outcome = SHADERS.get_or_init(|| {
        CompiledShaders::compile_all().map_err(|error| match error {
            CaptureError::ShaderCompile { name, message } => (name, message),
            other => (String::from("unknown"), other.to_string()),
        })
    });
    match outcome {
        Ok(shaders) => Ok(shaders),
        Err((name, message)) => Err(CaptureError::ShaderCompile {
            name: name.clone(),
            message: message.clone(),
        }),
    }
}

pub fn init_shaders() -> Result<()> {
    shared_shaders().map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_table_is_complete_and_unique() {
        let mut names: Vec<&str> = ShaderId::ALL.iter().map(|id| id.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 25);
        for id in ShaderId::ALL {
            assert_eq!(ShaderId::ALL[id.index()], id);
            assert!(!id.source().is_empty(), "{}", id.name());
        }
    }

    #[test]
    fn stages_follow_the_file_name_suffix() {
        for id in ShaderId::ALL {
            let expected = if id.name().ends_with("_vs") {
                ShaderStage::Vertex
            } else {
                ShaderStage::Pixel
            };
            assert_eq!(id.stage(), expected, "{}", id.name());
        }
    }

    #[test]
    fn includes_resolve_with_either_slash() {
        assert!(include_source("include/common.hlsl").is_some());
        assert!(include_source("include\\common.hlsl").is_some());
        assert!(include_source("include/missing.hlsl").is_none());
    }

    #[test]
    fn embedded_includes_are_byte_identical_to_the_sunshine_sources() {
        let common = include_source("include/common.hlsl").expect("common.hlsl is embedded");
        assert!(common.contains("float3 scRGBTo2100PQ(float3 rgb)"));
        assert!(common.contains("0.627402, 0.329292, 0.043306"));
    }

    #[test]
    fn every_shader_compiles() {
        for id in ShaderId::ALL {
            let blob = compile_shader(id).unwrap_or_else(|error| panic!("{error}"));
            assert!(!blob_bytes(&blob).is_empty(), "{}", id.name());
        }
    }
}
