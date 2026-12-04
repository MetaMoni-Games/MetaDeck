use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::{oneshot, watch};

use crate::clients::ClientStore;
use crate::crypto::{self, Certificate, EcbCipher, Sha256Digest};
use crate::hex;
use crate::identity::ServerIdentity;
use crate::query::QueryArgs;
use crate::xml::XmlDocument;

pub const MAX_PENDING_PAIRING_SESSIONS: usize = 32;
pub const PAIRING_ID_SIZE: usize = 32;
pub const PAIRING_PIN_SIZE: usize = 4;
pub const MAX_PAIRING_CLIENT_NAME_SIZE: usize = 128;
pub const PAIRING_SESSION_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const PAIRING_ID_ALPHABET: &str = "0123456789abcdef";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairPhase {
    NotStarted,
    GetServerCert,
    ClientChallenge,
    ServerChallengeResp,
    ClientPairingSecret,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingPairing {
    pub id: String,
    pub name: String,
    pub address: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    AlreadyExists,
    Full,
}

#[derive(Debug)]
pub struct Inserted {
    pub pairing_id: String,
    pub expires_at: Instant,
}

#[derive(Debug)]
pub struct Rejected {
    pub reason: RejectReason,
    pub session: Box<PairSession>,
}

pub fn is_valid_pairing_id(pairing_id: &str) -> bool {
    pairing_id.len() == PAIRING_ID_SIZE && pairing_id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn is_valid_pairing_pin(pin: &str) -> bool {
    pin.len() == PAIRING_PIN_SIZE && pin.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn is_valid_pairing_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= MAX_PAIRING_CLIENT_NAME_SIZE
}

#[derive(Debug, Default)]
pub struct ClientData {
    pub unique_id: String,
    pub cert: String,
    pub name: String,
}

#[derive(Debug)]
struct PendingPin {
    response: Option<oneshot::Sender<String>>,
    salt: String,
    id: String,
    device_name: String,
    address: String,
    expires_at: Instant,
}

#[derive(Debug)]
pub struct PairSession {
    pub client: ClientData,
    cipher_key: Option<[u8; 16]>,
    client_hash: Vec<u8>,
    server_secret: Vec<u8>,
    server_challenge: Vec<u8>,
    completion: watch::Sender<Option<bool>>,
    completion_id: u64,
    pending: PendingPin,
    last_phase: PairPhase,
    failed: bool,
}

fn next_completion_id() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

fn left_pad_salt(decoded: Vec<u8>) -> [u8; 16] {
    let mut salt: [u8; 16] = [0; 16];
    let used: usize = decoded.len().min(16);
    let start: usize = 16 - used;
    salt[start..].copy_from_slice(&decoded[decoded.len() - used..]);
    salt
}

impl PairSession {
    pub fn new(
        unique_id: String,
        cert_pem: String,
        salt: String,
        device_name: String,
        address: String,
        response: Option<oneshot::Sender<String>>,
    ) -> Self {
        let (completion, _) = watch::channel(None);
        Self {
            client: ClientData {
                unique_id,
                cert: cert_pem,
                name: String::new(),
            },
            cipher_key: None,
            client_hash: Vec::new(),
            server_secret: Vec::new(),
            server_challenge: Vec::new(),
            completion,
            completion_id: next_completion_id(),
            pending: PendingPin {
                response,
                salt,
                id: String::new(),
                device_name,
                address,
                expires_at: Instant::now() + PAIRING_SESSION_TIMEOUT,
            },
            last_phase: PairPhase::NotStarted,
            failed: false,
        }
    }

    pub fn last_phase(&self) -> PairPhase {
        self.last_phase
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn pairing_id(&self) -> &str {
        &self.pending.id
    }

    fn complete_pairing(&self, success: bool) {
        self.completion.send_if_modified(|current| {
            if current.is_some() {
                return false;
            }
            *current = Some(success);
            true
        });
    }

    fn write_pairing_response(&mut self, tree: &XmlDocument) -> bool {
        match self.pending.response.take() {
            Some(sender) => sender.send(tree.render()).is_ok(),
            None => false,
        }
    }

    fn fail_pair(&mut self, tree: &mut XmlDocument, status_message: &str) {
        tree.put("paired", 0);
        tree.attribute("status_code", 400);
        tree.attribute("status_message", status_message);
        self.failed = true;
        self.complete_pairing(false);
    }

    pub fn getservercert(&mut self, tree: &mut XmlDocument, pin: &str, identity: &ServerIdentity) {
        if self.last_phase != PairPhase::NotStarted {
            self.fail_pair(tree, "Out of order call to getservercert");
            return;
        }
        self.last_phase = PairPhase::GetServerCert;

        if self.pending.salt.len() < 32 {
            self.fail_pair(tree, "Salt too short");
            return;
        }

        let salt_view: String =
            String::from_utf8_lossy(&self.pending.salt.as_bytes()[..32]).into_owned();
        let salt: [u8; 16] = left_pad_salt(hex::decode_lenient(&salt_view));
        self.cipher_key = Some(crypto::gen_aes_key(&salt, pin));

        tree.put("paired", 1);
        tree.put(
            "plaincert",
            hex::encode_upper(identity.certificate_pem.as_bytes()),
        );
        tree.attribute("status_code", 200);
    }

    pub fn clientchallenge(
        &mut self,
        tree: &mut XmlDocument,
        challenge: &[u8],
        identity: &ServerIdentity,
    ) {
        if self.last_phase != PairPhase::GetServerCert {
            self.fail_pair(tree, "Out of order call to clientchallenge");
            return;
        }
        self.last_phase = PairPhase::ClientChallenge;

        let Some(key) = self.cipher_key else {
            self.fail_pair(tree, "Cipher key not set");
            return;
        };
        let cipher: EcbCipher = EcbCipher::new(&key);

        let mut decrypted: Vec<u8> = cipher.decrypt(challenge);
        let server_secret: Vec<u8> = crypto::rand_bytes(16);
        decrypted.extend_from_slice(identity.certificate.signature());
        decrypted.extend_from_slice(&server_secret);

        let digest: Sha256Digest = crypto::hash(&decrypted);
        let server_challenge: Vec<u8> = crypto::rand_bytes(16);

        let mut plaintext: Vec<u8> = Vec::with_capacity(digest.len() + server_challenge.len());
        plaintext.extend_from_slice(&digest);
        plaintext.extend_from_slice(&server_challenge);
        let encrypted: Vec<u8> = cipher
            .encrypt(&plaintext)
            .expect("hash plus challenge is block aligned");

        self.server_secret = server_secret;
        self.server_challenge = server_challenge;

        tree.put("paired", 1);
        tree.put("challengeresponse", hex::encode_upper(&encrypted));
        tree.attribute("status_code", 200);
    }

    pub fn serverchallengeresp(
        &mut self,
        tree: &mut XmlDocument,
        encrypted_response: &[u8],
        identity: &ServerIdentity,
    ) {
        if self.last_phase != PairPhase::ClientChallenge {
            self.fail_pair(tree, "Out of order call to serverchallengeresp");
            return;
        }
        self.last_phase = PairPhase::ServerChallengeResp;

        let Some(key) = self.cipher_key else {
            self.fail_pair(tree, "Cipher key or serversecret not set");
            return;
        };
        if self.server_secret.is_empty() {
            self.fail_pair(tree, "Cipher key or serversecret not set");
            return;
        }

        let cipher: EcbCipher = EcbCipher::new(&key);
        self.client_hash = cipher.decrypt(encrypted_response);

        let signature: Vec<u8> = identity.private_key.sign256(&self.server_secret);
        let mut pairing_secret: Vec<u8> = self.server_secret.clone();
        pairing_secret.extend_from_slice(&signature);

        tree.put("pairingsecret", hex::encode_upper(&pairing_secret));
        tree.put("paired", 1);
        tree.attribute("status_code", 200);
    }

    pub fn clientpairingsecret(
        &mut self,
        tree: &mut XmlDocument,
        client_pairing_secret: &[u8],
        clients: &ClientStore,
    ) {
        if self.last_phase != PairPhase::ServerChallengeResp {
            self.fail_pair(tree, "Out of order call to clientpairingsecret");
            return;
        }
        self.last_phase = PairPhase::ClientPairingSecret;

        if client_pairing_secret.len() <= 16 {
            self.fail_pair(tree, "Client pairing secret too short");
            return;
        }
        let (secret, signature) = client_pairing_secret.split_at(16);

        let Some(certificate) = Certificate::from_pem(&self.client.cert) else {
            self.fail_pair(tree, "Invalid client certificate");
            return;
        };

        let mut data: Vec<u8> =
            Vec::with_capacity(self.server_challenge.len() + secret.len() + 256);
        data.extend_from_slice(&self.server_challenge);
        data.extend_from_slice(certificate.signature());
        data.extend_from_slice(secret);
        let digest: Sha256Digest = crypto::hash(&data);

        let same_hash: bool = digest.as_slice() == self.client_hash.as_slice();
        let verified: bool = crypto::verify256(&certificate, secret, signature);
        let mut paired = false;
        if same_hash && verified {
            let cert_pem: String = std::mem::take(&mut self.client.cert);
            paired = clients
                .add_authorized_client(&self.client.name, &cert_pem)
                .is_some();
        }

        tree.put("paired", if paired { 1 } else { 0 });
        tree.attribute("status_code", 200);
        self.complete_pairing(paired);
    }
}

fn pairing_failure_document(status_code: i32, message: &str) -> XmlDocument {
    let mut tree = XmlDocument::new();
    tree.put("paired", 0);
    tree.attribute("status_code", status_code);
    tree.attribute("status_message", message);
    tree
}

fn expire_unlocked(sessions: &mut HashMap<String, PairSession>, now: Instant) {
    let expired: Vec<String> = sessions
        .iter()
        .filter(|(_, session)| session.pending.expires_at <= now)
        .map(|(key, _)| key.clone())
        .collect();
    for key in expired {
        let Some(mut session) = sessions.remove(&key) else {
            continue;
        };
        let tree: XmlDocument = pairing_failure_document(408, "Pairing session expired");
        session.write_pairing_response(&tree);
        session.complete_pairing(false);
    }
}

#[derive(Debug, Default)]
pub struct PairingRegistry {
    sessions: Mutex<HashMap<String, PairSession>>,
}

impl PairingRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, PairSession>> {
        self.sessions
            .lock()
            .expect("pairing registry mutex is never poisoned")
    }

    pub fn insert(&self, mut session: PairSession) -> Result<Inserted, Rejected> {
        let mut sessions = self.lock();
        let now: Instant = Instant::now();
        expire_unlocked(&mut sessions, now);

        if sessions.contains_key(&session.client.unique_id) {
            return Err(Rejected {
                reason: RejectReason::AlreadyExists,
                session: Box::new(session),
            });
        }
        if sessions.len() >= MAX_PENDING_PAIRING_SESSIONS {
            return Err(Rejected {
                reason: RejectReason::Full,
                session: Box::new(session),
            });
        }

        let pairing_id: String = loop {
            let candidate: String = crypto::rand_alphabet(PAIRING_ID_SIZE, PAIRING_ID_ALPHABET);
            if !sessions.values().any(|entry| entry.pending.id == candidate) {
                break candidate;
            }
        };
        let expires_at: Instant = now + PAIRING_SESSION_TIMEOUT;
        session.pending.id = pairing_id.clone();
        session.pending.expires_at = expires_at;
        sessions.insert(session.client.unique_id.clone(), session);
        Ok(Inserted {
            pairing_id,
            expires_at,
        })
    }

    pub fn evict_abandoned(&self, unique_id: &str) -> bool {
        let mut sessions = self.lock();
        let Some(session) = sessions.get(unique_id) else {
            return false;
        };
        if session.last_phase == PairPhase::NotStarted {
            return false;
        }
        session.complete_pairing(false);
        sessions.remove(unique_id);
        true
    }

    pub fn expire(&self, now: Instant) {
        let mut sessions = self.lock();
        expire_unlocked(&mut sessions, now);
    }

    pub fn pending(&self) -> Vec<PendingPairing> {
        let mut sessions = self.lock();
        expire_unlocked(&mut sessions, Instant::now());
        let mut waiting: Vec<&PairSession> = sessions
            .values()
            .filter(|session| session.last_phase == PairPhase::NotStarted)
            .collect();
        waiting.sort_by_key(|session| session.pending.expires_at);
        waiting
            .into_iter()
            .map(|session| PendingPairing {
                id: session.pending.id.clone(),
                name: session.pending.device_name.clone(),
                address: session.pending.address.clone(),
            })
            .collect()
    }

    pub fn cancel(&self, pairing_id: &str) -> bool {
        if !is_valid_pairing_id(pairing_id) {
            return false;
        }
        let mut sessions = self.lock();
        expire_unlocked(&mut sessions, Instant::now());
        let key: Option<String> = sessions
            .iter()
            .find(|(_, session)| {
                session.last_phase == PairPhase::NotStarted && session.pending.id == pairing_id
            })
            .map(|(key, _)| key.clone());
        let Some(key) = key else {
            return false;
        };
        let Some(mut session) = sessions.remove(&key) else {
            return false;
        };
        let tree: XmlDocument =
            pairing_failure_document(400, "Pairing request cancelled by operator");
        session.write_pairing_response(&tree);
        session.complete_pairing(false);
        true
    }

    pub fn remove_session(&self, unique_id: &str) {
        let mut sessions = self.lock();
        if let Some(session) = sessions.remove(unique_id) {
            session.complete_pairing(false);
        }
    }

    pub fn handle_phase(
        &self,
        unique_id: &str,
        args: &QueryArgs,
        identity: &ServerIdentity,
        clients: &ClientStore,
    ) -> XmlDocument {
        let mut tree = XmlDocument::new();
        let mut sessions = self.lock();
        expire_unlocked(&mut sessions, Instant::now());
        let Some(session) = sessions.get_mut(unique_id) else {
            tree.attribute("status_code", 400);
            tree.attribute("status_message", "Invalid uniqueid");
            return tree;
        };

        let mut pairing_complete = false;
        if let Some(challenge) = args.find("clientchallenge") {
            let challenge: Vec<u8> = hex::decode_lenient(challenge);
            session.clientchallenge(&mut tree, &challenge, identity);
        } else if let Some(response) = args.find("serverchallengeresp") {
            let encrypted: Vec<u8> = hex::decode_lenient(response);
            session.serverchallengeresp(&mut tree, &encrypted, identity);
        } else if let Some(secret) = args.find("clientpairingsecret") {
            let pairing_secret: Vec<u8> = hex::decode_lenient(secret);
            session.clientpairingsecret(&mut tree, &pairing_secret, clients);
            pairing_complete = true;
        } else {
            session.fail_pair(&mut tree, "Invalid pairing request");
        }

        if pairing_complete || session.failed {
            sessions.remove(unique_id);
        }
        tree
    }

    pub async fn pin(
        &self,
        pairing_id: &str,
        pin: &str,
        name: &str,
        identity: &ServerIdentity,
        ping_timeout: Duration,
    ) -> bool {
        if !is_valid_pairing_id(pairing_id)
            || !is_valid_pairing_pin(pin)
            || !is_valid_pairing_name(name)
        {
            return false;
        }

        let mut receiver: watch::Receiver<Option<bool>>;
        let completion_id: u64;
        let deadline: Instant;
        {
            let mut sessions = self.lock();
            let now: Instant = Instant::now();
            expire_unlocked(&mut sessions, now);
            let key: Option<String> = sessions
                .iter()
                .find(|(_, session)| {
                    session.last_phase == PairPhase::NotStarted && session.pending.id == pairing_id
                })
                .map(|(key, _)| key.clone());
            let Some(key) = key else {
                return false;
            };
            let Some(session) = sessions.get_mut(&key) else {
                return false;
            };

            let mut tree = XmlDocument::new();
            session.getservercert(&mut tree, pin, identity);
            if !session.failed {
                session.client.name = name.to_string();
            }

            if !session.write_pairing_response(&tree) || session.failed {
                session.complete_pairing(false);
                sessions.remove(&key);
                return false;
            }

            receiver = session.completion.subscribe();
            completion_id = session.completion_id;
            deadline = session.pending.expires_at.min(now + ping_timeout);
        }

        let wait = receiver.wait_for(|result| result.is_some());
        match tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), wait).await {
            Ok(Ok(result)) => return (*result).unwrap_or(false),
            Ok(Err(_)) => return false,
            Err(_) => {}
        }

        let mut sessions = self.lock();
        let key: Option<String> = sessions
            .iter()
            .find(|(_, session)| {
                session.pending.id == pairing_id && session.completion_id == completion_id
            })
            .map(|(key, _)| key.clone());
        if let Some(key) = key
            && let Some(session) = sessions.remove(&key)
        {
            session.complete_pairing(false);
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::test_support::{
        SUNSHINE_TEST_CERTIFICATE, SUNSHINE_TEST_PRIVATE_KEY, shared_credentials,
    };

    const SALT: &str = "ff5dc6eda99339a8a0793e216c4257c4";
    const CLIENT_CHALLENGE: &str = "741CD3D6890C16DA39D53BCA0893AAF0";
    const SERVER_CHALLENGE_RESPONSE: &str =
        "920BABAE9F7599AA1CA8EC87FB3454C91872A7D8D5127DDC176C2FDAE635CF7A";
    const CLIENT_PAIRING_SECRET: &str = concat!(
        "000102030405060708090A0B0C0D0EFF",
        "9BB74D8DE2FF006C3F47FC45EFDAA97D433783AFAB3ACD85CA7ED2330BB2A7BD18A5B044AF8CAC177116FAE8A6E8E44653A8944A0F8EA138B2E013756D847D2C4FC52F736E2E7E9B4154712B18F8307B2A161E010F0587744163E42ECA9EA548FC435756EDCF1FEB94037631ABB72B29DDAC0EA5E61F2DBFCC3B20AA021473CC85AC98D88052CA6618ED1701EFBF142C18D5E779A3155B84DF65057D4823EC194E6DF14006793E8D7A3DCCE20A911636C4E01ECA8B54B9DE9F256F15DE9A980EA024B30D77579140D45EC220C738164BDEEEBF7364AE94A5FF9B784B40F2E640CE8603017DEEAC7B2AD77B807C643B7B349C110FE15F94C7B3D37FF15FDFBE26"
    );

    fn identity() -> ServerIdentity {
        ServerIdentity::from_pem(SUNSHINE_TEST_CERTIFICATE, SUNSHINE_TEST_PRIVATE_KEY)
            .expect("sunshine test identity")
    }

    fn kat_session(salt: &str) -> PairSession {
        let mut session: PairSession = PairSession::new(
            "1234".to_string(),
            SUNSHINE_TEST_CERTIFICATE.to_string(),
            salt.to_string(),
            "Test".to_string(),
            "192.0.2.10".to_string(),
            None,
        );
        session.client.name = "test".to_string();
        session
    }

    fn paired(tree: &XmlDocument) -> bool {
        tree.get("paired") == Some("1")
    }

    struct Outcome {
        phases: [bool; 4],
        completion: Option<bool>,
    }

    fn run_phases(
        session: &mut PairSession,
        pin: &str,
        client_challenge: &[u8],
        server_challenge_response: &[u8],
        client_pairing_secret: &[u8],
        override_server_challenge: Option<Vec<u8>>,
    ) -> Outcome {
        let identity: ServerIdentity = identity();
        let clients: ClientStore = ClientStore::open(None);
        let mut phases: [bool; 4] = [false; 4];

        let mut tree = XmlDocument::new();
        session.getservercert(&mut tree, pin, &identity);
        phases[0] = paired(&tree);
        if !phases[0] {
            return Outcome {
                phases,
                completion: *session.completion.borrow(),
            };
        }

        let mut tree = XmlDocument::new();
        session.clientchallenge(&mut tree, client_challenge, &identity);
        phases[1] = paired(&tree);
        if !phases[1] {
            return Outcome {
                phases,
                completion: *session.completion.borrow(),
            };
        }

        let mut tree = XmlDocument::new();
        session.serverchallengeresp(&mut tree, server_challenge_response, &identity);
        phases[2] = paired(&tree);
        if !phases[2] {
            return Outcome {
                phases,
                completion: *session.completion.borrow(),
            };
        }
        if let Some(challenge) = override_server_challenge {
            session.server_challenge = challenge;
        }

        let mut tree = XmlDocument::new();
        session.clientpairingsecret(&mut tree, client_pairing_secret, &clients);
        phases[3] = paired(&tree);
        if phases[3] {
            let certificate: Certificate =
                Certificate::from_pem(SUNSHINE_TEST_CERTIFICATE).expect("certificate");
            assert!(clients.authorize(&certificate).is_ok());
        }
        Outcome {
            phases,
            completion: *session.completion.borrow(),
        }
    }

    #[test]
    fn working_pairing_matches_the_sunshine_test_vector() {
        let mut session: PairSession = kat_session(SALT);
        let outcome: Outcome = run_phases(
            &mut session,
            "5338",
            &hex::decode_lenient(CLIENT_CHALLENGE),
            &hex::decode_lenient(SERVER_CHALLENGE_RESPONSE),
            &hex::decode_lenient(CLIENT_PAIRING_SECRET),
            Some(hex::decode_lenient("AAAAAAAAAAAAAAAA")),
        );
        assert_eq!(outcome.phases, [true, true, true, true]);
        assert_eq!(outcome.completion, Some(true));
    }

    #[test]
    fn wrong_pin_fails_only_the_last_phase() {
        let mut session: PairSession = kat_session(SALT);
        let outcome: Outcome = run_phases(
            &mut session,
            "0000",
            &hex::decode_lenient(CLIENT_CHALLENGE),
            &hex::decode_lenient(SERVER_CHALLENGE_RESPONSE),
            &hex::decode_lenient(CLIENT_PAIRING_SECRET),
            Some(hex::decode_lenient("AAAAAAAAAAAAAAAA")),
        );
        assert_eq!(outcome.phases, [true, true, true, false]);
        assert_eq!(outcome.completion, Some(false));
    }

    #[test]
    fn wrong_server_challenge_fails_the_hash_check() {
        let mut session: PairSession = kat_session(SALT);
        let outcome: Outcome = run_phases(
            &mut session,
            "5338",
            &hex::decode_lenient(CLIENT_CHALLENGE),
            &hex::decode_lenient(SERVER_CHALLENGE_RESPONSE),
            &hex::decode_lenient(CLIENT_PAIRING_SECRET),
            None,
        );
        assert_eq!(outcome.phases, [true, true, true, false]);
    }

    #[test]
    fn wrong_signature_fails_the_last_phase() {
        let mut session: PairSession = kat_session(SALT);
        let mut secret: Vec<u8> = hex::decode_lenient("000102030405060708090A0B0C0D0EFF");
        secret.extend_from_slice(&[0x55; 16]);
        let outcome: Outcome = run_phases(
            &mut session,
            "5338",
            &hex::decode_lenient(CLIENT_CHALLENGE),
            &hex::decode_lenient(SERVER_CHALLENGE_RESPONSE),
            &secret,
            Some(hex::decode_lenient("AAAAAAAAAAAAAAAA")),
        );
        assert_eq!(outcome.phases, [true, true, true, false]);
    }

    #[test]
    fn empty_inputs_do_not_panic_and_fail_the_last_phase() {
        let mut session: PairSession = kat_session(SALT);
        let secret: Vec<u8> = hex::decode_lenient("000102030405060708090A0B0C0D0EFFxDEADBEEF");
        let outcome: Outcome = run_phases(&mut session, "", &[], &[], &secret, None);
        assert_eq!(outcome.phases, [true, true, true, false]);

        let mut no_cert: PairSession = PairSession::new(
            String::new(),
            String::new(),
            SALT.to_string(),
            String::new(),
            String::new(),
            None,
        );
        let outcome: Outcome = run_phases(&mut no_cert, "", &[], &[], &secret, None);
        assert_eq!(outcome.phases, [true, true, true, false]);
    }

    #[test]
    fn short_salt_fails_the_first_phase() {
        let mut session: PairSession = kat_session("");
        let outcome: Outcome = run_phases(&mut session, "5338", &[], &[], &[], None);
        assert_eq!(outcome.phases, [false, false, false, false]);
        assert!(session.failed());
        assert_eq!(outcome.completion, Some(false));
    }

    #[test]
    fn out_of_order_calls_fail_and_a_repeated_getservercert_is_rejected() {
        let identity: ServerIdentity = identity();
        let clients: ClientStore = ClientStore::open(None);
        let mut session: PairSession = PairSession::new(
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            None,
        );

        let mut tree = XmlDocument::new();
        session.clientchallenge(&mut tree, b"test", &identity);
        assert!(!paired(&tree));
        let mut tree = XmlDocument::new();
        session.serverchallengeresp(&mut tree, b"test", &identity);
        assert!(!paired(&tree));
        let mut tree = XmlDocument::new();
        session.clientpairingsecret(&mut tree, b"test", &clients);
        assert!(!paired(&tree));

        let mut session: PairSession = kat_session(SALT);
        let mut tree = XmlDocument::new();
        session.getservercert(&mut tree, "test", &identity);
        assert!(paired(&tree));
        let mut tree = XmlDocument::new();
        session.getservercert(&mut tree, "test", &identity);
        assert!(!paired(&tree));
        assert_eq!(tree.get("paired"), Some("0"));
    }

    #[test]
    fn failure_documents_carry_status_and_message() {
        let identity: ServerIdentity = identity();
        let mut session: PairSession = kat_session(SALT);
        let mut tree = XmlDocument::new();
        session.clientchallenge(&mut tree, b"x", &identity);
        assert_eq!(
            tree.render(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"400\" \
             status_message=\"Out of order call to clientchallenge\"><paired>0</paired></root>"
        );
    }

    #[test]
    fn getservercert_response_carries_the_hex_encoded_pem() {
        let identity: ServerIdentity = identity();
        let mut session: PairSession = kat_session(SALT);
        let mut tree = XmlDocument::new();
        session.getservercert(&mut tree, "5338", &identity);
        let plaincert: &str = tree.get("plaincert").expect("plaincert");
        let decoded: Vec<u8> = hex::decode_lenient(plaincert);
        assert_eq!(decoded, SUNSHINE_TEST_CERTIFICATE.as_bytes());
        assert_eq!(tree.status_code(), Some("200"));
    }

    #[test]
    fn id_pin_and_name_validation_follow_sunshine() {
        assert!(is_valid_pairing_id(&"a".repeat(PAIRING_ID_SIZE)));
        assert!(is_valid_pairing_id("0123456789ABCDEF0123456789abcdef"));
        assert!(!is_valid_pairing_id(&"a".repeat(PAIRING_ID_SIZE - 1)));
        assert!(!is_valid_pairing_id(&"g".repeat(PAIRING_ID_SIZE)));
        assert!(is_valid_pairing_pin("0000"));
        assert!(is_valid_pairing_pin("9999"));
        assert!(!is_valid_pairing_pin("123"));
        assert!(!is_valid_pairing_pin("12a4"));
        assert!(is_valid_pairing_name("Client"));
        assert!(is_valid_pairing_name(
            &"a".repeat(MAX_PAIRING_CLIENT_NAME_SIZE)
        ));
        assert!(!is_valid_pairing_name(""));
        assert!(!is_valid_pairing_name(
            &"a".repeat(MAX_PAIRING_CLIENT_NAME_SIZE + 1)
        ));
    }

    fn pending_session(unique_id: &str, device: &str, address: &str) -> PairSession {
        PairSession::new(
            unique_id.to_string(),
            String::new(),
            SALT.to_string(),
            device.to_string(),
            address.to_string(),
            None,
        )
    }

    fn insert(registry: &PairingRegistry, session: PairSession) -> String {
        registry.insert(session).expect("inserted").pairing_id
    }

    fn far_future() -> Instant {
        Instant::now() + Duration::from_secs(24 * 3600)
    }

    #[test]
    fn pairing_ids_are_unguessable_hex_and_pending_is_listed_by_deadline() {
        let registry: PairingRegistry = PairingRegistry::new();
        let first: String = insert(
            &registry,
            pending_session("one", "Living Room", "192.0.2.10"),
        );
        let second: String = insert(&registry, pending_session("two", "Laptop", "192.0.2.20"));
        assert_ne!(first, second);
        assert!(is_valid_pairing_id(&first));
        assert!(
            first
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        );
        let pending: Vec<PendingPairing> = registry.pending();
        assert_eq!(
            pending,
            vec![
                PendingPairing {
                    id: first,
                    name: "Living Room".to_string(),
                    address: "192.0.2.10".to_string()
                },
                PendingPairing {
                    id: second,
                    name: "Laptop".to_string(),
                    address: "192.0.2.20".to_string()
                },
            ]
        );
    }

    #[test]
    fn duplicate_unique_id_is_rejected_without_replacing_the_original() {
        let registry: PairingRegistry = PairingRegistry::new();
        let original: String = insert(&registry, pending_session("duplicate", "Original", "a"));
        let rejected: Rejected = registry
            .insert(pending_session("duplicate", "Replacement", "b"))
            .expect_err("duplicate");
        assert_eq!(rejected.reason, RejectReason::AlreadyExists);
        assert!(rejected.session.pairing_id().is_empty());
        let pending: Vec<PendingPairing> = registry.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, original);
        assert_eq!(pending[0].name, "Original");
    }

    #[test]
    fn pending_storage_is_bounded() {
        let registry: PairingRegistry = PairingRegistry::new();
        for index in 0..MAX_PENDING_PAIRING_SESSIONS {
            insert(
                &registry,
                pending_session(&format!("client-{index}"), "Client", "a"),
            );
        }
        let rejected: Rejected = registry
            .insert(pending_session("overflow", "Overflow", "b"))
            .expect_err("full");
        assert_eq!(rejected.reason, RejectReason::Full);
        assert_eq!(registry.pending().len(), MAX_PENDING_PAIRING_SESSIONS);
    }

    #[test]
    fn expired_sessions_are_removed_and_cannot_be_approved_later() {
        let registry: PairingRegistry = PairingRegistry::new();
        let expired: String = insert(&registry, pending_session("expired", "Old", "a"));
        registry.expire(Instant::now() + PAIRING_SESSION_TIMEOUT + Duration::from_secs(1));
        assert!(registry.pending().is_empty());
        let current: String = insert(&registry, pending_session("current", "Current", "b"));
        assert_ne!(expired, current);
        let pending: Vec<PendingPairing> = registry.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, current);
        assert!(!registry.cancel(&expired));
    }

    #[test]
    fn cancel_removes_only_the_selected_session() {
        let registry: PairingRegistry = PairingRegistry::new();
        let first: String = insert(&registry, pending_session("first", "First", "a"));
        let second: String = insert(&registry, pending_session("second", "Second", "b"));
        assert!(registry.cancel(&first));
        assert!(!registry.cancel(&first));
        assert!(!registry.cancel("not-an-id"));
        let pending: Vec<PendingPairing> = registry.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, second);
    }

    #[test]
    fn remove_session_erases_its_unique_id() {
        let registry: PairingRegistry = PairingRegistry::new();
        insert(&registry, pending_session("removable", "Client", "a"));
        registry.remove_session("removable");
        assert!(registry.pending().is_empty());
        insert(&registry, pending_session("removable", "Client", "a"));
    }

    #[test]
    fn abandoned_handshakes_can_be_evicted_but_pending_requests_cannot() {
        let registry: PairingRegistry = PairingRegistry::new();
        insert(&registry, pending_session("waiting", "Client", "a"));
        assert!(!registry.evict_abandoned("waiting"));
        assert!(!registry.evict_abandoned("missing"));

        let identity: ServerIdentity = identity();
        {
            let mut sessions = registry.lock();
            let session = sessions.get_mut("waiting").expect("session");
            let mut tree = XmlDocument::new();
            session.getservercert(&mut tree, "5338", &identity);
        }
        assert!(registry.pending().is_empty());
        assert!(registry.evict_abandoned("waiting"));
        insert(&registry, pending_session("waiting", "Client", "a"));
    }

    #[test]
    fn phase_dispatch_rejects_unknown_ids_and_unknown_requests() {
        let registry: PairingRegistry = PairingRegistry::new();
        let identity: ServerIdentity = identity();
        let clients: ClientStore = ClientStore::open(None);

        let args: QueryArgs = QueryArgs::parse("uniqueid=missing");
        let tree: XmlDocument = registry.handle_phase("missing", &args, &identity, &clients);
        assert_eq!(
            tree.render(),
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<root status_code=\"400\" \
             status_message=\"Invalid uniqueid\"/>"
        );

        for phase in [
            "clientchallenge",
            "serverchallengeresp",
            "clientpairingsecret",
            "unknown",
        ] {
            insert(&registry, pending_session(phase, "Client", "a"));
            let args: QueryArgs = QueryArgs::parse(&format!("uniqueid={phase}&{phase}=00"));
            let tree: XmlDocument = registry.handle_phase(phase, &args, &identity, &clients);
            assert_eq!(tree.status_code(), Some("400"), "{phase}");
            let message: String = tree.render();
            let expected: &str = if phase == "unknown" {
                "Invalid pairing request"
            } else {
                "Out of order"
            };
            assert!(message.contains(expected), "{phase}: {message}");
            assert!(registry.pending().is_empty());
        }
    }

    #[tokio::test]
    async fn pin_approval_targets_the_explicit_pairing_id() {
        let registry: PairingRegistry = PairingRegistry::new();
        let identity: ServerIdentity = identity();
        let legitimate: String = insert(&registry, pending_session("legit", "Living Room", "a"));
        let attacker: String = insert(&registry, pending_session("attacker", "Living Room", "b"));
        assert_ne!(legitimate, attacker);

        assert!(
            !registry
                .pin(
                    &legitimate,
                    "1234",
                    "Approved",
                    &identity,
                    Duration::from_millis(50)
                )
                .await
        );
        let pending: Vec<PendingPairing> = registry.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, attacker);
        assert_eq!(pending[0].address, "b");
    }

    #[tokio::test]
    async fn invalid_approvals_cannot_consume_a_pending_session() {
        let registry: PairingRegistry = PairingRegistry::new();
        let identity: ServerIdentity = identity();
        let pairing_id: String = insert(&registry, pending_session("legit", "Laptop", "a"));
        let timeout: Duration = Duration::from_millis(50);
        assert!(
            !registry
                .pin("unknown-approval", "1234", "Laptop", &identity, timeout)
                .await
        );
        assert!(
            !registry
                .pin(&pairing_id, "123", "Laptop", &identity, timeout)
                .await
        );
        assert!(
            !registry
                .pin(&pairing_id, "12a4", "Laptop", &identity, timeout)
                .await
        );
        assert!(
            !registry
                .pin(&pairing_id, "1234", "", &identity, timeout)
                .await
        );
        let long_name: String = "a".repeat(MAX_PAIRING_CLIENT_NAME_SIZE + 1);
        assert!(
            !registry
                .pin(&pairing_id, "1234", &long_name, &identity, timeout)
                .await
        );
        let pending: Vec<PendingPairing> = registry.pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, pairing_id);
    }

    #[tokio::test]
    async fn pin_answers_the_held_response_then_reports_the_handshake_result() {
        for expected in [false, true] {
            let registry: PairingRegistry = PairingRegistry::new();
            let identity: ServerIdentity = identity();
            let (sender, receiver) = oneshot::channel::<String>();
            let session: PairSession = PairSession::new(
                "client".to_string(),
                shared_credentials(0).x509,
                SALT.to_string(),
                "Phone".to_string(),
                "192.0.2.5".to_string(),
                Some(sender),
            );
            let pairing_id: String = insert(&registry, session);

            let registry_ref: &PairingRegistry = &registry;
            let identity_ref: &ServerIdentity = &identity;
            let pairing_id_ref: &str = &pairing_id;
            let pin_future = registry_ref.pin(
                pairing_id_ref,
                "5338",
                "Test client",
                identity_ref,
                Duration::from_secs(2),
            );
            let drive = async {
                let body: String = receiver.await.expect("held response answered");
                assert!(body.contains("status_code=\"200\""));
                assert!(body.contains("<plaincert>"));
                {
                    let sessions = registry_ref.lock();
                    let session = sessions.get("client").expect("session");
                    session.complete_pairing(expected);
                }
            };
            let (result, ()) = tokio::join!(pin_future, drive);
            assert_eq!(result, expected);
        }
    }

    #[tokio::test]
    async fn pin_returns_false_when_the_client_never_finishes() {
        let registry: PairingRegistry = PairingRegistry::new();
        let identity: ServerIdentity = identity();
        let (sender, receiver) = oneshot::channel::<String>();
        let session: PairSession = PairSession::new(
            "client".to_string(),
            shared_credentials(0).x509,
            SALT.to_string(),
            "Phone".to_string(),
            "192.0.2.5".to_string(),
            Some(sender),
        );
        let pairing_id: String = insert(&registry, session);
        let accepted: bool = registry
            .pin(
                &pairing_id,
                "0000",
                "Test client",
                &identity,
                Duration::from_millis(50),
            )
            .await;
        assert!(!accepted);
        assert!(
            receiver
                .await
                .expect("response")
                .contains("status_code=\"200\"")
        );
        assert!(registry.pending().is_empty());
        assert!(registry.lock().is_empty());
    }

    #[tokio::test]
    async fn cancel_and_expiry_answer_the_held_response() {
        let registry: PairingRegistry = PairingRegistry::new();
        let (sender, receiver) = oneshot::channel::<String>();
        let session: PairSession = PairSession::new(
            "cancelled".to_string(),
            String::new(),
            SALT.to_string(),
            "Phone".to_string(),
            "a".to_string(),
            Some(sender),
        );
        let pairing_id: String = insert(&registry, session);
        assert!(registry.cancel(&pairing_id));
        let body: String = receiver.await.expect("response");
        assert!(body.contains("status_code=\"400\""));
        assert!(body.contains("Pairing request cancelled by operator"));

        let (sender, receiver) = oneshot::channel::<String>();
        let session: PairSession = PairSession::new(
            "expiring".to_string(),
            String::new(),
            SALT.to_string(),
            "Phone".to_string(),
            "a".to_string(),
            Some(sender),
        );
        insert(&registry, session);
        registry.expire(far_future());
        let body: String = receiver.await.expect("response");
        assert!(body.contains("status_code=\"408\""));
        assert!(body.contains("Pairing session expired"));
    }
}
