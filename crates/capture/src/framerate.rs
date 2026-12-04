use std::time::{Duration, Instant};

use tracing::info;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    pub numerator: u32,
    pub denominator: u32,
}

impl Rational {
    pub fn new(numerator: u32, denominator: u32) -> Rational {
        Rational {
            numerator,
            denominator,
        }
    }

    pub fn to_f64(self) -> f64 {
        f64::from(self.numerator) / f64::from(self.denominator)
    }
}

pub fn framerate_to_rational(framerate: u32, framerate_x100: u32) -> Rational {
    if framerate_x100 > 0 {
        return framerate_x100_to_rational(framerate_x100);
    }
    Rational::new(framerate, 1)
}

pub fn framerate_x100_to_rational(framerate_x100: u32) -> Rational {
    if framerate_x100.is_multiple_of(2997) {
        return Rational::new((framerate_x100 / 2997) * 30000, 1001);
    }
    match framerate_x100 {
        2397 | 2398 => Rational::new(24000, 1001),
        _ => {
            let (numerator, denominator) =
                double_to_rational(f64::from(framerate_x100) / 100.0, 1 << 26);
            Rational::new(numerator as u32, denominator as u32)
        }
    }
}

pub fn capture_frame_interval(framerate: u32, framerate_x100: u32) -> Duration {
    let fps = framerate_to_rational(framerate, framerate_x100);
    Duration::from_nanos(u64::from(fps.denominator) * 1_000_000_000 / u64::from(fps.numerator))
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    a
}

fn reduce(numerator: i64, denominator: i64, max: i64) -> (i64, i64) {
    let mut a0: (i64, i64) = (0, 1);
    let mut a1: (i64, i64) = (1, 0);
    let negative = (numerator < 0) ^ (denominator < 0);
    let divisor = gcd(numerator.abs(), denominator.abs());

    let mut num = numerator.abs();
    let mut den = denominator.abs();
    if divisor != 0 {
        num /= divisor;
        den /= divisor;
    }
    if num <= max && den <= max {
        a1 = (num, den);
        den = 0;
    }

    while den != 0 {
        let x = num / den;
        let next_den = num - den * x;
        let a2n = x * a1.0 + a0.0;
        let a2d = x * a1.1 + a0.1;

        if a2n > max || a2d > max {
            let mut x = x;
            if a1.0 != 0 {
                x = (max - a0.0) / a1.0;
            }
            if a1.1 != 0 {
                x = x.min((max - a0.1) / a1.1);
            }

            let lhs = i128::from(den) * (2 * i128::from(x) * i128::from(a1.1) + i128::from(a0.1));
            let rhs = i128::from(num) * i128::from(a1.1);
            if lhs > rhs {
                a1 = (x * a1.0 + a0.0, x * a1.1 + a0.1);
            }
            break;
        }

        a0 = a1;
        a1 = (a2n, a2d);
        num = den;
        den = next_den;
    }

    (if negative { -a1.0 } else { a1.0 }, a1.1)
}

fn double_to_rational(value: f64, max: i64) -> (i64, i64) {
    if value.is_nan() {
        return (0, 0);
    }
    if value.abs() > f64::from(i32::MAX) + 3.0 {
        return (if value < 0.0 { -1 } else { 1 }, 0);
    }

    let exponent_bits = ((value.abs().to_bits() >> 52) & 0x7ff) as i32;
    let exponent = if exponent_bits == 0 {
        0
    } else {
        exponent_bits - 1022
    };
    let exponent = (exponent - 1).max(0);
    let den: i64 = 1i64 << (61 - exponent);
    let scaled = (value * den as f64 + 0.5).floor() as i64;

    let (num, den_reduced) = reduce(scaled, den, max);
    if (num == 0 || den_reduced == 0) && value != 0.0 && max > 0 && max < i64::from(i32::MAX) {
        return reduce(scaled, den, i64::from(i32::MAX));
    }
    (num, den_reduced)
}

pub fn adjust_client_frame_rate(
    client_frame_rate: u32,
    client_frame_rate_strict: Option<Rational>,
    display_refresh_rate: Rational,
    display_refresh_rate_rounded: u32,
) -> Rational {
    if let Some(strict) = client_frame_rate_strict {
        return strict;
    }

    if display_refresh_rate.denominator > 1
        && display_refresh_rate_rounded > 0
        && client_frame_rate > 0
    {
        let mut candidate = display_refresh_rate;
        if client_frame_rate.is_multiple_of(display_refresh_rate_rounded) {
            candidate.numerator *= client_frame_rate / display_refresh_rate_rounded;
        } else if display_refresh_rate_rounded.is_multiple_of(client_frame_rate) {
            candidate.denominator *= display_refresh_rate_rounded / client_frame_rate;
        }
        let candidate_rate = candidate.to_f64();
        let requested = f64::from(client_frame_rate);
        if requested > candidate_rate && candidate_rate / requested > 0.99 {
            info!("Adjusted capture rate to {candidate_rate}fps to better match display");
            return candidate;
        }
    }

    Rational::new(client_frame_rate, 1)
}

pub fn pacing_sleep_target(group_start: Instant, group_frames: u32, rate: Rational) -> Instant {
    let scaled_frames = u64::from(group_frames) * u64::from(rate.denominator);
    let numerator = u64::from(rate.numerator);
    let seconds = (scaled_frames / numerator) as u32;
    let remainder = scaled_frames % numerator;
    group_start
        + Duration::from_secs(u64::from(seconds))
        + Duration::from_nanos(1_000_000_000 * remainder / numerator)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ntsc_rates_keep_the_1001_denominator() {
        assert_eq!(framerate_x100_to_rational(2997), Rational::new(30000, 1001));
        assert_eq!(framerate_x100_to_rational(5994), Rational::new(60000, 1001));
        assert_eq!(
            framerate_x100_to_rational(11988),
            Rational::new(120000, 1001)
        );
        assert_eq!(framerate_x100_to_rational(2397), Rational::new(24000, 1001));
        assert_eq!(framerate_x100_to_rational(2398), Rational::new(24000, 1001));
    }

    #[test]
    fn other_rates_reduce_exactly() {
        assert_eq!(framerate_x100_to_rational(6000), Rational::new(60, 1));
        assert_eq!(framerate_x100_to_rational(14400), Rational::new(144, 1));
        assert_eq!(framerate_x100_to_rational(2500), Rational::new(25, 1));
        assert_eq!(framerate_x100_to_rational(14375), Rational::new(575, 4));
        assert_eq!(framerate_x100_to_rational(5997), Rational::new(5997, 100));
        assert_eq!(framerate_x100_to_rational(1), Rational::new(1, 100));
    }

    #[test]
    fn integer_framerate_is_used_without_x100() {
        assert_eq!(framerate_to_rational(60, 0), Rational::new(60, 1));
        assert_eq!(framerate_to_rational(60, 5994), Rational::new(60000, 1001));
    }

    #[test]
    fn frame_interval_matches_the_rational() {
        assert_eq!(
            capture_frame_interval(60, 0),
            Duration::from_nanos(16_666_666)
        );
        assert_eq!(
            capture_frame_interval(60, 5994),
            Duration::from_nanos(16_683_333)
        );
        assert_eq!(
            capture_frame_interval(144, 0),
            Duration::from_nanos(6_944_444)
        );
    }

    #[test]
    fn strict_client_rate_wins() {
        let strict = Rational::new(60000, 1001);
        assert_eq!(
            adjust_client_frame_rate(60, Some(strict), Rational::new(60, 1), 60),
            strict
        );
    }

    #[test]
    fn integral_refresh_rate_keeps_the_client_rate() {
        assert_eq!(
            adjust_client_frame_rate(60, None, Rational::new(60, 1), 60),
            Rational::new(60, 1)
        );
        assert_eq!(
            adjust_client_frame_rate(120, None, Rational::new(144, 1), 144),
            Rational::new(120, 1)
        );
    }

    #[test]
    fn fractional_refresh_rate_close_to_the_request_lowers_the_capture_rate() {
        let refresh = Rational::new(60000, 1001);
        assert_eq!(adjust_client_frame_rate(60, None, refresh, 60), refresh);
    }

    #[test]
    fn fractional_refresh_rate_scales_for_multiples() {
        let refresh = Rational::new(60000, 1001);
        assert_eq!(
            adjust_client_frame_rate(120, None, refresh, 60),
            Rational::new(120000, 1001)
        );
        assert_eq!(
            adjust_client_frame_rate(30, None, refresh, 60),
            Rational::new(60000, 2002)
        );
    }

    #[test]
    fn capture_rate_is_never_raised_above_the_request() {
        let refresh = Rational::new(60060, 1000);
        assert_eq!(
            adjust_client_frame_rate(60, None, refresh, 60),
            Rational::new(60, 1)
        );
    }

    #[test]
    fn pacing_target_for_integer_rate() {
        let start = Instant::now();
        assert_eq!(pacing_sleep_target(start, 0, Rational::new(60, 1)), start);
        assert_eq!(
            pacing_sleep_target(start, 1, Rational::new(60, 1)),
            start + Duration::from_nanos(16_666_666)
        );
        assert_eq!(
            pacing_sleep_target(start, 60, Rational::new(60, 1)),
            start + Duration::from_secs(1)
        );
        assert_eq!(
            pacing_sleep_target(start, 90, Rational::new(60, 1)),
            start + Duration::from_millis(1500)
        );
    }

    #[test]
    fn pacing_target_for_ntsc_rate_does_not_drift() {
        let start = Instant::now();
        let rate = Rational::new(60000, 1001);
        assert_eq!(
            pacing_sleep_target(start, 60000, rate),
            start + Duration::from_secs(1001)
        );
        assert_eq!(
            pacing_sleep_target(start, 1, rate),
            start + Duration::from_nanos(16_683_333)
        );
    }
}
