use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{Map, Value};

use crate::crypto::{CertChain, Certificate};
use crate::identity;

pub const NOT_ENABLED_ERROR: &str = "Client certificate identity is not enabled";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientInfo {
    pub name: String,
    pub uuid: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedClient {
    pub name: String,
    pub cert_pem: String,
}

#[derive(Debug, Clone)]
struct NamedCert {
    name: String,
    uuid: String,
    cert: String,
    enabled: bool,
    certificate: Option<Certificate>,
}

impl NamedCert {
    fn new(name: String, uuid: String, cert: String, enabled: bool) -> Self {
        let certificate: Option<Certificate> = Certificate::from_pem(&cert);
        Self {
            name,
            uuid,
            cert,
            enabled,
            certificate,
        }
    }
}

struct Inner {
    unique_id: String,
    devices: Vec<NamedCert>,
    chain: CertChain,
}

impl Inner {
    fn rebuild_chain(&mut self) {
        self.chain.clear();
        for device in &self.devices {
            if !device.enabled {
                continue;
            }
            let Some(certificate) = &device.certificate else {
                tracing::warn!("Ignoring invalid paired-client certificate");
                continue;
            };
            self.chain.add(certificate.clone());
        }
    }

    fn is_client_enabled(&self, certificate: &Certificate) -> bool {
        let mut matched = false;
        for device in &self.devices {
            let Some(stored) = &device.certificate else {
                continue;
            };
            if stored != certificate {
                continue;
            }
            if matched || !device.enabled {
                return false;
            }
            matched = true;
        }
        matched
    }

    fn client_status(&self, cert_pem: &str) -> (bool, String) {
        for device in &self.devices {
            if device.cert == cert_pem {
                return (device.enabled, device.name.clone());
            }
        }
        (true, String::new())
    }
}

pub struct ClientStore {
    path: Option<PathBuf>,
    inner: Mutex<Inner>,
}

impl ClientStore {
    pub fn open(path: Option<PathBuf>) -> Self {
        let mut generated = false;
        let mut inner = Inner {
            unique_id: String::new(),
            devices: Vec::new(),
            chain: CertChain::new(),
        };
        match &path {
            None => {
                inner.unique_id = identity::generate_uuid();
            }
            Some(state_path) => {
                generated = load_state(state_path, &mut inner);
            }
        }
        inner.rebuild_chain();
        let store = Self {
            path,
            inner: Mutex::new(inner),
        };
        if generated {
            let guard = store.lock();
            store.save(&guard);
        }
        store
    }

    pub fn read_only(path: &Path) -> Option<Self> {
        let path = path.to_path_buf();
        let tree = read_json_object(&path).ok()?;
        tree.get("root")?.get("uniqueid")?;
        let mut inner = Inner {
            unique_id: String::new(),
            devices: Vec::new(),
            chain: CertChain::new(),
        };
        load_state(&path, &mut inner);
        inner.rebuild_chain();
        Some(Self {
            path: None,
            inner: Mutex::new(inner),
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .expect("client store mutex is never poisoned")
    }

    pub fn unique_id(&self) -> String {
        self.lock().unique_id.clone()
    }

    pub fn add_authorized_client(&self, name: &str, cert_pem: &str) -> Option<String> {
        let certificate: Certificate = Certificate::from_pem(cert_pem)?;
        let canonical: String = certificate.to_pem();
        let uuid: String = identity::generate_uuid();
        let named = NamedCert::new(name.to_string(), uuid.clone(), canonical, true);

        let mut guard = self.lock();
        guard
            .devices
            .retain(|existing| existing.certificate.as_ref() != Some(&certificate));
        guard.devices.push(named);
        guard.rebuild_chain();
        self.save(&guard);
        Some(uuid)
    }

    pub fn authorize(&self, certificate: &Certificate) -> Result<AuthorizedClient, &'static str> {
        let guard = self.lock();
        guard.chain.verify(certificate)?;
        if !guard.is_client_enabled(certificate) {
            return Err(NOT_ENABLED_ERROR);
        }
        let cert_pem: String = certificate.to_pem();
        let (enabled, name) = guard.client_status(&cert_pem);
        if !enabled {
            tracing::info!("Client is disabled -- denied");
            return Err(NOT_ENABLED_ERROR);
        }
        Ok(AuthorizedClient { name, cert_pem })
    }

    pub fn unpair_client(&self, uuid: &str) -> bool {
        let mut guard = self.lock();
        let before: usize = guard.devices.len();
        guard.devices.retain(|device| device.uuid != uuid);
        let removed: bool = guard.devices.len() != before;
        guard.rebuild_chain();
        self.save(&guard);
        removed
    }

    pub fn set_client_enabled(&self, uuid: &str, enabled: bool) -> bool {
        let mut guard = self.lock();
        for device in &mut guard.devices {
            if device.uuid == uuid {
                device.enabled = enabled;
                guard.rebuild_chain();
                self.save(&guard);
                return true;
            }
        }
        false
    }

    pub fn rename_client(&self, uuid: &str, name: &str) -> bool {
        let mut guard = self.lock();
        let Some(device) = guard.devices.iter_mut().find(|device| device.uuid == uuid) else {
            return false;
        };
        if device.name == name {
            return false;
        }
        device.name = name.to_owned();
        self.save(&guard);
        true
    }

    pub fn cert_by_uuid(&self, uuid: &str) -> String {
        let guard = self.lock();
        for device in &guard.devices {
            if device.uuid == uuid {
                return device.cert.clone();
            }
        }
        String::new()
    }

    pub fn clients(&self) -> Vec<ClientInfo> {
        let guard = self.lock();
        guard
            .devices
            .iter()
            .map(|device| ClientInfo {
                name: device.name.clone(),
                uuid: device.uuid.clone(),
                enabled: device.enabled,
            })
            .collect()
    }

    pub fn erase_all_clients(&self) {
        let mut guard = self.lock();
        guard.devices.clear();
        guard.chain.clear();
        self.save(&guard);
    }

    fn save(&self, inner: &Inner) {
        let Some(path) = &self.path else {
            return;
        };
        let mut root: Map<String, Value> = Map::new();
        if path.exists() {
            match read_json_object(path) {
                Ok(existing) => root = existing,
                Err(message) => {
                    tracing::error!("Couldn't read {}: {message}", path.display());
                    return;
                }
            }
        }
        root.remove("root");

        let mut devices: Vec<Value> = Vec::with_capacity(inner.devices.len());
        for device in &inner.devices {
            let mut entry: Map<String, Value> = Map::new();
            entry.insert("name".to_string(), Value::String(device.name.clone()));
            entry.insert("cert".to_string(), Value::String(device.cert.clone()));
            entry.insert("uuid".to_string(), Value::String(device.uuid.clone()));
            entry.insert(
                "enabled".to_string(),
                Value::String(device.enabled.to_string()),
            );
            devices.push(Value::Object(entry));
        }
        let mut state: Map<String, Value> = Map::new();
        state.insert(
            "uniqueid".to_string(),
            Value::String(inner.unique_id.clone()),
        );
        state.insert("named_devices".to_string(), Value::Array(devices));
        root.insert("root".to_string(), Value::Object(state));

        let text: String = match serde_json::to_string_pretty(&Value::Object(root)) {
            Ok(text) => text,
            Err(error) => {
                tracing::error!("Couldn't write {}: {error}", path.display());
                return;
            }
        };
        if let Some(parent) = path.parent()
            && let Err(error) = fs::create_dir_all(parent)
        {
            tracing::error!("Couldn't write {}: {error}", path.display());
            return;
        }
        if let Err(error) = fs::write(path, text) {
            tracing::error!("Couldn't write {}: {error}", path.display());
        }
    }
}

fn read_json_object(path: &PathBuf) -> Result<Map<String, Value>, String> {
    let text: String = fs::read_to_string(path).map_err(|error| error.to_string())?;
    match serde_json::from_str::<Value>(&text).map_err(|error| error.to_string())? {
        Value::Object(map) => Ok(map),
        _ => Err("top level value is not an object".to_string()),
    }
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn value_to_bool(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => match text.as_str() {
            "true" | "1" => true,
            "false" | "0" => false,
            _ => true,
        },
        _ => true,
    }
}

fn load_state(path: &PathBuf, inner: &mut Inner) -> bool {
    if !path.exists() {
        tracing::info!("File {} doesn't exist", path.display());
        inner.unique_id = identity::generate_uuid();
        return true;
    }
    let tree: Map<String, Value> = match read_json_object(path) {
        Ok(tree) => tree,
        Err(message) => {
            tracing::error!("Couldn't read {}: {message}", path.display());
            inner.unique_id = identity::generate_uuid();
            return false;
        }
    };
    let Some(Value::Object(root)) = tree.get("root") else {
        inner.unique_id = identity::generate_uuid();
        return true;
    };
    let Some(unique_id) = root.get("uniqueid") else {
        inner.unique_id = identity::generate_uuid();
        return true;
    };
    inner.unique_id = value_to_string(unique_id);

    let mut devices: Vec<NamedCert> = Vec::new();
    if let Some(Value::Array(old_devices)) = root.get("devices") {
        for device in old_devices {
            let Some(certs) = device.get("certs").and_then(Value::as_array) else {
                continue;
            };
            for cert in certs {
                devices.push(NamedCert::new(
                    String::new(),
                    identity::generate_uuid(),
                    value_to_string(cert),
                    true,
                ));
            }
        }
    }
    if let Some(Value::Array(named_devices)) = root.get("named_devices") {
        for entry in named_devices {
            let (Some(name), Some(cert), Some(uuid)) =
                (entry.get("name"), entry.get("cert"), entry.get("uuid"))
            else {
                tracing::warn!("Ignoring paired-client entry without name, cert or uuid");
                continue;
            };
            devices.push(NamedCert::new(
                value_to_string(name),
                value_to_string(uuid),
                value_to_string(cert),
                value_to_bool(entry.get("enabled")),
            ));
        }
    }
    for device in &mut devices {
        if let Some(certificate) = &device.certificate {
            device.cert = certificate.to_pem();
        }
    }
    inner.devices = devices;
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::test_support::shared_credentials;

    fn certificate(slot: usize) -> Certificate {
        Certificate::from_pem(&shared_credentials(slot).x509).expect("test certificate parses")
    }

    #[test]
    fn read_only_view_never_writes_or_invents_an_identity() {
        let directory = tempfile::tempdir().expect("tempdir");
        let path: PathBuf = directory.path().join("sunshine_state.json");
        assert!(ClientStore::read_only(&path).is_none());
        assert!(!path.exists());
        fs::write(&path, r#"{"root":{}}"#).expect("write state");
        assert!(ClientStore::read_only(&path).is_none());
        fs::remove_file(&path).expect("remove state");

        let store: ClientStore = ClientStore::open(Some(path.clone()));
        store
            .add_authorized_client("tablet", &shared_credentials(0).x509)
            .expect("valid certificate pairs");
        let before: String = fs::read_to_string(&path).expect("read state");

        let view: ClientStore = ClientStore::read_only(&path).expect("identity present");
        assert_eq!(view.unique_id(), store.unique_id());
        assert_eq!(view.clients(), store.clients());
        view.erase_all_clients();
        assert_eq!(fs::read_to_string(&path).expect("read state"), before);
    }

    #[test]
    fn fresh_store_generates_a_dashed_uppercase_unique_id() {
        let store: ClientStore = ClientStore::open(None);
        let unique_id: String = store.unique_id();
        assert_eq!(unique_id.len(), 36);
        assert_eq!(unique_id.matches('-').count(), 4);
        assert!(
            unique_id
                .chars()
                .all(|c| c == '-' || c.is_ascii_digit() || c.is_ascii_uppercase())
        );
        assert_eq!(store.clients().len(), 0);
    }

    #[test]
    fn canonical_identity_fails_closed_and_tracks_enable_state() {
        let store: ClientStore = ClientStore::open(None);
        let crlf: String = shared_credentials(0).x509.replace('\n', "\r\n");
        let uuid: String = store
            .add_authorized_client("paired", &crlf)
            .expect("valid certificate pairs");
        assert!(
            store
                .add_authorized_client("invalid", "not a certificate")
                .is_none()
        );
        assert_eq!(store.cert_by_uuid(&uuid), shared_credentials(0).x509);

        let paired: Certificate = certificate(0);
        let unknown: Certificate = certificate(1);
        let authorized: AuthorizedClient = store.authorize(&paired).expect("paired client");
        assert_eq!(authorized.name, "paired");
        assert_eq!(authorized.cert_pem, shared_credentials(0).x509);
        assert_eq!(
            store.authorize(&unknown),
            Err(crate::crypto::UNPAIRED_CERTIFICATE_ERROR)
        );

        assert!(store.set_client_enabled(&uuid, false));
        assert_eq!(
            store.authorize(&paired),
            Err(crate::crypto::UNPAIRED_CERTIFICATE_ERROR)
        );
        assert!(!store.clients()[0].enabled);
        assert!(store.set_client_enabled(&uuid, true));
        assert!(store.authorize(&paired).is_ok());
        assert!(!store.set_client_enabled("missing", true));
    }

    #[test]
    fn repairing_replaces_duplicate_certificate_identity() {
        let store: ClientStore = ClientStore::open(None);
        let first: String = store
            .add_authorized_client("original", &shared_credentials(0).x509)
            .expect("pairs");
        let other: String = store
            .add_authorized_client("other", &shared_credentials(1).x509)
            .expect("pairs");
        let repaired: String = store
            .add_authorized_client("repaired", &shared_credentials(0).x509)
            .expect("pairs");
        assert_ne!(first, repaired);
        assert_ne!(other, repaired);
        let clients: Vec<ClientInfo> = store.clients();
        assert_eq!(clients.len(), 2);
        assert_eq!(clients[1].name, "repaired");
        assert!(store.authorize(&certificate(0)).is_ok());
        assert!(store.authorize(&certificate(1)).is_ok());
    }

    #[test]
    fn duplicate_certificate_records_fail_closed() {
        let store: ClientStore = ClientStore::open(None);
        store
            .add_authorized_client("first", &shared_credentials(0).x509)
            .expect("pairs");
        {
            let mut guard = store.lock();
            let duplicate: NamedCert = guard.devices[0].clone();
            guard.devices.push(duplicate);
            guard.rebuild_chain();
        }
        assert_eq!(store.authorize(&certificate(0)), Err(NOT_ENABLED_ERROR));
    }

    #[test]
    fn persists_and_reloads_in_sunshine_json_shape() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path: PathBuf = directory.path().join("sunshine_state.json");
        let store: ClientStore = ClientStore::open(Some(path.clone()));
        let unique_id: String = store.unique_id();
        let enabled_uuid: String = store
            .add_authorized_client("enabled", &shared_credentials(0).x509)
            .expect("pairs");
        let disabled_uuid: String = store
            .add_authorized_client("disabled", &shared_credentials(1).x509)
            .expect("pairs");
        assert!(store.set_client_enabled(&disabled_uuid, false));

        let text: String = fs::read_to_string(&path).expect("state file exists");
        let json: Value = serde_json::from_str(&text).expect("state file is json");
        assert_eq!(json["root"]["uniqueid"], Value::String(unique_id.clone()));
        let devices = json["root"]["named_devices"].as_array().expect("array");
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0]["enabled"], Value::String("true".to_string()));
        assert_eq!(devices[1]["enabled"], Value::String("false".to_string()));
        assert_eq!(devices[0]["uuid"], Value::String(enabled_uuid.clone()));

        let reloaded: ClientStore = ClientStore::open(Some(path.clone()));
        assert_eq!(reloaded.unique_id(), unique_id);
        assert_eq!(reloaded.clients().len(), 2);
        assert!(reloaded.authorize(&certificate(0)).is_ok());
        assert!(reloaded.authorize(&certificate(1)).is_err());

        assert!(reloaded.unpair_client(&enabled_uuid));
        assert!(!reloaded.unpair_client(&enabled_uuid));
        assert!(reloaded.authorize(&certificate(0)).is_err());
        reloaded.erase_all_clients();
        let empty: ClientStore = ClientStore::open(Some(path));
        assert_eq!(empty.clients().len(), 0);
        assert_eq!(empty.unique_id(), unique_id);
    }

    #[test]
    fn a_renamed_client_keeps_its_identity_and_the_new_name_is_saved() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path: PathBuf = directory.path().join("sunshine_state.json");
        let store: ClientStore = ClientStore::open(Some(path.clone()));
        let uuid: String = store
            .add_authorized_client("roth", &shared_credentials(0).x509)
            .expect("pairs");

        assert!(store.rename_client(&uuid, "Phone"));
        assert!(!store.rename_client(&uuid, "Phone"));
        assert!(!store.rename_client("00000000-0000-0000-0000-000000000000", "x"));

        let reloaded: ClientStore = ClientStore::open(Some(path));
        let clients = reloaded.clients();
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].uuid, uuid);
        assert_eq!(clients[0].name, "Phone");
        assert!(reloaded.authorize(&certificate(0)).is_ok());
    }

    #[test]
    fn unique_id_is_persisted_on_first_creation() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path: PathBuf = directory.path().join("nested").join("sunshine_state.json");
        let first: ClientStore = ClientStore::open(Some(path.clone()));
        let second: ClientStore = ClientStore::open(Some(path));
        assert_eq!(first.unique_id(), second.unique_id());
    }

    #[test]
    fn save_keeps_unrelated_top_level_keys_and_refuses_unreadable_files() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path: PathBuf = directory.path().join("sunshine_state.json");
        fs::write(&path, "{\"other\": {\"keep\": \"me\"}}").expect("seed state");
        let store: ClientStore = ClientStore::open(Some(path.clone()));
        store
            .add_authorized_client("client", &shared_credentials(0).x509)
            .expect("pairs");
        let json: Value =
            serde_json::from_str(&fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(json["other"]["keep"], Value::String("me".to_string()));
        assert!(json["root"]["uniqueid"].is_string());

        fs::write(&path, "{ not json").expect("corrupt state");
        let broken: ClientStore = ClientStore::open(Some(path.clone()));
        assert!(!broken.unique_id().is_empty());
        broken
            .add_authorized_client("client", &shared_credentials(0).x509)
            .expect("pairs in memory");
        assert_eq!(fs::read_to_string(&path).expect("read"), "{ not json");
    }

    #[test]
    fn imports_the_old_devices_format() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path: PathBuf = directory.path().join("sunshine_state.json");
        let old = serde_json::json!({
            "root": {
                "uniqueid": "OLD-ID",
                "devices": [
                    { "uniqueid": "0123", "certs": [shared_credentials(0).x509] }
                ]
            }
        });
        fs::write(&path, old.to_string()).expect("seed state");
        let store: ClientStore = ClientStore::open(Some(path));
        assert_eq!(store.unique_id(), "OLD-ID");
        let clients: Vec<ClientInfo> = store.clients();
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].name, "");
        assert!(store.authorize(&certificate(0)).is_ok());
    }

    #[test]
    fn boolean_enabled_values_and_missing_fields_are_tolerated() {
        let directory = tempfile::tempdir().expect("temp dir");
        let path: PathBuf = directory.path().join("sunshine_state.json");
        let state = serde_json::json!({
            "root": {
                "uniqueid": "ID",
                "named_devices": [
                    { "name": "a", "cert": shared_credentials(0).x509, "uuid": "u1", "enabled": false },
                    { "name": "b", "cert": shared_credentials(1).x509, "uuid": "u2" },
                    { "name": "incomplete" }
                ]
            }
        });
        fs::write(&path, state.to_string()).expect("seed state");
        let store: ClientStore = ClientStore::open(Some(path));
        let clients: Vec<ClientInfo> = store.clients();
        assert_eq!(clients.len(), 2);
        assert!(!clients[0].enabled);
        assert!(clients[1].enabled);
    }
}
