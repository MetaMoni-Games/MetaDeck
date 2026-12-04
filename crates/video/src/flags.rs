#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodecFlag {
    Passed,
    RefFramesRestrict,
    DynamicRange,
    Yuv444,
    DynamicRangeYuv444,
    VuiParameters,
}

impl CodecFlag {
    pub const ALL: [CodecFlag; 6] = [
        CodecFlag::Passed,
        CodecFlag::RefFramesRestrict,
        CodecFlag::DynamicRange,
        CodecFlag::Yuv444,
        CodecFlag::DynamicRangeYuv444,
        CodecFlag::VuiParameters,
    ];

    pub fn name(self) -> &'static str {
        match self {
            CodecFlag::Passed => "PASSED",
            CodecFlag::RefFramesRestrict => "REF_FRAMES_RESTRICT",
            CodecFlag::DynamicRange => "DYNAMIC_RANGE",
            CodecFlag::Yuv444 => "YUV444",
            CodecFlag::DynamicRangeYuv444 => "DYNAMIC_RANGE_YUV444",
            CodecFlag::VuiParameters => "VUI_PARAMETERS",
        }
    }

    fn bit(self) -> u8 {
        1 << (self as u8)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodecFlags(u8);

impl CodecFlags {
    pub fn set_all(&mut self) {
        self.0 = CodecFlag::ALL
            .iter()
            .fold(0, |bits, flag| bits | flag.bit());
    }

    pub fn reset(&mut self) {
        self.0 = 0;
    }

    pub fn get(self, flag: CodecFlag) -> bool {
        self.0 & flag.bit() != 0
    }

    pub fn put(&mut self, flag: CodecFlag, value: bool) {
        if value {
            self.0 |= flag.bit();
        } else {
            self.0 &= !flag.bit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_all_sets_every_flag_and_reset_clears_them() {
        let mut flags = CodecFlags::default();
        flags.set_all();
        for flag in CodecFlag::ALL {
            assert!(flags.get(flag), "{}", flag.name());
        }
        flags.reset();
        for flag in CodecFlag::ALL {
            assert!(!flags.get(flag), "{}", flag.name());
        }
    }

    #[test]
    fn put_touches_only_one_flag() {
        let mut flags = CodecFlags::default();
        flags.put(CodecFlag::Yuv444, true);
        assert!(flags.get(CodecFlag::Yuv444));
        assert!(!flags.get(CodecFlag::DynamicRange));
        flags.put(CodecFlag::Yuv444, false);
        assert!(!flags.get(CodecFlag::Yuv444));
    }

    #[test]
    fn flag_names_match_sunshine() {
        assert_eq!(CodecFlag::Passed.name(), "PASSED");
        assert_eq!(CodecFlag::RefFramesRestrict.name(), "REF_FRAMES_RESTRICT");
        assert_eq!(CodecFlag::DynamicRangeYuv444.name(), "DYNAMIC_RANGE_YUV444");
        assert_eq!(CodecFlag::VuiParameters.name(), "VUI_PARAMETERS");
    }
}
