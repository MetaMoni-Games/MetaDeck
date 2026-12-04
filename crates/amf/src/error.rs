use std::fmt;

use meta_deck_codec::{Codec, PixelFormat};
use thiserror::Error;

use crate::constants::result_name;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AmfStatus(pub i32);

impl fmt::Display for AmfStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match result_name(self.0) {
            Some(name) => write!(formatter, "{} ({name})", self.0),
            None => write!(formatter, "{}", self.0),
        }
    }
}

#[derive(Debug, Error)]
pub enum AmfError {
    #[error("DLL {0} failed to open")]
    LibraryMissing(&'static str),
    #[error("DLL {library} failed to find function {function}")]
    MissingExport {
        library: &'static str,
        function: &'static str,
    },
    #[error("{call} failed with error {status}")]
    Call {
        call: &'static str,
        status: AmfStatus,
    },
    #[error("{0} returned NULL")]
    NullResult(&'static str),
    #[error("AMF via D3D11 is not supported on the given device.")]
    D3d11NotSupported,
    #[error("AMF failed to initialise on the given D3D11 device: {0}")]
    D3d11InitFailed(AmfStatus),
    #[error("10-bit encoder is not supported by AMD GPU drivers versions lower than 23.30.")]
    TenBitDriverTooOld,
    #[error("10-bit input video is not supported by AMF H264 encoder")]
    TenBitH264,
    #[error("Format {0:?} is not supported")]
    FormatUnsupported(PixelFormat),
    #[error("{0:?} is not supported by the AMF encoder")]
    CodecUnsupported(Codec),
    #[error("Data acquired but delayed SubmitInput returned AMF_INPUT_FULL")]
    InputStillFull,
    #[error("the encoder returned no packet for frame {frame_index}")]
    NoPacket { frame_index: u64 },
    #[error("{call} failed: {source}")]
    Windows {
        call: &'static str,
        source: windows::core::Error,
    },
}

pub type Result<T> = std::result::Result<T, AmfError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_prints_the_result_name() {
        assert_eq!(AmfStatus(25).to_string(), "25 (AMF_INPUT_FULL)");
        assert_eq!(AmfStatus(9999).to_string(), "9999");
    }
}
