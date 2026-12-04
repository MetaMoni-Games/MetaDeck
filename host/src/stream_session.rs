use std::sync::Arc;

use meta_deck_gamestream::{
    HostFuture, SessionState, StreamConfig as GsStreamConfig, StreamSession, StreamStartError,
    StreamStartRequest,
};
use meta_deck_stream as stream;
use meta_deck_stream::{Session, SessionParams};

pub struct HostStreamSession {
    session: Arc<Session>,
}

impl HostStreamSession {
    pub fn new(session: Arc<Session>) -> Self {
        Self { session }
    }
}

impl StreamSession for HostStreamSession {
    fn state(&self) -> SessionState {
        match self.session.state() {
            stream::SessionState::Stopped => SessionState::Stopped,
            stream::SessionState::Stopping => SessionState::Stopping,
            stream::SessionState::Starting => SessionState::Starting,
            stream::SessionState::Running => SessionState::Running,
        }
    }

    fn client_cert(&self) -> &str {
        self.session.client_cert()
    }

    fn stop(&self) -> HostFuture<'_, ()> {
        let session = Arc::clone(&self.session);
        Box::pin(async move {
            let joined = tokio::task::spawn_blocking(move || {
                session.stop();
                session.join();
            })
            .await;
            if joined.is_err() {
                tracing::error!("Session stop task failed");
            }
        })
    }
}

fn convert<T, U>(value: T, what: &str) -> Result<U, StreamStartError>
where
    U: TryFrom<T>,
{
    U::try_from(value).map_err(|_| StreamStartError(format!("invalid stream parameter: {what}")))
}

fn stream_config(config: &GsStreamConfig) -> Result<stream::StreamConfig, StreamStartError> {
    let audio = &config.audio;
    let custom = &audio.custom_stream_params;
    let video = &config.video;
    Ok(stream::StreamConfig {
        audio: stream::AudioConfig {
            packet_duration: convert(audio.packet_duration, "audio packet duration")?,
            channels: audio.channels,
            mask: audio.mask,
            custom_stream_params: stream::CustomStreamParams {
                channel_count: convert(custom.channel_count, "surround channel count")?,
                streams: convert(custom.streams, "surround streams")?,
                coupled_streams: convert(custom.coupled_streams, "surround coupled streams")?,
                mapping: custom.mapping,
            },
            flags: stream::AudioFlags {
                high_quality: audio.flags.high_quality,
                host_audio: audio.flags.host_audio,
                custom_surround_params: audio.flags.custom_surround_params,
                continuous_audio: audio.flags.continuous_audio,
            },
        },
        video: stream::VideoConfig {
            width: video.width,
            height: video.height,
            framerate: video.framerate,
            framerate_x100: video.framerate_x100,
            bitrate: video.bitrate,
            slices_per_frame: video.slices_per_frame,
            num_ref_frames: video.num_ref_frames,
            encoder_csc_mode: video.encoder_csc_mode,
            video_format: video.video_format,
            dynamic_range: video.dynamic_range,
            chroma_sampling_type: video.chroma_sampling_type,
            enable_intra_refresh: video.enable_intra_refresh,
        },
        packet_size: convert(config.packet_size, "packet size")?,
        min_required_fec_packets: convert(
            config.min_required_fec_packets,
            "minimum required FEC packets",
        )?,
        ml_feature_flags: convert(config.ml_feature_flags, "feature flags")?,
        control_protocol_type: config.control_protocol_type,
        audio_qos_type: config.audio_qos_type,
        video_qos_type: config.video_qos_type,
        encryption_flags_enabled: config.encryption_flags_enabled,
        gcmap: None,
    })
}

pub fn session_params(request: &StreamStartRequest) -> Result<SessionParams, StreamStartError> {
    let launch = &request.launch_session;
    let gcm_key: [u8; 16] = launch
        .gcm_key
        .as_slice()
        .try_into()
        .map_err(|_| StreamStartError("the session key is not 16 bytes".to_owned()))?;
    Ok(SessionParams {
        config: stream_config(&request.config)?,
        launch: stream::LaunchSession {
            id: launch.id,
            gcm_key,
            iv: launch.iv,
            av_ping_payload: launch.av_ping_payload.clone(),
            control_connect_data: launch.control_connect_data,
            unique_id: launch.unique_id.clone(),
            client_cert: launch.client_cert.clone(),
        },
    })
}
