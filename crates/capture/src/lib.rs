#![cfg(windows)]

mod capture_loop;
mod capture_status;
mod colorspace;
mod config;
mod converter;
mod cursor_geometry;
mod cursor_layer;
mod cursor_shape;
mod d3d_helpers;
mod device;
mod display_target;
mod duplicator;
mod dxgi_names;
mod error;
mod frame;
mod framerate;
mod gpu_priority;
#[cfg(test)]
mod hardware_tests;
mod hdr;
mod image_pool;
mod layout;
mod output_duplication;
mod output_format;
mod owned_handle;
mod periodic_stats;
mod process_state;
mod qpc;
mod reenumeration;
mod rotation;
mod shader_plan;
mod shaders;
#[cfg(test)]
mod test_window;
mod timer;

pub use capture_loop::CaptureLoop;
pub use capture_status::{Capture, CursorMode};
pub use colorspace::{ColorVectors, Colorspace, SunshineColorspace};
pub use config::CaptureConfig;
pub use converter::{Converter, ConverterConfig};
pub use device::{AdapterInfo, DeviceRole, GpuDevice};
pub use display_target::{DisplayTarget, adapter_vendor_ids, display_names};
pub use duplicator::{DisplayInfo, Duplicator, InterruptHandle, SUPPORTED_CAPTURE_FORMATS};
pub use error::{CaptureError, Result};
pub use frame::{Frame, FrameChange};
pub use framerate::{Rational, capture_frame_interval, framerate_to_rational};
pub use hdr::{ChromaticityPoint, HdrMetadata};
pub use layout::{OutputLayout, Viewport};
pub use output_format::{Fp16Policy, Fp16Transfer, OutputFormat};
pub use process_state::request_display_awake_once;
pub use reenumeration::{mark_encoders_enumerated, needs_encoder_reenumeration};
pub use rotation::Rotation;
pub use shaders::{CompiledShaders, ShaderId, init_shaders};
