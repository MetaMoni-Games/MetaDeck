use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use thiserror::Error;
use tokio::task::JoinHandle;

use crate::clients::AuthorizedClient;
use crate::crypto::{self, GcmCipher};
use crate::hex;
use crate::host::{SessionState, StreamSession};
use crate::query::{MissingArgument, QueryArgs};

pub const RTSP_URL_SCHEME: &str = "rtsp://";
pub const RTSP_ENCRYPTED_URL_SCHEME: &str = "rtspenc://";

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LaunchParseError {
    #[error(transparent)]
    Missing(#[from] MissingArgument),
    #[error("rikey must be 16 bytes for encrypted rtsp, got {0}")]
    InvalidRiKey(usize),
}

#[derive(Debug)]
#[non_exhaustive]
pub struct LaunchSession {
    pub id: u32,
    pub gcm_key: Vec<u8>,
    pub iv: [u8; 16],
    pub av_ping_payload: String,
    pub control_connect_data: u32,
    pub host_audio: bool,
    pub unique_id: String,
    pub width: i32,
    pub height: i32,
    pub fps: i32,
    pub gcmap: i32,
    pub appid: i32,
    pub surround_info: i32,
    pub surround_params: String,
    pub continuous_audio: bool,
    pub enable_hdr: bool,
    pub enable_sops: bool,
    pub client_name: String,
    pub rtsp_cipher: Option<GcmCipher>,
    pub rtsp_url_scheme: &'static str,
    pub rtsp_iv_counter: AtomicU32,
    pub client_cert: String,
}

impl LaunchSession {
    pub fn from_query(
        id: u32,
        host_audio: bool,
        args: &QueryArgs,
        client: &AuthorizedClient,
    ) -> Result<Self, LaunchParseError> {
        let gcm_key: Vec<u8> = hex::decode_lenient(args.require("rikey")?);

        let mode: &str = args.get_or("mode", "0x0x0");
        let mut segments: Vec<&str> = if mode.is_empty() {
            Vec::new()
        } else {
            mode.split('x').collect()
        };
        if mode.ends_with('x') {
            segments.pop();
        }
        let mut width: i32 = 0;
        let mut height: i32 = 0;
        let mut fps: i32 = 0;
        for (index, segment) in segments.iter().enumerate() {
            match index {
                0 => width = hex::atoi(segment),
                1 => height = hex::atoi(segment),
                2 => fps = hex::atoi(segment),
                _ => {}
            }
        }

        let unique_id: String = args.get_or("uniqueid", "unknown").to_string();
        let appid: i32 = hex::from_view(args.get_or("appid", "unknown")) as i32;
        let enable_sops: bool = hex::from_view(args.get_or("sops", "0")) != 0;
        let surround_info: i32 = hex::from_view(args.get_or("surroundAudioInfo", "196610")) as i32;
        let surround_params: String = args.get_or("surroundParams", "").to_string();
        let continuous_audio: bool = hex::from_view(args.get_or("continuousAudio", "0")) != 0;
        let gcmap: i32 = hex::from_view(args.get_or("gcmap", "0")) as i32;
        let enable_hdr: bool = hex::from_view(args.get_or("hdrMode", "0")) != 0;

        let corever: i64 = hex::from_view(args.get_or("corever", "0"));
        let mut rtsp_cipher: Option<GcmCipher> = None;
        if corever >= 1 {
            let cipher: GcmCipher =
                GcmCipher::new(&gcm_key).ok_or(LaunchParseError::InvalidRiKey(gcm_key.len()))?;
            rtsp_cipher = Some(cipher);
        }
        let rtsp_url_scheme: &'static str = if rtsp_cipher.is_some() {
            RTSP_ENCRYPTED_URL_SCHEME
        } else {
            RTSP_URL_SCHEME
        };

        let ping_payload: Vec<u8> = crypto::rand_bytes(8);
        let av_ping_payload: String = hex::encode_upper_reversed(&ping_payload);
        let connect_bytes: Vec<u8> = crypto::rand_bytes(4);
        let control_connect_data: u32 = u32::from_ne_bytes([
            connect_bytes[0],
            connect_bytes[1],
            connect_bytes[2],
            connect_bytes[3],
        ]);

        let rikey_id: i32 = hex::from_view(args.require("rikeyid")?) as i32;
        let mut iv: [u8; 16] = [0; 16];
        iv[..4].copy_from_slice(&(rikey_id as u32).to_be_bytes());

        Ok(Self {
            id,
            gcm_key,
            iv,
            av_ping_payload,
            control_connect_data,
            host_audio,
            unique_id,
            width,
            height,
            fps,
            gcmap,
            appid,
            surround_info,
            surround_params,
            continuous_audio,
            enable_hdr,
            enable_sops,
            client_name: client.name.clone(),
            rtsp_cipher,
            rtsp_url_scheme,
            rtsp_iv_counter: AtomicU32::new(0),
            client_cert: client.cert_pem.clone(),
        })
    }

    pub fn next_rtsp_iv_counter(&self) -> u32 {
        self.rtsp_iv_counter
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1)
    }
}

struct SlotState {
    pending: Option<Arc<LaunchSession>>,
    generation: u64,
    timer: Option<JoinHandle<()>>,
}

#[derive(Clone)]
pub struct LaunchSlot {
    state: Arc<Mutex<SlotState>>,
    ping_timeout: Duration,
}

impl LaunchSlot {
    pub fn new(ping_timeout: Duration) -> Self {
        Self {
            state: Arc::new(Mutex::new(SlotState {
                pending: None,
                generation: 0,
                timer: None,
            })),
            ping_timeout,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SlotState> {
        self.state
            .lock()
            .expect("launch slot mutex is never poisoned")
    }

    pub fn view(&self) -> Option<Arc<LaunchSession>> {
        self.lock().pending.clone()
    }

    pub fn raise(&self, session: Arc<LaunchSession>) {
        let mut guard = self.lock();
        if guard.pending.is_some() {
            return;
        }
        guard.pending = Some(session);
        guard.generation += 1;
        let generation: u64 = guard.generation;
        let state: Arc<Mutex<SlotState>> = Arc::clone(&self.state);
        let timeout: Duration = self.ping_timeout;
        guard.timer = Some(tokio::spawn(async move {
            tokio::time::sleep(timeout).await;
            let mut guard = state.lock().expect("launch slot mutex is never poisoned");
            if guard.generation != generation {
                return;
            }
            if let Some(discarded) = guard.pending.take() {
                tracing::debug!("Event timeout: {}", discarded.unique_id);
            }
            guard.timer = None;
        }));
    }

    pub fn clear(&self, launch_session_id: u32) {
        let mut guard = self.lock();
        let Some(pending) = &guard.pending else {
            return;
        };
        if pending.id != launch_session_id {
            tracing::error!(
                "Attempted to clear unexpected session: {launch_session_id} vs {}",
                pending.id
            );
            return;
        }
        if let Some(timer) = guard.timer.take() {
            timer.abort();
        }
        guard.pending = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClearScope {
    All,
    StoppingOnly,
}

#[derive(Default)]
pub struct SessionRegistry {
    sessions: Mutex<Vec<Arc<dyn StreamSession>>>,
}

impl SessionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Arc<dyn StreamSession>>> {
        self.sessions
            .lock()
            .expect("session registry mutex is never poisoned")
    }

    pub fn insert(&self, session: Arc<dyn StreamSession>) {
        let mut guard = self.lock();
        guard.push(session);
        tracing::info!(
            "New streaming session started [active sessions: {}]",
            guard.len()
        );
    }

    pub fn remove(&self, session: &Arc<dyn StreamSession>) {
        self.lock()
            .retain(|existing| !Arc::ptr_eq(existing, session));
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    pub async fn clear(&self, scope: ClearScope) {
        let mut removed: Vec<Arc<dyn StreamSession>> = Vec::new();
        {
            let mut guard = self.lock();
            let mut kept: Vec<Arc<dyn StreamSession>> = Vec::with_capacity(guard.len());
            for session in guard.drain(..) {
                if scope == ClearScope::All || session.state() == SessionState::Stopping {
                    removed.push(session);
                } else {
                    kept.push(session);
                }
            }
            *guard = kept;
        }
        for session in removed {
            session.stop().await;
        }
    }

    pub async fn clear_by_cert(&self, cert: &str) {
        let mut removed: Vec<Arc<dyn StreamSession>> = Vec::new();
        {
            let mut guard = self.lock();
            let mut kept: Vec<Arc<dyn StreamSession>> = Vec::with_capacity(guard.len());
            for session in guard.drain(..) {
                if session.client_cert() == cert {
                    removed.push(session);
                } else {
                    kept.push(session);
                }
            }
            *guard = kept;
        }
        for session in removed {
            session.stop().await;
        }
    }

    pub async fn count(&self) -> usize {
        self.clear(ClearScope::StoppingOnly).await;
        self.len()
    }

    pub async fn count_by_cert(&self, cert: &str) -> usize {
        self.clear(ClearScope::StoppingOnly).await;
        self.lock()
            .iter()
            .filter(|session| session.client_cert() == cert)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::host::HostFuture;

    fn client() -> AuthorizedClient {
        AuthorizedClient {
            name: "Phone".to_string(),
            cert_pem: "PEM".to_string(),
        }
    }

    const RIKEY: &str = "00112233445566778899AABBCCDDEEFF";

    #[test]
    fn parses_every_launch_parameter() {
        let query: String = format!(
            "uniqueid=0123456789ABCDEF&appid=881448767&mode=2560x1440x120&sops=1&rikey={RIKEY}\
             &rikeyid=-1234&localAudioPlayMode=1&surroundAudioInfo=393230\
             &surroundParams=61420&continuousAudio=1&gcmap=15&hdrMode=1&corever=1"
        );
        let args: QueryArgs = QueryArgs::parse(&query);
        let session: LaunchSession =
            LaunchSession::from_query(7, true, &args, &client()).expect("parses");
        assert_eq!(session.id, 7);
        assert_eq!(session.gcm_key, hex::decode_lenient(RIKEY));
        assert_eq!(session.unique_id, "0123456789ABCDEF");
        assert_eq!(session.appid, 881448767);
        assert_eq!(
            (session.width, session.height, session.fps),
            (2560, 1440, 120)
        );
        assert!(session.enable_sops);
        assert!(session.host_audio);
        assert_eq!(session.surround_info, 393230);
        assert_eq!(session.surround_params, "61420");
        assert!(session.continuous_audio);
        assert_eq!(session.gcmap, 15);
        assert!(session.enable_hdr);
        assert!(session.rtsp_cipher.is_some());
        assert_eq!(session.rtsp_url_scheme, "rtspenc://");
        assert_eq!(&session.iv[..4], &(-1234_i32 as u32).to_be_bytes());
        assert_eq!(&session.iv[4..], &[0; 12]);
        assert_eq!(session.client_name, "Phone");
        assert_eq!(session.client_cert, "PEM");
        assert_eq!(session.av_ping_payload.len(), 16);
        assert!(
            session
                .av_ping_payload
                .chars()
                .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
        );
    }

    #[test]
    fn applies_sunshine_defaults_for_omitted_parameters() {
        let query: String = format!("rikey={RIKEY}&rikeyid=3&localAudioPlayMode=0&appid=1");
        let args: QueryArgs = QueryArgs::parse(&query);
        let session: LaunchSession =
            LaunchSession::from_query(1, false, &args, &client()).expect("parses");
        assert_eq!((session.width, session.height, session.fps), (0, 0, 0));
        assert_eq!(session.unique_id, "unknown");
        assert!(!session.enable_sops);
        assert_eq!(session.surround_info, 196610);
        assert_eq!(session.surround_params, "");
        assert!(!session.continuous_audio);
        assert_eq!(session.gcmap, 0);
        assert!(!session.enable_hdr);
        assert!(session.rtsp_cipher.is_none());
        assert_eq!(session.rtsp_url_scheme, "rtsp://");
        assert_eq!(&session.iv[..4], &[0, 0, 0, 3]);
    }

    #[test]
    fn mode_segments_follow_getline_semantics() {
        let cases: [(&str, (i32, i32, i32)); 5] = [
            ("1920x1080x60", (1920, 1080, 60)),
            ("1920x1080", (1920, 1080, 0)),
            ("1920x1080x", (1920, 1080, 0)),
            ("1920xx60", (1920, 0, 60)),
            ("", (0, 0, 0)),
        ];
        for (mode, expected) in cases {
            let query: String = format!("rikey={RIKEY}&rikeyid=1&mode={mode}");
            let args: QueryArgs = QueryArgs::parse(&query);
            let session: LaunchSession =
                LaunchSession::from_query(1, false, &args, &client()).expect("parses");
            assert_eq!(
                (session.width, session.height, session.fps),
                expected,
                "{mode}"
            );
        }
    }

    #[test]
    fn missing_or_unusable_keys_are_reported() {
        let missing_key: QueryArgs = QueryArgs::parse("rikeyid=1");
        assert!(matches!(
            LaunchSession::from_query(1, false, &missing_key, &client()),
            Err(LaunchParseError::Missing(_))
        ));
        let missing_id: QueryArgs = QueryArgs::parse(&format!("rikey={RIKEY}"));
        assert!(matches!(
            LaunchSession::from_query(1, false, &missing_id, &client()),
            Err(LaunchParseError::Missing(_))
        ));
        let short_key: QueryArgs = QueryArgs::parse("rikey=0011&rikeyid=1&corever=1");
        assert_eq!(
            LaunchSession::from_query(1, false, &short_key, &client()).err(),
            Some(LaunchParseError::InvalidRiKey(2))
        );
    }

    #[test]
    fn rtsp_iv_counter_increments_from_one() {
        let query: String = format!("rikey={RIKEY}&rikeyid=1");
        let args: QueryArgs = QueryArgs::parse(&query);
        let session: LaunchSession =
            LaunchSession::from_query(1, false, &args, &client()).expect("parses");
        assert_eq!(session.next_rtsp_iv_counter(), 1);
        assert_eq!(session.next_rtsp_iv_counter(), 2);
    }

    fn launch_session(id: u32) -> Arc<LaunchSession> {
        let query: String = format!("rikey={RIKEY}&rikeyid=1&uniqueid=u{id}");
        let args: QueryArgs = QueryArgs::parse(&query);
        Arc::new(LaunchSession::from_query(id, false, &args, &client()).expect("parses"))
    }

    #[tokio::test]
    async fn slot_keeps_the_first_raised_session_and_clears_by_id() {
        let slot: LaunchSlot = LaunchSlot::new(Duration::from_secs(30));
        assert!(slot.view().is_none());
        slot.raise(launch_session(1));
        slot.raise(launch_session(2));
        assert_eq!(slot.view().expect("pending").id, 1);
        slot.clear(2);
        assert_eq!(slot.view().expect("still pending").id, 1);
        slot.clear(1);
        assert!(slot.view().is_none());
        slot.raise(launch_session(3));
        assert_eq!(slot.view().expect("pending").id, 3);
    }

    #[tokio::test]
    async fn slot_discards_the_session_after_the_ping_timeout() {
        let slot: LaunchSlot = LaunchSlot::new(Duration::from_millis(50));
        slot.raise(launch_session(1));
        assert!(slot.view().is_some());
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(slot.view().is_none());
        slot.raise(launch_session(2));
        assert_eq!(slot.view().expect("new session").id, 2);
    }

    struct FakeSession {
        state: Mutex<SessionState>,
        cert: String,
        stops: Arc<AtomicUsize>,
    }

    impl StreamSession for FakeSession {
        fn state(&self) -> SessionState {
            *self.state.lock().expect("state")
        }

        fn client_cert(&self) -> &str {
            &self.cert
        }

        fn stop(&self) -> HostFuture<'_, ()> {
            self.stops.fetch_add(1, Ordering::SeqCst);
            Box::pin(async {})
        }
    }

    fn fake(state: SessionState, cert: &str, stops: &Arc<AtomicUsize>) -> Arc<dyn StreamSession> {
        Arc::new(FakeSession {
            state: Mutex::new(state),
            cert: cert.to_string(),
            stops: Arc::clone(stops),
        })
    }

    #[tokio::test]
    async fn registry_counts_after_reaping_stopping_sessions() {
        let stops: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
        let registry: SessionRegistry = SessionRegistry::new();
        assert!(registry.is_empty());
        registry.insert(fake(SessionState::Running, "a", &stops));
        registry.insert(fake(SessionState::Stopping, "b", &stops));
        registry.insert(fake(SessionState::Running, "c", &stops));
        assert_eq!(registry.len(), 3);
        assert_eq!(registry.count().await, 2);
        assert_eq!(stops.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn registry_clears_all_or_by_certificate() {
        let stops: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
        let registry: SessionRegistry = SessionRegistry::new();
        let removable: Arc<dyn StreamSession> = fake(SessionState::Running, "a", &stops);
        registry.insert(Arc::clone(&removable));
        registry.insert(fake(SessionState::Running, "a", &stops));
        registry.insert(fake(SessionState::Running, "b", &stops));
        registry.remove(&removable);
        assert_eq!(registry.len(), 2);
        registry.clear_by_cert("a").await;
        assert_eq!(registry.len(), 1);
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        registry.clear(ClearScope::All).await;
        assert!(registry.is_empty());
        assert_eq!(stops.load(Ordering::SeqCst), 2);
    }
}
