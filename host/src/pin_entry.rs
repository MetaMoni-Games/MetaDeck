use std::collections::HashSet;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use meta_deck_gamestream::network::{NetworkKind, classify_address};
use meta_deck_gamestream::pairing::{
    MAX_PAIRING_CLIENT_NAME_SIZE, PAIRING_PIN_SIZE, is_valid_pairing_name,
};
use meta_deck_gamestream::{GameStream, PendingPairing};
use meta_deck_winsys::pin_prompt::{
    PinPrompt, PinPromptOutcome, PinPromptRequest, PinPromptVisibility,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio_util::sync::CancellationToken;

pub const PIN_FILE: &str = "pin.txt";
const POLL_INTERVAL: Duration = Duration::from_secs(1);
const MAX_UTF8_BYTES_PER_UTF16_UNIT: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
struct LocalPin {
    pin: String,
    name: Option<String>,
}

type PromptOutcomes = UnboundedSender<(String, PinPromptOutcome)>;

struct OpenPrompt {
    pairing_id: String,
    _window: PinPrompt,
}

#[derive(Debug, Default)]
struct PromptQueue {
    unanswered: HashSet<String>,
    prompted: HashSet<String>,
}

impl PromptQueue {
    fn next(&mut self, pending: &[PendingPairing], prompt_open: bool) -> Option<PendingPairing> {
        self.prompted
            .retain(|id| pending.iter().any(|pairing| &pairing.id == id));
        let target = pending
            .iter()
            .filter(|_| !prompt_open)
            .find(|pairing| {
                self.unanswered.contains(&pairing.id)
                    && !self.prompted.contains(&pairing.id)
                    && asks_on_this_pc(&pairing.address)
            })
            .cloned();
        if let Some(target) = &target {
            self.prompted.insert(target.id.clone());
        }
        self.unanswered = pending.iter().map(|pairing| pairing.id.clone()).collect();
        target
    }
}

fn asks_on_this_pc(address: &str) -> bool {
    address
        .parse::<IpAddr>()
        .is_ok_and(|ip| classify_address(ip) != NetworkKind::Wan)
}

fn prompt_request(pending: &PendingPairing) -> PinPromptRequest {
    let name_limit = MAX_PAIRING_CLIENT_NAME_SIZE / MAX_UTF8_BYTES_PER_UTF16_UNIT;
    PinPromptRequest {
        device_name: pending.name.clone(),
        address: pending.address.clone(),
        pin_length: u32::try_from(PAIRING_PIN_SIZE).expect("a few digits"),
        name_limit: u32::try_from(name_limit).expect("a short name"),
    }
}

pub struct PinEntry {
    gamestream: GameStream,
    state_dir: PathBuf,
    prompts: PromptQueue,
    open_prompt: Option<OpenPrompt>,
    prompt_visibility: PinPromptVisibility,
}

impl PinEntry {
    pub fn new(
        gamestream: GameStream,
        state_dir: PathBuf,
        prompt_visibility: PinPromptVisibility,
    ) -> Self {
        Self {
            gamestream,
            state_dir,
            prompts: PromptQueue::default(),
            open_prompt: None,
            prompt_visibility,
        }
    }

    pub async fn run(
        mut self,
        mut events: UnboundedReceiver<PendingPairing>,
        shutdown: CancellationToken,
    ) {
        let (prompt_outcomes, mut outcomes) = unbounded_channel::<(String, PinPromptOutcome)>();
        let mut ticker = tokio::time::interval(POLL_INTERVAL);
        loop {
            tokio::select! {
                () = shutdown.cancelled() => return,
                event = events.recv() => match event {
                    Some(pending) => tracing::info!(
                        name = %pending.name,
                        address = %pending.address,
                        "pairing requested, waiting for the PIN (the prompt on this PC or `meta-deck-host pin`)"
                    ),
                    None => return,
                },
                Some((pairing_id, outcome)) = outcomes.recv() => {
                    self.prompt_finished(&pairing_id, outcome).await;
                }
                _ = ticker.tick() => self.poll(&prompt_outcomes).await,
            }
        }
    }

    async fn poll(&mut self, prompt_outcomes: &PromptOutcomes) {
        self.gamestream.expire_pairings();
        let pending = self.gamestream.pending_pairings();
        if self
            .open_prompt
            .as_ref()
            .is_some_and(|open| !pending.iter().any(|pairing| pairing.id == open.pairing_id))
        {
            self.open_prompt = None;
        }
        if pending.is_empty() {
            self.prompts = PromptQueue::default();
            return;
        }
        if let Some(local) = take_local_pin(&self.state_dir) {
            self.submit(&pending, &local.pin, local.name.as_deref())
                .await;
            return;
        }
        if let Some(target) = self.prompts.next(&pending, self.open_prompt.is_some()) {
            self.ask_on_this_pc(target, prompt_outcomes.clone());
        }
    }

    fn ask_on_this_pc(&mut self, target: PendingPairing, prompt_outcomes: PromptOutcomes) {
        let pairing_id = target.id.clone();
        let opened = PinPrompt::open(
            prompt_request(&target),
            self.prompt_visibility,
            move |outcome| {
                let _ = prompt_outcomes.send((pairing_id, outcome));
            },
        );
        match opened {
            Ok(window) => {
                tracing::info!(
                    name = %target.name,
                    address = %target.address,
                    "no PIN arrived, asking for it on this PC"
                );
                self.open_prompt = Some(OpenPrompt {
                    pairing_id: target.id,
                    _window: window,
                });
            }
            Err(e) => tracing::warn!("the PIN prompt did not start: {e}"),
        }
    }

    async fn prompt_finished(&mut self, pairing_id: &str, outcome: PinPromptOutcome) {
        if self
            .open_prompt
            .as_ref()
            .is_some_and(|open| open.pairing_id == pairing_id)
        {
            self.open_prompt = None;
        }
        match outcome {
            PinPromptOutcome::Entered { pin, name } => {
                let pending = self.gamestream.pending_pairings();
                let Some(target) = pending.iter().find(|pairing| pairing.id == pairing_id) else {
                    tracing::info!("the PIN typed on this PC came after its request was gone");
                    return;
                };
                let typed = name.trim();
                let name = if is_valid_pairing_name(typed) {
                    typed
                } else {
                    &target.name
                };
                self.complete(target, &pin, name).await;
            }
            PinPromptOutcome::Rejected => {
                if self.gamestream.cancel_pairing(pairing_id) {
                    tracing::info!("pairing request cancelled on this PC");
                }
            }
            PinPromptOutcome::Dismissed => tracing::info!(
                "PIN prompt closed without a PIN, the request waits for `meta-deck-host pin` until it expires"
            ),
            PinPromptOutcome::Closed => {}
        }
    }

    async fn submit(&self, pending: &[PendingPairing], pin: &str, client_name: Option<&str>) {
        let target = client_name
            .and_then(|name| pending.iter().find(|p| p.name == name))
            .or_else(|| pending.first());
        let Some(target) = target else {
            return;
        };
        let name = client_name
            .filter(|n| !n.is_empty())
            .unwrap_or(&target.name);
        self.complete(target, pin, name).await;
    }

    async fn complete(&self, target: &PendingPairing, pin: &str, name: &str) {
        tracing::info!(name = %name, "PIN received, completing the pairing");
        if self.gamestream.pin(&target.id, pin, name).await {
            tracing::info!(name = %name, "client paired");
        } else {
            tracing::warn!(name = %name, "pairing failed (wrong PIN or the client gave up)");
        }
    }
}

pub fn write_local_pin(state_dir: &Path, pin: &str, name: Option<&str>) -> anyhow::Result<()> {
    std::fs::create_dir_all(state_dir)?;
    let mut text = pin.trim().to_owned();
    if let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) {
        text.push('\n');
        text.push_str(name);
    }
    std::fs::write(state_dir.join(PIN_FILE), text)?;
    Ok(())
}

fn take_local_pin(state_dir: &Path) -> Option<LocalPin> {
    let path = state_dir.join(PIN_FILE);
    let text = std::fs::read_to_string(&path).ok()?;
    if let Err(e) = std::fs::remove_file(&path) {
        tracing::warn!("{} not removed: {e}", path.display());
    }
    let mut lines = text.lines().map(str::trim);
    let pin = lines.next().filter(|pin| !pin.is_empty())?.to_owned();
    let name = lines
        .next()
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    Some(LocalPin { pin, name })
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;
    use std::sync::Arc;
    use std::time::Instant;

    use meta_deck_gamestream::{GameStreamConfig, hex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    use super::*;
    use crate::test_support::QuietHost;

    const PROMPT_WAIT: Duration = Duration::from_secs(30);
    const SHORT_PING_TIMEOUT: Duration = Duration::from_millis(200);
    const LAN_ADDRESS: &str = "10.0.0.17";
    const INTERNET_ADDRESS: &str = "203.0.113.95";

    struct TestHost {
        _state: tempfile::TempDir,
        gamestream: GameStream,
        entry: PinEntry,
        port: u16,
        shutdown: CancellationToken,
    }

    async fn test_host() -> TestHost {
        let state = tempfile::tempdir().expect("tempdir");
        let mut config = GameStreamConfig::new(state.path().to_path_buf());
        config.bind_address = Ipv4Addr::LOCALHOST.into();
        config.stream.ping_timeout = SHORT_PING_TIMEOUT;
        let gamestream = GameStream::new(config, Arc::new(QuietHost)).expect("gamestream");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bind");
        let port = listener.local_addr().expect("address").port();
        let shutdown = CancellationToken::new();
        tokio::spawn({
            let gamestream = gamestream.clone();
            let shutdown = shutdown.clone();
            async move { gamestream.serve_http(listener, shutdown).await }
        });
        let entry = PinEntry::new(
            gamestream.clone(),
            state.path().to_path_buf(),
            PinPromptVisibility::Hidden,
        );
        TestHost {
            _state: state,
            gamestream,
            entry,
            port,
            shutdown,
        }
    }

    async fn request_pairing(port: u16) -> String {
        let certificate = hex::encode_upper(b"a certificate the first phase does not parse");
        let request = format!(
            "GET /pair?uniqueid=0123456789ABCDEF&devicename=roth&updateState=1&phrase=getservercert\
             &salt=ff5dc6eda99339a8a0793e216c4257c4&clientcert={certificate} HTTP/1.1\r\n\
             Host: localhost\r\nConnection: close\r\n\r\n"
        );
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
            .await
            .expect("connect");
        stream.write_all(request.as_bytes()).await.expect("write");
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.expect("read");
        String::from_utf8_lossy(&response).into_owned()
    }

    async fn wait_for_request(gamestream: &GameStream) -> PendingPairing {
        let deadline = Instant::now() + PROMPT_WAIT;
        loop {
            if let Some(pending) = gamestream.pending_pairings().into_iter().next() {
                return pending;
            }
            assert!(Instant::now() < deadline, "no pairing request arrived");
            tokio::task::yield_now().await;
        }
    }

    async fn open_prompt_after_two_polls(
        host: &mut TestHost,
        outcomes: &PromptOutcomes,
    ) -> PendingPairing {
        let pending = wait_for_request(&host.gamestream).await;
        host.entry.poll(outcomes).await;
        assert!(host.entry.open_prompt.is_none());
        host.entry.poll(outcomes).await;
        let open = host.entry.open_prompt.as_ref().expect("a prompt");
        assert_eq!(open.pairing_id, pending.id);
        pending
    }

    async fn enter(host: &TestHost, pin: &str, name: &str) {
        let open = host.entry.open_prompt.as_ref().expect("a prompt");
        let deadline = Instant::now() + PROMPT_WAIT;
        while !open._window.enter(pin, name) {
            assert!(Instant::now() < deadline, "the prompt window did not open");
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_request_from_this_pc_is_answered_with_the_pin_typed_into_the_prompt() {
        let mut host = test_host().await;
        let (outcomes, mut finished) = unbounded_channel();
        let response = tokio::spawn(request_pairing(host.port));
        let pending = open_prompt_after_two_polls(&mut host, &outcomes).await;
        host.entry.poll(&outcomes).await;
        assert!(host.entry.open_prompt.is_some());

        enter(&host, "6727", " Phone ").await;
        let (pairing_id, outcome) = tokio::time::timeout(PROMPT_WAIT, finished.recv())
            .await
            .expect("an outcome")
            .expect("the prompt thread");
        assert_eq!(pairing_id, pending.id);
        assert_eq!(
            outcome,
            PinPromptOutcome::Entered {
                pin: "6727".to_owned(),
                name: " Phone ".to_owned(),
            }
        );
        host.entry.prompt_finished(&pairing_id, outcome).await;
        assert!(host.entry.open_prompt.is_none());

        let response = tokio::time::timeout(PROMPT_WAIT, response)
            .await
            .expect("an answer")
            .expect("join");
        assert!(response.contains("<paired>1</paired>"), "{response}");
        assert!(response.contains("<plaincert>"), "{response}");
        assert!(host.gamestream.pending_pairings().is_empty());
        host.shutdown.cancel();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_other_button_cancels_the_request_and_a_pin_file_closes_the_prompt() {
        let mut host = test_host().await;
        let (outcomes, mut finished) = unbounded_channel();
        let response = tokio::spawn(request_pairing(host.port));
        let pending = open_prompt_after_two_polls(&mut host, &outcomes).await;
        host.entry
            .prompt_finished(&pending.id, PinPromptOutcome::Rejected)
            .await;
        assert!(host.entry.open_prompt.is_none());
        let response = tokio::time::timeout(PROMPT_WAIT, response)
            .await
            .expect("an answer")
            .expect("join");
        assert!(
            response.contains("Pairing request cancelled by operator"),
            "{response}"
        );
        assert_eq!(
            tokio::time::timeout(PROMPT_WAIT, finished.recv())
                .await
                .expect("an outcome")
                .expect("the prompt thread"),
            (pending.id.clone(), PinPromptOutcome::Closed)
        );
        host.entry.poll(&outcomes).await;

        let response = tokio::spawn(request_pairing(host.port));
        let pending = open_prompt_after_two_polls(&mut host, &outcomes).await;
        write_local_pin(&host.entry.state_dir, "4711", Some("Tablet")).expect("pin file");
        host.entry.poll(&outcomes).await;
        let response = tokio::time::timeout(PROMPT_WAIT, response)
            .await
            .expect("an answer")
            .expect("join");
        assert!(response.contains("<paired>1</paired>"), "{response}");
        host.entry.poll(&outcomes).await;
        assert!(host.entry.open_prompt.is_none());
        assert_eq!(
            tokio::time::timeout(PROMPT_WAIT, finished.recv())
                .await
                .expect("an outcome")
                .expect("the prompt thread"),
            (pending.id, PinPromptOutcome::Closed)
        );
        host.shutdown.cancel();
    }

    fn pending(id: &str, address: &str) -> PendingPairing {
        PendingPairing {
            id: id.to_owned(),
            name: "roth".to_owned(),
            address: address.to_owned(),
        }
    }

    #[test]
    fn local_pin_is_taken_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_local_pin(dir.path(), " 1234\n", None).expect("write");
        let taken = take_local_pin(dir.path()).expect("pin");
        assert_eq!(taken.pin, "1234");
        assert_eq!(taken.name, None);
        assert_eq!(take_local_pin(dir.path()), None);
    }

    #[test]
    fn local_pin_carries_the_client_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_local_pin(dir.path(), "6727", Some(" Phone ")).expect("write");
        assert_eq!(
            take_local_pin(dir.path()),
            Some(LocalPin {
                pin: "6727".to_owned(),
                name: Some("Phone".to_owned()),
            })
        );
        write_local_pin(dir.path(), "6727", Some("  ")).expect("write");
        assert_eq!(take_local_pin(dir.path()).expect("pin").name, None);
    }

    #[test]
    fn a_pin_file_without_a_pin_is_dropped() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join(PIN_FILE), "\n\n").expect("write");
        assert_eq!(take_local_pin(dir.path()), None);
        assert!(!dir.path().join(PIN_FILE).exists());
    }

    #[test]
    fn the_prompt_waits_for_a_second_unanswered_poll() {
        let mut queue = PromptQueue::default();
        let waiting = [pending("a", LAN_ADDRESS)];
        assert_eq!(queue.next(&waiting, false), None);
        assert_eq!(queue.next(&waiting, false), Some(waiting[0].clone()));
        assert_eq!(queue.next(&waiting, false), None);
    }

    #[test]
    fn a_request_is_asked_once_and_one_at_a_time() {
        let mut queue = PromptQueue::default();
        let waiting = [pending("a", LAN_ADDRESS), pending("b", "127.0.0.1")];
        assert_eq!(queue.next(&waiting, false), None);
        assert_eq!(queue.next(&waiting, false), Some(waiting[0].clone()));
        assert_eq!(queue.next(&waiting, true), None);
        assert_eq!(queue.next(&waiting, false), Some(waiting[1].clone()));
        assert_eq!(queue.next(&waiting, false), None);
    }

    #[test]
    fn requests_from_the_internet_are_not_asked_on_this_pc() {
        let mut queue = PromptQueue::default();
        let waiting = [
            pending("a", INTERNET_ADDRESS),
            pending("b", "not an address"),
        ];
        assert_eq!(queue.next(&waiting, false), None);
        assert_eq!(queue.next(&waiting, false), None);
        assert!(asks_on_this_pc("127.0.0.1"));
        assert!(asks_on_this_pc(LAN_ADDRESS));
        assert!(!asks_on_this_pc(INTERNET_ADDRESS));
        assert!(!asks_on_this_pc(""));
    }

    #[test]
    fn a_request_that_left_can_be_asked_again_under_a_new_id() {
        let mut queue = PromptQueue::default();
        let first = [pending("a", LAN_ADDRESS)];
        queue.next(&first, false);
        assert!(queue.next(&first, false).is_some());
        assert_eq!(queue.next(&[], false), None);
        let second = [pending("b", LAN_ADDRESS)];
        assert_eq!(queue.next(&second, false), None);
        assert_eq!(queue.next(&second, false), Some(second[0].clone()));
    }

    #[test]
    fn the_prompt_takes_the_pin_size_and_a_name_that_fits_in_utf8() {
        let request = prompt_request(&pending("a", LAN_ADDRESS));
        assert_eq!(request.pin_length, 4);
        assert_eq!(request.name_limit, 42);
        let longest = "\u{d55c}".repeat(request.name_limit as usize);
        assert!(is_valid_pairing_name(&longest));
        assert_eq!(request.device_name, "roth");
        assert_eq!(request.address, LAN_ADDRESS);
    }
}
