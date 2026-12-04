use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CustomStreamParams {
    pub channel_count: usize,
    pub streams: usize,
    pub coupled_streams: usize,
    pub mapping: [u8; 8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioFlags {
    pub high_quality: bool,
    pub host_audio: bool,
    pub custom_surround_params: bool,
    pub continuous_audio: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioConfig {
    pub packet_duration: u32,
    pub channels: i32,
    pub mask: i32,
    pub custom_stream_params: CustomStreamParams,
    pub flags: AudioFlags,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VideoConfig {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StreamConfig {
    pub audio: AudioConfig,
    pub video: VideoConfig,
    pub packet_size: usize,
    pub min_required_fec_packets: usize,
    pub ml_feature_flags: u32,
    pub control_protocol_type: i32,
    pub audio_qos_type: i32,
    pub video_qos_type: i32,
    pub encryption_flags_enabled: u32,
    pub gcmap: Option<i32>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct LaunchSession {
    pub id: u32,
    pub gcm_key: [u8; 16],
    pub iv: [u8; 16],
    pub av_ping_payload: String,
    pub control_connect_data: u32,
    pub unique_id: String,
    pub client_cert: String,
}

impl fmt::Debug for LaunchSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LaunchSession")
            .field("id", &self.id)
            .field("control_connect_data", &self.control_connect_data)
            .field("unique_id", &self.unique_id)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionParams {
    pub config: StreamConfig,
    pub launch: LaunchSession,
}

impl SessionParams {
    pub fn input_session_id(&self) -> &str {
        if self.launch.client_cert.is_empty() {
            &self.launch.unique_id
        } else {
            &self.launch.client_cert
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(client_cert: &str) -> SessionParams {
        SessionParams {
            config: StreamConfig::default(),
            launch: LaunchSession {
                id: 1,
                gcm_key: [0; 16],
                iv: [0; 16],
                av_ping_payload: String::from("0123456789ABCDEF"),
                control_connect_data: 7,
                unique_id: String::from("0123456789ABCDEF"),
                client_cert: String::from(client_cert),
            },
        }
    }

    #[test]
    fn input_session_id_prefers_the_client_certificate() {
        assert_eq!(params("PEM").input_session_id(), "PEM");
        assert_eq!(params("").input_session_id(), "0123456789ABCDEF");
    }

    #[test]
    fn launch_session_debug_hides_key_material() {
        let text = format!("{:?}", params("PEM").launch);
        assert!(!text.contains("gcm_key"));
        assert!(!text.contains("client_cert"));
    }
}
