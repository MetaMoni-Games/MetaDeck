use std::collections::HashMap;
use std::net::IpAddr;

use meta_deck_amf::{AmdOptions, coder_from_view};
use meta_deck_gamestream::VideoCapabilities;
use meta_deck_nvenc::{NvencOptions, NvidiaHostOptions, SplitFrameEncoding, TwoPass};
use meta_deck_proto::{GamepadDriver, InputConfig};
use meta_deck_stream::{AddressFamily, HostStreamConfig, StreamPorts};
use meta_deck_video::{EncoderCapabilities, VideoSettings};
use meta_deck_winio::{GamepadChoice, SinkSettings, WinInputConfig};
use meta_deck_winsys::nvprefs::NvprefsOptions;

use crate::settings::HostConfig;

pub fn sink_settings(config: &HostConfig) -> SinkSettings {
    SinkSettings {
        sink: config.audio_sink.clone(),
        virtual_sink: config.virtual_sink.clone(),
        external_audio: config.external_audio,
    }
}

pub fn amd_options(config: &HostConfig) -> AmdOptions {
    let mut amd = AmdOptions::default();
    if !config.amd_quality.is_empty() {
        amd.apply_quality(&config.amd_quality);
    }
    if let Some(coder) = &config.amd_coder {
        amd.coder = coder_from_view(coder);
    }
    if !config.amd_rc.is_empty() {
        amd.apply_rc(&config.amd_rc);
    }
    if !config.amd_usage.is_empty() {
        amd.apply_usage(&config.amd_usage);
    }
    if let Some(preanalysis) = config.amd_preanalysis {
        amd.preanalysis = Some(i64::from(preanalysis));
    }
    if let Some(vbaq) = config.amd_vbaq {
        amd.vbaq = Some(i64::from(vbaq));
    }
    if let Some(enforce_hrd) = config.amd_enforce_hrd {
        amd.enforce_hrd = Some(i64::from(enforce_hrd));
    }
    if config.amd_max_au_size.is_some() {
        amd.max_au_size = config.amd_max_au_size;
    }
    amd.debug_log = matches!(config.min_log_level.as_str(), "verbose" | "0");
    amd
}

pub fn video_settings(config: &HostConfig) -> VideoSettings {
    let mut nvenc = NvencOptions::default();
    nvenc.set_quality_preset(i32::try_from(config.nvenc_preset).unwrap_or(1));
    nvenc.two_pass = TwoPass::from_config_value(&config.nvenc_twopass);
    nvenc.adaptive_quantization = config.nvenc_spatial_aq;
    nvenc.set_vbv_percentage_increase(i32::try_from(config.nvenc_vbv_increase).unwrap_or(0));
    nvenc.h264_cavlc = config.nvenc_h264_cavlc;
    nvenc.split_frame_encoding = SplitFrameEncoding::from_config_value(&config.nvenc_split_encode);
    VideoSettings {
        adapter_name: config.adapter_name.clone(),
        output_name: config.output_name.clone(),
        hevc_mode: i32::try_from(config.hevc_mode).unwrap_or(0),
        av1_mode: i32::try_from(config.av1_mode).unwrap_or(0),
        max_bitrate: i32::try_from(config.max_bitrate).unwrap_or(0),
        minimum_fps_target: config.minimum_fps_target,
        nvenc,
        nvidia_host: NvidiaHostOptions {
            realtime_hags: config.nvenc_realtime_hags,
            opengl_vulkan_on_dxgi: config.nvenc_opengl_vulkan_on_dxgi,
            high_power_mode: config.nvenc_latency_over_power,
        },
        amd: amd_options(config),
        ..VideoSettings::default()
    }
}

pub fn nvprefs_options(config: &HostConfig) -> NvprefsOptions {
    NvprefsOptions {
        opengl_vulkan_on_dxgi: config.nvenc_opengl_vulkan_on_dxgi,
        sunshine_high_power_mode: config.nvenc_latency_over_power,
    }
}

pub fn video_capabilities(capabilities: &EncoderCapabilities) -> VideoCapabilities {
    VideoCapabilities {
        active_hevc_mode: capabilities.active_hevc_mode,
        active_av1_mode: capabilities.active_av1_mode,
        ref_frames_invalidation: capabilities.ref_frames_invalidation,
        yuv444_for_codec: capabilities.yuv444,
        dynamic_range_for_codec: capabilities.dynamic_range,
        dynamic_range_yuv444_for_codec: capabilities.dynamic_range_yuv444,
    }
}

pub fn host_stream_config(config: &HostConfig, bind: Option<IpAddr>) -> HostStreamConfig {
    HostStreamConfig {
        ping_timeout: config.ping_timeout,
        fec_percentage: usize::try_from(config.fec_percentage).unwrap_or(20),
        address_family: if config.address_family == "both" {
            AddressFamily::Both
        } else {
            AddressFamily::Ipv4
        },
        bind_address: bind,
        ports: StreamPorts::from_base(config.port),
        ..HostStreamConfig::default()
    }
}

pub fn input_config(config: &HostConfig) -> InputConfig {
    let keybindings: HashMap<i32, i32> = config
        .keybindings
        .iter()
        .filter_map(|(from, to)| Some((i32::try_from(*from).ok()?, i32::try_from(*to).ok()?)))
        .collect();
    InputConfig {
        keybindings,
        back_button_timeout: config.back_button_timeout,
        key_repeat_delay: config.key_repeat_delay,
        key_repeat_period: config.key_repeat_period,
        gamepad_driver: GamepadDriver::ViGEmBus,
        keyboard: config.keyboard,
        key_rightalt_to_key_win: config.key_rightalt_to_key_win,
        mouse: config.mouse,
        controller: config.controller,
        high_resolution_scrolling: config.high_resolution_scrolling,
    }
}

pub fn win_input_config(config: &HostConfig) -> WinInputConfig {
    let gamepad = match config.gamepad.as_str() {
        "x360" => GamepadChoice::X360,
        "ds4" => GamepadChoice::Ds4,
        _ => GamepadChoice::Auto,
    };
    WinInputConfig {
        gamepad,
        ds4_back_as_touchpad_click: config.ds4_back_as_touchpad_click,
        motion_as_ds4: config.motion_as_ds4,
        touchpad_as_ds4: config.touchpad_as_ds4,
        always_send_scancodes: config.always_send_scancodes,
        native_pen_touch: config.native_pen_touch,
        controller: config.controller,
    }
}
