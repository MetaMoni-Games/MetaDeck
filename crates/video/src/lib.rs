#![cfg(windows)]

mod adapter;
mod capabilities;
mod capture_thread;
mod context;
mod display;
mod encode_loop;
mod encode_session;
mod encoder_kind;
mod error;
mod event;
mod flags;
mod hardware_probe;
mod minimum_fps;
mod packet;
mod pipeline;
mod probe;
mod queue;
mod settings;
mod sps;
mod thread_util;
mod touch_port;

pub use capabilities::{EncoderCapabilities, MAX_LUMA_PIXELS_HEVC, scm};
pub use context::VideoContext;
pub use display::refresh_displays;
pub use encoder_kind::EncoderKind;
pub use error::{Result, VideoError};
pub use event::Event;
pub use flags::{CodecFlag, CodecFlags};
pub use hardware_probe::{EncoderProber, is_codec_supported, probe_encoders};
pub use minimum_fps::MinimumFps;
pub use packet::{HdrInfo, VideoPacket};
pub use pipeline::VideoPipeline;
pub use probe::{
    ProbeBackend, ProbedCodecs, finalize_probe, meets_codec_requirements, validate_encoder,
};
pub use queue::{DEFAULT_QUEUE_CAPACITY, Queue};
pub use settings::{ClientConfig, VideoSettings};
pub use sps::validate_sps;
pub use touch_port::{PortDisplay, VideoTouchPort, make_port};
