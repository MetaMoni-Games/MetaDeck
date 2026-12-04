use std::fs;
use std::path::Path;

use crate::config::{
    CERTIFICATE_COMMON_NAME, CERTIFICATE_KEY_BITS, GameStreamConfig, StatePersistence,
};
use crate::crypto::{self, Certificate, Credentials, PrivateKey};
use crate::error::{GameStreamError, Result};
use crate::hex;

pub fn generate_uuid() -> String {
    let mut bytes: Vec<u8> = crypto::rand_bytes(16);
    bytes[7] &= 0b0010_1111;
    bytes[9] &= 0b1001_1111;
    let text: String = hex::encode_upper(&bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &text[0..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..32]
    )
}

#[derive(Debug, Clone)]
pub struct ServerIdentity {
    pub certificate: Certificate,
    pub certificate_pem: String,
    pub private_key: PrivateKey,
    pub chain_der: Vec<Vec<u8>>,
}

impl ServerIdentity {
    pub fn from_pem(certificate_pem: &str, private_key_pem: &str) -> Result<Self> {
        let chain: Vec<Certificate> = Certificate::chain_from_pem(certificate_pem);
        let Some(certificate) = chain.first().cloned() else {
            return Err(GameStreamError::Crypto(
                "server certificate pem has no certificate".to_string(),
            ));
        };
        let private_key: PrivateKey = PrivateKey::from_pem(private_key_pem).ok_or_else(|| {
            GameStreamError::Crypto("server private key pem is invalid".to_string())
        })?;
        let chain_der: Vec<Vec<u8>> = chain.iter().map(|entry| entry.der().to_vec()).collect();
        Ok(Self {
            certificate,
            certificate_pem: certificate_pem.to_string(),
            private_key,
            chain_der,
        })
    }

    pub fn generate() -> Result<Self> {
        let credentials: Credentials =
            crypto::gen_creds(CERTIFICATE_COMMON_NAME, CERTIFICATE_KEY_BITS)?;
        Self::from_pem(&credentials.x509, &credentials.pkey)
    }

    pub fn load_or_create(config: &GameStreamConfig) -> Result<Self> {
        if config.persistence == StatePersistence::Fresh {
            return Self::generate();
        }
        let key_path = config.private_key_file();
        let cert_path = config.certificate_file();
        if !key_path.exists() || !cert_path.exists() {
            tracing::info!(
                "Generating the server credentials in {}",
                config.state_dir.display()
            );
            let credentials: Credentials =
                crypto::gen_creds(CERTIFICATE_COMMON_NAME, CERTIFICATE_KEY_BITS)?;
            write_file(&key_path, &credentials.pkey)?;
            write_file(&cert_path, &credentials.x509)?;
        }
        let private_key_pem: String = read_file(&key_path)?;
        let certificate_pem: String = read_file(&cert_path)?;
        Self::from_pem(&certificate_pem, &private_key_pem)
    }
}

fn read_file(path: &Path) -> Result<String> {
    fs::read_to_string(path).map_err(|source| GameStreamError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_file(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|source| GameStreamError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    fs::write(path, content).map_err(|source| GameStreamError::Io {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::crypto::test_support::shared_credentials;

    #[test]
    fn uuid_has_sunshine_shape_and_masks() {
        for _ in 0..64 {
            let uuid: String = generate_uuid();
            assert_eq!(uuid.len(), 36);
            let positions: Vec<usize> = uuid.match_indices('-').map(|(index, _)| index).collect();
            assert_eq!(positions, vec![8, 13, 18, 23]);
            let compact: String = uuid.replace('-', "");
            let bytes: Vec<u8> = hex::decode_lenient(&compact);
            assert_eq!(bytes[7] & 0b1101_0000, 0);
            assert_eq!(bytes[9] & 0b0110_0000, 0);
        }
        assert_ne!(generate_uuid(), generate_uuid());
    }

    #[test]
    fn credentials_are_created_once_and_reloaded() {
        let directory = tempfile::tempdir().expect("temp dir");
        let config: GameStreamConfig = GameStreamConfig::new(directory.path().to_path_buf());
        let first: ServerIdentity = ServerIdentity::load_or_create(&config).expect("create");
        assert!(config.certificate_file().exists());
        assert!(config.private_key_file().exists());
        assert_eq!(first.certificate.subject(), "CN=Sunshine Gamestream Host");
        let second: ServerIdentity = ServerIdentity::load_or_create(&config).expect("reload");
        assert_eq!(first.certificate, second.certificate);
        assert_eq!(first.certificate_pem, second.certificate_pem);
        assert_eq!(
            first.private_key.to_pem().expect("pem"),
            second.private_key.to_pem().expect("pem")
        );
        assert_eq!(second.chain_der.len(), 1);
    }

    #[test]
    fn fresh_persistence_writes_nothing() {
        let directory = tempfile::tempdir().expect("temp dir");
        let mut config: GameStreamConfig = GameStreamConfig::new(directory.path().to_path_buf());
        config.persistence = StatePersistence::Fresh;
        let identity: ServerIdentity = ServerIdentity::load_or_create(&config).expect("generate");
        assert!(!config.certificate_file().exists());
        assert_eq!(identity.chain_der.len(), 1);
    }

    #[test]
    fn rejects_unusable_pem() {
        let credentials: Credentials = shared_credentials(0);
        assert!(ServerIdentity::from_pem("garbage", &credentials.pkey).is_err());
        assert!(ServerIdentity::from_pem(&credentials.x509, "garbage").is_err());
        let directory = tempfile::tempdir().expect("temp dir");
        let missing: PathBuf = directory.path().join("missing.pem");
        assert!(read_file(&missing).is_err());
    }
}
