use std::thread;
use std::time::{Duration, Instant};

use tracing::warn;

use crate::capture_status::{Capture, CursorMode, Stop};
use crate::duplicator::Duplicator;
use crate::frame::Frame;
use crate::framerate::{Rational, adjust_client_frame_rate, pacing_sleep_target};
use crate::periodic_stats::SleepOvershootLogger;
use crate::process_state::DisplayRequiredGuard;

const NEW_GROUP_TIMEOUT: Duration = Duration::from_millis(200);
const IDLE_SLEEP: Duration = Duration::from_millis(10);

pub struct CaptureLoop<'a> {
    duplicator: &'a mut Duplicator,
    group_start: Option<Instant>,
    group_frames: u32,
    client_frame_rate_adjusted: Rational,
    overshoot_logger: SleepOvershootLogger,
    _display_required: DisplayRequiredGuard,
}

impl Duplicator {
    pub fn capture_loop(&mut self) -> CaptureLoop<'_> {
        let client_frame_rate_adjusted = adjust_client_frame_rate(
            self.client_frame_rate,
            self.client_frame_rate_strict,
            self.info().refresh_rate,
            self.info().refresh_rate_rounded,
        );

        CaptureLoop {
            duplicator: self,
            group_start: None,
            group_frames: 0,
            client_frame_rate_adjusted,
            overshoot_logger: SleepOvershootLogger::new(),
            _display_required: DisplayRequiredGuard::acquire(),
        }
    }
}

impl CaptureLoop<'_> {
    pub fn frame_rate(&self) -> Rational {
        self.client_frame_rate_adjusted
    }

    fn reset_group(&mut self) {
        self.group_start = None;
        self.group_frames = 0;
    }

    pub fn next(&mut self, cursor: CursorMode) -> Capture {
        if !self.duplicator.is_current() {
            return Capture::Reinit;
        }

        let mut status: std::result::Result<Option<Frame>, Stop> = Ok(None);

        if let Some(group_start) = self.group_start {
            let sleep_target = pacing_sleep_target(
                group_start,
                self.group_frames,
                self.client_frame_rate_adjusted,
            );
            let now = Instant::now();

            if sleep_target <= now {
                self.reset_group();
                status = Err(Stop::Timeout);
            } else {
                self.duplicator.timer.sleep_for(sleep_target - now);
                self.overshoot_logger.first_point(sleep_target);
                self.overshoot_logger.second_point_now_and_log();

                match self.duplicator.snapshot_step(Duration::ZERO, cursor) {
                    Ok(frame) => {
                        self.group_frames += 1;
                        status = Ok(Some(frame));
                    }
                    Err(stop) => {
                        self.reset_group();
                        status = Err(stop);
                    }
                }
            }
        }

        let starts_new_group = match &status {
            Err(Stop::Timeout) => true,
            Ok(_) => self.group_start.is_none(),
            Err(_) => false,
        };

        if starts_new_group {
            match self.duplicator.snapshot_step(NEW_GROUP_TIMEOUT, cursor) {
                Ok(frame) => {
                    let start = frame.timestamp().unwrap_or_else(|| {
                        warn!("snapshot() provided image without timestamp");
                        Instant::now()
                    });
                    self.group_start = Some(start);
                    self.group_frames = 1;
                    status = Ok(Some(frame));
                }
                Err(Stop::Timeout) => {
                    thread::sleep(IDLE_SLEEP);
                    status = Err(Stop::Timeout);
                }
                Err(stop) => status = Err(stop),
            }
        }

        match status {
            Ok(Some(frame)) => Capture::Frame(frame),
            Ok(None) => Capture::Timeout,
            Err(stop) => stop.into(),
        }
    }
}
