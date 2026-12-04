use std::time::Duration;

use tracing::info;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MinimumFps {
    pub target: f64,
    pub max_frametime: Duration,
    pub max_frametime_ms: f64,
}

impl MinimumFps {
    pub fn new(configured_target: f64, client_framerate: i32) -> Self {
        let target = if configured_target > 0.0 {
            configured_target
        } else {
            f64::from(client_framerate / 2)
        };
        let max_frametime_ms = 1000.0 / target;
        let max_frametime =
            Duration::try_from_secs_f64(max_frametime_ms / 1000.0).unwrap_or(Duration::MAX);
        Self {
            target,
            max_frametime,
            max_frametime_ms,
        }
    }

    pub fn log(&self) {
        info!(
            "Minimum FPS target set to ~{}fps ({}ms)",
            format_double(self.target),
            format_double(self.max_frametime_ms)
        );
    }
}

pub fn format_double(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    if !value.is_finite() {
        return if value.is_nan() {
            "nan".to_owned()
        } else if value > 0.0 {
            "inf".to_owned()
        } else {
            "-inf".to_owned()
        };
    }
    let scientific = format!("{value:.5e}");
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("scientific formatting always contains an exponent");
    let exponent: i32 = exponent.parse().expect("exponent is an integer");
    if !(-4..6).contains(&exponent) {
        let mantissa = trim_zeros(mantissa);
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{mantissa}e{sign}{:02}", exponent.abs());
    }
    let decimals = usize::try_from(5 - exponent).expect("exponent is below six");
    trim_zeros(&format!("{value:.decimals$}")).to_owned()
}

fn trim_zeros(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_target_is_half_the_client_framerate() {
        let minimum = MinimumFps::new(0.0, 60);
        assert_eq!(minimum.target, 30.0);
        assert_eq!(minimum.max_frametime_ms, 1000.0 / 30.0);
        assert_eq!(
            minimum.max_frametime,
            Duration::from_secs_f64(1000.0 / 30.0 / 1000.0)
        );
    }

    #[test]
    fn default_target_uses_integer_division() {
        assert_eq!(MinimumFps::new(0.0, 59).target, 29.0);
        assert_eq!(MinimumFps::new(0.0, 144).target, 72.0);
        assert_eq!(MinimumFps::new(-1.0, 61).target, 30.0);
    }

    #[test]
    fn configured_target_wins() {
        let minimum = MinimumFps::new(10.0, 60);
        assert_eq!(minimum.target, 10.0);
        assert_eq!(minimum.max_frametime, Duration::from_millis(100));
    }

    #[test]
    fn a_one_fps_client_gives_an_unbounded_wait() {
        let minimum = MinimumFps::new(0.0, 1);
        assert_eq!(minimum.target, 0.0);
        assert_eq!(minimum.max_frametime, Duration::MAX);
    }

    #[test]
    fn double_formatting_matches_the_default_ostream() {
        assert_eq!(format_double(30.0), "30");
        assert_eq!(format_double(1000.0 / 30.0), "33.3333");
        assert_eq!(format_double(1000.0 / 72.0), "13.8889");
        assert_eq!(format_double(100.0), "100");
        assert_eq!(format_double(0.5), "0.5");
        assert_eq!(format_double(123456.0), "123456");
        assert_eq!(format_double(1234567.0), "1.23457e+06");
        assert_eq!(format_double(0.0001), "0.0001");
        assert_eq!(format_double(0.00001), "1e-05");
        assert_eq!(format_double(0.0), "0");
    }
}
