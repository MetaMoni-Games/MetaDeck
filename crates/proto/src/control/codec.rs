use std::fmt;

use tracing::{error, trace};

use crate::control::error::ControlError;
use crate::control::message::{CONTROL_HEADER_SIZE, ClientMessage, HostMessage};
use crate::control::packet_type;
use crate::crypto::{AES_BLOCK_SIZE, AES_KEY_SIZE, GCM_TAG_SIZE, GcmCipher, SS_ENC_CONTROL_V2};

pub const ENCRYPTED_CONTROL_PROTOCOL: i32 = 13;
pub const ENCRYPTED_HEADER_SIZE: usize = 8;
const SEQUENCE_SIZE: usize = 4;
const MIN_ENCRYPTED_LENGTH: usize = GCM_TAG_SIZE + SEQUENCE_SIZE + CONTROL_HEADER_SIZE;
const LEGACY_INPUT_LENGTH_PREFIX: usize = 4;

#[derive(Clone)]
pub struct ControlConfig {
    pub protocol_type: i32,
    pub encryption_flags: u32,
    pub key: [u8; AES_KEY_SIZE],
    pub legacy_input_iv: [u8; AES_BLOCK_SIZE],
}

impl fmt::Debug for ControlConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ControlConfig")
            .field("protocol_type", &self.protocol_type)
            .field("encryption_flags", &self.encryption_flags)
            .finish()
    }
}

pub struct ControlCodec {
    protocol_type: i32,
    control_v2: bool,
    cipher: GcmCipher,
    legacy_input_iv: [u8; AES_BLOCK_SIZE],
    sequence: u32,
}

impl ControlCodec {
    pub fn new(config: &ControlConfig) -> Self {
        Self {
            protocol_type: config.protocol_type,
            control_v2: config.encryption_flags & SS_ENC_CONTROL_V2 != 0,
            cipher: GcmCipher::new(&config.key),
            legacy_input_iv: config.legacy_input_iv,
            sequence: 0,
        }
    }

    pub fn is_encrypted(&self) -> bool {
        self.protocol_type == ENCRYPTED_CONTROL_PROTOCOL
    }

    pub fn next_sequence(&self) -> u32 {
        self.sequence
    }

    pub fn encode(&mut self, message: &HostMessage) -> Result<Vec<u8>, ControlError> {
        self.encode_plaintext(&message.to_plaintext())
    }

    pub fn encode_plaintext(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, ControlError> {
        if !self.is_encrypted() {
            return Ok(plaintext.to_vec());
        }

        let packet_length = plaintext.len() + GCM_TAG_SIZE + SEQUENCE_SIZE;
        let packet_length_field = u16::try_from(packet_length)
            .map_err(|_| ControlError::MessageTooLarge(plaintext.len()))?;

        let sequence = self.sequence;
        self.sequence = self.sequence.wrapping_add(1);

        let iv = if self.control_v2 {
            let mut iv = vec![0u8; 12];
            iv[..4].copy_from_slice(&sequence.to_le_bytes());
            iv[10] = b'H';
            iv[11] = b'C';
            iv
        } else {
            let mut iv = vec![0u8; AES_BLOCK_SIZE];
            iv[0] = sequence as u8;
            iv
        };

        let mut packet = Vec::with_capacity(ENCRYPTED_HEADER_SIZE + GCM_TAG_SIZE + plaintext.len());
        packet.extend_from_slice(&packet_type::ENCRYPTED.to_le_bytes());
        packet.extend_from_slice(&packet_length_field.to_le_bytes());
        packet.extend_from_slice(&sequence.to_le_bytes());
        packet.extend_from_slice(&[0u8; GCM_TAG_SIZE]);
        packet.extend_from_slice(plaintext);

        let tag = self
            .cipher
            .encrypt_detached(&iv, &mut packet[ENCRYPTED_HEADER_SIZE + GCM_TAG_SIZE..])?;
        packet[ENCRYPTED_HEADER_SIZE..ENCRYPTED_HEADER_SIZE + GCM_TAG_SIZE].copy_from_slice(&tag);
        Ok(packet)
    }

    pub fn decode(&mut self, packet: &[u8]) -> Result<ClientMessage, ControlError> {
        if packet.len() < 2 {
            return Err(ControlError::Truncated(packet.len()));
        }
        let message_type = u16::from_le_bytes([packet[0], packet[1]]);

        if self.is_encrypted() && message_type != packet_type::ENCRYPTED {
            error!(
                message_type = format_args!("{message_type:#06x}"),
                "Dropping unencrypted message on encrypted control stream"
            );
            return Err(ControlError::UnencryptedOnEncryptedStream(message_type));
        }

        match message_type {
            packet_type::ENCRYPTED => self.decode_encrypted(packet),
            packet_type::INPUT_DATA => self.decode_legacy_input(&packet[2..]),
            other => ClientMessage::parse(other, &packet[2..]),
        }
    }

    fn decode_encrypted(&mut self, packet: &[u8]) -> Result<ClientMessage, ControlError> {
        if packet.len() < ENCRYPTED_HEADER_SIZE {
            return Err(ControlError::Truncated(packet.len()));
        }
        let length = usize::from(u16::from_le_bytes([packet[2], packet[3]]));
        let sequence = u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]);

        if length < MIN_ENCRYPTED_LENGTH {
            return Err(ControlError::RuntEncryptedPacket(length));
        }

        let tagged_length = length - SEQUENCE_SIZE;
        let available = packet.len() - ENCRYPTED_HEADER_SIZE;
        if available < tagged_length {
            return Err(ControlError::EncryptedLengthExceedsPacket {
                declared: tagged_length,
                actual: available,
            });
        }
        let tagged = &packet[ENCRYPTED_HEADER_SIZE..ENCRYPTED_HEADER_SIZE + tagged_length];

        let iv = if self.control_v2 {
            let mut iv = vec![0u8; 12];
            iv[..4].copy_from_slice(&sequence.to_le_bytes());
            iv[10] = b'C';
            iv[11] = b'C';
            iv
        } else {
            let mut iv = vec![0u8; AES_BLOCK_SIZE];
            iv[0] = sequence as u8;
            iv
        };

        let (tag, ciphertext) = tagged.split_at(GCM_TAG_SIZE);
        let mut plaintext = ciphertext.to_vec();
        self.cipher
            .decrypt_detached(&iv, &mut plaintext, tag)
            .inspect_err(|_| error!("Failed to verify tag"))?;

        let inner_type = u16::from_le_bytes([plaintext[0], plaintext[1]]);
        trace!(
            inner_type = format_args!("{inner_type:#06x}"),
            sequence, "Decrypted control message"
        );

        match inner_type {
            packet_type::ENCRYPTED => {
                error!("Bad packet type [IDX_ENCRYPTED] found");
                Err(ControlError::NestedEncryption)
            }
            packet_type::INPUT_DATA => Ok(ClientMessage::InputData(plaintext.split_off(4))),
            other => ClientMessage::parse(other, &plaintext[4..]),
        }
    }

    fn decode_legacy_input(&mut self, payload: &[u8]) -> Result<ClientMessage, ControlError> {
        if payload.len() < LEGACY_INPUT_LENGTH_PREFIX {
            return Err(ControlError::Truncated(payload.len()));
        }
        let declared = i32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]);
        let available = payload.len() - LEGACY_INPUT_LENGTH_PREFIX;
        if declared < GCM_TAG_SIZE as i32 || declared as usize > available {
            return Err(ControlError::LegacyInputLength {
                declared: i64::from(declared),
                available,
            });
        }
        let tagged =
            &payload[LEGACY_INPUT_LENGTH_PREFIX..LEGACY_INPUT_LENGTH_PREFIX + declared as usize];

        let (tag, ciphertext) = tagged.split_at(GCM_TAG_SIZE);
        let mut plaintext = ciphertext.to_vec();
        self.cipher
            .decrypt_detached(&self.legacy_input_iv, &mut plaintext, tag)
            .inspect_err(|_| error!("Failed to verify tag"))?;

        if declared as usize >= GCM_TAG_SIZE + AES_BLOCK_SIZE {
            self.legacy_input_iv
                .copy_from_slice(&payload[payload.len() - AES_BLOCK_SIZE..]);
        }
        Ok(ClientMessage::InputData(plaintext))
    }
}
