#![cfg(windows)]

mod codec_init;
mod constants;
mod device;
mod encoder;
mod error;
mod ffi;
mod hdr;
mod library;
mod options;
mod params;
mod variant;
mod version;

pub use constants::result_name;
pub use device::AmfDevice;
pub use encoder::{AmfEncoder, AmfStreamEncoder, EncodeRequest, codec_encoder_name};
pub use error::{AmfError, AmfStatus, Result};
pub use hdr::HdrInput;
pub use library::{Library, VersionQuery, query_runtime_version};
pub use options::{AmdOptions, coder_from_view};
pub use version::{VersionParts, amf_full_version, make_full_version};
