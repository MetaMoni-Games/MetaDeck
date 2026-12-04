use std::time::Duration;

use crate::owned_handle::OwnedHandle;

use tracing::error;
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
    TIMER_ALL_ACCESS, WaitForSingleObject,
};
use windows::core::PCWSTR;

#[derive(Debug)]
pub struct HighPrecisionTimer {
    timer: Option<OwnedHandle>,
}

impl HighPrecisionTimer {
    pub fn new() -> HighPrecisionTimer {
        let high_resolution = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        };
        let handle = match high_resolution {
            Ok(handle) => Some(handle),
            Err(_) => {
                let standard =
                    unsafe { CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0) };
                match standard {
                    Ok(handle) => Some(handle),
                    Err(source) => {
                        error!(
                            "Unable to create high_precision_timer, CreateWaitableTimerEx() failed: {source}"
                        );
                        None
                    }
                }
            }
        };
        HighPrecisionTimer {
            timer: handle.map(OwnedHandle::new),
        }
    }

    pub fn is_valid(&self) -> bool {
        self.timer.is_some()
    }

    pub fn sleep_for(&self, duration: Duration) {
        let Some(timer) = self.timer.as_ref() else {
            error!("Attempting high_precision_timer::sleep_for() with uninitialized timer");
            return;
        };
        if duration > Duration::from_secs(5) {
            error!(
                "Attempting high_precision_timer::sleep_for() with unexpectedly large duration (>5s)"
            );
            return;
        }

        let due_time = -((duration.as_nanos() / 100) as i64);
        let armed = unsafe { SetWaitableTimer(timer.raw(), &due_time, 0, None, None, false) };
        if armed.is_ok() {
            unsafe { WaitForSingleObject(timer.raw(), INFINITE) };
        }
    }
}

impl Default for HighPrecisionTimer {
    fn default() -> HighPrecisionTimer {
        HighPrecisionTimer::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn timer_sleeps_at_least_the_requested_time() {
        let timer = HighPrecisionTimer::new();
        assert!(timer.is_valid());
        let start = Instant::now();
        timer.sleep_for(Duration::from_millis(5));
        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_millis(4), "{elapsed:?}");
        assert!(elapsed < Duration::from_millis(100), "{elapsed:?}");
    }

    #[test]
    fn oversized_duration_returns_immediately() {
        let timer = HighPrecisionTimer::new();
        let start = Instant::now();
        timer.sleep_for(Duration::from_secs(6));
        assert!(start.elapsed() < Duration::from_millis(100));
    }
}
