#![cfg(windows)]

pub mod audio_config;
pub mod audio_context;
pub mod audio_error;
pub mod audio_runner;
pub mod audio_sink;
mod com;
pub mod desktop_retry;
pub mod display_geometry;
pub mod ds4_report;
pub mod gamepad_select;
pub mod ime_mode;
pub mod key_layout;
pub mod keyboard;
pub mod loopback;
pub mod moonlight;
pub mod mouse;
pub mod opus_encoder;
pub mod pen_tablet;
pub mod pointer_transition;
pub mod rumble;
pub mod sample_buffer;
pub mod sample_queue;
pub mod send_input;
pub mod stop_signal;
pub mod synthetic_pointer;
pub mod thread_util;
pub mod touchscreen;
pub mod vigem_bus;
pub mod vigem_raw;
pub mod win_input;
pub mod x360_mapping;

pub use audio_config::{
    AudioConfig, AudioFlags, AudioQuality, MAX_STREAM_CHANNELS, OpusStreamConfig, SAMPLE_RATE,
    STREAM_CONFIGS, StreamConfigId, StreamParams, apply_surround_params, frame_size, map_stream,
    resolve_stream_config,
};
pub use audio_error::AudioError;
pub use audio_runner::{AudioRunner, MAX_PACKET_BYTES};
pub use audio_sink::{
    SinkSettings, default_render_device_name, reset_default_audio_device, steam_speakers_device_id,
};
pub use gamepad_select::{GamepadChoice, GamepadKind, SelectionReason};
pub use win_input::{WinInput, WinInputConfig};
