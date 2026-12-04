use std::time::Duration;

pub const RTP_HEADER_SIZE: usize = 12;
pub const MAX_RTP_HEADER_SIZE: usize = 16;
pub const NV_VIDEO_PACKET_SIZE: usize = 16;
pub const VIDEO_PACKET_HEADER_SIZE: usize = 32;
pub const FRAME_HEADER_SIZE: usize = 8;
pub const ENC_PREFIX_SIZE: usize = 32;

pub const RTP_FLAGS: u8 = 0x80 | FLAG_EXTENSION;
pub const FLAG_EXTENSION: u8 = 0x10;
pub const FLAG_CONTAINS_PIC_DATA: u8 = 0x1;
pub const FLAG_EOF: u8 = 0x2;
pub const FLAG_SOF: u8 = 0x4;
pub const MULTI_FEC_FLAGS: u8 = 0x10;
pub const FRAME_HEADER_TYPE_SHORT: u8 = 0x01;

pub const MAX_FEC_BLOCKS: usize = 4;
pub const RS8_DATA_SHARDS_MAX: usize = 255;
pub const RTP_TICKS_PER_SECOND: u128 = 90_000;
pub const RATE_CONTROL_BITS_PER_SECOND: usize = 1_000_000_000 * 80 / 100;
pub const MAX_SEND_BATCH_PACKETS: usize = 64;
pub const MAX_SEND_BATCH_BYTES: usize = 64 * 1024;

pub const OFFSET_RTP_HEADER: usize = 0;
pub const OFFSET_RTP_SEQUENCE: usize = 2;
pub const OFFSET_RTP_TIMESTAMP: usize = 4;
pub const OFFSET_STREAM_PACKET_INDEX: usize = 16;
pub const OFFSET_FRAME_INDEX: usize = 20;
pub const OFFSET_FLAGS: usize = 24;
pub const OFFSET_EXTRA_FLAGS: usize = 25;
pub const OFFSET_MULTI_FEC_FLAGS: usize = 26;
pub const OFFSET_MULTI_FEC_BLOCKS: usize = 27;
pub const OFFSET_FEC_INFO: usize = 28;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameType {
    PFrame,
    Idr,
    PFrameAfterReferenceInvalidation,
}

impl FrameType {
    pub fn wire_value(self) -> u8 {
        match self {
            FrameType::PFrame => 1,
            FrameType::Idr => 2,
            FrameType::PFrameAfterReferenceInvalidation => 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub processing_latency: u16,
    pub frame_type: FrameType,
    pub last_payload_length: u16,
}

impl FrameHeader {
    pub fn to_bytes(self) -> [u8; FRAME_HEADER_SIZE] {
        let mut bytes = [0u8; FRAME_HEADER_SIZE];
        bytes[0] = FRAME_HEADER_TYPE_SHORT;
        bytes[1..3].copy_from_slice(&self.processing_latency.to_le_bytes());
        bytes[3] = self.frame_type.wire_value();
        bytes[4..6].copy_from_slice(&self.last_payload_length.to_le_bytes());
        bytes
    }
}

pub fn last_payload_length(payload_size: usize, packet_size: usize) -> u16 {
    let payload_block = packet_size - NV_VIDEO_PACKET_SIZE;
    let remainder = (payload_size + FRAME_HEADER_SIZE) % payload_block;
    if remainder == 0 {
        payload_block as u16
    } else {
        remainder as u16
    }
}

pub fn processing_latency(elapsed: Option<Duration>) -> u16 {
    match elapsed {
        Some(duration) => {
            let micros = duration.as_micros();
            ((micros + 50) / 100).min(u128::from(u16::MAX)) as u16
        }
        None => 0,
    }
}

pub fn rtp_timestamp(elapsed: Duration) -> u32 {
    let numerator = elapsed.as_nanos() * RTP_TICKS_PER_SECOND;
    let denominator = 1_000_000_000u128;
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    let twice = remainder * 2;
    let rounded = if twice > denominator || (twice == denominator && quotient % 2 == 1) {
        quotient + 1
    } else {
        quotient
    };
    rounded as u32
}

pub fn packets_per_millisecond(block_size: usize) -> usize {
    RATE_CONTROL_BITS_PER_SECOND / 1000 / block_size / 8
}

pub fn send_batch_size(block_size: usize) -> usize {
    MAX_SEND_BATCH_PACKETS.min(MAX_SEND_BATCH_BYTES / block_size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_header_layout_matches_short_header() {
        let header = FrameHeader {
            processing_latency: 0x1234,
            frame_type: FrameType::PFrameAfterReferenceInvalidation,
            last_payload_length: 0xabcd,
        };
        assert_eq!(header.to_bytes(), [0x01, 0x34, 0x12, 5, 0xcd, 0xab, 0, 0]);
    }

    #[test]
    fn frame_type_wire_values() {
        assert_eq!(FrameType::PFrame.wire_value(), 1);
        assert_eq!(FrameType::Idr.wire_value(), 2);
        assert_eq!(FrameType::PFrameAfterReferenceInvalidation.wire_value(), 5);
    }

    #[test]
    fn last_payload_length_uses_full_block_when_exact() {
        assert_eq!(last_payload_length(100 - 8, 116), 100);
        assert_eq!(last_payload_length(100 - 8 + 5, 116), 5);
        assert_eq!(last_payload_length(0, 1392), 8);
    }

    #[test]
    fn processing_latency_rounds_to_tenths_of_a_millisecond() {
        assert_eq!(processing_latency(None), 0);
        assert_eq!(processing_latency(Some(Duration::from_micros(0))), 0);
        assert_eq!(processing_latency(Some(Duration::from_micros(49))), 0);
        assert_eq!(processing_latency(Some(Duration::from_micros(50))), 1);
        assert_eq!(processing_latency(Some(Duration::from_micros(1_000))), 10);
        assert_eq!(processing_latency(Some(Duration::from_secs(60))), u16::MAX);
    }

    #[test]
    fn rtp_timestamp_uses_a_90_khz_clock_with_round_half_even() {
        assert_eq!(rtp_timestamp(Duration::from_secs(1)), 90_000);
        assert_eq!(rtp_timestamp(Duration::from_millis(1)), 90);
        assert_eq!(rtp_timestamp(Duration::from_nanos(5_555)), 0);
        assert_eq!(rtp_timestamp(Duration::from_nanos(5_556)), 1);
        assert_eq!(rtp_timestamp(Duration::from_nanos(16_666_667)), 1_500);
        assert_eq!(rtp_timestamp(Duration::from_nanos(50_000)), 4);
        assert_eq!(rtp_timestamp(Duration::from_nanos(150_000)), 14);
    }

    #[test]
    fn pacing_helpers_follow_sunshine_formulas() {
        assert_eq!(packets_per_millisecond(1472), 67);
        assert_eq!(send_batch_size(1472), 44);
        assert_eq!(send_batch_size(116), 64);
        assert_eq!(send_batch_size(500), 64);
        assert_eq!(send_batch_size(2000), 32);
    }
}
