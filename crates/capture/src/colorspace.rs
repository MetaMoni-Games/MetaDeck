use tracing::error;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colorspace {
    Rec601,
    Rec709,
    Bt2020Sdr,
    Bt2020,
}

impl Colorspace {
    pub fn description(self) -> &'static str {
        match self {
            Colorspace::Rec601 => "SDR (Rec. 601)",
            Colorspace::Rec709 => "SDR (Rec. 709)",
            Colorspace::Bt2020Sdr => "SDR (Rec. 2020)",
            Colorspace::Bt2020 => "HDR (Rec. 2020 + SMPTE 2084 PQ)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SunshineColorspace {
    pub colorspace: Colorspace,
    pub full_range: bool,
    pub bit_depth: u32,
}

impl SunshineColorspace {
    pub fn is_hdr(&self) -> bool {
        self.colorspace == Colorspace::Bt2020
    }

    pub fn from_client_config(
        encoder_csc_mode: i32,
        dynamic_range: i32,
        hdr_display: bool,
    ) -> SunshineColorspace {
        let mut colorspace = if dynamic_range > 0 && hdr_display {
            Colorspace::Bt2020
        } else {
            match encoder_csc_mode >> 1 {
                0 => Colorspace::Rec601,
                1 => Colorspace::Rec709,
                2 => Colorspace::Bt2020Sdr,
                _ => {
                    error!("Unknown video colorspace in csc, falling back to Rec. 709");
                    Colorspace::Rec709
                }
            }
        };

        let full_range = (encoder_csc_mode & 0x1) != 0;

        let bit_depth = match dynamic_range {
            0 => 8,
            1 => 10,
            _ => {
                error!("Unknown dynamicRange value, falling back to 10-bit color depth");
                10
            }
        };

        if colorspace == Colorspace::Bt2020Sdr && bit_depth != 10 {
            error!("BT.2020 SDR colorspace expects 10-bit color depth, falling back to Rec. 709");
            colorspace = Colorspace::Rec709;
        }

        SunshineColorspace {
            colorspace,
            full_range,
            bit_depth,
        }
    }
}

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorVectors {
    pub color_vec_y: [f32; 4],
    pub color_vec_u: [f32; 4],
    pub color_vec_v: [f32; 4],
    pub range_y: [f32; 2],
    pub range_uv: [f32; 2],
}

impl ColorVectors {
    pub fn from_colorspace(colorspace: &SunshineColorspace, unorm_output: bool) -> ColorVectors {
        let bit_depth = if colorspace.bit_depth == 10 { 10 } else { 8 };
        generate_color_vectors(
            colorspace.colorspace,
            colorspace.full_range,
            bit_depth,
            unorm_output,
        )
    }

    pub fn to_bytes(&self) -> [u8; 64] {
        let mut bytes = [0u8; 64];
        let components = self
            .color_vec_y
            .iter()
            .chain(self.color_vec_u.iter())
            .chain(self.color_vec_v.iter())
            .chain(self.range_y.iter())
            .chain(self.range_uv.iter());
        for (index, component) in components.enumerate() {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&component.to_ne_bytes());
        }
        bytes
    }
}

fn generate_color_vectors(
    colorspace: Colorspace,
    full_range: bool,
    bit_depth: u32,
    unorm_output: bool,
) -> ColorVectors {
    let (kr, kb): (f64, f64) = match colorspace {
        Colorspace::Rec601 => (0.299, 0.114),
        Colorspace::Bt2020 | Colorspace::Bt2020Sdr => (0.2627, 0.0593),
        Colorspace::Rec709 => (0.2126, 0.0722),
    };
    let kg = 1.0 - kr - kb;

    let full_scale = f64::from((1u32 << bit_depth) - 1);
    let shift_scale = f64::from(1u32 << (bit_depth - 8));

    let (mut y_mult, mut y_add, mut uv_mult, mut uv_add): (f64, f64, f64, f64) = if full_range {
        (
            full_scale,
            0.0,
            full_scale,
            f64::from(1u32 << (bit_depth - 1)),
        )
    } else {
        (
            shift_scale * 219.0,
            shift_scale * 16.0,
            shift_scale * 224.0,
            shift_scale * 128.0,
        )
    };

    if unorm_output {
        y_mult /= full_scale;
        y_add /= full_scale;
        uv_mult /= full_scale;
        uv_add /= full_scale;
    } else {
        y_add += 0.5;
        uv_add += 0.5;
    }

    ColorVectors {
        color_vec_y: [
            (kr * y_mult) as f32,
            (kg * y_mult) as f32,
            (kb * y_mult) as f32,
            y_add as f32,
        ],
        color_vec_u: [
            (-0.5 * kr / (1.0 - kb) * uv_mult) as f32,
            (-0.5 * kg / (1.0 - kb) * uv_mult) as f32,
            (0.5 * uv_mult) as f32,
            uv_add as f32,
        ],
        color_vec_v: [
            (0.5 * uv_mult) as f32,
            (-0.5 * kg / (1.0 - kr) * uv_mult) as f32,
            (-0.5 * kb / (1.0 - kr) * uv_mult) as f32,
            uv_add as f32,
        ],
        range_y: [1.0, 0.0],
        range_uv: [1.0, 0.0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_row(actual: [f32; 4], expected: [f64; 4]) {
        for (index, (a, e)) in actual.iter().zip(expected.iter()).enumerate() {
            let tolerance = 1e-6 * e.abs().max(1.0);
            assert!(
                (f64::from(*a) - e).abs() <= tolerance,
                "component {index}: actual {a} expected {e}"
            );
        }
    }

    fn vectors(
        colorspace: Colorspace,
        full_range: bool,
        bit_depth: u32,
        unorm_output: bool,
    ) -> ColorVectors {
        ColorVectors::from_colorspace(
            &SunshineColorspace {
                colorspace,
                full_range,
                bit_depth,
            },
            unorm_output,
        )
    }

    #[test]
    fn rec709_limited_8bit_unorm_matches_reference_numbers() {
        let v = vectors(Colorspace::Rec709, false, 8, true);
        assert_row(
            v.color_vec_y,
            [
                0.18258588016033173,
                0.6142305731773376,
                0.062007058411836624,
                0.062745101749897,
            ],
        );
        assert_row(
            v.color_vec_u,
            [
                -0.10064373165369034,
                -0.3385719656944275,
                0.43921568989753723,
                0.501960813999176,
            ],
        );
        assert_row(
            v.color_vec_v,
            [
                0.43921568989753723,
                -0.39894217252731323,
                -0.040273524820804596,
                0.501960813999176,
            ],
        );
        assert_eq!(v.range_y, [1.0, 0.0]);
        assert_eq!(v.range_uv, [1.0, 0.0]);
    }

    #[test]
    fn rec709_full_8bit_unorm_matches_reference_numbers() {
        let v = vectors(Colorspace::Rec709, true, 8, true);
        assert_row(
            v.color_vec_y,
            [
                0.2125999927520752,
                0.7152000069618225,
                0.0722000002861023,
                0.0,
            ],
        );
        assert_row(
            v.color_vec_u,
            [
                -0.11457210779190063,
                -0.38542789220809937,
                0.5,
                0.501960813999176,
            ],
        );
        assert_row(
            v.color_vec_v,
            [
                0.5,
                -0.454152911901474,
                -0.0458470918238163,
                0.501960813999176,
            ],
        );
    }

    #[test]
    fn rec601_limited_8bit_unorm_matches_reference_numbers() {
        let v = vectors(Colorspace::Rec601, false, 8, true);
        assert_row(
            v.color_vec_y,
            [
                0.2567882239818573,
                0.5041294097900391,
                0.09790588170289993,
                0.062745101749897,
            ],
        );
        assert_row(
            v.color_vec_u,
            [
                -0.1482228934764862,
                -0.290992796421051,
                0.43921568989753723,
                0.501960813999176,
            ],
        );
        assert_row(
            v.color_vec_v,
            [
                0.43921568989753723,
                -0.36778831481933594,
                -0.0714273750782013,
                0.501960813999176,
            ],
        );
    }

    #[test]
    fn rec601_full_8bit_uint_has_rounding_offset() {
        let v = vectors(Colorspace::Rec601, true, 8, false);
        assert_row(
            v.color_vec_y,
            [
                76.24500274658203,
                149.68499755859375,
                29.06999969482422,
                0.5,
            ],
        );
        assert_row(
            v.color_vec_u,
            [-43.027652740478516, -84.47235107421875, 127.5, 128.5],
        );
        assert_row(
            v.color_vec_v,
            [127.5, -106.76533508300781, -20.734664916992188, 128.5],
        );
    }

    #[test]
    fn bt2020_limited_10bit_unorm_matches_reference_numbers() {
        let v = vectors(Colorspace::Bt2020, false, 10, true);
        assert_row(
            v.color_vec_y,
            [
                0.22495132684707642,
                0.5805747509002686,
                0.05077888444066048,
                0.06256109476089478,
            ],
        );
        assert_row(
            v.color_vec_u,
            [
                -0.12229573726654053,
                -0.3156319260597229,
                0.4379276633262634,
                0.5004887580871582,
            ],
        );
        assert_row(
            v.color_vec_v,
            [
                0.4379276633262634,
                -0.40270575881004333,
                -0.03522190451622009,
                0.5004887580871582,
            ],
        );
    }

    #[test]
    fn bt2020_full_10bit_uint_matches_reference_numbers() {
        let v = vectors(Colorspace::Bt2020, true, 10, false);
        assert_row(
            v.color_vec_y,
            [268.7420959472656, 693.593994140625, 60.66389846801758, 0.5],
        );
        assert_row(
            v.color_vec_u,
            [-142.841552734375, -368.658447265625, 511.5, 512.5],
        );
        assert_row(
            v.color_vec_v,
            [511.5, -470.36077880859375, -41.139225006103516, 512.5],
        );
    }

    #[test]
    fn bt2020_sdr_uses_the_same_vectors_as_bt2020() {
        for full_range in [false, true] {
            for unorm_output in [false, true] {
                assert_eq!(
                    vectors(Colorspace::Bt2020Sdr, full_range, 10, unorm_output),
                    vectors(Colorspace::Bt2020, full_range, 10, unorm_output)
                );
            }
        }
    }

    #[test]
    fn unsupported_bit_depth_selects_the_8bit_entry() {
        assert_eq!(
            vectors(Colorspace::Rec709, false, 12, true),
            vectors(Colorspace::Rec709, false, 8, true)
        );
    }

    #[test]
    fn rows_have_the_structure_of_a_luma_chroma_matrix() {
        for colorspace in [Colorspace::Rec601, Colorspace::Rec709, Colorspace::Bt2020] {
            for full_range in [false, true] {
                for bit_depth in [8, 10] {
                    let v = vectors(colorspace, full_range, bit_depth, true);
                    let u_sum: f32 = v.color_vec_u[..3].iter().sum();
                    let v_sum: f32 = v.color_vec_v[..3].iter().sum();
                    assert!(u_sum.abs() < 1e-6, "u row sum {u_sum}");
                    assert!(v_sum.abs() < 1e-6, "v row sum {v_sum}");
                    let y_sum: f32 = v.color_vec_y[..3].iter().sum();
                    let scale = if full_range {
                        1.0
                    } else if bit_depth == 8 {
                        219.0 / 255.0
                    } else {
                        876.0 / 1023.0
                    };
                    assert!(
                        (y_sum - scale).abs() < 1e-5,
                        "y row sum {y_sum} scale {scale}"
                    );
                }
            }
        }
    }

    #[test]
    fn color_vectors_are_64_bytes() {
        let v = vectors(Colorspace::Rec709, false, 8, true);
        assert_eq!(std::mem::size_of::<ColorVectors>(), 64);
        assert_eq!(std::mem::align_of::<ColorVectors>(), 16);
        let bytes = v.to_bytes();
        assert_eq!(&bytes[..4], &v.color_vec_y[0].to_ne_bytes());
        assert_eq!(&bytes[48..52], &v.range_y[0].to_ne_bytes());
        assert_eq!(&bytes[60..64], &v.range_uv[1].to_ne_bytes());
    }

    #[test]
    fn client_config_selects_colorspace_range_and_depth() {
        let cases: [(i32, i32, bool, Colorspace, bool, u32); 8] = [
            (0, 0, false, Colorspace::Rec601, false, 8),
            (1, 0, false, Colorspace::Rec601, true, 8),
            (2, 0, false, Colorspace::Rec709, false, 8),
            (3, 0, true, Colorspace::Rec709, true, 8),
            (4, 1, false, Colorspace::Bt2020Sdr, false, 10),
            (5, 1, false, Colorspace::Bt2020Sdr, true, 10),
            (5, 1, true, Colorspace::Bt2020, true, 10),
            (2, 1, true, Colorspace::Bt2020, false, 10),
        ];
        for (csc, dynamic_range, hdr_display, colorspace, full_range, bit_depth) in cases {
            let result = SunshineColorspace::from_client_config(csc, dynamic_range, hdr_display);
            assert_eq!(
                result,
                SunshineColorspace {
                    colorspace,
                    full_range,
                    bit_depth
                },
                "csc {csc} dynamic_range {dynamic_range} hdr_display {hdr_display}"
            );
        }
    }

    #[test]
    fn client_config_falls_back_to_rec709_for_unknown_or_inconsistent_input() {
        assert_eq!(
            SunshineColorspace::from_client_config(8, 0, false).colorspace,
            Colorspace::Rec709
        );
        assert_eq!(
            SunshineColorspace::from_client_config(4, 0, false).colorspace,
            Colorspace::Rec709
        );
        assert_eq!(
            SunshineColorspace::from_client_config(2, 7, false).bit_depth,
            10
        );
    }

    #[test]
    fn only_bt2020_is_hdr() {
        for (colorspace, hdr) in [
            (Colorspace::Rec601, false),
            (Colorspace::Rec709, false),
            (Colorspace::Bt2020Sdr, false),
            (Colorspace::Bt2020, true),
        ] {
            let value = SunshineColorspace {
                colorspace,
                full_range: false,
                bit_depth: 10,
            };
            assert_eq!(value.is_hdr(), hdr);
        }
    }

    #[test]
    fn descriptions_match_sunshine_labels() {
        assert_eq!(Colorspace::Rec601.description(), "SDR (Rec. 601)");
        assert_eq!(Colorspace::Rec709.description(), "SDR (Rec. 709)");
        assert_eq!(Colorspace::Bt2020Sdr.description(), "SDR (Rec. 2020)");
        assert_eq!(
            Colorspace::Bt2020.description(),
            "HDR (Rec. 2020 + SMPTE 2084 PQ)"
        );
    }
}
