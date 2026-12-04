use std::fmt;
use std::time::Duration;

use tracing::{error, trace, warn};

use crate::crypto::{AES_KEY_SIZE, GcmCipher};
use crate::video::error::VideoError;
use crate::video::fec::{self, FecEncoders, FecParameters};
use crate::video::header::{
    self, ENC_PREFIX_SIZE, FLAG_CONTAINS_PIC_DATA, FLAG_EOF, FLAG_SOF, FRAME_HEADER_SIZE,
    FrameHeader, FrameType, MAX_FEC_BLOCKS, MAX_RTP_HEADER_SIZE, MULTI_FEC_FLAGS,
    NV_VIDEO_PACKET_SIZE, OFFSET_EXTRA_FLAGS, OFFSET_FEC_INFO, OFFSET_FLAGS, OFFSET_FRAME_INDEX,
    OFFSET_MULTI_FEC_BLOCKS, OFFSET_MULTI_FEC_FLAGS, OFFSET_RTP_HEADER, OFFSET_RTP_SEQUENCE,
    OFFSET_RTP_TIMESTAMP, OFFSET_STREAM_PACKET_INDEX, RS8_DATA_SHARDS_MAX, RTP_FLAGS,
    VIDEO_PACKET_HEADER_SIZE,
};
use crate::video::packet_batch::PacketBatch;

const MAX_PACKETS_PER_FEC_BLOCK: usize = 1024;
const MIN_PACKET_SIZE: usize = NV_VIDEO_PACKET_SIZE + 1;
const MAX_PACKET_SIZE: usize = 65535;

#[derive(Clone)]
pub struct VideoConfig {
    pub packet_size: usize,
    pub fec_percentage: usize,
    pub min_required_fec_packets: usize,
    pub encryption_key: Option<[u8; AES_KEY_SIZE]>,
}

impl fmt::Debug for VideoConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VideoConfig")
            .field("packet_size", &self.packet_size)
            .field("fec_percentage", &self.fec_percentage)
            .field("min_required_fec_packets", &self.min_required_fec_packets)
            .field("encryption", &self.encryption_key.is_some())
            .finish()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Replacement<'a> {
    pub old: &'a [u8],
    pub new: &'a [u8],
}

#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    pub data: &'a [u8],
    pub frame_index: u32,
    pub frame_type: FrameType,
    pub processing_latency: Option<Duration>,
    pub rtp_timestamp: u32,
    pub replacements: &'a [Replacement<'a>],
}

impl<'a> Frame<'a> {
    pub fn new(data: &'a [u8], frame_index: u32, frame_type: FrameType) -> Self {
        Self {
            data,
            frame_index,
            frame_type,
            processing_latency: None,
            rtp_timestamp: 0,
            replacements: &[],
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct BlockPlan {
    first_element: usize,
    parameters: FecParameters,
}

struct BlockContext<'a> {
    header: [u8; FRAME_HEADER_SIZE],
    payload: &'a [u8],
    frame_index: u32,
    rtp_timestamp: u32,
    blocks_needed: usize,
    prefix_size: usize,
}

pub struct VideoPacketizer {
    config: VideoConfig,
    block_size: usize,
    payload_block_size: usize,
    cipher: Option<GcmCipher>,
    gcm_iv_counter: u64,
    low_sequence: u32,
    fec: FecEncoders,
}

impl VideoPacketizer {
    pub fn new(config: &VideoConfig) -> Result<Self, VideoError> {
        if config.packet_size < MIN_PACKET_SIZE || config.packet_size > MAX_PACKET_SIZE {
            return Err(VideoError::PacketSizeOutOfRange(config.packet_size));
        }
        if config.fec_percentage > 100 {
            return Err(VideoError::FecPercentageOutOfRange(config.fec_percentage));
        }

        let block_size = config.packet_size + MAX_RTP_HEADER_SIZE;
        Ok(Self {
            config: config.clone(),
            block_size,
            payload_block_size: block_size - VIDEO_PACKET_HEADER_SIZE,
            cipher: config.encryption_key.as_ref().map(GcmCipher::new),
            gcm_iv_counter: 0,
            low_sequence: 0,
            fec: FecEncoders::default(),
        })
    }

    pub fn block_size(&self) -> usize {
        self.block_size
    }

    pub fn wire_packet_size(&self) -> usize {
        self.block_size + self.prefix_size()
    }

    pub fn low_sequence(&self) -> u32 {
        self.low_sequence
    }

    pub fn encryption_enabled(&self) -> bool {
        self.cipher.is_some()
    }

    pub fn packetize(
        &mut self,
        frame: &Frame<'_>,
        out: &mut PacketBatch,
    ) -> Result<(), VideoError> {
        out.clear();

        let replaced;
        let payload: &[u8] = if frame.frame_type == FrameType::Idr && !frame.replacements.is_empty()
        {
            replaced = apply_replacements(frame.data, frame.replacements);
            &replaced
        } else {
            frame.data
        };

        let header = FrameHeader {
            processing_latency: header::processing_latency(frame.processing_latency),
            frame_type: frame.frame_type,
            last_payload_length: header::last_payload_length(
                payload.len(),
                self.config.packet_size,
            ),
        };

        let plans = self.plan_blocks(payload.len())?;
        let total_packets: usize = plans
            .iter()
            .map(|plan| plan.parameters.total_shards())
            .sum();

        let prefix_size = self.prefix_size();
        out.reset(self.block_size + prefix_size, total_packets);

        let context = BlockContext {
            header: header.to_bytes(),
            payload,
            frame_index: frame.frame_index,
            rtp_timestamp: frame.rtp_timestamp,
            blocks_needed: plans.len(),
            prefix_size,
        };

        let mut first_packet = 0;
        for (block_index, plan) in plans.iter().enumerate() {
            self.write_block(out, &context, plan, block_index, first_packet)?;
            first_packet += plan.parameters.total_shards();
        }

        trace!(
            frame_index = frame.frame_index,
            packets = total_packets,
            blocks = plans.len(),
            idr = frame.frame_type == FrameType::Idr,
            after_reference_invalidation =
                frame.frame_type == FrameType::PFrameAfterReferenceInvalidation,
            "Packetized video frame"
        );
        Ok(())
    }

    fn prefix_size(&self) -> usize {
        if self.cipher.is_some() {
            ENC_PREFIX_SIZE
        } else {
            0
        }
    }

    fn plan_blocks(&self, payload_length: usize) -> Result<Vec<BlockPlan>, VideoError> {
        let stream_length = FRAME_HEADER_SIZE + payload_length;
        let elements = stream_length.div_ceil(self.payload_block_size);
        let combined_size = elements * VIDEO_PACKET_HEADER_SIZE + stream_length;

        let mut fec_percentage = self.config.fec_percentage;
        let max_data_per_block = fec::max_data_shards(fec_percentage) * self.block_size;
        let mut blocks_needed = combined_size.div_ceil(max_data_per_block);

        if blocks_needed > MAX_FEC_BLOCKS {
            warn!(
                blocks_needed,
                "Skipping FEC for abnormally large encoded frame"
            );
            fec_percentage = 0;
            blocks_needed = MAX_FEC_BLOCKS;
        }

        let unaligned_size = combined_size / blocks_needed;
        let aligned_size = unaligned_size.div_ceil(self.block_size) * self.block_size;
        let elements_per_block = aligned_size / self.block_size;
        if elements_per_block >= MAX_PACKETS_PER_FEC_BLOCK {
            error!(
                packets = elements_per_block,
                "Encoder produced a frame too large to send"
            );
            return Err(VideoError::FrameTooLarge {
                packets: elements_per_block,
            });
        }

        let mut plans = Vec::with_capacity(blocks_needed);
        for block in 0..blocks_needed {
            let first_element = block * elements_per_block;
            if first_element >= elements {
                return Err(VideoError::EmptyFecBlock { block });
            }
            let end_element = if block + 1 == blocks_needed {
                elements
            } else {
                (first_element + elements_per_block).min(elements)
            };

            let data_shards = end_element - first_element;
            let parameters = fec::parameters(
                data_shards,
                fec_percentage,
                self.config.min_required_fec_packets,
            );

            if parameters.parity_shards > 0 && parameters.total_shards() > RS8_DATA_SHARDS_MAX {
                return Err(VideoError::FecShardLimit {
                    data: parameters.data_shards,
                    parity: parameters.parity_shards,
                });
            }
            if data_shards >= MAX_PACKETS_PER_FEC_BLOCK
                || parameters.total_shards() > MAX_PACKETS_PER_FEC_BLOCK
            {
                return Err(VideoError::FrameTooLarge {
                    packets: parameters.total_shards(),
                });
            }

            plans.push(BlockPlan {
                first_element,
                parameters,
            });
        }
        Ok(plans)
    }

    fn write_block(
        &mut self,
        out: &mut PacketBatch,
        context: &BlockContext<'_>,
        plan: &BlockPlan,
        block_index: usize,
        first_packet: usize,
    ) -> Result<(), VideoError> {
        let parameters = plan.parameters;
        let data_shards = parameters.data_shards;
        let total_shards = parameters.total_shards();
        let stride = out.packet_size();
        let prefix_size = context.prefix_size;
        let low_sequence = self.low_sequence;
        let multi_fec_blocks = ((block_index << 4) | ((context.blocks_needed - 1) << 6)) as u8;

        let region = out.packets_mut(first_packet, total_shards);

        for (index, packet) in region
            .chunks_exact_mut(stride)
            .take(data_shards)
            .enumerate()
        {
            let shard = &mut packet[prefix_size..];
            let stream_offset = (plan.first_element + index) * self.payload_block_size;
            copy_stream(
                &mut shard[VIDEO_PACKET_HEADER_SIZE..],
                &context.header,
                context.payload,
                stream_offset,
            );

            let stream_packet_index = low_sequence.wrapping_add(index as u32) << 8;
            shard[OFFSET_STREAM_PACKET_INDEX..OFFSET_STREAM_PACKET_INDEX + 4]
                .copy_from_slice(&stream_packet_index.to_le_bytes());
            shard[OFFSET_FRAME_INDEX..OFFSET_FRAME_INDEX + 4]
                .copy_from_slice(&context.frame_index.to_le_bytes());

            let mut flags = FLAG_CONTAINS_PIC_DATA;
            if index == 0 {
                flags |= FLAG_SOF;
            }
            if index == data_shards - 1 {
                flags |= FLAG_EOF;
            }
            shard[OFFSET_FLAGS] = flags;
            shard[OFFSET_EXTRA_FLAGS] = 0;
            shard[OFFSET_MULTI_FEC_FLAGS] = MULTI_FEC_FLAGS;
            shard[OFFSET_MULTI_FEC_BLOCKS] = multi_fec_blocks;
        }

        if parameters.percentage != 0 {
            let encoder = self.fec.get(data_shards, parameters.parity_shards)?;
            let mut shards: Vec<&mut [u8]> = region
                .chunks_exact_mut(stride)
                .map(|packet| &mut packet[prefix_size..])
                .collect();
            encoder
                .encode(&mut shards)
                .map_err(VideoError::FecEncoder)?;
        }

        for (index, packet) in region.chunks_exact_mut(stride).enumerate() {
            let (prefix, shard) = packet.split_at_mut(prefix_size);

            let fec_info =
                ((index << 12) | (data_shards << 22) | (parameters.percentage << 4)) as u32;
            shard[OFFSET_FEC_INFO..OFFSET_FEC_INFO + 4].copy_from_slice(&fec_info.to_le_bytes());

            shard[OFFSET_RTP_HEADER] = RTP_FLAGS;
            let sequence = low_sequence.wrapping_add(index as u32) as u16;
            shard[OFFSET_RTP_SEQUENCE..OFFSET_RTP_SEQUENCE + 2]
                .copy_from_slice(&sequence.to_be_bytes());
            shard[OFFSET_RTP_TIMESTAMP..OFFSET_RTP_TIMESTAMP + 4]
                .copy_from_slice(&context.rtp_timestamp.to_be_bytes());

            shard[OFFSET_MULTI_FEC_BLOCKS] = multi_fec_blocks;
            shard[OFFSET_FRAME_INDEX..OFFSET_FRAME_INDEX + 4]
                .copy_from_slice(&context.frame_index.to_le_bytes());

            if let Some(cipher) = &self.cipher {
                let mut iv = [0u8; 12];
                iv[..8].copy_from_slice(&self.gcm_iv_counter.to_le_bytes());
                iv[11] = b'V';
                self.gcm_iv_counter = self.gcm_iv_counter.wrapping_add(1);

                let tag = cipher.encrypt_detached(&iv, shard)?;
                prefix[..12].copy_from_slice(&iv);
                prefix[12..16].copy_from_slice(&context.frame_index.to_le_bytes());
                prefix[16..32].copy_from_slice(&tag);
            }
        }

        self.low_sequence = low_sequence.wrapping_add(total_shards as u32);
        out.push_block(total_shards);

        trace!(
            block = block_index,
            data_shards,
            parity_shards = parameters.parity_shards,
            percentage = parameters.percentage,
            "Generated FEC block"
        );
        Ok(())
    }
}

fn copy_stream(
    destination: &mut [u8],
    header: &[u8; FRAME_HEADER_SIZE],
    payload: &[u8],
    offset: usize,
) {
    let total = FRAME_HEADER_SIZE + payload.len();
    let end = (offset + destination.len()).min(total);
    if offset >= end {
        return;
    }

    let mut written = 0;
    let mut position = offset;
    if position < FRAME_HEADER_SIZE {
        let header_end = FRAME_HEADER_SIZE.min(end);
        let count = header_end - position;
        destination[..count].copy_from_slice(&header[position..header_end]);
        written = count;
        position = header_end;
    }

    if position < end {
        let data_start = position - FRAME_HEADER_SIZE;
        let data_end = end - FRAME_HEADER_SIZE;
        destination[written..written + (data_end - data_start)]
            .copy_from_slice(&payload[data_start..data_end]);
    }
}

fn apply_replacements(payload: &[u8], replacements: &[Replacement<'_>]) -> Vec<u8> {
    let mut current = payload.to_vec();
    for replacement in replacements {
        current = replace_first(&current, replacement.old, replacement.new);
    }
    current
}

fn replace_first(original: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    let position = if old.is_empty() {
        Some(0)
    } else {
        original.windows(old.len()).position(|window| window == old)
    };

    let mut replaced = Vec::with_capacity(original.len() + new.len());
    match position {
        Some(start) => {
            replaced.extend_from_slice(&original[..start]);
            replaced.extend_from_slice(new);
            replaced.extend_from_slice(&original[start + old.len()..]);
        }
        None => replaced.extend_from_slice(original),
    }
    replaced
}
