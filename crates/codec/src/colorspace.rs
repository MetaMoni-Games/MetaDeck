use tracing::error;

use crate::config::{DynamicRange, VideoConfig};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorspaceKind {
    Rec601,
    Rec709,
    Bt2020Sdr,
    Bt2020Hdr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Colorspace {
    pub kind: ColorspaceKind,
    pub full_range: bool,
    pub bit_depth: u32,
}

impl Colorspace {
    pub fn from_client_config(video: &VideoConfig, hdr_display: bool) -> Self {
        let mut kind = if video.dynamic_range == DynamicRange::Hdr10Bit && hdr_display {
            ColorspaceKind::Bt2020Hdr
        } else {
            match video.encoder_csc_mode >> 1 {
                0 => ColorspaceKind::Rec601,
                1 => ColorspaceKind::Rec709,
                2 => ColorspaceKind::Bt2020Sdr,
                _ => {
                    error!("Unknown video colorspace in csc, falling back to Rec. 709");
                    ColorspaceKind::Rec709
                }
            }
        };

        let full_range = video.encoder_csc_mode & 1 != 0;
        let bit_depth = video.dynamic_range.bit_depth();

        if kind == ColorspaceKind::Bt2020Sdr && bit_depth != 10 {
            error!("BT.2020 SDR colorspace expects 10-bit color depth, falling back to Rec. 709");
            kind = ColorspaceKind::Rec709;
        }

        Self {
            kind,
            full_range,
            bit_depth,
        }
    }

    pub fn is_hdr(&self) -> bool {
        self.kind == ColorspaceKind::Bt2020Hdr
    }

    pub fn description(&self) -> &'static str {
        match self.kind {
            ColorspaceKind::Rec601 => "SDR (Rec. 601)",
            ColorspaceKind::Rec709 => "SDR (Rec. 709)",
            ColorspaceKind::Bt2020Sdr => "SDR (Rec. 2020)",
            ColorspaceKind::Bt2020Hdr => "HDR (Rec. 2020 + SMPTE 2084 PQ)",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Codec, DynamicRange};

    fn video(encoder_csc_mode: u32, dynamic_range: DynamicRange) -> VideoConfig {
        let mut video = VideoConfig::new(1920, 1080, 60, 20000, Codec::Hevc);
        video.encoder_csc_mode = encoder_csc_mode;
        video.dynamic_range = dynamic_range;
        video
    }

    #[test]
    fn csc_mode_selects_colorspace_and_range() {
        let colorspace = Colorspace::from_client_config(&video(0, DynamicRange::Sdr8Bit), false);
        assert_eq!(colorspace.kind, ColorspaceKind::Rec601);
        assert!(!colorspace.full_range);
        assert_eq!(colorspace.bit_depth, 8);

        let colorspace = Colorspace::from_client_config(&video(3, DynamicRange::Sdr8Bit), false);
        assert_eq!(colorspace.kind, ColorspaceKind::Rec709);
        assert!(colorspace.full_range);

        let colorspace = Colorspace::from_client_config(&video(4, DynamicRange::Hdr10Bit), false);
        assert_eq!(colorspace.kind, ColorspaceKind::Bt2020Sdr);
        assert_eq!(colorspace.bit_depth, 10);
    }

    #[test]
    fn hdr_requires_hdr_display() {
        let colorspace = Colorspace::from_client_config(&video(2, DynamicRange::Hdr10Bit), true);
        assert!(colorspace.is_hdr());
        assert_eq!(colorspace.bit_depth, 10);
        assert!(!colorspace.full_range);

        let colorspace = Colorspace::from_client_config(&video(2, DynamicRange::Hdr10Bit), false);
        assert_eq!(colorspace.kind, ColorspaceKind::Rec709);
    }

    #[test]
    fn bt2020_sdr_needs_ten_bit() {
        let colorspace = Colorspace::from_client_config(&video(4, DynamicRange::Sdr8Bit), false);
        assert_eq!(colorspace.kind, ColorspaceKind::Rec709);
    }

    #[test]
    fn unknown_csc_mode_falls_back_to_rec709() {
        let colorspace = Colorspace::from_client_config(&video(8, DynamicRange::Sdr8Bit), false);
        assert_eq!(colorspace.kind, ColorspaceKind::Rec709);
    }
}
