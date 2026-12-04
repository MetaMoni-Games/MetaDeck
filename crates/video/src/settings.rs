use meta_deck_amf::AmdOptions;
use meta_deck_nvenc::{
    ChromaSampling, Codec, DynamicRange, NvencOptions, NvidiaHostOptions, VideoConfig,
};
use tracing::error;

use crate::error::{Result, VideoError};

#[derive(Clone, Debug, PartialEq)]
pub struct VideoSettings {
    pub adapter_name: String,
    pub output_name: String,
    pub hevc_mode: i32,
    pub av1_mode: i32,
    pub max_bitrate: i32,
    pub minimum_fps_target: f64,
    pub nvenc: NvencOptions,
    pub nvidia_host: NvidiaHostOptions,
    pub amd: AmdOptions,
    pub fp16_sdr_gamma_encoded: bool,
    pub force_video_header_replace: bool,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            adapter_name: String::new(),
            output_name: String::new(),
            hevc_mode: 0,
            av1_mode: 0,
            max_bitrate: 0,
            minimum_fps_target: 0.0,
            nvenc: NvencOptions::default(),
            nvidia_host: NvidiaHostOptions::default(),
            amd: AmdOptions::default(),
            fp16_sdr_gamma_encoded: false,
            force_video_header_replace: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientConfig {
    pub width: i32,
    pub height: i32,
    pub framerate: i32,
    pub framerate_x100: i32,
    pub bitrate: i32,
    pub slices_per_frame: i32,
    pub num_ref_frames: i32,
    pub encoder_csc_mode: i32,
    pub video_format: i32,
    pub dynamic_range: i32,
    pub chroma_sampling_type: i32,
    pub enable_intra_refresh: i32,
}

impl ClientConfig {
    pub fn codec(&self) -> Codec {
        match Codec::from_video_format(self.video_format) {
            Some(codec) => codec,
            None => {
                error!(
                    "Unknown video format {}, falling back to H.264",
                    self.video_format
                );
                Codec::H264
            }
        }
    }

    pub fn is_hdr_requested(&self) -> bool {
        self.dynamic_range > 0
    }

    pub fn is_yuv444(&self) -> bool {
        self.chroma_sampling_type == 1
    }

    pub fn to_video_config(&self) -> Result<VideoConfig> {
        Ok(VideoConfig {
            width: non_negative("width", self.width)?,
            height: non_negative("height", self.height)?,
            framerate: non_negative("framerate", self.framerate)?,
            framerate_x100: non_negative("framerateX100", self.framerate_x100)?,
            bitrate_kbps: non_negative("bitrate", self.bitrate)?,
            slices_per_frame: non_negative("slicesPerFrame", self.slices_per_frame)?,
            num_ref_frames: non_negative("numRefFrames", self.num_ref_frames)?,
            encoder_csc_mode: non_negative("encoderCscMode", self.encoder_csc_mode)?,
            codec: self.codec(),
            dynamic_range: DynamicRange::from_raw(self.dynamic_range),
            chroma_sampling: ChromaSampling::from_raw(self.chroma_sampling_type),
            intra_refresh: self.enable_intra_refresh == 1,
        })
    }
}

fn non_negative(name: &str, value: i32) -> Result<u32> {
    u32::try_from(value)
        .map_err(|_| VideoError::InvalidConfig(format!("{name} must not be negative: {value}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> ClientConfig {
        ClientConfig {
            width: 1920,
            height: 1080,
            framerate: 60,
            framerate_x100: 0,
            bitrate: 20000,
            slices_per_frame: 1,
            num_ref_frames: 0,
            encoder_csc_mode: 1,
            video_format: 1,
            dynamic_range: 0,
            chroma_sampling_type: 0,
            enable_intra_refresh: 0,
        }
    }

    #[test]
    fn maps_every_field_to_the_nvenc_config() {
        let mut client = config();
        client.framerate_x100 = 5994;
        client.dynamic_range = 1;
        client.chroma_sampling_type = 1;
        client.enable_intra_refresh = 1;
        client.video_format = 2;
        let video = client.to_video_config().expect("valid config");
        assert_eq!((video.width, video.height), (1920, 1080));
        assert_eq!(video.framerate, 60);
        assert_eq!(video.framerate_x100, 5994);
        assert_eq!(video.bitrate_kbps, 20000);
        assert_eq!(video.codec, Codec::Av1);
        assert_eq!(video.dynamic_range, DynamicRange::Hdr10Bit);
        assert_eq!(video.chroma_sampling, ChromaSampling::Yuv444);
        assert!(video.intra_refresh);
    }

    #[test]
    fn intra_refresh_only_when_exactly_one() {
        let mut client = config();
        client.enable_intra_refresh = 2;
        assert!(!client.to_video_config().expect("valid").intra_refresh);
    }

    #[test]
    fn unknown_video_format_falls_back_to_h264() {
        let mut client = config();
        client.video_format = 9;
        assert_eq!(client.codec(), Codec::H264);
    }

    #[test]
    fn negative_values_are_rejected() {
        let mut client = config();
        client.width = -1;
        assert!(client.to_video_config().is_err());
    }

    #[test]
    fn default_settings_match_config_cpp() {
        let settings = VideoSettings::default();
        assert_eq!(settings.hevc_mode, 0);
        assert_eq!(settings.av1_mode, 0);
        assert_eq!(settings.max_bitrate, 0);
        assert_eq!(settings.minimum_fps_target, 0.0);
        assert!(settings.nvidia_host.realtime_hags);
        assert!(!settings.fp16_sdr_gamma_encoded);
    }
}
