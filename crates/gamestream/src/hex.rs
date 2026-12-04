const UPPER_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

pub fn encode_upper(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(UPPER_DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(UPPER_DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

pub fn encode_upper_reversed(bytes: &[u8]) -> String {
    let reversed: Vec<u8> = bytes.iter().rev().copied().collect();
    encode_upper(&reversed)
}

fn nibble(character: u8) -> u8 {
    if character.is_ascii_digit() {
        return character - b'0';
    }
    (character | 0x20).wrapping_sub(b'a').wrapping_add(10)
}

pub fn decode_strict(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) || !bytes.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let (pairs, _) = bytes.as_chunks::<2>();
    Some(
        pairs
            .iter()
            .map(|pair| (nibble(pair[0]) << 4) | nibble(pair[1]))
            .collect(),
    )
}

pub fn decode_lenient(text: &str) -> Vec<u8> {
    let mut nibbles: Vec<u8> = Vec::with_capacity(text.len());
    for character in text.bytes() {
        if character.is_ascii_alphanumeric() {
            nibbles.push(nibble(character));
        }
    }
    let skip = nibbles.len() % 2;
    let mut bytes: Vec<u8> = Vec::with_capacity(nibbles.len() / 2);
    let (pairs, _) = nibbles[skip..].as_chunks::<2>();
    for pair in pairs {
        bytes.push((pair[0] << 4) | pair[1]);
    }
    bytes
}

pub fn from_view(text: &str) -> i64 {
    let bytes: &[u8] = text.as_bytes();
    let Some((&first, _)) = bytes.split_first() else {
        return 0;
    };
    let mut result: i64 = 0;
    let mut multiplier: i64 = 1;
    for &character in bytes[1..].iter().rev() {
        let digit: i64 = i64::from(character) - i64::from(b'0');
        result = result.wrapping_add(digit.wrapping_mul(multiplier));
        multiplier = multiplier.wrapping_mul(10);
    }
    if first != b'-' {
        let digit: i64 = i64::from(first) - i64::from(b'0');
        return result.wrapping_add(digit.wrapping_mul(multiplier));
    }
    result.wrapping_neg()
}

pub fn atoi(text: &str) -> i32 {
    let bytes: &[u8] = text.as_bytes();
    let mut index: usize = 0;
    while index < bytes.len() && matches!(bytes[index], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
    {
        index += 1;
    }
    let mut negative = false;
    if index < bytes.len() && (bytes[index] == b'-' || bytes[index] == b'+') {
        negative = bytes[index] == b'-';
        index += 1;
    }
    let mut value: i64 = 0;
    while index < bytes.len() && bytes[index].is_ascii_digit() {
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(bytes[index] - b'0'));
        index += 1;
    }
    if negative {
        value = -value;
    }
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_upper_hex_forward_and_reversed() {
        assert_eq!(encode_upper(&[0x00, 0xab, 0xff]), "00ABFF");
        assert_eq!(encode_upper_reversed(&[0x00, 0xab, 0xff]), "FFAB00");
        assert_eq!(encode_upper(&[]), "");
    }

    #[test]
    fn decodes_hex_skipping_separators() {
        assert_eq!(decode_lenient("00abFF"), vec![0x00, 0xab, 0xff]);
        assert_eq!(decode_lenient("00-ab:ff"), vec![0x00, 0xab, 0xff]);
        assert_eq!(decode_lenient(""), Vec::<u8>::new());
    }

    #[test]
    fn decoding_odd_digit_count_drops_the_leading_digit() {
        assert_eq!(decode_lenient("fabc"), vec![0xfa, 0xbc]);
        assert_eq!(decode_lenient("abc"), vec![0xbc]);
    }

    #[test]
    fn from_view_matches_the_naive_digit_parser() {
        assert_eq!(from_view("0"), 0);
        assert_eq!(from_view("196610"), 196610);
        assert_eq!(from_view("-12"), -12);
        assert_eq!(from_view(""), 0);
        assert_eq!(from_view("7"), 7);
    }

    #[test]
    fn from_view_of_letters_is_deterministic_arithmetic() {
        let value: i64 = from_view("unknown");
        assert_eq!(value, from_view("unknown"));
        assert_ne!(value, 0);
    }

    #[test]
    fn atoi_follows_the_c_runtime() {
        assert_eq!(atoi("1920"), 1920);
        assert_eq!(atoi("  42abc"), 42);
        assert_eq!(atoi("-5"), -5);
        assert_eq!(atoi("abc"), 0);
        assert_eq!(atoi(""), 0);
        assert_eq!(atoi("99999999999"), i32::MAX);
    }
}
