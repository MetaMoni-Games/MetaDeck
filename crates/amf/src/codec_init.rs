use tracing::{debug, error, warn};
use windows::core::PCWSTR;

use crate::constants::{
    AMF_COLOR_BIT_DEPTH_8, AMF_COLOR_BIT_DEPTH_10, AMF_COLOR_BIT_DEPTH_UNDEFINED, AMF_OK,
    AMF_PA_LOOKAHEAD_BUFFER_DEPTH, AMF_VARIANT_BOOL, AMF_VIDEO_CONVERTER_COLOR_PROFILE_601,
    AMF_VIDEO_CONVERTER_COLOR_PROFILE_709, AMF_VIDEO_CONVERTER_COLOR_PROFILE_2020,
    AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_601, AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_709,
    AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_2020, AMF_VIDEO_CONVERTER_COLOR_PROFILE_UNKNOWN,
    AMF_VIDEO_ENCODER_ADAPTIVE_MINIGOP, AMF_VIDEO_ENCODER_AV1_ADAPTIVE_MINIGOP,
    AMF_VIDEO_ENCODER_AV1_ALIGNMENT_MODE, AMF_VIDEO_ENCODER_AV1_B_PIC_PATTERN,
    AMF_VIDEO_ENCODER_AV1_CAP_BFRAMES, AMF_VIDEO_ENCODER_AV1_COLOR_BIT_DEPTH,
    AMF_VIDEO_ENCODER_AV1_ENCODING_LATENCY_MODE, AMF_VIDEO_ENCODER_AV1_ENFORCE_HRD,
    AMF_VIDEO_ENCODER_AV1_EXTRA_DATA, AMF_VIDEO_ENCODER_AV1_FILLER_DATA,
    AMF_VIDEO_ENCODER_AV1_FRAMERATE, AMF_VIDEO_ENCODER_AV1_FRAMESIZE,
    AMF_VIDEO_ENCODER_AV1_GOP_SIZE, AMF_VIDEO_ENCODER_AV1_LEVEL,
    AMF_VIDEO_ENCODER_AV1_MAX_CONSECUTIVE_BPICTURES, AMF_VIDEO_ENCODER_AV1_MAX_NUM_REFRAMES,
    AMF_VIDEO_ENCODER_AV1_OUTPUT_COLOR_PRIMARIES, AMF_VIDEO_ENCODER_AV1_OUTPUT_COLOR_PROFILE,
    AMF_VIDEO_ENCODER_AV1_OUTPUT_FULL_RANGE_COLOR,
    AMF_VIDEO_ENCODER_AV1_OUTPUT_TRANSFER_CHARACTERISTIC, AMF_VIDEO_ENCODER_AV1_PEAK_BITRATE,
    AMF_VIDEO_ENCODER_AV1_PRE_ANALYSIS_ENABLE, AMF_VIDEO_ENCODER_AV1_PROFILE,
    AMF_VIDEO_ENCODER_AV1_PROFILE_MAIN, AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET,
    AMF_VIDEO_ENCODER_AV1_QUERY_TIMEOUT, AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD,
    AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CBR,
    AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CONSTANT_QP,
    AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
    AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_UNKNOWN,
    AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_PREENCODE, AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_SKIP_FRAME,
    AMF_VIDEO_ENCODER_AV1_TARGET_BITRATE, AMF_VIDEO_ENCODER_AV1_USAGE,
    AMF_VIDEO_ENCODER_AV1_VBV_BUFFER_SIZE, AMF_VIDEO_ENCODER_B_PIC_DELTA_QP,
    AMF_VIDEO_ENCODER_B_PIC_PATTERN, AMF_VIDEO_ENCODER_B_REFERENCE_ENABLE,
    AMF_VIDEO_ENCODER_CABAC_ENABLE, AMF_VIDEO_ENCODER_CAP_BFRAMES,
    AMF_VIDEO_ENCODER_COLOR_BIT_DEPTH, AMF_VIDEO_ENCODER_DE_BLOCKING_FILTER,
    AMF_VIDEO_ENCODER_ENABLE_VBAQ, AMF_VIDEO_ENCODER_ENFORCE_HRD, AMF_VIDEO_ENCODER_EXTRADATA,
    AMF_VIDEO_ENCODER_FILLER_DATA_ENABLE, AMF_VIDEO_ENCODER_FRAMERATE, AMF_VIDEO_ENCODER_FRAMESIZE,
    AMF_VIDEO_ENCODER_HEVC_COLOR_BIT_DEPTH, AMF_VIDEO_ENCODER_HEVC_DE_BLOCKING_FILTER_DISABLE,
    AMF_VIDEO_ENCODER_HEVC_ENABLE_VBAQ, AMF_VIDEO_ENCODER_HEVC_ENFORCE_HRD,
    AMF_VIDEO_ENCODER_HEVC_EXTRADATA, AMF_VIDEO_ENCODER_HEVC_FILLER_DATA_ENABLE,
    AMF_VIDEO_ENCODER_HEVC_FRAMERATE, AMF_VIDEO_ENCODER_HEVC_FRAMESIZE,
    AMF_VIDEO_ENCODER_HEVC_GOP_SIZE, AMF_VIDEO_ENCODER_HEVC_HEADER_INSERTION_MODE,
    AMF_VIDEO_ENCODER_HEVC_LOWLATENCY_MODE, AMF_VIDEO_ENCODER_HEVC_MAX_AU_SIZE,
    AMF_VIDEO_ENCODER_HEVC_MAX_NUM_REFRAMES, AMF_VIDEO_ENCODER_HEVC_NUM_GOPS_PER_IDR,
    AMF_VIDEO_ENCODER_HEVC_OUTPUT_COLOR_PRIMARIES, AMF_VIDEO_ENCODER_HEVC_OUTPUT_COLOR_PROFILE,
    AMF_VIDEO_ENCODER_HEVC_OUTPUT_FULL_RANGE_COLOR,
    AMF_VIDEO_ENCODER_HEVC_OUTPUT_TRANSFER_CHARACTERISTIC, AMF_VIDEO_ENCODER_HEVC_PEAK_BITRATE,
    AMF_VIDEO_ENCODER_HEVC_PRE_ANALYSIS_ENABLE, AMF_VIDEO_ENCODER_HEVC_PREENCODE_ENABLE,
    AMF_VIDEO_ENCODER_HEVC_PROFILE, AMF_VIDEO_ENCODER_HEVC_PROFILE_LEVEL,
    AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN, AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN_10,
    AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET, AMF_VIDEO_ENCODER_HEVC_QUERY_TIMEOUT,
    AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD, AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CBR,
    AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CONSTANT_QP,
    AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
    AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_UNKNOWN,
    AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_SKIP_FRAME_ENABLE, AMF_VIDEO_ENCODER_HEVC_SLICES_PER_FRAME,
    AMF_VIDEO_ENCODER_HEVC_TARGET_BITRATE, AMF_VIDEO_ENCODER_HEVC_USAGE,
    AMF_VIDEO_ENCODER_HEVC_VBV_BUFFER_SIZE, AMF_VIDEO_ENCODER_IDR_PERIOD,
    AMF_VIDEO_ENCODER_LOWLATENCY_MODE, AMF_VIDEO_ENCODER_MAX_AU_SIZE,
    AMF_VIDEO_ENCODER_MAX_CONSECUTIVE_BPICTURES, AMF_VIDEO_ENCODER_MAX_NUM_REFRAMES,
    AMF_VIDEO_ENCODER_MAX_QP, AMF_VIDEO_ENCODER_MIN_QP, AMF_VIDEO_ENCODER_OUTPUT_COLOR_PRIMARIES,
    AMF_VIDEO_ENCODER_OUTPUT_COLOR_PROFILE, AMF_VIDEO_ENCODER_OUTPUT_FULL_RANGE_COLOR,
    AMF_VIDEO_ENCODER_OUTPUT_TRANSFER_CHARACTERISTIC, AMF_VIDEO_ENCODER_PEAK_BITRATE,
    AMF_VIDEO_ENCODER_PRE_ANALYSIS_ENABLE, AMF_VIDEO_ENCODER_PREENCODE_DISABLED,
    AMF_VIDEO_ENCODER_PREENCODE_ENABLE, AMF_VIDEO_ENCODER_PROFILE,
    AMF_VIDEO_ENCODER_PROFILE_CONSTRAINED_BASELINE, AMF_VIDEO_ENCODER_PROFILE_HIGH,
    AMF_VIDEO_ENCODER_PROFILE_LEVEL, AMF_VIDEO_ENCODER_QUALITY_PRESET,
    AMF_VIDEO_ENCODER_QUERY_TIMEOUT, AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD,
    AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CBR, AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CONSTANT_QP,
    AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
    AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_UNKNOWN,
    AMF_VIDEO_ENCODER_RATE_CONTROL_SKIP_FRAME_ENABLE, AMF_VIDEO_ENCODER_REF_B_PIC_DELTA_QP,
    AMF_VIDEO_ENCODER_SLICES_PER_FRAME, AMF_VIDEO_ENCODER_TARGET_BITRATE, AMF_VIDEO_ENCODER_USAGE,
    AMF_VIDEO_ENCODER_VBV_BUFFER_SIZE, AVCOL_PRI_UNSPECIFIED, AVCOL_RANGE_JPEG, AVCOL_SPC_BT709,
    AVCOL_SPC_BT2020_NCL, AVCOL_SPC_SMPTE170M, AVCOL_TRC_UNSPECIFIED,
};
use crate::error::{AmfError, AmfStatus, Result};
use crate::ffi::AmfVariant;
use crate::options::CodecOptions;
use crate::params::{AvProfile, SessionParams};
use crate::variant;

const H264_QP_MIN: i64 = 0;
const H264_QP_MAX: i64 = 51;
const QUERY_TIMEOUT_MS: i64 = 1;
const ADAPTIVE_B_FRAMES: i64 = 3;
const ADAPTIVE_LOOKAHEAD_DEPTH: i64 = 1;

pub(crate) trait ComponentApi {
    fn set_property(&mut self, name: PCWSTR, value: AmfVariant) -> i32;
    fn get_property(&mut self, name: PCWSTR) -> (i32, AmfVariant);
    fn caps_property(&mut self, name: PCWSTR) -> Option<(i32, AmfVariant)>;
    fn init(&mut self, format: i64, width: i32, height: i32) -> i32;
    fn buffer_property(&mut self, name: PCWSTR) -> Result<Vec<u8>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InitOutcome {
    pub query_timeout_supported: bool,
    pub extradata: Vec<u8>,
}

struct Properties<'a, C: ComponentApi> {
    component: &'a mut C,
    var: AmfVariant,
}

impl<C: ComponentApi> Properties<'_, C> {
    fn int64(&mut self, name: PCWSTR, value: i64) -> i32 {
        self.component.set_property(name, variant::int64(value))
    }

    fn boolean(&mut self, name: PCWSTR, value: bool) -> i32 {
        self.component.set_property(name, variant::boolean(value))
    }

    fn get(&mut self, name: PCWSTR) -> i32 {
        let (status, value) = self.component.get_property(name);
        if status == AMF_OK {
            self.var = value;
        }
        status
    }

    fn var_truthy(&self) -> bool {
        if i64::from(self.var.kind) == AMF_VARIANT_BOOL {
            variant::as_bool(&self.var)
        } else {
            variant::as_int64(&self.var) as i32 != 0
        }
    }

    fn var_int(&self) -> i64 {
        variant::as_int64(&self.var)
    }

    fn query_timeout(&mut self, name: PCWSTR) -> bool {
        self.int64(name, QUERY_TIMEOUT_MS);
        let (status, value) = self.component.get_property(name);
        status == AMF_OK && variant::as_int64(&value) != 0
    }

    fn init(&mut self, params: &SessionParams) -> Result<()> {
        let status = self
            .component
            .init(params.surface_format, params.width, params.height);
        if status != AMF_OK {
            error!("encoder->Init() failed with error {}", AmfStatus(status));
            return Err(AmfError::Call {
                call: "encoder->Init()",
                status: AmfStatus(status),
            });
        }
        Ok(())
    }
}

pub(crate) fn color_profile(color_range: i64, colorspace: i64) -> i64 {
    let full = color_range == AVCOL_RANGE_JPEG;
    match colorspace {
        AVCOL_SPC_SMPTE170M => {
            if full {
                AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_601
            } else {
                AMF_VIDEO_CONVERTER_COLOR_PROFILE_601
            }
        }
        AVCOL_SPC_BT709 => {
            if full {
                AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_709
            } else {
                AMF_VIDEO_CONVERTER_COLOR_PROFILE_709
            }
        }
        AVCOL_SPC_BT2020_NCL => {
            if full {
                AMF_VIDEO_CONVERTER_COLOR_PROFILE_FULL_2020
            } else {
                AMF_VIDEO_CONVERTER_COLOR_PROFILE_2020
            }
        }
        _ => AMF_VIDEO_CONVERTER_COLOR_PROFILE_UNKNOWN,
    }
}

fn autodetect_rate_control(params: &SessionParams, cbr: i64, peak_vbr: i64) -> i64 {
    if params.bit_rate > 0 && params.rc_max_rate == params.bit_rate {
        debug!("Rate control turned to CBR");
        cbr
    } else {
        debug!("Rate control turned to Peak VBR");
        peak_vbr
    }
}

pub(crate) fn init_h264<C: ComponentApi>(
    component: &mut C,
    params: &SessionParams,
    options: &CodecOptions,
) -> Result<InitOutcome> {
    let mut ctx = options.clone();
    let mut props = Properties {
        component,
        var: variant::empty(),
    };

    if ctx.usage != -1 {
        props.int64(AMF_VIDEO_ENCODER_USAGE, ctx.usage);
    }
    props.component.set_property(
        AMF_VIDEO_ENCODER_FRAMESIZE,
        variant::size(params.width, params.height),
    );
    props.component.set_property(
        AMF_VIDEO_ENCODER_FRAMERATE,
        variant::rate(params.framerate.num, params.framerate.den),
    );

    let profile = match params.profile {
        AvProfile::H264High => AMF_VIDEO_ENCODER_PROFILE_HIGH,
        AvProfile::H264ConstrainedBaseline => AMF_VIDEO_ENCODER_PROFILE_CONSTRAINED_BASELINE,
        _ => 0,
    };
    if profile != 0 {
        props.int64(AMF_VIDEO_ENCODER_PROFILE, profile);
    }
    if ctx.level != 0 {
        props.int64(AMF_VIDEO_ENCODER_PROFILE_LEVEL, ctx.level);
    }
    if params.refs != -1 {
        props.int64(AMF_VIDEO_ENCODER_MAX_NUM_REFRAMES, params.refs);
    }

    props.int64(
        AMF_VIDEO_ENCODER_OUTPUT_COLOR_PROFILE,
        color_profile(params.color.range, params.color.matrix),
    );
    props.boolean(
        AMF_VIDEO_ENCODER_OUTPUT_FULL_RANGE_COLOR,
        params.color.range == AVCOL_RANGE_JPEG,
    );

    if params.bit_depth != 8 {
        error!("10-bit input video is not supported by AMF H264 encoder");
        return Err(AmfError::TenBitH264);
    }
    props.int64(AMF_VIDEO_ENCODER_COLOR_BIT_DEPTH, AMF_COLOR_BIT_DEPTH_8);
    props.int64(
        AMF_VIDEO_ENCODER_OUTPUT_TRANSFER_CHARACTERISTIC,
        params.color.transfer_function,
    );
    props.int64(
        AMF_VIDEO_ENCODER_OUTPUT_COLOR_PRIMARIES,
        params.color.primaries,
    );

    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_UNKNOWN {
        ctx.rate_control_mode = autodetect_rate_control(
            params,
            AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CBR,
            AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
        );
    }

    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CONSTANT_QP {
        props.int64(
            AMF_VIDEO_ENCODER_PREENCODE_ENABLE,
            AMF_VIDEO_ENCODER_PREENCODE_DISABLED,
        );
        if ctx.preencode != -1 && ctx.preencode != 0 {
            warn!("Preencode is not supported by cqp Rate Control Method, automatically disabled");
        }
    } else if ctx.preencode != -1 {
        props.int64(AMF_VIDEO_ENCODER_PREENCODE_ENABLE, ctx.preencode);
    }

    if ctx.quality != -1 {
        props.int64(AMF_VIDEO_ENCODER_QUALITY_PRESET, ctx.quality);
    }

    props.int64(AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD, ctx.rate_control_mode);

    if params.rc_buffer_size != 0 {
        props.int64(AMF_VIDEO_ENCODER_VBV_BUFFER_SIZE, params.rc_buffer_size);
    }
    if ctx.max_au_size != -1 {
        props.int64(AMF_VIDEO_ENCODER_MAX_AU_SIZE, ctx.max_au_size);
    }
    if ctx.aud != -1 {
        props.int64(crate::constants::AMF_VIDEO_ENCODER_INSERT_AUD, ctx.aud);
    }

    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CONSTANT_QP {
        props.int64(AMF_VIDEO_ENCODER_MIN_QP, H264_QP_MIN);
        props.int64(AMF_VIDEO_ENCODER_MAX_QP, H264_QP_MAX);
    } else {
        if params.qmin != -1 {
            props.int64(AMF_VIDEO_ENCODER_MIN_QP, params.qmin.min(H264_QP_MAX));
        }
        if params.qmax != -1 {
            props.int64(AMF_VIDEO_ENCODER_MAX_QP, params.qmax.min(H264_QP_MAX));
        }
    }

    if params.bit_rate != 0 {
        props.int64(AMF_VIDEO_ENCODER_TARGET_BITRATE, params.bit_rate);
    }
    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CBR && params.bit_rate != 0 {
        props.int64(AMF_VIDEO_ENCODER_PEAK_BITRATE, params.bit_rate);
    }
    if params.rc_max_rate != 0 {
        props.int64(AMF_VIDEO_ENCODER_PEAK_BITRATE, params.rc_max_rate);
    } else if ctx.rate_control_mode == AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR {
        debug!(
            "rate control mode is vbr_peak but max_rate is not set, default max_rate will be applied."
        );
    }

    if ctx.latency != -1 {
        props.boolean(AMF_VIDEO_ENCODER_LOWLATENCY_MODE, ctx.latency != 0);
    }

    if ctx.preanalysis != -1 {
        props.boolean(AMF_VIDEO_ENCODER_PRE_ANALYSIS_ENABLE, ctx.preanalysis != 0);
    }
    props.get(AMF_VIDEO_ENCODER_PRE_ANALYSIS_ENABLE);
    if props.var_truthy() {
        props.boolean(AMF_VIDEO_ENCODER_PRE_ANALYSIS_ENABLE, true);
        if ctx.pa_adaptive_mini_gop != -1 {
            props.boolean(
                AMF_VIDEO_ENCODER_ADAPTIVE_MINIGOP,
                ctx.pa_adaptive_mini_gop != 0,
            );
        }
        if ctx.pa_lookahead_buffer_depth != -1 {
            props.int64(AMF_PA_LOOKAHEAD_BUFFER_DEPTH, ctx.pa_lookahead_buffer_depth);
        }
    }

    b_frames(
        &mut props,
        &mut ctx,
        BFrameNames {
            adaptive_minigop: AMF_VIDEO_ENCODER_ADAPTIVE_MINIGOP,
            cap_bframes: AMF_VIDEO_ENCODER_CAP_BFRAMES,
            max_consecutive: AMF_VIDEO_ENCODER_MAX_CONSECUTIVE_BPICTURES,
            pattern: AMF_VIDEO_ENCODER_B_PIC_PATTERN,
            codec_label: "H.264",
        },
    );

    props.get(AMF_VIDEO_ENCODER_B_PIC_PATTERN);
    if props.var_int() as i32 != 0 {
        props.int64(AMF_VIDEO_ENCODER_B_PIC_DELTA_QP, ctx.b_frame_delta_qp);
        props.boolean(AMF_VIDEO_ENCODER_B_REFERENCE_ENABLE, ctx.b_frame_ref != 0);
        props.int64(
            AMF_VIDEO_ENCODER_REF_B_PIC_DELTA_QP,
            ctx.ref_b_frame_delta_qp,
        );
    }

    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_RATE_CONTROL_METHOD_CONSTANT_QP {
        props.boolean(AMF_VIDEO_ENCODER_ENABLE_VBAQ, false);
        if ctx.enable_vbaq != 0 {
            warn!("VBAQ is not supported by cqp Rate Control Method, automatically disabled");
        }
    } else if ctx.enable_vbaq != -1 {
        props.boolean(AMF_VIDEO_ENCODER_ENABLE_VBAQ, ctx.enable_vbaq != 0);
    }

    let query_timeout_supported = props.query_timeout(AMF_VIDEO_ENCODER_QUERY_TIMEOUT);

    props.init(params)?;

    if ctx.enforce_hrd != -1 {
        props.boolean(AMF_VIDEO_ENCODER_ENFORCE_HRD, ctx.enforce_hrd != 0);
    }
    if ctx.filler_data != -1 {
        props.boolean(AMF_VIDEO_ENCODER_FILLER_DATA_ENABLE, ctx.filler_data != 0);
    }
    if ctx.skip_frame != -1 {
        props.boolean(
            AMF_VIDEO_ENCODER_RATE_CONTROL_SKIP_FRAME_ENABLE,
            ctx.skip_frame != 0,
        );
    }
    props.boolean(AMF_VIDEO_ENCODER_DE_BLOCKING_FILTER, params.loop_filter);
    if params.gop_size != -1 {
        props.int64(AMF_VIDEO_ENCODER_IDR_PERIOD, params.gop_size);
    }
    if params.slices > 1 {
        props.int64(AMF_VIDEO_ENCODER_SLICES_PER_FRAME, params.slices);
    }
    if ctx.coding_mode != 0 {
        props.int64(AMF_VIDEO_ENCODER_CABAC_ENABLE, ctx.coding_mode);
    }

    let extradata = props
        .component
        .buffer_property(AMF_VIDEO_ENCODER_EXTRADATA)?;
    Ok(InitOutcome {
        query_timeout_supported,
        extradata,
    })
}

pub(crate) fn init_hevc<C: ComponentApi>(
    component: &mut C,
    params: &SessionParams,
    options: &CodecOptions,
) -> Result<InitOutcome> {
    let mut ctx = options.clone();
    let mut props = Properties {
        component,
        var: variant::empty(),
    };

    if ctx.usage != -1 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_USAGE, ctx.usage);
    }
    props.component.set_property(
        AMF_VIDEO_ENCODER_HEVC_FRAMESIZE,
        variant::size(params.width, params.height),
    );
    props.component.set_property(
        AMF_VIDEO_ENCODER_HEVC_FRAMERATE,
        variant::rate(params.framerate.num, params.framerate.den),
    );

    let profile = match params.profile {
        AvProfile::HevcMain => AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN,
        AvProfile::HevcMain10 => AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN_10,
        _ => 0,
    };
    if profile != 0 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_PROFILE, profile);
    }
    if ctx.level != 0 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_PROFILE_LEVEL, ctx.level);
    }
    if ctx.quality != -1 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_QUALITY_PRESET, ctx.quality);
    }
    if params.refs != -1 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_MAX_NUM_REFRAMES, params.refs);
    }

    let mut bit_depth = ctx.bit_depth;
    if bit_depth == AMF_COLOR_BIT_DEPTH_UNDEFINED {
        bit_depth = if params.bit_depth >= 10 {
            AMF_COLOR_BIT_DEPTH_10
        } else {
            AMF_COLOR_BIT_DEPTH_8
        };
    }
    props.int64(AMF_VIDEO_ENCODER_HEVC_COLOR_BIT_DEPTH, bit_depth);

    let profile_from_bit_depth = if bit_depth == AMF_COLOR_BIT_DEPTH_10 {
        AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN_10
    } else {
        AMF_VIDEO_ENCODER_HEVC_PROFILE_MAIN
    };
    if profile != profile_from_bit_depth {
        props.int64(AMF_VIDEO_ENCODER_HEVC_PROFILE, profile_from_bit_depth);
        if profile != 0 {
            warn!("The video profile and bit depth did not match, but this has been corrected");
        }
    }

    props.int64(
        AMF_VIDEO_ENCODER_HEVC_OUTPUT_COLOR_PROFILE,
        color_profile(params.color.range, params.color.matrix),
    );
    props.boolean(
        AMF_VIDEO_ENCODER_HEVC_OUTPUT_FULL_RANGE_COLOR,
        params.color.range == AVCOL_RANGE_JPEG,
    );
    if params.color.transfer_function != AVCOL_TRC_UNSPECIFIED {
        props.int64(
            AMF_VIDEO_ENCODER_HEVC_OUTPUT_TRANSFER_CHARACTERISTIC,
            params.color.transfer_function,
        );
    }
    if params.color.primaries != AVCOL_PRI_UNSPECIFIED {
        props.int64(
            AMF_VIDEO_ENCODER_HEVC_OUTPUT_COLOR_PRIMARIES,
            params.color.primaries,
        );
    }

    props.int64(AMF_VIDEO_ENCODER_HEVC_NUM_GOPS_PER_IDR, ctx.gops_per_idr);
    if params.gop_size != -1 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_GOP_SIZE, params.gop_size);
    }
    if params.slices > 1 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_SLICES_PER_FRAME, params.slices);
    }
    props.boolean(
        AMF_VIDEO_ENCODER_HEVC_DE_BLOCKING_FILTER_DISABLE,
        !params.loop_filter,
    );
    if ctx.header_insertion_mode != -1 {
        props.int64(
            AMF_VIDEO_ENCODER_HEVC_HEADER_INSERTION_MODE,
            ctx.header_insertion_mode,
        );
    }

    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_UNKNOWN {
        ctx.rate_control_mode = autodetect_rate_control(
            params,
            AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CBR,
            AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
        );
    }

    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CONSTANT_QP {
        props.int64(AMF_VIDEO_ENCODER_HEVC_PREENCODE_ENABLE, 0);
        if ctx.preencode != -1 && ctx.preencode != 0 {
            warn!("Preencode is not supported by cqp Rate Control Method, automatically disabled");
        }
    } else if ctx.preencode != -1 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_PREENCODE_ENABLE, ctx.preencode);
    }

    props.int64(
        AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD,
        ctx.rate_control_mode,
    );

    if params.rc_buffer_size != 0 {
        props.int64(
            AMF_VIDEO_ENCODER_HEVC_VBV_BUFFER_SIZE,
            params.rc_buffer_size,
        );
    }

    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CONSTANT_QP {
        props.boolean(AMF_VIDEO_ENCODER_HEVC_ENABLE_VBAQ, false);
        if ctx.enable_vbaq != 0 {
            warn!("VBAQ is not supported by cqp Rate Control Method, automatically disabled");
        }
    } else if ctx.enable_vbaq != -1 {
        props.boolean(AMF_VIDEO_ENCODER_HEVC_ENABLE_VBAQ, ctx.enable_vbaq != 0);
    }

    if ctx.enforce_hrd != -1 {
        props.boolean(AMF_VIDEO_ENCODER_HEVC_ENFORCE_HRD, ctx.enforce_hrd != 0);
    }
    if ctx.filler_data != -1 {
        props.boolean(
            AMF_VIDEO_ENCODER_HEVC_FILLER_DATA_ENABLE,
            ctx.filler_data != 0,
        );
    }
    if params.bit_rate != 0 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_TARGET_BITRATE, params.bit_rate);
    }
    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_CBR
        && params.bit_rate != 0
    {
        props.int64(AMF_VIDEO_ENCODER_HEVC_PEAK_BITRATE, params.bit_rate);
    }
    if params.rc_max_rate != 0 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_PEAK_BITRATE, params.rc_max_rate);
    } else if ctx.rate_control_mode
        == AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR
    {
        debug!(
            "rate control mode is vbr_peak but max_rate is not set, default max_rate will be applied."
        );
    }
    if ctx.latency != -1 {
        props.boolean(AMF_VIDEO_ENCODER_HEVC_LOWLATENCY_MODE, ctx.latency != 0);
    }

    if ctx.preanalysis != -1 {
        props.boolean(
            AMF_VIDEO_ENCODER_HEVC_PRE_ANALYSIS_ENABLE,
            ctx.preanalysis != 0,
        );
    }
    props.get(AMF_VIDEO_ENCODER_HEVC_PRE_ANALYSIS_ENABLE);
    if props.var_truthy() {
        props.boolean(AMF_VIDEO_ENCODER_HEVC_PRE_ANALYSIS_ENABLE, true);
        if ctx.pa_lookahead_buffer_depth != -1 {
            props.int64(AMF_PA_LOOKAHEAD_BUFFER_DEPTH, ctx.pa_lookahead_buffer_depth);
        }
    }

    let query_timeout_supported = props.query_timeout(AMF_VIDEO_ENCODER_HEVC_QUERY_TIMEOUT);

    props.init(params)?;

    if ctx.max_au_size != -1 {
        props.int64(AMF_VIDEO_ENCODER_HEVC_MAX_AU_SIZE, ctx.max_au_size);
    }
    if ctx.skip_frame != -1 {
        props.boolean(
            AMF_VIDEO_ENCODER_HEVC_RATE_CONTROL_SKIP_FRAME_ENABLE,
            ctx.skip_frame != 0,
        );
    }

    let extradata = props
        .component
        .buffer_property(AMF_VIDEO_ENCODER_HEVC_EXTRADATA)?;
    Ok(InitOutcome {
        query_timeout_supported,
        extradata,
    })
}

pub(crate) fn init_av1<C: ComponentApi>(
    component: &mut C,
    params: &SessionParams,
    options: &CodecOptions,
) -> Result<InitOutcome> {
    let mut ctx = options.clone();
    let mut props = Properties {
        component,
        var: variant::empty(),
    };

    if ctx.usage != -1 {
        props.int64(AMF_VIDEO_ENCODER_AV1_USAGE, ctx.usage);
    }
    props.component.set_property(
        AMF_VIDEO_ENCODER_AV1_FRAMESIZE,
        variant::size(params.width, params.height),
    );
    props.component.set_property(
        AMF_VIDEO_ENCODER_AV1_FRAMERATE,
        variant::rate(params.framerate.num, params.framerate.den),
    );

    let profile = match params.profile {
        AvProfile::Av1Main => AMF_VIDEO_ENCODER_AV1_PROFILE_MAIN,
        _ => 0,
    };
    if profile != 0 {
        props.int64(AMF_VIDEO_ENCODER_AV1_PROFILE, profile);
    }

    let mut bit_depth = ctx.bit_depth;
    if bit_depth == AMF_COLOR_BIT_DEPTH_UNDEFINED {
        bit_depth = if params.bit_depth >= 10 {
            AMF_COLOR_BIT_DEPTH_10
        } else {
            AMF_COLOR_BIT_DEPTH_8
        };
    }
    props.int64(AMF_VIDEO_ENCODER_AV1_COLOR_BIT_DEPTH, bit_depth);
    props.int64(
        AMF_VIDEO_ENCODER_AV1_OUTPUT_COLOR_PROFILE,
        color_profile(params.color.range, params.color.matrix),
    );
    props.boolean(
        AMF_VIDEO_ENCODER_AV1_OUTPUT_FULL_RANGE_COLOR,
        params.color.range == AVCOL_RANGE_JPEG,
    );
    if params.color.transfer_function != AVCOL_TRC_UNSPECIFIED {
        props.int64(
            AMF_VIDEO_ENCODER_AV1_OUTPUT_TRANSFER_CHARACTERISTIC,
            params.color.transfer_function,
        );
    }
    if params.color.primaries != AVCOL_PRI_UNSPECIFIED {
        props.int64(
            AMF_VIDEO_ENCODER_AV1_OUTPUT_COLOR_PRIMARIES,
            params.color.primaries,
        );
    }

    if ctx.level != -1 {
        props.int64(AMF_VIDEO_ENCODER_AV1_LEVEL, ctx.level);
    }
    if ctx.quality != -1 {
        props.int64(AMF_VIDEO_ENCODER_AV1_QUALITY_PRESET, ctx.quality);
    }
    if params.refs != -1 {
        props.int64(AMF_VIDEO_ENCODER_AV1_MAX_NUM_REFRAMES, params.refs);
    }
    if params.gop_size != -1 {
        props.int64(AMF_VIDEO_ENCODER_AV1_GOP_SIZE, params.gop_size);
    }
    if ctx.header_insertion_mode != -1 {
        props.int64(
            crate::constants::AMF_VIDEO_ENCODER_AV1_HEADER_INSERTION_MODE,
            ctx.header_insertion_mode,
        );
    }

    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_UNKNOWN {
        ctx.rate_control_mode = autodetect_rate_control(
            params,
            AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CBR,
            AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR,
        );
    }

    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CONSTANT_QP {
        props.int64(AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_PREENCODE, 0);
        if ctx.preencode != -1 && ctx.preencode != 0 {
            warn!("Preencode is not supported by cqp Rate Control Method, automatically disabled");
        }
    } else if ctx.preencode != -1 {
        props.int64(
            AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_PREENCODE,
            i64::from(ctx.preencode != 0),
        );
    }

    props.int64(
        AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD,
        ctx.rate_control_mode,
    );

    if params.rc_buffer_size != 0 {
        props.int64(AMF_VIDEO_ENCODER_AV1_VBV_BUFFER_SIZE, params.rc_buffer_size);
    }
    if ctx.enforce_hrd != -1 {
        props.boolean(AMF_VIDEO_ENCODER_AV1_ENFORCE_HRD, ctx.enforce_hrd != 0);
    }
    if ctx.filler_data != -1 {
        props.boolean(AMF_VIDEO_ENCODER_AV1_FILLER_DATA, ctx.filler_data != 0);
    }
    if params.bit_rate != 0 {
        props.int64(AMF_VIDEO_ENCODER_AV1_TARGET_BITRATE, params.bit_rate);
    }
    if ctx.rate_control_mode == AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CBR
        && params.bit_rate != 0
    {
        props.int64(AMF_VIDEO_ENCODER_AV1_PEAK_BITRATE, params.bit_rate);
    }
    if params.rc_max_rate != 0 {
        props.int64(AMF_VIDEO_ENCODER_AV1_PEAK_BITRATE, params.rc_max_rate);
    } else if ctx.rate_control_mode
        == AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_PEAK_CONSTRAINED_VBR
    {
        debug!(
            "rate control mode is vbr_peak but max_rate is not set, default max_rate will be applied."
        );
    }
    if params.bit_rate > 0 {
        ctx.rate_control_mode = AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_METHOD_CBR;
        debug!("Rate control turned to CBR");
    }

    props.int64(AMF_VIDEO_ENCODER_AV1_ALIGNMENT_MODE, ctx.align);
    if ctx.latency != -1 {
        props.int64(AMF_VIDEO_ENCODER_AV1_ENCODING_LATENCY_MODE, ctx.latency);
    }

    if ctx.preanalysis != -1 {
        props.boolean(
            AMF_VIDEO_ENCODER_AV1_PRE_ANALYSIS_ENABLE,
            ctx.preanalysis != 0,
        );
    }
    props.get(AMF_VIDEO_ENCODER_AV1_PRE_ANALYSIS_ENABLE);
    if props.var_truthy() {
        props.boolean(AMF_VIDEO_ENCODER_AV1_PRE_ANALYSIS_ENABLE, true);
        if ctx.pa_adaptive_mini_gop != -1 {
            props.boolean(
                AMF_VIDEO_ENCODER_AV1_ADAPTIVE_MINIGOP,
                ctx.pa_adaptive_mini_gop != 0,
            );
        }
        if ctx.pa_lookahead_buffer_depth != -1 {
            props.int64(AMF_PA_LOOKAHEAD_BUFFER_DEPTH, ctx.pa_lookahead_buffer_depth);
        }
    }

    b_frames(
        &mut props,
        &mut ctx,
        BFrameNames {
            adaptive_minigop: AMF_VIDEO_ENCODER_AV1_ADAPTIVE_MINIGOP,
            cap_bframes: AMF_VIDEO_ENCODER_AV1_CAP_BFRAMES,
            max_consecutive: AMF_VIDEO_ENCODER_AV1_MAX_CONSECUTIVE_BPICTURES,
            pattern: AMF_VIDEO_ENCODER_AV1_B_PIC_PATTERN,
            codec_label: "AV1",
        },
    );

    let query_timeout_supported = props.query_timeout(AMF_VIDEO_ENCODER_AV1_QUERY_TIMEOUT);

    props.init(params)?;

    if ctx.skip_frame != -1 {
        props.boolean(
            AMF_VIDEO_ENCODER_AV1_RATE_CONTROL_SKIP_FRAME,
            ctx.skip_frame != 0,
        );
    }

    let extradata = props
        .component
        .buffer_property(AMF_VIDEO_ENCODER_AV1_EXTRA_DATA)?;
    Ok(InitOutcome {
        query_timeout_supported,
        extradata,
    })
}

struct BFrameNames {
    adaptive_minigop: PCWSTR,
    cap_bframes: PCWSTR,
    max_consecutive: PCWSTR,
    pattern: PCWSTR,
    codec_label: &'static str,
}

fn b_frames<C: ComponentApi>(
    props: &mut Properties<'_, C>,
    ctx: &mut CodecOptions,
    names: BFrameNames,
) {
    let (status, adaptive) = props.component.get_property(names.adaptive_minigop);
    let is_adaptive = status == AMF_OK && variant::as_bool(&adaptive);
    if ctx.max_consecutive_b_frames == -1 && ctx.max_b_frames == -1 && !is_adaptive {
        return;
    }
    let Some((status, caps)) = props.component.caps_property(names.cap_bframes) else {
        return;
    };
    if status != AMF_OK {
        warn!("Unable to get {} B-frame capability.", names.codec_label);
        warn!("There will be no B-frame in bitstream.");
        return;
    }
    props.var = caps;
    if !variant::as_bool(&caps) {
        warn!(
            "The current GPU in use does not support {} B-frame encoding, there will be no B-frame in bitstream.",
            names.codec_label
        );
        return;
    }
    if is_adaptive {
        props.int64(names.max_consecutive, ADAPTIVE_B_FRAMES);
        if ctx.pa_lookahead_buffer_depth < 1 {
            props.int64(AMF_PA_LOOKAHEAD_BUFFER_DEPTH, ADAPTIVE_LOOKAHEAD_DEPTH);
        }
    } else if ctx.max_b_frames != -1 {
        let status = props.int64(names.pattern, ctx.max_b_frames);
        if status != AMF_OK {
            props.get(names.pattern);
            warn!(
                "B-frames={} is not supported by this GPU, switched to {}",
                ctx.max_b_frames,
                props.var_int() as i32
            );
            ctx.max_b_frames = i64::from(props.var_int() as i32);
        }
        props.int64(names.max_consecutive, ctx.max_b_frames);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::{
        AMF_VARIANT_BOOL, AMF_VARIANT_INT64, AMF_VARIANT_RATE, AMF_VARIANT_SIZE,
    };
    use crate::options::AmdOptions;
    use meta_deck_codec::{Codec, Colorspace, ColorspaceKind, DynamicRange, VideoConfig};

    #[derive(Default)]
    struct Recorder {
        calls: Vec<String>,
    }

    fn describe(value: &AmfVariant) -> String {
        match i64::from(value.kind) {
            AMF_VARIANT_BOOL => format!("bool {}", variant::as_bool(value)),
            AMF_VARIANT_INT64 => format!("int {}", variant::as_int64(value)),
            AMF_VARIANT_SIZE => {
                let size = unsafe { value.value.size_value };
                format!("size {}x{}", size.width, size.height)
            }
            AMF_VARIANT_RATE => {
                let rate = unsafe { value.value.rate_value };
                format!("rate {}/{}", rate.num, rate.den)
            }
            kind => format!("kind {kind}"),
        }
    }

    fn name(name: PCWSTR) -> String {
        unsafe { name.to_string() }.expect("property names are UTF-16")
    }

    impl ComponentApi for Recorder {
        fn set_property(&mut self, property: PCWSTR, value: AmfVariant) -> i32 {
            self.calls
                .push(format!("set {}={}", name(property), describe(&value)));
            AMF_OK
        }

        fn get_property(&mut self, property: PCWSTR) -> (i32, AmfVariant) {
            self.calls.push(format!("get {}", name(property)));
            (AMF_OK, variant::boolean(false))
        }

        fn caps_property(&mut self, property: PCWSTR) -> Option<(i32, AmfVariant)> {
            self.calls.push(format!("caps {}", name(property)));
            None
        }

        fn init(&mut self, format: i64, width: i32, height: i32) -> i32 {
            self.calls.push(format!("init {format} {width}x{height}"));
            AMF_OK
        }

        fn buffer_property(&mut self, property: PCWSTR) -> Result<Vec<u8>> {
            self.calls.push(format!("buffer {}", name(property)));
            Ok(vec![0, 0, 0, 1])
        }
    }

    fn session(codec: Codec, colorspace: Colorspace) -> (SessionParams, CodecOptions) {
        let mut video = VideoConfig::new(1920, 1080, 60, 20000, codec);
        if colorspace.bit_depth == 10 {
            video.dynamic_range = DynamicRange::Hdr10Bit;
        }
        let params = SessionParams::new(&video, &colorspace, 0, true, 0).expect("session");
        let options = CodecOptions::sunshine(codec, &AmdOptions::default(), &video, false);
        (params, options)
    }

    fn rec709_full() -> Colorspace {
        Colorspace {
            kind: ColorspaceKind::Rec709,
            full_range: true,
            bit_depth: 8,
        }
    }

    fn assert_contains_in_order(calls: &[String], expected: &[&str]) {
        let mut position = 0;
        for item in expected {
            match calls[position..].iter().position(|call| call == item) {
                Some(found) => position += found + 1,
                None => panic!("missing or out of order: {item}\n{}", calls.join("\n")),
            }
        }
    }

    #[test]
    fn h264_follows_amf_encode_init_h264_with_sunshine_options() {
        let (params, options) = session(Codec::H264, rec709_full());
        let mut recorder = Recorder::default();
        let outcome = init_h264(&mut recorder, &params, &options).expect("init");
        assert_eq!(outcome.extradata, vec![0, 0, 0, 1]);
        assert_eq!(
            recorder.calls,
            vec![
                "set Usage=int 1",
                "set FrameSize=size 1920x1080",
                "set FrameRate=rate 60/1",
                "set Profile=int 100",
                "set OutColorProfile=int 7",
                "set FullRangeColor=bool true",
                "set ColorBitDepth=int 8",
                "set OutColorTransferChar=int 1",
                "set OutColorPrimaries=int 1",
                "set RateControlPreanalysisEnable=int 0",
                "set QualityPreset=int 0",
                "set RateControlMethod=int 3",
                "set VBVBufferSize=int 333333",
                "set TargetBitrate=int 20000000",
                "set PeakBitrate=int 20000000",
                "set LowLatencyInternal=bool true",
                "get EnablePreAnalysis",
                "get AdaptiveMiniGOP",
                "get BPicturesPattern",
                "set EnableVBAQ=bool true",
                "set QueryTimeout=int 1",
                "get QueryTimeout",
                "init 1 1920x1080",
                "set EnforceHRD=bool false",
                "set FillerDataEnable=bool false",
                "set RateControlSkipFrameEnable=bool false",
                "set DeBlockingFilter=bool false",
                "set IDRPeriod=int 2147483647",
                "buffer ExtraData",
            ]
        );
    }

    #[test]
    fn hevc_main10_sets_bit_depth_level_and_header_mode() {
        let (params, options) = session(
            Codec::Hevc,
            Colorspace {
                kind: ColorspaceKind::Bt2020Sdr,
                full_range: false,
                bit_depth: 10,
            },
        );
        let mut recorder = Recorder::default();
        init_hevc(&mut recorder, &params, &options).expect("init");
        assert_contains_in_order(
            &recorder.calls,
            &[
                "set HevcUsage=int 1",
                "set HevcProfile=int 2",
                "set HevcProfileLevel=int 153",
                "set HevcQualityPreset=int 5",
                "set HevcColorBitDepth=int 10",
                "set HevcOutColorProfile=int 2",
                "set HevcOutColorTransferChar=int 14",
                "set HevcOutColorPrimaries=int 9",
                "set HevcGOPSPerIDR=int 1",
                "set HevcGOPSize=int 2147483647",
                "set HevcDeBlockingFilter=bool true",
                "set HevcHeaderInsertionMode=int 2",
                "set HevcRateControlMethod=int 1",
                "set HevcEnableVBAQ=bool true",
                "set LowLatencyInternal=bool true",
                "init 10 1920x1080",
                "set HevcRateControlSkipFrameEnable=bool false",
            ],
        );
    }

    #[test]
    fn av1_sets_lowest_latency_and_alignment() {
        let (params, options) = session(Codec::Av1, rec709_full());
        let mut recorder = Recorder::default();
        init_av1(&mut recorder, &params, &options).expect("init");
        assert_contains_in_order(
            &recorder.calls,
            &[
                "set Av1Usage=int 2",
                "set Av1Profile=int 1",
                "set Av1QualityPreset=int 70",
                "set Av1RateControlMethod=int 1",
                "set Av1AlignmentMode=int 3",
                "set Av1EncodingLatencyMode=int 3",
                "init 1 1920x1080",
            ],
        );
        assert!(
            !recorder.calls.iter().any(|call| call.contains("VBAQ")),
            "AV1 has no VBAQ option"
        );
    }

    #[test]
    fn ten_bit_h264_is_refused_after_the_color_properties() {
        let (mut params, options) = session(Codec::H264, rec709_full());
        params.bit_depth = 10;
        let mut recorder = Recorder::default();
        assert!(matches!(
            init_h264(&mut recorder, &params, &options),
            Err(AmfError::TenBitH264)
        ));
        assert_eq!(
            recorder.calls.last().map(String::as_str),
            Some("set FullRangeColor=bool true")
        );
    }

    #[test]
    fn color_profile_matches_av_amf_get_color_profile() {
        assert_eq!(color_profile(1, 1), 1);
        assert_eq!(color_profile(2, 1), 7);
        assert_eq!(color_profile(1, 6), 0);
        assert_eq!(color_profile(2, 6), 3);
        assert_eq!(color_profile(1, 9), 2);
        assert_eq!(color_profile(2, 9), 8);
        assert_eq!(color_profile(1, 0), -1);
    }
}
