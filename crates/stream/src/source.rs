use std::sync::Arc;
use std::time::Instant;

use meta_deck_nvenc::EncodedFrame;
use meta_deck_proto::{HdrMetadata, StreamTouchPort};

use crate::params::{AudioConfig, VideoConfig};
use crate::session::SessionShared;
use crate::sync::{BoundedQueue, Event, ShutdownSignal};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoReplacement {
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoPacket {
    pub frame: EncodedFrame,
    pub frame_timestamp: Option<Instant>,
    pub replacements: Vec<VideoReplacement>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HdrInfo {
    pub enabled: bool,
    pub metadata: HdrMetadata,
}

pub(crate) struct VideoJob {
    pub session: Arc<SessionShared>,
    pub packet: VideoPacket,
}

pub(crate) struct AudioJob {
    pub session: Arc<SessionShared>,
    pub data: Vec<u8>,
}

#[derive(Clone)]
pub struct VideoFrameSender {
    queue: BoundedQueue<VideoJob>,
    session: Arc<SessionShared>,
}

impl VideoFrameSender {
    pub(crate) fn new(queue: BoundedQueue<VideoJob>, session: Arc<SessionShared>) -> Self {
        Self { queue, session }
    }

    pub fn send(&self, packet: VideoPacket) -> bool {
        self.queue.raise(VideoJob {
            session: Arc::clone(&self.session),
            packet,
        })
    }
}

#[derive(Clone)]
pub struct AudioPacketSender {
    queue: BoundedQueue<AudioJob>,
    session: Arc<SessionShared>,
}

impl AudioPacketSender {
    pub(crate) fn new(queue: BoundedQueue<AudioJob>, session: Arc<SessionShared>) -> Self {
        Self { queue, session }
    }

    pub fn send(&self, opus_packet: Vec<u8>) -> bool {
        self.queue.raise(AudioJob {
            session: Arc::clone(&self.session),
            data: opus_packet,
        })
    }
}

pub struct VideoSourceContext {
    pub config: VideoConfig,
    pub frames: VideoFrameSender,
    pub idr_requests: Event<()>,
    pub invalidate_ref_frames: Event<(i64, i64)>,
    pub hdr: Event<HdrInfo>,
    pub touch_port: Event<StreamTouchPort>,
    pub shutdown: ShutdownSignal,
}

pub trait VideoSource: Send {
    fn run(self: Box<Self>, context: VideoSourceContext);
}

pub struct AudioSourceContext {
    pub config: AudioConfig,
    pub packets: AudioPacketSender,
    pub shutdown: ShutdownSignal,
}

pub trait AudioSource: Send {
    fn run(self: Box<Self>, context: AudioSourceContext);
}
