pub mod error;
pub mod fec;
pub mod header;
pub mod packet_batch;
pub mod packetizer;

pub use error::VideoError;
pub use header::{FrameHeader, FrameType, packets_per_millisecond, rtp_timestamp, send_batch_size};
pub use packet_batch::PacketBatch;
pub use packetizer::{Frame, Replacement, VideoConfig, VideoPacketizer};
