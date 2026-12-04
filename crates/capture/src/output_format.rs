use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_AYUV, DXGI_FORMAT_NV12, DXGI_FORMAT_P010, DXGI_FORMAT_R16_UINT,
    DXGI_FORMAT_Y410,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OutputFormat {
    Nv12,
    P010,
    Ayuv,
    Y410,
    Yuv444Planar16,
}

impl OutputFormat {
    pub fn dxgi_format(self) -> DXGI_FORMAT {
        match self {
            OutputFormat::Nv12 => DXGI_FORMAT_NV12,
            OutputFormat::P010 => DXGI_FORMAT_P010,
            OutputFormat::Ayuv => DXGI_FORMAT_AYUV,
            OutputFormat::Y410 => DXGI_FORMAT_Y410,
            OutputFormat::Yuv444Planar16 => DXGI_FORMAT_R16_UINT,
        }
    }

    pub fn from_dxgi_format(format: DXGI_FORMAT) -> Option<OutputFormat> {
        match format {
            DXGI_FORMAT_NV12 => Some(OutputFormat::Nv12),
            DXGI_FORMAT_P010 => Some(OutputFormat::P010),
            DXGI_FORMAT_AYUV => Some(OutputFormat::Ayuv),
            DXGI_FORMAT_Y410 => Some(OutputFormat::Y410),
            DXGI_FORMAT_R16_UINT => Some(OutputFormat::Yuv444Planar16),
            _ => None,
        }
    }

    pub fn has_uv_plane(self) -> bool {
        matches!(self, OutputFormat::Nv12 | OutputFormat::P010)
    }

    pub fn uses_unorm_color_vectors(self) -> bool {
        !matches!(
            self,
            OutputFormat::Ayuv | OutputFormat::Yuv444Planar16 | OutputFormat::Y410
        )
    }

    pub fn has_pq_shaders(self) -> bool {
        matches!(
            self,
            OutputFormat::P010 | OutputFormat::Yuv444Planar16 | OutputFormat::Y410
        )
    }

    pub fn planar_viewport_count(self) -> u32 {
        if self == OutputFormat::Yuv444Planar16 {
            3
        } else {
            1
        }
    }

    pub fn texture_height(self, output_height: u32) -> u32 {
        output_height * self.planar_viewport_count()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fp16Transfer {
    Linear,
    PerceptualQuantizer,
    GammaEncoded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fp16Policy {
    pub hdr_display: bool,
    pub gamma_encoded_sdr: bool,
}

impl Fp16Policy {
    pub fn select_transfer(self, format: OutputFormat) -> Fp16Transfer {
        if self.hdr_display {
            return if format.has_pq_shaders() {
                Fp16Transfer::PerceptualQuantizer
            } else {
                Fp16Transfer::Linear
            };
        }

        if self.gamma_encoded_sdr {
            Fp16Transfer::GammaEncoded
        } else {
            Fp16Transfer::Linear
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [OutputFormat; 5] = [
        OutputFormat::Nv12,
        OutputFormat::P010,
        OutputFormat::Ayuv,
        OutputFormat::Y410,
        OutputFormat::Yuv444Planar16,
    ];

    #[test]
    fn dxgi_format_round_trips() {
        for format in ALL {
            assert_eq!(
                OutputFormat::from_dxgi_format(format.dxgi_format()),
                Some(format)
            );
        }
        assert_eq!(OutputFormat::from_dxgi_format(DXGI_FORMAT(0)), None);
    }

    #[test]
    fn hdr_display_uses_pq_only_where_sunshine_has_pq_shaders() {
        let policy = Fp16Policy {
            hdr_display: true,
            gamma_encoded_sdr: false,
        };
        assert_eq!(
            policy.select_transfer(OutputFormat::Nv12),
            Fp16Transfer::Linear
        );
        assert_eq!(
            policy.select_transfer(OutputFormat::Ayuv),
            Fp16Transfer::Linear
        );
        assert_eq!(
            policy.select_transfer(OutputFormat::P010),
            Fp16Transfer::PerceptualQuantizer
        );
        assert_eq!(
            policy.select_transfer(OutputFormat::Y410),
            Fp16Transfer::PerceptualQuantizer
        );
        assert_eq!(
            policy.select_transfer(OutputFormat::Yuv444Planar16),
            Fp16Transfer::PerceptualQuantizer
        );
    }

    #[test]
    fn hdr_display_ignores_gamma_encoded_option() {
        let policy = Fp16Policy {
            hdr_display: true,
            gamma_encoded_sdr: true,
        };
        assert_eq!(
            policy.select_transfer(OutputFormat::Nv12),
            Fp16Transfer::Linear
        );
        assert_eq!(
            policy.select_transfer(OutputFormat::P010),
            Fp16Transfer::PerceptualQuantizer
        );
    }

    #[test]
    fn sdr_display_is_linear_unless_gamma_encoded_option_is_set() {
        for format in ALL {
            let linear = Fp16Policy {
                hdr_display: false,
                gamma_encoded_sdr: false,
            };
            let gamma = Fp16Policy {
                hdr_display: false,
                gamma_encoded_sdr: true,
            };
            assert_eq!(linear.select_transfer(format), Fp16Transfer::Linear);
            assert_eq!(gamma.select_transfer(format), Fp16Transfer::GammaEncoded);
        }
    }

    #[test]
    fn only_the_integer_formats_use_non_unorm_vectors() {
        assert!(OutputFormat::Nv12.uses_unorm_color_vectors());
        assert!(OutputFormat::P010.uses_unorm_color_vectors());
        assert!(!OutputFormat::Ayuv.uses_unorm_color_vectors());
        assert!(!OutputFormat::Y410.uses_unorm_color_vectors());
        assert!(!OutputFormat::Yuv444Planar16.uses_unorm_color_vectors());
    }

    #[test]
    fn planar_format_stacks_three_planes() {
        assert_eq!(OutputFormat::Yuv444Planar16.texture_height(1080), 3240);
        assert_eq!(OutputFormat::Nv12.texture_height(1080), 1080);
        assert!(OutputFormat::Nv12.has_uv_plane());
        assert!(!OutputFormat::Ayuv.has_uv_plane());
    }
}
