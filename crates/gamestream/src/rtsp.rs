use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

use crate::host::{StreamSession, StreamStartRequest};
use crate::network::{self, AUDIO_STREAM_PORT, CONTROL_PORT, VIDEO_STREAM_PORT};
use crate::rtsp_crypto::{self, ENCRYPTED_HEADER_SIZE, EncryptedHeader};
use crate::rtsp_message::{self, RtspMessage, parse_message};
use crate::sdp::{self, AnnounceContext, AnnounceError, DescribeInput};
use crate::server::Shared;
use crate::session::LaunchSession;
use crate::stream_config::StreamConfig;

pub const MAX_MESSAGE_SIZE: usize = 2048;
pub const SESSION_HEADER: &str = "DEADBEEFCAFE;timeout = 90";
pub const CONNECT_DATA_HEADER: &str = "X-SS-Connect-Data";
pub const PING_PAYLOAD_HEADER: &str = "X-SS-Ping-Payload";

const SESSION_CLEANUP_INTERVAL: Duration = Duration::from_millis(500);

type Options = Vec<(String, String)>;

enum ReadFailure {
    BadRequest,
    Closed,
}

fn find_header_end(data: &[u8]) -> Option<usize> {
    data.windows(4)
        .position(|window| window == b"\r\n\r\n")
        .map(|index| index + 4)
}

async fn read_plaintext_message(stream: &mut TcpStream) -> Result<RtspMessage, ReadFailure> {
    let mut buffer: [u8; MAX_MESSAGE_SIZE] = [0; MAX_MESSAGE_SIZE];
    let mut length: usize = 0;
    loop {
        if length == buffer.len() {
            tracing::error!("RTSP: Exceeded maximum rtsp packet size: {MAX_MESSAGE_SIZE}");
            return Err(ReadFailure::BadRequest);
        }
        let read: usize = match stream.read(&mut buffer[length..]).await {
            Ok(0) => {
                tracing::error!("RTSP: Couldn't read from tcp socket: connection closed");
                return Err(ReadFailure::Closed);
            }
            Ok(read) => read,
            Err(error) => {
                tracing::error!("RTSP: Couldn't read from tcp socket: {error}");
                return Err(ReadFailure::Closed);
            }
        };
        length += read;

        let Some(header_end) = find_header_end(&buffer[..length]) else {
            continue;
        };
        let message: RtspMessage = match parse_message(&buffer[..length]) {
            Ok(message) => message,
            Err(error) => {
                tracing::error!("Malformed RTSP message: [{error}]");
                return Err(ReadFailure::BadRequest);
            }
        };

        let mut content_length: i64 = 0;
        if let Some(content) = message.option_exact("Content-length") {
            tracing::debug!("Found Content-Length: {content} bytes");
            let digits: &str = content.trim_start_matches(|c: char| !c.is_ascii_digit());
            content_length = crate::hex::from_view(digits);
        }
        let received: i64 = (length - header_end) as i64;
        if received >= content_length {
            if received > content_length {
                tracing::warn!("(end - crlf) > content_length -- {received} > {content_length}");
            }
            return Ok(message);
        }
    }
}

async fn read_encrypted_message(
    stream: &mut TcpStream,
    session: &LaunchSession,
) -> Result<RtspMessage, ReadFailure> {
    let Some(cipher) = &session.rtsp_cipher else {
        return Err(ReadFailure::BadRequest);
    };
    let mut header_bytes: [u8; ENCRYPTED_HEADER_SIZE] = [0; ENCRYPTED_HEADER_SIZE];
    if let Err(error) = stream.read_exact(&mut header_bytes).await {
        tracing::error!(
            "RTSP: handle_read_encrypted_header(): Couldn't read from tcp socket: {error}"
        );
        return Err(ReadFailure::BadRequest);
    }
    let header: EncryptedHeader = EncryptedHeader::parse(&header_bytes);
    if !header.is_encrypted() {
        tracing::error!("RTSP: handle_read_encrypted_header(): Rejecting unencrypted RTSP message");
        return Err(ReadFailure::BadRequest);
    }
    let payload_length: usize = header.payload_length() as usize;
    if ENCRYPTED_HEADER_SIZE + payload_length >= MAX_MESSAGE_SIZE {
        tracing::error!(
            "RTSP: handle_read_encrypted_header(): Exceeded maximum rtsp packet size: {MAX_MESSAGE_SIZE}"
        );
        return Err(ReadFailure::BadRequest);
    }
    let mut payload: Vec<u8> = vec![0; payload_length];
    if let Err(error) = stream.read_exact(&mut payload).await {
        tracing::error!("RTSP: handle_read_encrypted(): Couldn't read from tcp socket: {error}");
        return Err(ReadFailure::BadRequest);
    }
    let Some(plaintext) = rtsp_crypto::open_request(cipher, &header, &payload) else {
        tracing::error!("Failed to verify RTSP message tag");
        return Err(ReadFailure::BadRequest);
    };
    match parse_message(&plaintext) {
        Ok(message) => Ok(message),
        Err(error) => {
            tracing::error!("Malformed RTSP message: [{error}]");
            Err(ReadFailure::BadRequest)
        }
    }
}

async fn send_all(stream: &mut TcpStream, bytes: &[u8]) -> bool {
    if let Err(error) = stream.write_all(bytes).await {
        tracing::error!("RTSP: Couldn't send data over tcp socket: {error}");
        return false;
    }
    true
}

async fn respond(
    stream: &mut TcpStream,
    session: &LaunchSession,
    status_code: i32,
    status_string: &str,
    options: &[(String, String)],
    payload: &[u8],
) {
    let header: Vec<u8> = rtsp_message::serialize_response(status_code, status_string, options);
    tracing::debug!(
        "---Begin Response---\n{}\n{}\n---End Response---",
        String::from_utf8_lossy(&header),
        String::from_utf8_lossy(payload)
    );

    if let Some(cipher) = &session.rtsp_cipher {
        let counter: u32 = session.next_rtsp_iv_counter();
        let mut plaintext: Vec<u8> = header;
        plaintext.extend_from_slice(payload);
        match rtsp_crypto::seal_response(cipher, counter, &plaintext) {
            Some(message) => {
                send_all(stream, &message).await;
            }
            None => tracing::error!("Failed to encrypt the RTSP response"),
        }
        return;
    }

    if !send_all(stream, &header).await {
        return;
    }
    send_all(stream, payload).await;
}

fn cseq_options(message: &RtspMessage) -> Options {
    vec![("CSeq".to_string(), message.sequence_number.to_string())]
}

async fn cmd_not_found(stream: &mut TcpStream, session: &LaunchSession) {
    respond(stream, session, 404, "NOT FOUND", &[], &[]).await;
}

async fn cmd_option(stream: &mut TcpStream, session: &LaunchSession, message: &RtspMessage) {
    respond(stream, session, 200, "OK", &cseq_options(message), &[]).await;
}

async fn cmd_describe(
    shared: &Shared,
    stream: &mut TcpStream,
    remote: SocketAddr,
    session: &LaunchSession,
    message: &RtspMessage,
) {
    let info = shared.host.server_info();
    let sdp: String = sdp::build_describe(&DescribeInput {
        platform_capabilities: info.platform_capabilities,
        encryption_mode: shared.encryption_mode_for(remote.ip()),
        video: &info.video,
        surround_params: &session.surround_params,
    });
    respond(
        stream,
        session,
        200,
        "OK",
        &cseq_options(message),
        sdp.as_bytes(),
    )
    .await;
}

async fn cmd_setup(
    shared: &Shared,
    stream: &mut TcpStream,
    session: &LaunchSession,
    message: &RtspMessage,
) {
    let target: &str = message.target().unwrap_or_default();
    let Some(equals) = target.find('=') else {
        cmd_not_found(stream, session).await;
        return;
    };
    let after_equals: &str = &target[equals + 1..];
    let stream_type: &str = after_equals
        .split_once('/')
        .map_or(after_equals, |(stream_type, _)| stream_type);

    let base_port: u16 = shared.config.base_port;
    let port: u16 = match stream_type {
        "audio" => network::map_port(base_port, AUDIO_STREAM_PORT),
        "video" => network::map_port(base_port, VIDEO_STREAM_PORT),
        "control" => network::map_port(base_port, CONTROL_PORT),
        _ => {
            cmd_not_found(stream, session).await;
            return;
        }
    };

    let mut options: Options = cseq_options(message);
    options.push(("Session".to_string(), SESSION_HEADER.to_string()));
    options.push(("Transport".to_string(), format!("server_port={port}")));
    if stream_type == "control" {
        options.push((
            CONNECT_DATA_HEADER.to_string(),
            session.control_connect_data.to_string(),
        ));
    } else {
        options.push((
            PING_PAYLOAD_HEADER.to_string(),
            session.av_ping_payload.clone(),
        ));
    }
    respond(stream, session, 200, "OK", &options, &[]).await;
}

async fn cmd_announce(
    shared: &Shared,
    stream: &mut TcpStream,
    remote: SocketAddr,
    session: &Arc<LaunchSession>,
    message: &RtspMessage,
) {
    let info = shared.host.server_info();
    let context: AnnounceContext<'_> = AnnounceContext {
        session,
        host_header: message.option_exact("Host"),
        settings: &shared.config.stream,
        video: &info.video,
        encryption_mode: shared.encryption_mode_for(remote.ip()),
    };
    let config: StreamConfig = match sdp::parse_announce(&message.payload, &context) {
        Ok(config) => config,
        Err(AnnounceError::BadRequest) => {
            respond(
                stream,
                session,
                400,
                "BAD REQUEST",
                &cseq_options(message),
                &[],
            )
            .await;
            return;
        }
        Err(AnnounceError::Forbidden) => {
            respond(
                stream,
                session,
                403,
                "Forbidden",
                &cseq_options(message),
                &[],
            )
            .await;
            return;
        }
    };

    let request: StreamStartRequest = StreamStartRequest {
        config,
        launch_session: Arc::clone(session),
        client_address: network::normalize_address(remote.ip()),
    };
    match shared.host.start_stream(request).await {
        Ok(stream_session) => {
            let stream_session: Arc<dyn StreamSession> = stream_session;
            shared.sessions.insert(stream_session);
            respond(stream, session, 200, "OK", &cseq_options(message), &[]).await;
        }
        Err(error) => {
            tracing::error!("Failed to start a streaming session: {error}");
            respond(
                stream,
                session,
                500,
                "Internal Server Error",
                &cseq_options(message),
                &[],
            )
            .await;
        }
    }
}

async fn cmd_play(stream: &mut TcpStream, session: &LaunchSession, message: &RtspMessage) {
    respond(stream, session, 200, "OK", &cseq_options(message), &[]).await;
}

fn log_message(message: &RtspMessage) {
    tracing::debug!(
        "RTSP message: command {:?} target {:?} sequence {}",
        message.command(),
        message.target(),
        message.sequence_number
    );
    for (name, content) in &message.options {
        tracing::debug!("{name} :: {content}");
    }
    tracing::debug!("payload :: {}", String::from_utf8_lossy(&message.payload));
}

async fn handle_connection(
    shared: Arc<Shared>,
    mut stream: TcpStream,
    remote: SocketAddr,
    session: Arc<LaunchSession>,
) {
    let read_timeout: Duration = shared.config.stream.ping_timeout;
    let read = async {
        if session.rtsp_cipher.is_some() {
            read_encrypted_message(&mut stream, &session).await
        } else {
            read_plaintext_message(&mut stream).await
        }
    };
    let read_result: Result<RtspMessage, ReadFailure> =
        match tokio::time::timeout(read_timeout, read).await {
            Ok(result) => result,
            Err(_) => {
                tracing::debug!("RTSP request from {remote} did not arrive in {read_timeout:?}");
                Err(ReadFailure::Closed)
            }
        };
    let message: RtspMessage = match read_result {
        Ok(message) => message,
        Err(ReadFailure::BadRequest) => {
            respond(&mut stream, &session, 400, "BAD REQUEST", &[], &[]).await;
            let _ = stream.shutdown().await;
            return;
        }
        Err(ReadFailure::Closed) => {
            let _ = stream.shutdown().await;
            return;
        }
    };
    log_message(&message);

    match message.command() {
        Some("OPTIONS") => cmd_option(&mut stream, &session, &message).await,
        Some("DESCRIBE") => cmd_describe(&shared, &mut stream, remote, &session, &message).await,
        Some("SETUP") => cmd_setup(&shared, &mut stream, &session, &message).await,
        Some("ANNOUNCE") => cmd_announce(&shared, &mut stream, remote, &session, &message).await,
        Some("PLAY") => cmd_play(&mut stream, &session, &message).await,
        _ => cmd_not_found(&mut stream, &session).await,
    }
    let _ = stream.shutdown().await;
}

pub(crate) async fn run_rtsp(
    shared: Arc<Shared>,
    listener: TcpListener,
    shutdown: CancellationToken,
) {
    let mut cleanup: tokio::time::Interval = tokio::time::interval(SESSION_CLEANUP_INTERVAL);
    loop {
        tokio::select! {
            _ = shutdown.cancelled() => break,
            _ = cleanup.tick() => {
                shared.sessions.clear(crate::session::ClearScope::StoppingOnly).await;
            }
            accepted = listener.accept() => {
                let (stream, remote) = match accepted {
                    Ok(connection) => connection,
                    Err(error) => {
                        tracing::error!("Couldn't accept incoming connections: {error}");
                        continue;
                    }
                };
                let Some(session) = shared.launches.view() else {
                    tracing::debug!("No pending session for incoming RTSP connection");
                    drop(stream);
                    continue;
                };
                let shared_for_task: Arc<Shared> = Arc::clone(&shared);
                let shutdown_for_task: CancellationToken = shutdown.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = shutdown_for_task.cancelled() => {}
                        _ = handle_connection(shared_for_task, stream, remote, session) => {}
                    }
                });
            }
        }
    }
    shared.sessions.clear(crate::session::ClearScope::All).await;
}
