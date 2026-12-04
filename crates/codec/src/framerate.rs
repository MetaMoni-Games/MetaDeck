#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    pub num: u32,
    pub den: u32,
}

fn greatest_common_divisor(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    a
}

fn framerate_x100_to_rational(framerate_x100: u32) -> Rational {
    if framerate_x100.is_multiple_of(2997) {
        return Rational {
            num: (framerate_x100 / 2997) * 30000,
            den: 1001,
        };
    }
    match framerate_x100 {
        2397 | 2398 => Rational {
            num: 24000,
            den: 1001,
        },
        _ => {
            let divisor = greatest_common_divisor(framerate_x100, 100);
            Rational {
                num: framerate_x100 / divisor,
                den: 100 / divisor,
            }
        }
    }
}

pub fn framerate_to_rational(framerate: u32, framerate_x100: u32) -> Rational {
    if framerate_x100 > 0 {
        return framerate_x100_to_rational(framerate_x100);
    }
    Rational {
        num: framerate,
        den: 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_framerate_without_x100() {
        assert_eq!(framerate_to_rational(60, 0), Rational { num: 60, den: 1 });
    }

    #[test]
    fn x100_integer_rates_reduce_to_whole_numbers() {
        assert_eq!(
            framerate_to_rational(60, 6000),
            Rational { num: 60, den: 1 }
        );
        assert_eq!(
            framerate_to_rational(120, 12000),
            Rational { num: 120, den: 1 }
        );
        assert_eq!(
            framerate_to_rational(30, 3000),
            Rational { num: 30, den: 1 }
        );
    }

    #[test]
    fn ntsc_rates_use_denominator_1001() {
        assert_eq!(
            framerate_to_rational(60, 5994),
            Rational {
                num: 60000,
                den: 1001
            }
        );
        assert_eq!(
            framerate_to_rational(30, 2997),
            Rational {
                num: 30000,
                den: 1001
            }
        );
        assert_eq!(
            framerate_to_rational(120, 11988),
            Rational {
                num: 120000,
                den: 1001
            }
        );
    }

    #[test]
    fn film_rates_use_24000_over_1001() {
        assert_eq!(
            framerate_to_rational(24, 2397),
            Rational {
                num: 24000,
                den: 1001
            }
        );
        assert_eq!(
            framerate_to_rational(24, 2398),
            Rational {
                num: 24000,
                den: 1001
            }
        );
    }

    #[test]
    fn fractional_rates_are_reduced() {
        assert_eq!(
            framerate_to_rational(60, 5950),
            Rational { num: 119, den: 2 }
        );
        assert_eq!(
            framerate_to_rational(60, 5997),
            Rational {
                num: 5997,
                den: 100
            }
        );
    }
}
