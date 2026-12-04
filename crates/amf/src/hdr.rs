use crate::ffi::AmfHdrMetadata;

const CHROMA_DEN: u32 = 50000;
const LUMA_DEN: u32 = 10000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HdrInput {
    pub display_primaries: [[u16; 2]; 3],
    pub white_point: [u16; 2],
    pub max_display_luminance: u16,
    pub min_display_luminance: u16,
    pub max_content_light_level: u16,
    pub max_frame_average_light_level: u16,
}

fn rational(num: u32, den: u32) -> f64 {
    f64::from(num) / f64::from(den)
}

fn chroma(value: u16) -> u16 {
    let scaled = (f64::from(CHROMA_DEN) * rational(u32::from(value), CHROMA_DEN)) as u16;
    scaled.min(CHROMA_DEN as u16)
}

pub(crate) fn amf_hdr_metadata(input: &HdrInput) -> AmfHdrMetadata {
    let mut metadata = AmfHdrMetadata::default();

    let has_luminance = input.max_display_luminance != 0;
    let has_primaries = input.display_primaries[0][0] != 0;
    if has_luminance {
        metadata.max_mastering_luminance =
            (f64::from(LUMA_DEN) * rational(u32::from(input.max_display_luminance), 1)) as u32;
        metadata.min_mastering_luminance = ((f64::from(LUMA_DEN)
            * rational(u32::from(input.min_display_luminance), LUMA_DEN))
            as u32)
            .min(metadata.max_mastering_luminance);
    }
    if has_primaries {
        metadata.red_primary = input.display_primaries[0].map(chroma);
        metadata.green_primary = input.display_primaries[1].map(chroma);
        metadata.blue_primary = input.display_primaries[2].map(chroma);
        metadata.white_point = input.white_point.map(chroma);
    }
    if input.max_content_light_level != 0 || input.max_frame_average_light_level != 0 {
        metadata.max_content_light_level = input.max_content_light_level;
        metadata.max_frame_average_light_level = input.max_frame_average_light_level;
    }
    metadata
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> HdrInput {
        HdrInput {
            display_primaries: [[35400, 14600], [8500, 39850], [6550, 2300]],
            white_point: [15635, 16450],
            max_display_luminance: 1000,
            min_display_luminance: 50,
            max_content_light_level: 1000,
            max_frame_average_light_level: 400,
        }
    }

    #[test]
    fn converts_like_ffmpeg_hwcontext_amf() {
        let metadata = amf_hdr_metadata(&input());
        assert_eq!(metadata.max_mastering_luminance, 10_000_000);
        assert_eq!(metadata.min_mastering_luminance, 50);
        assert_eq!(metadata.red_primary, [35400, 14599]);
        assert_eq!(metadata.green_primary, [8500, 39850]);
        assert_eq!(metadata.blue_primary, [6550, 2300]);
        assert_eq!(metadata.white_point, [15634, 16450]);
        assert_eq!(metadata.max_content_light_level, 1000);
        assert_eq!(metadata.max_frame_average_light_level, 400);
    }

    #[test]
    fn missing_parts_stay_zero() {
        let mut value = input();
        value.max_display_luminance = 0;
        value.display_primaries[0][0] = 0;
        value.max_content_light_level = 0;
        value.max_frame_average_light_level = 0;
        assert_eq!(amf_hdr_metadata(&value), AmfHdrMetadata::default());
    }
}
