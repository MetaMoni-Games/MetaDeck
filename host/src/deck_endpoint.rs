use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::deck_session::{Encodable, LiveStream, run};
use crate::deck_wire::{Refusal, StreamConfig};

pub trait Backend: Send + Sync + 'static {
    fn encodable(&self) -> Encodable;
    fn start(&self, config: &StreamConfig, bitrate_kbps: u32) -> Result<LiveStream, Refusal>;
}

pub async fn bind(port: u16) -> io::Result<TcpListener> {
    TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await
}

pub async fn serve(listener: TcpListener, backend: Arc<dyn Backend>, shutdown: CancellationToken) {
    let mut sessions = JoinSet::new();
    loop {
        tokio::select! {
            () = shutdown.cancelled() => break,
            Some(_) = sessions.join_next() => {}
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, peer)) => {
                        sessions.spawn(session(stream, peer, Arc::clone(&backend)));
                    }
                    Err(error) => {
                        tracing::warn!("MetaDeck endpoint accept failed: {error}");
                    }
                }
            }
        }
    }
    sessions.shutdown().await;
}

async fn session(stream: TcpStream, peer: SocketAddr, backend: Arc<dyn Backend>) {
    if !peer.ip().is_loopback() {
        tracing::warn!("MetaDeck endpoint dropped a connection that is not from loopback");
        return;
    }
    if let Err(error) = stream.set_nodelay(true) {
        tracing::debug!("MetaDeck endpoint could not disable Nagle: {error}");
    }
    tracing::info!("MetaDeck session connected");
    let end = run(
        stream,
        || backend.encodable(),
        |config, bitrate_kbps| backend.start(config, bitrate_kbps),
    )
    .await;
    tracing::info!(?end, "MetaDeck session ended");
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::sync::mpsc::{Sender, channel};
    use tokio::task::JoinHandle;

    use super::*;
    use crate::deck_session::{InputSink, SourceFrame};

    const HELLO: [u8; 24] = [
        0, 0, 0, 0x14, 1, 0, 1, 0, 0, 7, 0x80, 0, 0, 4, 0x38, 0, 0, 0, 0x3c, 0, 0, 0x4e, 0x20, 3,
    ];
    const CONFIG_HEVC: [u8; 18] = [
        0, 0, 0, 0x0e, 2, 2, 0, 0, 7, 0x80, 0, 0, 4, 0x38, 0, 0, 0, 0x3c,
    ];
    const REFUSE_BUSY: [u8; 6] = [0, 0, 0, 2, 3, 2];
    const BYE: [u8; 5] = [0, 0, 0, 1, 0x0b];

    #[derive(Default)]
    struct FakeHost {
        busy: Arc<AtomicBool>,
        frames: Mutex<Vec<Sender<SourceFrame>>>,
        released: Arc<AtomicUsize>,
    }

    struct FakeInput {
        busy: Arc<AtomicBool>,
        released: Arc<AtomicUsize>,
    }

    impl InputSink for FakeInput {
        fn packet(&mut self, _packet: Vec<u8>) {}

        fn release_all(&mut self) {
            self.released.fetch_add(1, Ordering::SeqCst);
        }
    }

    impl Drop for FakeInput {
        fn drop(&mut self) {
            self.busy.store(false, Ordering::SeqCst);
        }
    }

    impl Backend for FakeHost {
        fn encodable(&self) -> Encodable {
            Encodable {
                h264: true,
                hevc: true,
            }
        }

        fn start(&self, _config: &StreamConfig, _bitrate: u32) -> Result<LiveStream, Refusal> {
            if self.busy.swap(true, Ordering::SeqCst) {
                return Err(Refusal::Busy);
            }
            let (sender, frames) = channel(4);
            self.frames.lock().expect("test mutex").push(sender);
            Ok(LiveStream {
                frames,
                request_keyframe: Box::new(|| {}),
                input: Box::new(FakeInput {
                    busy: Arc::clone(&self.busy),
                    released: Arc::clone(&self.released),
                }),
                epoch: Instant::now(),
            })
        }
    }

    struct Rig {
        address: SocketAddr,
        host: Arc<FakeHost>,
        shutdown: CancellationToken,
        server: JoinHandle<()>,
    }

    async fn rig() -> Rig {
        let listener = bind(0).await.expect("bind an ephemeral loopback port");
        let address = listener.local_addr().expect("listener address");
        let host = Arc::new(FakeHost::default());
        let shutdown = CancellationToken::new();
        let backend: Arc<dyn Backend> = host.clone();
        let server = tokio::spawn(serve(listener, backend, shutdown.clone()));
        Rig {
            address,
            host,
            shutdown,
            server,
        }
    }

    async fn greet(address: SocketAddr) -> (TcpStream, Vec<u8>) {
        let mut client = TcpStream::connect(address).await.expect("connect");
        client.write_all(&HELLO).await.expect("hello");
        let mut prefix = [0; 4];
        client.read_exact(&mut prefix).await.expect("answer length");
        let mut answer = prefix.to_vec();
        let mut body = vec![0; u32::from_be_bytes(prefix) as usize];
        client.read_exact(&mut body).await.expect("answer body");
        answer.extend_from_slice(&body);
        (client, answer)
    }

    async fn settle(done: impl Fn() -> bool) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("the endpoint reacted");
    }

    #[tokio::test]
    async fn the_listener_is_bound_to_loopback_only() {
        let listener = bind(0).await.expect("bind");
        let address = listener.local_addr().expect("listener address");
        assert!(address.ip().is_loopback());
        assert_ne!(address.port(), 0);
    }

    #[tokio::test]
    async fn a_connection_is_served_a_session() {
        let rig = rig().await;
        let (mut client, answer) = greet(rig.address).await;
        assert_eq!(answer, CONFIG_HEVC);
        client.write_all(&BYE).await.expect("bye");
        settle(|| rig.host.released.load(Ordering::SeqCst) == 1).await;
        settle(|| !rig.host.busy.load(Ordering::SeqCst)).await;
    }

    #[tokio::test]
    async fn a_second_session_is_refused_until_the_first_ends() {
        let rig = rig().await;
        let (first, answer) = greet(rig.address).await;
        assert_eq!(answer, CONFIG_HEVC);
        let (_second, answer) = greet(rig.address).await;
        assert_eq!(answer, REFUSE_BUSY);
        drop(first);
        settle(|| !rig.host.busy.load(Ordering::SeqCst)).await;
        let (_third, answer) = greet(rig.address).await;
        assert_eq!(answer, CONFIG_HEVC);
    }

    #[tokio::test]
    async fn a_connection_that_says_nothing_does_not_hold_the_session() {
        let rig = rig().await;
        let _silent = TcpStream::connect(rig.address).await.expect("connect");
        let (_client, answer) = greet(rig.address).await;
        assert_eq!(answer, CONFIG_HEVC);
    }

    #[tokio::test]
    async fn shutdown_ends_the_listener_and_its_sessions() {
        let rig = rig().await;
        let (mut client, _) = greet(rig.address).await;
        rig.shutdown.cancel();
        rig.server.await.expect("server task");
        let mut rest = Vec::new();
        let _ = client.read_to_end(&mut rest).await;
        assert!(rest.is_empty());
        assert_eq!(rig.host.released.load(Ordering::SeqCst), 1);
        settle(|| !rig.host.busy.load(Ordering::SeqCst)).await;
        assert!(TcpStream::connect(rig.address).await.is_err());
    }
}
