use meta_deck_codec::{
    ChromaSampling, Codec, Colorspace, ColorspaceKind, PixelFormat, Rational, VideoConfig,
    framerate_to_rational,
};
use tracing::{info, warn};

use crate::constants::{
    AMF_SURFACE_NV12, AMF_SURFACE_P010, AMF_VIDEO_ENCODER_CALV, AVCOL_PRI_BT709, AVCOL_PRI_BT2020,
    AVCOL_PRI_SMPTE170M, AVCOL_RANGE_JPEG, AVCOL_RANGE_MPEG, AVCOL_SPC_BT709, AVCOL_SPC_BT2020_NCL,
    AVCOL_SPC_SMPTE170M, AVCOL_TRC_BT709, AVCOL_TRC_BT2020_10, AVCOL_TRC_SMPTE170M,
    AVCOL_TRC_SMPTE2084,
};
use crate::error::{AmfError, Result};

const FFMPEG_REFS_UNSET: i64 = -1;
const FFMPEG_QP_UNSET: i64 = -1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AvProfile {
    H264High,
    H264ConstrainedBaseline,
    H264High444Predictive,
    HevcMain,
    HevcMain10,
    HevcRext,
    Av1Main,
    Av1High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AvColorspace {
    pub range: i64,
    pub primaries: i64,
    pub transfer_function: i64,
    pub matrix: i64,
}

impl AvColorspace {
    pub fn from_sunshine(colorspace: &Colorspace) -> Self {
        let (primaries, transfer_function, matrix) = match colorspace.kind {
            ColorspaceKind::Rec601 => (
                AVCOL_PRI_SMPTE170M,
                AVCOL_TRC_SMPTE170M,
                AVCOL_SPC_SMPTE170M,
            ),
            ColorspaceKind::Rec709 => (AVCOL_PRI_BT709, AVCOL_TRC_BT709, AVCOL_SPC_BT709),
            ColorspaceKind::Bt2020Sdr => {
                (AVCOL_PRI_BT2020, AVCOL_TRC_BT2020_10, AVCOL_SPC_BT2020_NCL)
            }
            ColorspaceKind::Bt2020Hdr => {
                (AVCOL_PRI_BT2020, AVCOL_TRC_SMPTE2084, AVCOL_SPC_BT2020_NCL)
            }
        };
        Self {
            range: if colorspace.full_range {
                AVCOL_RANGE_JPEG
            } else {
                AVCOL_RANGE_MPEG
            },
            primaries,
            transfer_function,
            matrix,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionParams {
    pub codec: Codec,
    pub width: i32,
    pub height: i32,
    pub framerate: Rational,
    pub profile: AvProfile,
    pub refs: i64,
    pub gop_size: i64,
    pub slices: i64,
    pub loop_filter: bool,
    pub low_delay: bool,
    pub bit_rate: i64,
    pub rc_max_rate: i64,
    pub rc_buffer_size: i64,
    pub qmin: i64,
    pub qmax: i64,
    pub color: AvColorspace,
    pub pixel_format: PixelFormat,
    pub surface_format: i64,
    pub bit_depth: u32,
}

pub(crate) fn select_h264_profile(video: &VideoConfig, amd_coder: i64) -> AvProfile {
    if video.chroma_sampling == ChromaSampling::Yuv444 {
        return AvProfile::H264High444Predictive;
    }
    if amd_coder == AMF_VIDEO_ENCODER_CALV {
        return AvProfile::H264ConstrainedBaseline;
    }
    AvProfile::H264High
}

fn profile_for(video: &VideoConfig, amd_coder: i64) -> AvProfile {
    match video.codec {
        Codec::H264 => select_h264_profile(video, amd_coder),
        Codec::Hevc => {
            if video.chroma_sampling == ChromaSampling::Yuv444 {
                AvProfile::HevcRext
            } else if video.dynamic_range.bit_depth() == 10 {
                AvProfile::HevcMain10
            } else {
                AvProfile::HevcMain
            }
        }
        Codec::Av1 => {
            if video.chroma_sampling == ChromaSampling::Yuv444 {
                AvProfile::Av1High
            } else {
                AvProfile::Av1Main
            }
        }
    }
}

pub(crate) fn surface_format(pixel_format: PixelFormat) -> Option<i64> {
    match pixel_format {
        PixelFormat::Nv12 => Some(AMF_SURFACE_NV12),
        PixelFormat::P010 => Some(AMF_SURFACE_P010),
        PixelFormat::Ayuv | PixelFormat::Yuv444p16 => None,
    }
}

pub(crate) fn effective_bitrate_kbps(client_kbps: u32, max_bitrate_kbps: i32) -> i64 {
    let client = i64::from(client_kbps);
    if max_bitrate_kbps > 0 {
        client.min(i64::from(max_bitrate_kbps))
    } else {
        client
    }
}

impl SessionParams {
    pub fn new(
        video: &VideoConfig,
        colorspace: &Colorspace,
        amd_coder: i64,
        ref_frames_restrict: bool,
        max_bitrate_kbps: i32,
    ) -> Result<Self> {
        let pixel_format = PixelFormat::from_stream(colorspace.bit_depth, video.chroma_sampling);
        let surface_format =
            surface_format(pixel_format).ok_or(AmfError::FormatUnsupported(pixel_format))?;

        let mut refs = FFMPEG_REFS_UNSET;
        if video.num_ref_frames != 0 {
            if ref_frames_restrict {
                refs = i64::from(video.num_ref_frames);
            } else {
                warn!("Client requested reference frame limit, but encoder doesn't support it!");
            }
        }

        let bitrate = effective_bitrate_kbps(video.bitrate_kbps, max_bitrate_kbps) * 1000;
        info!("Streaming bitrate is {bitrate}");

        let width =
            i32::try_from(video.width).map_err(|_| AmfError::FormatUnsupported(pixel_format))?;
        let height =
            i32::try_from(video.height).map_err(|_| AmfError::FormatUnsupported(pixel_format))?;
        let framerate = i64::from(video.framerate.max(1));

        Ok(Self {
            codec: video.codec,
            width,
            height,
            framerate: framerate_to_rational(video.framerate, video.framerate_x100),
            profile: profile_for(video, amd_coder),
            refs,
            gop_size: i64::from(i32::MAX),
            slices: i64::from(video.slices_per_frame),
            loop_filter: false,
            low_delay: true,
            bit_rate: bitrate,
            rc_max_rate: bitrate,
            rc_buffer_size: bitrate / framerate,
            qmin: FFMPEG_QP_UNSET,
            qmax: FFMPEG_QP_UNSET,
            color: AvColorspace::from_sunshine(colorspace),
            pixel_format,
            surface_format,
            bit_depth: colorspace.bit_depth,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meta_deck_codec::DynamicRange;

    fn colorspace(kind: ColorspaceKind, full_range: bool, bit_depth: u32) -> Colorspace {
        Colorspace {
            kind,
            full_range,
            bit_depth,
        }
    }

    #[test]
    fn colorspace_maps_like_video_colorspace_cpp() {
        let rec709 = AvColorspace::from_sunshine(&colorspace(ColorspaceKind::Rec709, true, 8));
        assert_eq!(rec709.range, 2);
        assert_eq!(
            (rec709.primaries, rec709.transfer_function, rec709.matrix),
            (1, 1, 1)
        );

        let rec601 = AvColorspace::from_sunshine(&colorspace(ColorspaceKind::Rec601, false, 8));
        assert_eq!(rec601.range, 1);
        assert_eq!(
            (rec601.primaries, rec601.transfer_function, rec601.matrix),
            (6, 6, 6)
        );

        let hdr = AvColorspace::from_sunshine(&colorspace(ColorspaceKind::Bt2020Hdr, false, 10));
        assert_eq!(
            (hdr.primaries, hdr.transfer_function, hdr.matrix),
            (9, 16, 9)
        );

        let sdr2020 =
            AvColorspace::from_sunshine(&colorspace(ColorspaceKind::Bt2020Sdr, false, 10));
        assert_eq!(sdr2020.transfer_function, 14);
    }

    #[test]
    fn session_follows_make_avcodec_encode_session() {
        let mut video = VideoConfig::new(1920, 1080, 60, 20000, Codec::Hevc);
        video.slices_per_frame = 2;
        let params = SessionParams::new(
            &video,
            &colorspace(ColorspaceKind::Rec709, false, 8),
            0,
            true,
            0,
        )
        .expect("NV12 session");
        assert_eq!(params.bit_rate, 20_000_000);
        assert_eq!(params.rc_max_rate, 20_000_000);
        assert_eq!(params.rc_buffer_size, 333_333);
        assert_eq!(params.gop_size, 2_147_483_647);
        assert_eq!(params.refs, -1);
        assert_eq!(params.slices, 2);
        assert!(!params.loop_filter);
        assert_eq!(params.profile, AvProfile::HevcMain);
        assert_eq!(params.surface_format, AMF_SURFACE_NV12);
        assert_eq!(params.framerate, Rational { num: 60, den: 1 });
    }

    #[test]
    fn max_bitrate_caps_the_client_bitrate() {
        assert_eq!(effective_bitrate_kbps(50_000, 20_000), 20_000);
        assert_eq!(effective_bitrate_kbps(10_000, 20_000), 10_000);
        assert_eq!(effective_bitrate_kbps(10_000, 0), 10_000);
    }

    #[test]
    fn reference_frames_need_the_restrict_capability() {
        let mut video = VideoConfig::new(1920, 1080, 60, 20000, Codec::H264);
        video.num_ref_frames = 1;
        let cs = colorspace(ColorspaceKind::Rec709, false, 8);
        assert_eq!(
            SessionParams::new(&video, &cs, 0, true, 0)
                .expect("ok")
                .refs,
            1
        );
        assert_eq!(
            SessionParams::new(&video, &cs, 0, false, 0)
                .expect("ok")
                .refs,
            -1
        );
    }

    #[test]
    fn profiles_follow_sunshine() {
        let mut video = VideoConfig::new(1920, 1080, 60, 20000, Codec::H264);
        assert_eq!(profile_for(&video, 0), AvProfile::H264High);
        assert_eq!(profile_for(&video, 2), AvProfile::H264ConstrainedBaseline);
        video.codec = Codec::Hevc;
        video.dynamic_range = DynamicRange::Hdr10Bit;
        assert_eq!(profile_for(&video, 0), AvProfile::HevcMain10);
        video.codec = Codec::Av1;
        assert_eq!(profile_for(&video, 0), AvProfile::Av1Main);
    }

    #[test]
    fn ten_bit_selects_p010_and_444_is_refused() {
        let video = VideoConfig::new(1920, 1080, 60, 20000, Codec::Hevc);
        let params = SessionParams::new(
            &video,
            &colorspace(ColorspaceKind::Bt2020Sdr, false, 10),
            0,
            true,
            0,
        )
        .expect("P010 session");
        assert_eq!(params.surface_format, AMF_SURFACE_P010);
        let mut video = video;
        video.chroma_sampling = ChromaSampling::Yuv444;
        assert!(
            SessionParams::new(
                &video,
                &colorspace(ColorspaceKind::Rec709, false, 8),
                0,
                true,
                0
            )
            .is_err()
        );
    }
}
