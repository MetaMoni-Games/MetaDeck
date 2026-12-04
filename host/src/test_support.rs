use std::net::IpAddr;
use std::sync::Arc;

use meta_deck_gamestream::{
    AppEntry, GameStreamHost, HostFuture, LaunchRefusal, LaunchRequest, ServerInfo, StreamSession,
    StreamStartError, StreamStartRequest, VideoInitFailed,
};

pub struct QuietHost;

impl GameStreamHost for QuietHost {
    fn server_info(&self) -> ServerInfo {
        ServerInfo::default()
    }

    fn mac_address(&self, _local_address: IpAddr) -> String {
        String::new()
    }

    fn apps(&self) -> HostFuture<'_, Vec<AppEntry>> {
        Box::pin(async { Vec::new() })
    }

    fn launch<'a>(
        &'a self,
        _request: &'a LaunchRequest,
    ) -> HostFuture<'a, Result<(), LaunchRefusal>> {
        Box::pin(async { Err(LaunchRefusal::VideoInitFailed) })
    }

    fn resume<'a>(
        &'a self,
        _request: &'a LaunchRequest,
    ) -> HostFuture<'a, Result<(), VideoInitFailed>> {
        Box::pin(async { Err(VideoInitFailed) })
    }

    fn cancel(&self) -> HostFuture<'_, ()> {
        Box::pin(async {})
    }

    fn start_stream(
        &self,
        _request: StreamStartRequest,
    ) -> HostFuture<'_, Result<Arc<dyn StreamSession>, StreamStartError>> {
        Box::pin(async { Err(StreamStartError("no stream in this test".to_owned())) })
    }
}
