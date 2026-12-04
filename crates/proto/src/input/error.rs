use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum InputError {
    #[error("input packet of {0} bytes is shorter than its 8 byte header")]
    TooShort(usize),
    #[error(
        "malformed input packet type {magic:#010x} with declared payload size {declared} and actual size {actual}"
    )]
    Malformed {
        magic: u32,
        declared: u32,
        actual: usize,
    },
}
