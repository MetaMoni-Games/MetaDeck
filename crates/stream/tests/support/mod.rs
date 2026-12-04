#![allow(dead_code)]

use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use meta_deck_nvenc::EncodedFrame;
use meta_deck_platform::{
    FeedbackSender, GamepadArrival, GamepadBattery, GamepadId, GamepadMotion, GamepadState,
    GamepadTouch, InputPlatform, PenInput, PlatformCaps, TouchInput, TouchPort,
};
use meta_deck_proto::crypto::{
    GCM_TAG_SIZE, GcmCipher, SS_ENC_AUDIO, SS_ENC_CONTROL_V2, SS_ENC_VIDEO,
};
use meta_deck_proto::{InputConfig, InputStore};
use meta_deck_stream::{
    AudioConfig, AudioSource, AudioSourceContext, Broadcast, BroadcastConfig, DefaultStreamHost,
    HdrInfo, HostStreamConfig, LaunchSession, Session, SessionIo, SessionParams, ShutdownSignal,
    StreamConfig, StreamHost, StreamPorts, VideoConfig, VideoPacket, VideoSource,
    VideoSourceContext,
};
use tokio::runtime::{Builder, Runtime};
use tokio_enet::{Event, Host, HostConfig, Packet, PacketMode, PeerId};

pub const GCM_KEY: [u8; 16] = *b"0123456789abcdef";
pub const SESSION_IV: [u8; 16] = [
    0x00, 0x00, 0x01, 0x00, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12,
];
pub const PING_PAYLOAD: &str = "PINGPAYLOAD00001";
pub const CONNECT_DATA: u32 = 0xC0DE_0001;
pub const PACKET_SIZE: usize = 1024;
pub const BLOCK_SIZE: usize = PACKET_SIZE + 16;
pub const AUDIO_PACKET_DURATION: u32 = 5;

pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_test_writer()
        .try_init();
}

pub enum SourceCommand {
    Frame(VideoPacket),
    Hdr(HdrInfo),
}

#[derive(Default)]
pub struct SourceLog {
    pub idr_requests: usize,
    pub invalidations: Vec<(i64, i64)>,
    pub video_started: bool,
    pub audio_started: bool,
    pub video_ended: bool,
    pub audio_ended: bool,
}

struct FakeVideo {
    commands: Receiver<SourceCommand>,
    log: Arc<Mutex<SourceLog>>,
}

impl VideoSource for FakeVideo {
    fn run(self: Box<Self>, context: VideoSourceContext) {
        self.log.lock().unwrap().video_started = true;
        while !context.shutdown.is_raised() {
            match self.commands.recv_timeout(Duration::from_millis(5)) {
                Ok(SourceCommand::Frame(packet)) => {
                    context.frames.send(packet);
                }
                Ok(SourceCommand::Hdr(info)) => {
                    context.hdr.raise(info);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            if context.idr_requests.take().is_some() {
                self.log.lock().unwrap().idr_requests += 1;
            }
            if let Some(range) = context.invalidate_ref_frames.take() {
                self.log.lock().unwrap().invalidations.push(range);
            }
        }
        self.log.lock().unwrap().video_ended = true;
    }
}

struct FakeAudio {
    packets: Receiver<Vec<u8>>,
    log: Arc<Mutex<SourceLog>>,
}

impl AudioSource for FakeAudio {
    fn run(self: Box<Self>, context: AudioSourceContext) {
        self.log.lock().unwrap().audio_started = true;
        while !context.shutdown.is_raised() {
            match self.packets.recv_timeout(Duration::from_millis(5)) {
                Ok(packet) => {
                    context.packets.send(packet);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        self.log.lock().unwrap().audio_ended = true;
    }
}

#[derive(Clone, Default)]
pub struct PlatformShared {
    pub log: Arc<Mutex<Vec<String>>>,
    pub feedback: Arc<Mutex<Option<FeedbackSender>>>,
}

struct RecordingPlatform {
    shared: PlatformShared,
}

impl RecordingPlatform {
    fn record(&self, entry: String) {
        self.shared.log.lock().unwrap().push(entry);
    }
}

impl InputPlatform for RecordingPlatform {
    fn mouse_location(&mut self) -> Option<(i32, i32)> {
        None
    }
    fn move_mouse(&mut self, delta_x: i32, delta_y: i32) {
        self.record(format!("move_mouse {delta_x} {delta_y}"));
    }
    fn move_mouse_in_port(&mut self, _touch_port: &TouchPort, delta_x: i32, delta_y: i32) {
        self.record(format!("move_mouse_in_port {delta_x} {delta_y}"));
    }
    fn abs_mouse(&mut self, _touch_port: &TouchPort, x: f32, y: f32) {
        self.record(format!("abs_mouse {x} {y}"));
    }
    fn button_mouse(&mut self, button: i32, release: bool) {
        self.record(format!("button_mouse {button} {release}"));
    }
    fn scroll(&mut self, distance: i32) {
        self.record(format!("scroll {distance}"));
    }
    fn hscroll(&mut self, distance: i32) {
        self.record(format!("hscroll {distance}"));
    }
    fn keyboard_update(&mut self, modcode: u16, release: bool, _flags: u8, _extended: bool) {
        self.record(format!("keyboard_update {modcode} {release}"));
    }
    fn unicode(&mut self, _utf8: &[u8]) {}
    fn touch_update(&mut self, _touch_port: &TouchPort, _touch: &TouchInput) {}
    fn pen_update(&mut self, _touch_port: &TouchPort, _pen: &PenInput) {}
    fn alloc_gamepad(
        &mut self,
        id: GamepadId,
        _arrival: &GamepadArrival,
        feedback: FeedbackSender,
    ) -> Result<(), String> {
        self.record(format!("alloc_gamepad {}", id.client_relative_index));
        *self.shared.feedback.lock().unwrap() = Some(feedback);
        Ok(())
    }
    fn rebind_gamepad(&mut self, id: GamepadId, feedback: FeedbackSender) -> Result<(), String> {
        self.record(format!("rebind_gamepad {}", id.client_relative_index));
        *self.shared.feedback.lock().unwrap() = Some(feedback);
        Ok(())
    }
    fn free_gamepad(&mut self, global_index: i32) {
        self.record(format!("free_gamepad {global_index}"));
    }
    fn gamepad_update(&mut self, _global_index: i32, _state: &GamepadState) {}
    fn gamepad_touch(&mut self, _touch: &GamepadTouch) {}
    fn gamepad_motion(&mut self, _motion: &GamepadMotion) {}
    fn gamepad_battery(&mut self, _battery: &GamepadBattery) {}
    fn capabilities(&self) -> PlatformCaps {
        PlatformCaps(0)
    }
}

pub struct Options {
    pub ping_timeout: Duration,
    pub encryption_flags: u32,
    pub ml_feature_flags: u32,
    pub control_protocol_type: i32,
    pub app_running: Option<Arc<AtomicBool>>,
}

struct AppHost {
    running: Arc<AtomicBool>,
}

impl StreamHost for AppHost {
    fn app_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            ping_timeout: Duration::from_secs(5),
            encryption_flags: SS_ENC_CONTROL_V2 | SS_ENC_VIDEO | SS_ENC_AUDIO,
            ml_feature_flags: 0x02,
            control_protocol_type: 13,
            app_running: None,
        }
    }
}

pub struct Harness {
    pub broadcast: Broadcast,
    pub session: Session,
    pub ports: StreamPorts,
    pub video_commands: Sender<SourceCommand>,
    pub audio_packets: Sender<Vec<u8>>,
    pub log: Arc<Mutex<SourceLog>>,
    pub platform: PlatformShared,
    pub host_shutdown: ShutdownSignal,
    pub options: Options,
}

pub fn session_params(options: &Options) -> SessionParams {
    SessionParams {
        config: StreamConfig {
            audio: AudioConfig {
                packet_duration: AUDIO_PACKET_DURATION,
                channels: 2,
                ..AudioConfig::default()
            },
            video: VideoConfig {
                width: 1920,
                height: 1080,
                framerate: 60,
                ..VideoConfig::default()
            },
            packet_size: PACKET_SIZE,
            min_required_fec_packets: 2,
            ml_feature_flags: options.ml_feature_flags,
            control_protocol_type: options.control_protocol_type,
            audio_qos_type: 0,
            video_qos_type: 0,
            encryption_flags_enabled: options.encryption_flags,
            gcmap: None,
        },
        launch: LaunchSession {
            id: 7,
            gcm_key: GCM_KEY,
            iv: SESSION_IV,
            av_ping_payload: String::from(PING_PAYLOAD),
            control_connect_data: CONNECT_DATA,
            unique_id: String::from("0123456789ABCDEF"),
            client_cert: String::from(
                "-----BEGIN CERTIFICATE-----\ntest\n-----END CERTIFICATE-----",
            ),
        },
    }
}

impl Harness {
    pub fn start(options: Options) -> Harness {
        init_tracing();
        let host_shutdown = ShutdownSignal::new();
        let host_config = HostStreamConfig {
            ping_timeout: options.ping_timeout,
            bind_address: Some("127.0.0.1".parse().unwrap()),
            ports: StreamPorts {
                video: 0,
                control: 0,
                audio: 0,
            },
            ..HostStreamConfig::default()
        };
        let broadcast = Broadcast::new(BroadcastConfig {
            host_config,
            host: match &options.app_running {
                Some(running) => Arc::new(AppHost {
                    running: Arc::clone(running),
                }) as Arc<dyn StreamHost>,
                None => Arc::new(DefaultStreamHost),
            },
            shutdown: host_shutdown.clone(),
        });

        let (video_commands, video_receiver) = mpsc::channel();
        let (audio_packets, audio_receiver) = mpsc::channel();
        let log = Arc::new(Mutex::new(SourceLog::default()));
        let platform = PlatformShared::default();
        let platform_for_factory = platform.clone();

        let session = Session::alloc(
            session_params(&options),
            SessionIo {
                video: Box::new(FakeVideo {
                    commands: video_receiver,
                    log: Arc::clone(&log),
                }),
                audio: Box::new(FakeAudio {
                    packets: audio_receiver,
                    log: Arc::clone(&log),
                }),
                input: InputStore::new(Box::new(move || {
                    Box::new(RecordingPlatform {
                        shared: platform_for_factory,
                    })
                })),
                input_config: InputConfig::default(),
                input_events: None,
            },
        );
        session.start(&broadcast, "127.0.0.1").unwrap();
        let ports = session.stream_ports().unwrap();

        Harness {
            broadcast,
            session,
            ports,
            video_commands,
            audio_packets,
            log,
            platform,
            host_shutdown,
            options,
        }
    }

    pub fn control_addr(&self) -> SocketAddr {
        SocketAddr::new("127.0.0.1".parse().unwrap(), self.ports.control)
    }

    pub fn video_addr(&self) -> SocketAddr {
        SocketAddr::new("127.0.0.1".parse().unwrap(), self.ports.video)
    }

    pub fn audio_addr(&self) -> SocketAddr {
        SocketAddr::new("127.0.0.1".parse().unwrap(), self.ports.audio)
    }
}

pub fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub struct UdpClient {
    pub socket: UdpSocket,
    pub server: SocketAddr,
}

impl UdpClient {
    pub fn new(server: SocketAddr) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        Self { socket, server }
    }

    pub fn session_ping(&self, sequence: u32) {
        let mut datagram = PING_PAYLOAD.as_bytes().to_vec();
        datagram.extend_from_slice(&sequence.to_be_bytes());
        self.socket.send_to(&datagram, self.server).unwrap();
    }

    pub fn legacy_ping(&self) {
        self.socket.send_to(b"PING", self.server).unwrap();
    }

    pub fn receive(&self) -> Option<Vec<u8>> {
        let mut buffer = vec![0u8; 4096];
        match self.socket.recv_from(&mut buffer) {
            Ok((length, _)) => {
                buffer.truncate(length);
                Some(buffer)
            }
            Err(_) => None,
        }
    }

    pub fn ping_until_data(&self, timeout: Duration, legacy: bool) -> Option<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        let mut sequence = 0u32;
        while Instant::now() < deadline {
            if legacy {
                self.legacy_ping();
            } else {
                self.session_ping(sequence);
            }
            sequence += 1;
            if let Some(datagram) = self.receive() {
                return Some(datagram);
            }
        }
        None
    }

    pub fn collect_until_idle(&self, first: Option<Vec<u8>>, idle: Duration) -> Vec<Vec<u8>> {
        let mut datagrams: Vec<Vec<u8>> = first.into_iter().collect();
        let mut last = Instant::now();
        while last.elapsed() < idle {
            if let Some(datagram) = self.receive() {
                datagrams.push(datagram);
                last = Instant::now();
            }
        }
        datagrams
    }
}

pub struct ControlClient {
    runtime: Runtime,
    host: Host,
    peer: PeerId,
    cipher: GcmCipher,
    sequence: u32,
    pub connected: bool,
    pub disconnected: bool,
    pub messages: Vec<(u16, Vec<u8>)>,
}

impl ControlClient {
    pub fn connect(server: SocketAddr, connect_data: u32) -> Self {
        let runtime = Builder::new_current_thread().enable_all().build().unwrap();
        let (host, peer) = {
            let _guard = runtime.enter();
            let mut host = Host::new(HostConfig {
                address: None,
                peer_count: 1,
                channel_limit: 3,
                ..HostConfig::default()
            })
            .unwrap();
            let peer = host.connect(server, 3, connect_data).unwrap();
            (host, peer)
        };
        let mut client = Self {
            runtime,
            host,
            peer,
            cipher: GcmCipher::new(&GCM_KEY),
            sequence: 0,
            connected: false,
            disconnected: false,
            messages: Vec::new(),
        };
        client.pump(Duration::from_millis(50));
        client
    }

    pub fn pump(&mut self, duration: Duration) {
        let deadline = Instant::now() + duration;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let timeout = remaining.min(Duration::from_millis(10));
            let event = self.runtime.block_on(self.host.service(timeout)).unwrap();
            match event {
                Some(Event::Connect { .. }) => self.connected = true,
                Some(Event::Disconnect { .. }) => self.disconnected = true,
                Some(Event::Receive { packet, .. }) => {
                    let decoded = decode_host_packet(&self.cipher, packet.data());
                    self.messages.push(decoded);
                }
                None => {}
            }
        }
        let _ = self.runtime.block_on(self.host.flush());
    }

    pub fn pump_until(
        &mut self,
        timeout: Duration,
        mut condition: impl FnMut(&Self) -> bool,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if condition(self) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            self.pump(Duration::from_millis(20));
        }
    }

    pub fn send_raw(&mut self, payload: &[u8]) {
        let peer = self.host.peer_mut(self.peer).unwrap();
        peer.send(0, Packet::new(payload, PacketMode::ReliableSequenced))
            .unwrap();
        let _ = self.runtime.block_on(self.host.flush());
    }

    pub fn send_encrypted(&mut self, message_type: u16, payload: &[u8]) {
        let mut plaintext = Vec::new();
        plaintext.extend_from_slice(&message_type.to_le_bytes());
        plaintext.extend_from_slice(&(payload.len() as u16).to_le_bytes());
        plaintext.extend_from_slice(payload);

        let sequence = self.sequence;
        self.sequence += 1;
        let mut iv = [0u8; 12];
        iv[..4].copy_from_slice(&sequence.to_le_bytes());
        iv[10] = b'C';
        iv[11] = b'C';
        let tag = self.cipher.encrypt_detached(&iv, &mut plaintext).unwrap();

        let mut packet = Vec::new();
        packet.extend_from_slice(&1u16.to_le_bytes());
        packet.extend_from_slice(&((plaintext.len() + GCM_TAG_SIZE + 4) as u16).to_le_bytes());
        packet.extend_from_slice(&sequence.to_le_bytes());
        packet.extend_from_slice(&tag);
        packet.extend_from_slice(&plaintext);
        self.send_raw(&packet);
    }

    pub fn send_periodic_ping(&mut self) {
        self.send_encrypted(0x0200, &[0, 0]);
    }

    pub fn disconnect(&mut self) {
        let peer = self.host.peer_mut(self.peer).unwrap();
        peer.disconnect(0);
        self.pump(Duration::from_millis(200));
    }

    pub fn find_message(&self, message_type: u16) -> Option<&Vec<u8>> {
        self.messages
            .iter()
            .find(|(candidate, _)| *candidate == message_type)
            .map(|(_, payload)| payload)
    }
}

pub fn decode_host_packet(cipher: &GcmCipher, packet: &[u8]) -> (u16, Vec<u8>) {
    assert_eq!(u16::from_le_bytes([packet[0], packet[1]]), 0x0001);
    let length = usize::from(u16::from_le_bytes([packet[2], packet[3]]));
    let sequence = u32::from_le_bytes(packet[4..8].try_into().unwrap());
    let tag = &packet[8..8 + GCM_TAG_SIZE];
    let mut ciphertext = packet[8 + GCM_TAG_SIZE..4 + length].to_vec();
    let mut iv = [0u8; 12];
    iv[..4].copy_from_slice(&sequence.to_le_bytes());
    iv[10] = b'H';
    iv[11] = b'C';
    cipher.decrypt_detached(&iv, &mut ciphertext, tag).unwrap();
    let message_type = u16::from_le_bytes([ciphertext[0], ciphertext[1]]);
    let payload_length = usize::from(u16::from_le_bytes([ciphertext[2], ciphertext[3]]));
    assert_eq!(payload_length, ciphertext.len() - 4);
    (message_type, ciphertext[4..].to_vec())
}

pub fn encoded_frame(data: Vec<u8>, frame_index: u64, idr: bool) -> EncodedFrame {
    EncodedFrame {
        data,
        frame_index,
        idr,
        after_ref_frame_invalidation: false,
    }
}
