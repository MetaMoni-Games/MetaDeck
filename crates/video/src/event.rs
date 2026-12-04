use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

struct EventState<T> {
    running: bool,
    value: Option<T>,
}

struct EventInner<T> {
    state: Mutex<EventState<T>>,
    signal: Condvar,
}

pub struct Event<T> {
    inner: Arc<EventInner<T>>,
}

impl<T> Clone for Event<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> Default for Event<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Event<T> {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(EventInner {
                state: Mutex::new(EventState {
                    running: true,
                    value: None,
                }),
                signal: Condvar::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, EventState<T>> {
        self.inner
            .state
            .lock()
            .expect("event mutex is not poisoned")
    }

    pub fn raise(&self, value: T) {
        let mut state = self.lock();
        if !state.running {
            return;
        }
        state.value = Some(value);
        self.inner.signal.notify_all();
    }

    pub fn try_pop(&self) -> Option<T> {
        self.lock().value.take()
    }

    pub fn pop(&self) -> Option<T> {
        let mut state = self.lock();
        if !state.running {
            return None;
        }
        while state.value.is_none() {
            state = self
                .inner
                .signal
                .wait(state)
                .expect("event mutex is not poisoned");
            if !state.running {
                return None;
            }
        }
        state.value.take()
    }

    pub fn pop_timeout(&self, delay: Duration) -> Option<T> {
        let state = self.lock();
        let (mut state, result) = self
            .inner
            .signal
            .wait_timeout_while(state, delay, |state| state.value.is_none() && state.running)
            .expect("event mutex is not poisoned");
        if result.timed_out() || !state.running {
            return None;
        }
        state.value.take()
    }

    pub fn peek(&self) -> bool {
        let state = self.lock();
        state.running && state.value.is_some()
    }

    pub fn stop(&self) {
        let mut state = self.lock();
        state.running = false;
        self.inner.signal.notify_all();
    }

    pub fn reset(&self) {
        let mut state = self.lock();
        state.running = true;
        state.value = None;
    }

    pub fn running(&self) -> bool {
        self.lock().running
    }
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Instant;

    use super::*;

    #[test]
    fn raise_overwrites_the_pending_value() {
        let event = Event::new();
        event.raise(1);
        event.raise(2);
        assert!(event.peek());
        assert_eq!(event.try_pop(), Some(2));
        assert!(!event.peek());
        assert_eq!(event.try_pop(), None);
    }

    #[test]
    fn stopped_event_ignores_raise_and_pop() {
        let event = Event::new();
        event.raise(1);
        event.stop();
        assert!(!event.running());
        assert!(!event.peek());
        assert_eq!(event.pop(), None);
        assert_eq!(event.pop_timeout(Duration::from_millis(1)), None);
        event.raise(5);
        event.reset();
        assert!(event.running());
        assert_eq!(event.try_pop(), None);
        event.raise(7);
        assert_eq!(event.pop(), Some(7));
    }

    #[test]
    fn pop_timeout_returns_none_after_the_delay() {
        let event: Event<u8> = Event::new();
        let start = Instant::now();
        assert_eq!(event.pop_timeout(Duration::from_millis(30)), None);
        assert!(start.elapsed() >= Duration::from_millis(30));
    }

    #[test]
    fn pop_timeout_wakes_on_raise_from_another_thread() {
        let event = Event::new();
        let producer = event.clone();
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            producer.raise(9);
        });
        assert_eq!(event.pop_timeout(Duration::from_secs(5)), Some(9));
        handle.join().expect("producer thread finished");
    }

    #[test]
    fn stop_wakes_a_blocked_pop() {
        let event: Event<u8> = Event::new();
        let stopper = event.clone();
        let handle = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            stopper.stop();
        });
        assert_eq!(event.pop(), None);
        handle.join().expect("stopper thread finished");
    }
}
