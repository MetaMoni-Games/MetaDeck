use thiserror::Error;

use crate::crypto::CryptoError;

#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum AudioError {
    #[error("audio frame of {length} bytes does not fit the {capacity} byte shard buffer")]
    FrameTooLarge { length: usize, capacity: usize },
    #[error("audio packet encryption failed: {0}")]
    Encryption(#[from] CryptoError),
    #[error("Reed-Solomon encoder failure: {0}")]
    FecEncoder(fec_rs::Error),
}
