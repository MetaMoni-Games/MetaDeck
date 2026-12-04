use std::thread;

use tracing::{error, info};

use crate::encoder::Encoder;
use crate::error::{NvencError, Result};
use meta_deck_codec::EncodedFrame;

pub struct StreamEncoder {
    encoder: Encoder,
    force_idr: bool,
}

impl StreamEncoder {
    pub fn new(encoder: Encoder) -> Self {
        Self {
            encoder,
            force_idr: false,
        }
    }

    pub fn encoder(&self) -> &Encoder {
        &self.encoder
    }

    pub fn request_idr_frame(&mut self) {
        self.force_idr = true;
    }

    pub fn request_normal_frame(&mut self) {
        self.force_idr = false;
    }

    pub fn idr_requested(&self) -> bool {
        self.force_idr
    }

    pub fn invalidate_ref_frames(&mut self, first_frame: u64, last_frame: u64) {
        if !self.encoder.invalidate_ref_frames(first_frame, last_frame) {
            self.force_idr = true;
        }
    }

    pub fn encode_frame(&mut self, frame_index: u64) -> Result<EncodedFrame> {
        let result = self.encoder.encode_frame(frame_index, self.force_idr);
        self.force_idr = false;
        let frame = result?;
        if frame.data.is_empty() {
            error!("NvENC returned empty packet");
            return Err(NvencError::EmptyPacket { frame_index });
        }
        if frame.frame_index != frame_index {
            error!(
                "NvENC frame index mismatch {frame_index} {}",
                frame.frame_index
            );
        }
        Ok(frame)
    }

    pub fn teardown_async(self) {
        let spawned = thread::Builder::new()
            .name("nvenc-teardown".to_owned())
            .spawn(move || {
                info!("Starting async encoder teardown");
                drop(self);
                info!("Async encoder teardown complete");
            });
        if let Err(spawn_error) = spawned {
            error!("NvEnc: could not start the async teardown thread: {spawn_error}");
        }
    }
}
