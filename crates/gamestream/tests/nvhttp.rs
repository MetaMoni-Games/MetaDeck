mod common;

use std::time::Duration;

use common::{
    HOST_PIN, HttpResponse, MoonlightClient, PairOutcome, TestServer, http_get, http_request,
    https_get, https_request, shared_credentials, xml_attribute, xml_element,
};
use meta_deck_gamestream::{LaunchRefusal, StatePersistence, VideoInitFailed};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n";

fn assert_status(response: &HttpResponse, status_code: &str) {
    let body: String = response.text();
    assert_eq!(
        xml_attribute(&body, "status_code").as_deref(),
        Some(status_code),
        "{body}"
    );
}

#[tokio::test]
async fn serverinfo_over_http_matches_the_sunshine_document() {
    let server: TestServer = TestServer::start().await;
    let response: HttpResponse = http_get(server.http_port, "/serverinfo").await;
    assert_eq!(response.status_line, "HTTP/1.1 200 OK");
    let unique_id: String = server.game_stream.unique_id();
    let expected: String = format!(
        "{DECLARATION}<root status_code=\"200\"><hostname>TESTPC</hostname>\
         <appversion>7.1.431.-1</appversion><GfeVersion>3.23.0.74</GfeVersion>\
         <uniqueid>{unique_id}</uniqueid><HttpsPort>47984</HttpsPort>\
         <ExternalPort>47989</ExternalPort><MaxLumaPixelsHEVC>1869449984</MaxLumaPixelsHEVC>\
         <mac>00:00:00:00:00:00</mac><LocalIP>127.0.0.1</LocalIP>\
         <ServerCodecModeSupport>262913</ServerCodecModeSupport><PairStatus>0</PairStatus>\
         <currentgame>0</currentgame><state>SUNSHINE_SERVER_FREE</state></root>"
    );
    assert_eq!(response.text(), expected);
    assert_eq!(
        response.header("content-length"),
        Some(expected.len().to_string().as_str())
    );
}

#[tokio::test]
async fn serverinfo_reports_busy_state_and_external_ip() {
    let server: TestServer = TestServer::start().await;
    server.host.with(|state| {
        state.info.running_app_id = 881448767;
        state.info.external_ip = Some("203.0.113.9".to_string());
        state.info.video.active_hevc_mode = 1;
    });
    let body: String = http_get(server.http_port, "/serverinfo?uniqueid=0123")
        .await
        .text();
    assert_eq!(
        xml_element(&body, "currentgame").as_deref(),
        Some("881448767")
    );
    assert_eq!(
        xml_element(&body, "state").as_deref(),
        Some("SUNSHINE_SERVER_BUSY")
    );
    assert_eq!(
        xml_element(&body, "ExternalIP").as_deref(),
        Some("203.0.113.9")
    );
    assert_eq!(
        xml_element(&body, "MaxLumaPixelsHEVC").as_deref(),
        Some("0")
    );
    assert_eq!(xml_element(&body, "PairStatus").as_deref(), Some("0"));
    assert!(body.find("<ServerCodecModeSupport>") < body.find("<ExternalIP>"));
    assert!(body.find("<ExternalIP>") < body.find("<PairStatus>"));
}

#[tokio::test]
async fn unknown_paths_return_the_sunshine_not_found_stream() {
    let server: TestServer = TestServer::start().await;
    let document: String = format!("{DECLARATION}<root status_code=\"404\"/>");
    let expected_body: String = format!("{document}HTTP/1.1 404 NOT FOUND\r\n{document}");
    for target in [
        "/unpair?uniqueid=0123",
        "/nothing",
        "/applist",
        "/launch",
        "/cancel",
    ] {
        let response: HttpResponse = http_get(server.http_port, target).await;
        assert_eq!(response.status_line, "HTTP/1.1 200 OK", "{target}");
        assert_eq!(response.text(), expected_body, "{target}");
        assert_eq!(
            response.header("content-length"),
            Some(document.len().to_string().as_str()),
            "{target}"
        );
    }
}

#[tokio::test]
async fn methods_other_than_get_get_no_response() {
    let server: TestServer = TestServer::start().await;
    for method in ["POST", "HEAD", "PUT"] {
        let response: HttpResponse = http_request(server.http_port, method, "/serverinfo").await;
        assert!(response.is_empty(), "{method}: {}", response.text());
    }
}

#[tokio::test]
async fn full_pairing_exchange_authorizes_the_client_certificate() {
    let server: TestServer = TestServer::start().await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");

    let (outcome, approved): (PairOutcome, bool) =
        client.pair_with_host_pin(&server, HOST_PIN, HOST_PIN).await;
    assert!(outcome.paired, "{outcome:?}");
    assert!(outcome.server_proof_valid);
    assert!(outcome.pairchallenge_ok);
    assert!(approved);
    assert_eq!(outcome.phase_statuses, vec!["200", "200", "200", "200"]);

    let pending_notifications: usize = server.host.with(|state| state.pairing_notifications.len());
    assert_eq!(pending_notifications, 1);
    server.host.with(|state| {
        assert_eq!(state.pairing_notifications[0].name, "TestClient");
        assert_eq!(state.pairing_notifications[0].address, "127.0.0.1");
    });

    let clients = server.game_stream.clients();
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0].name, "Test client");
    assert!(clients[0].enabled);
    assert_eq!(
        server.game_stream.client_cert_by_uuid(&clients[0].uuid),
        client.certificate_pem
    );
    assert!(server.game_stream.pending_pairings().is_empty());

    let state_file: String =
        std::fs::read_to_string(server.game_stream.config().state_file()).expect("state file");
    assert!(state_file.contains(&server.game_stream.unique_id()));
    assert!(state_file.contains("Test client"));
}

#[tokio::test]
async fn wrong_client_pin_fails_the_last_phase_and_the_pin_call() {
    let server: TestServer = TestServer::start().await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    let (outcome, approved): (PairOutcome, bool) =
        client.pair_with_host_pin(&server, "0000", HOST_PIN).await;
    assert!(!outcome.paired);
    assert!(!outcome.server_proof_valid);
    assert!(!approved);
    assert!(server.game_stream.clients().is_empty());
}

#[tokio::test]
async fn pairing_errors_are_reported_like_sunshine() {
    let server: TestServer = TestServer::start().await;

    let missing: HttpResponse = http_get(server.http_port, "/pair").await;
    assert_eq!(
        missing.text(),
        format!(
            "{DECLARATION}<root status_code=\"400\" \
             status_message=\"Missing uniqueid parameter\"/>"
        )
    );

    let invalid: HttpResponse = http_get(
        server.http_port,
        "/pair?uniqueid=missing&clientchallenge=00",
    )
    .await;
    assert_eq!(
        invalid.text(),
        format!("{DECLARATION}<root status_code=\"400\" status_message=\"Invalid uniqueid\"/>")
    );

    let challenge: HttpResponse =
        http_get(server.http_port, "/pair?uniqueid=0123&phrase=pairchallenge").await;
    assert_eq!(
        challenge.text(),
        format!("{DECLARATION}<root status_code=\"200\"><paired>1</paired></root>")
    );

    let incomplete: HttpResponse = http_get(
        server.http_port,
        "/pair?uniqueid=0123&phrase=getservercert&salt=00",
    )
    .await;
    assert_eq!(incomplete.text(), DECLARATION);
}

#[tokio::test]
async fn duplicate_pending_pairing_is_rejected_and_cancel_answers_the_waiter() {
    let server: TestServer = TestServer::start().await;
    let client: MoonlightClient = MoonlightClient::new(1, "dup-client");
    let salt: &str = "ff5dc6eda99339a8a0793e216c4257c4";
    let cert_hex: String =
        meta_deck_gamestream::hex::encode_upper(client.certificate_pem.as_bytes());
    let target: String = format!(
        "/pair?uniqueid=dup-client&devicename=Phone&phrase=getservercert&salt={salt}&clientcert={cert_hex}"
    );

    let port: u16 = server.http_port;
    let first_target: String = target.clone();
    let first = tokio::spawn(async move { http_get(port, &first_target).await });
    let pending = server.wait_for_pending().await;
    assert_eq!(pending.name, "Phone");

    let second: HttpResponse = http_get(server.http_port, &target).await;
    assert_status(&second, "409");
    assert!(
        second
            .text()
            .contains("A pairing session with this uniqueid already exists")
    );
    assert_eq!(xml_element(&second.text(), "paired").as_deref(), Some("0"));

    assert!(server.game_stream.cancel_pairing(&pending.id));
    let cancelled: HttpResponse = first.await.expect("first request");
    assert_status(&cancelled, "400");
    assert!(
        cancelled
            .text()
            .contains("Pairing request cancelled by operator")
    );
}

#[tokio::test]
async fn too_many_pending_pairings_are_rejected() {
    let server: TestServer = TestServer::start().await;
    let salt: &str = "ff5dc6eda99339a8a0793e216c4257c4";
    let cert_hex: String =
        meta_deck_gamestream::hex::encode_upper(shared_credentials(1).x509.as_bytes());
    let mut held: Vec<tokio::task::JoinHandle<HttpResponse>> = Vec::new();
    for index in 0..32 {
        let port: u16 = server.http_port;
        let target: String = format!(
            "/pair?uniqueid=client-{index}&devicename=Phone&phrase=getservercert&salt={salt}&clientcert={cert_hex}"
        );
        held.push(tokio::spawn(async move { http_get(port, &target).await }));
    }
    for _ in 0..400 {
        if server.game_stream.pending_pairings().len() == 32 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(server.game_stream.pending_pairings().len(), 32);

    let target: String = format!(
        "/pair?uniqueid=overflow&devicename=Phone&phrase=getservercert&salt={salt}&clientcert={cert_hex}"
    );
    let overflow: HttpResponse = http_get(server.http_port, &target).await;
    assert_status(&overflow, "503");
    assert!(
        overflow
            .text()
            .contains("Too many pending pairing sessions")
    );

    for pending in server.game_stream.pending_pairings() {
        assert!(server.game_stream.cancel_pairing(&pending.id));
    }
    for handle in held {
        assert_status(&handle.await.expect("held request"), "400");
    }
}

#[tokio::test]
async fn https_requires_a_certificate_and_authorizes_only_paired_clients() {
    let server: TestServer = TestServer::start().await;
    let paired: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    let stranger: MoonlightClient = MoonlightClient::new(2, "FEDCBA9876543210");
    paired.pair_successfully(&server).await;

    let unauthorized_body: String = format!(
        "{DECLARATION}<root status_code=\"401\" query=\"\" \
         status_message=\"The client is not authorized. Certificate verification failed.\"/>"
    );

    let denied: HttpResponse = https_get(server.https_port, "/serverinfo", Some(&stranger))
        .await
        .expect("handshake succeeds for any certificate");
    assert_eq!(denied.text(), unauthorized_body);
    let denied_applist: HttpResponse = https_get(server.https_port, "/applist", Some(&stranger))
        .await
        .expect("handshake");
    assert_eq!(denied_applist.text(), unauthorized_body);

    let missing_certificate = https_get(server.https_port, "/serverinfo", None).await;
    match missing_certificate {
        Err(_) => {}
        Ok(response) => assert!(
            response.is_empty() || response.text().is_empty(),
            "unexpected response without client certificate: {}",
            response.text()
        ),
    }

    let allowed: HttpResponse = https_get(
        server.https_port,
        "/serverinfo?uniqueid=0123456789ABCDEF",
        Some(&paired),
    )
    .await
    .expect("paired client");
    let body: String = allowed.text();
    assert_eq!(xml_attribute(&body, "status_code").as_deref(), Some("200"));
    assert_eq!(xml_element(&body, "PairStatus").as_deref(), Some("1"));
    assert_eq!(
        xml_element(&body, "mac").as_deref(),
        Some("AA:BB:CC:DD:EE:FF")
    );
    assert_eq!(xml_element(&body, "LocalIP").as_deref(), Some("127.0.0.1"));
    assert_eq!(
        xml_element(&body, "uniqueid"),
        Some(server.game_stream.unique_id())
    );

    let without_unique_id: HttpResponse =
        https_get(server.https_port, "/serverinfo", Some(&paired))
            .await
            .expect("paired client");
    assert_eq!(
        xml_element(&without_unique_id.text(), "PairStatus").as_deref(),
        Some("0")
    );

    let uuid: String = server.game_stream.clients()[0].uuid.clone();
    assert!(server.game_stream.set_client_enabled(&uuid, false));
    let disabled: HttpResponse = https_get(server.https_port, "/serverinfo", Some(&paired))
        .await
        .expect("handshake");
    assert_eq!(disabled.text(), unauthorized_body);
    assert!(server.game_stream.set_client_enabled(&uuid, true));
    let enabled_again: HttpResponse = https_get(server.https_port, "/serverinfo", Some(&paired))
        .await
        .expect("handshake");
    assert_status(&enabled_again, "200");

    assert!(server.game_stream.unpair_client(&uuid));
    let unpaired: HttpResponse = https_get(server.https_port, "/serverinfo", Some(&paired))
        .await
        .expect("handshake");
    assert_eq!(unpaired.text(), unauthorized_body);
    let unpaired_again: HttpResponse = https_get(server.https_port, "/serverinfo", Some(&paired))
        .await
        .expect("handshake");
    assert_eq!(unpaired_again.text(), unauthorized_body);
}

#[tokio::test]
async fn paired_clients_survive_a_server_restart() {
    let mut server: TestServer = TestServer::start().await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    client.pair_successfully(&server).await;
    let unique_id: String = server.game_stream.unique_id();
    server.shutdown.cancel();
    let state_dir = server.take_state_dir();

    let config = meta_deck_gamestream::GameStreamConfig::new(state_dir.path().to_path_buf());
    let restarted: TestServer = TestServer::start_in(Some(state_dir), config).await;
    assert_eq!(restarted.game_stream.unique_id(), unique_id);
    let response: HttpResponse = https_get(restarted.https_port, "/serverinfo", Some(&client))
        .await
        .expect("handshake");
    assert_status(&response, "200");
    assert_eq!(restarted.game_stream.clients().len(), 1);
}

#[tokio::test]
async fn fresh_persistence_does_not_write_state() {
    let server: TestServer = TestServer::start_with(|config| {
        config.persistence = StatePersistence::Fresh;
    })
    .await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    client.pair_successfully(&server).await;
    assert!(!server.game_stream.config().state_file().exists());
}

#[tokio::test]
async fn applist_lists_apps_with_hdr_support() {
    let server: TestServer = TestServer::start().await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    client.pair_successfully(&server).await;

    let response: HttpResponse = https_get(server.https_port, "/applist", Some(&client))
        .await
        .expect("applist");
    assert_eq!(
        response.text(),
        format!(
            "{DECLARATION}<root status_code=\"200\">\
             <App><IsHdrSupported>1</IsHdrSupported><AppTitle>Desktop</AppTitle><ID>1</ID></App>\
             <App><IsHdrSupported>1</IsHdrSupported><AppTitle>Steam Big Picture</AppTitle><ID>2</ID></App>\
             <App><IsHdrSupported>1</IsHdrSupported><AppTitle>No Image</AppTitle><ID>3</ID></App>\
             </root>"
        )
    );

    server
        .host
        .with(|state| state.info.video.active_hevc_mode = 2);
    let sdr: HttpResponse = https_get(server.https_port, "/applist", Some(&client))
        .await
        .expect("applist");
    assert!(sdr.text().contains("<IsHdrSupported>0</IsHdrSupported>"));
}

#[tokio::test]
async fn appasset_serves_png_images_with_default_fallbacks() {
    let server: TestServer = TestServer::start().await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    client.pair_successfully(&server).await;

    let png_signature: [u8; 8] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    let mut sizes: Vec<usize> = Vec::new();
    for app_id in ["1", "2", "3", "999"] {
        let target: String = format!("/appasset?appid={app_id}&AssetType=2&AssetIdx=0");
        let response: HttpResponse = https_get(server.https_port, &target, Some(&client))
            .await
            .expect("appasset");
        assert_eq!(response.status_line, "HTTP/1.1 200 OK");
        assert_eq!(response.header("content-type"), Some("image/png"));
        assert_eq!(&response.body[..8], &png_signature);
        sizes.push(response.body.len());
    }
    assert_eq!(sizes[2], sizes[3]);
    assert_eq!(sizes[2], 680);
    assert_ne!(sizes[0], sizes[1]);

    let missing: HttpResponse = https_get(server.https_port, "/appasset", Some(&client))
        .await
        .expect("handshake");
    assert!(missing.is_empty());
}

#[tokio::test]
async fn launch_creates_a_session_and_resume_reuses_the_running_app() {
    let server: TestServer = TestServer::start().await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    client.pair_successfully(&server).await;

    let launched: HttpResponse = https_get(
        server.https_port,
        &client.launch_query("&corever=0&hdrMode=0&continuousAudio=0"),
        Some(&client),
    )
    .await
    .expect("launch");
    assert_eq!(
        launched.text(),
        format!(
            "{DECLARATION}<root status_code=\"200\"><sessionUrl0>rtsp://127.0.0.1:48010</sessionUrl0>\
             <gamesession>1</gamesession></root>"
        )
    );
    server.host.with(|state| {
        assert_eq!(state.launches.len(), 1);
        let request = &state.launches[0];
        assert!(request.no_active_sessions);
        assert_eq!(request.session.id, 1);
        assert_eq!(request.session.appid, 1);
        assert_eq!(
            (
                request.session.width,
                request.session.height,
                request.session.fps
            ),
            (1920, 1080, 60)
        );
        assert!(request.session.enable_sops);
        assert!(!request.session.host_audio);
        assert_eq!(request.session.client_name, "Test client");
        assert_eq!(request.session.client_cert, client.certificate_pem);
        assert_eq!(request.session.unique_id, "0123456789ABCDEF");
        assert_eq!(&request.session.iv[..4], &(-1234_i32 as u32).to_be_bytes());
        assert!(request.session.rtsp_cipher.is_none());
    });

    let busy: HttpResponse = https_get(server.https_port, &client.launch_query(""), Some(&client))
        .await
        .expect("launch");
    assert_eq!(
        busy.text(),
        format!(
            "{DECLARATION}<root status_code=\"400\" \
             status_message=\"An app is already running on this host\"><resume>0</resume></root>"
        )
    );

    let resume_target: String = "/resume?uniqueid=0123456789ABCDEF\
        &rikey=00112233445566778899AABBCCDDEEFF&rikeyid=5&localAudioPlayMode=1&corever=1"
        .to_string();
    let resumed: HttpResponse = https_get(server.https_port, &resume_target, Some(&client))
        .await
        .expect("resume");
    assert_eq!(
        resumed.text(),
        format!(
            "{DECLARATION}<root status_code=\"200\"><sessionUrl0>rtspenc://127.0.0.1:48010</sessionUrl0>\
             <resume>1</resume></root>"
        )
    );
    server.host.with(|state| {
        assert_eq!(state.resumes.len(), 1);
        assert!(state.resumes[0].session.host_audio);
        assert!(state.resumes[0].session.rtsp_cipher.is_some());
        assert_eq!(state.resumes[0].session.id, 2);
    });

    let cancelled: HttpResponse = https_get(server.https_port, "/cancel", Some(&client))
        .await
        .expect("cancel");
    assert_eq!(
        cancelled.text(),
        format!("{DECLARATION}<root status_code=\"200\"><cancel>1</cancel></root>")
    );
    assert_eq!(server.host.with(|state| state.cancels), 1);

    let no_app: HttpResponse = https_get(server.https_port, &resume_target, Some(&client))
        .await
        .expect("resume");
    assert_eq!(
        no_app.text(),
        format!(
            "{DECLARATION}<root status_code=\"503\" status_message=\"No running app to resume\">\
             <resume>0</resume></root>"
        )
    );
}

#[tokio::test]
async fn launch_and_resume_validate_required_parameters_and_host_refusals() {
    let server: TestServer = TestServer::start().await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    client.pair_successfully(&server).await;

    let missing: HttpResponse = https_get(
        server.https_port,
        "/launch?uniqueid=0123456789ABCDEF&appid=1&rikey=00112233445566778899AABBCCDDEEFF&rikeyid=1",
        Some(&client),
    )
    .await
    .expect("launch");
    assert_eq!(
        missing.text(),
        format!(
            "{DECLARATION}<root status_code=\"400\" \
             status_message=\"Missing a required launch parameter\"><resume>0</resume></root>"
        )
    );

    server
        .host
        .with(|state| state.launch_result = Err(LaunchRefusal::VideoInitFailed));
    let video: HttpResponse = https_get(server.https_port, &client.launch_query(""), Some(&client))
        .await
        .expect("launch");
    assert_eq!(
        video.text(),
        format!(
            "{DECLARATION}<root status_code=\"503\" status_message=\"Failed to initialize video \
             capture/encoding. Is a display connected and turned on?\"><gamesession>0</gamesession></root>"
        )
    );

    server.host.with(|state| {
        state.launch_result = Err(LaunchRefusal::AppStartFailed { status_code: 500 });
    });
    let app: HttpResponse = https_get(server.https_port, &client.launch_query(""), Some(&client))
        .await
        .expect("launch");
    assert_eq!(
        app.text(),
        format!(
            "{DECLARATION}<root status_code=\"500\" \
             status_message=\"Failed to start the specified application\"><gamesession>0</gamesession></root>"
        )
    );

    server.host.with(|state| {
        state.launch_result = Ok(());
        state.info.running_app_id = 7;
        state.resume_result = Err(VideoInitFailed);
    });
    let missing_resume: HttpResponse = https_get(
        server.https_port,
        "/resume?uniqueid=0123456789ABCDEF&rikey=00112233445566778899AABBCCDDEEFF",
        Some(&client),
    )
    .await
    .expect("resume");
    assert_eq!(
        missing_resume.text(),
        format!(
            "{DECLARATION}<root status_code=\"400\" \
             status_message=\"Missing a required resume parameter\"><resume>0</resume></root>"
        )
    );
    let refused: HttpResponse = https_get(
        server.https_port,
        "/resume?uniqueid=0123456789ABCDEF&rikey=00112233445566778899AABBCCDDEEFF&rikeyid=1",
        Some(&client),
    )
    .await
    .expect("resume");
    assert_eq!(
        refused.text(),
        format!(
            "{DECLARATION}<root status_code=\"503\" status_message=\"Failed to initialize video \
             capture/encoding. Is a display connected and turned on?\"><resume>0</resume></root>"
        )
    );
}

#[tokio::test]
async fn mandatory_encryption_rejects_clients_without_encrypted_rtsp() {
    let server: TestServer = TestServer::start_with(|config| {
        config.stream.lan_encryption_mode = meta_deck_gamestream::EncryptionMode::Mandatory;
    })
    .await;
    let client: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    client.pair_successfully(&server).await;

    let rejected: HttpResponse = https_get(
        server.https_port,
        &client.launch_query("&corever=0"),
        Some(&client),
    )
    .await
    .expect("launch");
    assert_eq!(
        rejected.text(),
        format!(
            "{DECLARATION}<root status_code=\"403\" status_message=\"Encryption is mandatory for \
             this host but unsupported by the client\"><gamesession>0</gamesession></root>"
        )
    );
    assert!(server.host.with(|state| state.launches.is_empty()));

    let accepted: HttpResponse = https_get(
        server.https_port,
        &client.launch_query("&corever=1"),
        Some(&client),
    )
    .await
    .expect("launch");
    assert_status(&accepted, "200");
}

#[tokio::test]
async fn https_rejects_plain_text_on_the_tls_port_and_http_rejects_tls() {
    let server: TestServer = TestServer::start().await;
    let mut stream: TcpStream = TcpStream::connect((common::LOOPBACK, server.https_port))
        .await
        .expect("connect");
    stream
        .write_all(b"GET /serverinfo HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .expect("write");
    let mut received: Vec<u8> = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut received)).await;
    assert!(!String::from_utf8_lossy(&received).contains("<root"));

    let tls = https_request(server.http_port, "GET", "/serverinfo", None).await;
    assert!(tls.is_err() || tls.expect("response").is_empty());
}

#[tokio::test]
async fn shutdown_stops_accepting_connections() {
    let server: TestServer = TestServer::start().await;
    let port: u16 = server.http_port;
    let response: HttpResponse = http_get(port, "/serverinfo").await;
    assert_status(&response, "200");
    server.shutdown.cancel();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let attempt = tokio::time::timeout(
        Duration::from_secs(2),
        TcpStream::connect((common::LOOPBACK, port)),
    )
    .await;
    if let Ok(Ok(mut stream)) = attempt {
        let mut buffer: [u8; 16] = [0; 16];
        let read = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer)).await;
        assert!(matches!(read, Ok(Ok(0)) | Ok(Err(_))), "{read:?}");
    }
}

#[tokio::test]
async fn a_certificate_without_its_private_key_cannot_authenticate() {
    let server: TestServer = TestServer::start().await;
    let paired: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    paired.pair_successfully(&server).await;

    let thief: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    let other_key: MoonlightClient = MoonlightClient::new(2, "other");
    let forged = common::https_get_with_forged_key(
        server.https_port,
        "/serverinfo",
        &thief.certificate,
        &other_key.pkcs8,
    )
    .await;
    match forged {
        Err(_) => {}
        Ok(response) => assert!(response.is_empty(), "{}", response.text()),
    }

    let genuine: HttpResponse = https_get(server.https_port, "/serverinfo", Some(&paired))
        .await
        .expect("genuine client");
    assert_status(&genuine, "200");
}

#[tokio::test]
async fn serve_binds_the_sunshine_ports_derived_from_the_base_port() {
    let base: u16 = common::find_free_base_port().await;
    let state_dir = tempfile::tempdir().expect("state dir");
    let mut config = meta_deck_gamestream::GameStreamConfig::new(state_dir.path().to_path_buf());
    config.base_port = base;
    config.bind_address = common::LOOPBACK;
    let host = common::MockHost::new();
    let game_stream = meta_deck_gamestream::GameStream::new(config, host).expect("server");
    assert_eq!(game_stream.http_port(), base);
    assert_eq!(game_stream.https_port(), base - 5);
    assert_eq!(game_stream.rtsp_port(), base + 21);

    let shutdown = tokio_util::sync::CancellationToken::new();
    let task = {
        let game_stream = game_stream.clone();
        let shutdown = shutdown.clone();
        tokio::spawn(async move { game_stream.serve(shutdown).await })
    };

    let mut response: HttpResponse = HttpResponse {
        status_line: String::new(),
        headers: Vec::new(),
        body: Vec::new(),
    };
    for _ in 0..200 {
        if let Ok(stream) = TcpStream::connect((common::LOOPBACK, base)).await {
            drop(stream);
            response = http_get(base, "/serverinfo").await;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let body: String = response.text();
    assert_eq!(xml_element(&body, "ExternalPort"), Some(base.to_string()));
    assert_eq!(
        xml_element(&body, "HttpsPort"),
        Some((base - 5).to_string())
    );
    assert!(
        TcpStream::connect((common::LOOPBACK, base - 5))
            .await
            .is_ok()
    );
    assert!(
        TcpStream::connect((common::LOOPBACK, base + 21))
            .await
            .is_ok()
    );

    shutdown.cancel();
    task.await.expect("task").expect("serve result");
}

#[tokio::test]
async fn the_server_certificate_fingerprint_is_the_sha256_of_the_served_certificate() {
    let server: TestServer = TestServer::start().await;
    let certificate = meta_deck_gamestream::crypto::Certificate::from_pem(
        server.game_stream.server_certificate_pem(),
    )
    .expect("server certificate");
    let expected: String = meta_deck_gamestream::hex::encode_upper(
        &meta_deck_gamestream::crypto::hash(certificate.der()),
    );
    assert_eq!(
        server.game_stream.server_certificate_fingerprint(),
        expected
    );
    assert_eq!(expected.len(), 64);
    assert_eq!(
        server.game_stream.server_certificate_pem(),
        shared_credentials(0).x509
    );
}

#[tokio::test]
async fn serve_reports_a_port_that_cannot_be_bound() {
    let base: u16 = common::find_free_base_port().await;
    let _occupied = tokio::net::TcpListener::bind((common::LOOPBACK, base))
        .await
        .expect("occupy the http port");
    let state_dir = tempfile::tempdir().expect("state dir");
    let mut config = meta_deck_gamestream::GameStreamConfig::new(state_dir.path().to_path_buf());
    config.base_port = base;
    config.bind_address = common::LOOPBACK;
    let game_stream =
        meta_deck_gamestream::GameStream::new(config, common::MockHost::new()).expect("server");
    let shutdown = tokio_util::sync::CancellationToken::new();
    let result = game_stream.serve(shutdown).await;
    assert!(matches!(
        result,
        Err(meta_deck_gamestream::GameStreamError::Socket(_))
    ));
}

#[tokio::test]
async fn a_parked_pairing_request_outlives_the_request_timeout() {
    let server: TestServer = TestServer::start().await;
    let client: MoonlightClient = MoonlightClient::new(1, "slow-client");
    let approve = async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        server.approve_next_pairing(HOST_PIN, "Slow approval").await
    };
    let (outcome, approved): (PairOutcome, bool) =
        tokio::join!(client.pair(&server, HOST_PIN), approve);
    assert!(outcome.paired, "{outcome:?}");
    assert!(approved);
    assert_eq!(server.game_stream.clients()[0].name, "Slow approval");
}

#[tokio::test]
async fn paired_clients_set_the_pc_clipboard() {
    let server: TestServer = TestServer::start().await;
    let paired: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    let stranger: MoonlightClient = MoonlightClient::new(2, "FEDCBA9876543210");
    paired.pair_successfully(&server).await;

    let text: &str = "\u{d55c}\u{ae00}\nline two";
    let path = format!(
        "/metaremote-clipboard-set?text={}",
        meta_deck_gamestream::hex::encode_upper(text.as_bytes())
    );
    let accepted: HttpResponse = https_get(server.https_port, &path, Some(&paired))
        .await
        .expect("paired client");
    assert_eq!(
        xml_attribute(&accepted.text(), "status_code").as_deref(),
        Some("200")
    );
    assert_eq!(
        *server.host.injected.lock().expect("injected lock"),
        vec![text.to_owned()]
    );

    for (bad, status) in [
        ("/metaremote-clipboard-set", "400"),
        ("/metaremote-clipboard-set?text=4", "400"),
        ("/metaremote-clipboard-set?text=zz", "400"),
        ("/metaremote-clipboard-set?text=C328", "400"),
    ] {
        let reply: HttpResponse = https_get(server.https_port, bad, Some(&paired))
            .await
            .expect("paired client");
        assert_eq!(
            xml_attribute(&reply.text(), "status_code").as_deref(),
            Some(status),
            "{bad}"
        );
    }
    assert_eq!(server.host.injected.lock().expect("injected lock").len(), 1);

    let denied: HttpResponse = https_get(server.https_port, &path, Some(&stranger))
        .await
        .expect("handshake");
    assert_eq!(
        xml_attribute(&denied.text(), "status_code").as_deref(),
        Some("401")
    );
    let plain: HttpResponse = http_get(server.http_port, &path).await;
    assert_eq!(
        xml_attribute(&plain.text(), "status_code").as_deref(),
        Some("404")
    );
    assert_eq!(server.host.injected.lock().expect("injected lock").len(), 1);
}

#[tokio::test]
async fn paired_clients_long_poll_the_pc_clipboard() {
    let server: TestServer = TestServer::start().await;
    let paired: MoonlightClient = MoonlightClient::new(1, "0123456789ABCDEF");
    let stranger: MoonlightClient = MoonlightClient::new(2, "FEDCBA9876543210");
    paired.pair_successfully(&server).await;
    server.host.clipboard.publish("before".to_owned());

    let baseline: HttpResponse = https_get(
        server.https_port,
        "/metaremote-clipboard?seq=0",
        Some(&paired),
    )
    .await
    .expect("paired client");
    let body: String = baseline.text();
    assert_eq!(xml_attribute(&body, "status_code").as_deref(), Some("200"));
    assert_eq!(xml_element(&body, "seq").as_deref(), Some("1"));
    assert_eq!(xml_element(&body, "changed").as_deref(), Some("0"));

    let copied: &str = "\u{d55c}\u{ae00}\nline";
    let publisher = server.host.clipboard.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        publisher.publish(copied.to_owned());
    });
    let changed: HttpResponse = https_get(
        server.https_port,
        "/metaremote-clipboard?seq=1",
        Some(&paired),
    )
    .await
    .expect("paired client");
    let body: String = changed.text();
    assert_eq!(xml_element(&body, "seq").as_deref(), Some("2"));
    assert_eq!(xml_element(&body, "changed").as_deref(), Some("1"));
    assert_eq!(
        xml_element(&body, "text"),
        Some(meta_deck_gamestream::hex::encode_upper(copied.as_bytes()))
    );

    let denied: HttpResponse = https_get(
        server.https_port,
        "/metaremote-clipboard?seq=0",
        Some(&stranger),
    )
    .await
    .expect("handshake");
    assert_eq!(
        xml_attribute(&denied.text(), "status_code").as_deref(),
        Some("401")
    );
    let plain: HttpResponse = http_get(server.http_port, "/metaremote-clipboard?seq=0").await;
    assert_eq!(
        xml_attribute(&plain.text(), "status_code").as_deref(),
        Some("404")
    );
}

#[test]
fn the_port_picker_stays_off_the_default_host_ports() {
    use meta_deck_gamestream::network::{DEFAULT_BASE_PORT, PORT_HTTPS, RTSP_SETUP_PORT};
    let below = (i32::from(DEFAULT_BASE_PORT) + PORT_HTTPS - RTSP_SETUP_PORT) as u16;
    let above = (i32::from(DEFAULT_BASE_PORT) + RTSP_SETUP_PORT - PORT_HTTPS) as u16;
    assert!(common::reaches_default_ports(DEFAULT_BASE_PORT));
    assert!(common::reaches_default_ports(below));
    assert!(common::reaches_default_ports(above));
    assert!(!common::reaches_default_ports(below - 1));
    assert!(!common::reaches_default_ports(above + 1));
    assert!(!common::reaches_default_ports(20000));
}
