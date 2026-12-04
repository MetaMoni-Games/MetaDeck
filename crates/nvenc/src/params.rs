use tracing::{error, warn};

use crate::bindings::{
    GUID, NV_ENC_BIT_DEPTH, NV_ENC_BUFFER_FORMAT, NV_ENC_CODEC_AV1_GUID, NV_ENC_CODEC_H264_GUID,
    NV_ENC_CODEC_HEVC_GUID, NV_ENC_CODEC_PROFILE_AUTOSELECT_GUID, NV_ENC_CONFIG,
    NV_ENC_CONFIG_H264_VUI_PARAMETERS, NV_ENC_H264_ENTROPY_CODING_MODE,
    NV_ENC_H264_PROFILE_HIGH_444_GUID, NV_ENC_H264_PROFILE_HIGH_GUID, NV_ENC_INITIALIZE_PARAMS,
    NV_ENC_INITIALIZE_PARAMS_VER, NV_ENC_MULTI_PASS, NV_ENC_NUM_REF_FRAMES, NV_ENC_PARAMS_RC_MODE,
    NV_ENC_PRESET_P1_GUID, NV_ENC_PRESET_P2_GUID, NV_ENC_PRESET_P3_GUID, NV_ENC_PRESET_P4_GUID,
    NV_ENC_PRESET_P5_GUID, NV_ENC_PRESET_P6_GUID, NV_ENC_PRESET_P7_GUID, NV_ENC_SPLIT_ENCODE_MODE,
    NV_ENC_TUNING_INFO, NV_ENC_VUI_VIDEO_FORMAT, NVENC_INFINITE_GOPLENGTH,
};
use crate::caps::CodecCaps;
use crate::codec_config::{
    av1_config, h264_config, hevc_config, set_av1_config, set_h264_config, set_hevc_config,
};
use crate::colorspace::NvencColorspace;
use crate::error::{NvencError, Result};
use crate::format::{buffer_is_10bit, buffer_is_yuv444};
use crate::options::{NvencOptions, SplitFrameEncoding, TwoPass};
use meta_deck_codec::framerate_to_rational;
use meta_deck_codec::{Codec, VideoConfig};

const INTRA_REFRESH_PERIOD: u32 = 300;
const INTRA_REFRESH_COUNT: u32 = 299;
const H264_HEVC_DEFAULT_REF_FRAMES: u32 = 5;
const AV1_DEFAULT_REF_FRAMES: u32 = 8;
const SLICE_MODE_SLICES_PER_FRAME: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EncoderParams {
    pub width: u32,
    pub height: u32,
    pub buffer_format: NV_ENC_BUFFER_FORMAT,
    pub ref_frames_in_dpb: u32,
    pub rfi: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct CodecContext<'a> {
    pub video: &'a VideoConfig,
    pub options: &'a NvencOptions,
    pub caps: &'a CodecCaps,
    pub colorspace: NvencColorspace,
    pub buffer_format: NV_ENC_BUFFER_FORMAT,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CapabilityOutcome {
    pub async_event: bool,
    pub rfi: bool,
}

pub(crate) fn validate_video_config(video: &VideoConfig) -> Result<()> {
    if video.width == 0 || video.height == 0 {
        return Err(NvencError::InvalidConfig(
            "width and height must be positive",
        ));
    }
    if video.framerate == 0 {
        return Err(NvencError::InvalidConfig("framerate must be positive"));
    }
    if video.slices_per_frame == 0 {
        return Err(NvencError::InvalidConfig(
            "slices per frame must be positive",
        ));
    }
    Ok(())
}

pub(crate) fn codec_guid(codec: Codec) -> GUID {
    match codec {
        Codec::H264 => NV_ENC_CODEC_H264_GUID,
        Codec::Hevc => NV_ENC_CODEC_HEVC_GUID,
        Codec::Av1 => NV_ENC_CODEC_AV1_GUID,
    }
}

pub(crate) fn validate_capabilities(
    caps: &CodecCaps,
    width: u32,
    height: u32,
    buffer_format: NV_ENC_BUFFER_FORMAT,
    async_event: bool,
) -> Result<CapabilityOutcome> {
    let supported_width = u32::try_from(caps.width_max).unwrap_or(0);
    let supported_height = u32::try_from(caps.height_max).unwrap_or(0);
    if width > supported_width || height > supported_height {
        error!(
            "NvEnc: gpu max encode resolution {}x{}, requested {width}x{height}",
            caps.width_max, caps.height_max
        );
        return Err(NvencError::ResolutionUnsupported {
            supported_width: caps.width_max,
            supported_height: caps.height_max,
            width,
            height,
        });
    }
    if buffer_is_10bit(buffer_format) && !caps.support_10bit_encode {
        error!("NvEnc: gpu doesn't support 10-bit encode");
        return Err(NvencError::TenBitUnsupported);
    }
    if buffer_is_yuv444(buffer_format) && !caps.support_yuv444_encode {
        error!("NvEnc: gpu doesn't support YUV444 encode");
        return Err(NvencError::Yuv444Unsupported);
    }
    let mut async_event = async_event;
    if async_event && !caps.async_encode_support {
        warn!("NvEnc: gpu doesn't support async encode");
        async_event = false;
    }
    Ok(CapabilityOutcome {
        async_event,
        rfi: caps.support_ref_pic_invalidation,
    })
}

pub(crate) fn quality_preset_guid(number: i32) -> GUID {
    let number = u32::try_from(number).unwrap_or(u32::MAX).min(7);
    match number {
        2 => NV_ENC_PRESET_P2_GUID,
        3 => NV_ENC_PRESET_P3_GUID,
        4 => NV_ENC_PRESET_P4_GUID,
        5 => NV_ENC_PRESET_P5_GUID,
        6 => NV_ENC_PRESET_P6_GUID,
        7 => NV_ENC_PRESET_P7_GUID,
        _ => NV_ENC_PRESET_P1_GUID,
    }
}

pub(crate) fn quality_preset_name(guid: &GUID) -> &'static str {
    let presets = [
        (NV_ENC_PRESET_P1_GUID, "P1"),
        (NV_ENC_PRESET_P2_GUID, "P2"),
        (NV_ENC_PRESET_P3_GUID, "P3"),
        (NV_ENC_PRESET_P4_GUID, "P4"),
        (NV_ENC_PRESET_P5_GUID, "P5"),
        (NV_ENC_PRESET_P6_GUID, "P6"),
        (NV_ENC_PRESET_P7_GUID, "P7"),
    ];
    for (preset, name) in presets {
        if preset == *guid {
            return name;
        }
    }
    "Unknown"
}

fn split_mode_bits(mode: NV_ENC_SPLIT_ENCODE_MODE) -> u32 {
    u32::try_from(mode.0).expect("split encode modes are non-negative")
}

fn configure_split_frame(init_params: &mut NV_ENC_INITIALIZE_PARAMS, context: &CodecContext) {
    if context.video.codec == Codec::H264 || context.caps.num_encoder_engines <= 1 {
        return;
    }

    let mode = match context.options.split_frame_encoding {
        SplitFrameEncoding::Disabled => NV_ENC_SPLIT_ENCODE_MODE::NV_ENC_SPLIT_DISABLE_MODE,
        SplitFrameEncoding::ForceEnabled => NV_ENC_SPLIT_ENCODE_MODE::NV_ENC_SPLIT_AUTO_FORCED_MODE,
        SplitFrameEncoding::DriverDecides => NV_ENC_SPLIT_ENCODE_MODE::NV_ENC_SPLIT_AUTO_MODE,
    };
    init_params.set_splitEncodeMode(split_mode_bits(mode));
}

pub(crate) fn build_init_params(
    context: &CodecContext,
    params: &EncoderParams,
    async_event: bool,
) -> NV_ENC_INITIALIZE_PARAMS {
    let fps = framerate_to_rational(context.video.framerate, context.video.framerate_x100);
    let mut init_params = NV_ENC_INITIALIZE_PARAMS {
        version: NV_ENC_INITIALIZE_PARAMS_VER,
        encodeGUID: codec_guid(context.video.codec),
        presetGUID: quality_preset_guid(context.options.quality_preset),
        tuningInfo: NV_ENC_TUNING_INFO::NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,
        enablePTD: 1,
        enableEncodeAsync: u32::from(async_event),
        encodeWidth: params.width,
        darWidth: params.width,
        encodeHeight: params.height,
        darHeight: params.height,
        frameRateNum: fps.num,
        frameRateDen: fps.den,
        ..Default::default()
    };
    init_params.set_enableWeightedPrediction(u32::from(
        context.options.weighted_prediction && context.caps.support_weighted_prediction,
    ));
    configure_split_frame(&mut init_params, context);
    init_params
}

pub(crate) fn configure_rate_control(config: &mut NV_ENC_CONFIG, context: &CodecContext) {
    config.gopLength = NVENC_INFINITE_GOPLENGTH;
    config.frameIntervalP = 1;

    let rc_params = &mut config.rcParams;
    rc_params.rateControlMode = NV_ENC_PARAMS_RC_MODE::NV_ENC_PARAMS_RC_CBR;
    rc_params.set_zeroReorderDelay(1);
    rc_params.set_enableLookahead(0);
    rc_params.lowDelayKeyFrameScale = 1;

    rc_params.multiPass = match context.options.two_pass {
        TwoPass::QuarterResolution => NV_ENC_MULTI_PASS::NV_ENC_TWO_PASS_QUARTER_RESOLUTION,
        TwoPass::FullResolution => NV_ENC_MULTI_PASS::NV_ENC_TWO_PASS_FULL_RESOLUTION,
        TwoPass::Disabled => NV_ENC_MULTI_PASS::NV_ENC_MULTI_PASS_DISABLED,
    };

    rc_params.set_enableAQ(u32::from(context.options.adaptive_quantization));
    let bits_per_second = context.video.bitrate_kbps.saturating_mul(1000);
    rc_params.averageBitRate = bits_per_second;
    if context.caps.support_custom_vbv_buf_size {
        rc_params.vbvBufferSize = bits_per_second / context.video.framerate.max(1);
        if context.options.vbv_percentage_increase > 0 {
            let increase_percent = u32::try_from(context.options.vbv_percentage_increase)
                .expect("a positive percentage fits in u32");
            rc_params.vbvBufferSize = rc_params
                .vbvBufferSize
                .wrapping_add(rc_params.vbvBufferSize.wrapping_mul(increase_percent) / 100);
        }
    }
}

fn reference_frame_count(
    params: &mut EncoderParams,
    caps: &CodecCaps,
    default_count: u32,
    requested_count: u32,
) -> u32 {
    let mut count = if requested_count > 0 {
        requested_count
    } else {
        default_count
    };
    if count > 0 && !caps.support_multiple_ref_frames {
        count = 1;
        params.rfi = false;
    }
    params.ref_frames_in_dpb = count;
    count
}

fn configure_vui(vui: &mut NV_ENC_CONFIG_H264_VUI_PARAMETERS, context: &CodecContext) {
    vui.videoSignalTypePresentFlag = 1;
    vui.videoFormat = NV_ENC_VUI_VIDEO_FORMAT::NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED;
    vui.videoFullRangeFlag = u32::from(context.colorspace.full_range);
    vui.colourDescriptionPresentFlag = 1;
    vui.colourPrimaries = context.colorspace.primaries;
    vui.transferCharacteristics = context.colorspace.transfer_function;
    vui.colourMatrix = context.colorspace.matrix;
    vui.chromaSampleLocationFlag = u32::from(!buffer_is_yuv444(context.buffer_format));
    vui.chromaSampleLocationTop = 0;
    vui.chromaSampleLocationBot = 0;
    vui.bitstreamRestrictionFlag = 1;
}

#[derive(Clone, Copy)]
struct IntraRefreshPlan {
    single_slice: bool,
}

fn intra_refresh_plan(context: &CodecContext) -> Option<IntraRefreshPlan> {
    if !context.video.intra_refresh {
        return None;
    }
    if !context.caps.support_intra_refresh {
        error!(
            "NvEnc: Client asked for intra-refresh but the encoder does not support intra-refresh"
        );
        return None;
    }
    if !context.caps.single_slice_intra_refresh {
        warn!("NvEnc: Single Slice Intra Refresh not supported");
    }
    Some(IntraRefreshPlan {
        single_slice: context.caps.single_slice_intra_refresh,
    })
}

fn configure_min_qp(config: &mut NV_ENC_CONFIG, min_qp: u32) {
    config.rcParams.set_enableMinQP(1);
    config.rcParams.minQP.qpInterP = min_qp;
    config.rcParams.minQP.qpIntra = min_qp;
}

fn configure_h264(config: &mut NV_ENC_CONFIG, context: &CodecContext, params: &mut EncoderParams) {
    let yuv444 = buffer_is_yuv444(context.buffer_format);
    config.profileGUID = if yuv444 {
        NV_ENC_H264_PROFILE_HIGH_444_GUID
    } else {
        NV_ENC_H264_PROFILE_HIGH_GUID
    };

    let mut h264 = h264_config(config);
    h264.set_repeatSPSPPS(1);
    h264.idrPeriod = NVENC_INFINITE_GOPLENGTH;
    h264.sliceMode = SLICE_MODE_SLICES_PER_FRAME;
    h264.sliceModeData = context.video.slices_per_frame;
    if yuv444 {
        h264.chromaFormatIDC = 3;
    }
    h264.set_enableFillerDataInsertion(u32::from(context.options.insert_filler_data));
    h264.entropyCodingMode = if context.options.h264_cavlc || !context.caps.support_cabac {
        NV_ENC_H264_ENTROPY_CODING_MODE::NV_ENC_H264_ENTROPY_CODING_MODE_CAVLC
    } else {
        NV_ENC_H264_ENTROPY_CODING_MODE::NV_ENC_H264_ENTROPY_CODING_MODE_CABAC
    };
    h264.maxNumRefFrames = reference_frame_count(
        params,
        context.caps,
        H264_HEVC_DEFAULT_REF_FRAMES,
        context.video.num_ref_frames,
    );
    h264.numRefL0 = NV_ENC_NUM_REF_FRAMES::NV_ENC_NUM_REF_FRAMES_1;

    configure_vui(&mut h264.h264VUIParameters, context);
    if let Some(plan) = intra_refresh_plan(context) {
        h264.set_enableIntraRefresh(1);
        h264.intraRefreshPeriod = INTRA_REFRESH_PERIOD;
        h264.intraRefreshCnt = INTRA_REFRESH_COUNT;
        h264.set_outputRecoveryPointSEI(1);
        if plan.single_slice {
            h264.set_singleSliceIntraRefresh(1);
        }
    }
    set_h264_config(config, h264);

    if context.options.enable_min_qp {
        configure_min_qp(config, context.options.min_qp_h264);
    }
}

fn configure_hevc(config: &mut NV_ENC_CONFIG, context: &CodecContext, params: &mut EncoderParams) {
    let yuv444 = buffer_is_yuv444(context.buffer_format);

    let mut hevc = hevc_config(config);
    hevc.set_repeatSPSPPS(1);
    hevc.idrPeriod = NVENC_INFINITE_GOPLENGTH;
    hevc.sliceMode = SLICE_MODE_SLICES_PER_FRAME;
    hevc.sliceModeData = context.video.slices_per_frame;
    if yuv444 {
        hevc.set_chromaFormatIDC(3);
    }
    hevc.set_enableFillerDataInsertion(u32::from(context.options.insert_filler_data));
    if buffer_is_10bit(context.buffer_format) {
        hevc.inputBitDepth = NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10;
        hevc.outputBitDepth = NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10;
    }
    hevc.maxNumRefFramesInDPB = reference_frame_count(
        params,
        context.caps,
        H264_HEVC_DEFAULT_REF_FRAMES,
        context.video.num_ref_frames,
    );
    hevc.numRefL0 = NV_ENC_NUM_REF_FRAMES::NV_ENC_NUM_REF_FRAMES_1;

    configure_vui(&mut hevc.hevcVUIParameters, context);
    if let Some(plan) = intra_refresh_plan(context) {
        hevc.set_enableIntraRefresh(1);
        hevc.intraRefreshPeriod = INTRA_REFRESH_PERIOD;
        hevc.intraRefreshCnt = INTRA_REFRESH_COUNT;
        hevc.set_outputRecoveryPointSEI(1);
        if plan.single_slice {
            hevc.set_singleSliceIntraRefresh(1);
        }
    }
    set_hevc_config(config, hevc);

    if context.options.enable_min_qp {
        configure_min_qp(config, context.options.min_qp_hevc);
    }
}

fn av1_tile_counts(slices_per_frame: u32) -> (u32, u32) {
    let half_log2 = f64::from(slices_per_frame).log2() / 2.0;
    let rows = 2f64.powf(half_log2.ceil());
    let columns = 2f64.powf(half_log2.floor());
    (rows as u32, columns as u32)
}

fn configure_av1(config: &mut NV_ENC_CONFIG, context: &CodecContext, params: &mut EncoderParams) {
    let yuv444 = buffer_is_yuv444(context.buffer_format);

    let mut av1 = av1_config(config);
    av1.set_repeatSeqHdr(1);
    av1.idrPeriod = NVENC_INFINITE_GOPLENGTH;
    if yuv444 {
        av1.set_chromaFormatIDC(3);
    }
    av1.set_enableBitstreamPadding(u32::from(context.options.insert_filler_data));
    if buffer_is_10bit(context.buffer_format) {
        av1.inputBitDepth = NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10;
        av1.outputBitDepth = NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10;
    }
    av1.colorPrimaries = context.colorspace.primaries;
    av1.transferCharacteristics = context.colorspace.transfer_function;
    av1.matrixCoefficients = context.colorspace.matrix;
    av1.colorRange = u32::from(context.colorspace.full_range);
    av1.chromaSamplePosition = u32::from(!yuv444);
    av1.maxNumRefFramesInDPB = reference_frame_count(
        params,
        context.caps,
        AV1_DEFAULT_REF_FRAMES,
        context.video.num_ref_frames,
    );
    av1.numFwdRefs = NV_ENC_NUM_REF_FRAMES::NV_ENC_NUM_REF_FRAMES_1;

    if context.video.slices_per_frame > 1 {
        let (rows, columns) = av1_tile_counts(context.video.slices_per_frame);
        av1.numTileRows = rows;
        av1.numTileColumns = columns;
    }
    set_av1_config(config, av1);

    if context.options.enable_min_qp {
        configure_min_qp(config, context.options.min_qp_av1);
    }
}

pub(crate) fn configure_codec(
    config: &mut NV_ENC_CONFIG,
    context: &CodecContext,
    params: &mut EncoderParams,
) {
    match context.video.codec {
        Codec::H264 => configure_h264(config, context, params),
        Codec::Hevc => configure_hevc(config, context, params),
        Codec::Av1 => configure_av1(config, context, params),
    }
}

pub(crate) fn build_encode_config(
    preset_config: NV_ENC_CONFIG,
    context: &CodecContext,
    params: &mut EncoderParams,
) -> NV_ENC_CONFIG {
    let mut config = preset_config;
    config.profileGUID = NV_ENC_CODEC_PROFILE_AUTOSELECT_GUID;
    configure_rate_control(&mut config, context);
    configure_codec(&mut config, context, params);
    config
}

pub(crate) fn describe_created_encoder(
    sdk_version: u32,
    init_params: &NV_ENC_INITIALIZE_PARAMS,
    config: &NV_ENC_CONFIG,
    context: &CodecContext,
    params: &EncoderParams,
) -> String {
    let mut extra = String::new();
    if init_params.enableEncodeAsync != 0 {
        extra.push_str(" async");
    }
    if buffer_is_yuv444(context.buffer_format) {
        extra.push_str(" yuv444");
    }
    if buffer_is_10bit(context.buffer_format) {
        extra.push_str(" 10-bit");
    }
    if config.rcParams.multiPass != NV_ENC_MULTI_PASS::NV_ENC_MULTI_PASS_DISABLED {
        extra.push_str(" two-pass");
    }
    if context.options.vbv_percentage_increase > 0 && context.caps.support_custom_vbv_buf_size {
        extra.push_str(&format!(" vbv+{}", context.options.vbv_percentage_increase));
    }
    if params.rfi {
        extra.push_str(" rfi");
    }
    if init_params.enableWeightedPrediction() != 0 {
        extra.push_str(" weighted-prediction");
    }
    if config.rcParams.enableAQ() != 0 {
        extra.push_str(" spatial-aq");
    }
    if config.rcParams.enableMinQP() != 0 {
        extra.push_str(&format!(" qpmin={}", config.rcParams.minQP.qpInterP));
    }
    if context.options.insert_filler_data {
        extra.push_str(" filler-data");
    }
    if context.video.codec != Codec::H264 && context.caps.num_encoder_engines > 1 {
        let mode = init_params.splitEncodeMode();
        if mode == split_mode_bits(NV_ENC_SPLIT_ENCODE_MODE::NV_ENC_SPLIT_AUTO_MODE) {
            extra.push_str(" sfe-auto");
        } else if mode == split_mode_bits(NV_ENC_SPLIT_ENCODE_MODE::NV_ENC_SPLIT_AUTO_FORCED_MODE) {
            extra.push_str(" sfe");
        }
    }

    format!(
        "NvEnc: created encoder v{sdk_version} {}{}{extra}",
        context.video.codec.name(),
        quality_preset_name(&init_params.presetGUID)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colorspace::nvenc_colorspace;
    use crate::format::nvenc_format;
    use meta_deck_codec::{Colorspace, ColorspaceKind, PixelFormat};

    fn full_caps() -> CodecCaps {
        CodecCaps {
            width_max: 8192,
            height_max: 8192,
            support_10bit_encode: true,
            support_yuv444_encode: true,
            async_encode_support: true,
            support_ref_pic_invalidation: true,
            support_custom_vbv_buf_size: true,
            support_multiple_ref_frames: true,
            support_cabac: true,
            support_intra_refresh: true,
            single_slice_intra_refresh: true,
            support_weighted_prediction: true,
            num_encoder_engines: 2,
        }
    }

    fn rec709_limited() -> NvencColorspace {
        nvenc_colorspace(&Colorspace {
            kind: ColorspaceKind::Rec709,
            full_range: false,
            bit_depth: 8,
        })
    }

    fn video(codec: Codec) -> VideoConfig {
        VideoConfig::new(1920, 1080, 60, 20000, codec)
    }

    fn params_for(width: u32, height: u32, format: PixelFormat) -> EncoderParams {
        EncoderParams {
            width,
            height,
            buffer_format: nvenc_format(format),
            ref_frames_in_dpb: 0,
            rfi: true,
        }
    }

    fn context<'a>(
        video: &'a VideoConfig,
        options: &'a NvencOptions,
        caps: &'a CodecCaps,
        colorspace: NvencColorspace,
        format: PixelFormat,
    ) -> CodecContext<'a> {
        CodecContext {
            video,
            options,
            caps,
            colorspace,
            buffer_format: nvenc_format(format),
        }
    }

    fn build(
        video: &VideoConfig,
        options: &NvencOptions,
        caps: &CodecCaps,
        colorspace: NvencColorspace,
        format: PixelFormat,
    ) -> (NV_ENC_CONFIG, EncoderParams) {
        let context = context(video, options, caps, colorspace, format);
        let mut params = params_for(video.width, video.height, format);
        let config = build_encode_config(NV_ENC_CONFIG::default(), &context, &mut params);
        (config, params)
    }

    fn build_default(codec: Codec, format: PixelFormat) -> (NV_ENC_CONFIG, EncoderParams) {
        build(
            &video(codec),
            &NvencOptions::default(),
            &full_caps(),
            rec709_limited(),
            format,
        )
    }

    #[test]
    fn quality_preset_maps_to_guid_with_clamping() {
        assert!(quality_preset_guid(1) == NV_ENC_PRESET_P1_GUID);
        assert!(quality_preset_guid(0) == NV_ENC_PRESET_P1_GUID);
        assert!(quality_preset_guid(2) == NV_ENC_PRESET_P2_GUID);
        assert!(quality_preset_guid(3) == NV_ENC_PRESET_P3_GUID);
        assert!(quality_preset_guid(4) == NV_ENC_PRESET_P4_GUID);
        assert!(quality_preset_guid(5) == NV_ENC_PRESET_P5_GUID);
        assert!(quality_preset_guid(6) == NV_ENC_PRESET_P6_GUID);
        assert!(quality_preset_guid(7) == NV_ENC_PRESET_P7_GUID);
        assert!(quality_preset_guid(8) == NV_ENC_PRESET_P7_GUID);
        assert!(quality_preset_guid(-1) == NV_ENC_PRESET_P7_GUID);
    }

    #[test]
    fn quality_preset_names() {
        assert_eq!(quality_preset_name(&NV_ENC_PRESET_P1_GUID), "P1");
        assert_eq!(quality_preset_name(&NV_ENC_PRESET_P7_GUID), "P7");
        assert_eq!(quality_preset_name(&NV_ENC_CODEC_H264_GUID), "Unknown");
    }

    #[test]
    fn codec_guids_match_codecs() {
        assert!(codec_guid(Codec::H264) == NV_ENC_CODEC_H264_GUID);
        assert!(codec_guid(Codec::Hevc) == NV_ENC_CODEC_HEVC_GUID);
        assert!(codec_guid(Codec::Av1) == NV_ENC_CODEC_AV1_GUID);
    }

    #[test]
    fn capability_validation_rejects_oversized_resolution() {
        let mut caps = full_caps();
        caps.width_max = 4096;
        caps.height_max = 4096;
        let format = nvenc_format(PixelFormat::Nv12);
        assert!(validate_capabilities(&caps, 3840, 2160, format, true).is_ok());
        assert!(matches!(
            validate_capabilities(&caps, 8192, 2160, format, true),
            Err(NvencError::ResolutionUnsupported { .. })
        ));
        assert!(matches!(
            validate_capabilities(&caps, 3840, 4320, format, true),
            Err(NvencError::ResolutionUnsupported { .. })
        ));
    }

    #[test]
    fn capability_validation_checks_bit_depth_and_chroma() {
        let mut caps = full_caps();
        caps.support_10bit_encode = false;
        caps.support_yuv444_encode = false;
        assert!(matches!(
            validate_capabilities(&caps, 1920, 1080, nvenc_format(PixelFormat::P010), true),
            Err(NvencError::TenBitUnsupported)
        ));
        assert!(matches!(
            validate_capabilities(&caps, 1920, 1080, nvenc_format(PixelFormat::Ayuv), true),
            Err(NvencError::Yuv444Unsupported)
        ));
        assert!(
            validate_capabilities(&caps, 1920, 1080, nvenc_format(PixelFormat::Nv12), true).is_ok()
        );
    }

    #[test]
    fn capability_validation_downgrades_async_and_reports_rfi() {
        let mut caps = full_caps();
        let format = nvenc_format(PixelFormat::Nv12);
        let outcome = validate_capabilities(&caps, 1920, 1080, format, true)
            .expect("capabilities are sufficient");
        assert!(outcome.async_event);
        assert!(outcome.rfi);

        caps.async_encode_support = false;
        caps.support_ref_pic_invalidation = false;
        let outcome = validate_capabilities(&caps, 1920, 1080, format, true)
            .expect("capabilities are sufficient");
        assert!(!outcome.async_event);
        assert!(!outcome.rfi);
    }

    #[test]
    fn video_config_validation_rejects_zero_values() {
        assert!(validate_video_config(&video(Codec::H264)).is_ok());
        let mut zero_rate = video(Codec::H264);
        zero_rate.framerate = 0;
        assert!(validate_video_config(&zero_rate).is_err());
        let mut zero_width = video(Codec::H264);
        zero_width.width = 0;
        assert!(validate_video_config(&zero_width).is_err());
        let mut zero_slices = video(Codec::H264);
        zero_slices.slices_per_frame = 0;
        assert!(validate_video_config(&zero_slices).is_err());
    }

    #[test]
    fn init_params_carry_session_geometry_and_latency_tuning() {
        let video = video(Codec::Hevc);
        let options = NvencOptions::default();
        let caps = full_caps();
        let context = context(&video, &options, &caps, rec709_limited(), PixelFormat::Nv12);
        let params = params_for(1920, 1080, PixelFormat::Nv12);
        let init = build_init_params(&context, &params, true);

        assert_eq!(init.version, NV_ENC_INITIALIZE_PARAMS_VER);
        assert!(init.encodeGUID == NV_ENC_CODEC_HEVC_GUID);
        assert!(init.presetGUID == NV_ENC_PRESET_P1_GUID);
        assert_eq!(
            init.tuningInfo,
            NV_ENC_TUNING_INFO::NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY
        );
        assert_eq!(init.enablePTD, 1);
        assert_eq!(init.enableEncodeAsync, 1);
        assert_eq!((init.encodeWidth, init.encodeHeight), (1920, 1080));
        assert_eq!((init.darWidth, init.darHeight), (1920, 1080));
        assert_eq!((init.frameRateNum, init.frameRateDen), (60, 1));
        assert_eq!(init.enableWeightedPrediction(), 0);

        let sync_init = build_init_params(&context, &params, false);
        assert_eq!(sync_init.enableEncodeAsync, 0);
    }

    #[test]
    fn init_params_use_ntsc_rational_framerate() {
        let mut video = video(Codec::H264);
        video.framerate_x100 = 5994;
        let options = NvencOptions::default();
        let caps = full_caps();
        let context = context(&video, &options, &caps, rec709_limited(), PixelFormat::Nv12);
        let init = build_init_params(&context, &params_for(1920, 1080, PixelFormat::Nv12), true);
        assert_eq!((init.frameRateNum, init.frameRateDen), (60000, 1001));
    }

    #[test]
    fn weighted_prediction_needs_option_and_capability() {
        let video = video(Codec::H264);
        let mut options = NvencOptions {
            weighted_prediction: true,
            ..NvencOptions::default()
        };
        let mut caps = full_caps();
        let params = params_for(1920, 1080, PixelFormat::Nv12);
        let weighted = |options: &NvencOptions, caps: &CodecCaps| {
            let context = context(&video, options, caps, rec709_limited(), PixelFormat::Nv12);
            build_init_params(&context, &params, true).enableWeightedPrediction()
        };
        assert_eq!(weighted(&options, &caps), 1);
        caps.support_weighted_prediction = false;
        assert_eq!(weighted(&options, &caps), 0);
        caps.support_weighted_prediction = true;
        options.weighted_prediction = false;
        assert_eq!(weighted(&options, &caps), 0);
    }

    #[test]
    fn split_frame_mode_follows_option_for_multi_engine_non_h264() {
        let params = params_for(1920, 1080, PixelFormat::Nv12);
        let mode_for = |codec: Codec, mode: SplitFrameEncoding, engines: i32| {
            let video = video(codec);
            let options = NvencOptions {
                split_frame_encoding: mode,
                ..NvencOptions::default()
            };
            let mut caps = full_caps();
            caps.num_encoder_engines = engines;
            let context = context(&video, &options, &caps, rec709_limited(), PixelFormat::Nv12);
            build_init_params(&context, &params, true).splitEncodeMode()
        };
        assert_eq!(
            mode_for(Codec::Hevc, SplitFrameEncoding::DriverDecides, 2),
            0
        );
        assert_eq!(
            mode_for(Codec::Hevc, SplitFrameEncoding::ForceEnabled, 2),
            1
        );
        assert_eq!(mode_for(Codec::Av1, SplitFrameEncoding::Disabled, 2), 15);
        assert_eq!(mode_for(Codec::H264, SplitFrameEncoding::Disabled, 2), 0);
        assert_eq!(mode_for(Codec::Hevc, SplitFrameEncoding::Disabled, 1), 0);
    }

    #[test]
    fn rate_control_is_cbr_low_latency_with_infinite_gop() {
        let (config, _) = build_default(Codec::H264, PixelFormat::Nv12);
        assert!(config.profileGUID == NV_ENC_H264_PROFILE_HIGH_GUID);
        assert_eq!(config.gopLength, NVENC_INFINITE_GOPLENGTH);
        assert_eq!(config.frameIntervalP, 1);
        assert_eq!(
            config.rcParams.rateControlMode,
            NV_ENC_PARAMS_RC_MODE::NV_ENC_PARAMS_RC_CBR
        );
        assert_eq!(config.rcParams.zeroReorderDelay(), 1);
        assert_eq!(config.rcParams.enableLookahead(), 0);
        assert_eq!(config.rcParams.lowDelayKeyFrameScale, 1);
        assert_eq!(config.rcParams.averageBitRate, 20_000_000);
        assert_eq!(config.rcParams.vbvBufferSize, 333_333);
        assert_eq!(config.rcParams.enableAQ(), 0);
        assert_eq!(
            config.rcParams.multiPass,
            NV_ENC_MULTI_PASS::NV_ENC_TWO_PASS_QUARTER_RESOLUTION
        );
    }

    #[test]
    fn autoselect_profile_applies_to_hevc_and_av1() {
        let (hevc, _) = build_default(Codec::Hevc, PixelFormat::Nv12);
        assert!(hevc.profileGUID == NV_ENC_CODEC_PROFILE_AUTOSELECT_GUID);
        let (av1, _) = build_default(Codec::Av1, PixelFormat::Nv12);
        assert!(av1.profileGUID == NV_ENC_CODEC_PROFILE_AUTOSELECT_GUID);
    }

    #[test]
    fn two_pass_modes_map_to_multi_pass_values() {
        let multi_pass = |two_pass: TwoPass| {
            let options = NvencOptions {
                two_pass,
                ..NvencOptions::default()
            };
            build(
                &video(Codec::Hevc),
                &options,
                &full_caps(),
                rec709_limited(),
                PixelFormat::Nv12,
            )
            .0
            .rcParams
            .multiPass
        };
        assert_eq!(
            multi_pass(TwoPass::Disabled),
            NV_ENC_MULTI_PASS::NV_ENC_MULTI_PASS_DISABLED
        );
        assert_eq!(
            multi_pass(TwoPass::QuarterResolution),
            NV_ENC_MULTI_PASS::NV_ENC_TWO_PASS_QUARTER_RESOLUTION
        );
        assert_eq!(
            multi_pass(TwoPass::FullResolution),
            NV_ENC_MULTI_PASS::NV_ENC_TWO_PASS_FULL_RESOLUTION
        );
    }

    #[test]
    fn vbv_buffer_grows_by_percentage_when_supported() {
        let vbv = |percentage: i32| {
            let options = NvencOptions {
                vbv_percentage_increase: percentage,
                ..NvencOptions::default()
            };
            build(
                &video(Codec::H264),
                &options,
                &full_caps(),
                rec709_limited(),
                PixelFormat::Nv12,
            )
            .0
            .rcParams
            .vbvBufferSize
        };
        assert_eq!(vbv(0), 333_333);
        assert_eq!(vbv(100), 666_666);
        assert_eq!(vbv(25), 333_333 + 333_333 * 25 / 100);
    }

    #[test]
    fn vbv_buffer_is_left_alone_without_custom_vbv_support() {
        let mut caps = full_caps();
        caps.support_custom_vbv_buf_size = false;
        let options = NvencOptions {
            vbv_percentage_increase: 100,
            ..NvencOptions::default()
        };
        let (config, _) = build(
            &video(Codec::H264),
            &options,
            &caps,
            rec709_limited(),
            PixelFormat::Nv12,
        );
        assert_eq!(config.rcParams.vbvBufferSize, 0);
        assert_eq!(config.rcParams.averageBitRate, 20_000_000);
    }

    #[test]
    fn spatial_aq_follows_option() {
        let options = NvencOptions {
            adaptive_quantization: true,
            ..NvencOptions::default()
        };
        let (config, _) = build(
            &video(Codec::H264),
            &options,
            &full_caps(),
            rec709_limited(),
            PixelFormat::Nv12,
        );
        assert_eq!(config.rcParams.enableAQ(), 1);
    }

    #[test]
    fn h264_values_follow_sunshine() {
        let mut video = video(Codec::H264);
        video.slices_per_frame = 4;
        let (config, params) = build(
            &video,
            &NvencOptions::default(),
            &full_caps(),
            rec709_limited(),
            PixelFormat::Nv12,
        );
        let h264 = h264_config(&config);
        assert_eq!(h264.repeatSPSPPS(), 1);
        assert_eq!(h264.idrPeriod, NVENC_INFINITE_GOPLENGTH);
        assert_eq!(h264.sliceMode, 3);
        assert_eq!(h264.sliceModeData, 4);
        assert_eq!(h264.chromaFormatIDC, 0);
        assert_eq!(h264.enableFillerDataInsertion(), 0);
        assert_eq!(
            h264.entropyCodingMode,
            NV_ENC_H264_ENTROPY_CODING_MODE::NV_ENC_H264_ENTROPY_CODING_MODE_CABAC
        );
        assert_eq!(h264.maxNumRefFrames, 5);
        assert_eq!(
            h264.numRefL0,
            NV_ENC_NUM_REF_FRAMES::NV_ENC_NUM_REF_FRAMES_1
        );
        assert_eq!(h264.enableIntraRefresh(), 0);
        assert_eq!(params.ref_frames_in_dpb, 5);
        assert!(params.rfi);
        assert_eq!(config.rcParams.enableMinQP(), 0);
    }

    #[test]
    fn h264_vui_describes_the_colorspace() {
        let colorspace = nvenc_colorspace(&Colorspace {
            kind: ColorspaceKind::Rec709,
            full_range: true,
            bit_depth: 8,
        });
        let (config, _) = build(
            &video(Codec::H264),
            &NvencOptions::default(),
            &full_caps(),
            colorspace,
            PixelFormat::Nv12,
        );
        let vui = h264_config(&config).h264VUIParameters;
        assert_eq!(vui.videoSignalTypePresentFlag, 1);
        assert_eq!(
            vui.videoFormat,
            NV_ENC_VUI_VIDEO_FORMAT::NV_ENC_VUI_VIDEO_FORMAT_UNSPECIFIED
        );
        assert_eq!(vui.videoFullRangeFlag, 1);
        assert_eq!(vui.colourDescriptionPresentFlag, 1);
        assert_eq!(vui.colourPrimaries, colorspace.primaries);
        assert_eq!(vui.transferCharacteristics, colorspace.transfer_function);
        assert_eq!(vui.colourMatrix, colorspace.matrix);
        assert_eq!(vui.chromaSampleLocationFlag, 1);
        assert_eq!(vui.chromaSampleLocationTop, 0);
        assert_eq!(vui.chromaSampleLocationBot, 0);
        assert_eq!(vui.bitstreamRestrictionFlag, 1);
    }

    #[test]
    fn h264_yuv444_uses_high_444_profile_and_chroma_idc() {
        let (config, _) = build_default(Codec::H264, PixelFormat::Ayuv);
        assert!(config.profileGUID == NV_ENC_H264_PROFILE_HIGH_444_GUID);
        let h264 = h264_config(&config);
        assert_eq!(h264.chromaFormatIDC, 3);
        assert_eq!(h264.h264VUIParameters.chromaSampleLocationFlag, 0);
    }

    #[test]
    fn h264_cavlc_when_requested_or_cabac_unsupported() {
        let cavlc = NV_ENC_H264_ENTROPY_CODING_MODE::NV_ENC_H264_ENTROPY_CODING_MODE_CAVLC;
        let options = NvencOptions {
            h264_cavlc: true,
            ..NvencOptions::default()
        };
        let (config, _) = build(
            &video(Codec::H264),
            &options,
            &full_caps(),
            rec709_limited(),
            PixelFormat::Nv12,
        );
        assert_eq!(h264_config(&config).entropyCodingMode, cavlc);

        let mut caps = full_caps();
        caps.support_cabac = false;
        let (config, _) = build(
            &video(Codec::H264),
            &NvencOptions::default(),
            &caps,
            rec709_limited(),
            PixelFormat::Nv12,
        );
        assert_eq!(h264_config(&config).entropyCodingMode, cavlc);
    }

    #[test]
    fn filler_data_and_min_qp_follow_options() {
        let options = NvencOptions {
            insert_filler_data: true,
            enable_min_qp: true,
            ..NvencOptions::default()
        };
        let caps = full_caps();
        let build_codec = |codec: Codec| {
            build(
                &video(codec),
                &options,
                &caps,
                rec709_limited(),
                PixelFormat::Nv12,
            )
            .0
        };

        let h264 = build_codec(Codec::H264);
        assert_eq!(h264_config(&h264).enableFillerDataInsertion(), 1);
        assert_eq!(h264.rcParams.enableMinQP(), 1);
        assert_eq!(h264.rcParams.minQP.qpInterP, 19);
        assert_eq!(h264.rcParams.minQP.qpIntra, 19);

        let hevc = build_codec(Codec::Hevc);
        assert_eq!(hevc_config(&hevc).enableFillerDataInsertion(), 1);
        assert_eq!(hevc.rcParams.minQP.qpInterP, 23);
        assert_eq!(hevc.rcParams.minQP.qpIntra, 23);

        let av1 = build_codec(Codec::Av1);
        assert_eq!(av1_config(&av1).enableBitstreamPadding(), 1);
        assert_eq!(av1.rcParams.minQP.qpInterP, 23);
        assert_eq!(av1.rcParams.minQP.qpIntra, 23);
    }

    #[test]
    fn reference_frames_follow_client_request_and_capability() {
        let mut video = video(Codec::Hevc);
        video.num_ref_frames = 3;
        let (config, params) = build(
            &video,
            &NvencOptions::default(),
            &full_caps(),
            rec709_limited(),
            PixelFormat::Nv12,
        );
        assert_eq!(hevc_config(&config).maxNumRefFramesInDPB, 3);
        assert_eq!(
            hevc_config(&config).numRefL0,
            NV_ENC_NUM_REF_FRAMES::NV_ENC_NUM_REF_FRAMES_1
        );
        assert_eq!(params.ref_frames_in_dpb, 3);
        assert!(params.rfi);

        let mut caps = full_caps();
        caps.support_multiple_ref_frames = false;
        let (config, params) = build(
            &video,
            &NvencOptions::default(),
            &caps,
            rec709_limited(),
            PixelFormat::Nv12,
        );
        assert_eq!(hevc_config(&config).maxNumRefFramesInDPB, 1);
        assert_eq!(params.ref_frames_in_dpb, 1);
        assert!(!params.rfi);
    }

    #[test]
    fn default_reference_frame_counts_per_codec() {
        let count = |codec: Codec| build_default(codec, PixelFormat::Nv12).1.ref_frames_in_dpb;
        assert_eq!(count(Codec::H264), 5);
        assert_eq!(count(Codec::Hevc), 5);
        assert_eq!(count(Codec::Av1), 8);
    }

    #[test]
    fn hevc_ten_bit_sets_bit_depths() {
        let colorspace = nvenc_colorspace(&Colorspace {
            kind: ColorspaceKind::Bt2020Hdr,
            full_range: false,
            bit_depth: 10,
        });
        let (config, _) = build(
            &video(Codec::Hevc),
            &NvencOptions::default(),
            &full_caps(),
            colorspace,
            PixelFormat::P010,
        );
        let hevc = hevc_config(&config);
        assert_eq!(hevc.inputBitDepth, NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10);
        assert_eq!(hevc.outputBitDepth, NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10);
        assert_eq!(hevc.hevcVUIParameters.colourPrimaries, colorspace.primaries);
        assert_eq!(
            hevc.hevcVUIParameters.transferCharacteristics,
            colorspace.transfer_function
        );
        assert_eq!(hevc.repeatSPSPPS(), 1);
        assert_eq!(hevc.sliceMode, 3);
    }

    #[test]
    fn hevc_eight_bit_leaves_bit_depth_to_the_preset() {
        let (config, _) = build_default(Codec::Hevc, PixelFormat::Nv12);
        let hevc = hevc_config(&config);
        assert_ne!(hevc.inputBitDepth, NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10);
        assert_ne!(hevc.outputBitDepth, NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10);
        assert_eq!(hevc.chromaFormatIDC(), 0);
    }

    #[test]
    fn hevc_yuv444_sets_chroma_format() {
        let (config, _) = build_default(Codec::Hevc, PixelFormat::Ayuv);
        assert_eq!(hevc_config(&config).chromaFormatIDC(), 3);
    }

    #[test]
    fn av1_values_follow_sunshine() {
        let colorspace = nvenc_colorspace(&Colorspace {
            kind: ColorspaceKind::Bt2020Hdr,
            full_range: true,
            bit_depth: 10,
        });
        let (config, params) = build(
            &video(Codec::Av1),
            &NvencOptions::default(),
            &full_caps(),
            colorspace,
            PixelFormat::P010,
        );
        let av1 = av1_config(&config);
        assert_eq!(av1.repeatSeqHdr(), 1);
        assert_eq!(av1.idrPeriod, NVENC_INFINITE_GOPLENGTH);
        assert_eq!(av1.inputBitDepth, NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10);
        assert_eq!(av1.outputBitDepth, NV_ENC_BIT_DEPTH::NV_ENC_BIT_DEPTH_10);
        assert_eq!(av1.colorPrimaries, colorspace.primaries);
        assert_eq!(av1.transferCharacteristics, colorspace.transfer_function);
        assert_eq!(av1.matrixCoefficients, colorspace.matrix);
        assert_eq!(av1.colorRange, 1);
        assert_eq!(av1.chromaSamplePosition, 1);
        assert_eq!(av1.maxNumRefFramesInDPB, 8);
        assert_eq!(
            av1.numFwdRefs,
            NV_ENC_NUM_REF_FRAMES::NV_ENC_NUM_REF_FRAMES_1
        );
        assert_eq!(av1.numTileRows, 0);
        assert_eq!(av1.numTileColumns, 0);
        assert_eq!(params.ref_frames_in_dpb, 8);
    }

    #[test]
    fn av1_tiles_are_powers_of_two_biased_toward_rows() {
        assert_eq!(av1_tile_counts(2), (2, 1));
        assert_eq!(av1_tile_counts(3), (2, 1));
        assert_eq!(av1_tile_counts(4), (2, 2));
        assert_eq!(av1_tile_counts(8), (4, 2));
        assert_eq!(av1_tile_counts(16), (4, 4));

        let mut video = video(Codec::Av1);
        video.slices_per_frame = 4;
        let (config, _) = build(
            &video,
            &NvencOptions::default(),
            &full_caps(),
            rec709_limited(),
            PixelFormat::Nv12,
        );
        assert_eq!(av1_config(&config).numTileRows, 2);
        assert_eq!(av1_config(&config).numTileColumns, 2);
    }

    #[test]
    fn intra_refresh_is_configured_for_h264_and_hevc_when_supported() {
        let mut video = video(Codec::H264);
        video.intra_refresh = true;
        let (config, _) = build(
            &video,
            &NvencOptions::default(),
            &full_caps(),
            rec709_limited(),
            PixelFormat::Nv12,
        );
        let h264 = h264_config(&config);
        assert_eq!(h264.enableIntraRefresh(), 1);
        assert_eq!(h264.intraRefreshPeriod, 300);
        assert_eq!(h264.intraRefreshCnt, 299);
        assert_eq!(h264.outputRecoveryPointSEI(), 1);
        assert_eq!(h264.singleSliceIntraRefresh(), 1);

        video.codec = Codec::Hevc;
        let (config, _) = build(
            &video,
            &NvencOptions::default(),
            &full_caps(),
            rec709_limited(),
            PixelFormat::Nv12,
        );
        let hevc = hevc_config(&config);
        assert_eq!(hevc.enableIntraRefresh(), 1);
        assert_eq!(hevc.intraRefreshPeriod, 300);
        assert_eq!(hevc.intraRefreshCnt, 299);
        assert_eq!(hevc.outputRecoveryPointSEI(), 1);
        assert_eq!(hevc.singleSliceIntraRefresh(), 1);
    }

    #[test]
    fn intra_refresh_skips_single_slice_when_unsupported() {
        let mut video = video(Codec::H264);
        video.intra_refresh = true;
        let mut caps = full_caps();
        caps.single_slice_intra_refresh = false;
        let (config, _) = build(
            &video,
            &NvencOptions::default(),
            &caps,
            rec709_limited(),
            PixelFormat::Nv12,
        );
        let h264 = h264_config(&config);
        assert_eq!(h264.enableIntraRefresh(), 1);
        assert_eq!(h264.singleSliceIntraRefresh(), 0);
    }

    #[test]
    fn intra_refresh_stays_off_without_request_or_support() {
        let (config, _) = build_default(Codec::H264, PixelFormat::Nv12);
        assert_eq!(h264_config(&config).enableIntraRefresh(), 0);

        let mut requested = video(Codec::H264);
        requested.intra_refresh = true;
        let mut caps = full_caps();
        caps.support_intra_refresh = false;
        let (config, _) = build(
            &requested,
            &NvencOptions::default(),
            &caps,
            rec709_limited(),
            PixelFormat::Nv12,
        );
        let h264 = h264_config(&config);
        assert_eq!(h264.enableIntraRefresh(), 0);
        assert_eq!(h264.intraRefreshPeriod, 0);
    }

    #[test]
    fn created_encoder_description_lists_active_features() {
        let video = video(Codec::Hevc);
        let options = NvencOptions {
            vbv_percentage_increase: 50,
            adaptive_quantization: true,
            enable_min_qp: true,
            ..NvencOptions::default()
        };
        let caps = full_caps();
        let context = context(&video, &options, &caps, rec709_limited(), PixelFormat::P010);
        let mut params = params_for(1920, 1080, PixelFormat::P010);
        let init = build_init_params(&context, &params, true);
        let config = build_encode_config(NV_ENC_CONFIG::default(), &context, &mut params);
        let description = describe_created_encoder(1301, &init, &config, &context, &params);
        assert_eq!(
            description,
            "NvEnc: created encoder v1301 HEVC P1 async 10-bit two-pass vbv+50 rfi spatial-aq qpmin=23 sfe-auto"
        );
    }

    #[test]
    fn minimal_h264_description() {
        let video = video(Codec::H264);
        let options = NvencOptions {
            two_pass: TwoPass::Disabled,
            ..NvencOptions::default()
        };
        let mut caps = full_caps();
        caps.support_ref_pic_invalidation = false;
        let context = context(&video, &options, &caps, rec709_limited(), PixelFormat::Nv12);
        let mut params = params_for(1920, 1080, PixelFormat::Nv12);
        params.rfi = false;
        let init = build_init_params(&context, &params, false);
        let config = build_encode_config(NV_ENC_CONFIG::default(), &context, &mut params);
        assert_eq!(
            describe_created_encoder(1301, &init, &config, &context, &params),
            "NvEnc: created encoder v1301 H.264 P1"
        );
    }
}
