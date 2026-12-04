use tracing::{info, warn};
use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
use windows::Win32::Graphics::Dxgi::{DXGI_OUTPUT_DESC1, IDXGIOutput, IDXGIOutput6};
use windows::core::Interface;

use crate::dxgi_names::colorspace_type_to_string;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChromaticityPoint {
    pub x: u16,
    pub y: u16,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HdrMetadata {
    pub display_primaries: [ChromaticityPoint; 3],
    pub white_point: ChromaticityPoint,
    pub max_display_luminance: u16,
    pub min_display_luminance: u16,
    pub max_content_light_level: u16,
    pub max_frame_average_light_level: u16,
    pub max_full_frame_luminance: u16,
}

const RED_PRIMARY: [f32; 2] = [0.708, 0.292];
const GREEN_PRIMARY: [f32; 2] = [0.170, 0.797];
const BLUE_PRIMARY: [f32; 2] = [0.131, 0.046];
const WHITE_POINT: [f32; 2] = [0.3127, 0.3290];

impl HdrMetadata {
    pub fn from_output_desc(
        max_luminance: f32,
        min_luminance: f32,
        max_full_frame: f32,
    ) -> HdrMetadata {
        let point = |value: [f32; 2]| ChromaticityPoint {
            x: (value[0] * 50000.0) as u16,
            y: (value[1] * 50000.0) as u16,
        };

        HdrMetadata {
            display_primaries: [
                point(RED_PRIMARY),
                point(GREEN_PRIMARY),
                point(BLUE_PRIMARY),
            ],
            white_point: point(WHITE_POINT),
            max_display_luminance: max_luminance as u16,
            min_display_luminance: (min_luminance * 10000.0) as u16,
            max_content_light_level: 0,
            max_frame_average_light_level: 0,
            max_full_frame_luminance: max_full_frame as u16,
        }
    }
}

pub(crate) fn output_desc1(output: &IDXGIOutput) -> Option<DXGI_OUTPUT_DESC1> {
    let output6 = match output.cast::<IDXGIOutput6>() {
        Ok(output6) => output6,
        Err(_) => {
            warn!("Failed to query IDXGIOutput6 from the output");
            return None;
        }
    };
    unsafe { output6.GetDesc1() }.ok()
}

pub fn output_is_hdr(output: &IDXGIOutput) -> bool {
    match output_desc1(output) {
        Some(desc1) => desc1.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
        None => false,
    }
}

pub fn output_hdr_metadata(output: &IDXGIOutput) -> Option<HdrMetadata> {
    let desc1 = output_desc1(output)?;
    Some(HdrMetadata::from_output_desc(
        desc1.MaxLuminance,
        desc1.MinLuminance,
        desc1.MaxFullFrameLuminance,
    ))
}

pub fn log_output_colorspace(output: &IDXGIOutput) {
    let Ok(output6) = output.cast::<IDXGIOutput6>() else {
        return;
    };
    let Ok(desc1) = (unsafe { output6.GetDesc1() }) else {
        return;
    };

    info!(
        "\nColorspace         : {}\nBits Per Color     : {}\nRed Primary        : [{},{}]\nGreen Primary      : [{},{}]\nBlue Primary       : [{},{}]\nWhite Point        : [{},{}]\nMin Luminance      : {} nits\nMax Luminance      : {} nits\nMax Full Luminance : {} nits",
        colorspace_type_to_string(desc1.ColorSpace),
        desc1.BitsPerColor,
        desc1.RedPrimary[0],
        desc1.RedPrimary[1],
        desc1.GreenPrimary[0],
        desc1.GreenPrimary[1],
        desc1.BluePrimary[0],
        desc1.BluePrimary[1],
        desc1.WhitePoint[0],
        desc1.WhitePoint[1],
        desc1.MinLuminance,
        desc1.MaxLuminance,
        desc1.MaxFullFrameLuminance,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_uses_rec2020_primaries_normalised_to_50000() {
        let metadata = HdrMetadata::from_output_desc(1000.0, 0.005, 800.0);
        assert_eq!(
            metadata.display_primaries[0],
            ChromaticityPoint { x: 35400, y: 14600 }
        );
        assert_eq!(
            metadata.display_primaries[1],
            ChromaticityPoint { x: 8500, y: 39850 }
        );
        assert_eq!(
            metadata.display_primaries[2],
            ChromaticityPoint { x: 6550, y: 2300 }
        );
        assert_eq!(
            metadata.white_point,
            ChromaticityPoint { x: 15635, y: 16450 }
        );
    }

    #[test]
    fn luminance_fields_follow_sunshine_scaling() {
        let metadata = HdrMetadata::from_output_desc(1000.5, 0.005, 800.9);
        assert_eq!(metadata.max_display_luminance, 1000);
        assert_eq!(metadata.min_display_luminance, 50);
        assert_eq!(metadata.max_full_frame_luminance, 800);
        assert_eq!(metadata.max_content_light_level, 0);
        assert_eq!(metadata.max_frame_average_light_level, 0);
    }
}
