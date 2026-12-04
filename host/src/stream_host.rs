use std::any::Any;
use std::net::{SocketAddr, UdpSocket};
use std::os::windows::io::AsRawSocket;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use meta_deck_gamestream::GameStream;
use meta_deck_stream::{HighPrecisionTimer, QosDataType, StreamHost, ThreadPriority};
use meta_deck_winsys::apps::{BusyState, ProcessRunner};
use meta_deck_winsys::nvprefs::interface::NvprefsInterface;
use meta_deck_winsys::priority::{self, ThreadPriority as WinPriority};
use meta_deck_winsys::qos::{self, QosDataType as WinQosDataType};
use meta_deck_winsys::streaming::{self, StreamingGuard};
use meta_deck_winsys::timer::HighPrecisionTimer as WinTimer;

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct PreciseTimer(WinTimer);

impl HighPrecisionTimer for PreciseTimer {
    fn sleep_for(&mut self, duration: Duration) {
        self.0.sleep_for(duration);
    }
}

pub struct WinStreamHost {
    process: Arc<Mutex<ProcessRunner>>,
    process_busy: BusyState,
    nvprefs: Arc<Mutex<NvprefsInterface>>,
    guard: Mutex<Option<StreamingGuard>>,
    gamestream: OnceLock<GameStream>,
}

impl WinStreamHost {
    pub fn new(process: Arc<Mutex<ProcessRunner>>, nvprefs: Arc<Mutex<NvprefsInterface>>) -> Self {
        let process_busy: BusyState = lock(&process).busy_state();
        Self {
            process,
            process_busy,
            nvprefs,
            guard: Mutex::new(None),
            gamestream: OnceLock::new(),
        }
    }

    pub fn attach_gamestream(&self, gamestream: GameStream) {
        let _ = self.gamestream.set(gamestream);
    }
}

impl StreamHost for WinStreamHost {
    fn adjust_thread_priority(&self, requested: ThreadPriority) {
        let mapped = match requested {
            ThreadPriority::High => WinPriority::High,
            ThreadPriority::Critical => WinPriority::Critical,
        };
        priority::adjust_thread_priority(mapped);
    }

    fn enable_socket_qos(
        &self,
        socket: &UdpSocket,
        peer: SocketAddr,
        data_type: QosDataType,
        enabled: bool,
    ) -> Option<Box<dyn Any + Send>> {
        let mapped = match data_type {
            QosDataType::Video => WinQosDataType::Video,
            QosDataType::Audio => WinQosDataType::Audio,
        };
        let raw = usize::try_from(socket.as_raw_socket()).ok()?;
        qos::enable_socket_qos(raw, peer.ip(), peer.port(), mapped, enabled)
            .map(|flow| Box::new(flow) as Box<dyn Any + Send>)
    }

    fn create_timer(&self) -> Option<Box<dyn HighPrecisionTimer>> {
        let timer = WinTimer::new();
        timer
            .is_valid()
            .then(|| Box::new(PreciseTimer(timer)) as Box<dyn HighPrecisionTimer>)
    }

    fn app_running(&self) -> bool {
        !self.process_busy.is_busy() && lock(&self.process).running() > 0
    }

    fn launch_session_clear(&self, launch_session_id: u32) {
        if let Some(gamestream) = self.gamestream.get() {
            gamestream.clear_launch_session(launch_session_id);
        }
    }

    fn streaming_will_start(&self) {
        let mut nvprefs = lock(&self.nvprefs);
        let guard = streaming::streaming_will_start(Some(&mut nvprefs));
        *lock(&self.guard) = Some(guard);
    }

    fn streaming_will_stop(&self, _app_running: bool) {
        if let Some(mut guard) = lock(&self.guard).take() {
            guard.streaming_will_stop();
        }
    }
}
