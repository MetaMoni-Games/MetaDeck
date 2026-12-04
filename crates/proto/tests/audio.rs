use aes::Aes128;
use aes_gcm::aead::generic_array::GenericArray;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, KeyIvInit};
use fec_rs::ReedSolomon;
use meta_deck_proto::audio::packetizer::{
    AUDIO_FEC_HEADER_SIZE, AUDIO_MAX_BLOCK_SIZE, AUDIO_PARITY_MATRIX, AUDIO_RTP_HEADER_SIZE,
};
use meta_deck_proto::audio::{AudioConfig, AudioError, AudioPacketizer, AudioPackets};

const KEY: [u8; 16] = [0x11; 16];

fn session_iv(key_id: u32) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[..4].copy_from_slice(&key_id.to_be_bytes());
    iv
}

fn config(encrypt: bool) -> AudioConfig {
    AudioConfig {
        key: KEY,
        session_iv: session_iv(0x0102_0304),
        encrypt,
        packet_duration: 5,
    }
}

fn opus_frame(seed: u8, length: usize) -> Vec<u8> {
    (0..length)
        .map(|index| seed.wrapping_add(index as u8).wrapping_mul(3))
        .collect()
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

fn model_parity(shards: &[Vec<u8>], length: usize) -> Vec<Vec<u8>> {
    let mut parity = vec![vec![0u8; length]; 2];
    for (row, output) in parity.iter_mut().enumerate() {
        for (column, shard) in shards.iter().enumerate() {
            let coefficient = AUDIO_PARITY_MATRIX[row * 4 + column];
            for (byte, source) in output.iter_mut().zip(shard[..length].iter()) {
                *byte ^= gf_multiply(coefficient, *source);
            }
        }
    }
    parity
}

fn run_block(packetizer: &mut AudioPacketizer, frames: &[Vec<u8>]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let mut data = Vec::new();
    let mut fec = Vec::new();
    let mut packets = AudioPackets::new();
    for frame in frames {
        packetizer.packetize(frame, &mut packets).unwrap();
        data.push(packets.data().to_vec());
        fec = packets.fec_packets().to_vec();
    }
    (data, fec)
}

#[test]
fn unencrypted_data_packet_layout() {
    let mut packetizer = AudioPacketizer::new(&config(false));
    let mut packets = AudioPackets::new();
    let frame = opus_frame(1, 40);

    packetizer.packetize(&frame, &mut packets).unwrap();
    let packet = packets.data();
    assert_eq!(packet.len(), AUDIO_RTP_HEADER_SIZE + 40);
    assert_eq!(packet[0], 0x80);
    assert_eq!(packet[1], 97);
    assert_eq!(&packet[2..4], &0u16.to_be_bytes());
    assert_eq!(&packet[4..8], &0u32.to_be_bytes());
    assert_eq!(&packet[8..12], &0u32.to_be_bytes());
    assert_eq!(&packet[12..], frame.as_slice());
    assert!(packets.fec_packets().is_empty());
    assert_eq!(packets.len(), 1);

    packetizer.packetize(&frame, &mut packets).unwrap();
    let packet = packets.data();
    assert_eq!(&packet[2..4], &1u16.to_be_bytes());
    assert_eq!(&packet[4..8], &5u32.to_be_bytes());
    assert_eq!(packetizer.sequence_number(), 2);
    assert_eq!(packetizer.timestamp(), 10);
}

#[test]
fn encrypted_packets_use_the_rikey_id_plus_sequence_as_cbc_iv() {
    let mut packetizer = AudioPacketizer::new(&config(true));
    let mut packets = AudioPackets::new();

    for sequence in 0u32..6 {
        let frame = opus_frame(sequence as u8, 60 + sequence as usize);
        packetizer.packetize(&frame, &mut packets).unwrap();
        let packet = packets.data();
        assert_eq!(&packet[2..4], &(sequence as u16).to_be_bytes());

        let ciphertext = &packet[AUDIO_RTP_HEADER_SIZE..];
        assert_eq!(ciphertext.len() % 16, 0);
        assert_eq!(ciphertext.len(), (frame.len() / 16 + 1) * 16);

        let mut iv = [0u8; 16];
        iv[..4].copy_from_slice(&(0x0102_0304u32 + sequence).to_be_bytes());
        let decryptor = cbc::Decryptor::<Aes128>::new(
            GenericArray::from_slice(&KEY),
            GenericArray::from_slice(&iv),
        );
        let mut buffer = ciphertext.to_vec();
        let plaintext = decryptor.decrypt_padded_mut::<Pkcs7>(&mut buffer).unwrap();
        assert_eq!(plaintext, frame.as_slice(), "sequence {sequence}");
    }
}

#[test]
fn fec_packets_follow_the_fourth_data_packet() {
    let mut packetizer = AudioPacketizer::new(&config(false));
    let mut packets = AudioPackets::new();
    let frame = opus_frame(5, 32);

    for sequence in 0u16..8 {
        packetizer.packetize(&frame, &mut packets).unwrap();
        if sequence % 4 != 3 {
            assert!(packets.fec_packets().is_empty(), "sequence {sequence}");
            continue;
        }
        assert_eq!(packets.len(), 3);
        let base = sequence - 3;
        for (index, fec) in packets.fec_packets().iter().enumerate() {
            assert_eq!(
                fec.len(),
                AUDIO_RTP_HEADER_SIZE + AUDIO_FEC_HEADER_SIZE + 32
            );
            assert_eq!(fec[0], 0x80);
            assert_eq!(fec[1], 127);
            assert_eq!(&fec[2..4], &(sequence + index as u16 + 1).to_be_bytes());
            assert_eq!(&fec[4..8], &0u32.to_be_bytes());
            assert_eq!(&fec[8..12], &0u32.to_be_bytes());
            assert_eq!(fec[12], index as u8);
            assert_eq!(fec[13], 97);
            assert_eq!(&fec[14..16], &base.to_be_bytes());
            assert_eq!(&fec[16..20], &(u32::from(base) * 5).to_be_bytes());
            assert_eq!(&fec[20..24], &0u32.to_be_bytes());
        }
    }
}

#[test]
fn parity_matches_the_openfec_matrix_override() {
    let mut packetizer = AudioPacketizer::new(&config(false));
    let frames: Vec<Vec<u8>> = (0..4).map(|seed| opus_frame(seed, 48)).collect();
    let (_, fec) = run_block(&mut packetizer, &frames);

    let expected = model_parity(&frames, 48);
    assert_eq!(fec.len(), 2);
    for (index, packet) in fec.iter().enumerate() {
        assert_eq!(
            &packet[AUDIO_RTP_HEADER_SIZE + AUDIO_FEC_HEADER_SIZE..],
            expected[index].as_slice()
        );
    }
}

#[test]
fn lost_data_packets_are_recovered_like_the_client_does() {
    let mut packetizer = AudioPacketizer::new(&config(true));
    let frames: Vec<Vec<u8>> = (0..4).map(|seed| opus_frame(seed, 100)).collect();
    let (data, fec) = run_block(&mut packetizer, &frames);

    let mut decoder = ReedSolomon::new(4, 2).unwrap();
    decoder.set_parity_matrix(&AUDIO_PARITY_MATRIX).unwrap();

    for lost in [(0usize, 1usize), (0, 3), (1, 2), (2, 3), (1, 1)] {
        let mut shards: Vec<Option<Vec<u8>>> = data
            .iter()
            .map(|packet| Some(packet[AUDIO_RTP_HEADER_SIZE..].to_vec()))
            .chain(fec.iter().map(|packet| {
                Some(packet[AUDIO_RTP_HEADER_SIZE + AUDIO_FEC_HEADER_SIZE..].to_vec())
            }))
            .collect();
        shards[lost.0] = None;
        shards[lost.1] = None;
        decoder.reconstruct(&mut shards).unwrap();
        for index in 0..4 {
            assert_eq!(
                shards[index].as_deref().unwrap(),
                &data[index][AUDIO_RTP_HEADER_SIZE..],
                "lost {lost:?}, shard {index}"
            );
        }
    }
}

#[test]
fn shards_of_different_sizes_follow_the_persistent_buffer_model() {
    let mut packetizer = AudioPacketizer::new(&config(false));
    let mut model = vec![vec![0u8; AUDIO_MAX_BLOCK_SIZE]; 4];

    for sizes in [
        [10usize, 20, 30, 40],
        [40, 30, 20, 10],
        [10, 10, 10, 50],
        [8, 9, 7, 6],
    ] {
        let frames: Vec<Vec<u8>> = sizes
            .iter()
            .enumerate()
            .map(|(index, size)| opus_frame(index as u8 + 1, *size))
            .collect();
        for (index, frame) in frames.iter().enumerate() {
            model[index][..frame.len()].copy_from_slice(frame);
        }
        let (_, fec) = run_block(&mut packetizer, &frames);
        let length = sizes[3];
        let expected = model_parity(&model, length);
        for (index, packet) in fec.iter().enumerate() {
            assert_eq!(
                packet.len(),
                AUDIO_RTP_HEADER_SIZE + AUDIO_FEC_HEADER_SIZE + length
            );
            assert_eq!(
                &packet[AUDIO_RTP_HEADER_SIZE + AUDIO_FEC_HEADER_SIZE..],
                expected[index].as_slice(),
                "sizes {sizes:?}, parity {index}"
            );
        }
    }
}

#[test]
fn sequence_number_wraps_and_fec_sequence_numbers_wrap_with_it() {
    let mut packetizer = AudioPacketizer::new(&config(false));
    let mut packets = AudioPackets::new();
    let frame = opus_frame(1, 20);

    for _ in 0..65_535u32 {
        packetizer.packetize(&frame, &mut packets).unwrap();
    }
    assert_eq!(packetizer.sequence_number(), 65_535);

    packetizer.packetize(&frame, &mut packets).unwrap();
    assert_eq!(&packets.data()[2..4], &65_535u16.to_be_bytes());
    assert_eq!(packets.fec_packets().len(), 2);
    assert_eq!(&packets.fec_packets()[0][2..4], &0u16.to_be_bytes());
    assert_eq!(&packets.fec_packets()[1][2..4], &1u16.to_be_bytes());
    assert_eq!(&packets.fec_packets()[0][14..16], &65_532u16.to_be_bytes());
    assert_eq!(packetizer.sequence_number(), 0);

    packetizer.packetize(&frame, &mut packets).unwrap();
    assert_eq!(&packets.data()[2..4], &0u16.to_be_bytes());
}

#[test]
fn oversized_frames_are_rejected_without_advancing() {
    let mut plain = AudioPacketizer::new(&config(false));
    let mut packets = AudioPackets::new();
    let result = plain.packetize(&vec![0u8; AUDIO_MAX_BLOCK_SIZE + 1], &mut packets);
    assert_eq!(
        result,
        Err(AudioError::FrameTooLarge {
            length: AUDIO_MAX_BLOCK_SIZE + 1,
            capacity: AUDIO_MAX_BLOCK_SIZE
        })
    );
    assert_eq!(plain.sequence_number(), 0);

    let mut encrypted = AudioPacketizer::new(&config(true));
    let result = encrypted.packetize(&vec![0u8; AUDIO_MAX_BLOCK_SIZE], &mut packets);
    assert!(matches!(result, Err(AudioError::Encryption(_))));
    assert_eq!(encrypted.sequence_number(), 0);
    assert_eq!(encrypted.timestamp(), 0);
}

#[test]
fn key_id_is_read_big_endian_from_the_session_iv() {
    let mut other = config(true);
    other.session_iv = session_iv(0xffff_fffe);
    let mut packetizer = AudioPacketizer::new(&other);
    let mut packets = AudioPackets::new();
    let frame = opus_frame(2, 33);

    for sequence in 0u32..3 {
        packetizer.packetize(&frame, &mut packets).unwrap();
        let mut iv = [0u8; 16];
        iv[..4].copy_from_slice(&0xffff_fffeu32.wrapping_add(sequence).to_be_bytes());
        let decryptor = cbc::Decryptor::<Aes128>::new(
            GenericArray::from_slice(&KEY),
            GenericArray::from_slice(&iv),
        );
        let mut buffer = packets.data()[AUDIO_RTP_HEADER_SIZE..].to_vec();
        let plaintext = decryptor.decrypt_padded_mut::<Pkcs7>(&mut buffer).unwrap();
        assert_eq!(plaintext, frame.as_slice());
    }
}
