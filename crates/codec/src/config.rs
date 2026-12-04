use tracing::error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    H264,
    Hevc,
    Av1,
}

impl Codec {
    pub fn from_video_format(video_format: i32) -> Option<Self> {
        match video_format {
            0 => Some(Self::H264),
            1 => Some(Self::Hevc),
            2 => Some(Self::Av1),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::H264 => "H.264 ",
            Self::Hevc => "HEVC ",
            Self::Av1 => "AV1 ",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DynamicRange {
    Sdr8Bit,
    Hdr10Bit,
}

impl DynamicRange {
    pub fn from_raw(dynamic_range: i32) -> Self {
        match dynamic_range {
            0 => Self::Sdr8Bit,
            1 => Self::Hdr10Bit,
            _ => {
                error!("Unknown dynamicRange value, falling back to 10-bit color depth");
                Self::Hdr10Bit
            }
        }
    }

    pub fn bit_depth(self) -> u32 {
        match self {
            Self::Sdr8Bit => 8,
            Self::Hdr10Bit => 10,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChromaSampling {
    Yuv420,
    Yuv444,
}

impl ChromaSampling {
    pub fn from_raw(chroma_sampling_type: i32) -> Self {
        if chroma_sampling_type == 1 {
            Self::Yuv444
        } else {
            Self::Yuv420
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoConfig {
    pub width: u32,
    pub height: u32,
    pub framerate: u32,
    pub framerate_x100: u32,
    pub bitrate_kbps: u32,
    pub slices_per_frame: u32,
    pub num_ref_frames: u32,
    pub encoder_csc_mode: u32,
    pub codec: Codec,
    pub dynamic_range: DynamicRange,
    pub chroma_sampling: ChromaSampling,
    pub intra_refresh: bool,
}

impl VideoConfig {
    pub fn new(width: u32, height: u32, framerate: u32, bitrate_kbps: u32, codec: Codec) -> Self {
        Self {
            width,
            height,
            framerate,
            framerate_x100: 0,
            bitrate_kbps,
            slices_per_frame: 1,
            num_ref_frames: 0,
            encoder_csc_mode: 0,
            codec,
            dynamic_range: DynamicRange::Sdr8Bit,
            chroma_sampling: ChromaSampling::Yuv420,
            intra_refresh: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codec_from_video_format() {
        assert_eq!(Codec::from_video_format(0), Some(Codec::H264));
        assert_eq!(Codec::from_video_format(1), Some(Codec::Hevc));
        assert_eq!(Codec::from_video_format(2), Some(Codec::Av1));
        assert_eq!(Codec::from_video_format(3), None);
        assert_eq!(Codec::from_video_format(-1), None);
    }

    #[test]
    fn dynamic_range_falls_back_to_ten_bit() {
        assert_eq!(DynamicRange::from_raw(0).bit_depth(), 8);
        assert_eq!(DynamicRange::from_raw(1).bit_depth(), 10);
        assert_eq!(DynamicRange::from_raw(7).bit_depth(), 10);
    }

    #[test]
    fn chroma_sampling_only_one_means_yuv444() {
        assert_eq!(ChromaSampling::from_raw(0), ChromaSampling::Yuv420);
        assert_eq!(ChromaSampling::from_raw(1), ChromaSampling::Yuv444);
        assert_eq!(ChromaSampling::from_raw(2), ChromaSampling::Yuv420);
    }
}
