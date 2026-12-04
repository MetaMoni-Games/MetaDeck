use std::sync::Arc;
use std::time::{Duration, Instant};

use meta_deck_capture::Frame;
use tracing::error;

use crate::capture_thread::CaptureShared;
use crate::context::VideoContext;
use crate::display::DisplayShared;
use crate::encode_session::{EncodeDevice, EncodeSession, SessionCaps, log_session_failure};
use crate::encoder_kind::EncoderKind;
use crate::event::Event;
use crate::minimum_fps::MinimumFps;
use crate::packet::VideoPacket;
use crate::settings::{ClientConfig, VideoSettings};

pub struct EncodeEnv<'a> {
    pub settings: &'a VideoSettings,
    pub context: &'a VideoContext,
    pub images: &'a Event<Frame>,
    pub shared: &'a CaptureShared,
}

pub fn should_wait_for_image(requested_idr_frame: bool, image_pending: bool) -> bool {
    !requested_idr_frame || image_pending
}

pub fn should_stop_encoding(
    shutdown: bool,
    images_running: bool,
    reinit_pending: bool,
    frame_nr: i32,
) -> bool {
    shutdown || !images_running || (reinit_pending && frame_nr > 1)
}

fn packet_timestamp(
    encoder: EncoderKind,
    frame_index: u64,
    frame_nr: i32,
    frame_timestamp: Option<Instant>,
) -> Option<Instant> {
    match encoder {
        EncoderKind::Nvenc => frame_timestamp,
        EncoderKind::Amdvce => {
            if i64::try_from(frame_index).ok() == Some(i64::from(frame_nr)) {
                frame_timestamp
            } else {
                None
            }
        }
    }
}

fn encode(
    frame_nr: i32,
    session: &mut EncodeSession,
    env: &EncodeEnv<'_>,
    frame_timestamp: Option<Instant>,
) -> bool {
    match session.encode_frame(i64::from(frame_nr)) {
        Ok(frames) => {
            for frame in frames {
                let frame_timestamp =
                    packet_timestamp(session.kind(), frame.frame_index, frame_nr, frame_timestamp);
                env.context.packets.raise(VideoPacket {
                    frame,
                    frame_timestamp,
                });
            }
            true
        }
        Err(_) => false,
    }
}

fn run_session(
    frame_nr: &mut i32,
    session: &mut EncodeSession,
    env: &EncodeEnv<'_>,
    config: &ClientConfig,
    display: &DisplayShared,
) {
    let minimum_fps = MinimumFps::new(env.settings.minimum_fps_target, config.framerate);
    minimum_fps.log();

    let Some(dummy) = display.dummy.as_ref() else {
        return;
    };
    if session.convert(dummy).is_err() {
        return;
    }

    loop {
        let mut requested_idr_frame = false;

        while env.context.invalidate_ref_frames.peek() {
            if let Some((first_frame, last_frame)) = env
                .context
                .invalidate_ref_frames
                .pop_timeout(Duration::ZERO)
            {
                session.invalidate_ref_frames(first_frame, last_frame);
            }
        }

        if env.context.idr.peek() {
            requested_idr_frame = true;
            env.context.idr.try_pop();
        }

        if requested_idr_frame {
            session.request_idr_frame();
        }

        let mut frame_timestamp: Option<Instant> = None;

        if should_wait_for_image(requested_idr_frame, env.images.peek()) {
            if let Some(image) = env.images.pop_timeout(minimum_fps.max_frametime) {
                frame_timestamp = image.timestamp();
                if let Err(source) = session.convert(&image) {
                    error!("Could not convert image: {source}");
                    return;
                }
            } else if !env.images.running() {
                break;
            }
        }

        if should_stop_encoding(
            env.context.shutdown.peek(),
            env.images.running(),
            env.shared.reinit_event.peek(),
            *frame_nr,
        ) {
            break;
        }

        let current = *frame_nr;
        *frame_nr += 1;
        if !encode(current, session, env, frame_timestamp) {
            error!("Could not encode video packet");
            return;
        }

        session.request_normal_frame();

        meta_deck_winsys::streaming::enable_mouse_keys();
    }
}

pub fn encode_run(
    frame_nr: &mut i32,
    env: &EncodeEnv<'_>,
    config: &ClientConfig,
    display: &Arc<DisplayShared>,
    device: EncodeDevice,
    caps: SessionCaps,
) {
    let mut session = match EncodeSession::create(device, config, env.settings, caps) {
        Ok(session) => session,
        Err(source) => {
            log_session_failure(&source);
            return;
        }
    };

    run_session(frame_nr, &mut session, env, config, display);

    session.into_async_teardown();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_an_image_unless_an_idr_is_due_and_nothing_is_pending() {
        assert!(should_wait_for_image(false, false));
        assert!(should_wait_for_image(false, true));
        assert!(should_wait_for_image(true, true));
        assert!(!should_wait_for_image(true, false));
    }

    #[test]
    fn stops_on_shutdown_or_stopped_images() {
        assert!(should_stop_encoding(true, true, false, 1));
        assert!(should_stop_encoding(false, false, false, 1));
        assert!(!should_stop_encoding(false, true, false, 1));
    }

    #[test]
    fn avcodec_packets_carry_the_timestamp_only_for_their_own_frame() {
        let now = Some(Instant::now());
        assert_eq!(packet_timestamp(EncoderKind::Nvenc, 3, 5, now), now);
        assert_eq!(packet_timestamp(EncoderKind::Amdvce, 5, 5, now), now);
        assert_eq!(packet_timestamp(EncoderKind::Amdvce, 4, 5, now), None);
    }

    #[test]
    fn reinit_only_stops_after_the_first_frame_was_encoded() {
        assert!(!should_stop_encoding(false, true, true, 1));
        assert!(should_stop_encoding(false, true, true, 2));
    }
}
