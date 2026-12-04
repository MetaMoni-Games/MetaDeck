use std::fmt::Write;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use meta_deck_proto::ping::{self, ML_FF_SESSION_ID_V1, PingMatch};
use tracing::{debug, error};

use crate::broadcast::BroadcastCore;
use crate::host::QosDataType;
use crate::recv::{
    AvSessionId, MessageQueue, PING_MESSAGE_QUEUE_BOUND, SocketKind, normalize_address,
};
use crate::session::SessionShared;
use crate::source::{
    AudioPacketSender, AudioSource, AudioSourceContext, VideoFrameSender, VideoSource,
    VideoSourceContext,
};
use crate::sync::lock;

struct StopOnDrop<'a>(&'a SessionShared);

impl Drop for StopOnDrop<'_> {
    fn drop(&mut self) {
        self.0.stop();
    }
}

struct PingRegistration<'a> {
    core: &'a BroadcastCore,
    kind: SocketKind,
    queue: &'a MessageQueue,
    ids: Vec<AvSessionId>,
}

impl Drop for PingRegistration<'_> {
    fn drop(&mut self) {
        self.queue.stop();
        for id in &self.ids {
            self.core.router.unregister(self.kind, id);
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

pub(crate) fn recv_ping(
    session: &SessionShared,
    core: &BroadcastCore,
    kind: SocketKind,
    expected_payload: &[u8],
    peer: &mut SocketAddr,
    timeout: Duration,
) -> Result<(), ()> {
    let messages = MessageQueue::new(PING_MESSAGE_QUEUE_BOUND);
    let ml_feature_flags = session.params.config.ml_feature_flags;
    let legacy_allowed = ml_feature_flags & ML_FF_SESSION_ID_V1 == 0;

    let mut ids = Vec::with_capacity(2);
    if legacy_allowed {
        ids.push(AvSessionId::Address(normalize_address(peer.ip())));
    }
    ids.push(AvSessionId::Payload(expected_payload.to_vec()));
    for id in &ids {
        core.router.register(kind, id.clone(), &messages);
    }
    let _registration = PingRegistration {
        core,
        kind,
        queue: &messages,
        ids,
    };

    let start_time = Instant::now();
    let mut current_time = start_time;

    while current_time.saturating_duration_since(start_time) < timeout {
        let delta_time = current_time.saturating_duration_since(start_time);
        let Some((recv_peer, message)) = messages.pop_timeout(timeout - delta_time) else {
            break;
        };

        match ping::classify(&message, expected_payload, ml_feature_flags) {
            PingMatch::SessionId => {
                debug!(
                    "Received ping [v2] from {}:{} [{}]",
                    recv_peer.ip(),
                    recv_peer.port(),
                    hex(&message)
                );
            }
            PingMatch::Legacy => {
                debug!(
                    "Received ping [v1] from {}:{} [{}]",
                    recv_peer.ip(),
                    recv_peer.port(),
                    hex(&message)
                );
            }
            PingMatch::NotAPing => {
                debug!(
                    "Received non-ping from {}:{} [{}]",
                    recv_peer.ip(),
                    recv_peer.port(),
                    hex(&message)
                );
                current_time = Instant::now();
                continue;
            }
        }

        *peer = recv_peer;
        return Ok(());
    }

    error!("Initial Ping Timeout");
    Err(())
}

pub(crate) fn video_thread(session: &Arc<SessionShared>, source: Box<dyn VideoSource>) {
    let _stop = StopOnDrop(session);
    session.while_starting_do_nothing();

    let core = session.core();
    let mut peer = *lock(&session.video.peer);
    let result = recv_ping(
        session,
        core,
        SocketKind::Video,
        &session.video.ping_payload,
        &mut peer,
        core.config.ping_timeout,
    );
    if result.is_err() {
        return;
    }
    *lock(&session.video.peer) = peer;

    let qos = core.host.enable_socket_qos(
        &core.video_socket,
        peer,
        QosDataType::Video,
        session.params.config.video_qos_type != 0,
    );
    *lock(&session.video.qos) = qos;

    debug!("Start capturing Video");
    source.run(VideoSourceContext {
        config: session.params.config.video,
        frames: VideoFrameSender::new(core.video_queue.clone(), Arc::clone(session)),
        idr_requests: session.video.idr_events.clone(),
        invalidate_ref_frames: session.video.invalidate_ref_frames_events.clone(),
        hdr: session.control.hdr_queue.clone(),
        touch_port: session.touch_port.clone(),
        shutdown: session.shutdown.clone(),
    });
}

pub(crate) fn audio_thread(session: &Arc<SessionShared>, source: Box<dyn AudioSource>) {
    let _stop = StopOnDrop(session);
    session.while_starting_do_nothing();

    let core = session.core();
    let mut peer = *lock(&session.audio.peer);
    let result = recv_ping(
        session,
        core,
        SocketKind::Audio,
        &session.audio.ping_payload,
        &mut peer,
        core.config.ping_timeout,
    );
    if result.is_err() {
        return;
    }
    *lock(&session.audio.peer) = peer;

    let qos = core.host.enable_socket_qos(
        &core.audio_socket,
        peer,
        QosDataType::Audio,
        session.params.config.audio_qos_type != 0,
    );
    *lock(&session.audio.qos) = qos;

    debug!("Start capturing Audio");
    source.run(AudioSourceContext {
        config: session.params.config.audio,
        packets: AudioPacketSender::new(core.audio_queue.clone(), Arc::clone(session)),
        shutdown: session.shutdown.clone(),
    });
}
