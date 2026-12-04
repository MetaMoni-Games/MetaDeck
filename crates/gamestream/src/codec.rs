pub const SCM_H264: u32 = 0x0000_0001;
pub const SCM_HEVC: u32 = 0x0000_0100;
pub const SCM_HEVC_MAIN10: u32 = 0x0000_0200;
pub const SCM_AV1_MAIN8: u32 = 0x0001_0000;
pub const SCM_AV1_MAIN10: u32 = 0x0002_0000;
pub const SCM_H264_HIGH8_444: u32 = 0x0004_0000;
pub const SCM_HEVC_REXT8_444: u32 = 0x0008_0000;
pub const SCM_HEVC_REXT10_444: u32 = 0x0010_0000;
pub const SCM_AV1_HIGH8_444: u32 = 0x0020_0000;
pub const SCM_AV1_HIGH10_444: u32 = 0x0040_0000;

pub const MAX_LUMA_PIXELS_HEVC: &str = "1869449984";

pub const CODEC_H264: usize = 0;
pub const CODEC_HEVC: usize = 1;
pub const CODEC_AV1: usize = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VideoCapabilities {
    pub active_hevc_mode: i32,
    pub active_av1_mode: i32,
    pub ref_frames_invalidation: bool,
    pub yuv444_for_codec: [bool; 3],
    pub dynamic_range_for_codec: [bool; 3],
    pub dynamic_range_yuv444_for_codec: [bool; 3],
}

impl VideoCapabilities {
    pub fn codec_mode_flags(&self) -> u32 {
        let mut flags: u32 = SCM_H264;
        if self.yuv444_for_codec[CODEC_H264] {
            flags |= SCM_H264_HIGH8_444;
        }
        if self.active_hevc_mode >= 2 {
            flags |= SCM_HEVC;
            if self.yuv444_for_codec[CODEC_HEVC] {
                flags |= SCM_HEVC_REXT8_444;
            }
        }
        if (self.active_hevc_mode == 3 || self.active_hevc_mode == 5)
            && self.dynamic_range_for_codec[CODEC_HEVC]
        {
            flags |= SCM_HEVC_MAIN10;
        }
        if (self.active_hevc_mode == 4 || self.active_hevc_mode == 5)
            && self.dynamic_range_yuv444_for_codec[CODEC_HEVC]
        {
            flags |= SCM_HEVC_REXT10_444;
        }

        if self.active_av1_mode >= 2 {
            flags |= SCM_AV1_MAIN8;
            if self.yuv444_for_codec[CODEC_AV1] {
                flags |= SCM_AV1_HIGH8_444;
            }
        }
        if (self.active_av1_mode == 3 || self.active_av1_mode == 5)
            && self.dynamic_range_for_codec[CODEC_AV1]
        {
            flags |= SCM_AV1_MAIN10;
        }
        if (self.active_av1_mode == 4 || self.active_av1_mode == 5)
            && self.dynamic_range_yuv444_for_codec[CODEC_AV1]
        {
            flags |= SCM_AV1_HIGH10_444;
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

    pub fn hdr_supported(&self) -> bool {
        self.active_hevc_mode >= 3
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEVC_MASK: u32 = SCM_HEVC | SCM_HEVC_MAIN10 | SCM_HEVC_REXT8_444 | SCM_HEVC_REXT10_444;
    const AV1_MASK: u32 = SCM_AV1_MAIN8 | SCM_AV1_MAIN10 | SCM_AV1_HIGH8_444 | SCM_AV1_HIGH10_444;

    struct Case {
        codec: usize,
        mode: i32,
        yuv444: bool,
        dynamic_range: bool,
        dynamic_range_yuv444: bool,
        expected: u32,
    }

    fn capabilities_for(case: &Case) -> VideoCapabilities {
        let mut capabilities = VideoCapabilities {
            active_hevc_mode: 1,
            active_av1_mode: 1,
            ..VideoCapabilities::default()
        };
        if case.codec == CODEC_HEVC {
            capabilities.active_hevc_mode = case.mode;
        } else {
            capabilities.active_av1_mode = case.mode;
        }
        capabilities.yuv444_for_codec[case.codec] = case.yuv444;
        capabilities.dynamic_range_for_codec[case.codec] = case.dynamic_range;
        capabilities.dynamic_range_yuv444_for_codec[case.codec] = case.dynamic_range_yuv444;
        capabilities
    }

    #[test]
    fn advertises_only_probed_and_configured_modes() {
        let cases: Vec<Case> = vec![
            Case {
                codec: CODEC_HEVC,
                mode: 5,
                yuv444: true,
                dynamic_range: true,
                dynamic_range_yuv444: false,
                expected: SCM_HEVC | SCM_HEVC_MAIN10 | SCM_HEVC_REXT8_444,
            },
            Case {
                codec: CODEC_AV1,
                mode: 5,
                yuv444: true,
                dynamic_range: true,
                dynamic_range_yuv444: false,
                expected: SCM_AV1_MAIN8 | SCM_AV1_MAIN10 | SCM_AV1_HIGH8_444,
            },
            Case {
                codec: CODEC_HEVC,
                mode: 5,
                yuv444: true,
                dynamic_range: false,
                dynamic_range_yuv444: true,
                expected: SCM_HEVC | SCM_HEVC_REXT8_444 | SCM_HEVC_REXT10_444,
            },
            Case {
                codec: CODEC_AV1,
                mode: 5,
                yuv444: true,
                dynamic_range: false,
                dynamic_range_yuv444: true,
                expected: SCM_AV1_MAIN8 | SCM_AV1_HIGH8_444 | SCM_AV1_HIGH10_444,
            },
            Case {
                codec: CODEC_HEVC,
                mode: 4,
                yuv444: false,
                dynamic_range: true,
                dynamic_range_yuv444: true,
                expected: SCM_HEVC | SCM_HEVC_REXT10_444,
            },
            Case {
                codec: CODEC_AV1,
                mode: 4,
                yuv444: false,
                dynamic_range: true,
                dynamic_range_yuv444: true,
                expected: SCM_AV1_MAIN8 | SCM_AV1_HIGH10_444,
            },
            Case {
                codec: CODEC_HEVC,
                mode: 3,
                yuv444: true,
                dynamic_range: true,
                dynamic_range_yuv444: true,
                expected: SCM_HEVC | SCM_HEVC_MAIN10 | SCM_HEVC_REXT8_444,
            },
            Case {
                codec: CODEC_AV1,
                mode: 3,
                yuv444: true,
                dynamic_range: true,
                dynamic_range_yuv444: true,
                expected: SCM_AV1_MAIN8 | SCM_AV1_MAIN10 | SCM_AV1_HIGH8_444,
            },
        ];
        for case in &cases {
            let flags: u32 = capabilities_for(case).codec_mode_flags();
            let mask: u32 = if case.codec == CODEC_HEVC {
                HEVC_MASK
            } else {
                AV1_MASK
            };
            assert_eq!(
                flags & mask,
                case.expected,
                "codec {} mode {}",
                case.codec,
                case.mode
            );
        }
    }

    #[test]
    fn h264_is_always_advertised_and_444_follows_the_probe() {
        let mut capabilities = VideoCapabilities {
            active_hevc_mode: 1,
            active_av1_mode: 1,
            ..VideoCapabilities::default()
        };
        assert_eq!(capabilities.codec_mode_flags(), SCM_H264);
        capabilities.yuv444_for_codec[CODEC_H264] = true;
        assert_eq!(
            capabilities.codec_mode_flags(),
            SCM_H264 | SCM_H264_HIGH8_444
        );
    }

    #[test]
    fn full_probe_with_modes_five_matches_the_sunshine_expectation() {
        let capabilities = VideoCapabilities {
            active_hevc_mode: 5,
            active_av1_mode: 5,
            ref_frames_invalidation: false,
            yuv444_for_codec: [true; 3],
            dynamic_range_for_codec: [true; 3],
            dynamic_range_yuv444_for_codec: [false; 3],
        };
        let expected: u32 = SCM_H264
            | SCM_H264_HIGH8_444
            | SCM_HEVC
            | SCM_HEVC_MAIN10
            | SCM_HEVC_REXT8_444
            | SCM_AV1_MAIN8
            | SCM_AV1_MAIN10
            | SCM_AV1_HIGH8_444;
        assert_eq!(capabilities.codec_mode_flags(), expected);
    }

    #[test]
    fn luma_limit_and_hdr_follow_the_hevc_mode() {
        let mut capabilities = VideoCapabilities {
            active_hevc_mode: 1,
            ..VideoCapabilities::default()
        };
        assert_eq!(capabilities.max_luma_pixels_hevc(), "0");
        assert!(!capabilities.hdr_supported());
        capabilities.active_hevc_mode = 2;
        assert_eq!(capabilities.max_luma_pixels_hevc(), "1869449984");
        assert!(!capabilities.hdr_supported());
        capabilities.active_hevc_mode = 3;
        assert!(capabilities.hdr_supported());
    }
}
