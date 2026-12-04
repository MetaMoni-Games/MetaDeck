#![allow(dead_code)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use meta_deck_gamestream::crypto::{
    Certificate, Credentials, EcbCipher, PrivateKey, SHA256_LENGTH, gen_aes_key, gen_creds, hash,
    rand_bytes, verify256,
};
use meta_deck_gamestream::hex;
use meta_deck_gamestream::network::{DEFAULT_BASE_PORT, PORT_HTTP, PORT_HTTPS, RTSP_SETUP_PORT};
use meta_deck_gamestream::{
    AppEntry, GameStream, GameStreamConfig, GameStreamHost, HostFuture, LaunchRefusal,
    LaunchRequest, PendingPairing, ServerInfo, SessionState, StreamSession, StreamStartError,
    StreamStartRequest, VideoCapabilities, VideoInitFailed,
};
use rustls::client::ResolvesClientCert;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, DigitallySignedStruct, SignatureScheme};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsConnector;
use tokio_util::sync::CancellationToken;

pub const LOOPBACK: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);
pub const HOST_PIN: &str = "5338";

pub fn shared_credentials(slot: usize) -> Credentials {
    static CREDENTIALS: [OnceLock<Credentials>; 6] = [
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
    ];
    CREDENTIALS[slot]
        .get_or_init(|| gen_creds(&format!("Integration Test {slot}"), 2048).expect("credentials"))
        .clone()
}

pub struct MockSession {
    pub state: Mutex<SessionState>,
    pub cert: String,
    pub stops: AtomicUsize,
}

impl StreamSession for MockSession {
    fn state(&self) -> SessionState {
        *self.state.lock().expect("state")
    }

    fn client_cert(&self) -> &str {
        &self.cert
    }

    fn stop(&self) -> HostFuture<'_, ()> {
        self.stops.fetch_add(1, Ordering::SeqCst);
        *self.state.lock().expect("state") = SessionState::Stopped;
        Box::pin(async {})
    }
}

pub struct MockState {
    pub info: ServerInfo,
    pub apps: Vec<AppEntry>,
    pub mac: String,
    pub launch_result: Result<(), LaunchRefusal>,
    pub resume_result: Result<(), VideoInitFailed>,
    pub start_failure: Option<String>,
    pub launches: Vec<LaunchRequest>,
    pub resumes: Vec<LaunchRequest>,
    pub cancels: usize,
    pub started: Vec<StreamStartRequest>,
    pub sessions: Vec<Arc<MockSession>>,
    pub pairing_notifications: Vec<PendingPairing>,
}

pub struct MockHost {
    state: Mutex<MockState>,
    pub clipboard: meta_deck_gamestream::ClipboardFeed,
    pub injected: Mutex<Vec<String>>,
}

impl MockHost {
    pub fn new() -> Arc<Self> {
        let video = VideoCapabilities {
            active_hevc_mode: 3,
            active_av1_mode: 1,
            ref_frames_invalidation: true,
            yuv444_for_codec: [true, false, false],
            dynamic_range_for_codec: [false, true, false],
            dynamic_range_yuv444_for_codec: [false; 3],
        };
        Arc::new(Self {
            clipboard: meta_deck_gamestream::ClipboardFeed::new(),
            injected: Mutex::new(Vec::new()),
            state: Mutex::new(MockState {
                info: ServerInfo {
                    hostname: "TESTPC".to_string(),
                    external_ip: None,
                    video,
                    platform_capabilities: 3,
                    running_app_id: 0,
                },
                apps: vec![
                    AppEntry {
                        id: "1".to_string(),
                        name: "Desktop".to_string(),
                        image_path: "desktop.png".to_string(),
                    },
                    AppEntry {
                        id: "2".to_string(),
                        name: "Steam Big Picture".to_string(),
                        image_path: "steam.png".to_string(),
                    },
                    AppEntry {
                        id: "3".to_string(),
                        name: "No Image".to_string(),
                        image_path: String::new(),
                    },
                ],
                mac: "AA:BB:CC:DD:EE:FF".to_string(),
                launch_result: Ok(()),
                resume_result: Ok(()),
                start_failure: None,
                launches: Vec::new(),
                resumes: Vec::new(),
                cancels: 0,
                started: Vec::new(),
                sessions: Vec::new(),
                pairing_notifications: Vec::new(),
            }),
        })
    }

    pub fn with<R>(&self, action: impl FnOnce(&mut MockState) -> R) -> R {
        action(&mut self.state.lock().expect("mock state"))
    }
}

impl GameStreamHost for MockHost {
    fn server_info(&self) -> ServerInfo {
        self.with(|state| state.info.clone())
    }

    fn mac_address(&self, _local_address: IpAddr) -> String {
        self.with(|state| state.mac.clone())
    }

    fn apps(&self) -> HostFuture<'_, Vec<AppEntry>> {
        let apps: Vec<AppEntry> = self.with(|state| state.apps.clone());
        Box::pin(async move { apps })
    }

    fn launch<'a>(
        &'a self,
        request: &'a LaunchRequest,
    ) -> HostFuture<'a, Result<(), LaunchRefusal>> {
        let result: Result<(), LaunchRefusal> = self.with(|state| {
            state.launches.push(request.clone());
            if state.launch_result.is_ok() {
                state.info.running_app_id = request.session.appid;
            }
            state.launch_result
        });
        Box::pin(async move { result })
    }

    fn resume<'a>(
        &'a self,
        request: &'a LaunchRequest,
    ) -> HostFuture<'a, Result<(), VideoInitFailed>> {
        let result: Result<(), VideoInitFailed> = self.with(|state| {
            state.resumes.push(request.clone());
            state.resume_result
        });
        Box::pin(async move { result })
    }

    fn cancel(&self) -> HostFuture<'_, ()> {
        self.with(|state| {
            state.cancels += 1;
            state.info.running_app_id = 0;
        });
        Box::pin(async {})
    }

    fn start_stream(
        &self,
        request: StreamStartRequest,
    ) -> HostFuture<'_, Result<Arc<dyn StreamSession>, StreamStartError>> {
        let result: Result<Arc<dyn StreamSession>, StreamStartError> = self.with(|state| {
            if let Some(message) = &state.start_failure {
                return Err(StreamStartError(message.clone()));
            }
            let session: Arc<MockSession> = Arc::new(MockSession {
                state: Mutex::new(SessionState::Running),
                cert: request.launch_session.client_cert.clone(),
                stops: AtomicUsize::new(0),
            });
            state.sessions.push(Arc::clone(&session));
            state.started.push(request);
            Ok(session as Arc<dyn StreamSession>)
        });
        Box::pin(async move { result })
    }

    fn pairing_requested(&self, pending: &PendingPairing) {
        self.with(|state| state.pairing_notifications.push(pending.clone()));
    }

    fn clipboard(&self) -> Option<meta_deck_gamestream::ClipboardFeed> {
        Some(self.clipboard.clone())
    }

    fn inject_clipboard(&self, text: String) -> Option<bool> {
        self.injected.lock().expect("injected lock").push(text);
        Some(true)
    }
}

pub struct TestServer {
    pub game_stream: GameStream,
    pub host: Arc<MockHost>,
    pub http_port: u16,
    pub https_port: u16,
    pub rtsp_port: u16,
    pub shutdown: CancellationToken,
    pub state_dir: Option<tempfile::TempDir>,
}

impl TestServer {
    pub async fn start() -> Self {
        Self::start_with(|_| {}).await
    }

    pub async fn start_with(tweak: impl FnOnce(&mut GameStreamConfig)) -> Self {
        let state_dir: tempfile::TempDir = tempfile::tempdir().expect("state dir");
        let mut config: GameStreamConfig = GameStreamConfig::new(state_dir.path().to_path_buf());
        tweak(&mut config);
        Self::start_in(Some(state_dir), config).await
    }

    pub fn take_state_dir(&mut self) -> tempfile::TempDir {
        self.state_dir.take().expect("state dir present")
    }

    pub async fn start_in(state_dir: Option<tempfile::TempDir>, config: GameStreamConfig) -> Self {
        let credentials: Credentials = shared_credentials(0);
        let key_path: PathBuf = config.private_key_file();
        let cert_path: PathBuf = config.certificate_file();
        if !key_path.exists() {
            std::fs::create_dir_all(key_path.parent().expect("parent")).expect("credentials dir");
            std::fs::write(&key_path, &credentials.pkey).expect("write key");
            std::fs::write(&cert_path, &credentials.x509).expect("write cert");
        }

        let host: Arc<MockHost> = MockHost::new();
        let game_stream: GameStream =
            GameStream::new(config, Arc::clone(&host) as Arc<dyn GameStreamHost>).expect("server");
        let shutdown: CancellationToken = CancellationToken::new();

        let http_listener: TcpListener = TcpListener::bind((LOOPBACK, 0)).await.expect("bind");
        let https_listener: TcpListener = TcpListener::bind((LOOPBACK, 0)).await.expect("bind");
        let rtsp_listener: TcpListener = TcpListener::bind((LOOPBACK, 0)).await.expect("bind");
        let http_port: u16 = http_listener.local_addr().expect("addr").port();
        let https_port: u16 = https_listener.local_addr().expect("addr").port();
        let rtsp_port: u16 = rtsp_listener.local_addr().expect("addr").port();

        let server: GameStream = game_stream.clone();
        let token: CancellationToken = shutdown.clone();
        tokio::spawn(async move { server.serve_http(http_listener, token).await });
        let server: GameStream = game_stream.clone();
        let token: CancellationToken = shutdown.clone();
        tokio::spawn(async move {
            server
                .serve_https(https_listener, token)
                .await
                .expect("https server");
        });
        let server: GameStream = game_stream.clone();
        let token: CancellationToken = shutdown.clone();
        tokio::spawn(async move { server.serve_rtsp(rtsp_listener, token).await });

        Self {
            game_stream,
            host,
            http_port,
            https_port,
            rtsp_port,
            shutdown,
            state_dir,
        }
    }

    pub async fn wait_for_pending(&self) -> PendingPairing {
        for _ in 0..200 {
            if let Some(pending) = self.game_stream.pending_pairings().into_iter().next() {
                return pending;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no pairing request became pending");
    }

    pub async fn approve_next_pairing(&self, pin: &str, name: &str) -> bool {
        let pending: PendingPairing = self.wait_for_pending().await;
        self.game_stream.pin(&pending.id, pin, name).await
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status_line: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(existing, _)| existing.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.status_line.is_empty() && self.body.is_empty()
    }
}

fn parse_http_response(raw: &[u8]) -> HttpResponse {
    let Some(split) = raw.windows(4).position(|window| window == b"\r\n\r\n") else {
        return HttpResponse {
            status_line: String::new(),
            headers: Vec::new(),
            body: raw.to_vec(),
        };
    };
    let head: String = String::from_utf8_lossy(&raw[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status_line: String = lines.next().unwrap_or_default().to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_string(), value.trim().to_string()))
        .collect();
    HttpResponse {
        status_line,
        headers,
        body: raw[split + 4..].to_vec(),
    }
}

async fn read_until_close<S>(stream: &mut S) -> Vec<u8>
where
    S: AsyncReadExt + Unpin,
{
    let mut data: Vec<u8> = Vec::new();
    let mut buffer: [u8; 4096] = [0; 4096];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) => break,
            Ok(count) => data.extend_from_slice(&buffer[..count]),
            Err(_) => break,
        }
    }
    data
}

pub async fn http_request(port: u16, method: &str, target: &str) -> HttpResponse {
    let mut stream: TcpStream = TcpStream::connect((LOOPBACK, port)).await.expect("connect");
    let request: String =
        format!("{method} {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("write");
    parse_http_response(&read_until_close(&mut stream).await)
}

pub async fn http_get(port: u16, target: &str) -> HttpResponse {
    http_request(port, "GET", target).await
}

#[derive(Debug)]
struct AcceptAnyServerCertificate(Arc<CryptoProvider>);

impl ServerCertVerifier for AcceptAnyServerCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

pub fn tls_connector(client: Option<&MoonlightClient>) -> TlsConnector {
    let provider: Arc<CryptoProvider> = Arc::new(ring::default_provider());
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCertificate(provider)));
    let config: ClientConfig = match client {
        Some(client) => builder
            .with_client_auth_cert(
                vec![CertificateDer::from(client.certificate.der().to_vec())],
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(client.pkcs8.clone())),
            )
            .expect("client auth"),
        None => builder.with_no_client_auth(),
    };
    TlsConnector::from(Arc::new(config))
}

pub async fn https_request(
    port: u16,
    method: &str,
    target: &str,
    client: Option<&MoonlightClient>,
) -> Result<HttpResponse, String> {
    let connector: TlsConnector = tls_connector(client);
    let tcp: TcpStream = TcpStream::connect((LOOPBACK, port)).await.expect("connect");
    let name: ServerName<'static> = ServerName::IpAddress(LOOPBACK.into());
    let mut stream = connector
        .connect(name, tcp)
        .await
        .map_err(|error| error.to_string())?;
    let request: String =
        format!("{method} {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    let mut data: Vec<u8> = Vec::new();
    let mut buffer: [u8; 4096] = [0; 4096];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) => break,
            Ok(count) => data.extend_from_slice(&buffer[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => {
                if data.is_empty() {
                    return Err(error.to_string());
                }
                break;
            }
        }
    }
    Ok(parse_http_response(&data))
}

#[derive(Debug)]
struct FixedClientCertificate(Arc<CertifiedKey>);

impl ResolvesClientCert for FixedClientCertificate {
    fn resolve(
        &self,
        _root_hint_subjects: &[&[u8]],
        _sigschemes: &[SignatureScheme],
    ) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }

    fn has_certs(&self) -> bool {
        true
    }
}

pub async fn https_get_with_forged_key(
    port: u16,
    target: &str,
    certificate: &Certificate,
    foreign_pkcs8: &[u8],
) -> Result<HttpResponse, String> {
    let provider: Arc<CryptoProvider> = Arc::new(ring::default_provider());
    let key = ring::sign::any_supported_type(&PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        foreign_pkcs8.to_vec(),
    )))
    .expect("signing key");
    let certified: Arc<CertifiedKey> = Arc::new(CertifiedKey::new(
        vec![CertificateDer::from(certificate.der().to_vec())],
        key,
    ));
    let config: ClientConfig = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyServerCertificate(provider)))
        .with_client_cert_resolver(Arc::new(FixedClientCertificate(certified)));
    let connector: TlsConnector = TlsConnector::from(Arc::new(config));
    let tcp: TcpStream = TcpStream::connect((LOOPBACK, port)).await.expect("connect");
    let name: ServerName<'static> = ServerName::IpAddress(LOOPBACK.into());
    let mut stream = connector
        .connect(name, tcp)
        .await
        .map_err(|error| error.to_string())?;
    let request: String =
        format!("GET {target} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| error.to_string())?;
    let mut data: Vec<u8> = Vec::new();
    let mut buffer: [u8; 4096] = [0; 4096];
    loop {
        match stream.read(&mut buffer).await {
            Ok(0) => break,
            Ok(count) => data.extend_from_slice(&buffer[..count]),
            Err(error) => {
                if data.is_empty() {
                    return Err(error.to_string());
                }
                break;
            }
        }
    }
    Ok(parse_http_response(&data))
}

pub async fn https_get(
    port: u16,
    target: &str,
    client: Option<&MoonlightClient>,
) -> Result<HttpResponse, String> {
    https_request(port, "GET", target, client).await
}

pub fn xml_attribute(body: &str, name: &str) -> Option<String> {
    let root_start: usize = body.find("<root")?;
    let root_end: usize = body[root_start..].find('>')? + root_start;
    let tag: &str = &body[root_start..root_end];
    let marker: String = format!(" {name}=\"");
    let start: usize = tag.find(&marker)? + marker.len();
    let end: usize = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

pub fn xml_element(body: &str, name: &str) -> Option<String> {
    let open: String = format!("<{name}>");
    let close: String = format!("</{name}>");
    let start: usize = body.find(&open)? + open.len();
    let end: usize = body[start..].find(&close)? + start;
    Some(body[start..end].to_string())
}

#[derive(Debug, Default)]
pub struct PairOutcome {
    pub paired: bool,
    pub server_proof_valid: bool,
    pub pairchallenge_ok: bool,
    pub phase_statuses: Vec<String>,
}

pub struct MoonlightClient {
    pub unique_id: String,
    pub device_name: String,
    pub certificate: Certificate,
    pub certificate_pem: String,
    pub private_key: PrivateKey,
    pub pkcs8: Vec<u8>,
}

impl MoonlightClient {
    pub fn new(slot: usize, unique_id: &str) -> Self {
        let credentials: Credentials = shared_credentials(slot);
        let private_key: PrivateKey = PrivateKey::from_pem(&credentials.pkey).expect("key");
        let pkcs8: Vec<u8> = private_key.to_pkcs8_der().expect("pkcs8");
        Self {
            unique_id: unique_id.to_string(),
            device_name: "TestClient".to_string(),
            certificate: Certificate::from_pem(&credentials.x509).expect("certificate"),
            certificate_pem: credentials.x509,
            private_key,
            pkcs8,
        }
    }

    fn base_query(&self) -> String {
        format!(
            "devicename={}&updateState=1&uniqueid={}",
            self.device_name, self.unique_id
        )
    }

    pub async fn pair(&self, server: &TestServer, client_pin: &str) -> PairOutcome {
        let salt: Vec<u8> = rand_bytes(16);
        let salt_hex: String = hex::encode_upper(&salt).to_lowercase();
        let client_cert_hex: String = hex::encode_upper(self.certificate_pem.as_bytes());
        let get_server_cert: String = format!(
            "/pair?{}&phrase=getservercert&salt={salt_hex}&clientcert={client_cert_hex}",
            self.base_query()
        );
        let first = http_get(server.http_port, &get_server_cert).await;
        let mut outcome: PairOutcome = PairOutcome::default();
        outcome
            .phase_statuses
            .push(xml_attribute(&first.text(), "status_code").unwrap_or_default());
        let Some(plaincert) = xml_element(&first.text(), "plaincert") else {
            return outcome;
        };
        let server_pem: String =
            String::from_utf8(hex::decode_lenient(&plaincert)).expect("server pem is utf-8");
        let server_certificate: Certificate =
            Certificate::from_pem(&server_pem).expect("server certificate");

        let salt_array: [u8; 16] = salt.as_slice().try_into().expect("16 byte salt");
        let key: [u8; 16] = gen_aes_key(&salt_array, client_pin);
        let cipher: EcbCipher = EcbCipher::new(&key);

        let random_challenge: Vec<u8> = rand_bytes(16);
        let encrypted_challenge: Vec<u8> = cipher.encrypt(&random_challenge).expect("aligned");
        let challenge_query: String = format!(
            "/pair?{}&clientchallenge={}",
            self.base_query(),
            hex::encode_upper(&encrypted_challenge)
        );
        let second = http_get(server.http_port, &challenge_query).await;
        outcome
            .phase_statuses
            .push(xml_attribute(&second.text(), "status_code").unwrap_or_default());
        let Some(challenge_response) = xml_element(&second.text(), "challengeresponse") else {
            return outcome;
        };
        let decrypted: Vec<u8> = cipher.decrypt(&hex::decode_lenient(&challenge_response));
        let server_response_hash: Vec<u8> = decrypted[..SHA256_LENGTH].to_vec();
        let server_challenge: Vec<u8> = decrypted[SHA256_LENGTH..SHA256_LENGTH + 16].to_vec();

        let client_secret: Vec<u8> = rand_bytes(16);
        let mut response_input: Vec<u8> = server_challenge.clone();
        response_input.extend_from_slice(self.certificate.signature());
        response_input.extend_from_slice(&client_secret);
        let response_hash = hash(&response_input);
        let encrypted_response: Vec<u8> = cipher.encrypt(&response_hash).expect("aligned");
        let third_query: String = format!(
            "/pair?{}&serverchallengeresp={}",
            self.base_query(),
            hex::encode_upper(&encrypted_response)
        );
        let third = http_get(server.http_port, &third_query).await;
        outcome
            .phase_statuses
            .push(xml_attribute(&third.text(), "status_code").unwrap_or_default());
        let Some(pairing_secret) = xml_element(&third.text(), "pairingsecret") else {
            return outcome;
        };
        let pairing_secret_bytes: Vec<u8> = hex::decode_lenient(&pairing_secret);
        let (server_secret, server_signature) = pairing_secret_bytes.split_at(16);
        let mut proof_input: Vec<u8> = random_challenge.clone();
        proof_input.extend_from_slice(server_certificate.signature());
        proof_input.extend_from_slice(server_secret);
        outcome.server_proof_valid =
            verify256(&server_certificate, server_secret, server_signature)
                && hash(&proof_input).as_slice() == server_response_hash.as_slice();

        let mut client_pairing_secret: Vec<u8> = client_secret.clone();
        client_pairing_secret.extend_from_slice(&self.private_key.sign256(&client_secret));
        let fourth_query: String = format!(
            "/pair?{}&clientpairingsecret={}",
            self.base_query(),
            hex::encode_upper(&client_pairing_secret)
        );
        let fourth = http_get(server.http_port, &fourth_query).await;
        outcome
            .phase_statuses
            .push(xml_attribute(&fourth.text(), "status_code").unwrap_or_default());
        outcome.paired = xml_element(&fourth.text(), "paired").as_deref() == Some("1");
        if !outcome.paired {
            return outcome;
        }

        let challenge_target: String = format!("/pair?{}&phrase=pairchallenge", self.base_query());
        if let Ok(response) = https_get(server.https_port, &challenge_target, Some(self)).await {
            outcome.pairchallenge_ok =
                xml_element(&response.text(), "paired").as_deref() == Some("1");
        }
        outcome
    }

    pub async fn pair_with_host_pin(
        &self,
        server: &TestServer,
        client_pin: &str,
        host_pin: &str,
    ) -> (PairOutcome, bool) {
        tokio::join!(
            self.pair(server, client_pin),
            server.approve_next_pairing(host_pin, "Test client")
        )
    }

    pub async fn pair_successfully(&self, server: &TestServer) {
        let (outcome, approved) = self.pair_with_host_pin(server, HOST_PIN, HOST_PIN).await;
        assert!(outcome.paired, "pairing failed: {outcome:?}");
        assert!(outcome.server_proof_valid);
        assert!(approved);
    }

    pub fn launch_query(&self, extra: &str) -> String {
        format!(
            "/launch?uniqueid={}&appid=1&mode=1920x1080x60&additionalStates=1&sops=1\
             &rikey=00112233445566778899AABBCCDDEEFF&rikeyid=-1234&localAudioPlayMode=0\
             &surroundAudioInfo=196610&remoteControllersBitmap=0&gcmap=0&gcpersist=0{extra}",
            self.unique_id
        )
    }
}

pub fn local_addr(port: u16) -> SocketAddr {
    SocketAddr::new(LOOPBACK, port)
}

pub fn reaches_default_ports(base: u16) -> bool {
    let lowest: i32 = i32::from(base) + PORT_HTTPS;
    let highest: i32 = i32::from(base) + RTSP_SETUP_PORT;
    let default_lowest: i32 = i32::from(DEFAULT_BASE_PORT) + PORT_HTTPS;
    let default_highest: i32 = i32::from(DEFAULT_BASE_PORT) + RTSP_SETUP_PORT;
    lowest <= default_highest && highest >= default_lowest
}

pub async fn find_free_base_port() -> u16 {
    for _ in 0..500 {
        let random: Vec<u8> = rand_bytes(2);
        let offset: u16 = ((u16::from(random[0]) << 8) | u16::from(random[1])) % 25000;
        let base: u16 = 20000 + offset;
        if reaches_default_ports(base) {
            continue;
        }
        let mut listeners: Vec<TcpListener> = Vec::new();
        let mut available: bool = true;
        for delta in [PORT_HTTPS, PORT_HTTP, RTSP_SETUP_PORT] {
            let port: u16 = (i32::from(base) + delta) as u16;
            match TcpListener::bind((LOOPBACK, port)).await {
                Ok(listener) => listeners.push(listener),
                Err(_) => {
                    available = false;
                    break;
                }
            }
        }
        if available {
            return base;
        }
    }
    panic!("no free port range found");
}
