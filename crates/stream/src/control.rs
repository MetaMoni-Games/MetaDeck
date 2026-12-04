use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use meta_deck_proto::control::TERMINATION_GRACEFUL;
use meta_deck_proto::ping::ML_FF_SESSION_ID_V1;
use meta_deck_proto::{ClientMessage, ControlError, HostMessage};
use tokio::runtime::{Builder, Runtime};
use tokio_enet::{Event as EnetEvent, Host, HostConfig, Packet, PacketMode, PeerId, PeerState};
use tracing::{debug, error, info, trace, warn};

use crate::broadcast::BroadcastCore;
use crate::error::StreamError;
use crate::host::ThreadPriority;
use crate::recv::normalize_address;
use crate::session::{SessionShared, SessionState};
use crate::source::HdrInfo;
use crate::sync::lock;

const ENET_PEER_COUNT: usize = 128;
const ENET_MAXIMUM_CHANNEL_COUNT: usize = 255;
const ENET_SERVICE_ERROR_BACKOFF: Duration = Duration::from_millis(10);
const CONTROL_CHANNEL: u8 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PeerHandle {
    pub id: PeerId,
    pub address: SocketAddr,
}

pub(crate) fn create_host(bind: SocketAddr) -> Result<(Runtime, Host), StreamError> {
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(StreamError::Runtime)?;
    let host = {
        let _guard = runtime.enter();
        Host::new(HostConfig {
            address: Some(bind),
            peer_count: ENET_PEER_COUNT,
            channel_limit: ENET_MAXIMUM_CHANNEL_COUNT,
            ..HostConfig::default()
        })
        .map_err(|error| StreamError::Enet(error.to_string()))?
    };
    Ok((runtime, host))
}

pub(crate) fn control_broadcast_thread(core: &Arc<BroadcastCore>, runtime: Runtime, host: Host) {
    core.host.adjust_thread_priority(ThreadPriority::Critical);
    let mut server = ControlServer {
        host,
        core: Arc::clone(core),
        peer_to_session: HashMap::new(),
    };
    runtime.block_on(server.run());
}

struct ControlServer {
    host: Host,
    core: Arc<BroadcastCore>,
    peer_to_session: HashMap<PeerId, Arc<SessionShared>>,
}

impl ControlServer {
    async fn run(&mut self) {
        let core = Arc::clone(&self.core);
        while !core.host_shutdown.is_raised() && !core.shutdown.is_raised() {
            let has_session_awaiting_peer = self.process_sessions();

            if !core.host.app_running() && !has_session_awaiting_peer {
                info!("Process terminated");
                break;
            }

            self.iterate(core.config.control_service_interval).await;
        }

        self.terminate_sessions().await;
    }

    fn process_sessions(&mut self) -> bool {
        let core = Arc::clone(&self.core);
        let mut has_session_awaiting_peer = false;
        let mut sessions = lock(&core.sessions);
        let now = Instant::now();

        let mut index = 0;
        while index < sessions.len() {
            if core.host_shutdown.is_raised() || core.shutdown.is_raised() {
                break;
            }

            let session = Arc::clone(&sessions[index]);

            if now > *lock(&session.ping_timeout_at) {
                info!("{}: Ping Timeout", session.client_label());
                session.stop();
            }

            if session.state() == SessionState::Stopping {
                sessions.remove(index);
                let peer = lock(&session.control.peer).take();
                if let Some(peer) = peer {
                    self.peer_to_session.remove(&peer.id);
                    self.disconnect_now(peer.id);
                }
                session.control_end.raise();
                continue;
            }

            let peer = *lock(&session.control.peer);
            if peer.is_none() {
                has_session_awaiting_peer = true;
            } else {
                self.drain_feedback(&session);
                self.drain_hdr(&session);
            }

            index += 1;
        }
        has_session_awaiting_peer
    }

    fn disconnect_now(&mut self, peer_id: PeerId) {
        let Some(peer) = self.host.peer_mut(peer_id) else {
            return;
        };
        if peer.state() != PeerState::Disconnected {
            peer.disconnect(0);
        }
    }

    fn drain_feedback(&mut self, session: &Arc<SessionShared>) {
        loop {
            let feedback = lock(&session.control.feedback_queue).try_recv();
            let Ok(feedback) = feedback else {
                break;
            };
            self.send_feedback_msg(session, HostMessage::from(feedback));
        }
    }

    fn drain_hdr(&mut self, session: &Arc<SessionShared>) {
        while lock(&session.control.peer).is_some() {
            let Some(hdr_info) = session.control.hdr_queue.take() else {
                break;
            };
            self.send_hdr_mode(session, hdr_info);
        }
    }

    fn send_feedback_msg(&mut self, session: &SessionShared, message: HostMessage) {
        let Some(peer) = *lock(&session.control.peer) else {
            warn!("Couldn't send gamepad feedback data, still waiting for PING from Moonlight");
            return;
        };

        trace!("Control feedback message: {message:?}");
        if !self.send_encoded(session, peer, &message) {
            warn!(
                "Couldn't send gamepad feedback to [{}:{}]",
                peer.address.ip(),
                peer.address.port()
            );
        }
    }

    fn send_hdr_mode(&mut self, session: &SessionShared, hdr_info: HdrInfo) {
        let Some(peer) = *lock(&session.control.peer) else {
            warn!("Couldn't send HDR mode, still waiting for PING from Moonlight");
            return;
        };

        let message = HostMessage::HdrMode {
            enabled: hdr_info.enabled,
            metadata: hdr_info.metadata,
        };
        if !self.send_encoded(session, peer, &message) {
            warn!(
                "Couldn't send HDR mode to [{}:{}]",
                peer.address.ip(),
                peer.address.port()
            );
            return;
        }
        debug!("Sent HDR mode: {}", hdr_info.enabled);
    }

    fn send_encoded(
        &mut self,
        session: &SessionShared,
        peer: PeerHandle,
        message: &HostMessage,
    ) -> bool {
        let encoded = lock(&session.control.codec).encode(message);
        let payload = match encoded {
            Ok(payload) => payload,
            Err(error) => {
                error!("Couldn't encrypt control data: {error}");
                return false;
            }
        };
        self.send(peer.id, &payload)
    }

    fn send(&mut self, peer_id: PeerId, payload: &[u8]) -> bool {
        let Some(peer) = self.host.peer_mut(peer_id) else {
            return false;
        };
        peer.send(
            CONTROL_CHANNEL,
            Packet::new(payload, PacketMode::ReliableSequenced),
        )
        .is_ok()
    }

    fn get_session(&mut self, peer_id: PeerId, connect_data: u32) -> Option<Arc<SessionShared>> {
        if let Some(session) = self.peer_to_session.get(&peer_id) {
            return Some(Arc::clone(session));
        }

        let address = self.host.peer(peer_id)?.address();
        let peer_ip = normalize_address(address.ip());
        let sessions = lock(&self.core.sessions);
        for session in sessions.iter() {
            if lock(&session.control.peer).is_some() {
                continue;
            }

            if session.params.config.ml_feature_flags & ML_FF_SESSION_ID_V1 != 0 {
                if session.control.connect_data != connect_data {
                    continue;
                }
                debug!("Initialized new control stream session by connect data match [v2]");
            } else {
                let expected = session
                    .client_address
                    .get()
                    .map(|ip| normalize_address(*ip));
                if expected != Some(peer_ip) {
                    continue;
                }
                debug!("Initialized new control stream session by IP address match [v1]");
            }

            self.core
                .host
                .launch_session_clear(session.params.launch.id);

            *lock(&session.control.peer) = Some(PeerHandle {
                id: peer_id,
                address,
            });

            debug!("Control peer address [{}:{}]", address.ip(), address.port());

            self.peer_to_session.insert(peer_id, Arc::clone(session));
            return Some(Arc::clone(session));
        }
        None
    }

    async fn iterate(&mut self, timeout: Duration) {
        let event = match self.host.service(timeout).await {
            Ok(Some(event)) => event,
            Ok(None) => return,
            Err(error) => {
                error!("ENet host service failed: {error}");
                tokio::time::sleep(ENET_SERVICE_ERROR_BACKOFF).await;
                return;
            }
        };

        let (peer_id, connect_data) = match &event {
            EnetEvent::Connect { peer_id, data } => (*peer_id, *data),
            EnetEvent::Disconnect { peer_id, data } => (*peer_id, *data),
            EnetEvent::Receive { peer_id, .. } => (*peer_id, 0),
        };

        let Some(session) = self.get_session(peer_id, connect_data) else {
            let address = self
                .host
                .peer(peer_id)
                .map_or_else(String::new, |peer| peer.address().ip().to_string());
            warn!("Rejected connection from [{address}]: it's not properly set up");
            self.disconnect_now(peer_id);
            return;
        };

        *lock(&session.ping_timeout_at) = Instant::now() + self.core.config.ping_timeout;

        match event {
            EnetEvent::Receive { packet, .. } => self.handle_packet(&session, packet.data()),
            EnetEvent::Connect { .. } => info!("CLIENT CONNECTED"),
            EnetEvent::Disconnect { .. } => {
                info!("CLIENT DISCONNECTED");
                if session.state() == SessionState::Running {
                    session.stop();
                }
            }
        }
    }

    fn handle_packet(&mut self, session: &Arc<SessionShared>, data: &[u8]) {
        if data.len() < std::mem::size_of::<u16>() {
            return;
        }

        let decoded = lock(&session.control.codec).decode(data);
        match decoded {
            Ok(message) => dispatch_message(session, message),
            Err(ControlError::Crypto(_) | ControlError::NestedEncryption) => session.stop(),
            Err(ControlError::UnencryptedOnEncryptedStream(_)) => {}
            Err(ControlError::RuntEncryptedPacket(_)) => warn!("Control: Runt packet"),
            Err(error) => warn!("Dropping malformed control packet: {error}"),
        }
    }

    async fn terminate_sessions(&mut self) {
        let sessions: Vec<Arc<SessionShared>> = lock(&self.core.sessions).clone();
        let message = HostMessage::Termination {
            reason: TERMINATION_GRACEFUL,
        };

        for session in &sessions {
            let peer = *lock(&session.control.peer);
            if let Some(peer) = peer
                && !self.send_encoded(session, peer, &message)
            {
                warn!(
                    "Couldn't send termination code to [{}:{}]",
                    peer.address.ip(),
                    peer.address.port()
                );
            }
            session.shutdown.raise();
            session.control_end.raise();
        }

        if let Err(error) = self.host.flush().await {
            warn!("Couldn't flush the ENet control host: {error}");
        }
    }
}

fn dispatch_message(session: &Arc<SessionShared>, message: ClientMessage) {
    match message {
        ClientMessage::PeriodicPing => {}
        ClientMessage::StartA => debug!("type [IDX_START_A]"),
        ClientMessage::StartB => debug!("type [IDX_START_B]"),
        ClientMessage::LossStats(stats) => {
            debug!(
                "type [IDX_LOSS_STATS]\n---begin stats---\nloss count since last report [{}]\ntime in milli since last report [{}]\nlast good frame [{}]\n---end stats---",
                stats.count, stats.interval_ms, stats.last_good_frame
            );
        }
        ClientMessage::RequestIdrFrame => {
            debug!("type [IDX_REQUEST_IDR_FRAME]");
            session.video.idr_events.raise(());
        }
        ClientMessage::InvalidateRefFrames {
            first_frame,
            last_frame,
        } => {
            debug!(
                "type [IDX_INVALIDATE_REF_FRAMES]\nfirstFrame [{first_frame}]\nlastFrame [{last_frame}]"
            );
            session
                .video
                .invalidate_ref_frames_events
                .raise((first_frame, last_frame));
        }
        ClientMessage::InputData(plaintext) => {
            debug!("type [IDX_INPUT_DATA]");
            session.passthrough_input(plaintext);
        }
        ClientMessage::Unknown {
            packet_type,
            payload,
        } => {
            debug!(
                "type [Unknown] {{ {packet_type:#06x} }}\n---data---\n{payload:02x?}\n---end data---"
            );
        }
    }
}
