use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use tracing::error;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{DXGI_SHARED_RESOURCE_READ, IDXGIKeyedMutex, IDXGIResource1};
use windows::core::{Interface, PCWSTR};

use crate::d3d_helpers::hresult_code;
use crate::error::{CaptureError, Result};
use crate::owned_handle::OwnedHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameChange {
    Image,
    CursorOnly,
}

#[derive(Debug)]
pub struct ImageResources {
    pub texture: ID3D11Texture2D,
    pub render_target: ID3D11RenderTargetView,
    pub keyed_mutex: IDXGIKeyedMutex,
    pub shared_handle: OwnedHandle,
}

#[derive(Debug)]
pub struct ImageState {
    pub resources: Option<ImageResources>,
    pub dummy: bool,
    pub blank: bool,
    pub format: DXGI_FORMAT,
}

#[derive(Debug)]
pub struct SharedImage {
    id: u32,
    width: u32,
    height: u32,
    state: Mutex<ImageState>,
}

impl SharedImage {
    pub fn new(id: u32, width: u32, height: u32) -> SharedImage {
        SharedImage {
            id,
            width,
            height,
            state: Mutex::new(ImageState {
                resources: None,
                dummy: false,
                blank: true,
                format: DXGI_FORMAT_UNKNOWN,
            }),
        }
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn lock_state(&self) -> MutexGuard<'_, ImageState> {
        self.state
            .lock()
            .expect("image state mutex is never poisoned because no code panics while holding it")
    }

    pub fn complete(
        &self,
        device: &ID3D11Device,
        capture_format: DXGI_FORMAT,
        dummy: bool,
    ) -> Result<()> {
        let mut state = self.lock_state();

        if state.resources.is_some() && state.dummy == dummy {
            return Ok(());
        }

        if !dummy && capture_format == DXGI_FORMAT_UNKNOWN {
            error!("display_vram_t::complete_img() called with unknown capture format!");
            return Err(CaptureError::Invalid(
                "complete_img called with unknown capture format".into(),
            ));
        }

        state.resources = None;
        state.dummy = dummy;
        state.format = if capture_format == DXGI_FORMAT_UNKNOWN {
            DXGI_FORMAT_B8G8R8A8_UNORM
        } else {
            capture_format
        };

        let desc = D3D11_TEXTURE2D_DESC {
            Width: self.width,
            Height: self.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: state.format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX)
                .0 as u32,
        };

        let mut texture: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }.map_err(|source| {
            error!(
                "Failed to create img buf texture [0x{:08X}]",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "CreateTexture2D(capture image)",
                source,
            }
        })?;
        let texture =
            texture.ok_or_else(|| CaptureError::Invalid("CreateTexture2D returned null".into()))?;

        let mut render_target: Option<ID3D11RenderTargetView> = None;
        unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut render_target)) }
            .map_err(|source| {
                error!(
                    "Failed to create render target view [0x{:08X}]",
                    hresult_code(&source)
                );
                CaptureError::Windows {
                    context: "CreateRenderTargetView(capture image)",
                    source,
                }
            })?;
        let render_target = render_target
            .ok_or_else(|| CaptureError::Invalid("CreateRenderTargetView returned null".into()))?;

        let keyed_mutex: IDXGIKeyedMutex = texture.cast().map_err(|source| {
            error!(
                "Failed to query IDXGIKeyedMutex [0x{:08X}]",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "ID3D11Texture2D::cast<IDXGIKeyedMutex>",
                source,
            }
        })?;

        let resource: IDXGIResource1 = texture.cast().map_err(|source| {
            error!(
                "Failed to query IDXGIResource1 [0x{:08X}]",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "ID3D11Texture2D::cast<IDXGIResource1>",
                source,
            }
        })?;

        let handle = unsafe {
            resource.CreateSharedHandle(None, DXGI_SHARED_RESOURCE_READ.0, PCWSTR::null())
        }
        .map_err(|source| {
            error!(
                "Failed to create shared texture handle [0x{:08X}]",
                hresult_code(&source)
            );
            CaptureError::Windows {
                context: "CreateSharedHandle",
                source,
            }
        })?;

        state.resources = Some(ImageResources {
            texture,
            render_target,
            keyed_mutex,
            shared_handle: OwnedHandle::new(handle),
        });
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Frame {
    image: Arc<SharedImage>,
    timestamp: Option<Instant>,
    change: FrameChange,
}

#[derive(Clone, Debug)]
pub struct SharedTexture {
    pub identity: usize,
    pub handle: HANDLE,
}

impl Frame {
    pub(crate) fn new(
        image: Arc<SharedImage>,
        timestamp: Option<Instant>,
        change: FrameChange,
    ) -> Frame {
        Frame {
            image,
            timestamp,
            change,
        }
    }

    pub(crate) fn image(&self) -> &Arc<SharedImage> {
        &self.image
    }

    pub fn id(&self) -> u32 {
        self.image.id()
    }

    pub fn width(&self) -> u32 {
        self.image.width()
    }

    pub fn height(&self) -> u32 {
        self.image.height()
    }

    pub fn timestamp(&self) -> Option<Instant> {
        self.timestamp
    }

    pub fn change(&self) -> FrameChange {
        self.change
    }

    pub fn is_blank(&self) -> bool {
        self.image.lock_state().blank
    }

    pub fn is_dummy(&self) -> bool {
        self.image.lock_state().dummy
    }

    pub fn format(&self) -> DXGI_FORMAT {
        self.image.lock_state().format
    }

    pub fn texture(&self) -> Option<ID3D11Texture2D> {
        self.image
            .lock_state()
            .resources
            .as_ref()
            .map(|resources| resources.texture.clone())
    }

    pub(crate) fn shared_texture(&self) -> Option<SharedTexture> {
        let state = self.image.lock_state();
        let resources = state.resources.as_ref()?;
        Some(SharedTexture {
            identity: resources.texture.as_raw() as usize,
            handle: resources.shared_handle.raw(),
        })
    }
}
