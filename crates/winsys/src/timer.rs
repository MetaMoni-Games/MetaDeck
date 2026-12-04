use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::Duration;

use tracing::error;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateWaitableTimerExW, INFINITE, SetWaitableTimer,
    TIMER_ALL_ACCESS, WaitForSingleObject,
};
use windows::core::PCWSTR;

const MAX_SLEEP: Duration = Duration::from_secs(5);

pub struct HighPrecisionTimer {
    timer: Option<OwnedHandle>,
}

impl HighPrecisionTimer {
    pub fn new() -> Self {
        let mut created = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        };
        if created.is_err() {
            created =
                unsafe { CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0) };
        }
        match created {
            Ok(handle) => Self {
                timer: Some(unsafe { OwnedHandle::from_raw_handle(handle.0) }),
            },
            Err(err) => {
                error!(
                    "Unable to create high_precision_timer, CreateWaitableTimerEx() failed: {}",
                    err.code().0 & 0xFFFF
                );
                Self { timer: None }
            }
        }
    }

    pub fn is_valid(&self) -> bool {
        self.timer.is_some()
    }

    pub fn sleep_for(&self, duration: Duration) {
        let Some(timer) = &self.timer else {
            error!("Attempting high_precision_timer::sleep_for() with uninitialized timer");
            return;
        };
        if duration > MAX_SLEEP {
            error!(
                "Attempting high_precision_timer::sleep_for() with unexpectedly large duration (>5s)"
            );
            return;
        }

        let due_time: i64 = (duration.as_nanos() as i64) / -100;
        let handle = HANDLE(timer.as_raw_handle());
        let _ = unsafe { SetWaitableTimer(handle, &due_time, 0, None, None, false) };
        unsafe { WaitForSingleObject(handle, INFINITE) };
    }
}

impl Default for HighPrecisionTimer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    #[test]
    fn timer_is_created() {
        assert!(HighPrecisionTimer::new().is_valid());
    }

    fn median_error_for_two_milliseconds(timer: &HighPrecisionTimer) -> Duration {
        let mut errors: Vec<Duration> = Vec::new();
        for _ in 0..21 {
            let started = Instant::now();
            timer.sleep_for(Duration::from_millis(2));
            let elapsed = started.elapsed();
            assert!(elapsed >= Duration::from_millis(1), "{elapsed:?}");
            errors.push(elapsed.abs_diff(Duration::from_millis(2)));
        }
        errors.sort();
        errors[errors.len() / 2]
    }

    #[test]
    fn sleeps_close_to_the_requested_duration() {
        let _guard = crate::process::LAUNCH_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let timer = HighPrecisionTimer::new();
        let mut best = Duration::MAX;
        for _ in 0..20 {
            best = best.min(median_error_for_two_milliseconds(&timer));
            if best < Duration::from_millis(2) {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        println!("high precision timer best median error for 2 ms: {best:?}");
        assert!(
            best < Duration::from_millis(2),
            "best median error {best:?}"
        );

        let started = Instant::now();
        timer.sleep_for(Duration::from_millis(30));
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_millis(29), "{elapsed:?}");
    }

    #[test]
    fn zero_duration_returns_immediately() {
        let timer = HighPrecisionTimer::new();
        let started = Instant::now();
        timer.sleep_for(Duration::ZERO);
        assert!(started.elapsed() < Duration::from_millis(50));
    }

    #[test]
    fn oversized_duration_is_rejected_without_sleeping() {
        let timer = HighPrecisionTimer::new();
        let started = Instant::now();
        timer.sleep_for(Duration::from_secs(6));
        assert!(started.elapsed() < Duration::from_millis(500));
    }
}
