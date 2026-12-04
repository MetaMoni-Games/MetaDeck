use tracing::{error, info};

pub fn info_message(message: &str) {
    info!("nvprefs: {}", message);
}

pub fn error_message(message: &str) {
    error!("nvprefs: {}", message);
}
