pub const SAMPLE_RATE: i32 = 48000;
pub const MAX_STREAM_CHANNELS: usize = 8;

pub mod speaker {
    pub const FRONT_LEFT: u8 = 0;
    pub const FRONT_RIGHT: u8 = 1;
    pub const FRONT_CENTER: u8 = 2;
    pub const LOW_FREQUENCY: u8 = 3;
    pub const BACK_LEFT: u8 = 4;
    pub const BACK_RIGHT: u8 = 5;
    pub const SIDE_LEFT: u8 = 6;
    pub const SIDE_RIGHT: u8 = 7;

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamConfigId {
    Stereo,
    HighStereo,
    Surround51,
    HighSurround51,
    Surround71,
    HighSurround71,
}

impl StreamConfigId {
    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioQuality {
    Normal,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpusStreamConfig {
    pub sample_rate: i32,
    pub channel_count: usize,
    pub streams: usize,
    pub coupled_streams: usize,
    pub mapping: [u8; MAX_STREAM_CHANNELS],
    pub bitrate: i32,
}

impl OpusStreamConfig {
    pub fn mapping(&self) -> &[u8] {
        &self.mapping[..self.channel_count.min(MAX_STREAM_CHANNELS)]
    }
}

const fn pad_mapping<const N: usize>(mapping: [u8; N]) -> [u8; MAX_STREAM_CHANNELS] {
    let mut padded = [0u8; MAX_STREAM_CHANNELS];
    let mut index = 0;
    while index < N {
        padded[index] = mapping[index];
        index += 1;
    }
    padded
}

pub const STREAM_CONFIGS: [OpusStreamConfig; 6] = [
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 2,
        streams: 1,
        coupled_streams: 1,
        mapping: pad_mapping(speaker::MAP_STEREO),
        bitrate: 96000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 2,
        streams: 1,
        coupled_streams: 1,
        mapping: pad_mapping(speaker::MAP_STEREO),
        bitrate: 512000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 6,
        streams: 4,
        coupled_streams: 2,
        mapping: pad_mapping(speaker::MAP_SURROUND51),
        bitrate: 256000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 6,
        streams: 6,
        coupled_streams: 0,
        mapping: pad_mapping(speaker::MAP_SURROUND51),
        bitrate: 1536000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 8,
        streams: 5,
        coupled_streams: 3,
        mapping: pad_mapping(speaker::MAP_SURROUND71),
        bitrate: 450000,
    },
    OpusStreamConfig {
        sample_rate: SAMPLE_RATE,
        channel_count: 8,
        streams: 8,
        coupled_streams: 0,
        mapping: pad_mapping(speaker::MAP_SURROUND71),
        bitrate: 2048000,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamParams {
    pub channel_count: usize,
    pub streams: usize,
    pub coupled_streams: usize,
    pub mapping: [u8; MAX_STREAM_CHANNELS],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioFlags {
    pub high_quality: bool,
    pub host_audio: bool,
    pub continuous_audio: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioConfig {
    pub packet_duration_ms: i32,
    pub channels: i32,
    pub mask: i32,
    pub custom_surround_params: Option<StreamParams>,
    pub flags: AudioFlags,
}

pub fn map_stream(channels: i32, quality: AudioQuality) -> StreamConfigId {
    let high = quality == AudioQuality::High;
    match channels {
        2 if high => StreamConfigId::HighStereo,
        2 => StreamConfigId::Stereo,
        6 if high => StreamConfigId::HighSurround51,
        6 => StreamConfigId::Surround51,
        8 if high => StreamConfigId::HighSurround71,
        8 => StreamConfigId::Surround71,
        _ => StreamConfigId::Stereo,
    }
}

pub fn apply_surround_params(stream: &mut OpusStreamConfig, params: &StreamParams) {
    stream.channel_count = params.channel_count;
    stream.streams = params.streams;
    stream.coupled_streams = params.coupled_streams;
    stream.mapping = params.mapping;
}

pub fn resolve_stream_config(config: &AudioConfig) -> OpusStreamConfig {
    let quality = if config.flags.high_quality {
        AudioQuality::High
    } else {
        AudioQuality::Normal
    };
    let mut stream = STREAM_CONFIGS[map_stream(config.channels, quality).index()];
    if let Some(params) = &config.custom_surround_params {
        apply_surround_params(&mut stream, params);
    }
    stream
}

pub fn frame_size(packet_duration_ms: i32, sample_rate: i32) -> i32 {
    packet_duration_ms * sample_rate / 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(channels: i32, high_quality: bool) -> AudioConfig {
        AudioConfig {
            packet_duration_ms: 5,
            channels,
            mask: 0,
            custom_surround_params: None,
            flags: AudioFlags {
                high_quality,
                ..AudioFlags::default()
            },
        }
    }

    #[test]
    fn stream_config_table_matches_sunshine() {
        let expected: [(usize, usize, usize, i32); 6] = [
            (2, 1, 1, 96000),
            (2, 1, 1, 512000),
            (6, 4, 2, 256000),
            (6, 6, 0, 1536000),
            (8, 5, 3, 450000),
            (8, 8, 0, 2048000),
        ];
        for (index, (channels, streams, coupled, bitrate)) in expected.iter().enumerate() {
            let entry = &STREAM_CONFIGS[index];
            assert_eq!(entry.sample_rate, 48000);
            assert_eq!(entry.channel_count, *channels);
            assert_eq!(entry.streams, *streams);
            assert_eq!(entry.coupled_streams, *coupled);
            assert_eq!(entry.bitrate, *bitrate);
            assert_eq!(entry.mapping().len(), *channels);
        }
    }

    #[test]
    fn stream_config_ids_index_the_table_in_declaration_order() {
        assert_eq!(StreamConfigId::Stereo.index(), 0);
        assert_eq!(StreamConfigId::HighStereo.index(), 1);
        assert_eq!(StreamConfigId::Surround51.index(), 2);
        assert_eq!(StreamConfigId::HighSurround51.index(), 3);
        assert_eq!(StreamConfigId::Surround71.index(), 4);
        assert_eq!(StreamConfigId::HighSurround71.index(), 5);
    }

    #[test]
    fn mappings_follow_moonlight_speaker_order() {
        assert_eq!(STREAM_CONFIGS[0].mapping(), &[0, 1]);
        assert_eq!(STREAM_CONFIGS[2].mapping(), &[0, 1, 2, 3, 4, 5]);
        assert_eq!(STREAM_CONFIGS[5].mapping(), &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(speaker::MAP_SURROUND71[6], speaker::SIDE_LEFT);
        assert_eq!(speaker::MAP_SURROUND71[7], speaker::SIDE_RIGHT);
    }

    #[test]
    fn map_stream_selects_quality_tier() {
        assert_eq!(map_stream(2, AudioQuality::Normal), StreamConfigId::Stereo);
        assert_eq!(
            map_stream(2, AudioQuality::High),
            StreamConfigId::HighStereo
        );
        assert_eq!(
            map_stream(6, AudioQuality::Normal),
            StreamConfigId::Surround51
        );
        assert_eq!(
            map_stream(6, AudioQuality::High),
            StreamConfigId::HighSurround51
        );
        assert_eq!(
            map_stream(8, AudioQuality::Normal),
            StreamConfigId::Surround71
        );
        assert_eq!(
            map_stream(8, AudioQuality::High),
            StreamConfigId::HighSurround71
        );
    }

    #[test]
    fn map_stream_unknown_channel_count_falls_back_to_normal_stereo() {
        assert_eq!(map_stream(4, AudioQuality::High), StreamConfigId::Stereo);
        assert_eq!(map_stream(0, AudioQuality::Normal), StreamConfigId::Stereo);
        assert_eq!(map_stream(7, AudioQuality::High), StreamConfigId::Stereo);
    }

    #[test]
    fn custom_surround_params_replace_layout_but_keep_bitrate() {
        let params = StreamParams {
            channel_count: 6,
            streams: 4,
            coupled_streams: 2,
            mapping: pad_mapping([0, 1, 4, 5, 2, 3]),
        };
        let mut audio = config(6, false);
        audio.custom_surround_params = Some(params);
        let stream = resolve_stream_config(&audio);
        assert_eq!(stream.mapping(), &[0, 1, 4, 5, 2, 3]);
        assert_eq!(stream.streams, 4);
        assert_eq!(stream.coupled_streams, 2);
        assert_eq!(stream.bitrate, 256000);
        assert_eq!(stream.sample_rate, 48000);
    }

    #[test]
    fn custom_params_for_eight_channels_use_all_mapping_slots() {
        let params = StreamParams {
            channel_count: 8,
            streams: 6,
            coupled_streams: 2,
            mapping: [0, 1, 4, 5, 2, 3, 6, 7],
        };
        let mut audio = config(8, false);
        audio.custom_surround_params = Some(params);
        let stream = resolve_stream_config(&audio);
        assert_eq!(stream.mapping(), &[0, 1, 4, 5, 2, 3, 6, 7]);
        assert_eq!(stream.bitrate, 450000);
    }

    #[test]
    fn resolve_without_custom_params_uses_table_entry() {
        assert_eq!(resolve_stream_config(&config(2, true)), STREAM_CONFIGS[1]);
        assert_eq!(resolve_stream_config(&config(8, false)), STREAM_CONFIGS[4]);
    }

    #[test]
    fn frame_size_scales_packet_duration() {
        assert_eq!(frame_size(5, 48000), 240);
        assert_eq!(frame_size(10, 48000), 480);
        assert_eq!(frame_size(20, 48000), 960);
    }
}
