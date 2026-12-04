use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use tokio::sync::oneshot;

use crate::clients::AuthorizedClient;
use crate::hex;
use crate::host::{AppEntry, LaunchRefusal, LaunchRequest};
use crate::network::{self, EncryptionMode, PORT_HTTP, PORT_HTTPS, RTSP_SETUP_PORT};
use crate::pairing::{PairSession, PendingPairing, RejectReason};
use crate::query::{MissingArgument, QueryArgs};
use crate::server::Shared;
use crate::session::LaunchSession;
use crate::xml::{XmlDocument, XmlNode};

pub const VERSION: &str = "7.1.431.-1";
pub const GFE_VERSION: &str = "3.23.0.74";
pub const PLACEHOLDER_MAC: &str = "00:00:00:00:00:00";
pub const SERVER_BUSY: &str = "SUNSHINE_SERVER_BUSY";
pub const SERVER_FREE: &str = "SUNSHINE_SERVER_FREE";
pub const UNAUTHORIZED_MESSAGE: &str =
    "The client is not authorized. Certificate verification failed.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transport {
    Http,
    Https,
}

impl Transport {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ConnectionInfo {
    pub(crate) transport: Transport,
    pub(crate) remote: SocketAddr,
    pub(crate) local: SocketAddr,
    pub(crate) client: Option<AuthorizedClient>,
}

#[derive(Debug)]
pub(crate) enum Reply {
    Xml(String),
    PairingXml(String),
    NotFound(String),
    Png(Vec<u8>),
    Empty,
    NoMatch,
}

pub(crate) fn unauthorized_reply() -> String {
    let mut tree = XmlDocument::new();
    tree.attribute("status_code", 401);
    tree.attribute("query", "");
    tree.attribute("status_message", UNAUTHORIZED_MESSAGE);
    tree.render()
}

fn not_found() -> Reply {
    Reply::NotFound(XmlDocument::status(404).render())
}

fn empty_tree_reply(error: &MissingArgument) -> Reply {
    tracing::error!(
        "Request handling stopped before a response was built ({error}); replying with an empty document"
    );
    Reply::Xml(XmlDocument::new().render())
}

fn failure(status_code: i32, message: &str) -> XmlDocument {
    let mut tree = XmlDocument::new();
    tree.attribute("status_code", status_code);
    tree.attribute("status_message", message);
    tree
}

impl Shared {
    pub(crate) async fn route(
        &self,
        connection: &ConnectionInfo,
        method: &str,
        path: &str,
        query: &str,
    ) -> Reply {
        if method != "GET" {
            return Reply::NoMatch;
        }
        let args: QueryArgs = QueryArgs::parse(query);
        tracing::debug!(
            "TUNNEL :: {:?}, METHOD :: {method}, DESTINATION :: {path}",
            connection.transport
        );
        let https: bool = connection.transport == Transport::Https;
        match path {
            "/serverinfo" => Reply::Xml(self.serverinfo(connection, &args).render()),
            "/pair" => self.pair(connection, &args).await,
            "/applist" if https => self.applist().await,
            "/appasset" if https => self.appasset(&args).await,
            "/launch" if https => self.launch(connection, &args).await,
            "/resume" if https => self.resume(connection, &args).await,
            "/cancel" if https => self.cancel().await,
            "/metaremote-clipboard" if https => self.clipboard(&args).await,
            "/metaremote-clipboard-set" if https => self.clipboard_set(&args),
            _ => not_found(),
        }
    }

    fn serverinfo(&self, connection: &ConnectionInfo, args: &QueryArgs) -> XmlDocument {
        let info = self.host.server_info();
        let https: bool = connection.transport == Transport::Https;
        let pair_status: i32 = if https && args.contains("uniqueid") {
            1
        } else {
            0
        };
        let local_ip: IpAddr = connection.local.ip();
        let base_port: u16 = self.config.base_port;

        let mut tree = XmlDocument::new();
        tree.attribute("status_code", 200);
        tree.put("hostname", &info.hostname);
        tree.put("appversion", VERSION);
        tree.put("GfeVersion", GFE_VERSION);
        tree.put("uniqueid", self.clients.unique_id());
        tree.put("HttpsPort", network::map_port(base_port, PORT_HTTPS));
        tree.put("ExternalPort", network::map_port(base_port, PORT_HTTP));
        tree.put("MaxLumaPixelsHEVC", info.video.max_luma_pixels_hevc());

        if https {
            let mac: String = self.host.mac_address(network::normalize_address(local_ip));
            tree.put("mac", mac);
        } else {
            tree.put("mac", PLACEHOLDER_MAC);
        }

        let local_is_plain_v6: bool = match local_ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().is_none(),
            IpAddr::V4(_) => false,
        };
        if local_is_plain_v6 {
            tree.put("LocalIP", "127.0.0.1");
        } else {
            tree.put("LocalIP", network::address_to_string(local_ip));
        }

        tree.put("ServerCodecModeSupport", info.video.codec_mode_flags());

        if let Some(external_ip) = &info.external_ip
            && !external_ip.is_empty()
        {
            tree.put("ExternalIP", external_ip);
        }

        tree.put("PairStatus", pair_status);
        tree.put("currentgame", info.running_app_id);
        tree.put(
            "state",
            if info.running_app_id > 0 {
                SERVER_BUSY
            } else {
                SERVER_FREE
            },
        );
        tree
    }

    async fn pair(&self, connection: &ConnectionInfo, args: &QueryArgs) -> Reply {
        let mut tree = XmlDocument::new();
        let Some(unique_id) = args.find("uniqueid") else {
            tree.attribute("status_code", 400);
            tree.attribute("status_message", "Missing uniqueid parameter");
            return Reply::Xml(tree.render());
        };

        match args.find("phrase") {
            Some("getservercert") => {
                return self
                    .start_pairing_session(connection, args, unique_id)
                    .await;
            }
            Some("pairchallenge") => {
                tree.put("paired", 1);
                tree.attribute("status_code", 200);
                return Reply::Xml(tree.render());
            }
            _ => {}
        }

        let tree: XmlDocument =
            self.pairing
                .handle_phase(unique_id, args, &self.identity, &self.clients);
        Reply::Xml(tree.render())
    }

    async fn start_pairing_session(
        &self,
        connection: &ConnectionInfo,
        args: &QueryArgs,
        unique_id: &str,
    ) -> Reply {
        let client_cert: &str = match args.require("clientcert") {
            Ok(value) => value,
            Err(error) => return empty_tree_reply(&error),
        };
        let salt: &str = match args.require("salt") {
            Ok(value) => value,
            Err(error) => return empty_tree_reply(&error),
        };
        let device_name: &str = match args.require("devicename") {
            Ok(value) => value,
            Err(error) => return empty_tree_reply(&error),
        };
        let client_cert_pem: String =
            String::from_utf8_lossy(&hex::decode_lenient(client_cert)).into_owned();
        let address: String = network::address_to_string(connection.remote.ip());

        let (sender, mut receiver) = oneshot::channel::<String>();
        let session: PairSession = PairSession::new(
            unique_id.to_string(),
            client_cert_pem,
            salt.to_string(),
            device_name.to_string(),
            address.clone(),
            Some(sender),
        );

        let mut outcome = self.pairing.insert(session);
        let already_exists: bool =
            matches!(&outcome, Err(rejected) if rejected.reason == RejectReason::AlreadyExists);
        if already_exists && self.pairing.evict_abandoned(unique_id) {
            outcome = match outcome {
                Err(rejected) => self.pairing.insert(*rejected.session),
                accepted => accepted,
            };
        }

        let inserted = match outcome {
            Ok(inserted) => inserted,
            Err(rejected) => {
                let mut tree = XmlDocument::new();
                tree.put("paired", 0);
                match rejected.reason {
                    RejectReason::AlreadyExists => {
                        tree.attribute("status_code", 409);
                        tree.attribute(
                            "status_message",
                            "A pairing session with this uniqueid already exists",
                        );
                    }
                    RejectReason::Full => {
                        tree.attribute("status_code", 503);
                        tree.attribute("status_message", "Too many pending pairing sessions");
                    }
                }
                return Reply::Xml(tree.render());
            }
        };

        self.host.pairing_requested(&PendingPairing {
            id: inserted.pairing_id.clone(),
            name: device_name.to_string(),
            address,
        });

        let deadline = tokio::time::Instant::from_std(inserted.expires_at);
        let body = tokio::select! {
            result = &mut receiver => result,
            () = tokio::time::sleep_until(deadline) => {
                self.pairing.expire(std::time::Instant::now());
                receiver.await
            }
        };
        match body {
            Ok(body) => Reply::PairingXml(body),
            Err(_) => Reply::Empty,
        }
    }

    async fn applist(&self) -> Reply {
        let apps: Vec<AppEntry> = self.host.apps().await;
        let hdr_supported: bool = self.host.server_info().video.hdr_supported();
        let mut tree = XmlDocument::status(200);
        for app in &apps {
            tree.push(XmlNode::group(
                "App",
                vec![
                    XmlNode::leaf("IsHdrSupported", i32::from(hdr_supported)),
                    XmlNode::leaf("AppTitle", &app.name),
                    XmlNode::leaf("ID", &app.id),
                ],
            ));
        }
        Reply::Xml(tree.render())
    }

    async fn appasset(&self, args: &QueryArgs) -> Reply {
        let app_id: String = match args.require("appid") {
            Ok(value) => hex::from_view(value).to_string(),
            Err(error) => {
                tracing::error!("Sending an empty /appasset response: {error}");
                return Reply::Empty;
            }
        };
        let apps: Vec<AppEntry> = self.host.apps().await;
        let image_path: &str = apps
            .iter()
            .find(|app| app.id == app_id)
            .map_or("", |app| app.image_path.as_str());
        Reply::Png(self.assets.app_image(image_path))
    }

    fn mandatory_encryption_violation(&self, remote: IpAddr, session: &LaunchSession) -> bool {
        self.encryption_mode_for(remote) == EncryptionMode::Mandatory
            && session.rtsp_cipher.is_none()
    }

    fn make_launch_session(
        &self,
        connection: &ConnectionInfo,
        host_audio: bool,
        args: &QueryArgs,
    ) -> Result<LaunchSession, crate::session::LaunchParseError> {
        let client: AuthorizedClient = connection.client.clone().unwrap_or(AuthorizedClient {
            name: String::new(),
            cert_pem: String::new(),
        });
        LaunchSession::from_query(self.next_session_id(), host_audio, args, &client)
    }

    fn session_url(&self, connection: &ConnectionInfo, session: &LaunchSession) -> String {
        format!(
            "{}{}:{}",
            session.rtsp_url_scheme,
            network::address_to_url_host(connection.local.ip()),
            network::map_port(self.config.base_port, RTSP_SETUP_PORT)
        )
    }

    async fn launch(&self, connection: &ConnectionInfo, args: &QueryArgs) -> Reply {
        let mut tree = XmlDocument::new();
        let required: [&str; 4] = ["rikey", "rikeyid", "localAudioPlayMode", "appid"];
        if required.iter().any(|name| !args.contains(name)) {
            tree.put("resume", 0);
            tree.attribute("status_code", 400);
            tree.attribute("status_message", "Missing a required launch parameter");
            return Reply::Xml(tree.render());
        }

        if self.host.server_info().running_app_id > 0 {
            tree.put("resume", 0);
            tree.attribute("status_code", 400);
            tree.attribute("status_message", "An app is already running on this host");
            return Reply::Xml(tree.render());
        }

        let host_audio: bool = hex::from_view(args.get_or("localAudioPlayMode", "0")) != 0;
        self.host_audio.store(host_audio, Ordering::SeqCst);
        let session: Arc<LaunchSession> =
            match self.make_launch_session(connection, host_audio, args) {
                Ok(session) => Arc::new(session),
                Err(error) => return launch_parse_failure(&error),
            };

        let no_active_sessions: bool = self.sessions.count().await == 0;

        if self.mandatory_encryption_violation(connection.remote.ip(), &session) {
            tracing::error!(
                "Rejecting client that cannot comply with mandatory encryption requirement"
            );
            tree.attribute("status_code", 403);
            tree.attribute(
                "status_message",
                "Encryption is mandatory for this host but unsupported by the client",
            );
            tree.put("gamesession", 0);
            return Reply::Xml(tree.render());
        }

        let request: LaunchRequest = LaunchRequest {
            session: Arc::clone(&session),
            client_address: network::normalize_address(connection.remote.ip()),
            no_active_sessions,
        };
        match self.host.launch(&request).await {
            Ok(()) => {}
            Err(LaunchRefusal::VideoInitFailed) => {
                tree.attribute("status_code", 503);
                tree.attribute(
                    "status_message",
                    "Failed to initialize video capture/encoding. Is a display connected and turned on?",
                );
                tree.put("gamesession", 0);
                return Reply::Xml(tree.render());
            }
            Err(LaunchRefusal::AppStartFailed { status_code }) => {
                tree.attribute("status_code", status_code);
                tree.attribute(
                    "status_message",
                    "Failed to start the specified application",
                );
                tree.put("gamesession", 0);
                return Reply::Xml(tree.render());
            }
        }

        tree.attribute("status_code", 200);
        tree.put("sessionUrl0", self.session_url(connection, &session));
        tree.put("gamesession", 1);
        self.launches.raise(session);
        Reply::Xml(tree.render())
    }

    async fn resume(&self, connection: &ConnectionInfo, args: &QueryArgs) -> Reply {
        let mut tree = XmlDocument::new();
        if self.host.server_info().running_app_id == 0 {
            tree.put("resume", 0);
            tree.attribute("status_code", 503);
            tree.attribute("status_message", "No running app to resume");
            return Reply::Xml(tree.render());
        }

        if !args.contains("rikey") || !args.contains("rikeyid") {
            tree.put("resume", 0);
            tree.attribute("status_code", 400);
            tree.attribute("status_message", "Missing a required resume parameter");
            return Reply::Xml(tree.render());
        }

        let no_active_sessions: bool = self.sessions.count().await == 0;
        if no_active_sessions && let Some(mode) = args.find("localAudioPlayMode") {
            self.host_audio
                .store(hex::from_view(mode) != 0, Ordering::SeqCst);
        }
        let host_audio: bool = self.host_audio.load(Ordering::SeqCst);
        let session: Arc<LaunchSession> =
            match self.make_launch_session(connection, host_audio, args) {
                Ok(session) => Arc::new(session),
                Err(error) => return launch_parse_failure(&error),
            };

        if self.mandatory_encryption_violation(connection.remote.ip(), &session) {
            tracing::error!(
                "Rejecting client that cannot comply with mandatory encryption requirement"
            );
            tree.attribute("status_code", 403);
            tree.attribute(
                "status_message",
                "Encryption is mandatory for this host but unsupported by the client",
            );
            tree.put("gamesession", 0);
            return Reply::Xml(tree.render());
        }

        let request: LaunchRequest = LaunchRequest {
            session: Arc::clone(&session),
            client_address: network::normalize_address(connection.remote.ip()),
            no_active_sessions,
        };
        if self.host.resume(&request).await.is_err() {
            tree.put("resume", 0);
            tree.attribute("status_code", 503);
            tree.attribute(
                "status_message",
                "Failed to initialize video capture/encoding. Is a display connected and turned on?",
            );
            return Reply::Xml(tree.render());
        }

        tree.attribute("status_code", 200);
        tree.put("sessionUrl0", self.session_url(connection, &session));
        tree.put("resume", 1);
        self.launches.raise(session);
        Reply::Xml(tree.render())
    }

    async fn cancel(&self) -> Reply {
        let mut tree = XmlDocument::new();
        tree.put("cancel", 1);
        tree.attribute("status_code", 200);
        self.sessions.clear(crate::session::ClearScope::All).await;
        self.host.cancel().await;
        Reply::Xml(tree.render())
    }
}

impl Shared {
    fn clipboard_set(&self, args: &QueryArgs) -> Reply {
        let Some(encoded) = args.find("text") else {
            return Reply::Xml(failure(400, "Missing text").render());
        };
        let Some(bytes) = hex::decode_strict(encoded) else {
            return Reply::Xml(failure(400, "text is not hex").render());
        };
        let Ok(text) = String::from_utf8(bytes) else {
            tracing::error!("ClipboardEvent: data is not UTF-8 encoded.");
            return Reply::Xml(failure(400, "text is not UTF-8").render());
        };
        match self.host.inject_clipboard(text) {
            None => Reply::Xml(failure(503, "Clipboard is not available").render()),
            Some(false) => Reply::Xml(failure(500, "Clipboard injection failed").render()),
            Some(true) => {
                let mut tree = XmlDocument::new();
                tree.attribute("status_code", 200);
                Reply::Xml(tree.render())
            }
        }
    }

    async fn clipboard(&self, args: &QueryArgs) -> Reply {
        let Some(feed) = self.host.clipboard() else {
            return Reply::Xml(failure(503, "Clipboard is not available").render());
        };
        let client_seq: u64 = args
            .find("seq")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        let reply = crate::clipboard::wait_for_reply(
            feed.subscribe(),
            client_seq,
            crate::clipboard::CLIPBOARD_WAIT,
        )
        .await;
        let mut tree = XmlDocument::new();
        tree.attribute("status_code", 200);
        match reply {
            crate::clipboard::ClipboardReply::Changed { seq, text } => {
                tree.put("seq", seq);
                tree.put("changed", 1);
                tree.put("text", hex::encode_upper(text.as_bytes()));
            }
            crate::clipboard::ClipboardReply::Baseline { seq }
            | crate::clipboard::ClipboardReply::Unchanged { seq } => {
                tree.put("seq", seq);
                tree.put("changed", 0);
            }
        }
        Reply::Xml(tree.render())
    }
}

fn launch_parse_failure(error: &crate::session::LaunchParseError) -> Reply {
    match error {
        crate::session::LaunchParseError::Missing(missing) => empty_tree_reply(missing),
        crate::session::LaunchParseError::InvalidRiKey(length) => {
            tracing::warn!("Rejecting launch with an unusable rikey of {length} bytes");
            Reply::Xml(failure(400, "Missing a required launch parameter").render())
        }
    }
}
