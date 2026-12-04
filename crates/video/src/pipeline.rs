use std::thread;
use std::time::Duration;

use meta_deck_capture::Frame;
use tracing::error;

use crate::capabilities::EncoderCapabilities;
use crate::capture_thread::{CaptureShared, CaptureThreadArgs, capture_thread};
use crate::context::VideoContext;
use crate::encode_loop::{EncodeEnv, encode_run};
use crate::encode_session::{EncodeDevice, SessionCaps};
use crate::error::{Result, VideoError};
use crate::event::Event;
use crate::packet::HdrInfo;
use crate::settings::{ClientConfig, VideoSettings};
use crate::thread_util::{ThreadPriority, adjust_thread_priority};
use crate::touch_port::{PortDisplay, make_port};

const REINIT_POLL: Duration = Duration::from_millis(20);

pub struct VideoPipeline {
    settings: VideoSettings,
    capabilities: EncoderCapabilities,
}

struct ShutdownGuard {
    images: Event<Frame>,
    shutdown: Event<bool>,
}

impl Drop for ShutdownGuard {
    fn drop(&mut self) {
        self.images.stop();
        self.shutdown.raise(true);
    }
}

impl VideoPipeline {
    pub fn new(settings: VideoSettings, capabilities: EncoderCapabilities) -> Self {
        Self {
            settings,
            capabilities,
        }
    }

    pub fn settings(&self) -> &VideoSettings {
        &self.settings
    }

    pub fn capabilities(&self) -> &EncoderCapabilities {
        &self.capabilities
    }

    pub fn run(&self, client: ClientConfig, context: &VideoContext) -> Result<()> {
        let config = self.capabilities.resolve_dynamic_range(client);

        context.idr.raise(true);

        let images: Event<Frame> = Event::new();
        let guard = ShutdownGuard {
            images: images.clone(),
            shutdown: context.shutdown.clone(),
        };

        let shared = CaptureShared::new();
        shared.reinit_event.reset();
        let args = CaptureThreadArgs {
            shared: &shared,
            settings: &self.settings,
            config,
            images: images.clone(),
            switch_display: context.switch_display.clone(),
            display_cursor: &context.display_cursor,
        };

        let result = thread::scope(|scope| -> Result<()> {
            thread::Builder::new()
                .name("video::capture".to_owned())
                .spawn_scoped(scope, || capture_thread(&args))
                .map_err(VideoError::ThreadSpawn)?;

            let result = self.encode_side(&config, context, &images, &shared);
            shared.stop();
            result
        });

        drop(guard);
        result
    }

    fn encode_side(
        &self,
        config: &ClientConfig,
        context: &VideoContext,
        images: &Event<Frame>,
        shared: &CaptureShared,
    ) -> Result<()> {
        let env = EncodeEnv {
            settings: &self.settings,
            context,
            images,
            shared,
        };

        adjust_thread_priority(ThreadPriority::High);

        let mut frame_nr: i32 = 1;

        while !context.shutdown.peek() && images.running() {
            if shared.reinit_event.peek() {
                thread::sleep(REINIT_POLL);
                continue;
            }

            let Some(display) = shared.display() else {
                thread::yield_now();
                continue;
            };

            let device = EncodeDevice::new(&display, config, self.capabilities.encoder)?;
            let caps = SessionCaps::from_flags(self.capabilities.codec_flags(config.codec()));

            context.touch_port.raise(make_port(
                &PortDisplay::from_display_info(&display.info),
                config,
            ));

            let hdr_info = if device.colorspace().is_hdr() {
                match display.hdr_metadata {
                    Some(metadata) => HdrInfo::enabled_with(metadata),
                    None => {
                        error!(
                            "Couldn't get display hdr metadata when colorspace selection indicates it should have one"
                        );
                        HdrInfo::disabled()
                    }
                }
            } else {
                HdrInfo::disabled()
            };
            context.hdr.raise(hdr_info);

            encode_run(&mut frame_nr, &env, config, &display, device, caps);
        }

        Ok(())
    }
}
