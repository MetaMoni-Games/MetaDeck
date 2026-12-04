use std::sync::{Condvar, Mutex};
use std::time::Duration;

pub struct StopSignal {
    stopped: Mutex<bool>,
    changed: Condvar,
}

impl Default for StopSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl StopSignal {
    pub fn new() -> Self {
        Self {
            stopped: Mutex::new(false),
            changed: Condvar::new(),
        }
    }

    pub fn raise(&self) {
        let mut stopped = self
            .stopped
            .lock()
            .expect("stop signal mutex is never poisoned");
        *stopped = true;
        self.changed.notify_all();
    }

    pub fn is_raised(&self) -> bool {
        *self
            .stopped
            .lock()
            .expect("stop signal mutex is never poisoned")
    }

    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        let stopped = self
            .stopped
            .lock()
            .expect("stop signal mutex is never poisoned");
        let (stopped, _) = self
            .changed
            .wait_timeout_while(stopped, timeout, |raised| !*raised)
            .expect("stop signal mutex is never poisoned");
        *stopped
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;
    use std::time::Instant;

    #[test]
    fn starts_lowered_and_stays_raised() {
        let signal = StopSignal::new();
        assert!(!signal.is_raised());
        signal.raise();
        assert!(signal.is_raised());
        assert!(signal.wait_timeout(Duration::from_millis(1)));
    }

    #[test]
    fn wait_times_out_when_not_raised() {
        let signal = StopSignal::new();
        let started = Instant::now();
        assert!(!signal.wait_timeout(Duration::from_millis(30)));
        assert!(started.elapsed() >= Duration::from_millis(25));
    }

    #[test]
    fn wait_returns_early_when_raised_from_another_thread() {
        let signal = Arc::new(StopSignal::new());
        let waiter = {
            let signal = Arc::clone(&signal);
            thread::spawn(move || signal.wait_timeout(Duration::from_secs(10)))
        };
        thread::sleep(Duration::from_millis(30));
        signal.raise();
        assert!(waiter.join().expect("waiter thread must not panic"));
    }
}
