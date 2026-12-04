use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const DEFAULT_BASE_PORT: u16 = 47989;
pub const PORT_HTTP: i32 = 0;
pub const PORT_HTTPS: i32 = -5;
pub const RTSP_SETUP_PORT: i32 = 21;
pub const VIDEO_STREAM_PORT: i32 = 9;
pub const CONTROL_PORT: i32 = 10;
pub const AUDIO_STREAM_PORT: i32 = 11;

pub fn map_port(base_port: u16, offset: i32) -> u16 {
    (i32::from(base_port) + offset) as u16
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NetworkKind {
    Pc,
    Lan,
    Wan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EncryptionMode {
    #[default]
    Never,
    Opportunistic,
    Mandatory,
}

pub fn normalize_address(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        IpAddr::V4(_) => address,
    }
}

fn v4_in_network(address: Ipv4Addr, network: Ipv4Addr, prefix_len: u32) -> bool {
    let mask: u32 = if prefix_len == 0 {
        0
    } else {
        u32::MAX << (32 - prefix_len)
    };
    (u32::from(address) & mask) == (u32::from(network) & mask)
}

fn v6_in_network(address: Ipv6Addr, network: Ipv6Addr, prefix_len: u32) -> bool {
    let mask: u128 = if prefix_len == 0 {
        0
    } else {
        u128::MAX << (128 - prefix_len)
    };
    (u128::from(address) & mask) == (u128::from(network) & mask)
}

pub fn classify_address(address: IpAddr) -> NetworkKind {
    match normalize_address(address) {
        IpAddr::V4(v4) => {
            if v4_in_network(v4, Ipv4Addr::new(127, 0, 0, 0), 8) {
                return NetworkKind::Pc;
            }
            let lan_networks: [(Ipv4Addr, u32); 5] = [
                (Ipv4Addr::new(192, 168, 0, 0), 16),
                (Ipv4Addr::new(172, 16, 0, 0), 12),
                (Ipv4Addr::new(10, 0, 0, 0), 8),
                (Ipv4Addr::new(100, 64, 0, 0), 10),
                (Ipv4Addr::new(169, 254, 0, 0), 16),
            ];
            for (network, prefix_len) in lan_networks {
                if v4_in_network(v4, network, prefix_len) {
                    return NetworkKind::Lan;
                }
            }
            NetworkKind::Wan
        }
        IpAddr::V6(v6) => {
            if v6_in_network(v6, Ipv6Addr::LOCALHOST, 128) {
                return NetworkKind::Pc;
            }
            let lan_networks: [(Ipv6Addr, u32); 2] = [
                (Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7),
                (Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 64),
            ];
            for (network, prefix_len) in lan_networks {
                if v6_in_network(v6, network, prefix_len) {
                    return NetworkKind::Lan;
                }
            }
            NetworkKind::Wan
        }
    }
}

pub fn address_to_string(address: IpAddr) -> String {
    normalize_address(address).to_string()
}

pub fn address_to_url_host(address: IpAddr) -> String {
    match normalize_address(address) {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_ports_from_the_base_port() {
        assert_eq!(map_port(DEFAULT_BASE_PORT, PORT_HTTP), 47989);
        assert_eq!(map_port(DEFAULT_BASE_PORT, PORT_HTTPS), 47984);
        assert_eq!(map_port(DEFAULT_BASE_PORT, VIDEO_STREAM_PORT), 47998);
        assert_eq!(map_port(DEFAULT_BASE_PORT, CONTROL_PORT), 47999);
        assert_eq!(map_port(DEFAULT_BASE_PORT, AUDIO_STREAM_PORT), 48000);
        assert_eq!(map_port(DEFAULT_BASE_PORT, RTSP_SETUP_PORT), 48010);
    }

    #[test]
    fn classifies_addresses_like_sunshine() {
        assert_eq!(
            classify_address("127.0.0.1".parse().expect("ip")),
            NetworkKind::Pc
        );
        assert_eq!(
            classify_address("::1".parse().expect("ip")),
            NetworkKind::Pc
        );
        assert_eq!(
            classify_address(IpAddr::V4(Ipv4Addr::new(192, 168, 255, 254))),
            NetworkKind::Lan
        );
        assert_eq!(
            classify_address("172.31.255.255".parse().expect("ip")),
            NetworkKind::Lan
        );
        assert_eq!(
            classify_address("172.32.0.1".parse().expect("ip")),
            NetworkKind::Wan
        );
        assert_eq!(
            classify_address("10.1.2.3".parse().expect("ip")),
            NetworkKind::Lan
        );
        assert_eq!(
            classify_address("100.64.0.1".parse().expect("ip")),
            NetworkKind::Lan
        );
        assert_eq!(
            classify_address("169.254.1.1".parse().expect("ip")),
            NetworkKind::Lan
        );
        assert_eq!(
            classify_address("8.8.8.8".parse().expect("ip")),
            NetworkKind::Wan
        );
        assert_eq!(
            classify_address("fd00::1".parse().expect("ip")),
            NetworkKind::Lan
        );
        assert_eq!(
            classify_address("fe80::1".parse().expect("ip")),
            NetworkKind::Lan
        );
        assert_eq!(
            classify_address("fe80:0:0:1::1".parse().expect("ip")),
            NetworkKind::Wan
        );
        assert_eq!(
            classify_address("2001:db8::1".parse().expect("ip")),
            NetworkKind::Wan
        );
    }

    #[test]
    fn mapped_addresses_are_normalized_before_classification() {
        let mapped: IpAddr = "::ffff:10.0.0.5".parse().expect("ip");
        assert_eq!(classify_address(mapped), NetworkKind::Lan);
        assert_eq!(address_to_string(mapped), "10.0.0.5");
    }

    #[test]
    fn url_hosts_bracket_ipv6_only() {
        assert_eq!(
            address_to_url_host("192.0.2.5".parse().expect("ip")),
            "192.0.2.5"
        );
        assert_eq!(
            address_to_url_host("fe80::1".parse().expect("ip")),
            "[fe80::1]"
        );
    }
}
