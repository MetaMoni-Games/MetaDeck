use std::future::Future;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{Instant, timeout, timeout_at};

use crate::query::is_c_space;

const HEAD_DELIMITER: &[u8] = b"\r\n\r\n";
const CHUNK_LINE_DELIMITER: &[u8] = b"\r\n";
const MIN_CHUNK_LINE_BUFFER: usize = 16 + 2;
const READ_BLOCK: usize = 4096;
const STATUS_LINE_OK: &[u8] = b"HTTP/1.1 200 OK\r\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    pub(crate) request_timeout: Duration,
    pub(crate) content_timeout: Duration,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) query_string: String,
    pub(crate) http_version: String,
    pub(crate) header: Vec<(String, String)>,
    pub(crate) content: Vec<u8>,
}

impl Request {
    pub(crate) fn header_value(&self, name: &str) -> Option<&str> {
        for (existing, value) in &self.header {
            if existing.eq_ignore_ascii_case(name) {
                return Some(value);
            }
        }
        None
    }

    fn persistent(&self) -> bool {
        for (name, value) in &self.header {
            if !name.eq_ignore_ascii_case("Connection") {
                continue;
            }
            if value.eq_ignore_ascii_case("close") {
                return false;
            }
            if value.eq_ignore_ascii_case("keep-alive") {
                return true;
            }
        }
        self.http_version.as_str() >= "1.1"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Response {
    bytes: Vec<u8>,
    close_after: bool,
}

impl Response {
    pub(crate) fn empty() -> Self {
        Self {
            bytes: Vec::new(),
            close_after: false,
        }
    }

    pub(crate) fn ok(
        headers: &[(&str, &str)],
        content: &[u8],
        close_connection_after_response: bool,
    ) -> Self {
        let mut bytes: Vec<u8> = Vec::with_capacity(content.len() + 128);
        bytes.extend_from_slice(STATUS_LINE_OK);
        write_header(
            &mut bytes,
            headers,
            content.len(),
            close_connection_after_response,
        );
        bytes.extend_from_slice(content);
        Self {
            bytes,
            close_after: close_connection_after_response,
        }
    }

    pub(crate) fn then_close(mut self) -> Self {
        self.close_after = true;
        self
    }

    pub(crate) fn then_append(mut self, raw: &[u8]) -> Self {
        self.bytes.extend_from_slice(raw);
        self
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn closes_after_response(&self) -> bool {
        self.close_after
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    Respond(Response),
    Drop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AbortReason {
    MalformedRequest,
    InvalidContentLength,
    IncompleteContent,
    HandlerDropped,
    WriteFailed,
    ContentTimeout,
}

impl AbortReason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::MalformedRequest => "malformed-request",
            Self::InvalidContentLength => "invalid-content-length",
            Self::IncompleteContent => "incomplete-content",
            Self::HandlerDropped => "handler-dropped",
            Self::WriteFailed => "write-failed",
            Self::ContentTimeout => "content-timeout",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndReason {
    ResponseClosed,
    PeerClosed { buffered: usize },
    HeadTimeout { buffered: usize },
    Aborted(AbortReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ConnectionEnd {
    pub(crate) requests_served: u32,
    pub(crate) reason: EndReason,
}

fn write_header(
    bytes: &mut Vec<u8>,
    headers: &[(&str, &str)],
    size: usize,
    close_connection_after_response: bool,
) {
    let mut content_length_written: bool = false;
    let mut chunked_transfer_encoding: bool = false;
    let mut event_stream: bool = false;
    for (name, value) in headers {
        if !content_length_written && name.eq_ignore_ascii_case("content-length") {
            content_length_written = true;
        } else if !chunked_transfer_encoding
            && name.eq_ignore_ascii_case("transfer-encoding")
            && value.eq_ignore_ascii_case("chunked")
        {
            chunked_transfer_encoding = true;
        } else if !event_stream
            && name.eq_ignore_ascii_case("content-type")
            && value.eq_ignore_ascii_case("text/event-stream")
        {
            event_stream = true;
        }
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(b": ");
        bytes.extend_from_slice(value.as_bytes());
        bytes.extend_from_slice(b"\r\n");
    }
    if !content_length_written
        && !chunked_transfer_encoding
        && !event_stream
        && !close_connection_after_response
    {
        bytes.extend_from_slice(format!("Content-Length: {size}\r\n\r\n").as_bytes());
    } else {
        bytes.extend_from_slice(b"\r\n");
    }
}

struct LineReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> LineReader<'a> {
    fn next_line(&mut self) -> Option<&'a [u8]> {
        if self.position >= self.data.len() {
            return None;
        }
        let rest: &'a [u8] = &self.data[self.position..];
        match rest.iter().position(|&byte| byte == b'\n') {
            Some(offset) => {
                self.position += offset + 1;
                Some(&rest[..offset])
            }
            None => {
                self.position = self.data.len();
                Some(rest)
            }
        }
    }
}

struct RequestLine {
    method: String,
    path: String,
    query_string: String,
    http_version: String,
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn parse_request_line(line: &[u8]) -> Option<RequestLine> {
    let method_end: usize = line.iter().position(|&byte| byte == b' ')?;
    let mut query_start: Option<usize> = None;
    let mut target_end: Option<usize> = None;
    for index in method_end + 1..line.len() {
        if line[index] == b'?' && index + 1 < line.len() && query_start.is_none() {
            query_start = Some(index + 1);
        } else if line[index] == b' ' {
            target_end = Some(index);
            break;
        }
    }
    let target_end: usize = target_end?;
    let (path, query_string): (&[u8], &[u8]) = match query_start {
        Some(start) => (&line[method_end + 1..start - 1], &line[start..target_end]),
        None => (&line[method_end + 1..target_end], &[]),
    };
    let protocol_start: usize = target_end + 1;
    let protocol_end: usize = protocol_start
        + line
            .get(protocol_start..)?
            .iter()
            .position(|&byte| byte == b'/')?;
    if &line[protocol_start..protocol_end] != b"HTTP" {
        return None;
    }
    let version_start: usize = protocol_end + 1;
    let version_end: usize = line.len().saturating_sub(1).max(version_start);
    Some(RequestLine {
        method: lossy(&line[..method_end]),
        path: lossy(path),
        query_string: lossy(query_string),
        http_version: lossy(&line[version_start..version_end]),
    })
}

fn parse_header_fields(reader: &mut LineReader<'_>) -> Vec<(String, String)> {
    let mut fields: Vec<(String, String)> = Vec::new();
    while let Some(line) = reader.next_line() {
        let Some(name_end) = line.iter().position(|&byte| byte == b':') else {
            break;
        };
        let mut value_start: usize = name_end + 1;
        while value_start + 1 < line.len() && line[value_start] == b' ' {
            value_start += 1;
        }
        if value_start < line.len() {
            let trailing: usize = usize::from(line.last() == Some(&b'\r'));
            fields.push((
                lossy(&line[..name_end]),
                lossy(&line[value_start..line.len() - trailing]),
            ));
        }
    }
    fields
}

pub(crate) struct ParsedHead {
    pub(crate) request: Request,
    pub(crate) consumed: usize,
}

pub(crate) fn parse_head(stream: &[u8]) -> Option<ParsedHead> {
    let mut reader: LineReader<'_> = LineReader {
        data: stream,
        position: 0,
    };
    let line: &[u8] = reader.next_line()?;
    let request_line: RequestLine = parse_request_line(line)?;
    let header: Vec<(String, String)> = parse_header_fields(&mut reader);
    Some(ParsedHead {
        request: Request {
            method: request_line.method,
            path: request_line.path,
            query_string: request_line.query_string,
            http_version: request_line.http_version,
            header,
            content: Vec::new(),
        },
        consumed: reader.position,
    })
}

pub(crate) fn parse_unsigned(text: &[u8], radix: u32, max: u64) -> Option<u64> {
    let mut index: usize = 0;
    while index < text.len() && is_c_space(text[index]) {
        index += 1;
    }
    let mut negative: bool = false;
    if index < text.len() && (text[index] == b'+' || text[index] == b'-') {
        negative = text[index] == b'-';
        index += 1;
    }
    let digit_of = |byte: u8| char::from(byte).to_digit(radix);
    if radix == 16
        && text.get(index) == Some(&b'0')
        && matches!(text.get(index + 1), Some(b'x' | b'X'))
        && text
            .get(index + 2)
            .is_some_and(|&byte| digit_of(byte).is_some())
    {
        index += 2;
    }
    let mut value: u64 = 0;
    let mut digits: usize = 0;
    while let Some(digit) = text.get(index).and_then(|&byte| digit_of(byte)) {
        value = value.checked_mul(u64::from(radix))?;
        value = value.checked_add(u64::from(digit))?;
        if value > max {
            return None;
        }
        digits += 1;
        index += 1;
    }
    if digits == 0 {
        return None;
    }
    if negative {
        Some(max.wrapping_add(1).wrapping_sub(value) & max)
    } else {
        Some(value)
    }
}

async fn read_more<I>(io: &mut I, buffer: &mut Vec<u8>, limit: usize) -> bool
where
    I: AsyncRead + Unpin,
{
    let mut block: [u8; READ_BLOCK] = [0; READ_BLOCK];
    let wanted: usize = limit.min(READ_BLOCK);
    if wanted == 0 {
        return false;
    }
    match io.read(&mut block[..wanted]).await {
        Ok(0) | Err(_) => false,
        Ok(count) => {
            buffer.extend_from_slice(&block[..count]);
            true
        }
    }
}

async fn read_exact_into<I>(io: &mut I, target: &mut Vec<u8>, mut missing: u64) -> bool
where
    I: AsyncRead + Unpin,
{
    while missing > 0 {
        let wanted: usize =
            usize::try_from(missing).map_or(READ_BLOCK, |value| value.min(READ_BLOCK));
        let before: usize = target.len();
        if !read_more(io, target, wanted).await {
            return false;
        }
        missing -= (target.len() - before) as u64;
    }
    true
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

async fn read_head<I>(io: &mut I, buffer: &mut Vec<u8>) -> Option<usize>
where
    I: AsyncRead + Unpin,
{
    let mut search_from: usize = 0;
    loop {
        if let Some(position) = find_subslice(&buffer[search_from..], HEAD_DELIMITER) {
            return Some(search_from + position + HEAD_DELIMITER.len());
        }
        search_from = buffer.len().saturating_sub(HEAD_DELIMITER.len() - 1);
        if !read_more(io, buffer, READ_BLOCK).await {
            return None;
        }
    }
}

async fn discard_trailer<I>(io: &mut I, chunk_buffer: &mut Vec<u8>) -> bool
where
    I: AsyncRead + Unpin,
{
    let buffered: usize = chunk_buffer.len().min(CHUNK_LINE_DELIMITER.len());
    chunk_buffer.drain(..buffered);
    let mut scratch: Vec<u8> = Vec::new();
    read_exact_into(
        io,
        &mut scratch,
        (CHUNK_LINE_DELIMITER.len() - buffered) as u64,
    )
    .await
}

async fn read_chunked<I>(io: &mut I, buffer: &mut Vec<u8>, content: &mut Vec<u8>) -> bool
where
    I: AsyncRead + Unpin,
{
    let mut chunk_buffer: Vec<u8> = std::mem::take(buffer);
    let capacity: usize = MIN_CHUNK_LINE_BUFFER.max(chunk_buffer.len());
    loop {
        let line_end: usize = loop {
            if let Some(position) = find_subslice(&chunk_buffer, CHUNK_LINE_DELIMITER) {
                break position;
            }
            let room: usize = capacity.saturating_sub(chunk_buffer.len());
            if !read_more(io, &mut chunk_buffer, room).await {
                return false;
            }
        };
        let Some(chunk_size) = parse_unsigned(&chunk_buffer[..=line_end], 16, u64::from(u32::MAX))
        else {
            return false;
        };
        chunk_buffer.drain(..line_end + CHUNK_LINE_DELIMITER.len());
        if chunk_size == 0 {
            *buffer = chunk_buffer;
            return true;
        }
        let from_buffer: usize = usize::try_from(chunk_size)
            .map_or(chunk_buffer.len(), |size| size.min(chunk_buffer.len()));
        content.extend(chunk_buffer.drain(..from_buffer));
        if !read_exact_into(io, content, chunk_size - from_buffer as u64).await {
            return false;
        }
        if !discard_trailer(io, &mut chunk_buffer).await {
            return false;
        }
    }
}

enum Step {
    Next,
    CloseAfterResponse,
    Drop(AbortReason),
}

async fn exchange<I, H, F>(io: &mut I, buffer: &mut Vec<u8>, head_end: usize, handler: &H) -> Step
where
    I: AsyncRead + AsyncWrite + Unpin,
    H: Fn(Request) -> F,
    F: Future<Output = Outcome>,
{
    let additional: usize = buffer.len() - head_end;
    let Some(parsed) = parse_head(buffer) else {
        return Step::Drop(AbortReason::MalformedRequest);
    };
    let mut request: Request = parsed.request;
    buffer.drain(..parsed.consumed);
    if let Some(text) = request.header_value("Content-Length") {
        let Some(content_length) = parse_unsigned(text.as_bytes(), 10, u64::MAX) else {
            return Step::Drop(AbortReason::InvalidContentLength);
        };
        let take: usize =
            usize::try_from(content_length).map_or(additional, |length| length.min(additional));
        request.content.extend(buffer.drain(..take));
        if content_length > additional as u64
            && !read_exact_into(io, &mut request.content, content_length - additional as u64).await
        {
            return Step::Drop(AbortReason::IncompleteContent);
        }
    } else if request.header_value("Transfer-Encoding") == Some("chunked")
        && !read_chunked(io, buffer, &mut request.content).await
    {
        return Step::Drop(AbortReason::IncompleteContent);
    }
    let persistent: bool = request.persistent();
    let response: Response = match handler(request).await {
        Outcome::Respond(response) => response,
        Outcome::Drop => return Step::Drop(AbortReason::HandlerDropped),
    };
    if !response.bytes().is_empty()
        && (io.write_all(response.bytes()).await.is_err() || io.flush().await.is_err())
    {
        return Step::Drop(AbortReason::WriteFailed);
    }
    if response.closes_after_response() || !persistent {
        Step::CloseAfterResponse
    } else {
        Step::Next
    }
}

pub(crate) async fn serve<I, H, F>(mut io: I, limits: Limits, handler: H) -> ConnectionEnd
where
    I: AsyncRead + AsyncWrite + Unpin,
    H: Fn(Request) -> F,
    F: Future<Output = Outcome>,
{
    let mut buffer: Vec<u8> = Vec::new();
    let mut requests_served: u32 = 0;
    loop {
        let head_end: usize =
            match timeout(limits.request_timeout, read_head(&mut io, &mut buffer)).await {
                Ok(Some(head_end)) => head_end,
                Ok(None) => {
                    return ConnectionEnd {
                        requests_served,
                        reason: EndReason::PeerClosed {
                            buffered: buffer.len(),
                        },
                    };
                }
                Err(_) => {
                    return ConnectionEnd {
                        requests_served,
                        reason: EndReason::HeadTimeout {
                            buffered: buffer.len(),
                        },
                    };
                }
            };
        let deadline: Instant = Instant::now() + limits.content_timeout;
        let step: Step =
            match timeout_at(deadline, exchange(&mut io, &mut buffer, head_end, &handler)).await {
                Ok(step) => step,
                Err(_) => Step::Drop(AbortReason::ContentTimeout),
            };
        match step {
            Step::Next => requests_served += 1,
            Step::CloseAfterResponse => {
                let _ = io.shutdown().await;
                return ConnectionEnd {
                    requests_served: requests_served + 1,
                    reason: EndReason::ResponseClosed,
                };
            }
            Step::Drop(reason) => {
                return ConnectionEnd {
                    requests_served,
                    reason: EndReason::Aborted(reason),
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};

    use super::*;

    const TEST_LIMITS: Limits = Limits {
        request_timeout: Duration::from_millis(200),
        content_timeout: Duration::from_secs(5),
    };

    fn parse(text: &str) -> Option<Request> {
        parse_head(text.as_bytes()).map(|parsed| parsed.request)
    }

    async fn run<H, F>(input: &[u8], handler: H) -> Vec<u8>
    where
        H: Fn(Request) -> F + Send + Sync + 'static,
        F: Future<Output = Outcome> + Send + 'static,
    {
        let (mut client, server): (DuplexStream, DuplexStream) = duplex(1 << 16);
        let task = tokio::spawn(serve(server, TEST_LIMITS, handler));
        client.write_all(input).await.expect("write request");
        let mut received: Vec<u8> = Vec::new();
        client
            .read_to_end(&mut received)
            .await
            .expect("read response");
        task.await.expect("server task");
        received
    }

    fn echo(request: Request) -> std::future::Ready<Outcome> {
        let body: String = format!(
            "{} {} [{}] {} {:?}",
            request.method,
            request.path,
            request.query_string,
            request.http_version,
            String::from_utf8_lossy(&request.content)
        );
        std::future::ready(Outcome::Respond(
            Response::ok(&[], body.as_bytes(), false).then_close(),
        ))
    }

    #[test]
    fn utility_hpp_request_line_splits_path_query_and_version() {
        let request: Request =
            parse("GET /pair?a=1&b=2 HTTP/1.1\r\nHost: x\r\n\r\n").expect("parse");
        assert_eq!(request.method, "GET");
        assert_eq!(request.path, "/pair");
        assert_eq!(request.query_string, "a=1&b=2");
        assert_eq!(request.http_version, "1.1");
        assert_eq!(request.header_value("host"), Some("x"));
    }

    #[test]
    fn utility_hpp_a_trailing_question_mark_is_part_of_the_path_end_and_not_a_query() {
        let request: Request = parse("GET /a? HTTP/1.1\r\n\r\n").expect("parse");
        assert_eq!(request.path, "/a");
        assert_eq!(request.query_string, "");
        let request: Request = parse("GET /a?? HTTP/1.1\r\n\r\n").expect("parse");
        assert_eq!(request.path, "/a");
        assert_eq!(request.query_string, "?");
    }

    #[test]
    fn utility_hpp_request_line_without_http_protocol_or_target_is_refused() {
        assert!(parse("GET /a FTP/1.1\r\n\r\n").is_none());
        assert!(parse("GET /a\r\n\r\n").is_none());
        assert!(parse("GET\r\n\r\n").is_none());
        assert!(parse("GET /a HTTP\r\n\r\n").is_none());
        assert!(parse("\r\n\r\n").is_none());
    }

    #[test]
    fn utility_hpp_version_drops_the_last_character_of_the_line() {
        assert_eq!(
            parse("GET / HTTP/1.1\r\n\r\n").expect("parse").http_version,
            "1.1"
        );
        assert_eq!(
            parse("GET / HTTP/1.1\n\n").expect("parse").http_version,
            "1."
        );
        assert_eq!(
            parse("GET / HTTP/\r\n\r\n").expect("parse").http_version,
            ""
        );
    }

    #[test]
    fn utility_hpp_header_values_skip_leading_spaces_but_keep_the_last_one() {
        let request: Request =
            parse("GET / HTTP/1.1\r\nA:   x y \r\nB: \r\nC:\r\nD:x\r\n\r\n").expect("parse");
        assert_eq!(request.header_value("a"), Some("x y "));
        assert_eq!(request.header_value("b"), Some(""));
        assert_eq!(request.header_value("c"), Some(""));
        assert_eq!(request.header_value("d"), Some("x"));
    }

    #[test]
    fn utility_hpp_header_parsing_stops_at_the_first_line_without_a_colon() {
        let request: Request =
            parse("GET / HTTP/1.1\r\nA: 1\r\nbroken\r\nB: 2\r\n\r\n").expect("parse");
        assert_eq!(request.header_value("a"), Some("1"));
        assert_eq!(request.header_value("b"), None);
    }

    #[test]
    fn utility_hpp_connection_header_decides_persistence_before_the_version() {
        let persistent = |text: &str| parse(text).expect("parse").persistent();
        assert!(persistent("GET / HTTP/1.1\r\n\r\n"));
        assert!(!persistent("GET / HTTP/1.0\r\n\r\n"));
        assert!(!persistent("GET / HTTP/1.1\r\nConnection: close\r\n\r\n"));
        assert!(persistent(
            "GET / HTTP/1.0\r\nConnection: Keep-Alive\r\n\r\n"
        ));
        assert!(persistent("GET / HTTP/1.1\r\nConnection: upgrade\r\n\r\n"));
        assert!(!persistent("GET / HTTP/1.0\r\nConnection: upgrade\r\n\r\n"));
    }

    #[test]
    fn utility_hpp_stoull_and_stoul_semantics() {
        assert_eq!(parse_unsigned(b"12", 10, u64::MAX), Some(12));
        assert_eq!(parse_unsigned(b" \t12abc", 10, u64::MAX), Some(12));
        assert_eq!(parse_unsigned(b"+7", 10, u64::MAX), Some(7));
        assert_eq!(parse_unsigned(b"-1", 10, u64::MAX), Some(u64::MAX));
        assert_eq!(parse_unsigned(b"abc", 10, u64::MAX), None);
        assert_eq!(parse_unsigned(b"", 10, u64::MAX), None);
        assert_eq!(parse_unsigned(b"18446744073709551616", 10, u64::MAX), None);
        assert_eq!(parse_unsigned(b"1A\r", 16, u64::from(u32::MAX)), Some(26));
        assert_eq!(parse_unsigned(b"0x1f", 16, u64::from(u32::MAX)), Some(31));
        assert_eq!(parse_unsigned(b"0xg", 16, u64::from(u32::MAX)), Some(0));
        assert_eq!(parse_unsigned(b"100000000", 16, u64::from(u32::MAX)), None);
        assert_eq!(
            parse_unsigned(b"-1", 16, u64::from(u32::MAX)),
            Some(u64::from(u32::MAX))
        );
    }

    #[test]
    fn server_http_hpp_response_has_status_line_content_length_and_content() {
        let response: Response = Response::ok(&[], b"abc", false);
        assert_eq!(
            response.bytes(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabc"
        );
        assert!(!response.closes_after_response());
    }

    #[test]
    fn server_http_hpp_response_lists_given_headers_before_content_length() {
        let response: Response = Response::ok(&[("Content-Type", "image/png")], b"", false);
        assert_eq!(
            response.bytes(),
            b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 0\r\n\r\n"
        );
    }

    #[test]
    fn server_http_hpp_close_flag_set_before_the_write_omits_content_length() {
        let response: Response = Response::ok(&[], b"abc", true);
        assert_eq!(response.bytes(), b"HTTP/1.1 200 OK\r\n\r\nabc");
        assert!(response.closes_after_response());
    }

    #[test]
    fn server_http_hpp_given_content_length_chunked_and_event_stream_suppress_the_default() {
        let given: Response = Response::ok(&[("content-length", "9")], b"abc", false);
        assert_eq!(
            given.bytes(),
            b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\nabc"
        );
        let chunked: Response = Response::ok(&[("Transfer-Encoding", "Chunked")], b"", false);
        assert_eq!(
            chunked.bytes(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: Chunked\r\n\r\n"
        );
        let stream: Response = Response::ok(&[("Content-Type", "text/event-stream")], b"", false);
        assert_eq!(
            stream.bytes(),
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n"
        );
    }

    #[tokio::test]
    async fn server_http_hpp_serves_a_request_and_closes_after_the_flagged_response() {
        let received: Vec<u8> = run(b"GET /x?y=1 HTTP/1.1\r\nHost: t\r\n\r\n", echo).await;
        let text: String = String::from_utf8_lossy(&received).into_owned();
        assert!(
            text.starts_with("HTTP/1.1 200 OK\r\nContent-Length: "),
            "{text}"
        );
        assert!(text.ends_with("GET /x [y=1] 1.1 \"\""), "{text}");
    }

    #[tokio::test]
    async fn server_http_hpp_content_length_body_is_read_before_the_handler_runs() {
        let received: Vec<u8> =
            run(b"GET /x HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello", echo).await;
        assert!(String::from_utf8_lossy(&received).ends_with("1.1 \"hello\""));
    }

    #[tokio::test]
    async fn server_http_hpp_chunked_body_is_assembled_from_its_chunks() {
        let received: Vec<u8> = run(
            b"GET /x HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n",
            echo,
        )
        .await;
        assert!(String::from_utf8_lossy(&received).ends_with("1.1 \"abcde\""));
    }

    #[tokio::test]
    async fn server_http_hpp_a_bad_content_length_closes_without_a_response() {
        let received: Vec<u8> = run(b"GET /x HTTP/1.1\r\nContent-Length: nope\r\n\r\n", echo).await;
        assert!(received.is_empty());
    }

    #[tokio::test]
    async fn server_http_hpp_a_malformed_request_line_closes_without_a_response() {
        let received: Vec<u8> = run(b"GARBAGE\r\n\r\n", echo).await;
        assert!(received.is_empty());
    }

    #[tokio::test]
    async fn server_http_hpp_an_unmatched_request_closes_without_a_response() {
        let received: Vec<u8> = run(b"POST /x HTTP/1.1\r\n\r\n", |_| {
            std::future::ready(Outcome::Drop)
        })
        .await;
        assert!(received.is_empty());
    }

    #[tokio::test]
    async fn server_http_hpp_http_1_1_connections_stay_open_for_the_next_request() {
        let count: Arc<AtomicUsize> = Arc::new(AtomicUsize::new(0));
        let seen: Arc<AtomicUsize> = Arc::clone(&count);
        let handler = move |_request: Request| {
            seen.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Outcome::Respond(Response::ok(&[], b"k", false)))
        };
        let (mut client, server): (DuplexStream, DuplexStream) = duplex(1 << 16);
        let task = tokio::spawn(serve(server, TEST_LIMITS, handler));
        client
            .write_all(b"GET /a HTTP/1.1\r\n\r\nGET /b HTTP/1.1\r\nConnection: close\r\n\r\n")
            .await
            .expect("write");
        let mut received: Vec<u8> = Vec::new();
        client.read_to_end(&mut received).await.expect("read");
        task.await.expect("task");
        assert_eq!(count.load(Ordering::SeqCst), 2);
        assert_eq!(
            received,
            b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nkHTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nk"
        );
    }

    #[tokio::test]
    async fn server_http_hpp_http_1_0_connections_close_after_the_response() {
        let received: Vec<u8> = run(b"GET /a HTTP/1.0\r\n\r\n", |_| {
            std::future::ready(Outcome::Respond(Response::ok(&[], b"k", false)))
        })
        .await;
        assert_eq!(received, b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nk");
    }

    #[tokio::test]
    async fn server_http_hpp_an_empty_response_writes_nothing_and_keeps_an_http_1_1_connection() {
        let (mut client, server): (DuplexStream, DuplexStream) = duplex(1 << 16);
        let task = tokio::spawn(serve(server, TEST_LIMITS, |_request: Request| {
            std::future::ready(Outcome::Respond(Response::empty()))
        }));
        client
            .write_all(b"GET /a HTTP/1.1\r\n\r\n")
            .await
            .expect("write");
        let mut probe: [u8; 1] = [0; 1];
        let waited = timeout(Duration::from_millis(100), client.read(&mut probe)).await;
        assert!(waited.is_err());
        let mut received: Vec<u8> = Vec::new();
        client.read_to_end(&mut received).await.expect("read");
        assert!(received.is_empty());
        task.await.expect("task");
    }

    #[tokio::test]
    async fn server_http_hpp_an_idle_connection_is_closed_after_the_request_timeout() {
        let (mut client, server): (DuplexStream, DuplexStream) = duplex(1 << 16);
        let task = tokio::spawn(serve(server, TEST_LIMITS, echo));
        client
            .write_all(b"GET /a HTTP/1.1\r\n")
            .await
            .expect("write");
        let mut received: Vec<u8> = Vec::new();
        client.read_to_end(&mut received).await.expect("read");
        assert!(received.is_empty());
        task.await.expect("task");
    }

    async fn end_after_sending<H, F>(input: &[u8], limits: Limits, handler: H) -> ConnectionEnd
    where
        H: Fn(Request) -> F + Send + Sync + 'static,
        F: Future<Output = Outcome> + Send + 'static,
    {
        let (mut client, server): (DuplexStream, DuplexStream) = duplex(1 << 16);
        let task = tokio::spawn(serve(server, limits, handler));
        client.write_all(input).await.expect("write request");
        client.shutdown().await.expect("shutdown write half");
        let end: ConnectionEnd = task.await.expect("server task");
        drop(client);
        end
    }

    async fn end_after_peer_vanished<H, F>(
        input: &[u8],
        limits: Limits,
        handler: H,
    ) -> ConnectionEnd
    where
        H: Fn(Request) -> F + Send + Sync + 'static,
        F: Future<Output = Outcome> + Send + 'static,
    {
        let (mut client, server): (DuplexStream, DuplexStream) = duplex(1 << 16);
        let task = tokio::spawn(serve(server, limits, handler));
        client.write_all(input).await.expect("write request");
        drop(client);
        task.await.expect("server task")
    }

    fn respond_k(_request: Request) -> std::future::Ready<Outcome> {
        std::future::ready(Outcome::Respond(Response::ok(&[], b"k", false)))
    }

    #[tokio::test]
    async fn connection_end_reports_a_peer_that_closes_without_sending_anything() {
        let end: ConnectionEnd = end_after_sending(b"", TEST_LIMITS, echo).await;
        assert_eq!(
            end,
            ConnectionEnd {
                requests_served: 0,
                reason: EndReason::PeerClosed { buffered: 0 },
            }
        );
    }

    #[tokio::test]
    async fn connection_end_reports_the_bytes_of_a_head_cut_short_by_the_peer() {
        let input: &[u8] = b"GET /a HTTP/1.1\r\n";
        let end: ConnectionEnd = end_after_sending(input, TEST_LIMITS, echo).await;
        assert_eq!(
            end.reason,
            EndReason::PeerClosed {
                buffered: input.len()
            }
        );
        assert_eq!(end.requests_served, 0);
    }

    #[tokio::test]
    async fn connection_end_reports_the_head_timeout_with_the_bytes_read_so_far() {
        let input: &[u8] = b"GET /a HT";
        let (mut client, server): (DuplexStream, DuplexStream) = duplex(1 << 16);
        let task = tokio::spawn(serve(server, TEST_LIMITS, echo));
        client.write_all(input).await.expect("write");
        let end: ConnectionEnd = task.await.expect("task");
        assert_eq!(
            end.reason,
            EndReason::HeadTimeout {
                buffered: input.len()
            }
        );
        drop(client);
    }

    #[tokio::test]
    async fn connection_end_counts_the_responses_of_a_kept_alive_connection() {
        let end: ConnectionEnd = end_after_sending(
            b"GET /a HTTP/1.1\r\n\r\nGET /b HTTP/1.1\r\n\r\n",
            TEST_LIMITS,
            respond_k,
        )
        .await;
        assert_eq!(end.requests_served, 2);
        assert_eq!(end.reason, EndReason::PeerClosed { buffered: 0 });
    }

    #[tokio::test]
    async fn connection_end_reports_a_response_that_closes_the_connection() {
        let end: ConnectionEnd =
            end_after_sending(b"GET /a HTTP/1.0\r\n\r\n", TEST_LIMITS, respond_k).await;
        assert_eq!(
            end,
            ConnectionEnd {
                requests_served: 1,
                reason: EndReason::ResponseClosed,
            }
        );
    }

    #[tokio::test]
    async fn connection_end_names_why_a_request_was_dropped() {
        let malformed: ConnectionEnd =
            end_after_sending(b"GARBAGE\r\n\r\n", TEST_LIMITS, echo).await;
        assert_eq!(
            malformed.reason,
            EndReason::Aborted(AbortReason::MalformedRequest)
        );
        let bad_length: ConnectionEnd = end_after_sending(
            b"GET /x HTTP/1.1\r\nContent-Length: nope\r\n\r\n",
            TEST_LIMITS,
            echo,
        )
        .await;
        assert_eq!(
            bad_length.reason,
            EndReason::Aborted(AbortReason::InvalidContentLength)
        );
        let cut_body: ConnectionEnd = end_after_sending(
            b"GET /x HTTP/1.1\r\nContent-Length: 10\r\n\r\nabc",
            TEST_LIMITS,
            echo,
        )
        .await;
        assert_eq!(
            cut_body.reason,
            EndReason::Aborted(AbortReason::IncompleteContent)
        );
        let unmatched: ConnectionEnd =
            end_after_sending(b"POST /x HTTP/1.1\r\n\r\n", TEST_LIMITS, |_| {
                std::future::ready(Outcome::Drop)
            })
            .await;
        assert_eq!(
            unmatched.reason,
            EndReason::Aborted(AbortReason::HandlerDropped)
        );
    }

    #[tokio::test]
    async fn connection_end_reports_a_response_that_could_not_be_written() {
        let end: ConnectionEnd =
            end_after_peer_vanished(b"GET /a HTTP/1.1\r\n\r\n", TEST_LIMITS, respond_k).await;
        assert_eq!(end.reason, EndReason::Aborted(AbortReason::WriteFailed));
        assert_eq!(end.requests_served, 0);
    }

    #[tokio::test]
    async fn connection_end_reports_the_content_timeout() {
        let limits: Limits = Limits {
            request_timeout: Duration::from_secs(5),
            content_timeout: Duration::from_millis(150),
        };
        let (mut client, server): (DuplexStream, DuplexStream) = duplex(1 << 16);
        let task = tokio::spawn(serve(server, limits, echo));
        client
            .write_all(b"GET /a HTTP/1.1\r\nContent-Length: 10\r\n\r\nabc")
            .await
            .expect("write");
        let end: ConnectionEnd = task.await.expect("task");
        assert_eq!(end.reason, EndReason::Aborted(AbortReason::ContentTimeout));
        drop(client);
    }

    #[tokio::test]
    async fn server_http_hpp_the_content_timeout_covers_a_body_that_never_arrives() {
        let limits: Limits = Limits {
            request_timeout: Duration::from_secs(5),
            content_timeout: Duration::from_millis(150),
        };
        let (mut client, server): (DuplexStream, DuplexStream) = duplex(1 << 16);
        let task = tokio::spawn(serve(server, limits, echo));
        client
            .write_all(b"GET /a HTTP/1.1\r\nContent-Length: 10\r\n\r\nabc")
            .await
            .expect("write");
        let mut received: Vec<u8> = Vec::new();
        client.read_to_end(&mut received).await.expect("read");
        assert!(received.is_empty());
        task.await.expect("task");
    }
}
