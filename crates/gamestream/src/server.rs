use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::assets::AssetStore;
use crate::clients::{ClientInfo, ClientStore};
use crate::config::{GameStreamConfig, StatePersistence};
use crate::crypto;
use crate::error::{GameStreamError, Result};
use crate::hex;
use crate::host::GameStreamHost;
use crate::http_server;
use crate::identity::ServerIdentity;
use crate::network::{self, EncryptionMode, NetworkKind, PORT_HTTP, PORT_HTTPS, RTSP_SETUP_PORT};
use crate::pairing::{PairingRegistry, PendingPairing};
use crate::rtsp;
use crate::session::{ClearScope, LaunchSlot, SessionRegistry};

pub(crate) struct Shared {
    pub(crate) config: GameStreamConfig,
    pub(crate) host: Arc<dyn GameStreamHost>,
    pub(crate) identity: ServerIdentity,
    pub(crate) clients: ClientStore,
    pub(crate) pairing: PairingRegistry,
    pub(crate) launches: LaunchSlot,
    pub(crate) sessions: SessionRegistry,
    pub(crate) assets: AssetStore,
    pub(crate) session_id_counter: AtomicU32,
    pub(crate) host_audio: AtomicBool,
}

impl Shared {
    pub(crate) fn encryption_mode_for(&self, address: IpAddr) -> EncryptionMode {
        match network::classify_address(address) {
            NetworkKind::Pc | NetworkKind::Lan => self.config.stream.lan_encryption_mode,
            NetworkKind::Wan => self.config.stream.wan_encryption_mode,
        }
    }

    pub(crate) fn next_session_id(&self) -> u32 {
        self.session_id_counter.fetch_add(1, Ordering::SeqCst) + 1
    }
}

#[derive(Clone)]
pub struct GameStream {
    shared: Arc<Shared>,
}

async fn bind(address: IpAddr, port: u16) -> Result<TcpListener> {
    let endpoint: SocketAddr = SocketAddr::new(address, port);
    TcpListener::bind(endpoint).await.map_err(|error| {
        tracing::error!("Couldn't bind to {endpoint}: {error}");
        GameStreamError::Socket(error)
    })
}

impl GameStream {
    pub fn new(config: GameStreamConfig, host: Arc<dyn GameStreamHost>) -> Result<Self> {
        let identity: ServerIdentity = ServerIdentity::load_or_create(&config)?;
        let state_path = match config.persistence {
            StatePersistence::Persistent => Some(config.state_file()),
            StatePersistence::Fresh => None,
        };
        let clients: ClientStore = ClientStore::open(state_path);
        let launches: LaunchSlot = LaunchSlot::new(config.stream.ping_timeout);
        let assets: AssetStore = AssetStore::new(config.assets_dir.clone());
        Ok(Self {
            shared: Arc::new(Shared {
                config,
                host,
                identity,
                clients,
                pairing: PairingRegistry::new(),
                launches,
                sessions: SessionRegistry::new(),
                assets,
                session_id_counter: AtomicU32::new(0),
                host_audio: AtomicBool::new(false),
            }),
        })
    }

    pub fn config(&self) -> &GameStreamConfig {
        &self.shared.config
    }

    pub fn unique_id(&self) -> String {
        self.shared.clients.unique_id()
    }

    pub fn server_certificate_pem(&self) -> &str {
        &self.shared.identity.certificate_pem
    }

    pub fn server_certificate_fingerprint(&self) -> String {
        let digest: crypto::Sha256Digest = crypto::hash(self.shared.identity.certificate.der());
        hex::encode_upper(&digest)
    }

    pub fn http_port(&self) -> u16 {
        network::map_port(self.shared.config.base_port, PORT_HTTP)
    }

    pub fn https_port(&self) -> u16 {
        network::map_port(self.shared.config.base_port, PORT_HTTPS)
    }

    pub fn rtsp_port(&self) -> u16 {
        network::map_port(self.shared.config.base_port, RTSP_SETUP_PORT)
    }

    pub async fn serve(&self, shutdown: CancellationToken) -> Result<()> {
        let address: IpAddr = self.shared.config.bind_address;
        let http_listener: TcpListener = bind(address, self.http_port()).await?;
        let https_listener: TcpListener = bind(address, self.https_port()).await?;
        let rtsp_listener: TcpListener = bind(address, self.rtsp_port()).await?;
        tracing::info!(
            "Serving GameStream on {address}: http {}, https {}, rtsp {}",
            self.http_port(),
            self.https_port(),
            self.rtsp_port()
        );
        let (_, https_result, _) = tokio::join!(
            self.serve_http(http_listener, shutdown.clone()),
            self.serve_https(https_listener, shutdown.clone()),
            self.serve_rtsp(rtsp_listener, shutdown.clone()),
        );
        https_result
    }

    pub async fn serve_http(&self, listener: TcpListener, shutdown: CancellationToken) {
        http_server::run_http(Arc::clone(&self.shared), listener, shutdown).await;
    }

    pub async fn serve_https(
        &self,
        listener: TcpListener,
        shutdown: CancellationToken,
    ) -> Result<()> {
        http_server::run_https(Arc::clone(&self.shared), listener, shutdown).await
    }

    pub async fn serve_rtsp(&self, listener: TcpListener, shutdown: CancellationToken) {
        rtsp::run_rtsp(Arc::clone(&self.shared), listener, shutdown).await;
    }

    pub async fn pin(&self, pairing_id: &str, pin: &str, name: &str) -> bool {
        self.shared
            .pairing
            .pin(
                pairing_id,
                pin,
                name,
                &self.shared.identity,
                self.shared.config.stream.ping_timeout,
            )
            .await
    }

    pub fn pending_pairings(&self) -> Vec<PendingPairing> {
        self.shared.pairing.pending()
    }

    pub fn cancel_pairing(&self, pairing_id: &str) -> bool {
        self.shared.pairing.cancel(pairing_id)
    }

    pub fn expire_pairings(&self) {
        self.shared.pairing.expire(Instant::now());
    }

    pub fn clients(&self) -> Vec<ClientInfo> {
        self.shared.clients.clients()
    }

    pub fn unpair_client(&self, uuid: &str) -> bool {
        self.shared.clients.unpair_client(uuid)
    }

    pub fn set_client_enabled(&self, uuid: &str, enabled: bool) -> bool {
        self.shared.clients.set_client_enabled(uuid, enabled)
    }

    pub fn rename_client(&self, uuid: &str, name: &str) -> bool {
        self.shared.clients.rename_client(uuid, name)
    }

    pub fn client_cert_by_uuid(&self, uuid: &str) -> String {
        self.shared.clients.cert_by_uuid(uuid)
    }

    pub fn erase_all_clients(&self) {
        self.shared.clients.erase_all_clients();
    }

    pub fn clear_launch_session(&self, launch_session_id: u32) {
        self.shared.launches.clear(launch_session_id);
    }

    pub async fn session_count(&self) -> usize {
        self.shared.sessions.count().await
    }

    pub async fn session_count_by_cert(&self, cert: &str) -> usize {
        self.shared.sessions.count_by_cert(cert).await
    }

    pub async fn terminate_sessions(&self) {
        self.shared.sessions.clear(ClearScope::All).await;
    }

    pub async fn terminate_sessions_by_cert(&self, cert: &str) {
        self.shared.sessions.clear_by_cert(cert).await;
    }
}
