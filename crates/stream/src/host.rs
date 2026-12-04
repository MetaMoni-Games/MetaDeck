use std::any::Any;
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

use tracing::error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreadPriority {
    High,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QosDataType {
    Video,
    Audio,
}

pub trait HighPrecisionTimer: Send {
    fn sleep_for(&mut self, duration: Duration);
}

#[derive(Debug, Default)]
pub struct ThreadSleepTimer;

impl HighPrecisionTimer for ThreadSleepTimer {
    fn sleep_for(&mut self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

pub trait StreamHost: Send + Sync {
    fn adjust_thread_priority(&self, _priority: ThreadPriority) {}

    fn enable_socket_qos(
        &self,
        _socket: &UdpSocket,
        _peer: SocketAddr,
        _data_type: QosDataType,
        _enabled: bool,
    ) -> Option<Box<dyn Any + Send>> {
        None
    }

    fn create_timer(&self) -> Option<Box<dyn HighPrecisionTimer>> {
        Some(Box::new(ThreadSleepTimer))
    }

    fn app_running(&self) -> bool {
        true
    }

    fn launch_session_clear(&self, _launch_session_id: u32) {}

    fn streaming_will_start(&self) {}

    fn streaming_will_stop(&self, _app_running: bool) {}

    fn session_hang_detected(&self) {
        error!("Hang detected! Session failed to terminate in 10 seconds.");
        std::process::abort();
    }
}

#[derive(Debug, Default)]
pub struct DefaultStreamHost;

impl StreamHost for DefaultStreamHost {}
