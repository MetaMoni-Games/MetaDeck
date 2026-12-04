use thiserror::Error;

use crate::crypto::CryptoError;

#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum VideoError {
    #[error("packet size {0} is outside 17..=65535")]
    PacketSizeOutOfRange(usize),
    #[error("FEC percentage {0} is above 100")]
    FecPercentageOutOfRange(usize),
    #[error("frame needs {packets} packets in one FEC block, the wire format allows 1023")]
    FrameTooLarge { packets: usize },
    #[error("FEC block {block} would be empty")]
    EmptyFecBlock { block: usize },
    #[error("FEC block with {data} data and {parity} parity shards exceeds the 255 shard limit")]
    FecShardLimit { data: usize, parity: usize },
    #[error("Reed-Solomon encoder failure: {0}")]
    FecEncoder(fec_rs::Error),
    #[error("video packet encryption failed: {0}")]
    Encryption(#[from] CryptoError),
}
