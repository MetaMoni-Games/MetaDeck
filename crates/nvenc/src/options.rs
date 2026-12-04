use tracing::warn;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TwoPass {
    Disabled,
    #[default]
    QuarterResolution,
    FullResolution,
}

impl TwoPass {
    pub fn from_config_value(value: &str) -> Self {
        match value {
            "disabled" => Self::Disabled,
            "quarter_res" => Self::QuarterResolution,
            "full_res" => Self::FullResolution,
            _ => {
                warn!("config: unknown nvenc_twopass value: {value}");
                Self::QuarterResolution
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SplitFrameEncoding {
    Disabled,
    #[default]
    DriverDecides,
    ForceEnabled,
}

impl SplitFrameEncoding {
    pub fn from_config_value(value: &str) -> Self {
        match value {
            "disabled" => Self::Disabled,
            "driver_decides" => Self::DriverDecides,
            "enabled" => Self::ForceEnabled,
            _ => {
                warn!("config: unknown nvenc_split_encode value: {value}");
                Self::DriverDecides
            }
        }
    }
}

pub const QUALITY_PRESET_RANGE: (i32, i32) = (1, 7);
pub const VBV_PERCENTAGE_INCREASE_RANGE: (i32, i32) = (0, 400);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NvencOptions {
    pub quality_preset: i32,
    pub two_pass: TwoPass,
    pub vbv_percentage_increase: i32,
    pub weighted_prediction: bool,
    pub adaptive_quantization: bool,
    pub enable_min_qp: bool,
    pub min_qp_h264: u32,
    pub min_qp_hevc: u32,
    pub min_qp_av1: u32,
    pub h264_cavlc: bool,
    pub insert_filler_data: bool,
    pub split_frame_encoding: SplitFrameEncoding,
}

impl Default for NvencOptions {
    fn default() -> Self {
        Self {
            quality_preset: 1,
            two_pass: TwoPass::QuarterResolution,
            vbv_percentage_increase: 0,
            weighted_prediction: false,
            adaptive_quantization: false,
            enable_min_qp: false,
            min_qp_h264: 19,
            min_qp_hevc: 23,
            min_qp_av1: 23,
            h264_cavlc: false,
            insert_filler_data: false,
            split_frame_encoding: SplitFrameEncoding::DriverDecides,
        }
    }
}

impl NvencOptions {
    pub fn set_quality_preset(&mut self, value: i32) {
        if (QUALITY_PRESET_RANGE.0..=QUALITY_PRESET_RANGE.1).contains(&value) {
            self.quality_preset = value;
        }
    }

    pub fn set_vbv_percentage_increase(&mut self, value: i32) {
        if (VBV_PERCENTAGE_INCREASE_RANGE.0..=VBV_PERCENTAGE_INCREASE_RANGE.1).contains(&value) {
            self.vbv_percentage_increase = value;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvidiaHostOptions {
    pub realtime_hags: bool,
    pub opengl_vulkan_on_dxgi: bool,
    pub high_power_mode: bool,
}

impl Default for NvidiaHostOptions {
    fn default() -> Self {
        Self {
            realtime_hags: true,
            opengl_vulkan_on_dxgi: true,
            high_power_mode: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_sunshine_nvenc_config() {
        let options = NvencOptions::default();
        assert_eq!(options.quality_preset, 1);
        assert_eq!(options.two_pass, TwoPass::QuarterResolution);
        assert_eq!(options.vbv_percentage_increase, 0);
        assert!(!options.weighted_prediction);
        assert!(!options.adaptive_quantization);
        assert!(!options.enable_min_qp);
        assert_eq!(options.min_qp_h264, 19);
        assert_eq!(options.min_qp_hevc, 23);
        assert_eq!(options.min_qp_av1, 23);
        assert!(!options.h264_cavlc);
        assert!(!options.insert_filler_data);
        assert_eq!(
            options.split_frame_encoding,
            SplitFrameEncoding::DriverDecides
        );
    }

    #[test]
    fn host_option_defaults_are_enabled() {
        let options = NvidiaHostOptions::default();
        assert!(options.realtime_hags);
        assert!(options.opengl_vulkan_on_dxgi);
        assert!(options.high_power_mode);
    }

    #[test]
    fn two_pass_parses_config_values() {
        assert_eq!(TwoPass::from_config_value("disabled"), TwoPass::Disabled);
        assert_eq!(
            TwoPass::from_config_value("quarter_res"),
            TwoPass::QuarterResolution
        );
        assert_eq!(
            TwoPass::from_config_value("full_res"),
            TwoPass::FullResolution
        );
        assert_eq!(
            TwoPass::from_config_value("bogus"),
            TwoPass::QuarterResolution
        );
    }

    #[test]
    fn split_encode_parses_config_values() {
        assert_eq!(
            SplitFrameEncoding::from_config_value("disabled"),
            SplitFrameEncoding::Disabled
        );
        assert_eq!(
            SplitFrameEncoding::from_config_value("driver_decides"),
            SplitFrameEncoding::DriverDecides
        );
        assert_eq!(
            SplitFrameEncoding::from_config_value("enabled"),
            SplitFrameEncoding::ForceEnabled
        );
        assert_eq!(
            SplitFrameEncoding::from_config_value("bogus"),
            SplitFrameEncoding::DriverDecides
        );
    }

    #[test]
    fn out_of_range_values_keep_the_current_setting() {
        let mut options = NvencOptions::default();
        options.set_quality_preset(4);
        assert_eq!(options.quality_preset, 4);
        options.set_quality_preset(0);
        options.set_quality_preset(8);
        assert_eq!(options.quality_preset, 4);
        options.set_vbv_percentage_increase(400);
        assert_eq!(options.vbv_percentage_increase, 400);
        options.set_vbv_percentage_increase(401);
        options.set_vbv_percentage_increase(-1);
        assert_eq!(options.vbv_percentage_increase, 400);
    }
}
