use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};

use meta_deck_gamestream::{
    AppEntry, ClipboardFeed, GameStreamHost, HostFuture, LaunchRefusal, LaunchRequest,
    LaunchSession, PendingPairing, ServerInfo, StreamSession, StreamStartError, StreamStartRequest,
    VideoCapabilities, VideoInitFailed,
};
use meta_deck_proto::{InputConfig, InputEvent, InputStore};
use meta_deck_stream::{Broadcast, Session, SessionIo, SessionState};
use meta_deck_video::{EncoderCapabilities, EncoderProber, VideoContext, VideoSettings};
use meta_deck_winio::{SinkSettings, WinInput, WinInputConfig};
use meta_deck_winsys::apps::{BusyState, LaunchInfo, ProcessRunner};
use meta_deck_winsys::clipboard::ClipboardInjector;
use tokio::runtime::{Handle, RuntimeFlavor};
use tokio::sync::mpsc::UnboundedSender;

use crate::audio_bridge::AudioBridge;
use crate::config_map;
use crate::deck_endpoint::Backend;
use crate::deck_live::{self, LiveParts, Turn};
use crate::deck_session::{Encodable, LiveStream};
use crate::deck_wire::{Refusal, StreamConfig};
use crate::net;
use crate::stream_host::lock;
use crate::stream_session::{HostStreamSession, session_params};
use crate::video_bridge::VideoBridge;

pub struct HostParts {
    pub host_name: String,
    pub platform_capabilities: u32,
    pub video_settings: VideoSettings,
    pub input_config: InputConfig,
    pub win_input_config: WinInputConfig,
    pub stream_audio: bool,
    pub audio_sinks: SinkSettings,
    pub process: Arc<Mutex<ProcessRunner>>,
    pub broadcast: Broadcast,
    pub pairing_events: UnboundedSender<PendingPairing>,
    pub clipboard: Option<ClipboardFeed>,
    pub clipboard_injector: Option<ClipboardInjector>,
    pub external_ip: Option<String>,
}

pub struct MetaHost {
    host_name: String,
    external_ip: Option<String>,
    platform_capabilities: u32,
    video: RwLock<VideoCapabilities>,
    encoder: Mutex<Option<EncoderCapabilities>>,
    prober: Mutex<EncoderProber>,
    reprobe_requested: Arc<AtomicBool>,
    video_settings: VideoSettings,
    input_config: InputConfig,
    input_store: InputStore,
    stream_audio: bool,
    audio_sinks: SinkSettings,
    process: Arc<Mutex<ProcessRunner>>,
    process_busy: BusyState,
    broadcast: Broadcast,
    pairing_events: UnboundedSender<PendingPairing>,
    clipboard: Option<ClipboardFeed>,
    clipboard_injector: Option<ClipboardInjector>,
    deck_turn: Arc<Turn>,
    starting: Mutex<()>,
    gamestream_sessions: Mutex<Vec<Weak<Session>>>,
}

fn without_stalling_the_runtime<R>(work: impl FnOnce() -> R) -> R {
    let multi_thread: bool = Handle::try_current()
        .is_ok_and(|handle| handle.runtime_flavor() == RuntimeFlavor::MultiThread);
    if multi_thread {
        tokio::task::block_in_place(work)
    } else {
        work()
    }
}

impl MetaHost {
    pub fn new(parts: HostParts) -> Self {
        let win_input_config = parts.win_input_config;
        let process_busy: BusyState = lock(&parts.process).busy_state();
        Self {
            host_name: parts.host_name,
            external_ip: parts.external_ip,
            platform_capabilities: parts.platform_capabilities,
            video: RwLock::new(VideoCapabilities::default()),
            encoder: Mutex::new(None),
            prober: Mutex::new(EncoderProber::new(parts.video_settings.clone())),
            reprobe_requested: Arc::new(AtomicBool::new(false)),
            video_settings: parts.video_settings,
            input_config: parts.input_config,
            input_store: InputStore::new(Box::new(move || {
                Box::new(WinInput::new(win_input_config))
            })),
            stream_audio: parts.stream_audio,
            audio_sinks: parts.audio_sinks,
            process: parts.process,
            process_busy,
            broadcast: parts.broadcast,
            pairing_events: parts.pairing_events,
            clipboard: parts.clipboard,
            clipboard_injector: parts.clipboard_injector,
            deck_turn: Arc::default(),
            starting: Mutex::new(()),
            gamestream_sessions: Mutex::new(Vec::new()),
        }
    }

    fn gamestream_streaming(&self) -> bool {
        let mut sessions = lock(&self.gamestream_sessions);
        sessions.retain(|session| session.strong_count() > 0);
        sessions.iter().any(|session| {
            session
                .upgrade()
                .is_some_and(|session| session.state() != SessionState::Stopped)
        })
    }

    pub fn probe_encoders(&self) -> bool {
        let mut prober = lock(&self.prober);
        if self.reprobe_requested.swap(false, Ordering::SeqCst) {
            tracing::info!("The last video pipeline failed, probing the encoders again");
            prober.forget();
        }
        match prober.probe() {
            Ok(capabilities) => {
                let capabilities = *capabilities;
                *self.video.write().expect("video capabilities lock") =
                    config_map::video_capabilities(&capabilities);
                *lock(&self.encoder) = Some(capabilities);
                true
            }
            Err(error) => {
                tracing::error!("Video failed to find working encoder: {error}");
                false
            }
        }
    }

    pub fn input_store(&self) -> InputStore {
        self.input_store.clone()
    }

    pub fn terminate_gamepads(&self) {
        self.input_store.terminate_gamepads();
    }

    pub fn terminate_app(&self) {
        let mut process = lock(&self.process);
        if process.running() > 0 {
            process.terminate();
        }
    }

    fn running_app_id(&self) -> i32 {
        if self.process_busy.is_busy() {
            return 0;
        }
        without_stalling_the_runtime(|| lock(&self.process).running())
    }

    fn reprobe_for_launch(&self, no_active_sessions: bool) -> bool {
        if !no_active_sessions {
            return true;
        }
        meta_deck_capture::request_display_awake_once();
        tokio::task::block_in_place(|| self.probe_encoders())
    }
}

fn launch_info(session: &LaunchSession) -> LaunchInfo {
    LaunchInfo {
        client_name: session.client_name.clone(),
        width: session.width,
        height: session.height,
        fps: session.fps,
        enable_hdr: session.enable_hdr,
        gcmap: session.gcmap,
        host_audio: session.host_audio,
        enable_sops: session.enable_sops,
        surround_info: session.surround_info,
        surround_params: session.surround_params.clone(),
    }
}

impl GameStreamHost for MetaHost {
    fn server_info(&self) -> ServerInfo {
        let running_app_id = self.running_app_id();
        ServerInfo {
            hostname: self.host_name.clone(),
            external_ip: self.external_ip.clone(),
            video: self.video.read().expect("video capabilities lock").clone(),
            platform_capabilities: self.platform_capabilities,
            running_app_id,
        }
    }

    fn mac_address(&self, local_address: IpAddr) -> String {
        net::mac_address(local_address)
    }

    fn apps(&self) -> HostFuture<'_, Vec<AppEntry>> {
        Box::pin(async {
            without_stalling_the_runtime(|| {
                lock(&self.process)
                    .apps()
                    .iter()
                    .map(|app| AppEntry {
                        id: app.id.clone(),
                        name: app.name.clone(),
                        image_path: app.image_path.clone(),
                    })
                    .collect()
            })
        })
    }

    fn launch<'a>(
        &'a self,
        request: &'a LaunchRequest,
    ) -> HostFuture<'a, Result<(), LaunchRefusal>> {
        Box::pin(async move {
            if self.deck_turn.taken() || !self.reprobe_for_launch(request.no_active_sessions) {
                return Err(LaunchRefusal::VideoInitFailed);
            }
            let session = &request.session;
            if session.appid > 0 {
                let info = launch_info(session);
                let result = tokio::task::block_in_place(|| {
                    lock(&self.process).execute(session.appid, &info)
                });
                if let Err(error) = result {
                    return Err(LaunchRefusal::AppStartFailed {
                        status_code: error.code(),
                    });
                }
            }
            Ok(())
        })
    }

    fn resume<'a>(
        &'a self,
        request: &'a LaunchRequest,
    ) -> HostFuture<'a, Result<(), VideoInitFailed>> {
        Box::pin(async move {
            if !self.deck_turn.taken() && self.reprobe_for_launch(request.no_active_sessions) {
                Ok(())
            } else {
                Err(VideoInitFailed)
            }
        })
    }

    fn cancel(&self) -> HostFuture<'_, ()> {
        Box::pin(async {
            tokio::task::block_in_place(|| {
                self.terminate_gamepads();
                self.terminate_app();
            });
        })
    }

    fn start_stream(
        &self,
        request: StreamStartRequest,
    ) -> HostFuture<'_, Result<Arc<dyn StreamSession>, StreamStartError>> {
        Box::pin(async move {
            let _starting = lock(&self.starting);
            if self.deck_turn.taken() {
                return Err(StreamStartError(
                    "a MetaDeck screen session is running".to_owned(),
                ));
            }
            let params = session_params(&request)?;
            let capabilities = (*lock(&self.encoder))
                .ok_or_else(|| StreamStartError("no working video encoder".to_owned()))?;
            let video_context = VideoContext::new();
            let event_context = video_context.clone();
            let io = SessionIo {
                video: Box::new(VideoBridge::new(
                    self.video_settings.clone(),
                    capabilities,
                    video_context,
                    Arc::clone(&self.reprobe_requested),
                )),
                audio: Box::new(AudioBridge::new(
                    self.stream_audio,
                    self.audio_sinks.clone(),
                )),
                input: self.input_store.clone(),
                input_config: self.input_config.clone(),
                input_events: Some(Box::new(move |event| match event {
                    InputEvent::ToggleCursor => {
                        let shown = event_context.display_cursor.load(Ordering::SeqCst);
                        event_context.display_cursor.store(!shown, Ordering::SeqCst);
                    }
                    InputEvent::SwitchDisplay(index) => {
                        if let Ok(index) = i32::try_from(index) {
                            event_context.switch_display.raise(index);
                        }
                    }
                })),
            };
            let session = Arc::new(Session::alloc(params, io));
            {
                let mut sessions = lock(&self.gamestream_sessions);
                sessions.retain(|known| known.strong_count() > 0);
                sessions.push(Arc::downgrade(&session));
            }
            let address = request.client_address.to_string();
            tokio::task::block_in_place(|| session.start(&self.broadcast, &address))
                .map_err(|error| StreamStartError(error.to_string()))?;
            let wrapped: Arc<dyn StreamSession> = Arc::new(HostStreamSession::new(session));
            Ok(wrapped)
        })
    }

    fn pairing_requested(&self, pending: &PendingPairing) {
        if self.pairing_events.send(pending.clone()).is_err() {
            tracing::warn!("PIN entry is not running");
        }
    }

    fn clipboard(&self) -> Option<ClipboardFeed> {
        self.clipboard.clone()
    }

    fn inject_clipboard(&self, text: String) -> Option<bool> {
        let injector = self.clipboard_injector?;
        tracing::debug!(
            chars = text.chars().count(),
            "clipboard text from the client"
        );
        Some(injector.inject(text))
    }
}

impl Backend for MetaHost {
    fn encodable(&self) -> Encodable {
        let _starting = lock(&self.starting);
        let unprobed = lock(&self.encoder).is_none();
        if unprobed && !self.deck_turn.taken() && !self.gamestream_streaming() {
            meta_deck_capture::request_display_awake_once();
            without_stalling_the_runtime(|| self.probe_encoders());
        }
        deck_live::encodable(lock(&self.encoder).as_ref())
    }

    fn start(&self, config: &StreamConfig, bitrate_kbps: u32) -> Result<LiveStream, Refusal> {
        without_stalling_the_runtime(|| self.deck_turn.settle());
        let _starting = lock(&self.starting);
        if self.gamestream_streaming() || self.deck_turn.taken() {
            return Err(Refusal::Busy);
        }
        if self.reprobe_requested.load(Ordering::SeqCst) {
            without_stalling_the_runtime(|| self.probe_encoders());
        }
        let capabilities = (*lock(&self.encoder)).ok_or(Refusal::CannotServe)?;
        let parts = LiveParts {
            settings: self.video_settings.clone(),
            capabilities,
            reprobe_requested: Arc::clone(&self.reprobe_requested),
            input_store: self.input_store.clone(),
            input_config: self.input_config.clone(),
            turn: Arc::clone(&self.deck_turn),
        };
        deck_live::start(parts, config, bitrate_kbps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocking_work_runs_outside_a_runtime() {
        assert_eq!(without_stalling_the_runtime(|| 7), 7);
    }

    #[tokio::test]
    async fn blocking_work_runs_on_a_current_thread_runtime() {
        assert_eq!(without_stalling_the_runtime(|| 7), 7);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn blocking_work_runs_on_a_multi_thread_runtime() {
        assert_eq!(without_stalling_the_runtime(|| 7), 7);
    }
}
