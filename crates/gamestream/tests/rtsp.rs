mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{HttpResponse, LOOPBACK, MoonlightClient, TestServer, https_get, xml_attribute};
use meta_deck_gamestream::crypto::GcmCipher;
use meta_deck_gamestream::rtsp_crypto;
use meta_deck_gamestream::rtsp_message::{self, RtspKind, RtspMessage};
use meta_deck_gamestream::{SessionState, StreamConfig, StreamSession};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const RIKEY: [u8; 16] = [
    0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff,
];

async fn paired_server(
    tweak: impl FnOnce(&mut meta_deck_gamestream::GameStreamConfig),
) -> (TestServer, MoonlightClient) {
    let server: TestServer = TestServer::start_with(tweak).await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    client.pair_successfully(&server).await;
    (server, client)
}

async fn launch(server: &TestServer, client: &MoonlightClient, extra: &str) -> HttpResponse {
    let response: HttpResponse =
        https_get(server.https_port, &client.launch_query(extra), Some(client))
            .await
            .expect("launch");
    assert_eq!(
        xml_attribute(&response.text(), "status_code").as_deref(),
        Some("200"),
        "{}",
        response.text()
    );
    response
}

async fn exchange(port: u16, request: &[u8]) -> Vec<u8> {
    let mut stream: TcpStream = TcpStream::connect((LOOPBACK, port)).await.expect("connect");
    stream.write_all(request).await.expect("write");
    let mut data: Vec<u8> = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut data))
        .await
        .expect("server closes the connection")
        .expect("read");
    data
}

fn request(
    command: &str,
    target: &str,
    sequence: u32,
    extra_headers: &str,
    payload: &str,
) -> String {
    let mut text: String = format!(
        "{command} {target} RTSP/1.0\r\nCSeq: {sequence}\r\nX-GS-ClientVersion: 14\r\nHost: 192.0.2.10\r\n{extra_headers}"
    );
    if !payload.is_empty() {
        text.push_str(&format!(
            "Content-type: application/sdp\r\nContent-length: {}\r\n",
            payload.len()
        ));
    }
    text.push_str("\r\n");
    text.push_str(payload);
    text
}

fn announce_sdp(overrides: &[(&str, &str)]) -> String {
    let mut attributes: Vec<(String, String)> = [
        ("x-ml-general.featureFlags", "3"),
        ("x-ss-general.encryptionEnabled", "1"),
        ("x-ss-video[0].chromaSamplingType", "0"),
        ("x-nv-video[0].clientViewportWd", "1920"),
        ("x-nv-video[0].clientViewportHt", "1080"),
        ("x-nv-video[0].maxFPS", "60"),
        ("x-nv-video[0].packetSize", "1392"),
        ("x-nv-vqos[0].bw.maximumBitrateKbps", "20000"),
        ("x-ml-video.configuredBitrateKbps", "20000"),
        ("x-nv-vqos[0].qosTrafficType", "5"),
        ("x-nv-aqos.qosTrafficType", "4"),
        ("x-nv-general.featureFlags", "135"),
        ("x-nv-general.useReliableUdp", "1"),
        ("x-nv-video[0].videoEncoderSlicesPerFrame", "1"),
        ("x-nv-vqos[0].bitStreamFormat", "1"),
        ("x-nv-video[0].dynamicRangeMode", "1"),
        ("x-nv-video[0].maxNumReferenceFrames", "0"),
        ("x-nv-video[0].clientRefreshRateX100", "6000"),
        ("x-nv-audio.surround.numChannels", "2"),
        ("x-nv-audio.surround.channelMask", "3"),
        ("x-nv-audio.surround.AudioQuality", "1"),
        ("x-nv-aqos.packetDuration", "5"),
        ("x-nv-video[0].encoderCscMode", "1"),
    ]
    .iter()
    .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
    .collect();
    for (name, value) in overrides {
        match attributes.iter_mut().find(|(existing, _)| existing == name) {
            Some(entry) => entry.1 = (*value).to_string(),
            None => attributes.push(((*name).to_string(), (*value).to_string())),
        }
    }
    let mut sdp: String =
        String::from("v=0\r\no=android 0 14 IN IPv4 192.0.2.10\r\ns=NVIDIA Streaming Client\r\n");
    for (name, value) in attributes {
        sdp.push_str(&format!("a={name}:{value} \r\n"));
    }
    sdp.push_str("t=0 0\r\nm=video 47998  \r\n");
    sdp
}

fn parse_response(raw: &[u8]) -> (RtspMessage, Vec<u8>) {
    let message: RtspMessage = rtsp_message::parse_message(raw).expect("response parses");
    (message.clone(), message.payload)
}

fn status_of(message: &RtspMessage) -> i32 {
    match &message.kind {
        RtspKind::Response { status_code, .. } => *status_code,
        RtspKind::Request { .. } => panic!("expected a response"),
    }
}

#[tokio::test]
async fn connections_without_a_pending_launch_session_are_closed_immediately() {
    let (server, _client) = paired_server(|_| {}).await;
    let mut stream: TcpStream = TcpStream::connect((LOOPBACK, server.rtsp_port))
        .await
        .expect("connect");
    let _ = stream
        .write_all(request("OPTIONS", "rtsp://x", 1, "", "").as_bytes())
        .await;
    let mut data: Vec<u8> = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut data)).await;
    assert!(data.is_empty());
}

#[tokio::test]
async fn options_describe_setup_and_play_follow_sunshine() {
    let (server, client) = paired_server(|_| {}).await;
    launch(&server, &client, "&corever=0").await;

    let options: Vec<u8> = exchange(
        server.rtsp_port,
        request("OPTIONS", "rtsp://127.0.0.1:48010", 1, "", "").as_bytes(),
    )
    .await;
    assert_eq!(options, b"RTSP/1.0 200 OK\r\nCSeq: 1\r\n\r\n");

    let describe: Vec<u8> = exchange(
        server.rtsp_port,
        request(
            "DESCRIBE",
            "rtsp://127.0.0.1:48010",
            2,
            "Accept: application/sdp\r\n",
            "",
        )
        .as_bytes(),
    )
    .await;
    let (message, payload) = parse_response(&describe);
    assert_eq!(status_of(&message), 200);
    assert_eq!(message.sequence_number, 2);
    assert_eq!(
        String::from_utf8(payload).expect("sdp"),
        "a=x-ss-general.featureFlags:3\n\
         a=x-ss-general.encryptionSupported:5\n\
         a=x-ss-general.encryptionRequested:1\n\
         a=x-nv-video[0].refPicInvalidation:1\n\
         sprop-parameter-sets=AAAAAU\n\
         a=fmtp:97 surround-params=21101\n\
         a=fmtp:97 surround-params=21101\n\
         a=fmtp:97 surround-params=642012453\n\
         a=fmtp:97 surround-params=660012345\n\
         a=fmtp:97 surround-params=85301245673\n\
         a=fmtp:97 surround-params=88001234567\n"
    );

    let session_id: String = server
        .host
        .with(|state| state.launches[0].session.control_connect_data.to_string());
    let ping_payload: String = server
        .host
        .with(|state| state.launches[0].session.av_ping_payload.clone());
    for (stream_type, port, header, value) in [
        (
            "audio/0/0",
            48000,
            "X-SS-Ping-Payload",
            ping_payload.clone(),
        ),
        (
            "video/0/0",
            47998,
            "X-SS-Ping-Payload",
            ping_payload.clone(),
        ),
        (
            "control/13/0",
            47999,
            "X-SS-Connect-Data",
            session_id.clone(),
        ),
    ] {
        let target: String = format!("streamid={stream_type}");
        let setup: Vec<u8> = exchange(
            server.rtsp_port,
            request(
                "SETUP",
                &target,
                3,
                "Transport: unicast;X-GS-ClientPort=50000-50001\r\n",
                "",
            )
            .as_bytes(),
        )
        .await;
        let expected: String = format!(
            "RTSP/1.0 200 OK\r\nCSeq: 3\r\nSession: DEADBEEFCAFE;timeout = 90\r\n\
             Transport: server_port={port}\r\n{header}: {value}\r\n\r\n"
        );
        assert_eq!(
            String::from_utf8(setup).expect("utf8"),
            expected,
            "{stream_type}"
        );
    }

    let play: Vec<u8> = exchange(
        server.rtsp_port,
        request("PLAY", "streamid=video", 7, "Session: DEADBEEFCAFE\r\n", "").as_bytes(),
    )
    .await;
    assert_eq!(play, b"RTSP/1.0 200 OK\r\nCSeq: 7\r\n\r\n");
}

#[tokio::test]
async fn unknown_commands_and_streams_return_404_without_headers() {
    let (server, client) = paired_server(|_| {}).await;
    launch(&server, &client, "").await;
    for (command, target) in [
        ("TEARDOWN", "streamid=video"),
        ("SETUP", "streamid=unknown/0/0"),
        ("SETUP", "no-equals-sign"),
        ("GET_PARAMETER", "x"),
    ] {
        let response: Vec<u8> = exchange(
            server.rtsp_port,
            request(command, target, 4, "", "").as_bytes(),
        )
        .await;
        assert_eq!(
            response, b"RTSP/1.0 404 NOT FOUND\r\n\r\n",
            "{command} {target}"
        );
    }
}

#[tokio::test]
async fn malformed_requests_get_a_400() {
    let (server, client) = paired_server(|_| {}).await;
    launch(&server, &client, "").await;
    let response: Vec<u8> = exchange(
        server.rtsp_port,
        b"OPTIONS rtsp://x HTTP/1.1\r\nCSeq: 1\r\n\r\n",
    )
    .await;
    assert_eq!(response, b"RTSP/1.0 400 BAD REQUEST\r\n\r\n");

    let prefix: &str = "OPTIONS rtsp://x RTSP/1.0\r\nCSeq: 1\r\nJunk: ";
    let oversized: String = format!("{prefix}{}", "x".repeat(2048 - prefix.len()));
    assert_eq!(oversized.len(), 2048);
    let response: Vec<u8> = exchange(server.rtsp_port, oversized.as_bytes()).await;
    assert_eq!(response, b"RTSP/1.0 400 BAD REQUEST\r\n\r\n");
}

#[tokio::test]
async fn announce_hands_the_parsed_stream_configuration_to_the_host() {
    let (server, client) = paired_server(|_| {}).await;
    launch(&server, &client, "&corever=0&continuousAudio=1").await;
    server
        .host
        .with(|state| state.info.video.active_hevc_mode = 3);

    let sdp: String = announce_sdp(&[]);
    let response: Vec<u8> = exchange(
        server.rtsp_port,
        request(
            "ANNOUNCE",
            "streamid=control/13/0",
            9,
            "Session: DEADBEEFCAFE\r\n",
            &sdp,
        )
        .as_bytes(),
    )
    .await;
    assert_eq!(response, b"RTSP/1.0 200 OK\r\nCSeq: 9\r\n\r\n");

    server.host.with(|state| {
        assert_eq!(state.started.len(), 1);
        let started = &state.started[0];
        let config: StreamConfig = started.config;
        assert_eq!(config.video.width, 1920);
        assert_eq!(config.video.height, 1080);
        assert_eq!(config.video.framerate, 60);
        assert_eq!(config.video.framerate_x100, 6000);
        assert_eq!(config.video.video_format, 1);
        assert_eq!(config.video.dynamic_range, 1);
        assert_eq!(config.video.encoder_csc_mode, 1);
        assert_eq!(config.video.num_ref_frames, 0);
        assert_eq!(config.video.slices_per_frame, 1);
        assert_eq!(config.packet_size, 1392);
        assert!(config.audio.flags.high_quality);
        assert!(config.audio.flags.continuous_audio);
        assert!(!config.audio.flags.host_audio);
        assert_eq!(config.audio.channels, 2);
        assert_eq!(config.audio.mask, 3);
        assert_eq!(config.encryption_flags_enabled, 1);
        assert_eq!(started.launch_session.id, 1);
        assert_eq!(started.launch_session.client_cert, client.certificate_pem);
        assert_eq!(started.client_address, LOOPBACK);
        assert_eq!(state.sessions.len(), 1);
    });
    assert_eq!(server.game_stream.session_count().await, 1);

    server.game_stream.clear_launch_session(1);
    let mut closed: TcpStream = TcpStream::connect((LOOPBACK, server.rtsp_port))
        .await
        .expect("connect");
    let _ = closed
        .write_all(b"OPTIONS rtsp://x RTSP/1.0\r\nCSeq: 1\r\n\r\n")
        .await;
    let mut data: Vec<u8> = Vec::new();
    let _ = closed.read_to_end(&mut data).await;
    assert!(data.is_empty());

    server.game_stream.terminate_sessions().await;
    let session = server.host.with(|state| state.sessions[0].clone());
    assert_eq!(session.stops.load(Ordering::SeqCst), 1);
    assert_eq!(session.state(), SessionState::Stopped);
    assert_eq!(server.game_stream.session_count().await, 0);
}

#[tokio::test]
async fn announce_errors_map_to_sunshine_status_codes() {
    let (server, client) = paired_server(|_| {}).await;
    launch(&server, &client, "&corever=0").await;

    let missing: String = announce_sdp(&[]).replace("a=x-nv-video[0].maxFPS:60 \r\n", "");
    let response: Vec<u8> = exchange(
        server.rtsp_port,
        request("ANNOUNCE", "streamid=control/13/0", 1, "", &missing).as_bytes(),
    )
    .await;
    assert_eq!(response, b"RTSP/1.0 400 BAD REQUEST\r\nCSeq: 1\r\n\r\n");

    server
        .host
        .with(|state| state.info.video.active_hevc_mode = 1);
    let hevc: String = announce_sdp(&[]);
    let response: Vec<u8> = exchange(
        server.rtsp_port,
        request("ANNOUNCE", "streamid=control/13/0", 2, "", &hevc).as_bytes(),
    )
    .await;
    assert_eq!(response, b"RTSP/1.0 400 BAD REQUEST\r\nCSeq: 2\r\n\r\n");

    server.host.with(|state| {
        state.info.video.active_hevc_mode = 2;
        state.start_failure = Some("no encoder".to_string());
    });
    let response: Vec<u8> = exchange(
        server.rtsp_port,
        request("ANNOUNCE", "streamid=control/13/0", 3, "", &hevc).as_bytes(),
    )
    .await;
    assert_eq!(
        response,
        b"RTSP/1.0 500 Internal Server Error\r\nCSeq: 3\r\n\r\n"
    );
    assert_eq!(server.game_stream.session_count().await, 0);
}

#[tokio::test]
async fn mandatory_encryption_forbids_announce_without_video_and_audio_encryption() {
    let (server, client) = paired_server(|config| {
        config.stream.lan_encryption_mode = meta_deck_gamestream::EncryptionMode::Mandatory;
    })
    .await;
    launch(&server, &client, "&corever=1").await;
    server
        .host
        .with(|state| state.info.video.active_hevc_mode = 3);
    let cipher: GcmCipher = GcmCipher::new(&RIKEY).expect("cipher");

    let describe: Vec<u8> = encrypted_exchange(
        server.rtsp_port,
        &cipher,
        1,
        &request("DESCRIBE", "rtspenc://127.0.0.1:48010", 1, "", ""),
    )
    .await;
    let (_, payload) = parse_response(&describe);
    let sdp: String = String::from_utf8(payload).expect("sdp");
    assert!(sdp.contains("a=x-ss-general.encryptionSupported:7\n"));
    assert!(sdp.contains("a=x-ss-general.encryptionRequested:7\n"));

    let forbidden: Vec<u8> = encrypted_exchange(
        server.rtsp_port,
        &cipher,
        2,
        &request(
            "ANNOUNCE",
            "streamid=control/13/0",
            2,
            "",
            &announce_sdp(&[]),
        ),
    )
    .await;
    assert_eq!(forbidden, b"RTSP/1.0 403 Forbidden\r\nCSeq: 2\r\n\r\n");
    assert!(server.host.with(|state| state.started.is_empty()));

    let allowed: Vec<u8> = encrypted_exchange(
        server.rtsp_port,
        &cipher,
        3,
        &request(
            "ANNOUNCE",
            "streamid=control/13/0",
            3,
            "",
            &announce_sdp(&[("x-ss-general.encryptionEnabled", "7")]),
        ),
    )
    .await;
    assert_eq!(allowed, b"RTSP/1.0 200 OK\r\nCSeq: 3\r\n\r\n");
}

#[tokio::test]
async fn announce_payload_may_arrive_in_a_later_tcp_segment() {
    let (server, client) = paired_server(|_| {}).await;
    launch(&server, &client, "&corever=0").await;
    server
        .host
        .with(|state| state.info.video.active_hevc_mode = 3);

    let sdp: String = announce_sdp(&[]);
    let full: String = request("ANNOUNCE", "streamid=control/13/0", 11, "", &sdp);
    let split_at: usize = full.find("\r\n\r\n").expect("header end") + 4;
    let mut stream: TcpStream = TcpStream::connect((LOOPBACK, server.rtsp_port))
        .await
        .expect("connect");
    stream
        .write_all(&full.as_bytes()[..split_at])
        .await
        .expect("header");
    stream.flush().await.expect("flush");
    tokio::time::sleep(Duration::from_millis(100)).await;
    let middle: usize = split_at + sdp.len() / 2;
    stream
        .write_all(&full.as_bytes()[split_at..middle])
        .await
        .expect("first half");
    tokio::time::sleep(Duration::from_millis(100)).await;
    stream
        .write_all(&full.as_bytes()[middle..])
        .await
        .expect("second half");
    let mut data: Vec<u8> = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut data))
        .await
        .expect("closed")
        .expect("read");
    assert_eq!(data, b"RTSP/1.0 200 OK\r\nCSeq: 11\r\n\r\n");
    assert_eq!(server.host.with(|state| state.started.len()), 1);
}

#[tokio::test]
async fn header_terminator_split_across_segments_is_still_found() {
    let (server, client) = paired_server(|_| {}).await;
    launch(&server, &client, "&corever=0").await;
    let full: String = request("OPTIONS", "rtsp://x", 12, "", "");
    let cut: usize = full.len() - 2;
    let mut stream: TcpStream = TcpStream::connect((LOOPBACK, server.rtsp_port))
        .await
        .expect("connect");
    stream
        .write_all(&full.as_bytes()[..cut])
        .await
        .expect("first");
    stream.flush().await.expect("flush");
    tokio::time::sleep(Duration::from_millis(100)).await;
    stream
        .write_all(&full.as_bytes()[cut..])
        .await
        .expect("second");
    let mut data: Vec<u8> = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut data))
        .await
        .expect("closed")
        .expect("read");
    assert_eq!(data, b"RTSP/1.0 200 OK\r\nCSeq: 12\r\n\r\n");
}

async fn encrypted_exchange(
    port: u16,
    cipher: &GcmCipher,
    sequence: u32,
    plaintext: &str,
) -> Vec<u8> {
    let sealed: Vec<u8> =
        rtsp_crypto::seal_request(cipher, sequence, plaintext.as_bytes()).expect("seal");
    let raw: Vec<u8> = exchange(port, &sealed).await;
    rtsp_crypto::open_response(cipher, &raw).expect("host response opens")
}

#[tokio::test]
async fn encrypted_rtsp_round_trips_with_the_rikey() {
    let (server, client) = paired_server(|_| {}).await;
    let launched: HttpResponse = launch(&server, &client, "&corever=1").await;
    assert!(launched.text().contains("rtspenc://127.0.0.1:48010"));
    let cipher: GcmCipher = GcmCipher::new(&RIKEY).expect("cipher");

    let options: Vec<u8> = encrypted_exchange(
        server.rtsp_port,
        &cipher,
        1,
        &request("OPTIONS", "rtspenc://127.0.0.1:48010", 1, "", ""),
    )
    .await;
    assert_eq!(options, b"RTSP/1.0 200 OK\r\nCSeq: 1\r\n\r\n");

    let describe: Vec<u8> = encrypted_exchange(
        server.rtsp_port,
        &cipher,
        2,
        &request("DESCRIBE", "rtspenc://127.0.0.1:48010", 2, "", ""),
    )
    .await;
    let (message, payload) = parse_response(&describe);
    assert_eq!(status_of(&message), 200);
    assert!(
        String::from_utf8(payload)
            .expect("sdp")
            .contains("a=x-ss-general.featureFlags:3")
    );

    server
        .host
        .with(|state| state.info.video.active_hevc_mode = 3);
    let sdp: String = announce_sdp(&[("x-ss-general.encryptionEnabled", "7")]);
    let announce: Vec<u8> = encrypted_exchange(
        server.rtsp_port,
        &cipher,
        3,
        &request("ANNOUNCE", "streamid=control/13/0", 3, "", &sdp),
    )
    .await;
    assert_eq!(announce, b"RTSP/1.0 200 OK\r\nCSeq: 3\r\n\r\n");
    server.host.with(|state| {
        assert_eq!(state.started[0].config.encryption_flags_enabled, 7);
    });
}

#[tokio::test]
async fn encrypted_sessions_reject_plaintext_and_tampered_messages() {
    let (server, client) = paired_server(|_| {}).await;
    launch(&server, &client, "&corever=1").await;
    let cipher: GcmCipher = GcmCipher::new(&RIKEY).expect("cipher");

    let header_sized: String = format!("{:<24}", "OPTIONS x RTSP/1.0");
    assert_eq!(header_sized.len(), 24);
    let plaintext_attempt: Vec<u8> = exchange(server.rtsp_port, header_sized.as_bytes()).await;
    let unsealed: Vec<u8> = rtsp_crypto::open_response(&cipher, &plaintext_attempt)
        .expect("400 is encrypted for encrypted sessions");
    assert_eq!(unsealed, b"RTSP/1.0 400 BAD REQUEST\r\n\r\n");

    let mut sealed: Vec<u8> = rtsp_crypto::seal_request(
        &cipher,
        1,
        request("OPTIONS", "rtspenc://x", 1, "", "").as_bytes(),
    )
    .expect("seal");
    let last: usize = sealed.len() - 1;
    sealed[last] ^= 0x01;
    let tampered: Vec<u8> = exchange(server.rtsp_port, &sealed).await;
    let unsealed: Vec<u8> =
        rtsp_crypto::open_response(&cipher, &tampered).expect("400 is encrypted");
    assert_eq!(unsealed, b"RTSP/1.0 400 BAD REQUEST\r\n\r\n");
}

#[tokio::test]
async fn launch_sessions_expire_after_the_ping_timeout() {
    let (server, client) = paired_server(|config| {
        config.stream.ping_timeout = Duration::from_millis(500);
    })
    .await;
    launch(&server, &client, "").await;
    let options: Vec<u8> = exchange(
        server.rtsp_port,
        request("OPTIONS", "rtsp://x", 1, "", "").as_bytes(),
    )
    .await;
    assert_eq!(options, b"RTSP/1.0 200 OK\r\nCSeq: 1\r\n\r\n");
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let mut stream: TcpStream = TcpStream::connect((LOOPBACK, server.rtsp_port))
        .await
        .expect("connect");
    let _ = stream
        .write_all(request("OPTIONS", "rtsp://x", 2, "", "").as_bytes())
        .await;
    let mut data: Vec<u8> = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut data)).await;
    assert!(data.is_empty());
}

#[tokio::test]
async fn a_silent_connection_is_closed_after_the_ping_timeout() {
    let (server, client) = paired_server(|config| {
        config.stream.ping_timeout = Duration::from_millis(500);
    })
    .await;
    launch(&server, &client, "").await;
    let mut stream: TcpStream = TcpStream::connect((LOOPBACK, server.rtsp_port))
        .await
        .expect("connect");
    let mut data: Vec<u8> = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut data))
        .await
        .expect("the host closes a connection that sends nothing")
        .expect("read");
    assert!(data.is_empty());
}
