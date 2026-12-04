use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

pub const DEFAULT_QUEUE_CAPACITY: usize = 32;

struct QueueState<T> {
    running: bool,
    items: VecDeque<T>,
}

struct QueueInner<T> {
    capacity: usize,
    state: Mutex<QueueState<T>>,
    signal: Condvar,
}

pub struct Queue<T> {
    inner: Arc<QueueInner<T>>,
}

impl<T> Clone for Queue<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Queue<T> {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_QUEUE_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            inner: Arc::new(QueueInner {
                capacity,
                state: Mutex::new(QueueState {
                    running: true,
                    items: VecDeque::new(),
                }),
                signal: Condvar::new(),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, QueueState<T>> {
        self.inner
            .state
            .lock()
            .expect("queue mutex is not poisoned")
    }

    pub fn raise(&self, value: T) -> bool {
        let mut state = self.lock();
        if !state.running {
            return false;
        }
        if state.items.len() >= self.inner.capacity {
            state.items.clear();
        }
        state.items.push_back(value);
        self.inner.signal.notify_all();
        true
    }

    pub fn peek(&self) -> bool {
        let state = self.lock();
        state.running && !state.items.is_empty()
    }

    pub fn try_pop(&self) -> Option<T> {
        let mut state = self.lock();
        if !state.running {
            return None;
        }
        state.items.pop_front()
    }

    pub fn pop(&self) -> Option<T> {
        let mut state = self.lock();
        while state.items.is_empty() && state.running {
            state = self
                .inner
                .signal
                .wait(state)
                .expect("queue mutex is not poisoned");
        }
        if !state.running {
            return None;
        }
        state.items.pop_front()
    }

    pub fn pop_timeout(&self, delay: Duration) -> Option<T> {
        let state = self.lock();
        let (mut state, result) = self
            .inner
            .signal
            .wait_timeout_while(state, delay, |state| {
                state.items.is_empty() && state.running
            })
            .expect("queue mutex is not poisoned");
        if result.timed_out() || !state.running {
            return None;
        }
        state.items.pop_front()
    }

    pub fn stop(&self) {
        let mut state = self.lock();
        state.running = false;
        self.inner.signal.notify_all();
    }

    pub fn reset(&self) {
        let mut state = self.lock();
        state.running = true;
        state.items.clear();
    }

    pub fn running(&self) -> bool {
        self.lock().running
    }

    pub fn len(&self) -> usize {
        self.lock().items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().items.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_come_out_in_order() {
        let queue = Queue::new();
        assert!(queue.raise(1));
        assert!(queue.raise(2));
        assert_eq!(queue.len(), 2);
        assert_eq!(queue.try_pop(), Some(1));
        assert_eq!(queue.pop(), Some(2));
        assert!(queue.is_empty());
    }

    #[test]
    fn full_queue_drops_everything_queued_before_the_new_item() {
        let queue = Queue::with_capacity(3);
        for value in 0..3 {
            queue.raise(value);
        }
        queue.raise(99);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.try_pop(), Some(99));
    }

    #[test]
    fn default_capacity_is_thirty_two() {
        let queue = Queue::new();
        for value in 0..32 {
            queue.raise(value);
        }
        assert_eq!(queue.len(), 32);
        queue.raise(32);
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn stopped_queue_rejects_and_returns_nothing() {
        let queue = Queue::new();
        queue.raise(1);
        queue.stop();
        assert!(!queue.raise(2));
        assert!(!queue.peek());
        assert_eq!(queue.try_pop(), None);
        assert_eq!(queue.pop(), None);
        assert_eq!(queue.pop_timeout(Duration::from_millis(1)), None);
        queue.reset();
        assert!(queue.running());
        assert!(queue.raise(3));
        assert_eq!(queue.pop_timeout(Duration::from_millis(1)), Some(3));
    }

    #[test]
    fn pop_timeout_expires_on_an_empty_queue() {
        let queue: Queue<u8> = Queue::new();
        assert_eq!(queue.pop_timeout(Duration::from_millis(10)), None);
    }
}
