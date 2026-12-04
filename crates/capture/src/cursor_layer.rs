use tracing::error;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_IMMUTABLE, ID3D11Device, ID3D11ShaderResourceView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::cursor_geometry::CursorGeometry;
use crate::cursor_shape::PointerShape;
use crate::d3d_helpers::hresult_code;
use crate::error::{CaptureError, Result};

#[derive(Debug, Default)]
pub struct CursorLayer {
    pub geometry: CursorGeometry,
    pub texture: Option<ID3D11Texture2D>,
    pub input_res: Option<ID3D11ShaderResourceView>,
}

impl CursorLayer {
    pub fn set_texture(
        &mut self,
        device: &ID3D11Device,
        image: &[u8],
        shape: &PointerShape,
    ) -> Result<()> {
        if image.is_empty() || shape.width == 0 {
            self.input_res = None;
            self.texture = None;
            self.geometry.set_texture_size(0, 0);
            return Ok(());
        }

        let pitch = 4 * shape.width;
        let height = image.len() as u32 / pitch;

        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: image.as_ptr().cast(),
            SysMemPitch: pitch,
            SysMemSlicePitch: 0,
        };

        let desc = D3D11_TEXTURE2D_DESC {
            Width: shape.width,
            Height: height,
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

        let mut texture: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)) }.map_err(
            |source| {
                error!(
                    "Failed to create mouse texture [0x{:08X}]",
                    hresult_code(&source)
                );
                CaptureError::Windows {
                    context: "CreateTexture2D(cursor)",
                    source,
                }
            },
        )?;
        let texture =
            texture.ok_or_else(|| CaptureError::Invalid("CreateTexture2D returned null".into()))?;

        self.input_res = None;
        let mut view: Option<ID3D11ShaderResourceView> = None;
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view)) }.map_err(
            |source| {
                error!(
                    "Failed to create cursor shader resource view [0x{:08X}]",
                    hresult_code(&source)
                );
                CaptureError::Windows {
                    context: "CreateShaderResourceView(cursor)",
                    source,
                }
            },
        )?;

        self.input_res = view;
        self.texture = Some(texture);
        self.geometry
            .set_texture_size(shape.width as i32, height as i32);
        Ok(())
    }
}
