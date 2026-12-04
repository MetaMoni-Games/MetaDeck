use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CAPTURE_BUFFER_SIZE: usize = 12;
pub const TRIM_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug)]
pub struct ImagePool<T> {
    slots: VecDeque<Option<Arc<T>>>,
    used_timestamps: Vec<Option<Instant>>,
    trim_timeout: Duration,
}

impl<T> ImagePool<T> {
    pub fn new(capacity: usize, trim_timeout: Duration) -> ImagePool<T> {
        ImagePool {
            slots: (0..capacity).map(|_| None).collect(),
            used_timestamps: Vec::new(),
            trim_timeout,
        }
    }

    #[cfg(test)]
    fn allocated_count(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    pub fn pull_free(
        &mut self,
        mut allocate: impl FnMut() -> Arc<T>,
        mut running: impl FnMut() -> bool,
        mut wait: impl FnMut(),
    ) -> Option<Arc<T>> {
        while running() {
            let mut picked: Option<Arc<T>> = None;

            let unused_index = self.slots.iter().position(|slot| {
                slot.as_ref()
                    .is_some_and(|image| Arc::strong_count(image) == 1)
            });
            if let Some(index) = unused_index {
                let image = self.slots[index]
                    .clone()
                    .expect("slot was found occupied a moment ago");
                if index != 0 {
                    self.slots.remove(index);
                    self.slots.push_front(Some(image.clone()));
                }
                picked = Some(image);
            }

            if picked.is_none() {
                let empty_index = self.slots.iter().position(|slot| slot.is_none());
                if let Some(index) = empty_index {
                    let image = allocate();
                    if index == 0 {
                        self.slots[0] = Some(image.clone());
                    } else {
                        self.slots.remove(index);
                        self.slots.push_front(Some(image.clone()));
                    }
                    picked = Some(image);
                }
            }

            if let Some(image) = picked {
                self.trim();
                return Some(image);
            }

            wait();
        }
        None
    }

    fn trim(&mut self) {
        let mut allocated_count = 0usize;
        let mut used_count = 0usize;
        for image in self.slots.iter().flatten() {
            allocated_count += 1;
            if Arc::strong_count(image) > 1 {
                used_count += 1;
            }
        }

        let now = Instant::now();
        if self.used_timestamps.len() <= used_count {
            self.used_timestamps.resize(used_count + 1, None);
        }
        self.used_timestamps[used_count] = Some(now);

        let mut trim_target = used_count;
        for index in used_count..self.used_timestamps.len() {
            if let Some(timestamp) = self.used_timestamps[index]
                && now.duration_since(timestamp) < self.trim_timeout
            {
                trim_target = index;
            }
        }

        if allocated_count > trim_target {
            let mut to_trim = allocated_count - trim_target;
            for slot in self.slots.iter_mut().rev() {
                let unused = slot
                    .as_ref()
                    .is_some_and(|image| Arc::strong_count(image) == 1);
                if unused {
                    *slot = None;
                    to_trim -= 1;
                    if to_trim == 0 {
                        break;
                    }
                }
            }
            self.used_timestamps.resize(trim_target + 1, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool(capacity: usize, trim_timeout: Duration) -> ImagePool<u32> {
        ImagePool::new(capacity, trim_timeout)
    }

    #[test]
    fn first_pull_allocates_and_a_released_image_is_reused() {
        let mut pool = pool(4, Duration::from_secs(60));
        let mut next = 0u32;
        let mut allocate = || {
            next += 1;
            Arc::new(next)
        };

        let first = pool
            .pull_free(&mut allocate, || true, || {})
            .expect("pool has room");
        assert_eq!(*first, 1);
        let first_pointer = Arc::as_ptr(&first);
        drop(first);

        let again = pool
            .pull_free(&mut allocate, || true, || {})
            .expect("reuses the free image");
        assert_eq!(Arc::as_ptr(&again), first_pointer);
        assert_eq!(pool.allocated_count(), 1);
    }

    #[test]
    fn held_images_force_new_allocations_until_the_pool_is_full() {
        let mut pool = pool(3, Duration::from_secs(60));
        let mut next = 0u32;
        let mut allocate = || {
            next += 1;
            Arc::new(next)
        };

        let held: Vec<Arc<u32>> = (0..3)
            .map(|_| {
                pool.pull_free(&mut allocate, || true, || {})
                    .expect("pool has room")
            })
            .collect();
        assert_eq!(pool.allocated_count(), 3);

        let mut waits = 0;
        let mut polls = 0;
        let result = pool.pull_free(
            &mut allocate,
            || {
                polls += 1;
                polls <= 3
            },
            || waits += 1,
        );
        assert!(result.is_none());
        assert_eq!(waits, 3);
        drop(held);
    }

    #[test]
    fn pull_succeeds_after_the_consumer_releases_an_image_while_waiting() {
        let mut pool = pool(1, Duration::from_secs(60));
        let mut allocate = || Arc::new(7u32);
        let held = pool
            .pull_free(&mut allocate, || true, || {})
            .expect("pool has room");

        let mut held = Some(held);
        let result = pool.pull_free(
            &mut allocate,
            || true,
            || {
                held.take();
            },
        );
        assert!(result.is_some());
    }

    #[test]
    fn unused_images_are_trimmed_once_the_timeout_has_passed() {
        let mut pool = pool(4, Duration::ZERO);
        let mut next = 0u32;
        let mut allocate = || {
            next += 1;
            Arc::new(next)
        };

        let a = pool.pull_free(&mut allocate, || true, || {}).expect("room");
        let b = pool.pull_free(&mut allocate, || true, || {}).expect("room");
        let c = pool.pull_free(&mut allocate, || true, || {}).expect("room");
        assert_eq!(pool.allocated_count(), 3);
        drop((a, b, c));

        let held = pool.pull_free(&mut allocate, || true, || {}).expect("room");
        assert_eq!(pool.allocated_count(), 1);
        drop(held);
    }

    #[test]
    fn recently_used_depth_is_kept_allocated() {
        let mut pool = pool(4, Duration::from_secs(60));
        let mut next = 0u32;
        let mut allocate = || {
            next += 1;
            Arc::new(next)
        };

        let a = pool.pull_free(&mut allocate, || true, || {}).expect("room");
        let b = pool.pull_free(&mut allocate, || true, || {}).expect("room");
        let c = pool.pull_free(&mut allocate, || true, || {}).expect("room");
        drop((a, b, c));

        let held = pool.pull_free(&mut allocate, || true, || {}).expect("room");
        assert_eq!(pool.allocated_count(), 3);
        drop(held);
    }
}
