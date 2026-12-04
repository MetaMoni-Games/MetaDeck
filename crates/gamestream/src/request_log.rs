use std::borrow::Cow;
use std::time::Duration;

use tracing::Level;

use crate::nvhttp::{ConnectionInfo, Reply};
use crate::query::QueryArgs;
use crate::sws::{AbortReason, ConnectionEnd, EndReason, Request};

const UNIQUE_ID_ARGUMENT: &str = "uniqueid";
const STATUS_CODE_ATTRIBUTE: &str = "status_code=\"";
const ROOT_TAG: &str = "<root";

fn printable(value: &str) -> Cow<'_, str> {
    if value.chars().all(|character| character.is_ascii_graphic()) {
        Cow::Borrowed(value)
    } else {
        Cow::Owned(format!("{value:?}"))
    }
}

fn xml_status_code(body: &str) -> Option<&str> {
    let root: &str = &body[body.find(ROOT_TAG)?..];
    let tag: &str = &root[..root.find('>')?];
    let value: &str = &tag[tag.find(STATUS_CODE_ATTRIBUTE)? + STATUS_CODE_ATTRIBUTE.len()..];
    Some(&value[..value.find('"')?])
}

fn response_status(reply: &Reply) -> String {
    match reply {
        Reply::Xml(body) | Reply::PairingXml(body) | Reply::NotFound(body) => {
            xml_status_code(body).unwrap_or("no-status-code").to_owned()
        }
        Reply::Png(_) => "200".to_owned(),
        Reply::Empty => "empty".to_owned(),
        Reply::NoMatch => "dropped".to_owned(),
    }
}

pub(crate) fn request_summary(
    connection: &ConnectionInfo,
    request: &Request,
    reply: &Reply,
    elapsed: Duration,
) -> String {
    let args: QueryArgs = QueryArgs::parse(&request.query_string);
    let names: Vec<&str> = args.names();
    let query: String = if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    };
    let unique_id: String = match args.find(UNIQUE_ID_ARGUMENT) {
        Some(value) => format!(" {UNIQUE_ID_ARGUMENT}={}", printable(value)),
        None => String::new(),
    };
    format!(
        "GameStream request transport={} peer={} method={} path={} query={}{} status={} elapsed_ms={}",
        connection.transport.as_str(),
        connection.remote,
        printable(&request.method),
        printable(&request.path),
        printable(&query),
        unique_id,
        response_status(reply),
        elapsed.as_millis()
    )
}

pub(crate) fn log_request(
    connection: &ConnectionInfo,
    request: &Request,
    reply: &Reply,
    elapsed: Duration,
) {
    if request.path == "/metaremote-clipboard" {
        tracing::debug!("{}", request_summary(connection, request, reply, elapsed));
        return;
    }
    tracing::info!("{}", request_summary(connection, request, reply, elapsed));
}

fn abort_level(reason: AbortReason) -> Level {
    match reason {
        AbortReason::HandlerDropped => Level::DEBUG,
        AbortReason::MalformedRequest
        | AbortReason::InvalidContentLength
        | AbortReason::IncompleteContent
        | AbortReason::WriteFailed
        | AbortReason::ContentTimeout => Level::WARN,
    }
}

fn unfinished_head_level(buffered: usize, end: &ConnectionEnd) -> Level {
    if buffered > 0 || end.requests_served == 0 {
        Level::WARN
    } else {
        Level::DEBUG
    }
}

pub(crate) fn connection_end_summary(
    connection: &ConnectionInfo,
    end: &ConnectionEnd,
) -> Option<(Level, String)> {
    let (level, event, reason, detail): (Level, &str, &str, String) = match end.reason {
        EndReason::ResponseClosed => return None,
        EndReason::PeerClosed { buffered } => (
            unfinished_head_level(buffered, end),
            "closed before a full request was read",
            "peer-closed",
            format!(" buffered_bytes={buffered}"),
        ),
        EndReason::HeadTimeout { buffered } => (
            unfinished_head_level(buffered, end),
            "closed before a full request was read",
            "head-timeout",
            format!(" buffered_bytes={buffered}"),
        ),
        EndReason::Aborted(reason) => (
            abort_level(reason),
            "aborted",
            reason.as_str(),
            String::new(),
        ),
    };
    let line: String = format!(
        "GameStream connection {event} transport={} peer={} reason={reason}{detail} requests_served={}",
        connection.transport.as_str(),
        connection.remote,
        end.requests_served
    );
    Some((level, line))
}

pub(crate) fn log_connection_end(connection: &ConnectionInfo, end: &ConnectionEnd) {
    let Some((level, line)) = connection_end_summary(connection, end) else {
        return;
    };
    if level == Level::WARN {
        tracing::warn!("{line}");
    } else {
        tracing::debug!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;
    use crate::nvhttp::{self, Transport};
    use crate::xml::XmlDocument;

    fn connection(transport: Transport) -> ConnectionInfo {
        ConnectionInfo {
            transport,
            remote: "192.0.2.50:51234".parse().expect("socket address"),
            local: "192.0.2.10:47989"
                .parse::<SocketAddr>()
                .expect("socket address"),
            client: None,
        }
    }

    fn request(path: &str, query: &str) -> Request {
        Request {
            method: "GET".to_owned(),
            path: path.to_owned(),
            query_string: query.to_owned(),
            http_version: "1.1".to_owned(),
            ..Request::default()
        }
    }

    fn summary(transport: Transport, path: &str, query: &str, reply: &Reply) -> String {
        request_summary(
            &connection(transport),
            &request(path, query),
            reply,
            Duration::from_millis(6),
        )
    }

    #[test]
    fn serverinfo_line_lists_the_query_names_and_the_unique_id() {
        let reply: Reply = Reply::Xml(XmlDocument::status(200).render());
        assert_eq!(
            summary(
                Transport::Http,
                "/serverinfo",
                "uniqueid=0123456789ABCDEF&uuid=7c1f",
                &reply
            ),
            "GameStream request transport=http peer=192.0.2.50:51234 method=GET path=/serverinfo \
             query=uniqueid,uuid uniqueid=0123456789ABCDEF status=200 elapsed_ms=6"
        );
    }

    #[test]
    fn launch_line_never_contains_secret_query_values() {
        let reply: Reply = Reply::Xml(XmlDocument::status(200).render());
        let line: String = summary(
            Transport::Https,
            "/launch",
            "uniqueid=0123456789ABCDEF&appid=1&rikey=00112233445566778899aabbccddeeff&rikeyid=77&\
             localAudioPlayMode=0&mode=3840x2160x60",
            &reply,
        );
        assert_eq!(
            line,
            "GameStream request transport=https peer=192.0.2.50:51234 method=GET path=/launch \
             query=uniqueid,appid,rikey,rikeyid,localAudioPlayMode,mode uniqueid=0123456789ABCDEF \
             status=200 elapsed_ms=6"
        );
        assert!(!line.contains("00112233"));
        assert!(!line.contains("3840x2160"));
    }

    #[test]
    fn pair_line_never_contains_the_certificate_or_the_salt() {
        let reply: Reply = Reply::PairingXml(XmlDocument::status(200).render());
        let line: String = summary(
            Transport::Http,
            "/pair",
            "uniqueid=0123456789ABCDEF&devicename=roth&updateState=1&phrase=getservercert&\
             salt=AABBCCDDEEFF00112233445566778899&clientcert=2d2d2d2d2d424547494e",
            &reply,
        );
        assert!(line.contains("query=uniqueid,devicename,updateState,phrase,salt,clientcert "));
        assert!(!line.contains("AABBCCDD"));
        assert!(!line.contains("2d2d2d2d"));
        assert!(!line.contains("roth"));
        assert!(!line.contains("getservercert"));
    }

    #[test]
    fn a_request_without_a_query_prints_a_dash_and_no_unique_id() {
        let reply: Reply = Reply::Xml(XmlDocument::status(200).render());
        assert_eq!(
            summary(Transport::Https, "/applist", "", &reply),
            "GameStream request transport=https peer=192.0.2.50:51234 method=GET path=/applist \
             query=- status=200 elapsed_ms=6"
        );
    }

    #[test]
    fn unprintable_values_are_escaped_so_a_client_cannot_forge_log_lines() {
        let reply: Reply = Reply::Xml(XmlDocument::status(200).render());
        let line: String = summary(Transport::Http, "/a\rb", "uniqueid=x%0Ay&na me=1", &reply);
        assert!(!line.contains('\r'));
        assert!(!line.contains('\n'));
        assert!(line.contains("path=\"/a\\rb\""));
        assert!(line.contains("uniqueid=\"x\\ny\""));
    }

    #[test]
    fn status_is_the_xml_status_code_of_the_reply() {
        assert_eq!(
            response_status(&Reply::Xml(XmlDocument::status(503).render())),
            "503"
        );
        assert_eq!(
            response_status(&Reply::Xml(nvhttp::unauthorized_reply())),
            "401"
        );
        assert_eq!(
            response_status(&Reply::NotFound(XmlDocument::status(404).render())),
            "404"
        );
        let mut launch = XmlDocument::new();
        launch.put("gamesession", 0);
        launch.attribute("status_code", 400);
        launch.attribute("status_message", "status_code=\"500\"");
        assert_eq!(response_status(&Reply::Xml(launch.render())), "400");
    }

    #[test]
    fn status_names_replies_that_carry_no_status_code() {
        assert_eq!(
            response_status(&Reply::Xml(XmlDocument::new().render())),
            "no-status-code"
        );
        let mut without_code = XmlDocument::new();
        without_code.put("paired", 1);
        assert_eq!(
            response_status(&Reply::Xml(without_code.render())),
            "no-status-code"
        );
        assert_eq!(response_status(&Reply::Png(vec![1, 2, 3])), "200");
        assert_eq!(response_status(&Reply::Empty), "empty");
        assert_eq!(response_status(&Reply::NoMatch), "dropped");
    }

    fn end(requests_served: u32, reason: EndReason) -> ConnectionEnd {
        ConnectionEnd {
            requests_served,
            reason,
        }
    }

    #[test]
    fn a_connection_that_sent_nothing_is_a_warning() {
        let (level, line): (Level, String) = connection_end_summary(
            &connection(Transport::Https),
            &end(0, EndReason::PeerClosed { buffered: 0 }),
        )
        .expect("logged");
        assert_eq!(level, Level::WARN);
        assert_eq!(
            line,
            "GameStream connection closed before a full request was read transport=https \
             peer=192.0.2.50:51234 reason=peer-closed buffered_bytes=0 requests_served=0"
        );
    }

    #[test]
    fn a_head_timeout_after_served_requests_is_only_debug_unless_bytes_were_pending() {
        let idle = connection_end_summary(
            &connection(Transport::Http),
            &end(3, EndReason::HeadTimeout { buffered: 0 }),
        )
        .expect("logged");
        assert_eq!(idle.0, Level::DEBUG);
        let partial = connection_end_summary(
            &connection(Transport::Http),
            &end(3, EndReason::HeadTimeout { buffered: 9 }),
        )
        .expect("logged");
        assert_eq!(partial.0, Level::WARN);
        assert!(
            partial
                .1
                .contains("reason=head-timeout buffered_bytes=9 requests_served=3")
        );
    }

    #[test]
    fn aborted_connections_name_the_reason_and_a_closing_response_is_silent() {
        let aborted = connection_end_summary(
            &connection(Transport::Http),
            &end(1, EndReason::Aborted(AbortReason::WriteFailed)),
        )
        .expect("logged");
        assert_eq!(aborted.0, Level::WARN);
        assert_eq!(
            aborted.1,
            "GameStream connection aborted transport=http peer=192.0.2.50:51234 \
             reason=write-failed requests_served=1"
        );
        let dropped = connection_end_summary(
            &connection(Transport::Http),
            &end(0, EndReason::Aborted(AbortReason::HandlerDropped)),
        )
        .expect("logged");
        assert_eq!(dropped.0, Level::DEBUG);
        assert!(
            connection_end_summary(
                &connection(Transport::Http),
                &end(1, EndReason::ResponseClosed)
            )
            .is_none()
        );
    }
}
