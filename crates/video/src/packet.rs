use std::time::Instant;

use meta_deck_capture::HdrMetadata;
use meta_deck_nvenc::EncodedFrame;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoPacket {
    pub frame: EncodedFrame,
    pub frame_timestamp: Option<Instant>,
}

impl VideoPacket {
    pub fn is_idr(&self) -> bool {
        self.frame.idr
    }

    pub fn frame_index(&self) -> i64 {
        self.frame.frame_index as i64
    }

    pub fn data(&self) -> &[u8] {
        &self.frame.data
    }

    pub fn after_ref_frame_invalidation(&self) -> bool {
        self.frame.after_ref_frame_invalidation
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HdrInfo {
    pub enabled: bool,
    pub metadata: HdrMetadata,
}

impl HdrInfo {
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn enabled_with(metadata: HdrMetadata) -> Self {
        Self {
            enabled: true,
            metadata,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_hdr_info_has_zero_metadata() {
        let info = HdrInfo::disabled();
        assert!(!info.enabled);
        assert_eq!(info.metadata, HdrMetadata::default());
    }

    #[test]
    fn packet_accessors_expose_the_encoded_frame() {
        let packet = VideoPacket {
            frame: EncodedFrame {
                data: vec![1, 2, 3],
                frame_index: 7,
                idr: true,
                after_ref_frame_invalidation: true,
            },
            frame_timestamp: None,
        };
        assert!(packet.is_idr());
        assert_eq!(packet.frame_index(), 7);
        assert_eq!(packet.data(), &[1, 2, 3]);
        assert!(packet.after_ref_frame_invalidation());
    }
}
