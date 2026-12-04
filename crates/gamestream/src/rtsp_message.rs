use thiserror::Error;

pub const SEQ_INVALID: i32 = -1;
pub const RTSP_PROTOCOL: &str = "RTSP/1.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("malformed rtsp message")]
pub struct RtspParseError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RtspKind {
    Request {
        command: String,
        target: String,
    },
    Response {
        status_code: i32,
        status_string: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtspMessage {
    pub kind: RtspKind,
    pub protocol: String,
    pub options: Vec<(String, String)>,
    pub sequence_number: i32,
    pub payload: Vec<u8>,
}

impl RtspMessage {
    pub fn option(&self, name: &str) -> Option<&str> {
        for (existing, content) in &self.options {
            if existing.eq_ignore_ascii_case(name) {
                return Some(content);
            }
        }
        None
    }

    pub fn option_exact(&self, name: &str) -> Option<&str> {
        for (existing, content) in &self.options {
            if existing == name {
                return Some(content);
            }
        }
        None
    }

    pub fn command(&self) -> Option<&str> {
        match &self.kind {
            RtspKind::Request { command, .. } => Some(command),
            RtspKind::Response { .. } => None,
        }
    }

    pub fn target(&self) -> Option<&str> {
        match &self.kind {
            RtspKind::Request { target, .. } => Some(target),
            RtspKind::Response { .. } => None,
        }
    }
}

fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

fn skip_blanks(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if !is_blank(first) {
            break;
        }
        bytes = rest;
    }
    bytes
}

fn trim_trailing_blanks(mut bytes: &[u8]) -> &[u8] {
    while let Some((&last, rest)) = bytes.split_last() {
        if !is_blank(last) {
            break;
        }
        bytes = rest;
    }
    bytes
}

fn next_token<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    let start: &[u8] = skip_blanks(rest);
    if start.is_empty() {
        *rest = start;
        return None;
    }
    let length: usize = start
        .iter()
        .position(|byte| is_blank(*byte))
        .unwrap_or(start.len());
    let token: &[u8] = &start[..length];
    *rest = skip_blanks(&start[length..]);
    Some(token)
}

fn parse_decimal(text: &[u8]) -> Option<i64> {
    let digits: &[u8] = match text.first() {
        Some(b'+') | Some(b'-') => &text[1..],
        _ => text,
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut value: i64 = 0;
    for digit in digits {
        value = value
            .checked_mul(10)?
            .checked_add(i64::from(digit - b'0'))?;
    }
    if text.first() == Some(&b'-') {
        value = -value;
    }
    Some(value)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn is_line_break(byte: u8) -> bool {
    byte == b'\r' || byte == b'\n'
}

fn line_end_from(data: &[u8], start: usize) -> Option<usize> {
    data[start..]
        .iter()
        .position(|byte| is_line_break(*byte))
        .map(|offset| start + offset)
}

fn after_line_break(data: &[u8], line_end: usize) -> usize {
    let mut next: usize = line_end + 1;
    if data[line_end] == b'\r' && next < data.len() && data[next] == b'\n' {
        next += 1;
    }
    next
}

struct HeaderEnd {
    payload_start: Option<usize>,
}

fn check_message_ended(data: &[u8], position: usize) -> Option<HeaderEnd> {
    let remaining: usize = data.len() - position;
    if remaining == 0 {
        return Some(HeaderEnd {
            payload_start: None,
        });
    }
    if remaining == 1 && data[position] == b'\r' {
        return Some(HeaderEnd {
            payload_start: None,
        });
    }
    if remaining >= 2 && &data[position..position + 2] == b"\r\n" {
        let payload_start: Option<usize> = (remaining > 2).then_some(position + 2);
        return Some(HeaderEnd { payload_start });
    }
    if remaining >= 1 && data[position] == b'\n' {
        let payload_start: Option<usize> = (remaining > 1).then_some(position + 1);
        return Some(HeaderEnd { payload_start });
    }
    None
}

fn insert_option(options: &mut Vec<(String, String)>, name: String, content: String) {
    for existing in options.iter_mut() {
        if existing.0.eq_ignore_ascii_case(&name) {
            *existing = (name, content);
            return;
        }
    }
    options.push((name, content));
}

pub fn parse_message(data: &[u8]) -> Result<RtspMessage, RtspParseError> {
    if data.is_empty() {
        return Err(RtspParseError);
    }
    let first_line_end: usize = line_end_from(data, 0).ok_or(RtspParseError)?;
    let mut position: usize = after_line_break(data, first_line_end);

    let mut line: &[u8] = skip_blanks(&data[..first_line_end]);
    let protocol: String;
    let kind: RtspKind;
    if line.starts_with(b"RTSP/") {
        protocol = text(next_token(&mut line).ok_or(RtspParseError)?);
        let code_token: &[u8] = next_token(&mut line).ok_or(RtspParseError)?;
        let status_code: i64 = parse_decimal(code_token).ok_or(RtspParseError)?;
        if status_code <= 0 || status_code > i64::from(i32::MAX) {
            return Err(RtspParseError);
        }
        kind = RtspKind::Response {
            status_code: status_code as i32,
            status_string: text(trim_trailing_blanks(line)),
        };
    } else {
        let command: Option<&[u8]> = next_token(&mut line);
        let target: Option<&[u8]> = next_token(&mut line);
        let protocol_token: Option<&[u8]> = next_token(&mut line);
        let (Some(command), Some(target), Some(protocol_token)) = (command, target, protocol_token)
        else {
            return Err(RtspParseError);
        };
        protocol = text(protocol_token);
        kind = RtspKind::Request {
            command: text(command),
            target: text(target),
        };
    }
    if protocol != RTSP_PROTOCOL {
        return Err(RtspParseError);
    }

    let mut options: Vec<(String, String)> = Vec::new();
    let mut ended: Option<HeaderEnd> = None;
    while position <= data.len() {
        if let Some(end) = check_message_ended(data, position) {
            ended = Some(end);
            break;
        }
        let Some(line_end) = line_end_from(data, position) else {
            break;
        };
        let next: usize = after_line_break(data, line_end);
        let header_line: &[u8] = &data[position..line_end];
        let colon: usize = header_line
            .iter()
            .position(|byte| *byte == b':')
            .ok_or(RtspParseError)?;
        let name: &[u8] = trim_trailing_blanks(skip_blanks(&header_line[..colon]));
        if name.is_empty() {
            return Err(RtspParseError);
        }
        let content: &[u8] = trim_trailing_blanks(skip_blanks(&header_line[colon + 1..]));
        insert_option(&mut options, text(name), text(content));
        position = next;
    }
    let Some(end) = ended else {
        return Err(RtspParseError);
    };

    let mut sequence_number: i32 = SEQ_INVALID;
    for (name, content) in &options {
        if name.eq_ignore_ascii_case("CSeq") {
            if let Some(value) = parse_decimal(content.as_bytes())
                && (0..=i64::from(i32::MAX)).contains(&value)
            {
                sequence_number = value as i32;
            }
            break;
        }
    }

    let payload: Vec<u8> = match end.payload_start {
        Some(start) => data[start..].to_vec(),
        None => Vec::new(),
    };
    Ok(RtspMessage {
        kind,
        protocol,
        options,
        sequence_number,
        payload,
    })
}

pub fn serialize_response(
    status_code: i32,
    status_string: &str,
    options: &[(String, String)],
) -> Vec<u8> {
    let mut output: String = format!("{RTSP_PROTOCOL} {status_code} {status_string}\r\n");
    for (name, content) in options {
        output.push_str(name);
        output.push_str(": ");
        output.push_str(content);
        output.push_str("\r\n");
    }
    output.push_str("\r\n");
    output.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<RtspMessage, RtspParseError> {
        parse_message(text.as_bytes())
    }

    #[test]
    fn parses_an_options_request_like_moonlight_sends_it() {
        let message: RtspMessage = parse(
            "OPTIONS rtsp://192.0.2.10:48010 RTSP/1.0\r\nCSeq: 1\r\nX-GS-ClientVersion: 14\r\n\
             Host: 192.0.2.10\r\n\r\n",
        )
        .expect("parses");
        assert_eq!(message.command(), Some("OPTIONS"));
        assert_eq!(message.target(), Some("rtsp://192.0.2.10:48010"));
        assert_eq!(message.protocol, "RTSP/1.0");
        assert_eq!(message.sequence_number, 1);
        assert_eq!(message.option("x-gs-clientversion"), Some("14"));
        assert_eq!(message.option_exact("Host"), Some("192.0.2.10"));
        assert_eq!(message.option_exact("host"), None);
        assert!(message.payload.is_empty());
    }

    #[test]
    fn parses_a_request_with_payload() {
        let message: RtspMessage = parse(
            "ANNOUNCE streamid=video RTSP/1.0\r\nCSeq: 5\r\nContent-length: 7\r\n\r\nv=0\r\ns=x",
        )
        .expect("parses");
        assert_eq!(message.sequence_number, 5);
        assert_eq!(message.payload, b"v=0\r\ns=x");
        assert_eq!(message.option("content-length"), Some("7"));
    }

    #[test]
    fn duplicate_options_replace_the_earlier_value_in_place() {
        let message: RtspMessage =
            parse("PLAY x RTSP/1.0\r\nCSeq: 1\r\nA: one\r\ncseq: 9\r\n\r\n").expect("parses");
        assert_eq!(message.options.len(), 2);
        assert_eq!(message.options[0], ("cseq".to_string(), "9".to_string()));
        assert_eq!(message.sequence_number, 9);
    }

    #[test]
    fn missing_or_invalid_cseq_yields_the_invalid_sequence() {
        assert_eq!(
            parse("PLAY x RTSP/1.0\r\n\r\n")
                .expect("parses")
                .sequence_number,
            SEQ_INVALID
        );
        assert_eq!(
            parse("PLAY x RTSP/1.0\r\nCSeq: abc\r\n\r\n")
                .expect("parses")
                .sequence_number,
            SEQ_INVALID
        );
        assert_eq!(
            parse("PLAY x RTSP/1.0\r\nCSeq: -3\r\n\r\n")
                .expect("parses")
                .sequence_number,
            SEQ_INVALID
        );
    }

    #[test]
    fn parses_responses() {
        let message: RtspMessage =
            parse("RTSP/1.0 200 OK\r\nCSeq: 2\r\nSession: DEADBEEFCAFE;timeout = 90\r\n\r\n")
                .expect("parses");
        assert_eq!(
            message.kind,
            RtspKind::Response {
                status_code: 200,
                status_string: "OK".to_string()
            }
        );
        assert_eq!(message.option("Session"), Some("DEADBEEFCAFE;timeout = 90"));
        assert!(message.command().is_none());
    }

    #[test]
    fn tolerates_bare_line_feeds_and_a_missing_final_crlf() {
        let bare: RtspMessage = parse("PLAY x RTSP/1.0\nCSeq: 4\n\nbody").expect("parses");
        assert_eq!(bare.sequence_number, 4);
        assert_eq!(bare.payload, b"body");
        let unterminated: RtspMessage = parse("PLAY x RTSP/1.0\r\nCSeq: 4\r\n").expect("parses");
        assert_eq!(unterminated.sequence_number, 4);
        let one_byte: RtspMessage = parse("PLAY x RTSP/1.0\r\nCSeq: 4\r\n\r").expect("parses");
        assert!(one_byte.payload.is_empty());
    }

    #[test]
    fn rejects_malformed_messages() {
        for text in [
            "",
            "\r\n",
            "OPTIONS rtsp://x RTSP/1.0",
            "OPTIONS rtsp://x\r\n\r\n",
            "OPTIONS rtsp://x HTTP/1.1\r\n\r\n",
            "OPTIONS rtsp://x RTSP/1.0\r\nNoColonHere\r\n\r\n",
            "OPTIONS rtsp://x RTSP/1.0\r\n: empty-name\r\n\r\n",
            "RTSP/1.0 abc OK\r\n\r\n",
            "RTSP/1.0 0 OK\r\n\r\n",
            "RTSP/1.0\r\n\r\n",
        ] {
            assert_eq!(parse(text), Err(RtspParseError), "{text:?}");
        }
    }

    #[test]
    fn header_values_are_trimmed_and_names_may_have_blanks() {
        let message: RtspMessage =
            parse("PLAY x RTSP/1.0\r\n  Name \t:   padded value \t \r\n\r\n").expect("parses");
        assert_eq!(
            message.options,
            vec![("Name".to_string(), "padded value".to_string())]
        );
    }

    #[test]
    fn serializes_responses_with_crlf_and_option_order() {
        let options: Vec<(String, String)> = vec![
            ("CSeq".to_string(), "3".to_string()),
            (
                "Session".to_string(),
                "DEADBEEFCAFE;timeout = 90".to_string(),
            ),
        ];
        assert_eq!(
            serialize_response(200, "OK", &options),
            b"RTSP/1.0 200 OK\r\nCSeq: 3\r\nSession: DEADBEEFCAFE;timeout = 90\r\n\r\n"
        );
        assert_eq!(
            serialize_response(404, "NOT FOUND", &[]),
            b"RTSP/1.0 404 NOT FOUND\r\n\r\n"
        );
    }

    #[test]
    fn serialized_responses_parse_back() {
        let options: Vec<(String, String)> = vec![("CSeq".to_string(), "8".to_string())];
        let wire: Vec<u8> = serialize_response(400, "BAD REQUEST", &options);
        let message: RtspMessage = parse_message(&wire).expect("parses");
        assert_eq!(message.sequence_number, 8);
        assert_eq!(
            message.kind,
            RtspKind::Response {
                status_code: 400,
                status_string: "BAD REQUEST".to_string()
            }
        );
    }
}
