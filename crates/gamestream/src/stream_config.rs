pub const SS_ENC_CONTROL_V2: u32 = 0x01;
pub const SS_ENC_VIDEO: u32 = 0x02;
pub const SS_ENC_AUDIO: u32 = 0x04;

pub const ML_FF_FEC_STATUS: i32 = 0x01;
pub const ML_FF_SESSION_ID_V1: i32 = 0x02;

pub const MAX_SPEAKERS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
    Av1,
}

impl VideoCodec {
    pub fn from_video_format(video_format: i32) -> Self {
        match video_format {
            0 => Self::H264,
            1 => Self::Hevc,
            2 => Self::Av1,
            other => {
                tracing::error!("Unknown video format {other}, falling back to H.264");
                Self::H264
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SurroundParams {
    pub channel_count: i32,
    pub streams: i32,
    pub coupled_streams: i32,
    pub mapping: [u8; MAX_SPEAKERS],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AudioFlags {
    pub high_quality: bool,
    pub host_audio: bool,
    pub custom_surround_params: bool,
    pub continuous_audio: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct AudioConfig {
    pub packet_duration: i32,
    pub channels: i32,
    pub mask: i32,
    pub custom_stream_params: SurroundParams,
    pub flags: AudioFlags,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct VideoConfig {
    pub width: i32,
    pub height: i32,
    pub framerate: i32,
    pub framerate_x100: i32,
    pub bitrate: i32,
    pub slices_per_frame: i32,
    pub num_ref_frames: i32,
    pub encoder_csc_mode: i32,
    pub video_format: i32,
    pub dynamic_range: i32,
    pub chroma_sampling_type: i32,
    pub enable_intra_refresh: i32,
}

impl VideoConfig {
    pub fn codec(&self) -> VideoCodec {
        VideoCodec::from_video_format(self.video_format)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct StreamConfig {
    pub audio: AudioConfig,
    pub video: VideoConfig,
    pub packet_size: i32,
    pub min_required_fec_packets: i32,
    pub ml_feature_flags: i32,
    pub control_protocol_type: i32,
    pub audio_qos_type: i32,
    pub video_qos_type: i32,
    pub encryption_flags_enabled: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpusStreamConfig {
    pub sample_rate: i32,
    pub channel_count: i32,
    pub streams: i32,
    pub coupled_streams: i32,
    pub mapping: &'static [u8],
    pub bitrate: i32,
}

pub const SAMPLE_RATE: i32 = 48000;

const FRONT_LEFT: u8 = 0;
const FRONT_RIGHT: u8 = 1;
const FRONT_CENTER: u8 = 2;
const LOW_FREQUENCY: u8 = 3;
const BACK_LEFT: u8 = 4;
const BACK_RIGHT: u8 = 5;
const SIDE_LEFT: u8 = 6;
const SIDE_RIGHT: u8 = 7;

pub const MAP_STEREO: [u8; 2] = [FRONT_LEFT, FRONT_RIGHT];
pub const MAP_SURROUND51: [u8; 6] = [
    FRONT_LEFT,
    FRONT_RIGHT,
    FRONT_CENTER,
    LOW_FREQUENCY,
    BACK_LEFT,
    BACK_RIGHT,
];
pub const MAP_SURROUND71: [u8; 8] = [
    FRONT_LEFT,
    FRONT_RIGHT,
    FRONT_CENTER,
    LOW_FREQUENCY,
    BACK_LEFT,
    BACK_RIGHT,
    SIDE_LEFT,
    SIDE_RIGHT,
];

pub const STREAM_CONFIG_STEREO: usize = 0;
pub const STREAM_CONFIG_HIGH_STEREO: usize = 1;
pub const STREAM_CONFIG_SURROUND51: usize = 2;
pub const STREAM_CONFIG_HIGH_SURROUND51: usize = 3;
pub const STREAM_CONFIG_SURROUND71: usize = 4;
pub const STREAM_CONFIG_HIGH_SURROUND71: usize = 5;
pub const MAX_STREAM_CONFIG: usize = 6;

pub const STREAM_CONFIGS: [OpusStreamConfig; MAX_STREAM_CONFIG] = [
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 2,
        streams: 1,
        coupled_streams: 1,
        mapping: &MAP_STEREO,
        bitrate: 96000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 2,
        streams: 1,
        coupled_streams: 1,
        mapping: &MAP_STEREO,
        bitrate: 512000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 6,
        streams: 4,
        coupled_streams: 2,
        mapping: &MAP_SURROUND51,
        bitrate: 256000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 6,
        streams: 6,
        coupled_streams: 0,
        mapping: &MAP_SURROUND51,
        bitrate: 1536000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 8,
        streams: 5,
        coupled_streams: 3,
        mapping: &MAP_SURROUND71,
        bitrate: 450000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 8,
        streams: 8,
        coupled_streams: 0,
        mapping: &MAP_SURROUND71,
        bitrate: 2048000,
    },
];

pub fn map_stream(channels: i32, quality: bool) -> usize {
    let high_quality_offset: usize = usize::from(quality);
    match channels {
        2 => STREAM_CONFIG_STEREO + high_quality_offset,
        6 => STREAM_CONFIG_SURROUND51 + high_quality_offset,
        8 => STREAM_CONFIG_SURROUND71 + high_quality_offset,
        _ => STREAM_CONFIG_STEREO,
    }
}

pub fn effective_opus_config(config: &AudioConfig) -> OpusStreamConfig {
    let index: usize = map_stream(config.channels, config.flags.high_quality);
    STREAM_CONFIGS[index]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opus_layouts_match_sunshine_audio_cpp() {
        assert_eq!(STREAM_CONFIGS[STREAM_CONFIG_STEREO].bitrate, 96000);
        assert_eq!(STREAM_CONFIGS[STREAM_CONFIG_HIGH_STEREO].bitrate, 512000);
        let surround51 = STREAM_CONFIGS[STREAM_CONFIG_SURROUND51];
        assert_eq!(
            (
                surround51.channel_count,
                surround51.streams,
                surround51.coupled_streams
            ),
            (6, 4, 2)
        );
        let high71 = STREAM_CONFIGS[STREAM_CONFIG_HIGH_SURROUND71];
        assert_eq!(
            (high71.channel_count, high71.streams, high71.coupled_streams),
            (8, 8, 0)
        );
        assert_eq!(high71.bitrate, 2048000);
        assert_eq!(MAP_SURROUND71, [0, 1, 2, 3, 4, 5, 6, 7]);
    }

    #[test]
    fn map_stream_selects_by_channels_and_quality() {
        assert_eq!(map_stream(2, false), STREAM_CONFIG_STEREO);
        assert_eq!(map_stream(2, true), STREAM_CONFIG_HIGH_STEREO);
        assert_eq!(map_stream(6, false), STREAM_CONFIG_SURROUND51);
        assert_eq!(map_stream(6, true), STREAM_CONFIG_HIGH_SURROUND51);
        assert_eq!(map_stream(8, false), STREAM_CONFIG_SURROUND71);
        assert_eq!(map_stream(8, true), STREAM_CONFIG_HIGH_SURROUND71);
        assert_eq!(map_stream(4, true), STREAM_CONFIG_STEREO);
    }

    #[test]
    fn unknown_video_formats_fall_back_to_h264() {
        assert_eq!(VideoCodec::from_video_format(0), VideoCodec::H264);
        assert_eq!(VideoCodec::from_video_format(1), VideoCodec::Hevc);
        assert_eq!(VideoCodec::from_video_format(2), VideoCodec::Av1);
        assert_eq!(VideoCodec::from_video_format(9), VideoCodec::H264);
    }
}
