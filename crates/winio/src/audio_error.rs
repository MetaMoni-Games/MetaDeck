use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioError {
    InvalidConfig(String),
    CaptureInit(String),
    EncoderInit(String),
    Thread(String),
}

impl fmt::Display for AudioError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AudioError::InvalidConfig(message) => {
                write!(formatter, "invalid audio configuration: {message}")
            }
            AudioError::CaptureInit(message) => {
                write!(formatter, "audio capture initialization failed: {message}")
            }
            AudioError::EncoderInit(message) => {
                write!(formatter, "opus encoder initialization failed: {message}")
            }
            AudioError::Thread(message) => write!(formatter, "audio thread failure: {message}"),
        }
    }
}

impl std::error::Error for AudioError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_the_failing_stage() {
        assert!(
            AudioError::InvalidConfig("x".into())
                .to_string()
                .contains("configuration")
        );
        assert!(
            AudioError::CaptureInit("x".into())
                .to_string()
                .contains("capture")
        );
        assert!(
            AudioError::EncoderInit("x".into())
                .to_string()
                .contains("opus")
        );
        assert!(
            AudioError::Thread("x".into())
                .to_string()
                .contains("thread")
        );
    }
}
