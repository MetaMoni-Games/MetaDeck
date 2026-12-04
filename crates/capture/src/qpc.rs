use std::sync::OnceLock;
use std::time::{Duration, Instant};

use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

pub fn qpc_counter() -> i64 {
    let mut counter = 0i64;
    let result = unsafe { QueryPerformanceCounter(&mut counter) };
    if result.is_ok() { counter } else { 0 }
}

fn qpc_frequency() -> f64 {
    static FREQUENCY: OnceLock<f64> = OnceLock::new();
    *FREQUENCY.get_or_init(|| {
        let mut frequency = 0i64;
        let result = unsafe { QueryPerformanceFrequency(&mut frequency) };
        if result.is_ok() {
            frequency as f64
        } else {
            0.0
        }
    })
}

pub fn qpc_difference_nanos(counter1: i64, counter2: i64, frequency: f64) -> i64 {
    if frequency == 0.0 {
        return 0;
    }
    ((counter1 - counter2) as f64 * 1_000_000_000.0 / frequency) as i64
}

pub fn instant_from_qpc(counter: i64) -> Instant {
    let now = Instant::now();
    let nanos = qpc_difference_nanos(qpc_counter(), counter, qpc_frequency());
    if nanos >= 0 {
        now.checked_sub(Duration::from_nanos(nanos as u64))
            .unwrap_or(now)
    } else {
        now + Duration::from_nanos(nanos.unsigned_abs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difference_converts_ticks_to_nanoseconds() {
        assert_eq!(qpc_difference_nanos(10_000, 0, 10_000_000.0), 1_000_000);
        assert_eq!(qpc_difference_nanos(0, 10_000, 10_000_000.0), -1_000_000);
        assert_eq!(qpc_difference_nanos(5, 5, 10_000_000.0), 0);
    }

    #[test]
    fn zero_frequency_yields_zero() {
        assert_eq!(qpc_difference_nanos(100, 0, 0.0), 0);
    }

    #[test]
    fn current_counter_maps_to_about_now() {
        let mapped = instant_from_qpc(qpc_counter());
        let now = Instant::now();
        let drift = if now >= mapped {
            now.duration_since(mapped)
        } else {
            mapped.duration_since(now)
        };
        assert!(drift < Duration::from_millis(50), "drift {drift:?}");
    }

    #[test]
    fn past_counter_maps_to_the_past() {
        let frequency = qpc_frequency();
        let earlier = qpc_counter() - (frequency * 0.5) as i64;
        let mapped = instant_from_qpc(earlier);
        let age = Instant::now().duration_since(mapped);
        assert!(
            age > Duration::from_millis(400) && age < Duration::from_millis(700),
            "{age:?}"
        );
    }
}
