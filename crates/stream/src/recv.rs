use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};

use meta_deck_proto::ping::{self, PingRoute};
use tracing::{debug, error};

use crate::broadcast::BroadcastCore;
use crate::sync::{BoundedQueue, lock};

pub const PING_MESSAGE_QUEUE_BOUND: usize = 30;
const RECEIVE_BUFFER_SIZE: usize = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SocketKind {
    Video,
    Audio,
}

impl SocketKind {
    pub fn label(self) -> &'static str {
        match self {
            SocketKind::Video => "VIDEO",
            SocketKind::Audio => "AUDIO",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum AvSessionId {
    Address(IpAddr),
    Payload(Vec<u8>),
}

pub(crate) type PingMessage = (SocketAddr, Vec<u8>);
pub(crate) type MessageQueue = BoundedQueue<PingMessage>;

pub(crate) fn normalize_address(address: IpAddr) -> IpAddr {
    address.to_canonical()
}

#[derive(Default)]
pub(crate) struct PingRouter {
    video: Mutex<HashMap<AvSessionId, MessageQueue>>,
    audio: Mutex<HashMap<AvSessionId, MessageQueue>>,
}

impl PingRouter {
    fn table(&self, kind: SocketKind) -> &Mutex<HashMap<AvSessionId, MessageQueue>> {
        match kind {
            SocketKind::Video => &self.video,
            SocketKind::Audio => &self.audio,
        }
    }

    pub fn register(&self, kind: SocketKind, id: AvSessionId, queue: &MessageQueue) {
        lock(self.table(kind))
            .entry(id)
            .or_insert_with(|| queue.clone());
    }

    pub fn unregister(&self, kind: SocketKind, id: &AvSessionId) {
        lock(self.table(kind)).remove(id);
    }

    pub fn dispatch(&self, kind: SocketKind, peer: SocketAddr, datagram: &[u8]) {
        let Some(route) = ping::route(datagram) else {
            return;
        };
        let id = match route {
            PingRoute::LegacyByAddress => AvSessionId::Address(normalize_address(peer.ip())),
            PingRoute::SessionId(session_ping) => {
                AvSessionId::Payload(session_ping.payload.to_vec())
            }
        };
        let queue = lock(self.table(kind)).get(&id).cloned();
        if let Some(queue) = queue {
            debug!("RAISE: {}:{} :: {}", peer.ip(), peer.port(), kind.label());
            queue.raise((peer, datagram.to_vec()));
        }
    }
}

pub(crate) fn recv_thread(core: &Arc<BroadcastCore>, kind: SocketKind, socket: &UdpSocket) {
    let mut buffer = [0u8; RECEIVE_BUFFER_SIZE];
    while !core.shutdown.is_raised() {
        match socket.recv_from(&mut buffer) {
            Ok((0, _)) => {
                error!("Couldn't receive data from udp socket: empty datagram");
            }
            Ok((bytes, peer)) => {
                core.router.dispatch(kind, peer, &buffer[..bytes]);
            }
            Err(error) => match error.kind() {
                ErrorKind::WouldBlock
                | ErrorKind::TimedOut
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionRefused => {}
                _ => {
                    error!("Couldn't receive data from udp socket: {error}");
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const TOKEN: &[u8; 16] = b"abcdefghijklmnop";

    fn peer() -> SocketAddr {
        "127.0.0.1:50000".parse().expect("valid address")
    }

    fn session_ping() -> Vec<u8> {
        let mut datagram = TOKEN.to_vec();
        datagram.extend_from_slice(&[0, 0, 0, 0]);
        datagram
    }

    #[test]
    fn payload_pings_reach_the_registered_queue() {
        let router = PingRouter::default();
        let queue = MessageQueue::new(PING_MESSAGE_QUEUE_BOUND);
        router.register(
            SocketKind::Video,
            AvSessionId::Payload(TOKEN.to_vec()),
            &queue,
        );
        router.dispatch(SocketKind::Video, peer(), &session_ping());
        assert_eq!(
            queue.pop_timeout(Duration::from_millis(50)),
            Some((peer(), session_ping()))
        );
        router.dispatch(SocketKind::Audio, peer(), &session_ping());
        assert!(queue.try_pop().is_none());
    }

    #[test]
    fn legacy_pings_are_routed_by_address() {
        let router = PingRouter::default();
        let queue = MessageQueue::new(PING_MESSAGE_QUEUE_BOUND);
        router.register(SocketKind::Audio, AvSessionId::Address(peer().ip()), &queue);
        router.dispatch(SocketKind::Audio, peer(), b"PING");
        assert_eq!(
            queue.pop_timeout(Duration::from_millis(50)),
            Some((peer(), b"PING".to_vec()))
        );
    }

    #[test]
    fn unregistered_and_odd_sized_datagrams_are_ignored() {
        let router = PingRouter::default();
        let queue = MessageQueue::new(PING_MESSAGE_QUEUE_BOUND);
        router.register(
            SocketKind::Video,
            AvSessionId::Payload(TOKEN.to_vec()),
            &queue,
        );
        router.dispatch(SocketKind::Video, peer(), &[0u8; 7]);
        router.dispatch(SocketKind::Video, peer(), &[1u8; 24]);
        assert!(queue.try_pop().is_none());
        router.unregister(SocketKind::Video, &AvSessionId::Payload(TOKEN.to_vec()));
        router.dispatch(SocketKind::Video, peer(), &session_ping());
        assert!(queue.try_pop().is_none());
    }

    #[test]
    fn first_registration_wins() {
        let router = PingRouter::default();
        let first = MessageQueue::new(PING_MESSAGE_QUEUE_BOUND);
        let second = MessageQueue::new(PING_MESSAGE_QUEUE_BOUND);
        let id = AvSessionId::Payload(TOKEN.to_vec());
        router.register(SocketKind::Video, id.clone(), &first);
        router.register(SocketKind::Video, id, &second);
        router.dispatch(SocketKind::Video, peer(), &session_ping());
        assert!(first.try_pop().is_some());
        assert!(second.try_pop().is_none());
    }
}
