use crate::bindings::NV_ENC_CAPS;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CodecCaps {
    pub width_max: i32,
    pub height_max: i32,
    pub support_10bit_encode: bool,
    pub support_yuv444_encode: bool,
    pub async_encode_support: bool,
    pub support_ref_pic_invalidation: bool,
    pub support_custom_vbv_buf_size: bool,
    pub support_multiple_ref_frames: bool,
    pub support_cabac: bool,
    pub support_intra_refresh: bool,
    pub single_slice_intra_refresh: bool,
    pub support_weighted_prediction: bool,
    pub num_encoder_engines: i32,
}

impl CodecCaps {
    pub(crate) fn query(mut get_cap: impl FnMut(NV_ENC_CAPS) -> i32) -> Self {
        Self {
            width_max: get_cap(NV_ENC_CAPS::NV_ENC_CAPS_WIDTH_MAX),
            height_max: get_cap(NV_ENC_CAPS::NV_ENC_CAPS_HEIGHT_MAX),
            support_10bit_encode: get_cap(NV_ENC_CAPS::NV_ENC_CAPS_SUPPORT_10BIT_ENCODE) != 0,
            support_yuv444_encode: get_cap(NV_ENC_CAPS::NV_ENC_CAPS_SUPPORT_YUV444_ENCODE) != 0,
            async_encode_support: get_cap(NV_ENC_CAPS::NV_ENC_CAPS_ASYNC_ENCODE_SUPPORT) != 0,
            support_ref_pic_invalidation: get_cap(
                NV_ENC_CAPS::NV_ENC_CAPS_SUPPORT_REF_PIC_INVALIDATION,
            ) != 0,
            support_custom_vbv_buf_size: get_cap(
                NV_ENC_CAPS::NV_ENC_CAPS_SUPPORT_CUSTOM_VBV_BUF_SIZE,
            ) != 0,
            support_multiple_ref_frames: get_cap(
                NV_ENC_CAPS::NV_ENC_CAPS_SUPPORT_MULTIPLE_REF_FRAMES,
            ) != 0,
            support_cabac: get_cap(NV_ENC_CAPS::NV_ENC_CAPS_SUPPORT_CABAC) != 0,
            support_intra_refresh: get_cap(NV_ENC_CAPS::NV_ENC_CAPS_SUPPORT_INTRA_REFRESH) != 0,
            single_slice_intra_refresh: get_cap(
                NV_ENC_CAPS::NV_ENC_CAPS_SINGLE_SLICE_INTRA_REFRESH,
            ) != 0,
            support_weighted_prediction: get_cap(
                NV_ENC_CAPS::NV_ENC_CAPS_SUPPORT_WEIGHTED_PREDICTION,
            ) != 0,
            num_encoder_engines: get_cap(NV_ENC_CAPS::NV_ENC_CAPS_NUM_ENCODER_ENGINES),
        }
    }
}
