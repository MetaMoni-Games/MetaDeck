use crate::output_format::{Fp16Transfer, OutputFormat};
use crate::shaders::ShaderId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelShaders {
    pub standard: ShaderId,
    pub fp16: ShaderId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaneShaders {
    pub vertex: ShaderId,
    pub pixel: PixelShaders,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShaderPlan {
    pub y_or_yuv: PlaneShaders,
    pub uv: Option<PlaneShaders>,
}

fn fp16_pixel_shader(
    transfer: Fp16Transfer,
    gamma_encoded: ShaderId,
    linear: ShaderId,
    perceptual_quantizer: ShaderId,
) -> ShaderId {
    match transfer {
        Fp16Transfer::GammaEncoded => gamma_encoded,
        Fp16Transfer::PerceptualQuantizer => perceptual_quantizer,
        Fp16Transfer::Linear => linear,
    }
}

impl ShaderPlan {
    pub fn select(format: OutputFormat, downscaling: bool, transfer: Fp16Transfer) -> ShaderPlan {
        match format {
            OutputFormat::Nv12 => ShaderPlan {
                y_or_yuv: PlaneShaders {
                    vertex: ShaderId::ConvertYuv420PlanarYVs,
                    pixel: PixelShaders {
                        standard: ShaderId::ConvertYuv420PlanarYPs,
                        fp16: fp16_pixel_shader(
                            transfer,
                            ShaderId::ConvertYuv420PlanarYPs,
                            ShaderId::ConvertYuv420PlanarYPsLinear,
                            ShaderId::ConvertYuv420PlanarYPsLinear,
                        ),
                    },
                },
                uv: Some(if downscaling {
                    PlaneShaders {
                        vertex: ShaderId::ConvertYuv420PackedUvType0sVs,
                        pixel: PixelShaders {
                            standard: ShaderId::ConvertYuv420PackedUvType0sPs,
                            fp16: fp16_pixel_shader(
                                transfer,
                                ShaderId::ConvertYuv420PackedUvType0sPs,
                                ShaderId::ConvertYuv420PackedUvType0sPsLinear,
                                ShaderId::ConvertYuv420PackedUvType0sPsLinear,
                            ),
                        },
                    }
                } else {
                    PlaneShaders {
                        vertex: ShaderId::ConvertYuv420PackedUvType0Vs,
                        pixel: PixelShaders {
                            standard: ShaderId::ConvertYuv420PackedUvType0Ps,
                            fp16: fp16_pixel_shader(
                                transfer,
                                ShaderId::ConvertYuv420PackedUvType0Ps,
                                ShaderId::ConvertYuv420PackedUvType0PsLinear,
                                ShaderId::ConvertYuv420PackedUvType0PsLinear,
                            ),
                        },
                    }
                }),
            },

            OutputFormat::P010 => ShaderPlan {
                y_or_yuv: PlaneShaders {
                    vertex: ShaderId::ConvertYuv420PlanarYVs,
                    pixel: PixelShaders {
                        standard: ShaderId::ConvertYuv420PlanarYPs,
                        fp16: fp16_pixel_shader(
                            transfer,
                            ShaderId::ConvertYuv420PlanarYPs,
                            ShaderId::ConvertYuv420PlanarYPsLinear,
                            ShaderId::ConvertYuv420PlanarYPsPerceptualQuantizer,
                        ),
                    },
                },
                uv: Some(if downscaling {
                    PlaneShaders {
                        vertex: ShaderId::ConvertYuv420PackedUvType0sVs,
                        pixel: PixelShaders {
                            standard: ShaderId::ConvertYuv420PackedUvType0sPs,
                            fp16: fp16_pixel_shader(
                                transfer,
                                ShaderId::ConvertYuv420PackedUvType0sPs,
                                ShaderId::ConvertYuv420PackedUvType0sPsLinear,
                                ShaderId::ConvertYuv420PackedUvType0sPsPerceptualQuantizer,
                            ),
                        },
                    }
                } else {
                    PlaneShaders {
                        vertex: ShaderId::ConvertYuv420PackedUvType0Vs,
                        pixel: PixelShaders {
                            standard: ShaderId::ConvertYuv420PackedUvType0Ps,
                            fp16: fp16_pixel_shader(
                                transfer,
                                ShaderId::ConvertYuv420PackedUvType0Ps,
                                ShaderId::ConvertYuv420PackedUvType0PsLinear,
                                ShaderId::ConvertYuv420PackedUvType0PsPerceptualQuantizer,
                            ),
                        },
                    }
                }),
            },

            OutputFormat::Yuv444Planar16 => ShaderPlan {
                y_or_yuv: PlaneShaders {
                    vertex: ShaderId::ConvertYuv444PlanarVs,
                    pixel: PixelShaders {
                        standard: ShaderId::ConvertYuv444PlanarPs,
                        fp16: fp16_pixel_shader(
                            transfer,
                            ShaderId::ConvertYuv444PlanarPs,
                            ShaderId::ConvertYuv444PlanarPsLinear,
                            ShaderId::ConvertYuv444PlanarPsPerceptualQuantizer,
                        ),
                    },
                },
                uv: None,
            },

            OutputFormat::Ayuv => ShaderPlan {
                y_or_yuv: PlaneShaders {
                    vertex: ShaderId::ConvertYuv444PackedVs,
                    pixel: PixelShaders {
                        standard: ShaderId::ConvertYuv444PackedAyuvPs,
                        fp16: fp16_pixel_shader(
                            transfer,
                            ShaderId::ConvertYuv444PackedAyuvPs,
                            ShaderId::ConvertYuv444PackedAyuvPsLinear,
                            ShaderId::ConvertYuv444PackedAyuvPsLinear,
                        ),
                    },
                },
                uv: None,
            },

            OutputFormat::Y410 => ShaderPlan {
                y_or_yuv: PlaneShaders {
                    vertex: ShaderId::ConvertYuv444PackedVs,
                    pixel: PixelShaders {
                        standard: ShaderId::ConvertYuv444PackedY410Ps,
                        fp16: fp16_pixel_shader(
                            transfer,
                            ShaderId::ConvertYuv444PackedY410Ps,
                            ShaderId::ConvertYuv444PackedY410PsLinear,
                            ShaderId::ConvertYuv444PackedY410PsPerceptualQuantizer,
                        ),
                    },
                },
                uv: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaders::ShaderStage;

    #[test]
    fn nv12_linear_downscale_uses_scaled_uv_shaders() {
        let plan = ShaderPlan::select(OutputFormat::Nv12, true, Fp16Transfer::Linear);
        assert_eq!(plan.y_or_yuv.vertex, ShaderId::ConvertYuv420PlanarYVs);
        assert_eq!(
            plan.y_or_yuv.pixel.standard,
            ShaderId::ConvertYuv420PlanarYPs
        );
        assert_eq!(
            plan.y_or_yuv.pixel.fp16,
            ShaderId::ConvertYuv420PlanarYPsLinear
        );
        let uv = plan.uv.expect("NV12 has a UV plane");
        assert_eq!(uv.vertex, ShaderId::ConvertYuv420PackedUvType0sVs);
        assert_eq!(uv.pixel.standard, ShaderId::ConvertYuv420PackedUvType0sPs);
        assert_eq!(uv.pixel.fp16, ShaderId::ConvertYuv420PackedUvType0sPsLinear);
    }

    #[test]
    fn nv12_without_downscale_uses_unscaled_uv_shaders() {
        let plan = ShaderPlan::select(OutputFormat::Nv12, false, Fp16Transfer::Linear);
        let uv = plan.uv.expect("NV12 has a UV plane");
        assert_eq!(uv.vertex, ShaderId::ConvertYuv420PackedUvType0Vs);
        assert_eq!(uv.pixel.standard, ShaderId::ConvertYuv420PackedUvType0Ps);
        assert_eq!(uv.pixel.fp16, ShaderId::ConvertYuv420PackedUvType0PsLinear);
    }

    #[test]
    fn p010_with_pq_transfer_uses_pq_fp16_shaders() {
        let plan = ShaderPlan::select(OutputFormat::P010, true, Fp16Transfer::PerceptualQuantizer);
        assert_eq!(
            plan.y_or_yuv.pixel.fp16,
            ShaderId::ConvertYuv420PlanarYPsPerceptualQuantizer
        );
        let uv = plan.uv.expect("P010 has a UV plane");
        assert_eq!(
            uv.pixel.fp16,
            ShaderId::ConvertYuv420PackedUvType0sPsPerceptualQuantizer
        );
        assert_eq!(uv.pixel.standard, ShaderId::ConvertYuv420PackedUvType0sPs);
    }

    #[test]
    fn gamma_encoded_transfer_reuses_the_standard_pixel_shader() {
        for format in [
            OutputFormat::Nv12,
            OutputFormat::P010,
            OutputFormat::Ayuv,
            OutputFormat::Y410,
            OutputFormat::Yuv444Planar16,
        ] {
            let plan = ShaderPlan::select(format, false, Fp16Transfer::GammaEncoded);
            assert_eq!(plan.y_or_yuv.pixel.fp16, plan.y_or_yuv.pixel.standard);
            if let Some(uv) = plan.uv {
                assert_eq!(uv.pixel.fp16, uv.pixel.standard);
            }
        }
    }

    #[test]
    fn planar_444_selects_the_viewport_array_vertex_shader() {
        let plan = ShaderPlan::select(
            OutputFormat::Yuv444Planar16,
            false,
            Fp16Transfer::PerceptualQuantizer,
        );
        assert_eq!(plan.y_or_yuv.vertex, ShaderId::ConvertYuv444PlanarVs);
        assert_eq!(
            plan.y_or_yuv.pixel.standard,
            ShaderId::ConvertYuv444PlanarPs
        );
        assert_eq!(
            plan.y_or_yuv.pixel.fp16,
            ShaderId::ConvertYuv444PlanarPsPerceptualQuantizer
        );
        assert!(plan.uv.is_none());
    }

    #[test]
    fn packed_444_formats_share_the_packed_vertex_shader() {
        let ayuv = ShaderPlan::select(OutputFormat::Ayuv, false, Fp16Transfer::Linear);
        let y410 = ShaderPlan::select(OutputFormat::Y410, false, Fp16Transfer::Linear);
        assert_eq!(ayuv.y_or_yuv.vertex, ShaderId::ConvertYuv444PackedVs);
        assert_eq!(y410.y_or_yuv.vertex, ShaderId::ConvertYuv444PackedVs);
        assert_eq!(
            ayuv.y_or_yuv.pixel.fp16,
            ShaderId::ConvertYuv444PackedAyuvPsLinear
        );
        assert_eq!(
            y410.y_or_yuv.pixel.fp16,
            ShaderId::ConvertYuv444PackedY410PsLinear
        );
    }

    #[test]
    fn plans_only_name_shaders_of_the_matching_stage() {
        for format in [
            OutputFormat::Nv12,
            OutputFormat::P010,
            OutputFormat::Ayuv,
            OutputFormat::Y410,
            OutputFormat::Yuv444Planar16,
        ] {
            for downscaling in [false, true] {
                for transfer in [
                    Fp16Transfer::Linear,
                    Fp16Transfer::PerceptualQuantizer,
                    Fp16Transfer::GammaEncoded,
                ] {
                    let plan = ShaderPlan::select(format, downscaling, transfer);
                    let planes = std::iter::once(plan.y_or_yuv).chain(plan.uv);
                    for plane in planes {
                        assert_eq!(plane.vertex.stage(), ShaderStage::Vertex);
                        assert_eq!(plane.pixel.standard.stage(), ShaderStage::Pixel);
                        assert_eq!(plane.pixel.fp16.stage(), ShaderStage::Pixel);
                    }
                }
            }
        }
    }
}
