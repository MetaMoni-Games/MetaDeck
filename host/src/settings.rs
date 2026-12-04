use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use meta_deck_gamestream::EncryptionMode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::adapters;

pub const SCHEMA: u32 = 1;
pub const SETTINGS_FILE: &str = "settings.json";
pub const PC_ADAPTER_NAME: &str = "NVIDIA GeForce RTX 4090";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostDocument {
    pub schema: u32,
    #[serde(default)]
    pub config: BTreeMap<String, Value>,
    #[serde(default = "default_apps")]
    pub apps: Value,
}

impl Default for HostDocument {
    fn default() -> Self {
        Self {
            schema: SCHEMA,
            config: BTreeMap::new(),
            apps: default_apps(),
        }
    }
}

fn default_apps() -> Value {
    json!({
        "env": {},
        "apps": [
            { "name": "Desktop", "image-path": "desktop.png" },
            {
                "name": "Steam Big Picture",
                "cmd": "steam://open/bigpicture",
                "prep-cmd": [{ "do": "", "undo": "steam://close/bigpicture" }],
                "auto-detach": true,
                "wait-all": true,
                "image-path": "steam.png"
            }
        ]
    })
}

impl HostDocument {
    pub fn for_adapters(adapters: &[String]) -> Self {
        let mut doc = Self::default();
        if adapters.iter().any(|adapter| adapter == PC_ADAPTER_NAME) {
            doc.config
                .insert("adapter_name".to_owned(), Value::from(PC_ADAPTER_NAME));
        }
        doc
    }

    pub fn load(path: &Path) -> Result<Option<Self>> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let doc = serde_json::from_slice(&bytes)
                    .with_context(|| format!("parse {}", path.display()))?;
                Ok(Some(doc))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).with_context(|| format!("read {}", path.display())),
        }
    }

    #[cfg(test)]
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        let tmp = path.with_extension("json.tmp");
        let bytes = serde_json::to_vec_pretty(self).expect("settings serialize to JSON");
        std::fs::write(&tmp, bytes).with_context(|| format!("write {}", tmp.display()))?;
        std::fs::rename(&tmp, path).with_context(|| format!("replace {}", path.display()))
    }

    pub fn host_config(&self, host_name: &str) -> HostConfig {
        HostConfig::from_map(&self.config, host_name)
    }
}

pub fn load_local(state_dir: &Path) -> HostDocument {
    read_settings_file(state_dir)
        .unwrap_or_else(|| HostDocument::for_adapters(&adapters::descriptions()))
}

fn read_settings_file(state_dir: &Path) -> Option<HostDocument> {
    match HostDocument::load(&state_dir.join(SETTINGS_FILE)) {
        Ok(doc) => doc,
        Err(e) => {
            tracing::warn!("settings file ignored: {e:#}");
            None
        }
    }
}

fn encryption_mode(value: i64) -> Option<EncryptionMode> {
    match value {
        0 => Some(EncryptionMode::Never),
        1 => Some(EncryptionMode::Opportunistic),
        2 => Some(EncryptionMode::Mandatory),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HostConfig {
    pub sunshine_name: String,
    pub port: u16,
    pub address_family: String,
    pub bind_address: String,
    pub min_log_level: String,
    pub external_ip: String,
    pub ping_timeout: Duration,
    pub fec_percentage: i64,
    pub lan_encryption_mode: EncryptionMode,
    pub wan_encryption_mode: EncryptionMode,
    pub packetsize: i64,
    pub hevc_mode: i64,
    pub av1_mode: i64,
    pub adapter_name: String,
    pub output_name: String,
    pub max_bitrate: i64,
    pub minimum_fps_target: f64,
    pub stream_audio: bool,
    pub audio_sink: String,
    pub virtual_sink: String,
    pub external_audio: bool,
    pub keyboard: bool,
    pub mouse: bool,
    pub controller: bool,
    pub always_send_scancodes: bool,
    pub high_resolution_scrolling: bool,
    pub native_pen_touch: bool,
    pub key_rightalt_to_key_win: bool,
    pub back_button_timeout: Option<Duration>,
    pub key_repeat_delay: Duration,
    pub key_repeat_period: Duration,
    pub gamepad: String,
    pub ds4_back_as_touchpad_click: bool,
    pub motion_as_ds4: bool,
    pub touchpad_as_ds4: bool,
    pub keybindings: Vec<(i64, i64)>,
    pub nvenc_preset: i64,
    pub nvenc_twopass: String,
    pub nvenc_spatial_aq: bool,
    pub nvenc_vbv_increase: i64,
    pub nvenc_h264_cavlc: bool,
    pub nvenc_split_encode: String,
    pub nvenc_realtime_hags: bool,
    pub nvenc_opengl_vulkan_on_dxgi: bool,
    pub nvenc_latency_over_power: bool,
    pub amd_usage: String,
    pub amd_rc: String,
    pub amd_quality: String,
    pub amd_coder: Option<String>,
    pub amd_preanalysis: Option<bool>,
    pub amd_vbaq: Option<bool>,
    pub amd_enforce_hrd: Option<bool>,
    pub amd_max_au_size: Option<i64>,
    pub deck_port: Option<u16>,
}

const PORT_HTTPS_OFFSET: i64 = -5;
const RTSP_SETUP_PORT_OFFSET: i64 = 21;
pub const PORT_MIN: i64 = 1024 - PORT_HTTPS_OFFSET;
pub const PORT_MAX: i64 = 65535 - RTSP_SETUP_PORT_OFFSET;
const PACKETSIZE_MAX: i64 = 65535;
const UNPRIVILEGED_PORT_MIN: i64 = 1024;

impl HostConfig {
    pub fn from_map(map: &BTreeMap<String, Value>, host_name: &str) -> Self {
        let get = |key: &str| map.get(key);
        let port = int_between(get("port"), PORT_MIN, PORT_MAX).unwrap_or(47989);
        let ping_timeout = match int_between(get("ping_timeout"), -1, i64::from(i32::MAX)) {
            Some(ms) if ms != -1 => Duration::from_millis(u64::try_from(ms).expect("ms >= 0")),
            _ => Duration::from_secs(10),
        };
        let back_button_timeout = match int(get("back_button_timeout")) {
            Some(ms) if ms > i64::from(i32::MIN) => {
                u64::try_from(ms).ok().map(Duration::from_millis)
            }
            _ => None,
        };
        let key_repeat_delay = match int(get("key_repeat_delay")) {
            Some(ms) if ms >= 0 => Duration::from_millis(u64::try_from(ms).expect("ms >= 0")),
            _ => Duration::from_millis(500),
        };
        let key_repeat_period = match float(get("key_repeat_frequency")) {
            Some(hz) if hz > 0.0 => Duration::from_secs_f64(1.0 / hz),
            _ => Duration::from_secs_f64(1.0 / 24.9),
        };
        Self {
            sunshine_name: string(get("sunshine_name")).unwrap_or_else(|| host_name.to_owned()),
            port: u16::try_from(port).expect("port range checked"),
            address_family: string(get("address_family"))
                .filter(|v| v == "ipv4" || v == "both")
                .unwrap_or_else(|| "ipv4".to_owned()),
            bind_address: string(get("bind_address")).unwrap_or_default(),
            min_log_level: string(get("min_log_level")).unwrap_or_else(|| "info".to_owned()),
            external_ip: string(get("external_ip")).unwrap_or_default(),
            ping_timeout,
            fec_percentage: int_between(get("fec_percentage"), 0, 100).unwrap_or(20),
            lan_encryption_mode: int_between(get("lan_encryption_mode"), 0, 2)
                .and_then(encryption_mode)
                .unwrap_or(EncryptionMode::Never),
            wan_encryption_mode: int_between(get("wan_encryption_mode"), 0, 2)
                .and_then(encryption_mode)
                .unwrap_or(EncryptionMode::Opportunistic),
            packetsize: int_between(get("packetsize"), 0, PACKETSIZE_MAX).unwrap_or(0),
            hevc_mode: int_between(get("hevc_mode"), 0, 3).unwrap_or(0),
            av1_mode: int_between(get("av1_mode"), 0, 3).unwrap_or(0),
            adapter_name: string(get("adapter_name")).unwrap_or_default(),
            output_name: string(get("output_name")).unwrap_or_default(),
            max_bitrate: int(get("max_bitrate")).unwrap_or(0),
            minimum_fps_target: float(get("minimum_fps_target"))
                .filter(|v| (0.0..=1000.0).contains(v))
                .unwrap_or(0.0),
            stream_audio: boolean(get("stream_audio")).unwrap_or(true),
            audio_sink: string(get("audio_sink")).unwrap_or_default(),
            virtual_sink: string(get("virtual_sink")).unwrap_or_default(),
            external_audio: boolean(get("external_audio")).unwrap_or(false),
            keyboard: boolean(get("keyboard")).unwrap_or(true),
            mouse: boolean(get("mouse")).unwrap_or(true),
            controller: boolean(get("controller")).unwrap_or(true),
            always_send_scancodes: boolean(get("always_send_scancodes")).unwrap_or(true),
            high_resolution_scrolling: boolean(get("high_resolution_scrolling")).unwrap_or(true),
            native_pen_touch: boolean(get("native_pen_touch")).unwrap_or(true),
            key_rightalt_to_key_win: boolean(get("key_rightalt_to_key_win")).unwrap_or(false),
            back_button_timeout,
            key_repeat_delay,
            key_repeat_period,
            gamepad: string(get("gamepad")).unwrap_or_else(|| "auto".to_owned()),
            ds4_back_as_touchpad_click: boolean(get("ds4_back_as_touchpad_click")).unwrap_or(true),
            motion_as_ds4: boolean(get("motion_as_ds4")).unwrap_or(true),
            touchpad_as_ds4: boolean(get("touchpad_as_ds4")).unwrap_or(true),
            keybindings: keybindings(get("keybindings"))
                .unwrap_or_else(|| vec![(0x10, 0xA0), (0x11, 0xA2), (0x12, 0xA4)]),
            nvenc_preset: int_between(get("nvenc_preset"), 1, 7).unwrap_or(1),
            nvenc_twopass: string(get("nvenc_twopass")).unwrap_or_else(|| "quarter_res".to_owned()),
            nvenc_spatial_aq: boolean(get("nvenc_spatial_aq")).unwrap_or(false),
            nvenc_vbv_increase: int_between(get("nvenc_vbv_increase"), 0, 400).unwrap_or(0),
            nvenc_h264_cavlc: boolean(get("nvenc_h264_cavlc")).unwrap_or(false),
            nvenc_split_encode: string(get("nvenc_split_encode"))
                .unwrap_or_else(|| "driver_decides".to_owned()),
            nvenc_realtime_hags: boolean(get("nvenc_realtime_hags")).unwrap_or(true),
            nvenc_opengl_vulkan_on_dxgi: boolean(get("nvenc_opengl_vulkan_on_dxgi"))
                .unwrap_or(true),
            nvenc_latency_over_power: boolean(get("nvenc_latency_over_power")).unwrap_or(true),
            amd_usage: string(get("amd_usage")).unwrap_or_default(),
            amd_rc: string(get("amd_rc")).unwrap_or_default(),
            amd_quality: string(get("amd_quality")).unwrap_or_default(),
            amd_coder: string(get("amd_coder")),
            amd_preanalysis: boolean(get("amd_preanalysis")),
            amd_vbaq: boolean(get("amd_vbaq")),
            amd_enforce_hrd: boolean(get("amd_enforce_hrd")),
            amd_max_au_size: int(get("amd_max_au_size")).filter(|size| *size >= -1),
            deck_port: int_between(get("deck_port"), UNPRIVILEGED_PORT_MIN, i64::from(u16::MAX))
                .and_then(|port| u16::try_from(port).ok()),
        }
    }

    pub fn bind_ip(&self) -> Option<std::net::IpAddr> {
        if self.bind_address.is_empty() {
            return None;
        }
        match self.bind_address.parse() {
            Ok(ip) => Some(ip),
            Err(e) => {
                tracing::error!("Invalid bind address: {} - {e}", self.bind_address);
                None
            }
        }
    }

    #[cfg(test)]
    pub fn https_port(&self) -> u16 {
        offset_port(self.port, PORT_HTTPS_OFFSET)
    }

    #[cfg(test)]
    pub fn offset_port(&self, offset: i64) -> u16 {
        offset_port(self.port, offset)
    }
}

#[cfg(test)]
fn offset_port(base: u16, offset: i64) -> u16 {
    u16::try_from(i64::from(base) + offset).expect("port range checked at load")
}

fn int(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

fn int_between(value: Option<&Value>, min: i64, max: i64) -> Option<i64> {
    int(value).filter(|v| (min..=max).contains(v))
}

fn float(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn boolean(value: Option<&Value>) -> Option<bool> {
    match value? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_i64().map(|v| v != 0),
        Value::String(s) if s.is_empty() => None,
        Value::String(s) => {
            let lower = s.to_lowercase();
            Some(
                matches!(lower.as_str(), "true" | "yes" | "enable" | "enabled" | "on")
                    || lower.contains('1'),
            )
        }
        _ => None,
    }
}

fn string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn keybindings(value: Option<&Value>) -> Option<Vec<(i64, i64)>> {
    let Value::Array(items) = value? else {
        return None;
    };
    let mut out = Vec::new();
    for item in items {
        let Value::Array(pair) = item else {
            return None;
        };
        let [from, to] = pair.as_slice() else {
            return None;
        };
        out.push((int(Some(from))?, int(Some(to))?));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_metadeck_endpoint_is_off_until_a_port_is_written() {
        let mut doc = HostDocument::default();
        assert_eq!(doc.host_config("example-host").deck_port, None);
        doc.config
            .insert("deck_port".to_owned(), Value::from(50000));
        assert_eq!(doc.host_config("example-host").deck_port, Some(50000));
        for refused in [0, 1023, 65536, -1] {
            doc.config
                .insert("deck_port".to_owned(), Value::from(refused));
            assert_eq!(doc.host_config("example-host").deck_port, None);
        }
    }

    #[test]
    fn defaults_follow_sunshine_config_cpp() {
        let config = HostDocument::default().host_config("example-host");
        assert_eq!(config.sunshine_name, "example-host");
        assert_eq!(config.port, 47989);
        assert_eq!(config.https_port(), 47984);
        assert_eq!(config.offset_port(21), 48010);
        assert_eq!(config.ping_timeout, Duration::from_secs(10));
        assert_eq!(config.fec_percentage, 20);
        assert_eq!(config.lan_encryption_mode, EncryptionMode::Never);
        assert_eq!(config.wan_encryption_mode, EncryptionMode::Opportunistic);
        assert_eq!(config.adapter_name, "");
        assert_eq!(config.external_ip, "");
        assert_eq!(config.amd_usage, "");
        assert_eq!(config.amd_preanalysis, None);
        assert_eq!(config.amd_max_au_size, None);
        assert_eq!(config.nvenc_preset, 1);
        assert_eq!(config.nvenc_twopass, "quarter_res");
        assert_eq!(config.key_repeat_delay, Duration::from_millis(500));
        assert_eq!(
            config.keybindings,
            vec![(0x10, 0xA0), (0x11, 0xA2), (0x12, 0xA4)]
        );
        assert!(config.back_button_timeout.is_none());
    }

    #[test]
    fn the_external_address_is_only_the_configured_one() {
        assert_eq!(HostDocument::default().host_config("h").external_ip, "");
        let mut map = BTreeMap::new();
        map.insert("external_ip".to_owned(), Value::from("203.0.113.9"));
        assert_eq!(HostConfig::from_map(&map, "h").external_ip, "203.0.113.9");
    }

    #[test]
    fn the_rtx_4090_is_only_named_when_this_pc_has_it() {
        let with_it = HostDocument::for_adapters(&[
            "NVIDIA GeForce RTX 4090".to_owned(),
            "AMD Radeon(TM) Graphics".to_owned(),
        ]);
        assert_eq!(with_it.host_config("h").adapter_name, PC_ADAPTER_NAME);
        let without_it = HostDocument::for_adapters(&[
            "AMD Radeon RX 7800M".to_owned(),
            "AMD Radeon(TM) 890M Graphics".to_owned(),
        ]);
        assert_eq!(without_it.host_config("h").adapter_name, "");
        assert_eq!(without_it.apps, HostDocument::default().apps);
    }

    #[test]
    fn amd_keys_are_read_like_config_cpp() {
        let mut map = BTreeMap::new();
        map.insert("amd_rc".to_owned(), Value::from("cbr"));
        map.insert("amd_vbaq".to_owned(), Value::from("disabled"));
        map.insert("amd_max_au_size".to_owned(), Value::from(-5));
        let config = HostConfig::from_map(&map, "h");
        assert_eq!(config.amd_rc, "cbr");
        assert_eq!(config.amd_vbaq, Some(false));
        assert_eq!(config.amd_max_au_size, None);
        map.insert("amd_max_au_size".to_owned(), Value::from(4000));
        assert_eq!(HostConfig::from_map(&map, "h").amd_max_au_size, Some(4000));
    }

    #[test]
    fn values_accept_json_and_conf_strings() {
        let mut map = BTreeMap::new();
        map.insert("port".to_owned(), Value::from("48989"));
        map.insert("fec_percentage".to_owned(), Value::from(150));
        map.insert("mouse".to_owned(), Value::from("disabled"));
        map.insert("ping_timeout".to_owned(), Value::from(-1));
        let config = HostConfig::from_map(&map, "h");
        assert_eq!(config.port, 48989);
        assert_eq!(config.fec_percentage, 20);
        assert!(!config.mouse);
        map.insert("mouse".to_owned(), Value::from("On"));
        assert!(HostConfig::from_map(&map, "h").mouse);
        assert_eq!(config.ping_timeout, Duration::from_secs(10));
    }

    #[test]
    fn document_round_trips_through_the_settings_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SETTINGS_FILE);
        assert!(HostDocument::load(&path).expect("load").is_none());
        let doc = HostDocument::default();
        doc.save(&path).expect("save");
        assert_eq!(HostDocument::load(&path).expect("load"), Some(doc));
    }

    #[test]
    fn the_settings_file_is_used_when_it_is_there_and_parses() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(read_settings_file(dir.path()), None);
        let mut doc = HostDocument::default();
        doc.config
            .insert("fec_percentage".to_owned(), Value::from(30));
        doc.save(&dir.path().join(SETTINGS_FILE)).expect("save");
        assert_eq!(read_settings_file(dir.path()), Some(doc.clone()));
        assert_eq!(load_local(dir.path()), doc);
        std::fs::write(dir.path().join(SETTINGS_FILE), "not json").expect("write");
        assert_eq!(read_settings_file(dir.path()), None);
    }
}
