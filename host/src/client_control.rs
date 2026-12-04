use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use meta_deck_gamestream::GameStream;
use meta_deck_gamestream::clients::{ClientInfo, ClientStore};
use meta_deck_gamestream::config::STATE_FILE_NAME;
use meta_deck_gamestream::pairing::{MAX_PAIRING_CLIENT_NAME_SIZE, is_valid_pairing_name};
use meta_deck_winsys::apps::ProcessRunner;
use tokio_util::sync::CancellationToken;

use crate::status;
use crate::stream_host::lock;

pub const REQUEST_FILE: &str = "clients.txt";
const POLL_INTERVAL: Duration = Duration::from_secs(1);
const ANSWER_WAIT: Duration = Duration::from_secs(5);
const ANSWER_CHECK_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ClientAction {
    Enable,
    Disable,
    Remove,
    Rename,
}

impl ClientAction {
    fn word(self) -> &'static str {
        match self {
            Self::Enable => "enable",
            Self::Disable => "disable",
            Self::Remove => "remove",
            Self::Rename => "rename",
        }
    }

    fn from_word(word: &str) -> Option<Self> {
        match word {
            "enable" => Some(Self::Enable),
            "disable" => Some(Self::Disable),
            "remove" => Some(Self::Remove),
            "rename" => Some(Self::Rename),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    action: ClientAction,
    uuid: String,
    name: Option<String>,
}

pub fn resolve(clients: &[ClientInfo], selector: &str) -> Result<ClientInfo> {
    let selector = selector.trim();
    if selector.is_empty() {
        bail!("name the client by its uuid, the start of its uuid or its name");
    }
    if let Some(exact) = clients
        .iter()
        .find(|client| client.uuid.eq_ignore_ascii_case(selector))
    {
        return Ok(exact.clone());
    }
    let prefix = selector.to_ascii_uppercase();
    let matches: Vec<&ClientInfo> = clients
        .iter()
        .filter(|client| {
            client.uuid.to_ascii_uppercase().starts_with(&prefix) || client.name == selector
        })
        .collect();
    match matches.as_slice() {
        [] => bail!("no paired client matches `{selector}` (`clients` lists them)"),
        [only] => Ok((*only).clone()),
        several => {
            let listed: Vec<String> = several
                .iter()
                .map(|client| format!("{} {}", client.uuid, client.name))
                .collect();
            bail!(
                "`{selector}` matches {} clients, use the uuid: {}",
                several.len(),
                listed.join(", ")
            )
        }
    }
}

fn write_request(state_dir: &Path, request: &Request) -> Result<()> {
    let path = state_dir.join(REQUEST_FILE);
    let text = match &request.name {
        Some(name) => format!("{} {} {name}\n", request.action.word(), request.uuid),
        None => format!("{} {}\n", request.action.word(), request.uuid),
    };
    std::fs::write(&path, text).with_context(|| format!("write {}", path.display()))
}

fn read_requests(state_dir: &Path) -> Option<Vec<Request>> {
    let text = std::fs::read_to_string(state_dir.join(REQUEST_FILE)).ok()?;
    let mut requests = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        match parse_request(line) {
            Some(request) => requests.push(request),
            None => tracing::warn!(
                "ignoring a client request that is not `<action> <uuid>` or `rename <uuid> <name>`"
            ),
        }
    }
    Some(requests)
}

fn parse_request(line: &str) -> Option<Request> {
    let (word, rest) = line.split_once(' ')?;
    let action = ClientAction::from_word(word)?;
    let rest = rest.trim();
    if action == ClientAction::Rename {
        let (uuid, name) = rest.split_once(' ')?;
        let name = name.trim();
        if !is_valid_pairing_name(name) {
            return None;
        }
        return Some(Request {
            action,
            uuid: uuid.to_owned(),
            name: Some(name.to_owned()),
        });
    }
    if rest.is_empty() || rest.contains(' ') {
        return None;
    }
    Some(Request {
        action,
        uuid: rest.to_owned(),
        name: None,
    })
}

fn finish_requests(state_dir: &Path) {
    let path = state_dir.join(REQUEST_FILE);
    if let Err(e) = std::fs::remove_file(&path) {
        tracing::warn!("{} not removed: {e}", path.display());
    }
}

pub async fn run(
    gamestream: GameStream,
    process: Arc<Mutex<ProcessRunner>>,
    state_dir: std::path::PathBuf,
    shutdown: CancellationToken,
) {
    let mut ticker = tokio::time::interval(POLL_INTERVAL);
    loop {
        tokio::select! {
            () = shutdown.cancelled() => return,
            _ = ticker.tick() => {}
        }
        let Some(requests) = read_requests(&state_dir) else {
            continue;
        };
        for request in &requests {
            apply_live(&gamestream, &process, request).await;
        }
        finish_requests(&state_dir);
    }
}

async fn apply_live(
    gamestream: &GameStream,
    process: &Arc<Mutex<ProcessRunner>>,
    request: &Request,
) {
    let uuid = request.uuid.as_str();
    let changed = match request.action {
        ClientAction::Enable => set_enabled(gamestream, process, uuid, true).await,
        ClientAction::Disable => set_enabled(gamestream, process, uuid, false).await,
        ClientAction::Remove => {
            let cert = gamestream.client_cert_by_uuid(uuid);
            let removed = gamestream.unpair_client(uuid);
            if removed {
                end_sessions(gamestream, process, &cert).await;
            }
            removed
        }
        ClientAction::Rename => request
            .name
            .as_deref()
            .is_some_and(|name| gamestream.rename_client(uuid, name)),
    };
    tracing::info!(
        action = request.action.word(),
        uuid,
        changed,
        "client request"
    );
}

async fn set_enabled(
    gamestream: &GameStream,
    process: &Arc<Mutex<ProcessRunner>>,
    uuid: &str,
    enabled: bool,
) -> bool {
    let changed = gamestream.set_client_enabled(uuid, enabled);
    if changed && !enabled {
        let cert = gamestream.client_cert_by_uuid(uuid);
        end_sessions(gamestream, process, &cert).await;
    }
    changed
}

async fn end_sessions(gamestream: &GameStream, process: &Arc<Mutex<ProcessRunner>>, cert: &str) {
    if cert.is_empty() || gamestream.session_count_by_cert(cert).await == 0 {
        return;
    }
    gamestream.terminate_sessions_by_cert(cert).await;
    if gamestream.session_count().await == 0 {
        tokio::task::block_in_place(|| {
            let mut process = lock(process);
            if process.running() > 0 {
                process.terminate();
            }
        });
    }
}

fn apply_stopped(state_dir: &Path, request: &Request) -> bool {
    let store = ClientStore::open(Some(state_dir.join(STATE_FILE_NAME)));
    match request.action {
        ClientAction::Enable => store.set_client_enabled(&request.uuid, true),
        ClientAction::Disable => store.set_client_enabled(&request.uuid, false),
        ClientAction::Remove => store.unpair_client(&request.uuid),
        ClientAction::Rename => request
            .name
            .as_deref()
            .is_some_and(|name| store.rename_client(&request.uuid, name)),
    }
}

async fn wait_until_taken(state_dir: &Path, wait: Duration) -> bool {
    let path = state_dir.join(REQUEST_FILE);
    let deadline = Instant::now() + wait;
    while path.exists() {
        if Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(ANSWER_CHECK_INTERVAL).await;
    }
    true
}

fn checked_name(action: ClientAction, name: Option<&str>) -> Result<Option<String>> {
    match (action, name.map(str::trim)) {
        (ClientAction::Rename, Some(name)) if is_valid_pairing_name(name) => {
            Ok(Some(name.to_owned()))
        }
        (ClientAction::Rename, _) => {
            bail!(
                "`clients rename <client> <name>`: the name is 1 to {MAX_PAIRING_CLIENT_NAME_SIZE} bytes"
            )
        }
        (_, None) => Ok(None),
        (_, Some(_)) => bail!("only `rename` takes a name"),
    }
}

pub async fn request(
    state_dir: &Path,
    action: ClientAction,
    selector: &str,
    name: Option<&str>,
    host_running: bool,
) -> Result<String> {
    request_within(state_dir, action, selector, name, host_running, ANSWER_WAIT).await
}

async fn request_within(
    state_dir: &Path,
    action: ClientAction,
    selector: &str,
    name: Option<&str>,
    host_running: bool,
    wait: Duration,
) -> Result<String> {
    let name = checked_name(action, name)?;
    let store = status::identity(state_dir)?;
    let client = resolve(&store.clients(), selector)?;
    let renamed_to_same = name.as_deref() == Some(client.name.as_str());
    let request = Request {
        action,
        uuid: client.uuid.clone(),
        name,
    };
    if host_running {
        write_request(state_dir, &request)?;
        if !wait_until_taken(state_dir, wait).await {
            bail!(
                "the running host did not take the request within {} s, it stays queued in {}",
                wait.as_secs(),
                state_dir.join(REQUEST_FILE).display()
            );
        }
    } else if !apply_stopped(state_dir, &request) && !renamed_to_same {
        bail!("{} was not changed", client.uuid);
    }
    let after = status::identity(state_dir)?.clients();
    let entry = after.iter().find(|entry| entry.uuid == client.uuid);
    let state = match entry {
        Some(entry) if entry.enabled => "enabled",
        Some(_) => "disabled",
        None => "removed",
    };
    let shown_name = entry.map_or(client.name.as_str(), |entry| entry.name.as_str());
    Ok(format!("{}  {state}  {shown_name}", client.uuid))
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use meta_deck_gamestream::GameStreamConfig;
    use meta_deck_winsys::apps::AppList;

    use super::*;
    use crate::test_support::QuietHost;

    const FIRST: &str = "A1B2C3D4-0000-4000-8000-000000000001";
    const SECOND: &str = "A1FFC3D4-0000-4000-8000-000000000002";
    const HOST_UNIQUE_ID: &str = "0A1B2C3D-0000-4000-8000-00000000000A";

    fn client(uuid: &str, name: &str) -> ClientInfo {
        ClientInfo {
            name: name.to_owned(),
            uuid: uuid.to_owned(),
            enabled: true,
        }
    }

    fn state_dir() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let state = serde_json::json!({
            "root": {
                "uniqueid": HOST_UNIQUE_ID,
                "named_devices": [
                    {"name": "roth", "cert": "first", "uuid": FIRST, "enabled": "true"},
                    {"name": "roth", "cert": "second", "uuid": SECOND, "enabled": "true"},
                ]
            }
        });
        std::fs::write(dir.path().join(STATE_FILE_NAME), state.to_string()).expect("state");
        dir
    }

    #[test]
    fn a_client_is_named_by_uuid_a_uuid_prefix_or_a_unique_name() {
        let clients = [client(FIRST, "roth"), client(SECOND, "Tablet")];
        assert_eq!(
            resolve(&clients, &FIRST.to_lowercase()).expect("uuid").uuid,
            FIRST
        );
        assert_eq!(resolve(&clients, "a1ff").expect("prefix").uuid, SECOND);
        assert_eq!(resolve(&clients, "Tablet").expect("name").uuid, SECOND);
        assert!(resolve(&clients, "A1").is_err());
        assert!(resolve(&clients, "nobody").is_err());
        assert!(resolve(&clients, " ").is_err());
    }

    #[test]
    fn a_name_shared_by_two_clients_is_refused() {
        let clients = [client(FIRST, "roth"), client(SECOND, "roth")];
        let error = resolve(&clients, "roth").expect_err("ambiguous");
        assert!(error.to_string().contains(SECOND), "{error}");
    }

    #[test]
    fn a_request_file_is_read_until_the_host_finished_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert_eq!(read_requests(dir.path()), None);
        let request = Request {
            action: ClientAction::Disable,
            uuid: FIRST.to_owned(),
            name: None,
        };
        write_request(dir.path(), &request).expect("write");
        assert_eq!(read_requests(dir.path()), Some(vec![request]));
        finish_requests(dir.path());
        assert_eq!(read_requests(dir.path()), None);
        std::fs::write(dir.path().join(REQUEST_FILE), "forget all\n\n").expect("write");
        assert_eq!(read_requests(dir.path()), Some(Vec::new()));
    }

    #[tokio::test]
    async fn without_a_running_host_the_state_file_is_changed_directly() {
        let dir = state_dir();
        let line = request(dir.path(), ClientAction::Disable, "a1b2", None, false)
            .await
            .expect("disable");
        assert_eq!(line, format!("{FIRST}  disabled  roth"));
        let clients = status::identity(dir.path()).expect("state").clients();
        assert!(!clients[0].enabled);
        assert!(clients[1].enabled);

        let line = request(dir.path(), ClientAction::Enable, FIRST, None, false)
            .await
            .expect("enable");
        assert_eq!(line, format!("{FIRST}  enabled  roth"));

        let line = request(dir.path(), ClientAction::Remove, FIRST, None, false)
            .await
            .expect("remove");
        assert_eq!(line, format!("{FIRST}  removed  roth"));
        let clients = status::identity(dir.path()).expect("state").clients();
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].uuid, SECOND);
        assert!(!dir.path().join(REQUEST_FILE).exists());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_running_host_applies_a_request_and_removes_the_file() {
        let dir = state_dir();
        let mut config = GameStreamConfig::new(dir.path().to_path_buf());
        config.bind_address = Ipv4Addr::LOCALHOST.into();
        let gamestream = GameStream::new(config, Arc::new(QuietHost)).expect("gamestream");
        let process = Arc::new(Mutex::new(ProcessRunner::new(AppList::default())));
        let shutdown = CancellationToken::new();
        let task = tokio::spawn(run(
            gamestream.clone(),
            process,
            dir.path().to_path_buf(),
            shutdown.clone(),
        ));

        let line = request(dir.path(), ClientAction::Disable, "a1b2", None, true)
            .await
            .expect("disable");
        assert_eq!(line, format!("{FIRST}  disabled  roth"));
        assert!(!gamestream.clients()[0].enabled);
        assert!(gamestream.clients()[1].enabled);

        let line = request(dir.path(), ClientAction::Enable, FIRST, None, true)
            .await
            .expect("enable");
        assert_eq!(line, format!("{FIRST}  enabled  roth"));
        assert!(gamestream.clients()[0].enabled);

        let line = request(
            dir.path(),
            ClientAction::Rename,
            FIRST,
            Some("Example Phone"),
            true,
        )
        .await
        .expect("rename");
        assert_eq!(line, format!("{FIRST}  enabled  Example Phone"));
        assert_eq!(gamestream.clients()[0].name, "Example Phone");

        let line = request(dir.path(), ClientAction::Remove, SECOND, None, true)
            .await
            .expect("remove");
        assert_eq!(line, format!("{SECOND}  removed  roth"));
        assert_eq!(gamestream.clients().len(), 1);

        shutdown.cancel();
        task.await.expect("join");
    }

    #[test]
    fn a_rename_request_carries_a_name_with_spaces() {
        let dir = tempfile::tempdir().expect("tempdir");
        let request = Request {
            action: ClientAction::Rename,
            uuid: FIRST.to_owned(),
            name: Some("Example Headset (work)".to_owned()),
        };
        write_request(dir.path(), &request).expect("write");
        assert_eq!(read_requests(dir.path()), Some(vec![request]));
        assert_eq!(parse_request(&format!("rename {FIRST}")), None);
        assert_eq!(parse_request(&format!("disable {FIRST} extra")), None);
        assert_eq!(
            parse_request(&format!(
                "rename {FIRST} {}",
                "x".repeat(MAX_PAIRING_CLIENT_NAME_SIZE + 1)
            )),
            None
        );
    }

    #[test]
    fn only_rename_takes_a_name_and_the_name_must_fit() {
        assert_eq!(
            checked_name(ClientAction::Rename, Some(" Phone ")).expect("valid"),
            Some("Phone".to_owned())
        );
        assert!(checked_name(ClientAction::Rename, None).is_err());
        assert!(checked_name(ClientAction::Rename, Some("  ")).is_err());
        assert!(checked_name(ClientAction::Disable, Some("Phone")).is_err());
        assert_eq!(
            checked_name(ClientAction::Disable, None).expect("none"),
            None
        );
    }

    #[tokio::test]
    async fn without_a_running_host_a_rename_changes_the_state_file() {
        let dir = state_dir();
        let line = request(
            dir.path(),
            ClientAction::Rename,
            "a1b2",
            Some("Phone"),
            false,
        )
        .await
        .expect("rename");
        assert_eq!(line, format!("{FIRST}  enabled  Phone"));
        let line = request(
            dir.path(),
            ClientAction::Rename,
            FIRST,
            Some("Phone"),
            false,
        )
        .await
        .expect("same name");
        assert_eq!(line, format!("{FIRST}  enabled  Phone"));
        let clients = status::identity(dir.path()).expect("state").clients();
        assert_eq!(clients[0].name, "Phone");
        assert_eq!(clients[1].name, "roth");
    }

    #[tokio::test]
    async fn a_request_nobody_takes_is_reported_and_stays_queued() {
        let dir = state_dir();
        let error = request_within(
            dir.path(),
            ClientAction::Disable,
            FIRST,
            None,
            true,
            ANSWER_CHECK_INTERVAL,
        )
        .await
        .expect_err("no host");
        assert!(error.to_string().contains("stays queued"), "{error}");
        assert_eq!(
            read_requests(dir.path()),
            Some(vec![Request {
                action: ClientAction::Disable,
                uuid: FIRST.to_owned(),
                name: None,
            }])
        );
    }
}
