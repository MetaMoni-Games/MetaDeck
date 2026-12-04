pub const ML_FF_FEC_STATUS: u32 = 0x01;
pub const ML_FF_SESSION_ID_V1: u32 = 0x02;
pub const LEGACY_PING: &[u8; 4] = b"PING";
pub const SS_PING_PAYLOAD_SIZE: usize = 16;
pub const SS_PING_SIZE: usize = SS_PING_PAYLOAD_SIZE + 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SsPing {
    pub payload: [u8; SS_PING_PAYLOAD_SIZE],
    pub sequence_number: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PingRoute {
    LegacyByAddress,
    SessionId(SsPing),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PingMatch {
    SessionId,
    Legacy,
    NotAPing,
}

pub fn route(datagram: &[u8]) -> Option<PingRoute> {
    if datagram.len() == LEGACY_PING.len() {
        return Some(PingRoute::LegacyByAddress);
    }
    if datagram.len() >= SS_PING_SIZE {
        let mut payload = [0u8; SS_PING_PAYLOAD_SIZE];
        payload.copy_from_slice(&datagram[..SS_PING_PAYLOAD_SIZE]);
        let sequence_number = u32::from_be_bytes(
            datagram[SS_PING_PAYLOAD_SIZE..SS_PING_SIZE]
                .try_into()
                .expect("slice of 4 bytes"),
        );
        return Some(PingRoute::SessionId(SsPing {
            payload,
            sequence_number,
        }));
    }
    None
}

pub fn classify(datagram: &[u8], expected_payload: &[u8], ml_feature_flags: u32) -> PingMatch {
    if contains(datagram, expected_payload) {
        PingMatch::SessionId
    } else if ml_feature_flags & ML_FF_SESSION_ID_V1 == 0 && datagram == LEGACY_PING {
        PingMatch::Legacy
    } else {
        PingMatch::NotAPing
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAYLOAD: &[u8; 16] = b"0123456789abcdef";

    fn session_ping(sequence_number: u32) -> Vec<u8> {
        let mut datagram = PAYLOAD.to_vec();
        datagram.extend_from_slice(&sequence_number.to_be_bytes());
        datagram
    }

    #[test]
    fn four_byte_datagrams_route_by_address() {
        assert_eq!(route(b"PING"), Some(PingRoute::LegacyByAddress));
        assert_eq!(route(b"ABCD"), Some(PingRoute::LegacyByAddress));
    }

    #[test]
    fn long_datagrams_route_by_payload() {
        let route = route(&session_ping(0x0102_0304)).unwrap();
        assert_eq!(
            route,
            PingRoute::SessionId(SsPing {
                payload: *PAYLOAD,
                sequence_number: 0x0102_0304,
            })
        );
    }

    #[test]
    fn short_odd_datagrams_are_ignored() {
        assert_eq!(route(b""), None);
        assert_eq!(route(b"PIN"), None);
        assert_eq!(route(&[0u8; 5]), None);
        assert_eq!(route(&[0u8; 19]), None);
        assert!(route(&[0u8; 20]).is_some());
    }

    #[test]
    fn session_id_ping_matches_the_expected_payload() {
        assert_eq!(
            classify(&session_ping(7), PAYLOAD, ML_FF_SESSION_ID_V1),
            PingMatch::SessionId
        );
        assert_eq!(classify(&session_ping(7), PAYLOAD, 0), PingMatch::SessionId);
        assert_eq!(
            classify(&session_ping(7), b"ffffffffffffffff", 0),
            PingMatch::NotAPing
        );
    }

    #[test]
    fn legacy_ping_is_only_accepted_without_session_id_support() {
        assert_eq!(classify(b"PING", PAYLOAD, 0), PingMatch::Legacy);
        assert_eq!(
            classify(b"PING", PAYLOAD, ML_FF_SESSION_ID_V1),
            PingMatch::NotAPing
        );
        assert_eq!(classify(b"PONG", PAYLOAD, 0), PingMatch::NotAPing);
    }

    #[test]
    fn payload_may_sit_anywhere_in_the_datagram() {
        let mut datagram = vec![9u8, 9, 9];
        datagram.extend_from_slice(PAYLOAD);
        assert_eq!(classify(&datagram, PAYLOAD, 0), PingMatch::SessionId);
    }
}
