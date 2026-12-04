use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

use crate::clients::AuthorizedClient;
use crate::config::{CONTENT_TIMEOUT, REQUEST_TIMEOUT};
use crate::crypto::Certificate;
use crate::error::Result;
use crate::nvhttp::{self, ConnectionInfo, Reply, Transport};
use crate::request_log;
use crate::server::Shared;
use crate::sws::{self, ConnectionEnd, Limits, Outcome, Request, Response};
use crate::tls;

const LIMITS: Limits = Limits {
    request_timeout: REQUEST_TIMEOUT,
    content_timeout: CONTENT_TIMEOUT,
};

fn into_outcome(reply: Reply) -> Outcome {
    match reply {
        Reply::Xml(body) => {
            Outcome::Respond(Response::ok(&[], body.as_bytes(), false).then_close())
        }
        Reply::PairingXml(body) => Outcome::Respond(Response::ok(&[], body.as_bytes(), true)),
        Reply::NotFound(body) => {
            let mut trailer: Vec<u8> = b"HTTP/1.1 404 NOT FOUND\r\n".to_vec();
            trailer.extend_from_slice(body.as_bytes());
            Outcome::Respond(
                Response::ok(&[], body.as_bytes(), false)
                    .then_append(&trailer)
                    .then_close(),
            )
        }
        Reply::Png(bytes) => Outcome::Respond(
            Response::ok(&[("Content-Type", "image/png")], &bytes, false).then_close(),
        ),
        Reply::Empty => Outcome::Respond(Response::empty()),
        Reply::NoMatch => Outcome::Drop,
    }
}

async fn dispatch(shared: Arc<Shared>, connection: ConnectionInfo, request: Request) -> Outcome {
    let started: Instant = Instant::now();
    let reply: Reply = shared
        .route(
            &connection,
            &request.method,
            &request.path,
            &request.query_string,
        )
        .await;
    request_log::log_request(&connection, &request, &reply, started.elapsed());
    into_outcome(reply)
}

async fn serve_connection<I>(io: I, shared: Arc<Shared>, connection: ConnectionInfo)
where
    I: AsyncRead + AsyncWrite + Unpin,
{
    let handler_connection: ConnectionInfo = connection.clone();
    let end: ConnectionEnd = sws::serve(io, LIMITS, move |request: Request| {
        dispatch(Arc::clone(&shared), handler_connection.clone(), request)
    })
    .await;
    request_log::log_connection_end(&connection, &end);
}

async fn write_unauthorized<I>(io: &mut I)
where
    I: AsyncWrite + Unpin,
{
    let body: String = nvhttp::unauthorized_reply();
    let response: Response = Response::ok(&[], body.as_bytes(), false).then_close();
    if let Err(error) = io.write_all(response.bytes()).await {
        tracing::debug!("Couldn't write the unauthorized response: {error}");
        return;
    }
    let _ = io.flush().await;
    let _ = io.shutdown().await;
}

fn connection_addresses(
    stream: &TcpStream,
    remote: SocketAddr,
) -> Option<(SocketAddr, SocketAddr)> {
    match stream.local_addr() {
        Ok(local) => Some((remote, local)),
        Err(error) => {
            tracing::warn!("Couldn't read the local address of {remote}: {error}");
            None
        }
    }
}

pub(crate) async fn run_http(
    shared: Arc<Shared>,
    listener: TcpListener,
    shutdown: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            () = shutdown.cancelled() => break,
            accepted = listener.accept() => accepted,
        };
        let (stream, remote) = match accepted {
            Ok(connection) => connection,
            Err(error) => {
                tracing::error!("HTTP accept failed: {error}");
                continue;
            }
        };
        let Some((remote, local)) = connection_addresses(&stream, remote) else {
            continue;
        };
        let connection: ConnectionInfo = ConnectionInfo {
            transport: Transport::Http,
            remote,
            local,
            client: None,
        };
        let shared_for_task: Arc<Shared> = Arc::clone(&shared);
        let shutdown_for_task: CancellationToken = shutdown.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = shutdown_for_task.cancelled() => {}
                () = serve_connection(stream, shared_for_task, connection) => {}
            }
        });
    }
}

fn authorize_peer(
    shared: &Shared,
    tls_stream: &tokio_rustls::server::TlsStream<TcpStream>,
    remote: SocketAddr,
) -> Option<AuthorizedClient> {
    let (_, session) = tls_stream.get_ref();
    let Some(end_entity) = session
        .peer_certificates()
        .and_then(|certificates| certificates.first())
    else {
        tracing::warn!(
            "GameStream HTTPS client refused peer={remote} reason=no-client-certificate"
        );
        return None;
    };
    let Some(certificate) = Certificate::from_der(end_entity.as_ref()) else {
        tracing::warn!(
            "GameStream HTTPS client refused peer={remote} reason=client-certificate-does-not-parse"
        );
        return None;
    };
    match shared.clients.authorize(&certificate) {
        Ok(client) => {
            tracing::debug!("{} -- verified", certificate.subject());
            Some(client)
        }
        Err(message) => {
            tracing::warn!(
                "GameStream HTTPS client refused peer={remote} reason=\"{message}\" subject=\"{}\"",
                certificate.subject()
            );
            None
        }
    }
}

async fn serve_tls_connection(
    shared: Arc<Shared>,
    acceptor: TlsAcceptor,
    stream: TcpStream,
    remote: SocketAddr,
    local: SocketAddr,
) {
    let handshake = tokio::time::timeout(REQUEST_TIMEOUT, acceptor.accept(stream)).await;
    let mut tls_stream = match handshake {
        Ok(Ok(tls_stream)) => tls_stream,
        Ok(Err(error)) => {
            tracing::warn!("GameStream TLS handshake failed peer={remote} error=\"{error}\"");
            return;
        }
        Err(_) => {
            tracing::warn!(
                "GameStream TLS handshake timed out peer={remote} timeout_ms={}",
                REQUEST_TIMEOUT.as_millis()
            );
            return;
        }
    };
    let Some(client) = authorize_peer(&shared, &tls_stream, remote) else {
        write_unauthorized(&mut tls_stream).await;
        return;
    };
    let connection: ConnectionInfo = ConnectionInfo {
        transport: Transport::Https,
        remote,
        local,
        client: Some(client),
    };
    serve_connection(tls_stream, shared, connection).await;
}

pub(crate) async fn run_https(
    shared: Arc<Shared>,
    listener: TcpListener,
    shutdown: CancellationToken,
) -> Result<()> {
    let config = tls::build_server_config(&shared.identity)?;
    let acceptor: TlsAcceptor = TlsAcceptor::from(Arc::new(config));
    loop {
        let accepted = tokio::select! {
            () = shutdown.cancelled() => break,
            accepted = listener.accept() => accepted,
        };
        let (stream, remote) = match accepted {
            Ok(connection) => connection,
            Err(error) => {
                tracing::error!("HTTPS accept failed: {error}");
                continue;
            }
        };
        let Some((remote, local)) = connection_addresses(&stream, remote) else {
            continue;
        };
        let shared_for_task: Arc<Shared> = Arc::clone(&shared);
        let acceptor_for_task: TlsAcceptor = acceptor.clone();
        let shutdown_for_task: CancellationToken = shutdown.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = shutdown_for_task.cancelled() => {}
                () = serve_tls_connection(shared_for_task, acceptor_for_task, stream, remote, local) => {}
            }
        });
    }
    Ok(())
}
