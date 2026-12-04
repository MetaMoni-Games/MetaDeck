use meta_deck_nvenc::Codec;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EncoderKind {
    Nvenc,
    Amdvce,
}

impl EncoderKind {
    pub const PROBE_ORDER: [EncoderKind; 2] = [EncoderKind::Nvenc, EncoderKind::Amdvce];

    pub fn name(self) -> &'static str {
        match self {
            Self::Nvenc => "nvenc",
            Self::Amdvce => "amdvce",
        }
    }

    pub fn codec_name(self, codec: Codec) -> &'static str {
        match (self, codec) {
            (Self::Nvenc, Codec::H264) => "h264_nvenc",
            (Self::Nvenc, Codec::Hevc) => "hevc_nvenc",
            (Self::Nvenc, Codec::Av1) => "av1_nvenc",
            (Self::Amdvce, codec) => meta_deck_amf::codec_encoder_name(codec),
        }
    }

    pub fn h264_only(self) -> bool {
        false
    }

    pub fn ref_frames_invalidation(self) -> bool {
        self == Self::Nvenc
    }

    pub fn yuv444_support(self) -> bool {
        self == Self::Nvenc
    }

    pub fn async_teardown(self) -> bool {
        self == Self::Nvenc
    }

    pub fn always_reprobe(self) -> bool {
        false
    }

    pub fn checks_sps_vui(self) -> bool {
        self == Self::Amdvce
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_sunshine_encoder_tables() {
        assert_eq!(EncoderKind::Nvenc.name(), "nvenc");
        assert_eq!(EncoderKind::Amdvce.name(), "amdvce");
        assert_eq!(EncoderKind::Nvenc.codec_name(Codec::Hevc), "hevc_nvenc");
        assert_eq!(EncoderKind::Amdvce.codec_name(Codec::H264), "h264_amf");
        assert_eq!(EncoderKind::Amdvce.codec_name(Codec::Av1), "av1_amf");
    }

    #[test]
    fn flags_follow_the_sunshine_encoder_tables() {
        assert!(EncoderKind::Nvenc.ref_frames_invalidation());
        assert!(EncoderKind::Nvenc.yuv444_support());
        assert!(EncoderKind::Nvenc.async_teardown());
        assert!(!EncoderKind::Amdvce.ref_frames_invalidation());
        assert!(!EncoderKind::Amdvce.yuv444_support());
        assert!(!EncoderKind::Amdvce.async_teardown());
        assert_eq!(
            EncoderKind::PROBE_ORDER,
            [EncoderKind::Nvenc, EncoderKind::Amdvce]
        );
    }
}
