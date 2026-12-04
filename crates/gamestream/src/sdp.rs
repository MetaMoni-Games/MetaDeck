use std::collections::HashMap;
use std::fmt::Write;

use crate::codec::VideoCapabilities;
use crate::config::{
    PACKETSIZE_LARGE, PACKETSIZE_MAX, PACKETSIZE_MIN, PACKETSIZE_SMALL, StreamSettings,
};
use crate::hex;
use crate::network::EncryptionMode;
use crate::session::LaunchSession;
use crate::stream_config::{
    AudioConfig, AudioFlags, MAX_SPEAKERS, MAX_STREAM_CONFIG, SS_ENC_AUDIO, SS_ENC_CONTROL_V2,
    SS_ENC_VIDEO, STREAM_CONFIG_SURROUND51, STREAM_CONFIG_SURROUND71, STREAM_CONFIGS, StreamConfig,
    SurroundParams, VideoConfig,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnounceError {
    BadRequest,
    Forbidden,
}

#[derive(Debug, Clone, Copy)]
pub struct DescribeInput<'a> {
    pub platform_capabilities: u32,
    pub encryption_mode: EncryptionMode,
    pub video: &'a VideoCapabilities,
    pub surround_params: &'a str,
}

pub fn build_describe(input: &DescribeInput<'_>) -> String {
    let mut sdp: String = String::new();

    writeln!(
        sdp,
        "a=x-ss-general.featureFlags:{}",
        input.platform_capabilities
    )
    .expect("writing to a string cannot fail");

    let mut encryption_flags_supported: u32 = SS_ENC_CONTROL_V2 | SS_ENC_AUDIO;
    let mut encryption_flags_requested: u32 = SS_ENC_CONTROL_V2;
    if input.encryption_mode != EncryptionMode::Never {
        encryption_flags_supported |= SS_ENC_VIDEO;
        if input.encryption_mode == EncryptionMode::Mandatory {
            encryption_flags_requested |= SS_ENC_VIDEO | SS_ENC_AUDIO;
        }
    }
    writeln!(
        sdp,
        "a=x-ss-general.encryptionSupported:{encryption_flags_supported}"
    )
    .expect("writing to a string cannot fail");
    writeln!(
        sdp,
        "a=x-ss-general.encryptionRequested:{encryption_flags_requested}"
    )
    .expect("writing to a string cannot fail");

    if input.video.ref_frames_invalidation {
        sdp.push_str("a=x-nv-video[0].refPicInvalidation:1\n");
    }
    if input.video.active_hevc_mode != 1 {
        sdp.push_str("sprop-parameter-sets=AAAAAU\n");
    }
    if input.video.active_av1_mode != 1 {
        sdp.push_str("a=rtpmap:98 AV1/90000\n");
    }

    if !input.surround_params.is_empty() {
        for _ in 0..2 {
            writeln!(sdp, "a=fmtp:97 surround-params={}", input.surround_params)
                .expect("writing to a string cannot fail");
        }
    }

    for (index, stream_config) in STREAM_CONFIGS.iter().enumerate().take(MAX_STREAM_CONFIG) {
        let channel_count: usize = stream_config.channel_count as usize;
        let mut mapping: [u8; MAX_SPEAKERS] = [0; MAX_SPEAKERS];
        mapping[..channel_count].copy_from_slice(&stream_config.mapping[..channel_count]);
        if index == STREAM_CONFIG_SURROUND51 || index == STREAM_CONFIG_SURROUND71 {
            mapping[3..channel_count].rotate_left(1);
        }

        write!(
            sdp,
            "a=fmtp:97 surround-params={}{}{}",
            stream_config.channel_count, stream_config.streams, stream_config.coupled_streams
        )
        .expect("writing to a string cannot fail");
        for digit in &mapping[..channel_count] {
            sdp.push(char::from(digit + b'0'));
        }
        sdp.push('\n');
    }
    sdp
}

pub struct AnnounceContext<'a> {
    pub session: &'a LaunchSession,
    pub host_header: Option<&'a str>,
    pub settings: &'a StreamSettings,
    pub video: &'a VideoCapabilities,
    pub encryption_mode: EncryptionMode,
}

fn split_lines(payload: &str) -> Vec<&str> {
    let bytes: &[u8] = payload.as_bytes();
    let is_break = |byte: u8| byte == b'\n' || byte == b'\r';
    let mut lines: Vec<&str> = Vec::new();
    let mut position: usize = 0;
    let mut begin: usize = 0;
    while position != bytes.len() {
        let current: u8 = bytes[position];
        position += 1;
        if is_break(current) {
            lines.push(&payload[begin..position - 1]);
            while position != bytes.len() && is_break(bytes[position]) {
                position += 1;
            }
            begin = position;
        }
    }
    lines
}

fn collect_args(payload: &str) -> HashMap<&str, &str> {
    let mut args: HashMap<&str, &str> = HashMap::new();
    for line in split_lines(payload) {
        if line.starts_with("s=") {
            continue;
        }
        if !line.starts_with("a=") {
            continue;
        }
        let (name, value): (&str, &str) = match line.find(':') {
            Some(colon) => (&line[2..colon], &line[colon + 1..]),
            None => (&line[2..], line),
        };
        let value: &str = value.strip_suffix(' ').unwrap_or(value);
        args.entry(name).or_insert(value);
    }
    const DEFAULTS: [(&str, &str); 15] = [
        ("x-nv-video[0].encoderCscMode", "0"),
        ("x-nv-vqos[0].bitStreamFormat", "0"),
        ("x-nv-video[0].dynamicRangeMode", "0"),
        ("x-nv-aqos.packetDuration", "5"),
        ("x-nv-general.useReliableUdp", "1"),
        ("x-nv-vqos[0].fec.minRequiredFecPackets", "0"),
        ("x-nv-general.featureFlags", "135"),
        ("x-ml-general.featureFlags", "0"),
        ("x-nv-vqos[0].qosTrafficType", "5"),
        ("x-nv-aqos.qosTrafficType", "4"),
        ("x-ml-video.configuredBitrateKbps", "0"),
        ("x-ss-general.encryptionEnabled", "0"),
        ("x-ss-video[0].chromaSamplingType", "0"),
        ("x-ss-video[0].intraRefresh", "0"),
        ("x-nv-video[0].clientRefreshRateX100", "0"),
    ];
    for (name, value) in DEFAULTS {
        args.entry(name).or_insert(value);
    }
    args
}

fn limit_packet_size(requested: i32, settings: &StreamSettings) -> i32 {
    let configured: i32 = settings.packet_size;
    if configured == 0 || configured >= requested {
        return requested;
    }
    if !(PACKETSIZE_MIN..=PACKETSIZE_MAX).contains(&configured) {
        tracing::warn!(
            "packetsize range: [{PACKETSIZE_MIN}-{PACKETSIZE_MAX}] invalid value: {configured}"
        );
        return requested;
    }
    if configured < PACKETSIZE_SMALL {
        tracing::info!(
            "packetsize is small < {PACKETSIZE_SMALL} bytes, reduce bitrate if the stream breaks"
        );
    } else if configured > PACKETSIZE_LARGE {
        tracing::info!("packetsize is large > {PACKETSIZE_LARGE} bytes, jumbo frames may be used");
    }
    tracing::info!("packetsize limit: {requested} -> {configured} bytes");
    configured
}

fn custom_surround_params(surround_params: &str, channels: i32) -> (SurroundParams, bool) {
    let bytes: &[u8] = surround_params.as_bytes();
    let mut params: SurroundParams = SurroundParams::default();
    let channel_count: u8 = bytes[0].wrapping_sub(b'0');
    let streams: u8 = bytes[1].wrapping_sub(b'0');
    let coupled_streams: u8 = bytes[2].wrapping_sub(b'0');
    let mut valid = false;
    if (channel_count == 6 || channel_count == 8)
        && i32::from(channel_count) == channels
        && u32::from(streams) + u32::from(coupled_streams) == u32::from(channel_count)
        && bytes.len() == usize::from(channel_count) + 3
    {
        params.channel_count = i32::from(channel_count);
        params.streams = i32::from(streams);
        params.coupled_streams = i32::from(coupled_streams);
        valid = true;
        for index in 0..usize::from(channel_count) {
            params.mapping[index] = bytes[index + 3].wrapping_sub(b'0');
            if params.mapping[index] >= channel_count {
                valid = false;
                break;
            }
        }
    }
    (params, valid)
}

fn adjust_configured_bitrate(
    configured_bitrate_kbps: i64,
    settings: &StreamSettings,
    audio: &AudioConfig,
) -> i64 {
    let mut bitrate: i64 = configured_bitrate_kbps;
    tracing::debug!("Client configured bitrate is {bitrate} Kbps");

    if settings.fec_percentage <= 80 {
        let divisor: f32 = 100.0_f32 / (100 - settings.fec_percentage) as f32;
        bitrate = (bitrate as f32 / divisor) as i64;
    }

    let per_channel: i64 = if audio.flags.high_quality { 256 } else { 96 };
    let audio_adjustment: i64 = per_channel * i64::from(audio.channels);
    bitrate -= audio_adjustment.min(bitrate / 5);

    bitrate -= 500_i64.min(bitrate / 10);

    tracing::debug!("Final adjusted video encoding bitrate is {bitrate} Kbps");
    bitrate
}

pub fn parse_announce(
    payload: &[u8],
    context: &AnnounceContext<'_>,
) -> Result<StreamConfig, AnnounceError> {
    let text: String = String::from_utf8_lossy(payload).into_owned();
    let args: HashMap<&str, &str> = collect_args(&text);

    let required = |name: &str| -> Result<i64, AnnounceError> {
        args.get(name)
            .map(|value| hex::from_view(value))
            .ok_or(AnnounceError::BadRequest)
    };

    let session: &LaunchSession = context.session;
    let mut config: StreamConfig = StreamConfig::default();
    config.audio.flags = AudioFlags {
        host_audio: session.host_audio,
        ..AudioFlags::default()
    };
    config.audio.channels = required("x-nv-audio.surround.numChannels")? as i32;
    config.audio.mask = required("x-nv-audio.surround.channelMask")? as i32;
    config.audio.packet_duration = required("x-nv-aqos.packetDuration")? as i32;
    config.audio.flags.high_quality = required("x-nv-audio.surround.AudioQuality")? != 0;

    config.control_protocol_type = required("x-nv-general.useReliableUdp")? as i32;
    config.packet_size = required("x-nv-video[0].packetSize")? as i32;
    config.min_required_fec_packets = required("x-nv-vqos[0].fec.minRequiredFecPackets")? as i32;
    config.ml_feature_flags = required("x-ml-general.featureFlags")? as i32;
    config.audio_qos_type = required("x-nv-aqos.qosTrafficType")? as i32;
    config.video_qos_type = required("x-nv-vqos[0].qosTrafficType")? as i32;
    config.encryption_flags_enabled = required("x-ss-general.encryptionEnabled")? as u32;

    if required("x-nv-general.featureFlags")? & 0x20 != 0 {
        config.encryption_flags_enabled |= SS_ENC_AUDIO;
    }

    config.packet_size = limit_packet_size(config.packet_size, context.settings);

    let video: &mut VideoConfig = &mut config.video;
    video.height = required("x-nv-video[0].clientViewportHt")? as i32;
    video.width = required("x-nv-video[0].clientViewportWd")? as i32;
    video.framerate = required("x-nv-video[0].maxFPS")? as i32;
    video.framerate_x100 = required("x-nv-video[0].clientRefreshRateX100")? as i32;
    if video.framerate_x100 > 0 {
        let strict_framerate: f64 = f64::from(video.framerate_x100) / 100.0;
        let ratio: f64 = strict_framerate / f64::from(video.framerate);
        if !(0.99..=1.01).contains(&ratio) {
            video.framerate_x100 = 0;
        }
    }
    video.bitrate = required("x-nv-vqos[0].bw.maximumBitrateKbps")? as i32;
    video.slices_per_frame = required("x-nv-video[0].videoEncoderSlicesPerFrame")? as i32;
    video.num_ref_frames = required("x-nv-video[0].maxNumReferenceFrames")? as i32;
    video.encoder_csc_mode = required("x-nv-video[0].encoderCscMode")? as i32;
    video.video_format = required("x-nv-vqos[0].bitStreamFormat")? as i32;
    video.dynamic_range = required("x-nv-video[0].dynamicRangeMode")? as i32;
    video.chroma_sampling_type = required("x-ss-video[0].chromaSamplingType")? as i32;
    video.enable_intra_refresh = required("x-ss-video[0].intraRefresh")? as i32;

    let configured_bitrate_kbps: i64 = required("x-ml-video.configuredBitrateKbps")?;

    if config.audio.channels == 2 {
        if let Some(host) = context.host_header {
            tracing::debug!("Found Host: {host}");
            config.audio.flags.high_quality = !host.contains("0.0.0.0");
        }
    } else if session.surround_params.len() > 3 {
        let (params, valid) =
            custom_surround_params(&session.surround_params, config.audio.channels);
        config.audio.custom_stream_params = params;
        config.audio.flags.custom_surround_params = valid;
    }
    if session.continuous_audio {
        tracing::info!("Client requested continuous audio");
        config.audio.flags.continuous_audio = true;
    }

    if configured_bitrate_kbps != 0 {
        let adjusted: i64 =
            adjust_configured_bitrate(configured_bitrate_kbps, context.settings, &config.audio);
        config.video.bitrate = adjusted as i32;
    }

    if config.video.video_format == 1 && context.video.active_hevc_mode == 1 {
        tracing::warn!("HEVC is disabled, yet the client requested HEVC");
        return Err(AnnounceError::BadRequest);
    }
    if config.video.video_format == 2 && context.video.active_av1_mode == 1 {
        tracing::warn!("AV1 is disabled, yet the client requested AV1");
        return Err(AnnounceError::BadRequest);
    }

    if context.encryption_mode == EncryptionMode::Mandatory
        && (config.encryption_flags_enabled & (SS_ENC_VIDEO | SS_ENC_AUDIO))
            != (SS_ENC_VIDEO | SS_ENC_AUDIO)
    {
        tracing::error!(
            "Rejecting client that cannot comply with mandatory encryption requirement"
        );
        return Err(AnnounceError::Forbidden);
    }

    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clients::AuthorizedClient;
    use crate::query::QueryArgs;
    use crate::stream_config::{ML_FF_FEC_STATUS, ML_FF_SESSION_ID_V1};

    const RIKEY: &str = "00112233445566778899AABBCCDDEEFF";

    fn launch_session(extra_query: &str) -> LaunchSession {
        let query: String =
            format!("rikey={RIKEY}&rikeyid=1&localAudioPlayMode=1&appid=1{extra_query}");
        let args: QueryArgs = QueryArgs::parse(&query);
        let client: AuthorizedClient = AuthorizedClient {
            name: "Phone".to_string(),
            cert_pem: "PEM".to_string(),
        };
        LaunchSession::from_query(1, true, &args, &client).expect("session")
    }

    fn video_capabilities() -> VideoCapabilities {
        VideoCapabilities {
            active_hevc_mode: 2,
            active_av1_mode: 2,
            ref_frames_invalidation: true,
            ..VideoCapabilities::default()
        }
    }

    fn moonlight_sdp(overrides: &[(&str, &str)], removals: &[&str]) -> String {
        let mut attributes: Vec<(String, String)> = vec![
            ("x-ml-general.featureFlags", "3"),
            ("x-ss-general.encryptionEnabled", "1"),
            ("x-ss-video[0].chromaSamplingType", "0"),
            ("x-nv-video[0].clientViewportWd", "1920"),
            ("x-nv-video[0].clientViewportHt", "1080"),
            ("x-nv-video[0].maxFPS", "60"),
            ("x-nv-video[0].packetSize", "1392"),
            ("x-nv-video[0].rateControlMode", "4"),
            ("x-nv-video[0].timeoutLengthMs", "7000"),
            ("x-nv-video[0].framesWithInvalidRefThreshold", "0"),
            ("x-nv-vqos[0].bw.minimumBitrateKbps", "20000"),
            ("x-nv-vqos[0].bw.maximumBitrateKbps", "20000"),
            ("x-ml-video.configuredBitrateKbps", "20000"),
            ("x-nv-vqos[0].fec.enable", "1"),
            ("x-nv-vqos[0].videoQualityScoreUpdateTime", "5000"),
            ("x-nv-vqos[0].qosTrafficType", "5"),
            ("x-nv-aqos.qosTrafficType", "4"),
            ("x-nv-general.featureFlags", "135"),
            ("x-nv-general.useReliableUdp", "1"),
            ("x-nv-video[0].videoEncoderSlicesPerFrame", "1"),
            ("x-nv-vqos[0].bitStreamFormat", "0"),
            ("x-nv-clientSupportHevc", "0"),
            ("x-nv-video[0].dynamicRangeMode", "0"),
            ("x-nv-video[0].maxNumReferenceFrames", "1"),
            ("x-nv-video[0].clientRefreshRateX100", "0"),
            ("x-nv-audio.surround.numChannels", "2"),
            ("x-nv-audio.surround.channelMask", "3"),
            ("x-nv-audio.surround.enable", "0"),
            ("x-nv-audio.surround.AudioQuality", "0"),
            ("x-nv-aqos.packetDuration", "5"),
            ("x-nv-video[0].encoderCscMode", "0"),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
        for (name, value) in overrides {
            match attributes.iter_mut().find(|(existing, _)| existing == name) {
                Some(entry) => entry.1 = (*value).to_string(),
                None => attributes.push(((*name).to_string(), (*value).to_string())),
            }
        }
        attributes.retain(|(name, _)| !removals.contains(&name.as_str()));

        let mut sdp: String = String::from(
            "v=0\r\no=android 0 14 IN IPv4 192.0.2.10\r\ns=NVIDIA Streaming Client\r\n",
        );
        for (name, value) in attributes {
            sdp.push_str(&format!("a={name}:{value} \r\n"));
        }
        sdp.push_str("t=0 0\r\nm=video 47998  \r\n");
        sdp
    }

    fn parse(
        sdp: &str,
        session: &LaunchSession,
        settings: &StreamSettings,
        video: &VideoCapabilities,
        mode: EncryptionMode,
        host_header: Option<&str>,
    ) -> Result<StreamConfig, AnnounceError> {
        parse_announce(
            sdp.as_bytes(),
            &AnnounceContext {
                session,
                host_header,
                settings,
                video,
                encryption_mode: mode,
            },
        )
    }

    fn parse_default(sdp: &str) -> Result<StreamConfig, AnnounceError> {
        parse(
            sdp,
            &launch_session(""),
            &StreamSettings::default(),
            &video_capabilities(),
            EncryptionMode::Never,
            None,
        )
    }

    #[test]
    fn describe_matches_the_code_for_a_default_host() {
        let video: VideoCapabilities = video_capabilities();
        let sdp: String = build_describe(&DescribeInput {
            platform_capabilities: 3,
            encryption_mode: EncryptionMode::Never,
            video: &video,
            surround_params: "",
        });
        assert_eq!(
            sdp,
            "a=x-ss-general.featureFlags:3\n\
             a=x-ss-general.encryptionSupported:5\n\
             a=x-ss-general.encryptionRequested:1\n\
             a=x-nv-video[0].refPicInvalidation:1\n\
             sprop-parameter-sets=AAAAAU\n\
             a=rtpmap:98 AV1/90000\n\
             a=fmtp:97 surround-params=21101\n\
             a=fmtp:97 surround-params=21101\n\
             a=fmtp:97 surround-params=642012453\n\
             a=fmtp:97 surround-params=660012345\n\
             a=fmtp:97 surround-params=85301245673\n\
             a=fmtp:97 surround-params=88001234567\n"
        );
    }

    #[test]
    fn describe_reflects_encryption_policy_codecs_and_custom_surround() {
        let video: VideoCapabilities = VideoCapabilities {
            active_hevc_mode: 1,
            active_av1_mode: 1,
            ref_frames_invalidation: false,
            ..VideoCapabilities::default()
        };
        let sdp: String = build_describe(&DescribeInput {
            platform_capabilities: 0,
            encryption_mode: EncryptionMode::Mandatory,
            video: &video,
            surround_params: "62401234",
        });
        assert!(sdp.starts_with(
            "a=x-ss-general.featureFlags:0\n\
             a=x-ss-general.encryptionSupported:7\n\
             a=x-ss-general.encryptionRequested:7\n\
             a=fmtp:97 surround-params=62401234\n\
             a=fmtp:97 surround-params=62401234\n"
        ));
        assert!(!sdp.contains("refPicInvalidation"));
        assert!(!sdp.contains("sprop-parameter-sets"));
        assert!(!sdp.contains("AV1"));

        let opportunistic: String = build_describe(&DescribeInput {
            platform_capabilities: 0,
            encryption_mode: EncryptionMode::Opportunistic,
            video: &video,
            surround_params: "",
        });
        assert!(opportunistic.contains("encryptionSupported:7\n"));
        assert!(opportunistic.contains("encryptionRequested:1\n"));
    }

    #[test]
    fn parses_a_moonlight_stereo_announce() {
        let config: StreamConfig = parse_default(&moonlight_sdp(&[], &[])).expect("parses");
        assert_eq!(config.video.width, 1920);
        assert_eq!(config.video.height, 1080);
        assert_eq!(config.video.framerate, 60);
        assert_eq!(config.video.framerate_x100, 0);
        assert_eq!(config.video.slices_per_frame, 1);
        assert_eq!(config.video.num_ref_frames, 1);
        assert_eq!(config.video.video_format, 0);
        assert_eq!(config.video.dynamic_range, 0);
        assert_eq!(config.video.chroma_sampling_type, 0);
        assert_eq!(config.video.enable_intra_refresh, 0);
        assert_eq!(config.video.encoder_csc_mode, 0);
        assert_eq!(config.packet_size, 1392);
        assert_eq!(config.min_required_fec_packets, 0);
        assert_eq!(
            config.ml_feature_flags,
            ML_FF_FEC_STATUS | ML_FF_SESSION_ID_V1
        );
        assert_eq!(config.control_protocol_type, 1);
        assert_eq!(config.audio_qos_type, 4);
        assert_eq!(config.video_qos_type, 5);
        assert_eq!(config.encryption_flags_enabled, SS_ENC_CONTROL_V2);
        assert_eq!(config.audio.channels, 2);
        assert_eq!(config.audio.mask, 3);
        assert_eq!(config.audio.packet_duration, 5);
        assert!(config.audio.flags.host_audio);
        assert!(!config.audio.flags.high_quality);
        assert!(!config.audio.flags.custom_surround_params);
        assert!(!config.audio.flags.continuous_audio);
    }

    #[test]
    fn configured_bitrate_is_adjusted_for_fec_audio_and_overhead() {
        let config: StreamConfig = parse_default(&moonlight_sdp(&[], &[])).expect("parses");
        let after_fec: i64 = (20000_f32 / (100.0_f32 / 80.0_f32)) as i64;
        assert_eq!(after_fec, 16000);
        let after_audio: i64 = after_fec - 192.min(after_fec / 5);
        let after_overhead: i64 = after_audio - 500.min(after_audio / 10);
        assert_eq!(after_overhead, 15308);
        assert_eq!(i64::from(config.video.bitrate), after_overhead);
    }

    #[test]
    fn zero_configured_bitrate_keeps_the_maximum_bitrate() {
        let sdp: String = moonlight_sdp(&[("x-ml-video.configuredBitrateKbps", "0")], &[]);
        let config: StreamConfig = parse_default(&sdp).expect("parses");
        assert_eq!(config.video.bitrate, 20000);
    }

    #[test]
    fn fec_percentage_above_eighty_skips_the_fec_adjustment() {
        let settings: StreamSettings = StreamSettings {
            fec_percentage: 90,
            ..StreamSettings::default()
        };
        let config: StreamConfig = parse(
            &moonlight_sdp(&[], &[]),
            &launch_session(""),
            &settings,
            &video_capabilities(),
            EncryptionMode::Never,
            None,
        )
        .expect("parses");
        let after_audio: i64 = 20000 - 192;
        let expected: i64 = after_audio - 500;
        assert_eq!(i64::from(config.video.bitrate), expected);
    }

    #[test]
    fn omitted_optional_attributes_use_sunshine_defaults() {
        let sdp: String = moonlight_sdp(
            &[],
            &[
                "x-ss-general.encryptionEnabled",
                "x-ss-video[0].chromaSamplingType",
                "x-nv-video[0].clientRefreshRateX100",
                "x-nv-video[0].encoderCscMode",
                "x-nv-vqos[0].bitStreamFormat",
                "x-nv-video[0].dynamicRangeMode",
                "x-nv-aqos.packetDuration",
                "x-nv-general.useReliableUdp",
                "x-nv-vqos[0].fec.minRequiredFecPackets",
                "x-ml-general.featureFlags",
                "x-nv-vqos[0].qosTrafficType",
                "x-nv-aqos.qosTrafficType",
                "x-nv-general.featureFlags",
                "x-ml-video.configuredBitrateKbps",
            ],
        );
        let config: StreamConfig = parse_default(&sdp).expect("parses");
        assert_eq!(config.audio.packet_duration, 5);
        assert_eq!(config.control_protocol_type, 1);
        assert_eq!(config.min_required_fec_packets, 0);
        assert_eq!(config.ml_feature_flags, 0);
        assert_eq!(config.video_qos_type, 5);
        assert_eq!(config.audio_qos_type, 4);
        assert_eq!(config.encryption_flags_enabled, 0);
        assert_eq!(config.video.bitrate, 20000);
        assert_eq!(config.video.framerate_x100, 0);
    }

    #[test]
    fn missing_required_attributes_are_bad_requests() {
        for required in [
            "x-nv-audio.surround.numChannels",
            "x-nv-audio.surround.channelMask",
            "x-nv-audio.surround.AudioQuality",
            "x-nv-video[0].packetSize",
            "x-nv-video[0].clientViewportHt",
            "x-nv-video[0].clientViewportWd",
            "x-nv-video[0].maxFPS",
            "x-nv-vqos[0].bw.maximumBitrateKbps",
            "x-nv-video[0].videoEncoderSlicesPerFrame",
            "x-nv-video[0].maxNumReferenceFrames",
        ] {
            let sdp: String = moonlight_sdp(&[], &[required]);
            assert_eq!(
                parse_default(&sdp),
                Err(AnnounceError::BadRequest),
                "{required}"
            );
        }
        assert_eq!(parse_default(""), Err(AnnounceError::BadRequest));
    }

    #[test]
    fn first_duplicate_attribute_wins_and_one_trailing_space_is_stripped() {
        let mut sdp: String = String::from("a=x-nv-video[0].maxFPS:90 \r\n");
        sdp.push_str(&moonlight_sdp(&[], &[]));
        let config: StreamConfig = parse_default(&sdp).expect("parses");
        assert_eq!(config.video.framerate, 90);
    }

    #[test]
    fn an_unterminated_last_line_is_dropped_like_sunshine() {
        let mut sdp: String = moonlight_sdp(&[], &[]);
        sdp.push_str("a=x-nv-video[0].maxFPS:144");
        let config: StreamConfig = parse_default(&sdp).expect("parses");
        assert_eq!(config.video.framerate, 60);
    }

    #[test]
    fn lines_without_a_colon_use_the_whole_line_as_value() {
        let args: HashMap<&str, &str> = collect_args("a=flag\r\n");
        assert_eq!(args.get("flag"), Some(&"a=flag"));
        let empty: HashMap<&str, &str> = collect_args("a=name:\r\n");
        assert_eq!(empty.get("name"), Some(&""));
    }

    #[test]
    fn framerate_x100_is_discarded_when_it_disagrees_with_the_framerate() {
        let sdp: String = moonlight_sdp(&[("x-nv-video[0].clientRefreshRateX100", "5994")], &[]);
        assert_eq!(
            parse_default(&sdp).expect("parses").video.framerate_x100,
            5994
        );
        let sdp: String = moonlight_sdp(&[("x-nv-video[0].clientRefreshRateX100", "12000")], &[]);
        assert_eq!(parse_default(&sdp).expect("parses").video.framerate_x100, 0);
        let sdp: String = moonlight_sdp(
            &[
                ("x-nv-video[0].clientRefreshRateX100", "6000"),
                ("x-nv-video[0].maxFPS", "0"),
            ],
            &[],
        );
        assert_eq!(parse_default(&sdp).expect("parses").video.framerate_x100, 0);
    }

    #[test]
    fn stereo_quality_follows_the_host_header() {
        let sdp: String = moonlight_sdp(&[], &[]);
        let run = |host: Option<&str>| {
            parse(
                &sdp,
                &launch_session(""),
                &StreamSettings::default(),
                &video_capabilities(),
                EncryptionMode::Never,
                host,
            )
            .expect("parses")
        };
        assert!(run(Some("192.0.2.10")).audio.flags.high_quality);
        assert!(!run(Some("0.0.0.0")).audio.flags.high_quality);
        assert!(!run(None).audio.flags.high_quality);
        let high: String = moonlight_sdp(&[("x-nv-audio.surround.AudioQuality", "1")], &[]);
        assert!(
            parse_default(&high)
                .expect("parses")
                .audio
                .flags
                .high_quality
        );
    }

    #[test]
    fn custom_surround_params_are_validated() {
        let surround: String = moonlight_sdp(
            &[
                ("x-nv-audio.surround.numChannels", "6"),
                ("x-nv-audio.surround.channelMask", "63"),
            ],
            &[],
        );
        let valid: StreamConfig = parse(
            &surround,
            &launch_session("&surroundParams=642012453"),
            &StreamSettings::default(),
            &video_capabilities(),
            EncryptionMode::Never,
            None,
        )
        .expect("parses");
        assert!(valid.audio.flags.custom_surround_params);
        assert_eq!(valid.audio.custom_stream_params.channel_count, 6);
        assert_eq!(valid.audio.custom_stream_params.streams, 4);
        assert_eq!(valid.audio.custom_stream_params.coupled_streams, 2);
        assert_eq!(
            &valid.audio.custom_stream_params.mapping[..6],
            &[0, 1, 2, 4, 5, 3]
        );

        for bad in ["642012456", "64201245", "752012453", "842012453"] {
            let query: String = format!("&surroundParams={bad}");
            let config: StreamConfig = parse(
                &surround,
                &launch_session(&query),
                &StreamSettings::default(),
                &video_capabilities(),
                EncryptionMode::Never,
                None,
            )
            .expect("parses");
            assert!(!config.audio.flags.custom_surround_params, "{bad}");
        }
    }

    #[test]
    fn continuous_audio_follows_the_launch_request() {
        let config: StreamConfig = parse(
            &moonlight_sdp(&[], &[]),
            &launch_session("&continuousAudio=1"),
            &StreamSettings::default(),
            &video_capabilities(),
            EncryptionMode::Never,
            None,
        )
        .expect("parses");
        assert!(config.audio.flags.continuous_audio);
    }

    #[test]
    fn packet_size_is_limited_by_the_configured_value() {
        let mut settings: StreamSettings = StreamSettings::default();
        let run = |settings: &StreamSettings| {
            parse(
                &moonlight_sdp(&[], &[]),
                &launch_session(""),
                settings,
                &video_capabilities(),
                EncryptionMode::Never,
                None,
            )
            .expect("parses")
            .packet_size
        };
        assert_eq!(run(&settings), 1392);
        settings.packet_size = 1000;
        assert_eq!(run(&settings), 1000);
        settings.packet_size = 1500;
        assert_eq!(run(&settings), 1392);
        settings.packet_size = 100;
        assert_eq!(run(&settings), 1392);
        settings.packet_size = 300;
        assert_eq!(run(&settings), 300);
    }

    #[test]
    fn codec_requests_are_checked_against_the_active_modes() {
        let hevc: String = moonlight_sdp(&[("x-nv-vqos[0].bitStreamFormat", "1")], &[]);
        let av1: String = moonlight_sdp(&[("x-nv-vqos[0].bitStreamFormat", "2")], &[]);
        let disabled: VideoCapabilities = VideoCapabilities {
            active_hevc_mode: 1,
            active_av1_mode: 1,
            ..VideoCapabilities::default()
        };
        let run = |sdp: &str, video: &VideoCapabilities| {
            parse(
                sdp,
                &launch_session(""),
                &StreamSettings::default(),
                video,
                EncryptionMode::Never,
                None,
            )
        };
        assert_eq!(run(&hevc, &disabled), Err(AnnounceError::BadRequest));
        assert_eq!(run(&av1, &disabled), Err(AnnounceError::BadRequest));
        assert_eq!(
            run(&hevc, &video_capabilities())
                .expect("hevc")
                .video
                .video_format,
            1
        );
        assert_eq!(
            run(&av1, &video_capabilities())
                .expect("av1")
                .video
                .video_format,
            2
        );
    }

    #[test]
    fn mandatory_encryption_requires_video_and_audio_encryption() {
        let run = |sdp: &str| {
            parse(
                sdp,
                &launch_session(""),
                &StreamSettings::default(),
                &video_capabilities(),
                EncryptionMode::Mandatory,
                None,
            )
        };
        assert_eq!(run(&moonlight_sdp(&[], &[])), Err(AnnounceError::Forbidden));
        let encrypted: String = moonlight_sdp(&[("x-ss-general.encryptionEnabled", "7")], &[]);
        assert!(run(&encrypted).is_ok());
        let legacy_audio: String = moonlight_sdp(
            &[
                ("x-ss-general.encryptionEnabled", "3"),
                ("x-nv-general.featureFlags", "167"),
            ],
            &[],
        );
        let video_only: String = moonlight_sdp(&[("x-ss-general.encryptionEnabled", "3")], &[]);
        assert_eq!(run(&video_only), Err(AnnounceError::Forbidden));
        assert!(run(&legacy_audio).is_ok());
    }

    #[test]
    fn legacy_feature_flag_enables_audio_encryption() {
        let sdp: String = moonlight_sdp(&[("x-nv-general.featureFlags", "167")], &[]);
        let config: StreamConfig = parse_default(&sdp).expect("parses");
        assert_ne!(config.encryption_flags_enabled & SS_ENC_AUDIO, 0);
        let none: String = moonlight_sdp(
            &[("x-nv-general.featureFlags", "7")],
            &[("x-ss-general.encryptionEnabled")],
        );
        let config: StreamConfig = parse_default(&none).expect("parses");
        assert_eq!(config.encryption_flags_enabled & SS_ENC_AUDIO, 0);
    }
}
