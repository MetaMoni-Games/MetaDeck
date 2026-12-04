use meta_deck_amf::AmfError;
use meta_deck_capture::CaptureError;
use meta_deck_nvenc::NvencError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum VideoError {
    #[error("capture: {0}")]
    Capture(#[from] CaptureError),
    #[error("nvenc: {0}")]
    Nvenc(#[from] NvencError),
    #[error("amf: {0}")]
    Amf(#[from] AmfError),
    #[error("invalid video configuration: {0}")]
    InvalidConfig(String),
    #[error("no working encoder was found")]
    NoEncoder,
    #[error("{call} failed: {source}")]
    Windows {
        call: &'static str,
        source: windows::core::Error,
    },
    #[error("could not start the capture thread: {0}")]
    ThreadSpawn(std::io::Error),
    #[error("the capture thread ended before the encode loop could start")]
    CaptureUnavailable,
}

pub type Result<T> = std::result::Result<T, VideoError>;
