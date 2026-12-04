use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::event::Event;
use crate::packet::{HdrInfo, VideoPacket};
use crate::queue::Queue;
use crate::touch_port::VideoTouchPort;

#[derive(Clone)]
pub struct VideoContext {
    pub packets: Queue<VideoPacket>,
    pub shutdown: Event<bool>,
    pub idr: Event<bool>,
    pub invalidate_ref_frames: Event<(i64, i64)>,
    pub hdr: Event<HdrInfo>,
    pub touch_port: Event<VideoTouchPort>,
    pub switch_display: Event<i32>,
    pub display_cursor: Arc<AtomicBool>,
}

impl VideoContext {
    pub fn new() -> Self {
        Self {
            packets: Queue::new(),
            shutdown: Event::new(),
            idr: Event::new(),
            invalidate_ref_frames: Event::new(),
            hdr: Event::new(),
            touch_port: Event::new(),
            switch_display: Event::new(),
            display_cursor: Arc::new(AtomicBool::new(true)),
        }
    }
}

impl Default for VideoContext {
    fn default() -> Self {
        Self::new()
    }
}
