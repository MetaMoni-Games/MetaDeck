use std::sync::Arc;

use meta_deck_proto::AudioPackets;
use tracing::{error, warn};

use crate::broadcast::BroadcastCore;
use crate::host::ThreadPriority;
use crate::sync::lock;

pub(crate) fn audio_broadcast_thread(core: &Arc<BroadcastCore>) {
    core.host.adjust_thread_priority(ThreadPriority::High);
    let mut packets = AudioPackets::new();

    while let Some(job) = core.audio_queue.pop() {
        if core.shutdown.is_raised() {
            break;
        }

        let session = &job.session;
        let peer = *lock(&session.audio.peer);

        let encoded = lock(&session.audio.packetizer).packetize(&job.data, &mut packets);
        if encoded.is_err() {
            error!("Couldn't encode audio packet");
            break;
        }

        for datagram in packets.iter() {
            if let Err(error) = core.audio_socket.send_to(datagram, peer) {
                warn!(
                    "WSASendMsg() failed: {}",
                    error
                        .raw_os_error()
                        .map_or_else(|| error.to_string(), |code| code.to_string())
                );
            }
        }
    }

    core.shutdown.raise();
}
