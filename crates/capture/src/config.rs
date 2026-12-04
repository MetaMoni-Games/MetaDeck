#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptureConfig {
    pub adapter_name: String,
    pub output_name: String,
    pub framerate: u32,
    pub framerate_x100: u32,
    pub hdr_requested: bool,
    pub nv_realtime_hags: bool,
    pub fp16_sdr_gamma_encoded: bool,
}

impl CaptureConfig {
    pub fn for_stream(framerate: u32) -> CaptureConfig {
        CaptureConfig {
            adapter_name: String::new(),
            output_name: String::new(),
            framerate,
            framerate_x100: 0,
            hdr_requested: false,
            nv_realtime_hags: true,
            fp16_sdr_gamma_encoded: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_sunshine_video_config() {
        let config = CaptureConfig::for_stream(60);
        assert_eq!(config.framerate, 60);
        assert_eq!(config.framerate_x100, 0);
        assert!(config.adapter_name.is_empty());
        assert!(config.output_name.is_empty());
        assert!(config.nv_realtime_hags);
        assert!(!config.fp16_sdr_gamma_encoded);
        assert!(!config.hdr_requested);
    }
}
