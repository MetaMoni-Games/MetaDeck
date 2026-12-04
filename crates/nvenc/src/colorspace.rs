use meta_deck_codec::{Colorspace, ColorspaceKind};

use crate::bindings::{
    NV_ENC_VUI_COLOR_PRIMARIES, NV_ENC_VUI_MATRIX_COEFFS, NV_ENC_VUI_TRANSFER_CHARACTERISTIC,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NvencColorspace {
    pub primaries: NV_ENC_VUI_COLOR_PRIMARIES,
    pub transfer_function: NV_ENC_VUI_TRANSFER_CHARACTERISTIC,
    pub matrix: NV_ENC_VUI_MATRIX_COEFFS,
    pub full_range: bool,
}

pub(crate) fn nvenc_colorspace(colorspace: &Colorspace) -> NvencColorspace {
    let (primaries, transfer_function, matrix) = match colorspace.kind {
        ColorspaceKind::Rec601 => (
            NV_ENC_VUI_COLOR_PRIMARIES::NV_ENC_VUI_COLOR_PRIMARIES_SMPTE170M,
            NV_ENC_VUI_TRANSFER_CHARACTERISTIC::NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SMPTE170M,
            NV_ENC_VUI_MATRIX_COEFFS::NV_ENC_VUI_MATRIX_COEFFS_SMPTE170M,
        ),
        ColorspaceKind::Rec709 => (
            NV_ENC_VUI_COLOR_PRIMARIES::NV_ENC_VUI_COLOR_PRIMARIES_BT709,
            NV_ENC_VUI_TRANSFER_CHARACTERISTIC::NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709,
            NV_ENC_VUI_MATRIX_COEFFS::NV_ENC_VUI_MATRIX_COEFFS_BT709,
        ),
        ColorspaceKind::Bt2020Sdr => (
            NV_ENC_VUI_COLOR_PRIMARIES::NV_ENC_VUI_COLOR_PRIMARIES_BT2020,
            NV_ENC_VUI_TRANSFER_CHARACTERISTIC::NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT2020_10,
            NV_ENC_VUI_MATRIX_COEFFS::NV_ENC_VUI_MATRIX_COEFFS_BT2020_NCL,
        ),
        ColorspaceKind::Bt2020Hdr => (
            NV_ENC_VUI_COLOR_PRIMARIES::NV_ENC_VUI_COLOR_PRIMARIES_BT2020,
            NV_ENC_VUI_TRANSFER_CHARACTERISTIC::NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SMPTE2084,
            NV_ENC_VUI_MATRIX_COEFFS::NV_ENC_VUI_MATRIX_COEFFS_BT2020_NCL,
        ),
    };

    NvencColorspace {
        primaries,
        transfer_function,
        matrix,
        full_range: colorspace.full_range,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vui_values_follow_sunshine_mapping() {
        let rec709 = nvenc_colorspace(&Colorspace {
            kind: ColorspaceKind::Rec709,
            full_range: true,
            bit_depth: 8,
        });
        assert_eq!(
            rec709.primaries,
            NV_ENC_VUI_COLOR_PRIMARIES::NV_ENC_VUI_COLOR_PRIMARIES_BT709
        );
        assert_eq!(
            rec709.transfer_function,
            NV_ENC_VUI_TRANSFER_CHARACTERISTIC::NV_ENC_VUI_TRANSFER_CHARACTERISTIC_BT709
        );
        assert_eq!(
            rec709.matrix,
            NV_ENC_VUI_MATRIX_COEFFS::NV_ENC_VUI_MATRIX_COEFFS_BT709
        );
        assert!(rec709.full_range);

        let hdr = nvenc_colorspace(&Colorspace {
            kind: ColorspaceKind::Bt2020Hdr,
            full_range: false,
            bit_depth: 10,
        });
        assert_eq!(
            hdr.primaries,
            NV_ENC_VUI_COLOR_PRIMARIES::NV_ENC_VUI_COLOR_PRIMARIES_BT2020
        );
        assert_eq!(
            hdr.transfer_function,
            NV_ENC_VUI_TRANSFER_CHARACTERISTIC::NV_ENC_VUI_TRANSFER_CHARACTERISTIC_SMPTE2084
        );
        assert_eq!(
            hdr.matrix,
            NV_ENC_VUI_MATRIX_COEFFS::NV_ENC_VUI_MATRIX_COEFFS_BT2020_NCL
        );
    }
}
