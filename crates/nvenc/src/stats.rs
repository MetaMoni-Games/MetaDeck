use std::time::{Duration, Instant};

use tracing::debug;

const DEFAULT_INTERVAL: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Summary {
    pub min: f64,
    pub max: f64,
    pub average: f64,
}

#[derive(Debug)]
pub(crate) struct FrameSizeLogger {
    interval: Duration,
    last_callback_time: Instant,
    min: f64,
    max: f64,
    total: f64,
    calls: u32,
}

impl FrameSizeLogger {
    pub(crate) fn new() -> Self {
        Self::with_interval(DEFAULT_INTERVAL)
    }

    pub(crate) fn with_interval(interval: Duration) -> Self {
        Self {
            interval,
            last_callback_time: Instant::now(),
            min: f64::MAX,
            max: f64::MIN,
            total: 0.0,
            calls: 0,
        }
    }

    pub(crate) fn collect(&mut self, value: f64, now: Instant) -> Option<Summary> {
        let mut summary = None;
        if self.calls == 0 {
            self.last_callback_time = now;
        } else if now > self.last_callback_time + self.interval {
            summary = Some(Summary {
                min: self.min,
                max: self.max,
                average: self.total / f64::from(self.calls),
            });
            *self = Self::with_interval(self.interval);
            self.last_callback_time = now;
        }
        self.min = self.min.min(value);
        self.max = self.max.max(value);
        self.total += value;
        self.calls += 1;
        summary
    }

    pub(crate) fn collect_and_log(&mut self, value_kb: f64) {
        if !tracing::enabled!(tracing::Level::DEBUG) {
            return;
        }
        if let Some(summary) = self.collect(value_kb, Instant::now()) {
            debug!(
                "NvEnc: encoded frame sizes in kB (min/max/avg): {:.2}/{:.2}/{:.2}",
                summary.min, summary.max, summary.average
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_is_emitted_after_the_interval() {
        let start = Instant::now();
        let mut logger = FrameSizeLogger::with_interval(Duration::from_secs(20));
        assert_eq!(logger.collect(10.0, start), None);
        assert_eq!(logger.collect(30.0, start + Duration::from_secs(5)), None);
        let summary = logger
            .collect(20.0, start + Duration::from_secs(21))
            .expect("interval elapsed, a summary is due");
        assert_eq!(
            summary,
            Summary {
                min: 10.0,
                max: 30.0,
                average: 20.0
            }
        );
    }

    #[test]
    fn sample_that_triggers_the_summary_starts_the_next_window() {
        let start = Instant::now();
        let mut logger = FrameSizeLogger::with_interval(Duration::from_secs(20));
        logger.collect(10.0, start);
        logger.collect(40.0, start + Duration::from_secs(21));
        let summary = logger
            .collect(50.0, start + Duration::from_secs(42))
            .expect("second interval elapsed, a summary is due");
        assert_eq!(
            summary,
            Summary {
                min: 40.0,
                max: 40.0,
                average: 40.0
            }
        );
    }
}
