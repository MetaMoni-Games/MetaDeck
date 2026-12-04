use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use tracing::warn;

pub const VIDEO_STREAM_PORT: u16 = 9;
pub const CONTROL_PORT: u16 = 10;
pub const AUDIO_STREAM_PORT: u16 = 11;
pub const DEFAULT_BASE_PORT: u16 = 47989;
pub const DEFAULT_PING_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_FEC_PERCENTAGE: usize = 20;
pub const CONTROL_SERVICE_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddressFamily {
    #[default]
    Ipv4,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamPorts {
    pub video: u16,
    pub control: u16,
    pub audio: u16,
}

impl StreamPorts {
    pub fn from_base(base: u16) -> Self {
        Self {
            video: map_port(base, VIDEO_STREAM_PORT),
            control: map_port(base, CONTROL_PORT),
            audio: map_port(base, AUDIO_STREAM_PORT),
        }
    }
}

impl Default for StreamPorts {
    fn default() -> Self {
        Self::from_base(DEFAULT_BASE_PORT)
    }
}

fn map_port(base: u16, offset: u16) -> u16 {
    let mapped = u32::from(base) + u32::from(offset);
    if !(1024..=65535).contains(&mapped) {
        warn!("Port out of range: {mapped}");
    }
    mapped as u16
}

#[derive(Debug, Clone)]
pub struct HostStreamConfig {
    pub ping_timeout: Duration,
    pub fec_percentage: usize,
    pub address_family: AddressFamily,
    pub bind_address: Option<IpAddr>,
    pub ports: StreamPorts,
    pub control_service_interval: Duration,
}

impl Default for HostStreamConfig {
    fn default() -> Self {
        Self {
            ping_timeout: DEFAULT_PING_TIMEOUT,
            fec_percentage: DEFAULT_FEC_PERCENTAGE,
            address_family: AddressFamily::default(),
            bind_address: None,
            ports: StreamPorts::default(),
            control_service_interval: CONTROL_SERVICE_INTERVAL,
        }
    }
}

impl HostStreamConfig {
    pub fn effective_address_family(&self) -> AddressFamily {
        match (self.address_family, self.bind_address) {
            (AddressFamily::Both, Some(address)) if address.is_ipv4() => AddressFamily::Ipv4,
            (family, _) => family,
        }
    }

    pub fn bind_ip(&self) -> IpAddr {
        if let Some(address) = self.bind_address {
            return address;
        }
        match self.effective_address_family() {
            AddressFamily::Ipv4 => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            AddressFamily::Both => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_sunshine_config() {
        let config = HostStreamConfig::default();
        assert_eq!(config.ping_timeout, Duration::from_secs(10));
        assert_eq!(config.fec_percentage, 20);
        assert_eq!(config.address_family, AddressFamily::Ipv4);
        assert_eq!(config.bind_address, None);
        assert_eq!(config.ports.video, 47998);
        assert_eq!(config.ports.control, 47999);
        assert_eq!(config.ports.audio, 48000);
    }

    #[test]
    fn both_family_collapses_to_ipv4_for_an_ipv4_bind_address() {
        let config = HostStreamConfig {
            address_family: AddressFamily::Both,
            bind_address: Some("192.0.2.10".parse().expect("valid address")),
            ..HostStreamConfig::default()
        };
        assert_eq!(config.effective_address_family(), AddressFamily::Ipv4);
        assert_eq!(
            config.bind_ip(),
            "192.0.2.10".parse::<IpAddr>().expect("valid")
        );
    }

    #[test]
    fn both_family_keeps_ipv6_for_an_ipv6_bind_address() {
        let config = HostStreamConfig {
            address_family: AddressFamily::Both,
            bind_address: Some("fe80::1".parse().expect("valid address")),
            ..HostStreamConfig::default()
        };
        assert_eq!(config.effective_address_family(), AddressFamily::Both);
    }

    #[test]
    fn wildcard_bind_follows_the_address_family() {
        let mut config = HostStreamConfig::default();
        assert_eq!(config.bind_ip(), IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        config.address_family = AddressFamily::Both;
        assert_eq!(config.bind_ip(), IpAddr::V6(Ipv6Addr::UNSPECIFIED));
    }
}
