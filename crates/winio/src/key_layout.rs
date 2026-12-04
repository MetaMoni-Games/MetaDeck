pub const US_ENGLISH_VIRTUAL_KEY_TO_SCAN_CODE: [u8; 256] = [
    0, 0, 0, 70, 0, 0, 0, 0, 14, 15, 0, 0, 76, 28, 0, 0, 42, 29, 56, 0, 58, 0, 0, 0, 0, 0, 0, 1, 0,
    0, 0, 0, 57, 73, 81, 79, 71, 75, 72, 77, 80, 0, 0, 0, 84, 82, 83, 99, 11, 2, 3, 4, 5, 6, 7, 8,
    9, 10, 0, 0, 0, 0, 0, 0, 0, 30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16,
    19, 31, 20, 22, 47, 17, 45, 21, 44, 91, 92, 93, 0, 95, 82, 79, 80, 81, 75, 76, 77, 71, 72, 73,
    55, 78, 0, 74, 83, 53, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88, 100, 101, 102, 103, 104,
    105, 106, 107, 108, 109, 110, 118, 0, 0, 0, 0, 0, 0, 0, 0, 69, 70, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 42, 54, 29, 29, 56, 56, 106, 105, 103, 104, 101, 102, 50, 32, 46, 48, 25, 16,
    36, 34, 108, 109, 107, 33, 0, 0, 39, 13, 51, 12, 52, 53, 41, 115, 126, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 26, 43, 27, 40, 0, 0, 0, 86, 0, 0, 0, 0, 0, 0,
    113, 92, 123, 0, 111, 90, 0, 0, 91, 0, 95, 0, 94, 0, 0, 0, 93, 0, 98, 0, 0, 0, 0,
];

pub fn us_english_scan_code(key_code: u16) -> u16 {
    u16::from(US_ENGLISH_VIRTUAL_KEY_TO_SCAN_CODE[usize::from(key_code & 0xFF)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_spot_checks_from_the_reference() {
        assert_eq!(us_english_scan_code(0x41), 30);
        assert_eq!(us_english_scan_code(0x0D), 28);
        assert_eq!(us_english_scan_code(0x1B), 1);
        assert_eq!(us_english_scan_code(0x20), 57);
        assert_eq!(us_english_scan_code(0x25), 75);
        assert_eq!(us_english_scan_code(0x5B), 91);
        assert_eq!(us_english_scan_code(0x70), 59);
        assert_eq!(us_english_scan_code(0xA3), 29);
        assert_eq!(us_english_scan_code(0xA5), 56);
        assert_eq!(us_english_scan_code(0xBA), 39);
        assert_eq!(us_english_scan_code(0xF9), 93);
        assert_eq!(us_english_scan_code(0x13), 0);
        assert_eq!(us_english_scan_code(0xFF), 0);
    }

    #[test]
    fn only_the_low_byte_of_the_key_code_is_used() {
        assert_eq!(us_english_scan_code(0x0141), us_english_scan_code(0x41));
    }

    #[test]
    fn table_has_the_reference_number_of_mapped_keys() {
        let mapped = US_ENGLISH_VIRTUAL_KEY_TO_SCAN_CODE
            .iter()
            .filter(|code| **code != 0)
            .count();
        assert_eq!(mapped, 152);
    }
}
