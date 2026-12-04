use meta_deck_codec::{Codec, VideoConfig};

use crate::constants::{
    AMF_COLOR_BIT_DEPTH_UNDEFINED, AMF_LEVEL_5_1, AMF_LEVEL_5_2,
    AMF_VIDEO_ENCODER_AV1_ALIGNMENT_MODE_NO_RESTRICTIONS,
    AMF_VIDEO_ENCODER_AV1_ENCODING_LATENCY_MODE_LOWEST_LATENCY,
    AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_BALANCED, AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_QUALITY,
    AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_SPEED, AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CBR,
    AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CONSTANT_QP,
    AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR,
    AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
    AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_UNKNOWN, AMF_VIDEO_ENCODER_AV1_USAGE_LOW_LATENCY,
    AMF_VIDEO_ENCODER_AV1_USAGE_LOW_LATENCY_HIGH_QUALITY, AMF_VIDEO_ENCODER_AV1_USAGE_TRANSCODING,
    AMF_VIDEO_ENCODER_AV1_USAGE_ULTRA_LOW_LATENCY, AMF_VIDEO_ENCODER_AV1_USAGE_WEBCAM,
    AMF_VIDEO_ENCODER_CABAC, AMF_VIDEO_ENCODER_CALV,
    AMF_VIDEO_ENCODER_HEVC_HEADER_INSERTION_MODE_IDR_ALIGNED,
    AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_BALANCED, AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_QUALITY,
    AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_SPEED, AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CBR,
    AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CONSTANT_QP,
    AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR,
    AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
    AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_UNKNOWN, AMF_VIDEO_ENCODER_HEVC_USAGE_LOW_LATENCY,
    AMF_VIDEO_ENCODER_HEVC_USAGE_LOW_LATENCY_HIGH_QUALITY,
    AMF_VIDEO_ENCODER_HEVC_USAGE_TRANSCODING, AMF_VIDEO_ENCODER_HEVC_USAGE_ULTRA_LOW_LATENCY,
    AMF_VIDEO_ENCODER_HEVC_USAGE_WEBCAM, AMF_VIDEO_ENCODER_QUALITY_PRESET_BALANCED,
    AMF_VIDEO_ENCODER_QUALITY_PRESET_QUALITY, AMF_VIDEO_ENCODER_QUALITY_PRESET_SPEED,
    AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CBR, AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CONSTANT_QP,
    AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR,
    AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
    AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_UNKNOWN, AMF_VIDEO_ENCODER_UNDEFINED,
    AMF_VIDEO_ENCODER_USAGE_LOW_LATENCY, AMF_VIDEO_ENCODER_USAGE_LOW_LATENCY_HIGH_QUALITY,
    AMF_VIDEO_ENCODER_USAGE_TRANSCODING, AMF_VIDEO_ENCODER_USAGE_ULTRA_LOW_LATENCY,
    AMF_VIDEO_ENCODER_USAGE_WEBCAM,
};

const HEVC_LEVEL_MAX_PIXELS: i64 = 8_912_896;
const HEVC_LEVEL_5_1_MAX_RATE: i64 = 534_773_760;
const HEVC_LEVEL_5_2_MAX_RATE: i64 = 1_069_547_520;
const HEVC_LEVEL_AUTO: i64 = 0;
const FFMPEG_LEVEL_UNSET_H264: i64 = 0;
const FFMPEG_LEVEL_UNSET_AV1: i64 = -1;
const FFMPEG_ASYNC_DEPTH_DEFAULT: i64 = 16;
const FFMPEG_B_FRAME_DELTA_QP_DEFAULT: i64 = 4;
const FFMPEG_B_FRAME_REF_DEFAULT: i64 = 1;
const FFMPEG_GOPS_PER_IDR_DEFAULT: i64 = 1;
const UNSET: i64 = -1;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmdOptions {
    pub usage_h264: Option<i64>,
    pub usage_hevc: Option<i64>,
    pub usage_av1: Option<i64>,
    pub rc_h264: Option<i64>,
    pub rc_hevc: Option<i64>,
    pub rc_av1: Option<i64>,
    pub enforce_hrd: Option<i64>,
    pub quality_h264: Option<i64>,
    pub quality_hevc: Option<i64>,
    pub quality_av1: Option<i64>,
    pub preanalysis: Option<i64>,
    pub vbaq: Option<i64>,
    pub max_au_size: Option<i64>,
    pub coder: i64,
    pub debug_log: bool,
}

impl Default for AmdOptions {
    fn default() -> Self {
        Self {
            usage_h264: Some(AMF_VIDEO_ENCODER_USAGE_ULTRA_LOW_LATENCY),
            usage_hevc: Some(AMF_VIDEO_ENCODER_HEVC_USAGE_ULTRA_LOW_LATENCY),
            usage_av1: Some(AMF_VIDEO_ENCODER_AV1_USAGE_ULTRA_LOW_LATENCY),
            rc_h264: Some(AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR),
            rc_hevc: Some(AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR),
            rc_av1: Some(AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR),
            enforce_hrd: Some(0),
            quality_h264: Some(AMF_VIDEO_ENCODER_QUALITY_PRESET_BALANCED),
            quality_hevc: Some(AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_BALANCED),
            quality_av1: Some(AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_BALANCED),
            preanalysis: Some(0),
            vbaq: Some(1),
            max_au_size: None,
            coder: AMF_VIDEO_ENCODER_UNDEFINED,
            debug_log: false,
        }
    }
}

impl AmdOptions {
    pub fn apply_quality(&mut self, quality: &str) {
        self.quality_h264 = quality_from_view(
            quality,
            [
                AMF_VIDEO_ENCODER_QUALITY_PRESET_BALANCED,
                AMF_VIDEO_ENCODER_QUALITY_PRESET_QUALITY,
                AMF_VIDEO_ENCODER_QUALITY_PRESET_SPEED,
            ],
        )
        .or(self.quality_h264);
        self.quality_hevc = quality_from_view(
            quality,
            [
                AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_BALANCED,
                AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_QUALITY,
                AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET_SPEED,
            ],
        )
        .or(self.quality_hevc);
        self.quality_av1 = quality_from_view(
            quality,
            [
                AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_BALANCED,
                AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_QUALITY,
                AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET_SPEED,
            ],
        )
        .or(self.quality_av1);
    }

    pub fn apply_rc(&mut self, rc: &str) {
        self.rc_h264 = rc_from_view(
            rc,
            [
                AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CBR,
                AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CONSTANT_QP,
                AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR,
                AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
            ],
        )
        .or(self.rc_h264);
        self.rc_hevc = rc_from_view(
            rc,
            [
                AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CBR,
                AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CONSTANT_QP,
                AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR,
                AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
            ],
        )
        .or(self.rc_hevc);
        self.rc_av1 = rc_from_view(
            rc,
            [
                AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CBR,
                AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CONSTANT_QP,
                AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_LATENCY_CONSTRAINED_VBR,
                AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
            ],
        )
        .or(self.rc_av1);
    }

    pub fn apply_usage(&mut self, usage: &str) {
        self.usage_h264 = usage_from_view(
            usage,
            [
                AMF_VIDEO_ENCODER_USAGE_LOW_LATENCY,
                AMF_VIDEO_ENCODER_USAGE_LOW_LATENCY_HIGH_QUALITY,
                AMF_VIDEO_ENCODER_USAGE_TRANSCODING,
                AMF_VIDEO_ENCODER_USAGE_ULTRA_LOW_LATENCY,
                AMF_VIDEO_ENCODER_USAGE_WEBCAM,
            ],
        )
        .or(self.usage_h264);
        self.usage_hevc = usage_from_view(
            usage,
            [
                AMF_VIDEO_ENCODER_HEVC_USAGE_LOW_LATENCY,
                AMF_VIDEO_ENCODER_HEVC_USAGE_LOW_LATENCY_HIGH_QUALITY,
                AMF_VIDEO_ENCODER_HEVC_USAGE_TRANSCODING,
                AMF_VIDEO_ENCODER_HEVC_USAGE_ULTRA_LOW_LATENCY,
                AMF_VIDEO_ENCODER_HEVC_USAGE_WEBCAM,
            ],
        )
        .or(self.usage_hevc);
        self.usage_av1 = usage_from_view(
            usage,
            [
                AMF_VIDEO_ENCODER_AV1_USAGE_LOW_LATENCY,
                AMF_VIDEO_ENCODER_AV1_USAGE_LOW_LATENCY_HIGH_QUALITY,
                AMF_VIDEO_ENCODER_AV1_USAGE_TRANSCODING,
                AMF_VIDEO_ENCODER_AV1_USAGE_ULTRA_LOW_LATENCY,
                AMF_VIDEO_ENCODER_AV1_USAGE_WEBCAM,
            ],
        )
        .or(self.usage_av1);
    }
}

fn quality_from_view(quality: &str, values: [i64; 3]) -> Option<i64> {
    match quality {
        "balanced" => Some(values[0]),
        "quality" => Some(values[1]),
        "speed" => Some(values[2]),
        _ => None,
    }
}

fn rc_from_view(rc: &str, values: [i64; 4]) -> Option<i64> {
    match rc {
        "cbr" => Some(values[0]),
        "cqp" => Some(values[1]),
        "vbr_latency" => Some(values[2]),
        "vbr_peak" => Some(values[3]),
        _ => None,
    }
}

fn usage_from_view(usage: &str, values: [i64; 5]) -> Option<i64> {
    match usage {
        "lowlatency" => Some(values[0]),
        "lowlatency_high_quality" => Some(values[1]),
        "transcoding" => Some(values[2]),
        "ultralowlatency" => Some(values[3]),
        "webcam" => Some(values[4]),
        _ => None,
    }
}

pub fn coder_from_view(coder: &str) -> i64 {
    match coder {
        "cabac" | "ac" => AMF_VIDEO_ENCODER_CABAC,
        "cavlc" | "vlc" => AMF_VIDEO_ENCODER_CALV,
        _ => AMF_VIDEO_ENCODER_UNDEFINED,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CodecOptions {
    pub usage: i64,
    pub quality: i64,
    pub rate_control_mode: i64,
    pub preencode: i64,
    pub enable_vbaq: i64,
    pub enforce_hrd: i64,
    pub filler_data: i64,
    pub skip_frame: i64,
    pub latency: i64,
    pub max_au_size: i64,
    pub coding_mode: i64,
    pub forced_idr: bool,
    pub hwsurfaces_in_queue_max: i64,
    pub level: i64,
    pub gops_per_idr: i64,
    pub header_insertion_mode: i64,
    pub aud: i64,
    pub preanalysis: i64,
    pub pa_lookahead_buffer_depth: i64,
    pub pa_adaptive_mini_gop: i64,
    pub max_consecutive_b_frames: i64,
    pub max_b_frames: i64,
    pub b_frame_delta_qp: i64,
    pub b_frame_ref: i64,
    pub ref_b_frame_delta_qp: i64,
    pub bit_depth: i64,
    pub align: i64,
}

impl CodecOptions {
    pub fn ffmpeg_defaults(codec: Codec) -> Self {
        Self {
            usage: UNSET,
            quality: UNSET,
            rate_control_mode: match codec {
                Codec::H264 => AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_UNKNOWN,
                Codec::Hevc => AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_UNKNOWN,
                Codec::Av1 => AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_UNKNOWN,
            },
            preencode: UNSET,
            enable_vbaq: UNSET,
            enforce_hrd: UNSET,
            filler_data: UNSET,
            skip_frame: UNSET,
            latency: UNSET,
            max_au_size: UNSET,
            coding_mode: AMF_VIDEO_ENCODER_UNDEFINED,
            forced_idr: false,
            hwsurfaces_in_queue_max: FFMPEG_ASYNC_DEPTH_DEFAULT,
            level: match codec {
                Codec::H264 | Codec::Hevc => FFMPEG_LEVEL_UNSET_H264,
                Codec::Av1 => FFMPEG_LEVEL_UNSET_AV1,
            },
            gops_per_idr: FFMPEG_GOPS_PER_IDR_DEFAULT,
            header_insertion_mode: UNSET,
            aud: UNSET,
            preanalysis: UNSET,
            pa_lookahead_buffer_depth: UNSET,
            pa_adaptive_mini_gop: UNSET,
            max_consecutive_b_frames: UNSET,
            max_b_frames: UNSET,
            b_frame_delta_qp: FFMPEG_B_FRAME_DELTA_QP_DEFAULT,
            b_frame_ref: FFMPEG_B_FRAME_REF_DEFAULT,
            ref_b_frame_delta_qp: FFMPEG_B_FRAME_DELTA_QP_DEFAULT,
            bit_depth: AMF_COLOR_BIT_DEPTH_UNDEFINED,
            align: AMF_VIDEO_ENCODER_AV1_ALIGNMENT_MODE_NO_RESTRICTIONS,
        }
    }

    pub fn sunshine(codec: Codec, amd: &AmdOptions, video: &VideoConfig, retry: bool) -> Self {
        let mut options = Self::ffmpeg_defaults(codec);
        options.filler_data = 0;
        options.forced_idr = true;
        options.hwsurfaces_in_queue_max = 1;
        options.skip_frame = 0;
        if let Some(preencode) = amd.preanalysis {
            options.preencode = preencode;
        }
        if let Some(enforce_hrd) = amd.enforce_hrd {
            options.enforce_hrd = enforce_hrd;
        }
        let (quality, rc, usage) = match codec {
            Codec::H264 => (amd.quality_h264, amd.rc_h264, amd.usage_h264),
            Codec::Hevc => (amd.quality_hevc, amd.rc_hevc, amd.usage_hevc),
            Codec::Av1 => (amd.quality_av1, amd.rc_av1, amd.usage_av1),
        };
        if let Some(quality) = quality {
            options.quality = quality;
        }
        if let Some(rc) = rc {
            options.rate_control_mode = rc;
        }
        if let Some(usage) = usage {
            options.usage = usage;
        }
        match codec {
            Codec::H264 | Codec::Hevc => {
                options.latency = 1;
                if let Some(vbaq) = amd.vbaq {
                    options.enable_vbaq = vbaq;
                }
                if let Some(max_au_size) = amd.max_au_size {
                    options.max_au_size = max_au_size;
                }
            }
            Codec::Av1 => {
                options.latency = AMF_VIDEO_ENCODER_AV1_ENCODING_LATENCY_MODE_LOWEST_LATENCY;
            }
        }
        match codec {
            Codec::H264 => {
                options.coding_mode = amd.coder;
                if retry {
                    options.usage = AMF_VIDEO_ENCODER_USAGE_LOW_LATENCY;
                }
            }
            Codec::Hevc => {
                options.gops_per_idr = 1;
                options.header_insertion_mode =
                    AMF_VIDEO_ENCODER_HEVC_HEADER_INSERTION_MODE_IDR_ALIGNED;
                options.level = sunshine_hevc_level(video);
            }
            Codec::Av1 => {}
        }
        options
    }

    pub fn has_fallback(codec: Codec) -> bool {
        codec == Codec::H264
    }
}

pub(crate) fn sunshine_hevc_level(video: &VideoConfig) -> i64 {
    let size = i64::from(video.width) * i64::from(video.height);
    if size <= HEVC_LEVEL_MAX_PIXELS {
        let rate = size * i64::from(video.framerate);
        if rate <= HEVC_LEVEL_5_1_MAX_RATE {
            return AMF_LEVEL_5_1;
        } else if rate <= HEVC_LEVEL_5_2_MAX_RATE {
            return AMF_LEVEL_5_2;
        }
    }
    HEVC_LEVEL_AUTO
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(codec: Codec, width: u32, height: u32, framerate: u32) -> VideoConfig {
        VideoConfig::new(width, height, framerate, 20000, codec)
    }

    #[test]
    fn defaults_follow_sunshine_config_cpp() {
        let options = AmdOptions::default();
        assert_eq!(options.usage_h264, Some(1));
        assert_eq!(options.usage_hevc, Some(1));
        assert_eq!(options.usage_av1, Some(2));
        assert_eq!(options.rc_h264, Some(3));
        assert_eq!(options.rc_hevc, Some(1));
        assert_eq!(options.rc_av1, Some(1));
        assert_eq!(options.quality_h264, Some(0));
        assert_eq!(options.quality_hevc, Some(5));
        assert_eq!(options.quality_av1, Some(70));
        assert_eq!(options.enforce_hrd, Some(0));
        assert_eq!(options.preanalysis, Some(0));
        assert_eq!(options.vbaq, Some(1));
        assert_eq!(options.max_au_size, None);
        assert_eq!(options.coder, 0);
    }

    #[test]
    fn views_map_like_sunshine() {
        let mut options = AmdOptions::default();
        options.apply_rc("cbr");
        assert_eq!(options.rc_h264, Some(1));
        assert_eq!(options.rc_hevc, Some(3));
        assert_eq!(options.rc_av1, Some(3));
        options.apply_rc("bogus");
        assert_eq!(options.rc_h264, Some(1));
        options.apply_quality("speed");
        assert_eq!(options.quality_h264, Some(1));
        assert_eq!(options.quality_hevc, Some(10));
        assert_eq!(options.quality_av1, Some(100));
        options.apply_usage("lowlatency");
        assert_eq!(options.usage_h264, Some(2));
        assert_eq!(options.usage_hevc, Some(2));
        assert_eq!(options.usage_av1, Some(1));
        assert_eq!(coder_from_view("vlc"), 2);
        assert_eq!(coder_from_view("ac"), 1);
        assert_eq!(coder_from_view("auto"), 0);
        assert_eq!(coder_from_view("other"), 0);
    }

    #[test]
    fn hevc_level_follows_the_sunshine_formula() {
        assert_eq!(
            sunshine_hevc_level(&video(Codec::Hevc, 1920, 1080, 60)),
            153
        );
        assert_eq!(
            sunshine_hevc_level(&video(Codec::Hevc, 3840, 2160, 60)),
            153
        );
        assert_eq!(
            sunshine_hevc_level(&video(Codec::Hevc, 3840, 2160, 120)),
            156
        );
        assert_eq!(sunshine_hevc_level(&video(Codec::Hevc, 3840, 2160, 144)), 0);
        assert_eq!(sunshine_hevc_level(&video(Codec::Hevc, 5120, 2880, 60)), 0);
    }

    #[test]
    fn sunshine_options_per_codec() {
        let amd = AmdOptions::default();
        let h264 = CodecOptions::sunshine(
            Codec::H264,
            &amd,
            &video(Codec::H264, 1920, 1080, 60),
            false,
        );
        assert_eq!(h264.usage, 1);
        assert_eq!(h264.rate_control_mode, 3);
        assert_eq!(h264.latency, 1);
        assert_eq!(h264.enable_vbaq, 1);
        assert_eq!(h264.hwsurfaces_in_queue_max, 1);
        assert!(h264.forced_idr);
        assert_eq!(h264.level, 0);
        assert_eq!(h264.max_au_size, -1);

        let retry =
            CodecOptions::sunshine(Codec::H264, &amd, &video(Codec::H264, 1920, 1080, 60), true);
        assert_eq!(retry.usage, 2);

        let hevc = CodecOptions::sunshine(
            Codec::Hevc,
            &amd,
            &video(Codec::Hevc, 1920, 1080, 60),
            false,
        );
        assert_eq!(hevc.header_insertion_mode, 2);
        assert_eq!(hevc.level, 153);
        assert_eq!(hevc.gops_per_idr, 1);

        let av1 =
            CodecOptions::sunshine(Codec::Av1, &amd, &video(Codec::Av1, 1920, 1080, 60), false);
        assert_eq!(av1.latency, 3);
        assert_eq!(av1.enable_vbaq, -1);
        assert_eq!(av1.level, -1);
        assert_eq!(av1.usage, 2);
        assert!(!CodecOptions::has_fallback(Codec::Av1));
        assert!(CodecOptions::has_fallback(Codec::H264));
    }
}
