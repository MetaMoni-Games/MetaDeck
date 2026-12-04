use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;

use thiserror::Error;

use crate::codec::VideoCapabilities;
use crate::pairing::PendingPairing;
use crate::session::LaunchSession;
use crate::stream_config::StreamConfig;

pub type HostFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub hostname: String,
    pub external_ip: Option<String>,
    pub video: VideoCapabilities,
    pub platform_capabilities: u32,
    pub running_app_id: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppEntry {
    pub id: String,
    pub name: String,
    pub image_path: String,
}

#[derive(Debug, Clone)]
pub struct LaunchRequest {
    pub session: Arc<LaunchSession>,
    pub client_address: IpAddr,
    pub no_active_sessions: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchRefusal {
    VideoInitFailed,
    AppStartFailed { status_code: i32 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoInitFailed;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Stopped,
    Stopping,
    Starting,
    Running,
}

pub trait StreamSession: Send + Sync {
    fn state(&self) -> SessionState;
    fn client_cert(&self) -> &str;
    fn stop(&self) -> HostFuture<'_, ()>;
}

#[derive(Debug, Clone)]
pub struct StreamStartRequest {
    pub config: StreamConfig,
    pub launch_session: Arc<LaunchSession>,
    pub client_address: IpAddr,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct StreamStartError(pub String);

pub trait GameStreamHost: Send + Sync + 'static {
    fn server_info(&self) -> ServerInfo;

    fn mac_address(&self, local_address: IpAddr) -> String;

    fn apps(&self) -> HostFuture<'_, Vec<AppEntry>>;

    fn launch<'a>(
        &'a self,
        request: &'a LaunchRequest,
    ) -> HostFuture<'a, Result<(), LaunchRefusal>>;

    fn resume<'a>(
        &'a self,
        request: &'a LaunchRequest,
    ) -> HostFuture<'a, Result<(), VideoInitFailed>>;

    fn cancel(&self) -> HostFuture<'_, ()>;

    fn start_stream(
        &self,
        request: StreamStartRequest,
    ) -> HostFuture<'_, Result<Arc<dyn StreamSession>, StreamStartError>>;

    fn pairing_requested(&self, _pending: &PendingPairing) {}

    fn clipboard(&self) -> Option<crate::clipboard::ClipboardFeed> {
        None
    }

    fn inject_clipboard(&self, _text: String) -> Option<bool> {
        None
    }
}
