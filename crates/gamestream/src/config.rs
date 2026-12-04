use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::network::{DEFAULT_BASE_PORT, EncryptionMode};

pub const STATE_FILE_NAME: &str = "sunshine_state.json";
pub const PRIVATE_KEY_FILE_NAME: &str = "credentials/cakey.pem";
pub const CERTIFICATE_FILE_NAME: &str = "credentials/cacert.pem";
pub const CERTIFICATE_COMMON_NAME: &str = "Sunshine Gamestream Host";
pub const CERTIFICATE_KEY_BITS: usize = 2048;
pub const PACKETSIZE_MIN: i32 = 200;
pub const PACKETSIZE_MAX: i32 = 65535;
pub const PACKETSIZE_SMALL: i32 = 500;
pub const PACKETSIZE_LARGE: i32 = 1456;
pub const DEFAULT_PING_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_FEC_PERCENTAGE: i32 = 20;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
pub const CONTENT_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamSettings {
    pub ping_timeout: Duration,
    pub fec_percentage: i32,
    pub lan_encryption_mode: EncryptionMode,
    pub wan_encryption_mode: EncryptionMode,
    pub packet_size: i32,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            ping_timeout: DEFAULT_PING_TIMEOUT,
            fec_percentage: DEFAULT_FEC_PERCENTAGE,
            lan_encryption_mode: EncryptionMode::Never,
            wan_encryption_mode: EncryptionMode::Opportunistic,
            packet_size: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatePersistence {
    #[default]
    Persistent,
    Fresh,
}

#[derive(Debug, Clone)]
pub struct GameStreamConfig {
    pub state_dir: PathBuf,
    pub assets_dir: Option<PathBuf>,
    pub base_port: u16,
    pub bind_address: IpAddr,
    pub persistence: StatePersistence,
    pub stream: StreamSettings,
}

impl GameStreamConfig {
    pub fn new(state_dir: PathBuf) -> Self {
        Self {
            state_dir,
            assets_dir: None,
            base_port: DEFAULT_BASE_PORT,
            bind_address: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            persistence: StatePersistence::Persistent,
            stream: StreamSettings::default(),
        }
    }

    pub fn state_file(&self) -> PathBuf {
        self.state_dir.join(STATE_FILE_NAME)
    }

    pub fn private_key_file(&self) -> PathBuf {
        join_relative(&self.state_dir, PRIVATE_KEY_FILE_NAME)
    }

    pub fn certificate_file(&self) -> PathBuf {
        join_relative(&self.state_dir, CERTIFICATE_FILE_NAME)
    }
}

fn join_relative(base: &Path, relative: &str) -> PathBuf {
    let mut path: PathBuf = base.to_path_buf();
    for segment in relative.split('/') {
        path.push(segment);
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_sunshine_config() {
        let config = GameStreamConfig::new(PathBuf::from("state"));
        assert_eq!(config.base_port, 47989);
        assert_eq!(config.stream.ping_timeout, Duration::from_secs(10));
        assert_eq!(config.stream.fec_percentage, 20);
        assert_eq!(config.stream.lan_encryption_mode, EncryptionMode::Never);
        assert_eq!(
            config.stream.wan_encryption_mode,
            EncryptionMode::Opportunistic
        );
        assert_eq!(config.stream.packet_size, 0);
    }

    #[test]
    fn state_paths_live_under_the_state_dir() {
        let config = GameStreamConfig::new(PathBuf::from("state"));
        assert_eq!(
            config.state_file(),
            Path::new("state").join("sunshine_state.json")
        );
        assert_eq!(
            config.certificate_file(),
            Path::new("state").join("credentials").join("cacert.pem")
        );
        assert_eq!(
            config.private_key_file(),
            Path::new("state").join("credentials").join("cakey.pem")
        );
    }
}
