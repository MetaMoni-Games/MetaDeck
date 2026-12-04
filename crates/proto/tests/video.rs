use std::time::Duration;

use fec_rs::ReedSolomon;
use meta_deck_proto::crypto::GcmCipher;
use meta_deck_proto::video::header::{
    ENC_PREFIX_SIZE, FLAG_CONTAINS_PIC_DATA, FLAG_EOF, FLAG_SOF, MULTI_FEC_FLAGS,
};
use meta_deck_proto::video::{
    Frame, FrameType, PacketBatch, Replacement, VideoConfig, VideoError, VideoPacketizer,
};

const PACKET_SIZE: usize = 100;
const BLOCK_SIZE: usize = PACKET_SIZE + 16;
const PAYLOAD_BLOCK: usize = PACKET_SIZE - 16;
const KEY: [u8; 16] = [0x42; 16];

fn config(fec_percentage: usize, min_required_fec_packets: usize) -> VideoConfig {
    VideoConfig {
        packet_size: PACKET_SIZE,
        fec_percentage,
        min_required_fec_packets,
        encryption_key: None,
    }
}

fn frame_bytes(length: usize) -> Vec<u8> {
    (0..length).map(|index| (index * 7 + 3) as u8).collect()
}

#[derive(Debug, Clone, Copy)]
struct Parsed {
    rtp_header: u8,
    rtp_type: u8,
    sequence: u16,
    timestamp: u32,
    ssrc: u32,
    reserved: [u8; 4],
    stream_packet_index: u32,
    frame_index: u32,
    flags: u8,
    extra_flags: u8,
    multi_fec_flags: u8,
    multi_fec_blocks: u8,
    fec_info: u32,
}

impl Parsed {
    fn fec_index(&self) -> usize {
        ((self.fec_info & 0x3FF000) >> 12) as usize
    }

    fn data_shards(&self) -> usize {
        ((self.fec_info & 0xFFC00000) >> 22) as usize
    }

    fn percentage(&self) -> usize {
        ((self.fec_info & 0xFF0) >> 4) as usize
    }

    fn current_block(&self) -> usize {
        ((self.multi_fec_blocks >> 4) & 0x3) as usize
    }

    fn last_block(&self) -> usize {
        ((self.multi_fec_blocks >> 6) & 0x3) as usize
    }
}

fn parse(packet: &[u8]) -> Parsed {
    Parsed {
        rtp_header: packet[0],
        rtp_type: packet[1],
        sequence: u16::from_be_bytes(packet[2..4].try_into().unwrap()),
        timestamp: u32::from_be_bytes(packet[4..8].try_into().unwrap()),
        ssrc: u32::from_be_bytes(packet[8..12].try_into().unwrap()),
        reserved: packet[12..16].try_into().unwrap(),
        stream_packet_index: u32::from_le_bytes(packet[16..20].try_into().unwrap()),
        frame_index: u32::from_le_bytes(packet[20..24].try_into().unwrap()),
        flags: packet[24],
        extra_flags: packet[25],
        multi_fec_flags: packet[26],
        multi_fec_blocks: packet[27],
        fec_info: u32::from_le_bytes(packet[28..32].try_into().unwrap()),
    }
}

fn blocks(batch: &PacketBatch) -> Vec<Vec<&[u8]>> {
    let mut result = Vec::new();
    let mut index = 0;
    for count in batch.block_packet_counts() {
        result.push(
            (index..index + count)
                .map(|i| batch.get(i).unwrap())
                .collect(),
        );
        index += count;
    }
    result
}

fn reassemble(batch: &PacketBatch) -> Vec<u8> {
    let blocks = blocks(batch);
    let mut stream = Vec::new();
    let mut data_packets = 0;
    for block in &blocks {
        let data_shards = parse(block[0]).data_shards();
        for packet in &block[..data_shards] {
            stream.extend_from_slice(&packet[32..]);
            data_packets += 1;
        }
    }
    let last_length = u16::from_le_bytes(stream[4..6].try_into().unwrap()) as usize;
    stream.truncate((data_packets - 1) * PAYLOAD_BLOCK + last_length);
    assert_eq!(stream[0], 0x01, "short frame header type");
    stream.split_off(8)
}

fn packetize(config: &VideoConfig, frame: &Frame<'_>) -> PacketBatch {
    let mut packetizer = VideoPacketizer::new(config).unwrap();
    let mut batch = PacketBatch::new();
    packetizer.packetize(frame, &mut batch).unwrap();
    batch
}

fn gf_multiply(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0u8;
    while b != 0 {
        if b & 1 != 0 {
            product ^= a;
        }
        let carry = a & 0x80 != 0;
        a <<= 1;
        if carry {
            a ^= 0x1d;
        }
        b >>= 1;
    }
    product
}

fn gf_inverse(value: u8) -> u8 {
    if value == 0 {
        return 0;
    }
    (1..=255u8)
        .find(|candidate| gf_multiply(value, *candidate) == 1)
        .unwrap()
}

fn nanors_parity(data: &[&[u8]], parity_shards: usize) -> Vec<Vec<u8>> {
    let length = data[0].len();
    let mut parity = vec![vec![0u8; length]; parity_shards];
    for (j, row) in parity.iter_mut().enumerate() {
        for (i, shard) in data.iter().enumerate() {
            let coefficient = gf_inverse(((parity_shards + i) ^ j) as u8);
            for (byte, source) in row.iter_mut().zip(shard.iter()) {
                *byte ^= gf_multiply(coefficient, *source);
            }
        }
    }
    parity
}

#[test]
fn single_packet_frame_has_the_documented_layout() {
    let data = frame_bytes(10);
    let mut frame = Frame::new(&data, 77, FrameType::PFrame);
    frame.rtp_timestamp = 0x01020304;
    frame.processing_latency = Some(Duration::from_micros(1_234));
    let batch = packetize(&config(20, 0), &frame);

    assert_eq!(batch.len(), 2);
    assert_eq!(batch.packet_size(), BLOCK_SIZE);
    assert_eq!(batch.block_packet_counts(), &[2]);

    let data_packet = batch.get(0).unwrap();
    let parsed = parse(data_packet);
    assert_eq!(parsed.rtp_header, 0x90);
    assert_eq!(parsed.rtp_type, 0);
    assert_eq!(parsed.sequence, 0);
    assert_eq!(parsed.timestamp, 0x01020304);
    assert_eq!(parsed.ssrc, 0);
    assert_eq!(parsed.reserved, [0; 4]);
    assert_eq!(parsed.stream_packet_index, 0);
    assert_eq!(parsed.frame_index, 77);
    assert_eq!(parsed.flags, FLAG_CONTAINS_PIC_DATA | FLAG_SOF | FLAG_EOF);
    assert_eq!(parsed.extra_flags, 0);
    assert_eq!(parsed.multi_fec_flags, MULTI_FEC_FLAGS);
    assert_eq!(parsed.multi_fec_blocks, 0);
    assert_eq!(parsed.fec_info, (1 << 22) | (20 << 4));

    assert_eq!(
        &data_packet[32..40],
        &[0x01, 12, 0, 1, 18, 0, 0, 0],
        "frame header: type, latency 1.2 ms in 0.1 ms units, P-frame, last payload length 18"
    );
    assert_eq!(&data_packet[40..50], data.as_slice());
    assert!(data_packet[50..].iter().all(|byte| *byte == 0));

    let parity_packet = batch.get(1).unwrap();
    let parity = parse(parity_packet);
    assert_eq!(parity.rtp_header, 0x90);
    assert_eq!(parity.sequence, 1);
    assert_eq!(parity.timestamp, 0x01020304);
    assert_eq!(parity.frame_index, 77);
    assert_eq!(parity.fec_index(), 1);
    assert_eq!(parity.data_shards(), 1);
    assert_eq!(parity.percentage(), 20);
    assert_eq!(&parity_packet[32..], &data_packet[32..]);
}

#[test]
fn reassembly_returns_the_original_frame_for_many_sizes() {
    for fec in [0usize, 1, 20, 100] {
        for length in [0usize, 1, 75, 76, 77, 84, 160, 1_000, 4_321, 20_000] {
            let data = frame_bytes(length);
            let batch = packetize(&config(fec, 2), &Frame::new(&data, 5, FrameType::PFrame));
            assert_eq!(reassemble(&batch), data, "fec {fec}, length {length}");
        }
    }
}

#[test]
fn last_payload_length_is_full_when_the_stream_fills_the_last_packet() {
    let data = frame_bytes(PAYLOAD_BLOCK * 3 - 8);
    let batch = packetize(&config(0, 0), &Frame::new(&data, 1, FrameType::PFrame));
    let first = batch.get(0).unwrap();
    assert_eq!(first[36] as usize, PAYLOAD_BLOCK);
    assert_eq!(first[37], 0);
    assert_eq!(batch.len(), 3);
}

#[test]
fn frame_types_are_written_to_the_frame_header() {
    let data = frame_bytes(50);
    for (frame_type, expected) in [
        (FrameType::PFrame, 1u8),
        (FrameType::Idr, 2),
        (FrameType::PFrameAfterReferenceInvalidation, 5),
    ] {
        let batch = packetize(&config(0, 0), &Frame::new(&data, 1, frame_type));
        assert_eq!(batch.get(0).unwrap()[35], expected);
    }
}

#[test]
fn missing_latency_is_zero_and_latency_saturates() {
    let data = frame_bytes(50);
    let mut frame = Frame::new(&data, 1, FrameType::PFrame);
    let batch = packetize(&config(0, 0), &frame);
    assert_eq!(&batch.get(0).unwrap()[33..35], &[0, 0]);

    frame.processing_latency = Some(Duration::from_secs(3600));
    let batch = packetize(&config(0, 0), &frame);
    assert_eq!(&batch.get(0).unwrap()[33..35], &[0xff, 0xff]);
}

#[test]
fn sequence_numbers_continue_across_frames_and_wrap_in_the_rtp_header() {
    let data = frame_bytes(1_000);
    let mut packetizer = VideoPacketizer::new(&config(20, 0)).unwrap();
    let mut first = PacketBatch::new();
    let mut second = PacketBatch::new();
    packetizer
        .packetize(&Frame::new(&data, 1, FrameType::PFrame), &mut first)
        .unwrap();
    packetizer
        .packetize(&Frame::new(&data, 2, FrameType::PFrame), &mut second)
        .unwrap();

    for (index, packet) in first.iter().enumerate() {
        assert_eq!(parse(packet).sequence as usize, index);
    }
    let offset = first.len();
    assert_eq!(packetizer.low_sequence() as usize, offset * 2);
    for (index, packet) in second.iter().enumerate() {
        let parsed = parse(packet);
        assert_eq!(parsed.sequence as usize, offset + index);
        assert_eq!(parsed.frame_index, 2);
    }
    let second_first = parse(second.get(0).unwrap());
    assert_eq!(second_first.stream_packet_index as usize, offset << 8);
}

#[test]
fn stream_packet_index_counts_from_the_block_base() {
    let data = frame_bytes(PAYLOAD_BLOCK * 6);
    let batch = packetize(&config(0, 0), &Frame::new(&data, 9, FrameType::PFrame));
    for (index, packet) in batch.iter().enumerate() {
        let parsed = parse(packet);
        assert_eq!(parsed.stream_packet_index as usize, index << 8);
        let mut expected = FLAG_CONTAINS_PIC_DATA;
        if index == 0 {
            expected |= FLAG_SOF;
        }
        if index == batch.len() - 1 {
            expected |= FLAG_EOF;
        }
        assert_eq!(parsed.flags, expected);
    }
}

#[test]
fn lost_data_shards_are_recovered_from_parity() {
    let data = frame_bytes(5_000);
    let batch = packetize(&config(30, 2), &Frame::new(&data, 12, FrameType::Idr));
    let blocks = blocks(&batch);
    assert_eq!(blocks.len(), 1);
    let block = &blocks[0];
    let first = parse(block[0]);
    let data_shards = first.data_shards();
    let parity_shards = block.len() - data_shards;
    assert_eq!(
        parity_shards,
        (data_shards * first.percentage()).div_ceil(100)
    );
    assert!(parity_shards >= 2);

    let encoder = ReedSolomon::new(data_shards, parity_shards).unwrap();
    let lost: Vec<usize> = (0..parity_shards)
        .map(|index| index * 2 % data_shards)
        .collect();

    let mut shards: Vec<Option<Vec<u8>>> =
        block.iter().map(|packet| Some(packet.to_vec())).collect();
    for index in &lost {
        shards[*index] = None;
    }
    encoder.reconstruct(&mut shards).unwrap();

    for index in lost {
        let mut recovered = shards[index].clone().unwrap();
        let original = block[index];
        let original_parsed = parse(original);
        recovered[0] = block[data_shards][0];
        recovered[2..4].copy_from_slice(&(index as u16).to_be_bytes());
        recovered[4..8].copy_from_slice(&original[4..8]);
        recovered[20..24].copy_from_slice(&12u32.to_le_bytes());
        recovered[27] = original[27];

        assert_eq!(&recovered[0..28], &original[0..28], "shard {index}");
        assert_eq!(&recovered[32..], &original[32..], "shard {index}");
        assert_eq!(original_parsed.fec_index(), index);
    }
}

#[test]
fn parity_matches_an_independent_nanors_matrix_implementation() {
    let data = frame_bytes(2_000);
    let batch = packetize(&config(25, 2), &Frame::new(&data, 3, FrameType::PFrame));
    let blocks = blocks(&batch);
    let block = &blocks[0];
    let data_shards = parse(block[0]).data_shards();
    let parity_shards = block.len() - data_shards;

    let data_slices: Vec<&[u8]> = block[..data_shards]
        .iter()
        .map(|packet| &packet[..])
        .collect();
    let expected = nanors_parity(&data_slices, parity_shards);
    for (index, expected_parity) in expected.iter().enumerate() {
        let actual = block[data_shards + index];
        assert_eq!(&actual[16..20], &expected_parity[16..20]);
        assert_eq!(&actual[24..27], &expected_parity[24..27]);
        assert_eq!(&actual[32..], &expected_parity[32..]);
        assert_eq!(&actual[8..16], &expected_parity[8..16]);
    }
}

#[test]
fn minimum_parity_raises_the_advertised_percentage() {
    let data = frame_bytes(10);
    let batch = packetize(&config(20, 2), &Frame::new(&data, 1, FrameType::PFrame));
    assert_eq!(batch.len(), 3);
    let parsed = parse(batch.get(0).unwrap());
    assert_eq!(parsed.data_shards(), 1);
    assert_eq!(parsed.percentage(), 200);
    assert_eq!(parse(batch.get(2).unwrap()).fec_index(), 2);
    assert_eq!(
        (parsed.data_shards() * parsed.percentage()).div_ceil(100),
        2
    );

    let data_packet = batch.get(0).unwrap();
    let encoder = ReedSolomon::new(1, 2).unwrap();
    let mut shards: Vec<Option<Vec<u8>>> = vec![
        None,
        Some(batch.get(1).unwrap().to_vec()),
        Some(batch.get(2).unwrap().to_vec()),
    ];
    encoder.reconstruct(&mut shards).unwrap();
    assert_eq!(&shards[0].clone().unwrap()[32..], &data_packet[32..]);
}

#[test]
fn zero_percentage_sends_no_parity() {
    let data = frame_bytes(1_000);
    let batch = packetize(&config(0, 2), &Frame::new(&data, 1, FrameType::PFrame));
    let elements = (1_000usize + 8).div_ceil(PAYLOAD_BLOCK);
    assert_eq!(batch.len(), elements);
    let parsed = parse(batch.get(0).unwrap());
    assert_eq!(parsed.percentage(), 0);
    assert_eq!(parsed.data_shards(), elements);
}

#[test]
fn large_frames_are_split_into_multiple_fec_blocks() {
    let elements = 500usize;
    let data = frame_bytes(elements * PAYLOAD_BLOCK - 8 - 10);
    let batch = packetize(&config(20, 0), &Frame::new(&data, 4, FrameType::PFrame));
    let blocks = blocks(&batch);
    assert_eq!(blocks.len(), 3);
    assert_eq!(batch.block_packet_counts(), &[167 + 34, 167 + 34, 166 + 34]);

    let mut next_sequence = 0usize;
    for (block_index, block) in blocks.iter().enumerate() {
        let first = parse(block[0]);
        assert_eq!(first.current_block(), block_index);
        assert_eq!(first.last_block(), 2);
        assert_eq!(first.percentage(), 20);
        let expected_data = if block_index < 2 { 167 } else { 166 };
        assert_eq!(first.data_shards(), expected_data);
        for (index, packet) in block.iter().enumerate() {
            let parsed = parse(packet);
            assert_eq!(parsed.sequence as usize, next_sequence + index);
            assert_eq!(parsed.fec_index(), index);
            assert_eq!(parsed.current_block(), block_index);
            assert_eq!(parsed.frame_index, 4);
            if index < expected_data {
                assert_eq!(
                    parsed.stream_packet_index as usize,
                    (next_sequence + index) << 8
                );
            }
        }
        let last_data = parse(block[expected_data - 1]);
        assert_ne!(last_data.flags & FLAG_EOF, 0);
        assert_ne!(parse(block[0]).flags & FLAG_SOF, 0);
        next_sequence += block.len();
    }
    assert_eq!(reassemble(&batch), data);
}

#[test]
fn frames_needing_more_than_four_blocks_skip_fec() {
    let elements = 1_000usize;
    let data = frame_bytes(elements * PAYLOAD_BLOCK - 8);
    let batch = packetize(&config(20, 2), &Frame::new(&data, 4, FrameType::PFrame));
    assert_eq!(batch.len(), elements);
    assert_eq!(batch.block_packet_counts(), &[250, 250, 250, 250]);
    for (block_index, block) in blocks(&batch).iter().enumerate() {
        let first = parse(block[0]);
        assert_eq!(first.percentage(), 0);
        assert_eq!(first.data_shards(), 250);
        assert_eq!(first.current_block(), block_index);
        assert_eq!(first.last_block(), 3);
    }
    assert_eq!(reassemble(&batch), data);
}

#[test]
fn oversized_frames_are_rejected_without_consuming_sequence_numbers() {
    let elements = 5_000usize;
    let data = frame_bytes(elements * PAYLOAD_BLOCK);
    let mut packetizer = VideoPacketizer::new(&config(0, 0)).unwrap();
    let mut batch = PacketBatch::new();
    let result = packetizer.packetize(&Frame::new(&data, 1, FrameType::PFrame), &mut batch);
    assert!(matches!(result, Err(VideoError::FrameTooLarge { .. })));
    assert_eq!(packetizer.low_sequence(), 0);
    assert!(batch.is_empty());
}

#[test]
fn parity_beyond_the_255_shard_limit_is_rejected() {
    let elements = 252usize;
    let data = frame_bytes(elements * PAYLOAD_BLOCK - 8);
    let mut packetizer = VideoPacketizer::new(&config(1, 4)).unwrap();
    let mut batch = PacketBatch::new();
    let result = packetizer.packetize(&Frame::new(&data, 1, FrameType::PFrame), &mut batch);
    assert!(matches!(result, Err(VideoError::FecShardLimit { .. })));
    assert_eq!(packetizer.low_sequence(), 0);
}

#[test]
fn encryption_prefixes_each_packet_and_round_trips() {
    let data = frame_bytes(3_000);
    let plain_config = config(20, 2);
    let mut encrypted_config = plain_config.clone();
    encrypted_config.encryption_key = Some(KEY);

    let mut frame = Frame::new(&data, 21, FrameType::Idr);
    frame.rtp_timestamp = 9_000;
    let plain = packetize(&plain_config, &frame);
    let encrypted = packetize(&encrypted_config, &frame);

    assert_eq!(encrypted.len(), plain.len());
    assert_eq!(encrypted.packet_size(), ENC_PREFIX_SIZE + BLOCK_SIZE);
    assert_eq!(encrypted.block_packet_counts(), plain.block_packet_counts());

    let cipher = GcmCipher::new(&KEY);
    for (index, (wire, expected)) in encrypted.iter().zip(plain.iter()).enumerate() {
        let iv = &wire[..12];
        assert_eq!(&iv[..8], &(index as u64).to_le_bytes());
        assert_eq!(&iv[8..11], &[0, 0, 0]);
        assert_eq!(iv[11], b'V');
        assert_eq!(&wire[12..16], &21u32.to_le_bytes());
        let tag = &wire[16..32];
        let mut shard = wire[32..].to_vec();
        cipher.decrypt_detached(iv, &mut shard, tag).unwrap();
        assert_eq!(shard.as_slice(), expected, "packet {index}");
    }
}

#[test]
fn encryption_iv_counter_continues_across_frames() {
    let data = frame_bytes(100);
    let mut encrypted_config = config(20, 0);
    encrypted_config.encryption_key = Some(KEY);
    let mut packetizer = VideoPacketizer::new(&encrypted_config).unwrap();
    assert!(packetizer.encryption_enabled());
    assert_eq!(packetizer.wire_packet_size(), ENC_PREFIX_SIZE + BLOCK_SIZE);

    let mut batch = PacketBatch::new();
    packetizer
        .packetize(&Frame::new(&data, 1, FrameType::PFrame), &mut batch)
        .unwrap();
    let first_count = batch.len() as u64;
    packetizer
        .packetize(&Frame::new(&data, 2, FrameType::PFrame), &mut batch)
        .unwrap();
    assert_eq!(&batch.get(0).unwrap()[..8], &first_count.to_le_bytes());
}

#[test]
fn idr_replacements_replace_the_first_match_only() {
    let mut data = frame_bytes(300);
    data[100..104].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
    data[200..204].copy_from_slice(&[0xde, 0xad, 0xbe, 0xef]);
    let replacements = [Replacement {
        old: &[0xde, 0xad, 0xbe, 0xef],
        new: &[1, 2, 3, 4, 5, 6],
    }];

    let mut idr = Frame::new(&data, 1, FrameType::Idr);
    idr.replacements = &replacements;
    let batch = packetize(&config(20, 0), &idr);
    let mut expected = data[..100].to_vec();
    expected.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
    expected.extend_from_slice(&data[104..]);
    let reassembled = reassemble(&batch);
    assert_eq!(reassembled, expected);
    assert_eq!(reassembled.len(), data.len() + 2);

    let mut p_frame = Frame::new(&data, 2, FrameType::PFrame);
    p_frame.replacements = &replacements;
    let batch = packetize(&config(20, 0), &p_frame);
    assert_eq!(reassemble(&batch), data);
}

#[test]
fn replacement_that_changes_the_length_updates_the_last_payload_length() {
    let mut data = frame_bytes(PAYLOAD_BLOCK * 2 - 8 - 4);
    data[10..14].copy_from_slice(&[9, 9, 9, 9]);
    let replacements = [Replacement {
        old: &[9, 9, 9, 9],
        new: &[7; 8],
    }];
    let mut frame = Frame::new(&data, 1, FrameType::Idr);
    frame.replacements = &replacements;
    let batch = packetize(&config(0, 0), &frame);
    assert_eq!(batch.len(), 2);
    assert_eq!(batch.get(0).unwrap()[36] as usize, PAYLOAD_BLOCK);
}

#[test]
fn config_is_validated() {
    let mut bad = config(20, 0);
    bad.packet_size = 16;
    assert!(matches!(
        VideoPacketizer::new(&bad),
        Err(VideoError::PacketSizeOutOfRange(16))
    ));
    bad.packet_size = 65536;
    assert!(matches!(
        VideoPacketizer::new(&bad),
        Err(VideoError::PacketSizeOutOfRange(65536))
    ));
    let bad = config(101, 0);
    assert!(matches!(
        VideoPacketizer::new(&bad),
        Err(VideoError::FecPercentageOutOfRange(101))
    ));
    assert!(VideoPacketizer::new(&config(100, 0)).is_ok());
}

#[test]
fn client_derived_parity_count_matches_for_typical_frames() {
    for elements in [1usize, 2, 3, 5, 9, 17, 40, 100, 211] {
        let data = frame_bytes(elements * PAYLOAD_BLOCK - 8);
        let batch = packetize(&config(20, 2), &Frame::new(&data, 1, FrameType::PFrame));
        let parsed = parse(batch.get(0).unwrap());
        let derived_parity = (parsed.data_shards() * parsed.percentage()).div_ceil(100);
        assert_eq!(
            parsed.data_shards() + derived_parity,
            batch.len(),
            "{elements} elements"
        );
    }
}

#[test]
fn realistic_packet_size_produces_one_block_for_a_typical_frame() {
    let config = VideoConfig {
        packet_size: 1392,
        fec_percentage: 20,
        min_required_fec_packets: 2,
        encryption_key: None,
    };
    let data = frame_bytes(60_000);
    let mut packetizer = VideoPacketizer::new(&config).unwrap();
    assert_eq!(packetizer.block_size(), 1408);
    let mut batch = PacketBatch::new();
    packetizer
        .packetize(&Frame::new(&data, 1, FrameType::PFrame), &mut batch)
        .unwrap();
    assert_eq!(batch.packet_size(), 1408);
    assert_eq!(batch.block_packet_counts().len(), 1);
    assert_eq!(batch.len(), 44 + 9);
}
