mod support;

use std::net::UdpSocket;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use aes::Aes128;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, KeyIvInit};
use fec_rs::ReedSolomon;
use meta_deck_proto::audio::packetizer::AUDIO_PARITY_MATRIX;
use meta_deck_proto::crypto::{GcmCipher, SS_ENC_AUDIO, SS_ENC_CONTROL_V2};
use meta_deck_stream::{
    Broadcast, BroadcastConfig, HdrInfo, HostStreamConfig, SessionState, StreamPorts, VideoPacket,
    VideoReplacement,
};
use support::{
    AUDIO_PACKET_DURATION, BLOCK_SIZE, CONNECT_DATA, ControlClient, GCM_KEY, Harness, Options,
    PACKET_SIZE, SESSION_IV, SourceCommand, UdpClient, encoded_frame, wait_until,
};

const VIDEO_PREFIX: usize = 32;
const SHARD_PAYLOAD: usize = PACKET_SIZE - 16;

fn pseudo_random(length: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..length)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect()
}

struct VideoShard {
    iv_counter: u64,
    frame_number: u32,
    bytes: Vec<u8>,
}

fn decode_video_packet(packet: &[u8], encrypted: bool) -> VideoShard {
    if !encrypted {
        assert_eq!(packet.len(), BLOCK_SIZE);
        return VideoShard {
            iv_counter: 0,
            frame_number: 0,
            bytes: packet.to_vec(),
        };
    }
    assert_eq!(packet.len(), BLOCK_SIZE + VIDEO_PREFIX);
    let iv = &packet[0..12];
    assert_eq!(iv[11], b'V');
    let iv_counter = u64::from_le_bytes(iv[..8].try_into().unwrap());
    let frame_number = u32::from_le_bytes(packet[12..16].try_into().unwrap());
    let tag = &packet[16..32];
    let mut shard = packet[VIDEO_PREFIX..].to_vec();
    GcmCipher::new(&GCM_KEY)
        .decrypt_detached(iv, &mut shard, tag)
        .unwrap();
    VideoShard {
        iv_counter,
        frame_number,
        bytes: shard,
    }
}

struct VideoFrame {
    header: [u8; 8],
    data: Vec<u8>,
    first_sequence: u16,
    rtp_timestamp: u32,
    shards: usize,
    first_iv_counter: u64,
}

fn fec_info(shard: &[u8]) -> u32 {
    u32::from_le_bytes(shard[28..32].try_into().unwrap())
}

fn assemble_video_frame(
    datagrams: &[Vec<u8>],
    encrypted: bool,
    drop_data_index: Option<usize>,
) -> VideoFrame {
    let decoded: Vec<VideoShard> = datagrams
        .iter()
        .map(|packet| decode_video_packet(packet, encrypted))
        .collect();
    let first_info = fec_info(&decoded[0].bytes);
    let data_shards = ((first_info >> 22) & 0x3FF) as usize;
    let total = decoded.len();
    let parity_shards = total - data_shards;

    for (index, shard) in decoded.iter().enumerate() {
        let info = fec_info(&shard.bytes);
        assert_eq!(((info >> 12) & 0x3FF) as usize, index);
        assert_eq!(((info >> 22) & 0x3FF) as usize, data_shards);
        assert_eq!(
            u16::from_be_bytes(shard.bytes[2..4].try_into().unwrap()),
            u16::from_be_bytes(decoded[0].bytes[2..4].try_into().unwrap())
                .wrapping_add(index as u16)
        );
        if encrypted {
            assert_eq!(shard.iv_counter, decoded[0].iv_counter + index as u64);
        }
    }

    let mut shards: Vec<Option<Vec<u8>>> = decoded
        .iter()
        .map(|shard| Some(shard.bytes.clone()))
        .collect();
    if let Some(index) = drop_data_index {
        shards[index] = None;
        let encoder = ReedSolomon::new(data_shards, parity_shards).unwrap();
        encoder.reconstruct(&mut shards).unwrap();
    }

    let mut stream = Vec::new();
    for shard in shards.iter().take(data_shards) {
        stream.extend_from_slice(&shard.as_ref().unwrap()[32..]);
    }
    assert_eq!(shards[0].as_ref().unwrap().len(), BLOCK_SIZE);
    let mut header = [0u8; 8];
    header.copy_from_slice(&stream[..8]);
    VideoFrame {
        header,
        data: stream[8..].to_vec(),
        first_sequence: u16::from_be_bytes(decoded[0].bytes[2..4].try_into().unwrap()),
        rtp_timestamp: u32::from_be_bytes(decoded[0].bytes[4..8].try_into().unwrap()),
        shards: total,
        first_iv_counter: decoded[0].iv_counter,
    }
}

fn establish(harness: &Harness) -> (ControlClient, UdpClient, UdpClient) {
    let mut control = ControlClient::connect(harness.control_addr(), CONNECT_DATA);
    assert!(
        control.pump_until(Duration::from_secs(3), |client| client.connected),
        "ENet client did not connect"
    );
    let video = UdpClient::new(harness.video_addr());
    let audio = UdpClient::new(harness.audio_addr());
    let started = wait_until(Duration::from_secs(5), || {
        video.session_ping(0);
        audio.session_ping(0);
        let log = harness.log.lock().unwrap();
        log.video_started && log.audio_started
    });
    assert!(started, "video/audio sources did not start");
    (control, video, audio)
}

fn start_video_flow(harness: &Harness, video: &UdpClient) -> Vec<Vec<u8>> {
    let packet = VideoPacket {
        frame: encoded_frame(pseudo_random(5000, 1), 1, true),
        frame_timestamp: Some(Instant::now() - Duration::from_millis(20)),
        replacements: vec![VideoReplacement {
            old: pseudo_random(5000, 1)[100..104].to_vec(),
            new: vec![0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF],
        }],
    };
    let _ = harness.video_commands.send(SourceCommand::Frame(packet));
    match video.ping_until_data(Duration::from_secs(5), false) {
        Some(first) => video.collect_until_idle(Some(first), Duration::from_millis(300)),
        None => Vec::new(),
    }
}

#[test]
fn encrypted_video_with_fec_recovery_and_replacements() {
    let harness = Harness::start(Options::default());
    let (_control, video, _audio) = establish(&harness);

    let datagrams = start_video_flow(&harness, &video);
    assert!(!datagrams.is_empty(), "no video packets arrived");

    let frame = assemble_video_frame(&datagrams, true, Some(1));
    assert_eq!(frame.header[0], 0x01);
    assert_eq!(frame.header[3], 2);
    let latency = u16::from_le_bytes([frame.header[1], frame.header[2]]);
    assert!(latency >= 200, "latency {latency}");
    assert!(latency < 20_000, "latency {latency}");

    let mut expected = pseudo_random(5000, 1);
    expected.splice(100..104, [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
    let last_payload = u16::from_le_bytes([frame.header[4], frame.header[5]]) as usize;
    assert_eq!(last_payload, (expected.len() + 8) % SHARD_PAYLOAD);
    assert_eq!(&frame.data[..expected.len()], &expected[..]);
    assert!(frame.data[expected.len()..].iter().all(|byte| *byte == 0));
    assert_eq!(frame.first_sequence, 0);
    assert_eq!(frame.first_iv_counter, 0);

    let frame_number = decode_video_packet(&datagrams[0], true).frame_number;
    assert_eq!(frame_number, 1);

    let _ = harness
        .video_commands
        .send(SourceCommand::Frame(VideoPacket {
            frame: encoded_frame(pseudo_random(800, 2), 2, false),
            frame_timestamp: None,
            replacements: Vec::new(),
        }));
    let first = video.receive().or_else(|| video.receive());
    let second = video.collect_until_idle(first, Duration::from_millis(300));
    let frame2 = assemble_video_frame(&second, true, None);
    assert_eq!(frame2.header[3], 1);
    assert_eq!(u16::from_le_bytes([frame2.header[1], frame2.header[2]]), 0);
    assert_eq!(&frame2.data[..800], &pseudo_random(800, 2)[..]);
    assert_eq!(frame2.first_sequence as usize, frame.shards);
    assert_eq!(frame2.first_iv_counter as usize, frame.shards);
    let _ = frame2.rtp_timestamp;
}

#[test]
fn plain_video_when_encryption_is_off() {
    let harness = Harness::start(Options {
        encryption_flags: SS_ENC_CONTROL_V2,
        ..Options::default()
    });
    let (_control, video, _audio) = establish(&harness);
    let datagrams = start_video_flow(&harness, &video);
    assert!(!datagrams.is_empty());
    let frame = assemble_video_frame(&datagrams, false, Some(0));
    let mut expected = pseudo_random(5000, 1);
    expected.splice(100..104, [0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
    assert_eq!(&frame.data[..expected.len()], &expected[..]);
}

struct AudioPacket {
    packet_type: u8,
    sequence: u16,
    timestamp: u32,
    payload: Vec<u8>,
    fec_header: Option<(u8, u16, u32)>,
}

fn parse_audio(datagram: &[u8]) -> AudioPacket {
    assert_eq!(datagram[0], 0x80);
    let packet_type = datagram[1];
    let sequence = u16::from_be_bytes(datagram[2..4].try_into().unwrap());
    let timestamp = u32::from_be_bytes(datagram[4..8].try_into().unwrap());
    assert_eq!(&datagram[8..12], &[0, 0, 0, 0]);
    if packet_type == 127 {
        let header = &datagram[12..24];
        assert_eq!(header[1], 97);
        AudioPacket {
            packet_type,
            sequence,
            timestamp,
            payload: datagram[24..].to_vec(),
            fec_header: Some((
                header[0],
                u16::from_be_bytes(header[2..4].try_into().unwrap()),
                u32::from_be_bytes(header[4..8].try_into().unwrap()),
            )),
        }
    } else {
        AudioPacket {
            packet_type,
            sequence,
            timestamp,
            payload: datagram[12..].to_vec(),
            fec_header: None,
        }
    }
}

fn decrypt_audio(payload: &[u8], sequence: u16) -> Vec<u8> {
    let key_id = u32::from_be_bytes(SESSION_IV[..4].try_into().unwrap());
    let mut iv = [0u8; 16];
    iv[..4].copy_from_slice(&key_id.wrapping_add(u32::from(sequence)).to_be_bytes());
    let mut buffer = payload.to_vec();
    let plain = cbc::Decryptor::<Aes128>::new((&GCM_KEY).into(), (&iv).into())
        .decrypt_padded_mut::<Pkcs7>(&mut buffer)
        .unwrap();
    plain.to_vec()
}

#[test]
fn encrypted_audio_with_fec_recovery() {
    let harness = Harness::start(Options::default());
    let (_control, _video, audio) = establish(&harness);

    let frames: Vec<Vec<u8>> = (0..8)
        .map(|index| pseudo_random(100, 100 + index))
        .collect();
    for frame in &frames {
        let _ = harness.audio_packets.send(frame.clone());
    }
    let datagrams = match audio.ping_until_data(Duration::from_secs(5), false) {
        Some(first) => audio.collect_until_idle(Some(first), Duration::from_millis(300)),
        None => Vec::new(),
    };
    assert!(
        datagrams.len() >= 6,
        "got {} audio datagrams",
        datagrams.len()
    );

    let parsed: Vec<AudioPacket> = datagrams
        .iter()
        .map(|datagram| parse_audio(datagram))
        .collect();
    let data: Vec<&AudioPacket> = parsed
        .iter()
        .filter(|packet| packet.packet_type == 97)
        .collect();
    let fec: Vec<&AudioPacket> = parsed
        .iter()
        .filter(|packet| packet.packet_type == 127)
        .collect();

    for (index, packet) in data.iter().enumerate() {
        assert_eq!(packet.sequence as usize, index);
        assert_eq!(packet.timestamp, index as u32 * AUDIO_PACKET_DURATION);
    }
    assert_eq!(data.len(), frames.len());
    assert_eq!(fec.len(), 4);

    let block: Vec<&&AudioPacket> = data.iter().take(4).collect();
    let block_fec: Vec<&&AudioPacket> = fec.iter().take(2).collect();
    for (index, packet) in block_fec.iter().enumerate() {
        let (shard_index, base_sequence, base_timestamp) = packet.fec_header.unwrap();
        assert_eq!(shard_index as usize, index);
        assert_eq!(base_sequence, 0);
        assert_eq!(base_timestamp, 0);
        assert_eq!(packet.sequence as usize, 3 + index + 1);
    }

    let mut shards: Vec<Option<Vec<u8>>> = block
        .iter()
        .map(|packet| Some(packet.payload.clone()))
        .chain(block_fec.iter().map(|packet| Some(packet.payload.clone())))
        .collect();
    shards[2] = None;
    let mut encoder = ReedSolomon::new(4, 2).unwrap();
    encoder.set_parity_matrix(&AUDIO_PARITY_MATRIX).unwrap();
    encoder.reconstruct(&mut shards).unwrap();

    for (index, shard) in shards.iter().take(4).enumerate() {
        let plain = decrypt_audio(shard.as_ref().unwrap(), index as u16);
        assert_eq!(plain, frames[index], "audio frame {index}");
    }
}

#[test]
fn control_messages_reach_the_video_source_and_input_pipeline() {
    let harness = Harness::start(Options::default());
    let (mut control, video, _audio) = establish(&harness);
    let _ = start_video_flow(&harness, &video);

    control.send_encrypted(0x0302, &[0, 0, 0, 0]);
    assert!(wait_until(Duration::from_secs(3), || {
        harness.log.lock().unwrap().idr_requests >= 1
    }));

    let mut invalidate = Vec::new();
    invalidate.extend_from_slice(&3i64.to_le_bytes());
    invalidate.extend_from_slice(&5i64.to_le_bytes());
    control.send_encrypted(0x0301, &invalidate);
    assert!(wait_until(Duration::from_secs(3), || {
        harness.log.lock().unwrap().invalidations == vec![(3, 5)]
    }));

    control.send_encrypted(0x0201, &[0u8; 16]);
    control.send_encrypted(0x0305, &[0, 0, 0, 0]);
    control.send_periodic_ping();

    let mut mouse = Vec::new();
    mouse.extend_from_slice(&8u32.to_be_bytes());
    mouse.extend_from_slice(&7u32.to_le_bytes());
    mouse.extend_from_slice(&5i16.to_be_bytes());
    mouse.extend_from_slice(&(-3i16).to_be_bytes());
    control.send_encrypted(0x0206, &mouse);
    assert!(wait_until(Duration::from_secs(3), || {
        harness
            .platform
            .log
            .lock()
            .unwrap()
            .iter()
            .any(|entry| entry == "move_mouse 5 -3")
    }));

    let mut arrival = Vec::new();
    arrival.extend_from_slice(&12u32.to_be_bytes());
    arrival.extend_from_slice(&0x5500_0004u32.to_le_bytes());
    arrival.extend_from_slice(&[0, 1]);
    arrival.extend_from_slice(&0u16.to_le_bytes());
    arrival.extend_from_slice(&0u32.to_le_bytes());
    control.send_encrypted(0x0206, &arrival);
    assert!(wait_until(Duration::from_secs(3), || {
        harness.platform.feedback.lock().unwrap().is_some()
    }));

    let sender = harness.platform.feedback.lock().unwrap().clone().unwrap();
    sender
        .send(meta_deck_platform::Feedback::Rumble {
            id: 0,
            low_freq: 0x1234,
            high_freq: 0x5678,
        })
        .unwrap();
    assert!(control.pump_until(Duration::from_secs(3), |client| {
        client.find_message(0x010b).is_some()
    }));
    let rumble = control.find_message(0x010b).unwrap();
    assert_eq!(
        u32::from_le_bytes(rumble[0..4].try_into().unwrap()),
        0x00C0_FFEE
    );
    assert_eq!(u16::from_le_bytes(rumble[4..6].try_into().unwrap()), 0);
    assert_eq!(u16::from_le_bytes(rumble[6..8].try_into().unwrap()), 0x1234);
    assert_eq!(
        u16::from_le_bytes(rumble[8..10].try_into().unwrap()),
        0x5678
    );

    let _ = harness.video_commands.send(SourceCommand::Hdr(HdrInfo {
        enabled: true,
        metadata: meta_deck_proto::HdrMetadata {
            max_display_luminance: 1000,
            ..Default::default()
        },
    }));
    assert!(control.pump_until(Duration::from_secs(3), |client| {
        client.find_message(0x010e).is_some()
    }));
    let hdr = control.find_message(0x010e).unwrap();
    assert_eq!(hdr[0], 1);
    assert_eq!(
        u16::from_le_bytes(hdr[1 + 16..1 + 18].try_into().unwrap()),
        1000
    );

    assert_eq!(harness.session.state(), SessionState::Running);
}

#[test]
fn host_shutdown_terminates_the_client_gracefully() {
    let harness = Harness::start(Options::default());
    let (mut control, _video, _audio) = establish(&harness);
    control.send_periodic_ping();

    harness.host_shutdown.raise();
    assert!(control.pump_until(Duration::from_secs(5), |client| {
        client.find_message(0x0109).is_some()
    }));
    let termination = control.find_message(0x0109).unwrap();
    assert_eq!(
        u32::from_be_bytes(termination[..4].try_into().unwrap()),
        0x8003_0023
    );

    harness.session.stop();
    harness.session.join();
    assert!(harness.log.lock().unwrap().video_ended);
    assert!(harness.log.lock().unwrap().audio_ended);
}

#[test]
fn periodic_pings_keep_the_session_alive_and_silence_stops_it() {
    let harness = Harness::start(Options {
        ping_timeout: Duration::from_millis(1500),
        ..Options::default()
    });
    let (mut control, _video, _audio) = establish(&harness);

    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        control.send_periodic_ping();
        control.pump(Duration::from_millis(250));
        assert_eq!(harness.session.state(), SessionState::Running);
    }

    assert!(wait_until(Duration::from_secs(5), || {
        harness.session.state() == SessionState::Stopping
    }));
    harness.session.join();
    assert!(harness.log.lock().unwrap().video_ended);
}

#[test]
fn client_disconnect_stops_the_session() {
    let harness = Harness::start(Options::default());
    let (mut control, _video, _audio) = establish(&harness);
    control.send_periodic_ping();
    control.pump(Duration::from_millis(100));
    control.disconnect();
    assert!(wait_until(Duration::from_secs(5), || {
        harness.session.state() == SessionState::Stopping
    }));
    harness.session.join();
}

#[test]
fn unknown_connect_data_is_rejected() {
    let harness = Harness::start(Options::default());
    let mut intruder = ControlClient::connect(harness.control_addr(), CONNECT_DATA ^ 1);
    intruder.pump_until(Duration::from_secs(3), |client| client.disconnected);
    assert!(intruder.disconnected);
    assert_eq!(harness.session.state(), SessionState::Running);

    let mut legit = ControlClient::connect(harness.control_addr(), CONNECT_DATA);
    assert!(legit.pump_until(Duration::from_secs(3), |client| client.connected));
}

#[test]
fn missing_initial_ping_stops_the_session() {
    let harness = Harness::start(Options {
        ping_timeout: Duration::from_millis(600),
        ..Options::default()
    });
    assert!(wait_until(Duration::from_secs(5), || {
        harness.session.state() == SessionState::Stopping
    }));
    harness.session.join();
}

#[test]
fn legacy_clients_ping_by_address_and_match_the_control_peer_by_ip() {
    let harness = Harness::start(Options {
        ml_feature_flags: 0,
        ..Options::default()
    });
    let mut control = ControlClient::connect(harness.control_addr(), 0);
    assert!(control.pump_until(Duration::from_secs(3), |client| client.connected));
    control.send_periodic_ping();

    let video = UdpClient::new(harness.video_addr());
    let _ = harness
        .video_commands
        .send(SourceCommand::Frame(VideoPacket {
            frame: encoded_frame(pseudo_random(300, 9), 1, true),
            frame_timestamp: Some(Instant::now()),
            replacements: Vec::new(),
        }));
    let first = video.ping_until_data(Duration::from_secs(5), true);
    assert!(first.is_some(), "legacy ping did not start the video flow");
}

#[test]
fn broadcast_is_shared_between_sessions_and_released_after_the_last() {
    support::init_tracing();
    let broadcast = Broadcast::new(BroadcastConfig {
        host_config: HostStreamConfig {
            bind_address: Some("127.0.0.1".parse().unwrap()),
            ports: StreamPorts {
                video: 0,
                control: 0,
                audio: 0,
            },
            ..HostStreamConfig::default()
        },
        ..BroadcastConfig::default()
    });
    let first = broadcast.acquire().unwrap();
    let second = broadcast.acquire().unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &second));
    let ports = first.ports();
    assert_ne!(ports.control, 0);
    drop(first);
    drop(second);

    let third = broadcast.acquire().unwrap();
    assert_ne!(third.ports().video, 0);
}

#[test]
fn ports_are_released_when_the_app_ends_before_the_session() {
    let running = Arc::new(AtomicBool::new(true));
    let harness = Harness::start(Options {
        app_running: Some(Arc::clone(&running)),
        ..Options::default()
    });
    let (mut control, _video, _audio) = establish(&harness);
    control.send_periodic_ping();
    control.pump(Duration::from_millis(100));

    running.store(false, Ordering::SeqCst);
    assert!(control.pump_until(Duration::from_secs(5), |client| {
        client.find_message(0x0109).is_some()
    }));
    assert!(wait_until(Duration::from_secs(5), || {
        harness.session.state() == SessionState::Stopping
    }));
    harness.session.join();

    let ports = harness.ports;
    drop(harness);
    for port in [ports.video, ports.audio] {
        assert!(
            wait_until(Duration::from_secs(5), || {
                UdpSocket::bind(("127.0.0.1", port)).is_ok()
            }),
            "port {port} is still bound after the session ended"
        );
    }
}

#[test]
fn encryption_flags_are_independent_per_stream() {
    let harness = Harness::start(Options {
        encryption_flags: SS_ENC_CONTROL_V2 | SS_ENC_AUDIO,
        ..Options::default()
    });
    let (_control, video, _audio) = establish(&harness);
    let datagrams = start_video_flow(&harness, &video);
    assert!(!datagrams.is_empty());
    assert_eq!(datagrams[0].len(), BLOCK_SIZE);
}
