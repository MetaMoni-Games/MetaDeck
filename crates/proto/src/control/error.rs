use thiserror::Error;

use crate::crypto::CryptoError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ControlError {
    #[error("control packet of {0} bytes is shorter than its header")]
    Truncated(usize),
    #[error("unencrypted message type {0:#06x} on an encrypted control stream")]
    UnencryptedOnEncryptedStream(u16),
    #[error("runt encrypted control packet, declared length {0}")]
    RuntEncryptedPacket(usize),
    #[error("encrypted control packet declares {declared} bytes but only {actual} are present")]
    EncryptedLengthExceedsPacket { declared: usize, actual: usize },
    #[error("encrypted control message contains another encrypted envelope")]
    NestedEncryption,
    #[error("control message {packet_type:#06x} needs {expected} payload bytes, got {actual}")]
    PayloadTooShort {
        packet_type: u16,
        expected: usize,
        actual: usize,
    },
    #[error("legacy input packet declares {declared} ciphertext bytes, {available} available")]
    LegacyInputLength { declared: i64, available: usize },
    #[error("control message of {0} bytes does not fit the 16 bit length field")]
    MessageTooLarge(usize),
    #[error("control stream cryptography failed: {0}")]
    Crypto(#[from] CryptoError),
}
