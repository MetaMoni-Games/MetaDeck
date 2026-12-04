use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("missing query argument {0}")]
pub struct MissingArgument(pub String);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryArgs {
    pairs: Vec<(String, String)>,
}

fn hex_value(character: u8) -> Option<u8> {
    match character {
        b'0'..=b'9' => Some(character - b'0'),
        b'a'..=b'f' => Some(character - b'a' + 10),
        b'A'..=b'F' => Some(character - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn is_c_space(character: u8) -> bool {
    matches!(character, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn strtol_hex_pair(pair: [u8; 2]) -> u8 {
    let mut index: usize = 0;
    while index < pair.len() && is_c_space(pair[index]) {
        index += 1;
    }
    let mut negative: bool = false;
    if index < pair.len() && (pair[index] == b'+' || pair[index] == b'-') {
        negative = pair[index] == b'-';
        index += 1;
    }
    let mut value: i64 = 0;
    while index < pair.len() {
        let Some(digit) = hex_value(pair[index]) else {
            break;
        };
        value = value * 16 + i64::from(digit);
        index += 1;
    }
    let signed: i64 = if negative { -value } else { value };
    signed as u8
}

pub fn percent_decode(value: &str) -> String {
    let bytes: &[u8] = value.as_bytes();
    let mut decoded: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index: usize = 0;
    while index < bytes.len() {
        let character: u8 = bytes[index];
        if character == b'%' && index + 2 < bytes.len() {
            decoded.push(strtol_hex_pair([bytes[index + 1], bytes[index + 2]]));
            index += 3;
            continue;
        }
        if character == b'+' {
            decoded.push(b' ');
        } else {
            decoded.push(character);
        }
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

impl QueryArgs {
    pub fn parse(query: &str) -> Self {
        let mut pairs: Vec<(String, String)> = Vec::new();
        for segment in query.split('&') {
            let (name, value): (&str, &str) = match segment.split_once('=') {
                Some((name, value)) => (name, value),
                None => (segment, ""),
            };
            if name.is_empty() {
                continue;
            }
            pairs.push((name.to_string(), percent_decode(value)));
        }
        Self { pairs }
    }

    pub fn names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::with_capacity(self.pairs.len());
        for (name, _) in &self.pairs {
            names.push(name);
        }
        names
    }

    pub fn find(&self, name: &str) -> Option<&str> {
        for (existing, value) in &self.pairs {
            if existing.eq_ignore_ascii_case(name) {
                return Some(value);
            }
        }
        None
    }

    pub fn contains(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    pub fn require(&self, name: &str) -> Result<&str, MissingArgument> {
        self.find(name)
            .ok_or_else(|| MissingArgument(name.to_string()))
    }

    pub fn get_or<'a>(&'a self, name: &str, default: &'a str) -> &'a str {
        self.find(name).unwrap_or(default)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pairs_with_case_insensitive_names() {
        let args: QueryArgs = QueryArgs::parse("uniqueid=0123&PHRASE=getservercert&flag");
        assert_eq!(args.find("UniqueId"), Some("0123"));
        assert_eq!(args.find("phrase"), Some("getservercert"));
        assert_eq!(args.find("flag"), Some(""));
        assert!(args.find("missing").is_none());
        assert!(args.contains("flag"));
    }

    #[test]
    fn names_lists_every_parsed_name_without_values() {
        let args: QueryArgs = QueryArgs::parse("rikey=secret&&=2&flag&rikey=again&salt=");
        assert_eq!(args.names(), vec!["rikey", "flag", "rikey", "salt"]);
        assert!(QueryArgs::parse("").names().is_empty());
    }

    #[test]
    fn first_duplicate_wins_and_empty_names_are_skipped() {
        let args: QueryArgs = QueryArgs::parse("a=1&&=2&a=3&b=");
        assert_eq!(args.find("a"), Some("1"));
        assert_eq!(args.find("b"), Some(""));
        assert!(args.find("").is_none());
    }

    #[test]
    fn decodes_percent_escapes_and_plus_in_values_only() {
        let args: QueryArgs = QueryArgs::parse("devicename=My%20Phone+2&mode=1920x1080x60");
        assert_eq!(args.find("devicename"), Some("My Phone 2"));
        assert_eq!(args.find("mode"), Some("1920x1080x60"));
        assert_eq!(percent_decode("%41%62"), "Ab");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%zz"), "a\0");
    }

    #[test]
    fn require_and_get_or_report_missing_arguments() {
        let args: QueryArgs = QueryArgs::parse("a=1");
        assert_eq!(args.require("a"), Ok("1"));
        assert_eq!(args.require("b"), Err(MissingArgument("b".to_string())));
        assert_eq!(args.get_or("b", "fallback"), "fallback");
        assert_eq!(args.get_or("a", "fallback"), "1");
        assert_eq!(QueryArgs::parse("").find("a"), None);
    }

    #[test]
    fn utility_hpp_percent_decode_follows_strtol_on_the_two_characters() {
        assert_eq!(percent_decode("a%4"), "a%4");
        assert_eq!(percent_decode("%41x"), "Ax");
        assert_eq!(percent_decode("%4gx"), "\u{4}x");
        assert_eq!(percent_decode("%g4x"), "\0x");
        assert_eq!(percent_decode("%+4x"), "\u{4}x");
        assert_eq!(percent_decode("%-1x"), "\u{fffd}x");
        assert_eq!(percent_decode("% 4x"), "\u{4}x");
        assert_eq!(percent_decode("%\t x"), "\0x");
        assert_eq!(percent_decode("%0xx"), "\0x");
    }

    #[test]
    fn utility_hpp_query_value_may_contain_equals_and_name_stops_at_the_first_one() {
        let args: QueryArgs = QueryArgs::parse("a=b=c&d==&e");
        assert_eq!(args.find("a"), Some("b=c"));
        assert_eq!(args.find("d"), Some("="));
        assert_eq!(args.find("e"), Some(""));
    }

    #[test]
    fn utility_hpp_names_are_not_decoded() {
        let args: QueryArgs = QueryArgs::parse("a%20b=1&c+d=2");
        assert_eq!(args.find("a%20b"), Some("1"));
        assert_eq!(args.find("c+d"), Some("2"));
        assert!(args.find("a b").is_none());
    }
}
