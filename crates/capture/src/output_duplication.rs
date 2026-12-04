use std::thread;
use std::time::{Duration, Instant};

use tracing::{error, info, warn};
use windows::Win32::Graphics::Direct3D11::ID3D11Device;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT;
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_ACCESS_DENIED, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_INVALID_CALL,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_DESC, DXGI_OUTDUPL_FRAME_INFO, IDXGIOutput, IDXGIOutput1,
    IDXGIOutput5, IDXGIOutputDuplication, IDXGIResource,
};
use windows::core::Interface;

use crate::d3d_helpers::hresult_code;
use crate::dxgi_names::dxgi_format_to_string;
use crate::error::{CaptureError, Result};
use crate::process_state::sync_thread_desktop;

const DUPLICATION_ATTEMPTS: u32 = 2;
const DUPLICATION_RETRY_DELAY: Duration = Duration::from_millis(200);
const PROTECTED_CONTENT_WARNING_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum AcquireStatus {
    Timeout,
    Reinit,
    Error(CaptureError),
}

#[derive(Debug)]
pub enum ReleaseStatus {
    Ok,
    Reinit,
    Error(CaptureError),
}

pub struct AcquiredFrame {
    pub info: DXGI_OUTDUPL_FRAME_INFO,
    pub resource: Option<IDXGIResource>,
}

fn duplicate_with_retry(
    mut attempt: impl FnMut() -> windows::core::Result<IDXGIOutputDuplication>,
) -> windows::core::Result<IDXGIOutputDuplication> {
    let mut last_error = None;
    for _ in 0..DUPLICATION_ATTEMPTS {
        sync_thread_desktop();

        match attempt() {
            Ok(dup) => return Ok(dup),
            Err(source) => last_error = Some(source),
        }
        thread::sleep(DUPLICATION_RETRY_DELAY);
    }
    Err(last_error.expect("DUPLICATION_ATTEMPTS is at least one"))
}

#[derive(Debug)]
pub struct OutputDuplication {
    dup: IDXGIOutputDuplication,
    has_frame: bool,
    last_protected_content_warning_time: Option<Instant>,
}

impl OutputDuplication {
    pub fn new(
        output: &IDXGIOutput,
        device: &ID3D11Device,
        supported_formats: &[DXGI_FORMAT],
    ) -> Result<OutputDuplication> {
        let dup = match output.cast::<IDXGIOutput5>() {
            Ok(output5) => {
                if supported_formats.is_empty() {
                    warn!("No compatible capture formats for this encoder");
                    return Err(CaptureError::Invalid(
                        "no compatible capture formats".into(),
                    ));
                }

                duplicate_with_retry(|| unsafe {
                    output5.DuplicateOutput1(device, 0, supported_formats)
                })
                .map_err(|source| {
                    warn!("DuplicateOutput1 Failed [0x{:08X}]", hresult_code(&source));
                    CaptureError::Windows {
                        context: "DuplicateOutput1",
                        source,
                    }
                })?
            }
            Err(_) => {
                warn!(
                    "IDXGIOutput5 is not supported by your OS. Capture performance may be reduced."
                );

                let output1 = output.cast::<IDXGIOutput1>().map_err(|source| {
                    error!("Failed to query IDXGIOutput1 from the output");
                    CaptureError::Windows {
                        context: "IDXGIOutput::cast<IDXGIOutput1>",
                        source,
                    }
                })?;

                duplicate_with_retry(|| unsafe { output1.DuplicateOutput(device) }).map_err(
                    |source| {
                        error!("DuplicateOutput Failed [0x{:08X}]", hresult_code(&source));
                        CaptureError::Windows {
                            context: "DuplicateOutput",
                            source,
                        }
                    },
                )?
            }
        };

        Ok(OutputDuplication {
            dup,
            has_frame: false,
            last_protected_content_warning_time: None,
        })
    }

    pub fn desc(&self) -> DXGI_OUTDUPL_DESC {
        unsafe { self.dup.GetDesc() }
    }

    pub fn log_desc(desc: &DXGI_OUTDUPL_DESC) {
        info!(
            "Desktop resolution [{}x{}]",
            desc.ModeDesc.Width, desc.ModeDesc.Height
        );
        info!(
            "Desktop format [{}]",
            dxgi_format_to_string(desc.ModeDesc.Format)
        );
    }

    pub fn raw(&self) -> &IDXGIOutputDuplication {
        &self.dup
    }

    pub fn next_frame(
        &mut self,
        timeout: Duration,
    ) -> std::result::Result<AcquiredFrame, AcquireStatus> {
        match self.release_frame() {
            ReleaseStatus::Ok => {}
            ReleaseStatus::Reinit => return Err(AcquireStatus::Reinit),
            ReleaseStatus::Error(error) => return Err(AcquireStatus::Error(error)),
        }

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let timeout_ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let status = unsafe {
            self.dup
                .AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource)
        };

        match status {
            Ok(()) => {
                if frame_info.ProtectedContentMaskedOut.as_bool()
                    && self.last_protected_content_warning_time.is_none_or(|last| {
                        Instant::now() > last + PROTECTED_CONTENT_WARNING_INTERVAL
                    })
                {
                    warn!(
                        "Windows is currently blocking DRM-protected content from capture. You may see black regions where this content would be."
                    );
                    self.last_protected_content_warning_time = Some(Instant::now());
                }

                self.has_frame = true;
                Ok(AcquiredFrame {
                    info: frame_info,
                    resource,
                })
            }
            Err(source) if source.code() == DXGI_ERROR_WAIT_TIMEOUT => Err(AcquireStatus::Timeout),
            Err(source)
                if source.code() == DXGI_ERROR_ACCESS_LOST
                    || source.code() == DXGI_ERROR_ACCESS_DENIED =>
            {
                Err(AcquireStatus::Reinit)
            }
            Err(source) => {
                error!(
                    "Couldn't acquire next frame [0x{:08X}]",
                    hresult_code(&source)
                );
                Err(AcquireStatus::Error(CaptureError::Windows {
                    context: "AcquireNextFrame",
                    source,
                }))
            }
        }
    }

    pub fn release_frame(&mut self) -> ReleaseStatus {
        if !self.has_frame {
            return ReleaseStatus::Ok;
        }

        let status = unsafe { self.dup.ReleaseFrame() };
        self.has_frame = false;
        match status {
            Ok(()) => ReleaseStatus::Ok,
            Err(source) if source.code() == DXGI_ERROR_INVALID_CALL => {
                warn!("Duplication frame already released");
                ReleaseStatus::Ok
            }
            Err(source) if source.code() == DXGI_ERROR_ACCESS_LOST => ReleaseStatus::Reinit,
            Err(source) => {
                error!(
                    "Error while releasing duplication frame [0x{:08X}]",
                    hresult_code(&source)
                );
                ReleaseStatus::Error(CaptureError::Windows {
                    context: "ReleaseFrame",
                    source,
                })
            }
        }
    }
}

impl Drop for OutputDuplication {
    fn drop(&mut self) {
        let _ = self.release_frame();
    }
}
