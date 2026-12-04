use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use meta_deck_gamestream::clients::ClientStore;
use meta_deck_gamestream::config::STATE_FILE_NAME;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::machine;
use crate::settings::HostConfig;

const SERVERINFO_PATH: &str = "/serverinfo";
const SERVERINFO_TIMEOUT: Duration = Duration::from_secs(3);

pub fn identity(state_dir: &Path) -> Result<ClientStore> {
    let path = state_dir.join(STATE_FILE_NAME);
    ClientStore::read_only(&path).with_context(|| {
        format!(
            "no host identity in {} yet (`serve` creates it)",
            path.display()
        )
    })
}

#[derive(Debug, PartialEq, Eq)]
struct ServerInfo {
    unique_id: String,
    state: String,
    current_game: String,
    external_ip: Option<String>,
}

pub async fn report(state_dir: &Path, config: &HostConfig, app_count: usize) {
    let running = machine::instance_running(&machine::serve_mutex_name(state_dir));
    println!(
        "host        {}",
        if running {
            "running in this session"
        } else {
            "not running in this session"
        }
    );
    match identity(state_dir) {
        Ok(store) => {
            let clients = store.clients();
            let enabled = clients.iter().filter(|client| client.enabled).count();
            println!("uniqueid    {}", store.unique_id());
            println!("clients     {} paired, {enabled} enabled", clients.len());
        }
        Err(e) => println!("uniqueid    {e:#}"),
    }
    println!("apps        {app_count}");
    match meta_deck_winio::default_render_device_name() {
        Some(name) => println!("audio out   {name} (Windows default)"),
        None => println!("audio out   no default render device"),
    }
    match meta_deck_winio::steam_speakers_device_id() {
        Some(device_id) => println!("virtual sink Steam Streaming Speakers {device_id}"),
        None => println!("virtual sink none (audio stays on the PC speakers while streaming)"),
    }
    let address = config
        .bind_ip()
        .filter(|ip| !ip.is_unspecified())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    let address = SocketAddr::new(address, config.port);
    let url = format!("http://{address}{SERVERINFO_PATH}");
    match fetch_serverinfo(address).await {
        Ok(info) => println!(
            "serverinfo  {url}: {} currentgame {} uniqueid {} ExternalIP {}",
            info.state,
            info.current_game,
            info.unique_id,
            info.external_ip.as_deref().unwrap_or("-")
        ),
        Err(e) => println!("serverinfo  {url}: {e:#}"),
    }
}

async fn fetch_serverinfo(address: SocketAddr) -> Result<ServerInfo> {
    let answer = tokio::time::timeout(SERVERINFO_TIMEOUT, http_get(address, SERVERINFO_PATH))
        .await
        .context("no answer in time")??;
    parse_serverinfo(&answer).context("unexpected serverinfo answer")
}

async fn http_get(address: SocketAddr, path: &str) -> Result<String> {
    let mut stream = TcpStream::connect(address).await.context("no answer")?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .context("send request")?;
    let mut answer = Vec::new();
    stream
        .read_to_end(&mut answer)
        .await
        .context("read answer")?;
    Ok(String::from_utf8_lossy(&answer).into_owned())
}

fn parse_serverinfo(xml: &str) -> Option<ServerInfo> {
    Some(ServerInfo {
        unique_id: xml_value(xml, "uniqueid")?.to_owned(),
        state: xml_value(xml, "state")?.to_owned(),
        current_game: xml_value(xml, "currentgame")?.to_owned(),
        external_ip: xml_value(xml, "ExternalIP").map(str::to_owned),
    })
}

fn xml_value<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&close)?;
    Some(&xml[start..end])
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use meta_deck_gamestream::{GameStream, GameStreamConfig};
    use tokio::net::TcpListener;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::test_support::QuietHost;

    const HOST_UNIQUE_ID: &str = "0A1B2C3D-0000-4000-8000-00000000000A";

    #[test]
    fn serverinfo_fields_are_read_from_the_nvhttp_answer() {
        let xml = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"200\">\
            <hostname>example-host</hostname><uniqueid>{HOST_UNIQUE_ID}</uniqueid>\
            <PairStatus>0</PairStatus><currentgame>0</currentgame>\
            <state>SUNSHINE_SERVER_FREE</state></root>"
        );
        assert_eq!(
            parse_serverinfo(&xml),
            Some(ServerInfo {
                unique_id: HOST_UNIQUE_ID.to_owned(),
                state: "SUNSHINE_SERVER_FREE".to_owned(),
                current_game: "0".to_owned(),
                external_ip: None,
            })
        );
        let advertised = xml.replace(
            "<PairStatus>",
            "<ExternalIP>203.0.113.50</ExternalIP><PairStatus>",
        );
        assert_eq!(
            parse_serverinfo(&advertised).and_then(|info| info.external_ip),
            Some("203.0.113.50".to_owned())
        );
        assert_eq!(parse_serverinfo("<root status_code=\"401\"/>"), None);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn serverinfo_is_fetched_from_a_serving_host() {
        let state = tempfile::tempdir().expect("tempdir");
        let mut config = GameStreamConfig::new(state.path().to_path_buf());
        config.bind_address = Ipv4Addr::LOCALHOST.into();
        let gamestream = GameStream::new(config, Arc::new(QuietHost)).expect("gamestream");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let shutdown = CancellationToken::new();
        tokio::spawn({
            let gamestream = gamestream.clone();
            let shutdown = shutdown.clone();
            async move { gamestream.serve_http(listener, shutdown).await }
        });

        let info = fetch_serverinfo(address).await.expect("serverinfo");
        assert_eq!(info.unique_id, gamestream.unique_id());
        assert_eq!(info.current_game, "0");
        assert_eq!(info.external_ip, None);
        shutdown.cancel();
    }

    #[test]
    fn identity_is_missing_until_serve_created_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(identity(dir.path()).is_err());
        assert!(!dir.path().join(STATE_FILE_NAME).exists());
    }
}
