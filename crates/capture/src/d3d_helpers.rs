use tracing::error;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BLEND_DESC, D3D11_BLEND_INV_DEST_COLOR,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_INV_SRC_COLOR, D3D11_BLEND_OP_ADD,
    D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_NEVER, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FLOAT32_MAX, D3D11_SAMPLER_DESC,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE_ADDRESS_WRAP,
    D3D11_USAGE_IMMUTABLE, ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11SamplerState,
};

use crate::error::{CaptureError, Result};

pub fn hresult_code(error: &windows::core::Error) -> u32 {
    error.code().0 as u32
}

pub fn create_constant_buffer(device: &ID3D11Device, bytes: &[u8]) -> Result<ID3D11Buffer> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(16) {
        return Err(CaptureError::Invalid(
            "Buffer needs to be aligned on a 16-byte alignment".into(),
        ));
    }

    let buffer_desc = D3D11_BUFFER_DESC {
        ByteWidth: bytes.len() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    let init_data = D3D11_SUBRESOURCE_DATA {
        pSysMem: bytes.as_ptr().cast(),
        ..Default::default()
    };

    let mut buffer: Option<ID3D11Buffer> = None;
    unsafe { device.CreateBuffer(&buffer_desc, Some(&init_data), Some(&mut buffer)) }.map_err(
        |source| {
            error!("Failed to create buffer: [0x{:08X}]", hresult_code(&source));
            CaptureError::Windows {
                context: "CreateBuffer",
                source,
            }
        },
    )?;
    buffer.ok_or_else(|| CaptureError::Invalid("CreateBuffer returned null".into()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendMode {
    Disabled,
    Alpha,
    Invert,
}

pub fn create_blend_state(device: &ID3D11Device, mode: BlendMode) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    let target = &mut desc.RenderTarget[0];
    target.BlendEnable = (mode != BlendMode::Disabled).into();
    target.RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;

    if mode != BlendMode::Disabled {
        target.BlendOp = D3D11_BLEND_OP_ADD;
        target.BlendOpAlpha = D3D11_BLEND_OP_ADD;

        if mode == BlendMode::Invert {
            target.SrcBlend = D3D11_BLEND_INV_DEST_COLOR;
            target.DestBlend = D3D11_BLEND_INV_SRC_COLOR;
        } else {
            target.SrcBlend = D3D11_BLEND_SRC_ALPHA;
            target.DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
        }

        target.SrcBlendAlpha = D3D11_BLEND_ZERO;
        target.DestBlendAlpha = D3D11_BLEND_ZERO;
    }

    let mut blend: Option<ID3D11BlendState> = None;
    unsafe { device.CreateBlendState(&desc, Some(&mut blend)) }.map_err(|source| {
        error!(
            "Failed to create blend state: [0x{:08X}]",
            hresult_code(&source)
        );
        CaptureError::Windows {
            context: "CreateBlendState",
            source,
        }
    })?;
    blend.ok_or_else(|| CaptureError::Invalid("CreateBlendState returned null".into()))
}

pub fn create_linear_sampler(device: &ID3D11Device) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
        ComparisonFunc: D3D11_COMPARISON_NEVER,
        MinLOD: 0.0,
        MaxLOD: D3D11_FLOAT32_MAX,
        ..Default::default()
    };

    let mut sampler: Option<ID3D11SamplerState> = None;
    unsafe { device.CreateSamplerState(&desc, Some(&mut sampler)) }.map_err(|source| {
        error!(
            "Failed to create point sampler state [0x{:08X}]",
            hresult_code(&source)
        );
        CaptureError::Windows {
            context: "CreateSamplerState",
            source,
        }
    })?;
    sampler.ok_or_else(|| CaptureError::Invalid("CreateSamplerState returned null".into()))
}

pub fn pack_i32_buffer(value: i32) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[..4].copy_from_slice(&value.to_ne_bytes());
    bytes
}

pub fn pack_f32_pair_buffer(first: f32, second: f32) -> [u8; 16] {
    let mut bytes = [0u8; 16];
    bytes[..4].copy_from_slice(&first.to_ne_bytes());
    bytes[4..8].copy_from_slice(&second.to_ne_bytes());
    bytes
}

pub fn pack_f32_buffer(value: f32) -> [u8; 16] {
    pack_f32_pair_buffer(value, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_buffers_are_16_bytes_with_leading_values() {
        let rotation = pack_i32_buffer(-3);
        assert_eq!(&rotation[..4], &(-3i32).to_ne_bytes());
        assert!(rotation[4..].iter().all(|byte| *byte == 0));

        let offsets = pack_f32_pair_buffer(0.25, 0.5);
        assert_eq!(&offsets[..4], &0.25f32.to_ne_bytes());
        assert_eq!(&offsets[4..8], &0.5f32.to_ne_bytes());
        assert!(offsets[8..].iter().all(|byte| *byte == 0));

        let white = pack_f32_buffer(300.0 / 80.0);
        assert_eq!(&white[..4], &3.75f32.to_ne_bytes());
    }
}
