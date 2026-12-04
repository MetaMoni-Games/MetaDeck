use thiserror::Error;

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("{context} failed: {source}")]
    Windows {
        context: &'static str,
        #[source]
        source: windows::core::Error,
    },
    #[error("failed to locate an output device")]
    NoOutput,
    #[error("shader compilation failed for {name}: {message}")]
    ShaderCompile { name: String, message: String },
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, CaptureError>;

pub fn windows_error(context: &'static str) -> impl Fn(windows::core::Error) -> CaptureError {
    move |source| CaptureError::Windows { context, source }
}
