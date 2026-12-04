use std::fmt;

use thiserror::Error;

use crate::bindings::NVENCSTATUS;
use meta_deck_codec::Codec;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NvencStatus(pub NVENCSTATUS);

impl NvencStatus {
    pub fn name(self) -> Option<&'static str> {
        const NAMES: [(NVENCSTATUS, &str); 26] = [
            (NVENCSTATUS::NV_ENC_SUCCESS, "NV_ENC_SUCCESS"),
            (
                NVENCSTATUS::NV_ENC_ERR_NO_ENCODE_DEVICE,
                "NV_ENC_ERR_NO_ENCODE_DEVICE",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_UNSUPPORTED_DEVICE,
                "NV_ENC_ERR_UNSUPPORTED_DEVICE",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_INVALID_ENCODERDEVICE,
                "NV_ENC_ERR_INVALID_ENCODERDEVICE",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_INVALID_DEVICE,
                "NV_ENC_ERR_INVALID_DEVICE",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_DEVICE_NOT_EXIST,
                "NV_ENC_ERR_DEVICE_NOT_EXIST",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_INVALID_PTR,
                "NV_ENC_ERR_INVALID_PTR",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_INVALID_EVENT,
                "NV_ENC_ERR_INVALID_EVENT",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_INVALID_PARAM,
                "NV_ENC_ERR_INVALID_PARAM",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_INVALID_CALL,
                "NV_ENC_ERR_INVALID_CALL",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_OUT_OF_MEMORY,
                "NV_ENC_ERR_OUT_OF_MEMORY",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_ENCODER_NOT_INITIALIZED,
                "NV_ENC_ERR_ENCODER_NOT_INITIALIZED",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_UNSUPPORTED_PARAM,
                "NV_ENC_ERR_UNSUPPORTED_PARAM",
            ),
            (NVENCSTATUS::NV_ENC_ERR_LOCK_BUSY, "NV_ENC_ERR_LOCK_BUSY"),
            (
                NVENCSTATUS::NV_ENC_ERR_NOT_ENOUGH_BUFFER,
                "NV_ENC_ERR_NOT_ENOUGH_BUFFER",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_INVALID_VERSION,
                "NV_ENC_ERR_INVALID_VERSION",
            ),
            (NVENCSTATUS::NV_ENC_ERR_MAP_FAILED, "NV_ENC_ERR_MAP_FAILED"),
            (
                NVENCSTATUS::NV_ENC_ERR_NEED_MORE_INPUT,
                "NV_ENC_ERR_NEED_MORE_INPUT",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_ENCODER_BUSY,
                "NV_ENC_ERR_ENCODER_BUSY",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_EVENT_NOT_REGISTERD,
                "NV_ENC_ERR_EVENT_NOT_REGISTERD",
            ),
            (NVENCSTATUS::NV_ENC_ERR_GENERIC, "NV_ENC_ERR_GENERIC"),
            (
                NVENCSTATUS::NV_ENC_ERR_INCOMPATIBLE_CLIENT_KEY,
                "NV_ENC_ERR_INCOMPATIBLE_CLIENT_KEY",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_UNIMPLEMENTED,
                "NV_ENC_ERR_UNIMPLEMENTED",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_RESOURCE_REGISTER_FAILED,
                "NV_ENC_ERR_RESOURCE_REGISTER_FAILED",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_RESOURCE_NOT_REGISTERED,
                "NV_ENC_ERR_RESOURCE_NOT_REGISTERED",
            ),
            (
                NVENCSTATUS::NV_ENC_ERR_RESOURCE_NOT_MAPPED,
                "NV_ENC_ERR_RESOURCE_NOT_MAPPED",
            ),
        ];
        NAMES
            .iter()
            .find(|(status, _)| *status == self.0)
            .map(|(_, name)| *name)
    }
}

impl fmt::Display for NvencStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(name) => formatter.write_str(name),
            None => write!(formatter, "{}", self.0.0),
        }
    }
}

impl fmt::Debug for NvencStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

#[derive(Debug, Error)]
pub enum NvencError {
    #[error("could not load {library}: {source}")]
    LibraryLoad {
        library: &'static str,
        source: windows::core::Error,
    },
    #[error("{export}() is missing from the NVENC driver library")]
    MissingExport { export: &'static str },
    #[error("NvEncodeAPIGetMaxSupportedVersion() failed: {0}")]
    VersionQuery(NvencStatus),
    #[error(
        "NVENC API version {driver_version} is too old, minimum required driver version is {minimum_driver}"
    )]
    DriverTooOld {
        driver_version: u32,
        minimum_driver: &'static str,
    },
    #[error(
        "the NVENC driver selects SDK {selected} but this build only contains SDK {bundled} bindings"
    )]
    SdkNotBundled { selected: u32, bundled: u32 },
    #[error("{function}() is missing from the NVENC function list")]
    MissingFunction { function: &'static str },
    #[error("{call}() failed: {status}")]
    Api {
        call: &'static str,
        status: NvencStatus,
    },
    #[error("invalid configuration: {0}")]
    InvalidConfig(&'static str),
    #[error("{} encoding format is not supported by the gpu", .0.name().trim_end())]
    CodecUnsupported(Codec),
    #[error(
        "gpu max encode resolution {supported_width}x{supported_height}, requested {width}x{height}"
    )]
    ResolutionUnsupported {
        supported_width: i32,
        supported_height: i32,
        width: u32,
        height: u32,
    },
    #[error("gpu doesn't support 10-bit encode")]
    TenBitUnsupported,
    #[error("gpu doesn't support YUV444 encode")]
    Yuv444Unsupported,
    #[error("CUDA call {call} failed: error {result}")]
    Cuda { call: &'static str, result: i32 },
    #[error("Direct3D call {call} failed: {source}")]
    Direct3D {
        call: &'static str,
        source: windows::core::Error,
    },
    #[error("frame {frame_index} encode wait timeout")]
    EncodeTimeout { frame_index: u64 },
    #[error("NvENC returned an empty packet for frame {frame_index}")]
    EmptyPacket { frame_index: u64 },
}

pub type Result<T> = std::result::Result<T, NvencError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_displays_symbolic_names() {
        assert_eq!(
            NvencStatus(NVENCSTATUS::NV_ENC_SUCCESS).to_string(),
            "NV_ENC_SUCCESS"
        );
        assert_eq!(
            NvencStatus(NVENCSTATUS::NV_ENC_ERR_INVALID_PARAM).to_string(),
            "NV_ENC_ERR_INVALID_PARAM"
        );
    }

    #[test]
    fn unknown_status_displays_number() {
        assert_eq!(NvencStatus(NVENCSTATUS(12345)).to_string(), "12345");
    }

    #[test]
    fn api_error_message_names_the_call() {
        let error = NvencError::Api {
            call: "NvEncInitializeEncoder",
            status: NvencStatus(NVENCSTATUS::NV_ENC_ERR_UNSUPPORTED_PARAM),
        };
        assert_eq!(
            error.to_string(),
            "NvEncInitializeEncoder() failed: NV_ENC_ERR_UNSUPPORTED_PARAM"
        );
    }
}
