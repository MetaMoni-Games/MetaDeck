use std::time::{Duration, Instant};

use tracing::{Level, debug};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatsReport {
    pub min: f64,
    pub max: f64,
    pub average: f64,
}

#[derive(Debug)]
pub struct MinMaxAvgTracker {
    last_callback_time: Instant,
    min: f64,
    max: f64,
    total: f64,
    calls: u32,
}

impl MinMaxAvgTracker {
    pub fn new() -> MinMaxAvgTracker {
        MinMaxAvgTracker::started_at(Instant::now())
    }

    fn started_at(time: Instant) -> MinMaxAvgTracker {
        MinMaxAvgTracker {
            last_callback_time: time,
            min: f64::MAX,
            max: f64::MIN,
            total: 0.0,
            calls: 0,
        }
    }

    pub fn collect(&mut self, value: f64, now: Instant, interval: Duration) -> Option<StatsReport> {
        let mut report = None;
        if self.calls == 0 {
            self.last_callback_time = now;
        } else if now > self.last_callback_time + interval {
            report = Some(StatsReport {
                min: self.min,
                max: self.max,
                average: self.total / f64::from(self.calls),
            });
            *self = MinMaxAvgTracker::started_at(now);
        }
        self.min = self.min.min(value);
        self.max = self.max.max(value);
        self.total += value;
        self.calls += 1;
        report
    }
}

impl Default for MinMaxAvgTracker {
    fn default() -> MinMaxAvgTracker {
        MinMaxAvgTracker::new()
    }
}

#[derive(Debug)]
pub struct SleepOvershootLogger {
    point1: Instant,
    tracker: MinMaxAvgTracker,
    interval: Duration,
}

impl SleepOvershootLogger {
    pub fn new() -> SleepOvershootLogger {
        SleepOvershootLogger {
            point1: Instant::now(),
            tracker: MinMaxAvgTracker::new(),
            interval: Duration::from_secs(20),
        }
    }

    pub fn first_point(&mut self, point: Instant) {
        self.point1 = point;
    }

    pub fn second_point_now_and_log(&mut self) {
        if !tracing::enabled!(Level::DEBUG) {
            return;
        }
        let now = Instant::now();
        let overshoot_ms = if now >= self.point1 {
            now.duration_since(self.point1).as_secs_f64() * 1000.0
        } else {
            -(self.point1.duration_since(now).as_secs_f64() * 1000.0)
        };
        if let Some(report) = self.tracker.collect(overshoot_ms, now, self.interval) {
            debug!(
                "Frame capture sleep overshoot (min/max/avg): {:.2}ms/{:.2}ms/{:.2}ms",
                report.min, report.max, report.average
            );
        }
    }
}

impl Default for SleepOvershootLogger {
    fn default() -> SleepOvershootLogger {
        SleepOvershootLogger::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_reports_after_the_interval_and_restarts() {
        let start = Instant::now();
        let interval = Duration::from_secs(5);
        let mut tracker = MinMaxAvgTracker::new();
        assert_eq!(tracker.collect(1.0, start, interval), None);
        assert_eq!(
            tracker.collect(3.0, start + Duration::from_secs(1), interval),
            None
        );
        assert_eq!(
            tracker.collect(2.0, start + Duration::from_secs(2), interval),
            None
        );
        let report = tracker
            .collect(10.0, start + Duration::from_secs(6), interval)
            .expect("interval elapsed so a report is due");
        assert_eq!(
            report,
            StatsReport {
                min: 1.0,
                max: 3.0,
                average: 2.0
            }
        );
        assert_eq!(
            tracker.collect(4.0, start + Duration::from_secs(7), interval),
            None
        );
    }
}
