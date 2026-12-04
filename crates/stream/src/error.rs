use std::io;

use meta_deck_proto::VideoError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StreamError {
    #[error("couldn't bind {what} to port [{port}]: {source}")]
    Bind {
        what: &'static str,
        port: u16,
        source: io::Error,
    },
    #[error("couldn't open socket for {what}: {source}")]
    Socket {
        what: &'static str,
        source: io::Error,
    },
    #[error("couldn't start a stream thread: {0}")]
    Thread(io::Error),
    #[error("couldn't start the control runtime: {0}")]
    Runtime(io::Error),
    #[error("couldn't create the ENet control host: {0}")]
    Enet(String),
    #[error("couldn't parse the client address [{0}]")]
    InvalidAddress(String),
    #[error("video packetizer rejected the stream configuration: {0}")]
    Video(#[from] VideoError),
    #[error("the session was already started")]
    AlreadyStarted,
}
