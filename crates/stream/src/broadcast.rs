use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};
use tracing::{debug, error};

use crate::audio_send;
use crate::config::{AddressFamily, HostStreamConfig, StreamPorts};
use crate::control;
use crate::error::StreamError;
use crate::host::{DefaultStreamHost, StreamHost};
use crate::recv::{self, PingRouter, SocketKind};
use crate::session::SessionShared;
use crate::source::{AudioJob, VideoJob};
use crate::sync::{BoundedQueue, DEFAULT_QUEUE_BOUND, ShutdownSignal, lock};
use crate::video_send;

const VIDEO_SEND_BUFFER_SIZE: usize = 1024 * 1024;
const RECEIVE_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Clone)]
pub struct BroadcastConfig {
    pub host_config: HostStreamConfig,
    pub host: Arc<dyn StreamHost>,
    pub shutdown: ShutdownSignal,
}

impl Default for BroadcastConfig {
    fn default() -> Self {
        Self {
            host_config: HostStreamConfig::default(),
            host: Arc::new(DefaultStreamHost),
            shutdown: ShutdownSignal::new(),
        }
    }
}

pub(crate) struct BroadcastCore {
    pub config: HostStreamConfig,
    pub host: Arc<dyn StreamHost>,
    pub video_socket: Arc<UdpSocket>,
    pub audio_socket: Arc<UdpSocket>,
    pub video_queue: BoundedQueue<VideoJob>,
    pub audio_queue: BoundedQueue<AudioJob>,
    pub router: PingRouter,
    pub sessions: Mutex<Vec<Arc<SessionShared>>>,
    pub shutdown: ShutdownSignal,
    pub host_shutdown: ShutdownSignal,
    pub running_sessions: AtomicUsize,
    pub ports: StreamPorts,
}

struct Manager {
    config: BroadcastConfig,
    slot: Mutex<Weak<BroadcastContext>>,
}

#[derive(Clone)]
pub struct Broadcast {
    manager: Arc<Manager>,
}

impl Broadcast {
    pub fn new(config: BroadcastConfig) -> Self {
        Self {
            manager: Arc::new(Manager {
                config,
                slot: Mutex::new(Weak::new()),
            }),
        }
    }

    pub fn acquire(&self) -> Result<Arc<BroadcastContext>, StreamError> {
        let mut slot = lock(&self.manager.slot);
        if let Some(context) = slot.upgrade() {
            return Ok(context);
        }
        let context = Arc::new(start_broadcast(&self.manager)?);
        *slot = Arc::downgrade(&context);
        Ok(context)
    }
}

pub struct BroadcastContext {
    manager: Arc<Manager>,
    core: Arc<BroadcastCore>,
    threads: Mutex<Vec<(&'static str, JoinHandle<()>)>>,
}

impl BroadcastContext {
    pub(crate) fn core(&self) -> &Arc<BroadcastCore> {
        &self.core
    }

    pub fn ports(&self) -> StreamPorts {
        self.core.ports
    }
}

impl Drop for BroadcastContext {
    fn drop(&mut self) {
        let _slot = lock(&self.manager.slot);
        let threads = std::mem::take(&mut *lock(&self.threads));
        end_broadcast(&self.core, threads);
    }
}

fn create_udp_socket(
    family: AddressFamily,
    bind: SocketAddr,
    what: &'static str,
    send_buffer: Option<usize>,
) -> Result<UdpSocket, StreamError> {
    let domain = if bind.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };
    let socket = Socket::new(domain, Type::DGRAM, Some(Protocol::UDP))
        .map_err(|source| StreamError::Socket { what, source })?;

    if let Some(size) = send_buffer
        && socket.set_send_buffer_size(size).is_err()
    {
        error!("Failed to set video socket send buffer size (SO_SENDBUF)");
    }

    if bind.is_ipv6() && bind.ip().is_unspecified() && family == AddressFamily::Both {
        let _ = socket.set_only_v6(false);
    }

    socket
        .bind(&bind.into())
        .map_err(|source| StreamError::Bind {
            what,
            port: bind.port(),
            source,
        })?;
    socket
        .set_read_timeout(Some(RECEIVE_POLL_INTERVAL))
        .map_err(|source| StreamError::Socket { what, source })?;
    Ok(socket.into())
}

fn start_broadcast(manager: &Arc<Manager>) -> Result<BroadcastContext, StreamError> {
    let config = manager.config.host_config.clone();
    let family = config.effective_address_family();
    let bind_ip = config.bind_ip();

    let control_bind = SocketAddr::new(bind_ip, config.ports.control);
    let (runtime, host) = control::create_host(control_bind).inspect_err(|_| {
        error!(
            "Couldn't bind Control server to port [{}], likely another process already bound to the port",
            config.ports.control
        );
    })?;
    let control_port = host
        .local_addr()
        .map_err(|error| StreamError::Enet(error.to_string()))?
        .port();

    let video_socket = create_udp_socket(
        family,
        SocketAddr::new(bind_ip, config.ports.video),
        "Video server",
        Some(VIDEO_SEND_BUFFER_SIZE),
    )
    .inspect_err(|error| error!("{error}"))?;
    let audio_socket = create_udp_socket(
        family,
        SocketAddr::new(bind_ip, config.ports.audio),
        "Audio server",
        None,
    )
    .inspect_err(|error| error!("{error}"))?;

    let ports = StreamPorts {
        video: video_socket
            .local_addr()
            .map_err(|source| StreamError::Socket {
                what: "Video server",
                source,
            })?
            .port(),
        control: control_port,
        audio: audio_socket
            .local_addr()
            .map_err(|source| StreamError::Socket {
                what: "Audio server",
                source,
            })?
            .port(),
    };

    let core = Arc::new(BroadcastCore {
        config,
        host: Arc::clone(&manager.config.host),
        video_socket: Arc::new(video_socket),
        audio_socket: Arc::new(audio_socket),
        video_queue: BoundedQueue::new(DEFAULT_QUEUE_BOUND),
        audio_queue: BoundedQueue::new(DEFAULT_QUEUE_BOUND),
        router: PingRouter::default(),
        sessions: Mutex::new(Vec::new()),
        shutdown: ShutdownSignal::new(),
        host_shutdown: manager.config.shutdown.clone(),
        running_sessions: AtomicUsize::new(0),
        ports,
    });

    let mut threads: Vec<(&'static str, JoinHandle<()>)> = Vec::new();
    if let Err(error) = spawn_threads(&core, runtime, host, &mut threads) {
        end_broadcast(&core, threads);
        return Err(error);
    }
    Ok(BroadcastContext {
        manager: Arc::clone(manager),
        core,
        threads: Mutex::new(threads),
    })
}

fn spawn_threads(
    core: &Arc<BroadcastCore>,
    runtime: tokio::runtime::Runtime,
    host: tokio_enet::Host,
    threads: &mut Vec<(&'static str, JoinHandle<()>)>,
) -> Result<(), StreamError> {
    let video_core = Arc::clone(core);
    threads.push((
        "video",
        thread::Builder::new()
            .name(String::from("stream::videoBroadcast"))
            .spawn(move || video_send::video_broadcast_thread(&video_core))
            .map_err(StreamError::Thread)?,
    ));

    let audio_core = Arc::clone(core);
    threads.push((
        "audio",
        thread::Builder::new()
            .name(String::from("stream::audioBroadcast"))
            .spawn(move || audio_send::audio_broadcast_thread(&audio_core))
            .map_err(StreamError::Thread)?,
    ));

    let control_core = Arc::clone(core);
    threads.push((
        "control",
        thread::Builder::new()
            .name(String::from("stream::controlBroadcast"))
            .spawn(move || control::control_broadcast_thread(&control_core, runtime, host))
            .map_err(StreamError::Thread)?,
    ));

    for kind in [SocketKind::Video, SocketKind::Audio] {
        let recv_core = Arc::clone(core);
        let socket = match kind {
            SocketKind::Video => Arc::clone(&core.video_socket),
            SocketKind::Audio => Arc::clone(&core.audio_socket),
        };
        threads.push((
            "listening",
            thread::Builder::new()
                .name(String::from("stream::recv"))
                .spawn(move || recv::recv_thread(&recv_core, kind, &socket))
                .map_err(StreamError::Thread)?,
        ));
    }
    Ok(())
}

fn end_broadcast(core: &BroadcastCore, threads: Vec<(&'static str, JoinHandle<()>)>) {
    core.shutdown.raise();
    core.video_queue.stop();
    core.audio_queue.stop();

    for (name, handle) in threads {
        debug!("Waiting for main {name} thread to end...");
        if handle.join().is_err() {
            error!("Main {name} thread panicked");
        }
    }
    lock(&core.sessions).clear();
    debug!("All broadcasting threads ended");
}
