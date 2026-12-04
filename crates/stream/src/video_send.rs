use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::os::windows::io::AsRawSocket;
use std::sync::Arc;
use std::time::{Duration, Instant};

use meta_deck_proto::video::{
    Frame, FrameType, PacketBatch, Replacement, packets_per_millisecond, rtp_timestamp,
    send_batch_size,
};
use meta_deck_winsys::net::{self, BatchedSendInfo};
use tracing::{debug, error, trace, warn};

use crate::broadcast::BroadcastCore;
use crate::host::{HighPrecisionTimer, ThreadPriority};
use crate::source::VideoJob;
use crate::sync::lock;

const RATE_CONTROL_STEP_NANOS: u64 = 1_000_000;
const FAILURE_BACKOFF: Duration = Duration::from_millis(100);

struct Pacing {
    video_epoch: Instant,
    next_frame_start: Instant,
    timer: Box<dyn HighPrecisionTimer>,
}

pub(crate) fn video_broadcast_thread(core: &Arc<BroadcastCore>) {
    core.host.adjust_thread_priority(ThreadPriority::High);
    let video_epoch = Instant::now();

    let Some(timer) = core.host.create_timer() else {
        error!("Failed to create timer, aborting video broadcast thread");
        return;
    };

    let mut pacing = Pacing {
        video_epoch,
        next_frame_start: Instant::now(),
        timer,
    };
    let mut batch = PacketBatch::new();

    while let Some(job) = core.video_queue.pop() {
        if core.shutdown.is_raised() {
            break;
        }
        if let Err(message) = broadcast_frame(core, &job, &mut pacing, &mut batch) {
            error!("Broadcast video failed {message}");
            std::thread::sleep(FAILURE_BACKOFF);
        }
    }

    core.shutdown.raise();
}

fn frame_type(job: &VideoJob) -> FrameType {
    if job.packet.frame.idr {
        FrameType::Idr
    } else if job.packet.frame.after_ref_frame_invalidation {
        FrameType::PFrameAfterReferenceInvalidation
    } else {
        FrameType::PFrame
    }
}

fn broadcast_frame(
    core: &BroadcastCore,
    job: &VideoJob,
    pacing: &mut Pacing,
    batch: &mut PacketBatch,
) -> Result<(), String> {
    let session = &job.session;
    let packet = &job.packet;
    let peer: SocketAddr = *lock(&session.video.peer);

    let latency = packet
        .frame_timestamp
        .map(|timestamp| Instant::now().saturating_duration_since(timestamp));
    let frame_is_dupe = packet.frame_timestamp.is_none();
    let timestamp_source = packet.frame_timestamp.unwrap_or(pacing.next_frame_start);
    let timestamp = rtp_timestamp(timestamp_source.saturating_duration_since(pacing.video_epoch));

    let replacements: Vec<Replacement<'_>> = packet
        .replacements
        .iter()
        .map(|replacement| Replacement {
            old: &replacement.old,
            new: &replacement.new,
        })
        .collect();

    let mut frame = Frame::new(
        &packet.frame.data,
        packet.frame.frame_index as u32,
        frame_type(job),
    );
    frame.processing_latency = latency;
    frame.rtp_timestamp = timestamp;
    frame.replacements = &replacements;

    let mut packetizer_slot = lock(&session.video.packetizer);
    let packetizer = packetizer_slot
        .as_mut()
        .ok_or_else(|| String::from("video packetizer is not initialised"))?;
    packetizer
        .packetize(&frame, batch)
        .map_err(|error| error.to_string())?;
    let block_size = packetizer.block_size();
    drop(packetizer_slot);

    let packets_in_step = packets_per_millisecond(block_size);
    let batch_size = send_batch_size(block_size);
    let frame_start = pacing.next_frame_start.max(Instant::now());
    let source = core
        .video_socket
        .local_addr()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |address| address.ip());

    let mut frame_packets_sent = 0usize;
    let mut group_packets_sent = 0usize;
    let mut first_packet_of_block = 0usize;

    for (block_index, &block_packets) in batch.block_packet_counts().iter().enumerate() {
        let mut next_to_send = 0usize;
        for x in 0..block_packets {
            let batch_full = x - next_to_send + 1 >= batch_size;
            if !(batch_full || x + 1 == block_packets) {
                continue;
            }

            if group_packets_sent >= packets_in_step || frame_packets_sent == 0 {
                let due = frame_start + step_offset(frame_packets_sent, packets_in_step);
                let now = Instant::now();
                if now < due {
                    pacing.timer.sleep_for(due - now);
                }
                group_packets_sent = 0;
            }

            let count = x - next_to_send + 1;
            send_packets(
                core,
                batch,
                first_packet_of_block + next_to_send,
                count,
                peer,
                source,
            );
            group_packets_sent += count;
            frame_packets_sent += count;
            next_to_send = x + 1;
        }

        pacing.next_frame_start = frame_start + step_offset(frame_packets_sent, packets_in_step);

        trace!(
            "Frame [{}] :: Block [{}] :: packets [{}]{}{}{}",
            frame.frame_index,
            block_index,
            block_packets,
            if frame_is_dupe { " Dupe" } else { "" },
            if packet.frame.idr { " Key" } else { "" },
            if packet.frame.after_ref_frame_invalidation {
                " RFI"
            } else {
                ""
            },
        );
        first_packet_of_block += block_packets;
    }

    debug!(
        "Frame [{}] sent in [{}] packets",
        frame.frame_index,
        batch.len()
    );
    Ok(())
}

fn step_offset(packets_sent: usize, packets_in_step: usize) -> Duration {
    let nanos = RATE_CONTROL_STEP_NANOS * packets_sent as u64 / packets_in_step.max(1) as u64;
    Duration::from_nanos(nanos)
}

fn send_packets(
    core: &BroadcastCore,
    batch: &PacketBatch,
    first: usize,
    count: usize,
    peer: SocketAddr,
    source: IpAddr,
) {
    let payload_buffers = [batch.as_bytes()];
    let info = BatchedSendInfo {
        headers: None,
        header_size: 0,
        payload_buffers: &payload_buffers,
        payload_size: batch.packet_size(),
        block_offset: first,
        block_count: count,
        native_socket: core.video_socket.as_raw_socket() as usize,
        target_address: peer.ip(),
        target_port: peer.port(),
        source_address: source,
    };
    if net::send_batch(&info) {
        return;
    }
    trace!("Falling back to unbatched send");
    for index in first..first + count {
        if let Some(datagram) = batch.get(index) {
            send_datagram(core, datagram, peer);
        }
    }
}

fn send_datagram(core: &BroadcastCore, datagram: &[u8], peer: SocketAddr) {
    if let Err(error) = core.video_socket.send_to(datagram, peer) {
        warn!(
            "WSASendMsg() failed: {}",
            error
                .raw_os_error()
                .map_or_else(|| error.to_string(), |code| code.to_string())
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_offset_spreads_packets_over_milliseconds() {
        assert_eq!(step_offset(0, 67), Duration::ZERO);
        assert_eq!(step_offset(67, 67), Duration::from_millis(1));
        assert_eq!(step_offset(134, 67), Duration::from_millis(2));
        assert_eq!(step_offset(1, 67), Duration::from_nanos(14_925));
    }

    #[test]
    fn step_offset_guards_a_zero_rate() {
        assert_eq!(step_offset(3, 0), Duration::from_millis(3));
    }
}
