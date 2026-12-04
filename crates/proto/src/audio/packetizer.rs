use std::fmt;

use fec_rs::ReedSolomon;
use tracing::trace;

use crate::audio::error::AudioError;
use crate::audio::packets::AudioPackets;
use crate::crypto::{self, AES_BLOCK_SIZE, AES_KEY_SIZE};

pub const RTPA_DATA_SHARDS: usize = 4;
pub const RTPA_FEC_SHARDS: usize = 2;
pub const RTPA_TOTAL_SHARDS: usize = RTPA_DATA_SHARDS + RTPA_FEC_SHARDS;
pub const RTP_PAYLOAD_TYPE_AUDIO: u8 = 97;
pub const RTP_PAYLOAD_TYPE_FEC: u8 = 127;
pub const AUDIO_RTP_HEADER_SIZE: usize = 12;
pub const AUDIO_FEC_HEADER_SIZE: usize = 12;
pub const AUDIO_MAX_BLOCK_SIZE: usize = 2048;
pub const AUDIO_PARITY_MATRIX: [u8; 8] = [0x77, 0x40, 0x38, 0x0e, 0xc7, 0xa7, 0x0d, 0x6c];

const RTP_HEADER_FLAGS: u8 = 0x80;

#[derive(Clone)]
pub struct AudioConfig {
    pub key: [u8; AES_KEY_SIZE],
    pub session_iv: [u8; AES_BLOCK_SIZE],
    pub encrypt: bool,
    pub packet_duration: u32,
}

impl fmt::Debug for AudioConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AudioConfig")
            .field("encrypt", &self.encrypt)
            .field("packet_duration", &self.packet_duration)
            .finish()
    }
}

pub struct AudioPacketizer {
    key: [u8; AES_KEY_SIZE],
    key_id: u32,
    encrypt: bool,
    packet_duration: u32,
    sequence_number: u16,
    timestamp: u32,
    base_sequence_number: u16,
    base_timestamp: u32,
    shards: Vec<[u8; AUDIO_MAX_BLOCK_SIZE]>,
    encoder: ReedSolomon,
}

impl AudioPacketizer {
    pub fn new(config: &AudioConfig) -> Self {
        let mut encoder = ReedSolomon::new(RTPA_DATA_SHARDS, RTPA_FEC_SHARDS)
            .expect("4 data and 2 parity shards are within the Reed-Solomon limits");
        encoder
            .set_parity_matrix(&AUDIO_PARITY_MATRIX)
            .expect("the audio parity matrix has 2 rows of 4 coefficients");

        let key_id = u32::from_be_bytes(
            config.session_iv[..4]
                .try_into()
                .expect("the IV has at least 4 bytes"),
        );

        Self {
            key: config.key,
            key_id,
            encrypt: config.encrypt,
            packet_duration: config.packet_duration,
            sequence_number: 0,
            timestamp: 0,
            base_sequence_number: 0,
            base_timestamp: 0,
            shards: vec![[0u8; AUDIO_MAX_BLOCK_SIZE]; RTPA_TOTAL_SHARDS],
            encoder,
        }
    }

    pub fn sequence_number(&self) -> u16 {
        self.sequence_number
    }

    pub fn timestamp(&self) -> u32 {
        self.timestamp
    }

    pub fn packetize(&mut self, opus: &[u8], out: &mut AudioPackets) -> Result<(), AudioError> {
        let sequence_number = self.sequence_number;
        let timestamp = self.timestamp;
        let slot = usize::from(sequence_number) % RTPA_DATA_SHARDS;

        let shard = &mut self.shards[slot];
        let bytes = if self.encrypt {
            let mut iv = [0u8; AES_BLOCK_SIZE];
            let iv_head = self.key_id.wrapping_add(u32::from(sequence_number));
            iv[..4].copy_from_slice(&iv_head.to_be_bytes());
            crypto::cbc_encrypt(&self.key, &iv, opus, &mut shard[..])?
        } else {
            if opus.len() > AUDIO_MAX_BLOCK_SIZE {
                return Err(AudioError::FrameTooLarge {
                    length: opus.len(),
                    capacity: AUDIO_MAX_BLOCK_SIZE,
                });
            }
            shard[..opus.len()].copy_from_slice(opus);
            opus.len()
        };

        trace!(sequence_number, timestamp, bytes, "Audio packet encoded");

        out.data.clear();
        out.data.push(RTP_HEADER_FLAGS);
        out.data.push(RTP_PAYLOAD_TYPE_AUDIO);
        out.data.extend_from_slice(&sequence_number.to_be_bytes());
        out.data.extend_from_slice(&timestamp.to_be_bytes());
        out.data.extend_from_slice(&0u32.to_be_bytes());
        out.data.extend_from_slice(&shard[..bytes]);
        out.fec_count = 0;

        self.sequence_number = sequence_number.wrapping_add(1);
        self.timestamp = timestamp.wrapping_add(self.packet_duration);

        if usize::from(sequence_number) % RTPA_DATA_SHARDS == 0 {
            self.base_sequence_number = sequence_number;
            self.base_timestamp = timestamp;
        }

        if (usize::from(sequence_number) + 1) % RTPA_DATA_SHARDS == 0 {
            self.encode_parity(bytes, sequence_number, out)?;
        }
        Ok(())
    }

    fn encode_parity(
        &mut self,
        bytes: usize,
        sequence_number: u16,
        out: &mut AudioPackets,
    ) -> Result<(), AudioError> {
        let mut shards: Vec<&mut [u8]> = self
            .shards
            .iter_mut()
            .map(|shard| &mut shard[..bytes])
            .collect();
        self.encoder
            .encode(&mut shards)
            .map_err(AudioError::FecEncoder)?;

        for (index, packet) in out.fec.iter_mut().enumerate() {
            let fec_sequence = sequence_number.wrapping_add(index as u16 + 1);
            packet.clear();
            packet.push(RTP_HEADER_FLAGS);
            packet.push(RTP_PAYLOAD_TYPE_FEC);
            packet.extend_from_slice(&fec_sequence.to_be_bytes());
            packet.extend_from_slice(&0u32.to_be_bytes());
            packet.extend_from_slice(&0u32.to_be_bytes());

            packet.push(index as u8);
            packet.push(RTP_PAYLOAD_TYPE_AUDIO);
            packet.extend_from_slice(&self.base_sequence_number.to_be_bytes());
            packet.extend_from_slice(&self.base_timestamp.to_be_bytes());
            packet.extend_from_slice(&0u32.to_be_bytes());

            packet.extend_from_slice(shards[RTPA_DATA_SHARDS + index]);
            trace!(
                base_sequence_number = self.base_sequence_number,
                shard = index,
                "Audio FEC packet generated"
            );
        }
        out.fec_count = RTPA_FEC_SHARDS;
        Ok(())
    }
}
