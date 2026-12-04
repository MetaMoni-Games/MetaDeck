use crate::bindings::{NV_ENC_CONFIG, NV_ENC_CONFIG_AV1, NV_ENC_CONFIG_H264, NV_ENC_CONFIG_HEVC};

pub(crate) fn h264_config(config: &NV_ENC_CONFIG) -> NV_ENC_CONFIG_H264 {
    unsafe { config.encodeCodecConfig.h264Config }
}

pub(crate) fn hevc_config(config: &NV_ENC_CONFIG) -> NV_ENC_CONFIG_HEVC {
    unsafe { config.encodeCodecConfig.hevcConfig }
}

pub(crate) fn av1_config(config: &NV_ENC_CONFIG) -> NV_ENC_CONFIG_AV1 {
    unsafe { config.encodeCodecConfig.av1Config }
}

pub(crate) fn set_h264_config(config: &mut NV_ENC_CONFIG, h264: NV_ENC_CONFIG_H264) {
    config.encodeCodecConfig.h264Config = h264;
}

pub(crate) fn set_hevc_config(config: &mut NV_ENC_CONFIG, hevc: NV_ENC_CONFIG_HEVC) {
    config.encodeCodecConfig.hevcConfig = hevc;
}

pub(crate) fn set_av1_config(config: &mut NV_ENC_CONFIG, av1: NV_ENC_CONFIG_AV1) {
    config.encodeCodecConfig.av1Config = av1;
}
