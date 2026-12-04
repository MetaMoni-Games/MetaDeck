use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use meta_deck_capture::HdrMetadata as CaptureHdrMetadata;
use meta_deck_proto::{HdrMetadata, StreamTouchPort};
use meta_deck_stream::{
    HdrInfo as StreamHdrInfo, VideoPacket as StreamVideoPacket, VideoSource, VideoSourceContext,
};
use meta_deck_video::{
    ClientConfig, EncoderCapabilities, VideoContext, VideoPacket, VideoPipeline, VideoSettings,
    VideoTouchPort,
};

pub const POLL_INTERVAL: Duration = Duration::from_millis(2);

pub struct VideoBridge {
    settings: VideoSettings,
    capabilities: EncoderCapabilities,
    context: VideoContext,
    reprobe_requested: Arc<AtomicBool>,
}

impl VideoBridge {
    pub fn new(
        settings: VideoSettings,
        capabilities: EncoderCapabilities,
        context: VideoContext,
        reprobe_requested: Arc<AtomicBool>,
    ) -> Self {
        Self {
            settings,
            capabilities,
            context,
            reprobe_requested,
        }
    }
}

fn client_config(config: &meta_deck_stream::VideoConfig) -> ClientConfig {
    ClientConfig {
        width: config.width,
        height: config.height,
        framerate: config.framerate,
        framerate_x100: config.framerate_x100,
        bitrate: config.bitrate,
        slices_per_frame: config.slices_per_frame,
        num_ref_frames: config.num_ref_frames,
        encoder_csc_mode: config.encoder_csc_mode,
        video_format: config.video_format,
        dynamic_range: config.dynamic_range,
        chroma_sampling_type: config.chroma_sampling_type,
        enable_intra_refresh: config.enable_intra_refresh,
    }
}

fn hdr_metadata(metadata: &CaptureHdrMetadata) -> HdrMetadata {
    HdrMetadata {
        display_primaries: metadata.display_primaries.map(|point| [point.x, point.y]),
        white_point: [metadata.white_point.x, metadata.white_point.y],
        max_display_luminance: metadata.max_display_luminance,
        min_display_luminance: metadata.min_display_luminance,
        max_content_light_level: metadata.max_content_light_level,
        max_frame_average_light_level: metadata.max_frame_average_light_level,
        max_full_frame_luminance: metadata.max_full_frame_luminance,
    }
}

pub fn touch_port(port: &VideoTouchPort) -> StreamTouchPort {
    StreamTouchPort {
        port: port.port,
        env_width: port.env_width,
        env_height: port.env_height,
        client_offset_x: port.client_offset_x,
        client_offset_y: port.client_offset_y,
        scalar_inv: port.scalar_inv,
        scalar_tpcoords: port.scalar_tpcoords,
        env_logical_width: port.env_logical_width,
        env_logical_height: port.env_logical_height,
    }
}

fn packet(packet: VideoPacket) -> StreamVideoPacket {
    StreamVideoPacket {
        frame: packet.frame,
        frame_timestamp: packet.frame_timestamp,
        replacements: Vec::new(),
    }
}

impl VideoSource for VideoBridge {
    fn run(self: Box<Self>, context: VideoSourceContext) {
        let VideoBridge {
            settings,
            capabilities,
            context: video,
            reprobe_requested,
        } = *self;
        let client = client_config(&context.config);
        let pipeline = VideoPipeline::new(settings, capabilities);
        let pipeline_context = video.clone();
        let spawned = thread::Builder::new()
            .name(String::from("video::pipeline"))
            .spawn(move || {
                if let Err(error) = pipeline.run(client, &pipeline_context) {
                    tracing::error!("Video pipeline ended with an error: {error}");
                    reprobe_requested.store(true, Ordering::SeqCst);
                }
            });
        let handle = match spawned {
            Ok(handle) => handle,
            Err(error) => {
                tracing::error!("Failed to start the video pipeline thread: {error}");
                return;
            }
        };

        while !context.shutdown.is_raised() {
            if context.idr_requests.take().is_some() {
                video.idr.raise(true);
            }
            if let Some(range) = context.invalidate_ref_frames.take() {
                video.invalidate_ref_frames.raise(range);
            }
            if let Some(info) = video.hdr.try_pop() {
                context.hdr.raise(StreamHdrInfo {
                    enabled: info.enabled,
                    metadata: hdr_metadata(&info.metadata),
                });
            }
            if let Some(port) = video.touch_port.try_pop() {
                context.touch_port.raise(touch_port(&port));
            }
            match video.packets.pop_timeout(POLL_INTERVAL) {
                Some(next) => {
                    context.frames.send(packet(next));
                }
                None => {
                    if handle.is_finished() {
                        break;
                    }
                }
            }
        }

        video.shutdown.raise(true);
        video.packets.stop();
        if handle.join().is_err() {
            tracing::error!("Video pipeline thread panicked");
        }
    }
}
