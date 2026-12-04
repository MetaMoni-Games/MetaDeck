use std::ffi::CStr;
use std::fmt;
use std::ptr::NonNull;

use audiopus_sys::{
    OPUS_APPLICATION_RESTRICTED_LOWDELAY, OPUS_OK, OPUS_SET_BITRATE_REQUEST, OPUS_SET_VBR_REQUEST,
    OpusMSEncoder, opus_multistream_encode_float, opus_multistream_encoder_create,
    opus_multistream_encoder_ctl, opus_multistream_encoder_destroy, opus_strerror,
};

use crate::audio_config::OpusStreamConfig;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpusError {
    pub code: i32,
    pub message: String,
}

impl fmt::Display for OpusError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for OpusError {}

fn error_from_code(code: i32) -> OpusError {
    let raw = unsafe { opus_strerror(code) };
    let message = if raw.is_null() {
        String::from("unknown opus error")
    } else {
        unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned()
    };
    OpusError { code, message }
}

fn usage_error(message: &str) -> OpusError {
    OpusError {
        code: -1,
        message: message.to_owned(),
    }
}

pub struct OpusMultistreamEncoder {
    raw: NonNull<OpusMSEncoder>,
    channel_count: usize,
}

unsafe impl Send for OpusMultistreamEncoder {}

impl OpusMultistreamEncoder {
    pub fn new(stream: &OpusStreamConfig) -> Result<Self, OpusError> {
        let mapping = stream.mapping();
        if mapping.len() != stream.channel_count {
            return Err(usage_error(
                "channel mapping length differs from channel count",
            ));
        }
        let mut error_code: i32 = OPUS_OK;
        let raw = unsafe {
            opus_multistream_encoder_create(
                stream.sample_rate,
                stream.channel_count as i32,
                stream.streams as i32,
                stream.coupled_streams as i32,
                mapping.as_ptr(),
                OPUS_APPLICATION_RESTRICTED_LOWDELAY,
                &mut error_code,
            )
        };
        let Some(raw) = NonNull::new(raw) else {
            return Err(error_from_code(error_code));
        };
        if error_code != OPUS_OK {
            unsafe { opus_multistream_encoder_destroy(raw.as_ptr()) };
            return Err(error_from_code(error_code));
        }

        let encoder = Self {
            raw,
            channel_count: stream.channel_count,
        };
        encoder.set_option(OPUS_SET_BITRATE_REQUEST, stream.bitrate, "bitrate");
        encoder.set_option(OPUS_SET_VBR_REQUEST, 0, "vbr");
        tracing::info!(
            "Opus initialized: {} kHz, {} channels, {} kbps (total), LOWDELAY",
            stream.sample_rate / 1000,
            stream.channel_count,
            stream.bitrate / 1000
        );
        Ok(encoder)
    }

    fn set_option(&self, request: i32, value: i32, name: &str) {
        let status = unsafe { opus_multistream_encoder_ctl(self.raw.as_ptr(), request, value) };
        if status != OPUS_OK {
            tracing::warn!("Couldn't set Opus {}: {}", name, error_from_code(status));
        }
    }

    pub fn channel_count(&self) -> usize {
        self.channel_count
    }

    pub fn encode_float(
        &mut self,
        pcm: &[f32],
        frame_size: usize,
        out: &mut [u8],
    ) -> Result<usize, OpusError> {
        if pcm.len() < frame_size * self.channel_count {
            return Err(usage_error(
                "pcm buffer shorter than frame size times channel count",
            ));
        }
        let bytes = unsafe {
            opus_multistream_encode_float(
                self.raw.as_ptr(),
                pcm.as_ptr(),
                frame_size as i32,
                out.as_mut_ptr(),
                out.len() as i32,
            )
        };
        if bytes < 0 {
            return Err(error_from_code(bytes));
        }
        Ok(bytes as usize)
    }
}

impl Drop for OpusMultistreamEncoder {
    fn drop(&mut self) {
        unsafe { opus_multistream_encoder_destroy(self.raw.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_config::{
        AudioConfig, AudioFlags, STREAM_CONFIGS, StreamParams, frame_size, resolve_stream_config,
    };

    const PACKET_CAPACITY: usize = 1400;

    fn encode_silence(stream: &OpusStreamConfig, packet_duration_ms: i32) -> usize {
        let mut encoder = OpusMultistreamEncoder::new(stream).expect("encoder must be created");
        let frame = frame_size(packet_duration_ms, stream.sample_rate) as usize;
        let pcm = vec![0.0f32; frame * stream.channel_count];
        let mut packet = vec![0u8; PACKET_CAPACITY];
        encoder
            .encode_float(&pcm, frame, &mut packet)
            .expect("silence must encode")
    }

    #[test]
    fn every_table_entry_encodes_five_millisecond_silence() {
        for stream in &STREAM_CONFIGS {
            let bytes = encode_silence(stream, 5);
            assert!(bytes > 0, "empty packet for {stream:?}");
            assert!(bytes <= PACKET_CAPACITY, "packet too large for {stream:?}");
        }
    }

    #[test]
    fn every_table_entry_encodes_ten_millisecond_silence() {
        for stream in &STREAM_CONFIGS {
            let bytes = encode_silence(stream, 10);
            assert!(
                bytes > 0 && bytes <= PACKET_CAPACITY,
                "bad packet size for {stream:?}"
            );
        }
    }

    #[test]
    fn custom_surround_layout_encodes() {
        let params = StreamParams {
            channel_count: 6,
            streams: 4,
            coupled_streams: 2,
            mapping: [0, 1, 4, 5, 2, 3, 0, 0],
        };
        let config = AudioConfig {
            packet_duration_ms: 5,
            channels: 6,
            mask: 0x3F,
            custom_surround_params: Some(params),
            flags: AudioFlags::default(),
        };
        let stream = resolve_stream_config(&config);
        assert!(encode_silence(&stream, 5) > 0);
    }

    #[test]
    fn constant_bitrate_keeps_packet_sizes_stable() {
        let stream = STREAM_CONFIGS[0];
        let mut encoder = OpusMultistreamEncoder::new(&stream).expect("encoder must be created");
        let frame = 240usize;
        let mut packet = vec![0u8; PACKET_CAPACITY];
        let mut sizes = Vec::new();
        for step in 0..20 {
            let pcm: Vec<f32> = (0..frame * 2)
                .map(|index| ((index + step * 7) as f32 * 0.05).sin() * 0.5)
                .collect();
            sizes.push(
                encoder
                    .encode_float(&pcm, frame, &mut packet)
                    .expect("tone must encode"),
            );
        }
        let expected = (stream.bitrate as usize / 8) * 5 / 1000;
        for size in sizes {
            assert!(
                size.abs_diff(expected) <= 2,
                "size {size} far from CBR size {expected}"
            );
        }
    }

    #[test]
    fn short_pcm_buffer_is_rejected() {
        let mut encoder =
            OpusMultistreamEncoder::new(&STREAM_CONFIGS[0]).expect("encoder must be created");
        let mut packet = vec![0u8; PACKET_CAPACITY];
        let error = encoder
            .encode_float(&[0.0; 10], 240, &mut packet)
            .expect_err("too short");
        assert_eq!(error.code, -1);
    }

    #[test]
    fn invalid_layout_reports_opus_error() {
        let mut bad = STREAM_CONFIGS[0];
        bad.coupled_streams = 2;
        let error = OpusMultistreamEncoder::new(&bad)
            .err()
            .expect("layout must be rejected");
        assert!(error.code < 0);
    }

    #[test]
    fn mismatched_mapping_length_is_rejected() {
        let mut bad = STREAM_CONFIGS[0];
        bad.channel_count = 9;
        assert!(OpusMultistreamEncoder::new(&bad).is_err());
    }
}
