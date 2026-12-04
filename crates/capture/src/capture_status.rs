use crate::error::CaptureError;
use crate::frame::Frame;
use crate::output_duplication::AcquireStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorMode {
    Show,
    Hide,
}

#[derive(Debug)]
pub enum Capture {
    Frame(Frame),
    Timeout,
    Reinit,
    Interrupted,
    Error(CaptureError),
}

#[derive(Debug)]
pub enum Stop {
    Timeout,
    Reinit,
    Interrupted,
    Error(CaptureError),
}

impl From<Stop> for Capture {
    fn from(stop: Stop) -> Capture {
        match stop {
            Stop::Timeout => Capture::Timeout,
            Stop::Reinit => Capture::Reinit,
            Stop::Interrupted => Capture::Interrupted,
            Stop::Error(error) => Capture::Error(error),
        }
    }
}

impl From<CaptureError> for Stop {
    fn from(error: CaptureError) -> Stop {
        Stop::Error(error)
    }
}

impl From<AcquireStatus> for Stop {
    fn from(status: AcquireStatus) -> Stop {
        match status {
            AcquireStatus::Timeout => Stop::Timeout,
            AcquireStatus::Reinit => Stop::Reinit,
            AcquireStatus::Error(error) => Stop::Error(error),
        }
    }
}

impl From<std::result::Result<Frame, Stop>> for Capture {
    fn from(result: std::result::Result<Frame, Stop>) -> Capture {
        match result {
            Ok(frame) => Capture::Frame(frame),
            Err(stop) => stop.into(),
        }
    }
}
