use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard};

pub const SAMPLE_QUEUE_CAPACITY: usize = 30;

struct QueueState<T> {
    items: VecDeque<T>,
    open: bool,
}

pub struct SampleQueue<T> {
    state: Mutex<QueueState<T>>,
    available: Condvar,
    capacity: usize,
}

impl<T> SampleQueue<T> {
    pub fn new(capacity: usize) -> Self {
        Self {
            state: Mutex::new(QueueState {
                items: VecDeque::new(),
                open: true,
            }),
            available: Condvar::new(),
            capacity,
        }
    }

    fn lock(&self) -> MutexGuard<'_, QueueState<T>> {
        self.state
            .lock()
            .expect("sample queue mutex is never poisoned by its own code")
    }

    pub fn raise(&self, item: T) -> bool {
        let mut state = self.lock();
        if !state.open {
            return false;
        }
        if state.items.len() >= self.capacity {
            state.items.clear();
        }
        state.items.push_back(item);
        self.available.notify_all();
        true
    }

    pub fn pop(&self) -> Option<T> {
        let mut state = self.lock();
        loop {
            if !state.open {
                return None;
            }
            if let Some(item) = state.items.pop_front() {
                return Some(item);
            }
            state = self
                .available
                .wait(state)
                .expect("sample queue mutex is never poisoned by its own code");
        }
    }

    pub fn stop(&self) {
        let mut state = self.lock();
        state.open = false;
        self.available.notify_all();
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.lock().items.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn items_come_out_in_order() {
        let queue = SampleQueue::new(4);
        assert!(queue.raise(1));
        assert!(queue.raise(2));
        assert_eq!(queue.pop(), Some(1));
        assert_eq!(queue.pop(), Some(2));
    }

    #[test]
    fn overflow_clears_the_queue_before_accepting_the_new_item() {
        let queue = SampleQueue::new(3);
        for value in 0..3 {
            queue.raise(value);
        }
        assert_eq!(queue.len(), 3);
        queue.raise(99);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue.pop(), Some(99));
    }

    #[test]
    fn stop_rejects_new_items_and_ends_pop() {
        let queue = SampleQueue::new(3);
        queue.raise(1);
        queue.stop();
        assert!(!queue.raise(2));
        assert_eq!(queue.pop(), None);
    }

    #[test]
    fn stop_wakes_a_blocked_consumer() {
        let queue = Arc::new(SampleQueue::<u8>::new(3));
        let consumer = {
            let queue = Arc::clone(&queue);
            thread::spawn(move || queue.pop())
        };
        thread::sleep(std::time::Duration::from_millis(50));
        queue.stop();
        assert_eq!(
            consumer.join().expect("consumer thread must not panic"),
            None
        );
    }

    #[test]
    fn blocked_consumer_receives_a_raised_item() {
        let queue = Arc::new(SampleQueue::<u8>::new(3));
        let consumer = {
            let queue = Arc::clone(&queue);
            thread::spawn(move || queue.pop())
        };
        thread::sleep(std::time::Duration::from_millis(50));
        queue.raise(7);
        assert_eq!(
            consumer.join().expect("consumer thread must not panic"),
            Some(7)
        );
    }
}
