use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const DEFAULT_QUEUE_BOUND: usize = 32;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn wait_timeout<'a, T>(
    condvar: &Condvar,
    guard: MutexGuard<'a, T>,
    timeout: Duration,
) -> MutexGuard<'a, T> {
    condvar
        .wait_timeout(guard, timeout)
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .0
}

fn wait<'a, T>(condvar: &Condvar, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    condvar
        .wait(guard)
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Debug, Clone, Default)]
pub struct ShutdownSignal {
    inner: Arc<(Mutex<bool>, Condvar)>,
}

impl ShutdownSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn raise(&self) {
        let (flag, condvar) = &*self.inner;
        *lock(flag) = true;
        condvar.notify_all();
    }

    pub fn reset(&self) {
        let (flag, _) = &*self.inner;
        *lock(flag) = false;
    }

    pub fn is_raised(&self) -> bool {
        *lock(&self.inner.0)
    }

    pub fn wait_timeout(&self, timeout: Duration) -> bool {
        let (flag, condvar) = &*self.inner;
        let deadline = Instant::now() + timeout;
        let mut raised = lock(flag);
        while !*raised {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            raised = wait_timeout(condvar, raised, remaining);
        }
        true
    }

    pub fn wait(&self) {
        let (flag, condvar) = &*self.inner;
        let mut raised = lock(flag);
        while !*raised {
            raised = wait(condvar, raised);
        }
    }
}

struct EventState<T> {
    value: Option<T>,
    running: bool,
}

struct EventInner<T> {
    state: Mutex<EventState<T>>,
    condvar: Condvar,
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

impl<T> std::fmt::Debug for Event<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Event").finish_non_exhaustive()
    }
}

impl<T> Event<T> {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(EventInner {
                state: Mutex::new(EventState {
                    value: None,
                    running: true,
                }),
                condvar: Condvar::new(),
            }),
        }
    }

    pub fn raise(&self, value: T) -> bool {
        let mut state = lock(&self.inner.state);
        if !state.running {
            return false;
        }
        state.value = Some(value);
        self.inner.condvar.notify_all();
        true
    }

    pub fn peek(&self) -> bool {
        let state = lock(&self.inner.state);
        state.running && state.value.is_some()
    }

    pub fn take(&self) -> Option<T> {
        let mut state = lock(&self.inner.state);
        if !state.running {
            return None;
        }
        state.value.take()
    }

    pub fn wait_take(&self, timeout: Duration) -> Option<T> {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.inner.state);
        loop {
            if !state.running {
                return None;
            }
            if let Some(value) = state.value.take() {
                return Some(value);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            state = wait_timeout(&self.inner.condvar, state, remaining);
        }
    }

    pub fn stop(&self) {
        let mut state = lock(&self.inner.state);
        state.running = false;
        self.inner.condvar.notify_all();
    }
}

struct QueueState<T> {
    items: VecDeque<T>,
    running: bool,
}

struct QueueInner<T> {
    state: Mutex<QueueState<T>>,
    condvar: Condvar,
    max_elements: usize,
}

pub struct BoundedQueue<T> {
    inner: Arc<QueueInner<T>>,
}

impl<T> Clone for BoundedQueue<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> std::fmt::Debug for BoundedQueue<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BoundedQueue")
            .finish_non_exhaustive()
    }
}

impl<T> BoundedQueue<T> {
    pub fn new(max_elements: usize) -> Self {
        Self {
            inner: Arc::new(QueueInner {
                state: Mutex::new(QueueState {
                    items: VecDeque::new(),
                    running: true,
                }),
                condvar: Condvar::new(),
                max_elements,
            }),
        }
    }

    pub fn raise(&self, item: T) -> bool {
        let mut state = lock(&self.inner.state);
        if !state.running {
            return false;
        }
        if state.items.len() >= self.inner.max_elements {
            state.items.clear();
        }
        state.items.push_back(item);
        self.inner.condvar.notify_all();
        true
    }

    pub fn len(&self) -> usize {
        lock(&self.inner.state).items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn pop(&self) -> Option<T> {
        let mut state = lock(&self.inner.state);
        loop {
            if !state.running {
                return None;
            }
            if let Some(item) = state.items.pop_front() {
                return Some(item);
            }
            state = wait(&self.inner.condvar, state);
        }
    }

    pub fn pop_timeout(&self, timeout: Duration) -> Option<T> {
        let deadline = Instant::now() + timeout;
        let mut state = lock(&self.inner.state);
        loop {
            if !state.running {
                return None;
            }
            if let Some(item) = state.items.pop_front() {
                return Some(item);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            state = wait_timeout(&self.inner.condvar, state, remaining);
        }
    }

    pub fn try_pop(&self) -> Option<T> {
        let mut state = lock(&self.inner.state);
        if !state.running {
            return None;
        }
        state.items.pop_front()
    }

    pub fn stop(&self) {
        let mut state = lock(&self.inner.state);
        state.running = false;
        self.inner.condvar.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shutdown_signal_is_sticky_and_wakes_waiters() {
        let signal = ShutdownSignal::new();
        assert!(!signal.is_raised());
        assert!(!signal.wait_timeout(Duration::from_millis(5)));
        let waiter = signal.clone();
        let handle = std::thread::spawn(move || waiter.wait());
        signal.raise();
        handle.join().expect("waiter thread joins");
        assert!(signal.is_raised());
        assert!(signal.wait_timeout(Duration::from_millis(1)));
    }

    #[test]
    fn event_keeps_only_the_latest_value() {
        let event = Event::new();
        assert!(!event.peek());
        assert!(event.raise(1));
        assert!(event.raise(2));
        assert!(event.peek());
        assert_eq!(event.take(), Some(2));
        assert_eq!(event.take(), None);
        assert_eq!(event.wait_take(Duration::from_millis(5)), None);
    }

    #[test]
    fn stopped_event_rejects_values() {
        let event = Event::new();
        assert!(event.raise(1));
        event.stop();
        assert!(!event.raise(2));
        assert_eq!(event.take(), None);
    }

    #[test]
    fn queue_clears_when_it_overflows() {
        let queue = BoundedQueue::new(2);
        assert!(queue.raise(1));
        assert!(queue.raise(2));
        assert!(queue.raise(3));
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.try_pop(), Some(3));
        assert!(queue.is_empty());
    }

    #[test]
    fn stopped_queue_returns_nothing() {
        let queue = BoundedQueue::new(4);
        assert!(queue.raise(1));
        queue.stop();
        assert_eq!(queue.pop(), None);
        assert!(!queue.raise(2));
    }

    #[test]
    fn pop_timeout_waits_for_a_producer() {
        let queue = BoundedQueue::new(4);
        let producer = queue.clone();
        let handle = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            producer.raise(7);
        });
        assert_eq!(queue.pop_timeout(Duration::from_secs(2)), Some(7));
        handle.join().expect("producer thread joins");
        assert_eq!(queue.pop_timeout(Duration::from_millis(5)), None);
    }
}
