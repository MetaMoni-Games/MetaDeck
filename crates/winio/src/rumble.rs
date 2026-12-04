pub fn scale_rumble(strength: u8) -> u16 {
    u16::from(strength) * 256
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RumbleFilter {
    last_low_freq: u16,
    last_high_freq: u16,
}

impl RumbleFilter {
    pub fn filter(&mut self, large_motor: u8, small_motor: u8) -> Option<(u16, u16)> {
        let low_freq = scale_rumble(large_motor);
        let high_freq = scale_rumble(small_motor);
        if high_freq == self.last_high_freq && low_freq == self.last_low_freq {
            return None;
        }
        self.last_low_freq = low_freq;
        self.last_high_freq = high_freq;
        Some((low_freq, high_freq))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LightbarFilter {
    last: (u8, u8, u8),
}

impl LightbarFilter {
    pub fn filter(&mut self, red: u8, green: u8, blue: u8) -> Option<(u8, u8, u8)> {
        let next = (red, green, blue);
        if next == self.last {
            return None;
        }
        self.last = next;
        Some(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaling_preserves_the_established_range_for_every_amplitude() {
        for strength in 0..=255u16 {
            assert_eq!(scale_rumble(strength as u8), strength * 256);
        }
        assert_eq!(scale_rumble(255), 65280);
    }

    #[test]
    fn large_motor_is_low_frequency_and_small_motor_is_high_frequency() {
        let mut filter = RumbleFilter::default();
        assert_eq!(filter.filter(200, 10), Some((200 * 256, 10 * 256)));
    }

    #[test]
    fn duplicate_rumble_is_not_resent() {
        let mut filter = RumbleFilter::default();
        assert_eq!(filter.filter(1, 2), Some((256, 512)));
        assert_eq!(filter.filter(1, 2), None);
        assert_eq!(filter.filter(1, 3), Some((256, 768)));
        assert_eq!(filter.filter(2, 3), Some((512, 768)));
        assert_eq!(filter.filter(2, 3), None);
    }

    #[test]
    fn initial_silence_is_not_sent_but_returning_to_silence_is() {
        let mut filter = RumbleFilter::default();
        assert_eq!(filter.filter(0, 0), None);
        assert_eq!(filter.filter(9, 0), Some((9 * 256, 0)));
        assert_eq!(filter.filter(0, 0), Some((0, 0)));
        assert_eq!(filter.filter(0, 0), None);
    }

    #[test]
    fn lightbar_duplicates_are_suppressed_and_initial_black_is_not_sent() {
        let mut filter = LightbarFilter::default();
        assert_eq!(filter.filter(0, 0, 0), None);
        assert_eq!(filter.filter(1, 2, 3), Some((1, 2, 3)));
        assert_eq!(filter.filter(1, 2, 3), None);
        assert_eq!(filter.filter(1, 2, 4), Some((1, 2, 4)));
        assert_eq!(filter.filter(0, 0, 0), Some((0, 0, 0)));
    }
}
