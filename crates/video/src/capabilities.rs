use meta_deck_nvenc::Codec;
use tracing::warn;

use crate::encoder_kind::EncoderKind;
use crate::flags::{CodecFlag, CodecFlags};
use crate::settings::ClientConfig;

pub mod scm {
    pub const H264: u32 = 0x0000_0001;
    pub const HEVC: u32 = 0x0000_0100;
    pub const HEVC_MAIN10: u32 = 0x0000_0200;
    pub const AV1_MAIN8: u32 = 0x0001_0000;
    pub const AV1_MAIN10: u32 = 0x0002_0000;
    pub const H264_HIGH8_444: u32 = 0x0004_0000;
    pub const HEVC_REXT8_444: u32 = 0x0008_0000;
    pub const HEVC_REXT10_444: u32 = 0x0010_0000;
    pub const AV1_HIGH8_444: u32 = 0x0020_0000;
    pub const AV1_HIGH10_444: u32 = 0x0040_0000;
}

pub const MAX_LUMA_PIXELS_HEVC: &str = "1869449984";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncoderCapabilities {
    pub encoder: EncoderKind,
    pub h264: CodecFlags,
    pub hevc: CodecFlags,
    pub av1: CodecFlags,
    pub active_hevc_mode: i32,
    pub active_av1_mode: i32,
    pub ref_frames_invalidation: bool,
    pub yuv444: [bool; 3],
    pub dynamic_range: [bool; 3],
    pub dynamic_range_yuv444: [bool; 3],
}

impl EncoderCapabilities {
    pub fn from_probe(
        encoder: EncoderKind,
        h264: CodecFlags,
        hevc: CodecFlags,
        av1: CodecFlags,
        active_hevc_mode: i32,
        active_av1_mode: i32,
    ) -> Self {
        let per_codec = |flag: CodecFlag| {
            [h264, hevc, av1].map(|flags| flags.get(CodecFlag::Passed) && flags.get(flag))
        };
        Self {
            encoder,
            h264,
            hevc,
            av1,
            active_hevc_mode,
            active_av1_mode,
            ref_frames_invalidation: encoder.ref_frames_invalidation(),
            yuv444: per_codec(CodecFlag::Yuv444),
            dynamic_range: per_codec(CodecFlag::DynamicRange),
            dynamic_range_yuv444: per_codec(CodecFlag::DynamicRangeYuv444),
        }
    }

    pub fn codec_flags(&self, codec: Codec) -> CodecFlags {
        match codec {
            Codec::H264 => self.h264,
            Codec::Hevc => self.hevc,
            Codec::Av1 => self.av1,
        }
    }

    pub fn codec_mode_flags(&self) -> u32 {
        let mut flags = scm::H264;
        if self.yuv444[0] {
            flags |= scm::H264_HIGH8_444;
        }
        if self.active_hevc_mode >= 2 {
            flags |= scm::HEVC;
            if self.yuv444[1] {
                flags |= scm::HEVC_REXT8_444;
            }
        }
        if (self.active_hevc_mode == 3 || self.active_hevc_mode == 5) && self.dynamic_range[1] {
            flags |= scm::HEVC_MAIN10;
        }
        if (self.active_hevc_mode == 4 || self.active_hevc_mode == 5)
            && self.dynamic_range_yuv444[1]
        {
            flags |= scm::HEVC_REXT10_444;
        }
        if self.active_av1_mode >= 2 {
            flags |= scm::AV1_MAIN8;
            if self.yuv444[2] {
                flags |= scm::AV1_HIGH8_444;
            }
        }
        if (self.active_av1_mode == 3 || self.active_av1_mode == 5) && self.dynamic_range[2] {
            flags |= scm::AV1_MAIN10;
        }
        if (self.active_av1_mode == 4 || self.active_av1_mode == 5) && self.dynamic_range_yuv444[2]
        {
            flags |= scm::AV1_HIGH10_444;
        }
        flags
    }

    pub fn max_luma_pixels_hevc(&self) -> &'static str {
        if self.active_hevc_mode > 1 {
            MAX_LUMA_PIXELS_HEVC
        } else {
            "0"
        }
    }

    pub fn is_hdr_supported(&self) -> bool {
        self.active_hevc_mode >= 3
    }

    pub fn advertises_ref_pic_invalidation(&self) -> bool {
        self.ref_frames_invalidation
    }

    pub fn advertises_hevc_sprop_parameter_sets(&self) -> bool {
        self.active_hevc_mode != 1
    }

    pub fn advertises_av1_rtpmap(&self) -> bool {
        self.active_av1_mode != 1
    }

    pub fn resolve_dynamic_range(&self, mut config: ClientConfig) -> ClientConfig {
        if config.dynamic_range == 0 {
            return config;
        }
        let codec = config.codec();
        let flags = self.codec_flags(codec);
        let (capability, mode) = if config.is_yuv444() {
            (CodecFlag::DynamicRangeYuv444, "YUV 4:4:4 dynamic range")
        } else {
            (CodecFlag::DynamicRange, "dynamic range")
        };
        if flags.get(capability) {
            return config;
        }
        warn!(
            "{}: {} not supported, falling back to SDR",
            self.encoder.codec_name(codec),
            mode
        );
        config.dynamic_range = 0;
        config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(set: &[CodecFlag]) -> CodecFlags {
        let mut flags = CodecFlags::default();
        for flag in set {
            flags.put(*flag, true);
        }
        flags
    }

    fn full(extra: &[CodecFlag]) -> CodecFlags {
        let mut all = vec![CodecFlag::Passed];
        all.extend_from_slice(extra);
        flags(&all)
    }

    fn client(video_format: i32, dynamic_range: i32, chroma: i32) -> ClientConfig {
        ClientConfig {
            width: 1920,
            height: 1080,
            framerate: 60,
            framerate_x100: 0,
            bitrate: 10000,
            slices_per_frame: 1,
            num_ref_frames: 0,
            encoder_csc_mode: 0,
            video_format,
            dynamic_range,
            chroma_sampling_type: chroma,
            enable_intra_refresh: 0,
        }
    }

    #[test]
    fn scm_values_match_limelight_header() {
        assert_eq!(scm::H264, 0x1);
        assert_eq!(scm::HEVC, 0x100);
        assert_eq!(scm::HEVC_MAIN10, 0x200);
        assert_eq!(scm::AV1_MAIN8, 0x10000);
        assert_eq!(scm::AV1_MAIN10, 0x20000);
        assert_eq!(scm::H264_HIGH8_444, 0x40000);
        assert_eq!(scm::HEVC_REXT8_444, 0x80000);
        assert_eq!(scm::HEVC_REXT10_444, 0x100000);
        assert_eq!(scm::AV1_HIGH8_444, 0x200000);
        assert_eq!(scm::AV1_HIGH10_444, 0x400000);
    }

    #[test]
    fn h264_only_when_hevc_and_av1_are_disabled() {
        let capabilities = EncoderCapabilities::from_probe(
            EncoderKind::Nvenc,
            full(&[]),
            CodecFlags::default(),
            CodecFlags::default(),
            1,
            1,
        );
        assert_eq!(capabilities.codec_mode_flags(), scm::H264);
        assert_eq!(capabilities.max_luma_pixels_hevc(), "0");
        assert!(!capabilities.is_hdr_supported());
        assert!(!capabilities.advertises_hevc_sprop_parameter_sets());
        assert!(!capabilities.advertises_av1_rtpmap());
    }

    #[test]
    fn rtx_style_result_sets_the_expected_bits() {
        let h264 = full(&[CodecFlag::Yuv444]);
        let hevc = full(&[CodecFlag::Yuv444, CodecFlag::DynamicRange]);
        let av1 = full(&[CodecFlag::DynamicRange]);
        let capabilities =
            EncoderCapabilities::from_probe(EncoderKind::Nvenc, h264, hevc, av1, 3, 3);
        let expected = scm::H264
            | scm::H264_HIGH8_444
            | scm::HEVC
            | scm::HEVC_REXT8_444
            | scm::HEVC_MAIN10
            | scm::AV1_MAIN8
            | scm::AV1_MAIN10;
        assert_eq!(capabilities.codec_mode_flags(), expected);
        assert_eq!(capabilities.max_luma_pixels_hevc(), "1869449984");
        assert!(capabilities.is_hdr_supported());
        assert!(capabilities.advertises_hevc_sprop_parameter_sets());
        assert!(capabilities.advertises_av1_rtpmap());
        assert!(capabilities.advertises_ref_pic_invalidation());
    }

    #[test]
    fn mode_two_hides_ten_bit_even_when_the_codec_supports_it() {
        let hevc = full(&[CodecFlag::DynamicRange, CodecFlag::DynamicRangeYuv444]);
        let capabilities = EncoderCapabilities::from_probe(
            EncoderKind::Nvenc,
            full(&[]),
            hevc,
            CodecFlags::default(),
            2,
            1,
        );
        assert_eq!(capabilities.codec_mode_flags(), scm::H264 | scm::HEVC);
    }

    #[test]
    fn modes_four_and_five_expose_rext10_444() {
        let hevc = full(&[CodecFlag::DynamicRangeYuv444, CodecFlag::DynamicRange]);
        let four = EncoderCapabilities::from_probe(
            EncoderKind::Nvenc,
            full(&[]),
            hevc,
            CodecFlags::default(),
            4,
            1,
        );
        assert_eq!(
            four.codec_mode_flags(),
            scm::H264 | scm::HEVC | scm::HEVC_REXT10_444
        );
        let five = EncoderCapabilities::from_probe(
            EncoderKind::Nvenc,
            full(&[]),
            hevc,
            CodecFlags::default(),
            5,
            1,
        );
        assert_eq!(
            five.codec_mode_flags(),
            scm::H264 | scm::HEVC | scm::HEVC_MAIN10 | scm::HEVC_REXT10_444
        );
    }

    #[test]
    fn capability_bits_require_the_passed_flag() {
        let mut stale = CodecFlags::default();
        stale.set_all();
        stale.put(CodecFlag::Passed, false);
        let capabilities = EncoderCapabilities::from_probe(
            EncoderKind::Nvenc,
            full(&[]),
            stale,
            CodecFlags::default(),
            3,
            1,
        );
        assert_eq!(capabilities.dynamic_range, [false, false, false]);
        assert_eq!(capabilities.yuv444, [false, false, false]);
    }

    #[test]
    fn av1_bits_follow_the_av1_mode() {
        let av1 = full(&[
            CodecFlag::Yuv444,
            CodecFlag::DynamicRange,
            CodecFlag::DynamicRangeYuv444,
        ]);
        let capabilities = EncoderCapabilities::from_probe(
            EncoderKind::Nvenc,
            full(&[]),
            CodecFlags::default(),
            av1,
            1,
            5,
        );
        assert_eq!(
            capabilities.codec_mode_flags(),
            scm::H264 | scm::AV1_MAIN8 | scm::AV1_HIGH8_444 | scm::AV1_MAIN10 | scm::AV1_HIGH10_444
        );
    }

    #[test]
    fn sdr_requests_are_never_changed() {
        let capabilities = EncoderCapabilities::from_probe(
            EncoderKind::Nvenc,
            full(&[]),
            CodecFlags::default(),
            CodecFlags::default(),
            1,
            1,
        );
        let request = client(1, 0, 0);
        assert_eq!(capabilities.resolve_dynamic_range(request), request);
    }

    #[test]
    fn hdr_request_falls_back_to_sdr_without_the_matching_capability() {
        let hevc = full(&[CodecFlag::DynamicRange]);
        let capabilities = EncoderCapabilities::from_probe(
            EncoderKind::Nvenc,
            full(&[]),
            hevc,
            CodecFlags::default(),
            3,
            1,
        );
        assert_eq!(
            capabilities
                .resolve_dynamic_range(client(1, 1, 0))
                .dynamic_range,
            1
        );
        assert_eq!(
            capabilities
                .resolve_dynamic_range(client(1, 1, 1))
                .dynamic_range,
            0
        );
        assert_eq!(
            capabilities
                .resolve_dynamic_range(client(0, 1, 0))
                .dynamic_range,
            0
        );
        assert_eq!(
            capabilities
                .resolve_dynamic_range(client(2, 1, 0))
                .dynamic_range,
            0
        );
    }
}
