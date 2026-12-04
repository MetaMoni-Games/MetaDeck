use std::any::Any;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use meta_deck_platform::Feedback;
use meta_deck_proto::crypto::{SS_ENC_AUDIO, SS_ENC_VIDEO};
use meta_deck_proto::{AudioConfig as ProtoAudioConfig, VideoConfig as ProtoVideoConfig};
use meta_deck_proto::{
    AudioPacketizer, ControlCodec, ControlConfig, InputConfig, InputEvent, InputStore,
    StreamTouchPort, VideoPacketizer,
};
use tracing::{debug, info};

use crate::av_session;
use crate::broadcast::{Broadcast, BroadcastContext, BroadcastCore};
use crate::config::StreamPorts;
use crate::control::PeerHandle;
use crate::error::StreamError;
use crate::input::{InputCommand, InputPipeline, InputStart};
use crate::params::SessionParams;
use crate::source::{AudioSource, HdrInfo, VideoSource};
use crate::sync::{Event, ShutdownSignal, lock};

pub const SESSION_JOIN_WATCHDOG: Duration = Duration::from_secs(10);
const WHILE_STARTING_POLL: Duration = Duration::from_millis(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SessionState {
    Stopped = 0,
    Stopping = 1,
    Starting = 2,
    Running = 3,
}

impl SessionState {
    fn from_raw(raw: u8) -> Self {
        match raw {
            1 => SessionState::Stopping,
            2 => SessionState::Starting,
            3 => SessionState::Running,
            _ => SessionState::Stopped,
        }
    }
}

pub struct SessionIo {
    pub video: Box<dyn VideoSource>,
    pub audio: Box<dyn AudioSource>,
    pub input: InputStore,
    pub input_config: InputConfig,
    pub input_events: Option<Box<dyn FnMut(InputEvent) + Send>>,
}

pub(crate) struct VideoState {
    pub ping_payload: Vec<u8>,
    pub peer: Mutex<SocketAddr>,
    pub packetizer: Mutex<Option<VideoPacketizer>>,
    pub idr_events: Event<()>,
    pub invalidate_ref_frames_events: Event<(i64, i64)>,
    pub qos: Mutex<Option<Box<dyn Any + Send>>>,
}

pub(crate) struct AudioState {
    pub ping_payload: Vec<u8>,
    pub peer: Mutex<SocketAddr>,
    pub packetizer: Mutex<AudioPacketizer>,
    pub qos: Mutex<Option<Box<dyn Any + Send>>>,
}

pub(crate) struct ControlState {
    pub codec: Mutex<ControlCodec>,
    pub connect_data: u32,
    pub peer: Mutex<Option<PeerHandle>>,
    pub feedback_queue: Mutex<Receiver<Feedback>>,
    pub hdr_queue: Event<HdrInfo>,
}

pub(crate) struct SessionShared {
    pub params: SessionParams,
    pub input_session_id: String,
    pub input_store: InputStore,
    pub state: AtomicU8,
    pub shutdown: ShutdownSignal,
    pub control_end: ShutdownSignal,
    pub ping_timeout_at: Mutex<Instant>,
    pub client_address: OnceLock<IpAddr>,
    pub video: VideoState,
    pub audio: AudioState,
    pub control: ControlState,
    pub touch_port: Event<StreamTouchPort>,
    pub input_sender: Mutex<Option<Sender<InputCommand>>>,
    pub core: OnceLock<Arc<BroadcastCore>>,
}

impl SessionShared {
    pub fn state(&self) -> SessionState {
        SessionState::from_raw(self.state.load(Ordering::Acquire))
    }

    pub fn core(&self) -> &Arc<BroadcastCore> {
        self.core
            .get()
            .expect("the broadcast core is set before any session thread runs")
    }

    pub fn while_starting_do_nothing(&self) {
        while self.state() == SessionState::Starting {
            thread::sleep(WHILE_STARTING_POLL);
        }
    }

    pub fn stop(&self) {
        self.while_starting_do_nothing();
        let stopped = self.state.compare_exchange(
            SessionState::Running as u8,
            SessionState::Stopping as u8,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        if stopped.is_err() {
            return;
        }
        self.shutdown.raise();
    }

    pub fn passthrough_input(&self, payload: Vec<u8>) {
        if let Some(sender) = lock(&self.input_sender).as_ref() {
            let _ = sender.send(InputCommand::Packet(payload));
        }
    }

    pub fn client_label(&self) -> String {
        match lock(&self.control.peer).as_ref() {
            Some(peer) => peer.address.to_string(),
            None => self
                .client_address
                .get()
                .map_or_else(String::new, ToString::to_string),
        }
    }
}

struct SessionRuntime {
    io: Option<SessionIo>,
    feedback_sender: Option<Sender<Feedback>>,
    broadcast: Option<Arc<BroadcastContext>>,
    video_thread: Option<JoinHandle<()>>,
    audio_thread: Option<JoinHandle<()>>,
    input: Option<InputPipeline>,
    started: bool,
}

pub struct Session {
    shared: Arc<SessionShared>,
    runtime: Mutex<SessionRuntime>,
}

impl Session {
    pub fn alloc(params: SessionParams, io: SessionIo) -> Session {
        let launch = &params.launch;
        let config = &params.config;

        let audio_packetizer = AudioPacketizer::new(&ProtoAudioConfig {
            key: launch.gcm_key,
            session_iv: launch.iv,
            encrypt: config.encryption_flags_enabled & SS_ENC_AUDIO != 0,
            packet_duration: config.audio.packet_duration,
        });
        if config.encryption_flags_enabled & SS_ENC_VIDEO != 0 {
            info!("Video encryption enabled");
        }
        let codec = ControlCodec::new(&ControlConfig {
            protocol_type: config.control_protocol_type,
            encryption_flags: config.encryption_flags_enabled,
            key: launch.gcm_key,
            legacy_input_iv: launch.iv,
        });

        let (feedback_sender, feedback_receiver) = mpsc::channel();
        let unspecified: SocketAddr = SocketAddr::from(([0, 0, 0, 0], 0));

        let shared = Arc::new(SessionShared {
            input_session_id: params.input_session_id().to_owned(),
            input_store: io.input.clone(),
            state: AtomicU8::new(SessionState::Stopped as u8),
            shutdown: ShutdownSignal::new(),
            control_end: ShutdownSignal::new(),
            ping_timeout_at: Mutex::new(Instant::now()),
            client_address: OnceLock::new(),
            video: VideoState {
                ping_payload: launch.av_ping_payload.as_bytes().to_vec(),
                peer: Mutex::new(unspecified),
                packetizer: Mutex::new(None),
                idr_events: Event::new(),
                invalidate_ref_frames_events: Event::new(),
                qos: Mutex::new(None),
            },
            audio: AudioState {
                ping_payload: launch.av_ping_payload.as_bytes().to_vec(),
                peer: Mutex::new(unspecified),
                packetizer: Mutex::new(audio_packetizer),
                qos: Mutex::new(None),
            },
            control: ControlState {
                codec: Mutex::new(codec),
                connect_data: launch.control_connect_data,
                peer: Mutex::new(None),
                feedback_queue: Mutex::new(feedback_receiver),
                hdr_queue: Event::new(),
            },
            touch_port: Event::new(),
            input_sender: Mutex::new(None),
            core: OnceLock::new(),
            params,
        });

        Session {
            shared,
            runtime: Mutex::new(SessionRuntime {
                io: Some(io),
                feedback_sender: Some(feedback_sender),
                broadcast: None,
                video_thread: None,
                audio_thread: None,
                input: None,
                started: false,
            }),
        }
    }

    pub fn start(&self, broadcast: &Broadcast, addr_string: &str) -> Result<(), StreamError> {
        let mut runtime = lock(&self.runtime);
        if runtime.started {
            return Err(StreamError::AlreadyStarted);
        }
        let client_ip: IpAddr = addr_string
            .parse()
            .map_err(|_| StreamError::InvalidAddress(addr_string.to_owned()))?;
        let io = runtime.io.take().ok_or(StreamError::AlreadyStarted)?;
        let feedback_sender = runtime
            .feedback_sender
            .take()
            .ok_or(StreamError::AlreadyStarted)?;
        let SessionIo {
            video,
            audio,
            input,
            input_config,
            input_events,
        } = io;
        let shared = &self.shared;

        let input = InputPipeline::start(InputStart {
            store: input,
            session_id: shared.input_session_id.clone(),
            config: input_config,
            feedback: feedback_sender,
            touch_port: shared.touch_port.clone(),
            on_event: input_events,
        })?;
        *lock(&shared.input_sender) = Some(input.command_sender());

        let context = broadcast.acquire()?;
        let core = Arc::clone(context.core());

        let video_packetizer = VideoPacketizer::new(&ProtoVideoConfig {
            packet_size: shared.params.config.packet_size,
            fec_percentage: core.config.fec_percentage,
            min_required_fec_packets: shared.params.config.min_required_fec_packets,
            encryption_key: (shared.params.config.encryption_flags_enabled & SS_ENC_VIDEO != 0)
                .then_some(shared.params.launch.gcm_key),
        })?;
        *lock(&shared.video.packetizer) = Some(video_packetizer);

        let _ = shared.core.set(Arc::clone(&core));
        let _ = shared.client_address.set(client_ip);
        debug!("Expecting incoming session connections from {addr_string}");

        lock(&core.sessions).push(Arc::clone(shared));

        *lock(&shared.video.peer) = SocketAddr::new(client_ip, 0);
        *lock(&shared.audio.peer) = SocketAddr::new(client_ip, 0);
        *lock(&shared.ping_timeout_at) = Instant::now() + core.config.ping_timeout;

        let audio_session = Arc::clone(shared);
        let audio_thread = thread::Builder::new()
            .name(String::from("session::audio"))
            .spawn(move || av_session::audio_thread(&audio_session, audio));
        let video_session = Arc::clone(shared);
        let video_thread = thread::Builder::new()
            .name(String::from("session::video"))
            .spawn(move || av_session::video_thread(&video_session, video));

        match (audio_thread, video_thread) {
            (Ok(audio_handle), Ok(video_handle)) => {
                runtime.audio_thread = Some(audio_handle);
                runtime.video_thread = Some(video_handle);
            }
            (audio_result, video_result) => {
                shared
                    .state
                    .store(SessionState::Running as u8, Ordering::Release);
                shared.stop();
                if let Ok(handle) = audio_result {
                    let _ = handle.join();
                }
                if let Ok(handle) = video_result {
                    let _ = handle.join();
                }
                lock(&core.sessions).retain(|session| !Arc::ptr_eq(session, shared));
                return Err(StreamError::Thread(std::io::Error::other(
                    "spawning the session audio/video threads failed",
                )));
            }
        }

        runtime.input = Some(input);
        runtime.broadcast = Some(context);
        runtime.started = true;

        shared
            .state
            .store(SessionState::Running as u8, Ordering::Release);

        if core.running_sessions.fetch_add(1, Ordering::AcqRel) == 0 {
            core.host.streaming_will_start();
        }
        Ok(())
    }

    pub fn state(&self) -> SessionState {
        self.shared.state()
    }

    pub fn stop(&self) {
        self.shared.stop();
    }

    pub fn client_cert(&self) -> &str {
        &self.shared.params.launch.client_cert
    }

    pub fn stream_ports(&self) -> Option<StreamPorts> {
        lock(&self.runtime)
            .broadcast
            .as_ref()
            .map(|context| context.ports())
    }

    pub fn launch_session_id(&self) -> u32 {
        self.shared.params.launch.id
    }

    pub fn input_session_id(&self) -> &str {
        &self.shared.input_session_id
    }

    pub fn join(&self) {
        let (video_thread, audio_thread, input, broadcast, started) = {
            let mut runtime = lock(&self.runtime);
            (
                runtime.video_thread.take(),
                runtime.audio_thread.take(),
                runtime.input.take(),
                runtime.broadcast.take(),
                std::mem::replace(&mut runtime.started, false),
            )
        };
        if !started {
            return;
        }
        let core = Arc::clone(self.shared.core());

        let watchdog_cancel = ShutdownSignal::new();
        let watchdog = {
            let cancel = watchdog_cancel.clone();
            let host = Arc::clone(&core.host);
            thread::Builder::new()
                .name(String::from("session::watchdog"))
                .spawn(move || {
                    if !cancel.wait_timeout(SESSION_JOIN_WATCHDOG) {
                        host.session_hang_detected();
                    }
                })
                .ok()
        };

        debug!("Waiting for video to end...");
        if let Some(handle) = video_thread {
            let _ = handle.join();
        }
        debug!("Waiting for audio to end...");
        if let Some(handle) = audio_thread {
            let _ = handle.join();
        }
        debug!("Waiting for control to end...");
        self.shared.control_end.wait();

        debug!("Resetting Input...");
        if let Some(mut input) = input {
            input.reset();
            input.stop();
        }
        *lock(&self.shared.input_sender) = None;

        if core.running_sessions.fetch_sub(1, Ordering::AcqRel) == 1 {
            let app_running = core.host.app_running();
            if !app_running {
                self.shared.input_store.terminate_gamepads();
            }
            core.host.streaming_will_stop(app_running);
        }

        watchdog_cancel.raise();
        if let Some(handle) = watchdog {
            let _ = handle.join();
        }
        drop(broadcast);
        debug!("Session ended");
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let started = lock(&self.runtime).started;
        if started {
            self.shared.stop();
            self.join();
        }
    }
}
