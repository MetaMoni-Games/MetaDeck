use std::io;
use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum GameStreamError {
    #[error("io error at {path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("socket error: {0}")]
    Socket(#[from] io::Error),
    #[error("crypto error: {0}")]
    Crypto(String),
    #[error("tls error: {0}")]
    Tls(String),
    #[error("state error: {0}")]
    State(String),
}

pub type Result<T> = std::result::Result<T, GameStreamError>;
