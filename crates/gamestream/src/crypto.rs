use std::fmt;
use std::time::{Duration, SystemTime};

use aes::Aes128;
use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes_gcm::aead::AeadInPlace;
use aes_gcm::{Aes128Gcm, Nonce};
use const_oid::ObjectIdentifier;
use der::asn1::{BitString, SetOfVec, Utf8StringRef};
use der::{Any, Decode, DecodePem, Encode, EncodePem};
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::{Signature, SigningKey, VerifyingKey};
use rsa::pkcs8::{
    DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding,
};
use rsa::rand_core::{OsRng, RngCore};
use rsa::signature::{RandomizedSigner, SignatureEncoding, Verifier};
use rsa::{RsaPrivateKey, RsaPublicKey};
use sha2::{Digest, Sha256};
use x509_cert::TbsCertificate;
use x509_cert::Version;
use x509_cert::attr::AttributeTypeAndValue;
use x509_cert::name::{Name, RdnSequence, RelativeDistinguishedName};
use x509_cert::serial_number::SerialNumber;
use x509_cert::spki::{AlgorithmIdentifierOwned, SubjectPublicKeyInfoOwned};
use x509_cert::time::{Time, Validity};

use crate::error::{GameStreamError, Result};

pub const SHA256_LENGTH: usize = 32;
pub const GCM_TAG_SIZE: usize = 16;
pub const GCM_IV_SIZE: usize = 12;
pub const UNPAIRED_CERTIFICATE_ERROR: &str = "Client certificate identity is not paired";
pub const DEFAULT_ALPHABET: &str =
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!%&()=-";

const PEM_BEGIN_BOUNDARY: &str = "-----BEGIN CERTIFICATE-----";
const PEM_END_BOUNDARY: &str = "-----END CERTIFICATE-----";
const OID_COMMON_NAME: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.5.4.3");
const OID_SHA256_WITH_RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.11");
const CERTIFICATE_VALIDITY: Duration = Duration::from_secs(60 * 60 * 24 * 365 * 20);
const SERIAL_BYTES: usize = 20;

pub type Sha256Digest = [u8; SHA256_LENGTH];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    pub x509: String,
    pub pkey: String,
}

pub fn hash(plaintext: &[u8]) -> Sha256Digest {
    let mut hasher = Sha256::new();
    hasher.update(plaintext);
    hasher.finalize().into()
}

pub fn gen_aes_key(salt: &[u8; 16], pin: &str) -> [u8; 16] {
    let mut salted: Vec<u8> = Vec::with_capacity(salt.len() + pin.len());
    salted.extend_from_slice(salt);
    salted.extend_from_slice(pin.as_bytes());
    let digest: Sha256Digest = hash(&salted);
    let mut key: [u8; 16] = [0; 16];
    key.copy_from_slice(&digest[..16]);
    key
}

pub fn rand_bytes(length: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = vec![0; length];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

pub fn rand_alphabet(length: usize, alphabet: &str) -> String {
    let symbols: &[u8] = alphabet.as_bytes();
    let mut text = String::with_capacity(length);
    for byte in rand_bytes(length) {
        text.push(char::from(symbols[usize::from(byte) % symbols.len()]));
    }
    text
}

#[derive(Clone)]
pub struct PrivateKey {
    key: RsaPrivateKey,
}

impl fmt::Debug for PrivateKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("PrivateKey(..)")
    }
}

impl PrivateKey {
    pub fn generate(key_bits: usize) -> Result<Self> {
        let key: RsaPrivateKey = RsaPrivateKey::new(&mut OsRng, key_bits)
            .map_err(|error| GameStreamError::Crypto(format!("rsa key generation: {error}")))?;
        Ok(Self { key })
    }

    pub fn from_pem(text: &str) -> Option<Self> {
        if let Ok(key) = RsaPrivateKey::from_pkcs8_pem(text) {
            return Some(Self { key });
        }
        RsaPrivateKey::from_pkcs1_pem(text)
            .ok()
            .map(|key| Self { key })
    }

    pub fn to_pem(&self) -> Result<String> {
        let pem = self
            .key
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(|error| GameStreamError::Crypto(format!("private key pem: {error}")))?;
        Ok(pem.to_string())
    }

    pub fn to_pkcs8_der(&self) -> Result<Vec<u8>> {
        let document = self
            .key
            .to_pkcs8_der()
            .map_err(|error| GameStreamError::Crypto(format!("private key der: {error}")))?;
        Ok(document.as_bytes().to_vec())
    }

    pub fn public_key(&self) -> RsaPublicKey {
        self.key.to_public_key()
    }

    pub fn sign256(&self, data: &[u8]) -> Vec<u8> {
        let signing_key: SigningKey<Sha256> = SigningKey::new(self.key.clone());
        match signing_key.try_sign_with_rng(&mut OsRng, data) {
            Ok(signature) => signature.to_vec(),
            Err(error) => {
                tracing::error!("Failed to sign data: {error}");
                Vec::new()
            }
        }
    }
}

#[derive(Clone)]
pub struct Certificate {
    der: Vec<u8>,
    parsed: x509_cert::Certificate,
}

impl fmt::Debug for Certificate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Certificate")
            .field("subject", &self.subject())
            .finish()
    }
}

impl PartialEq for Certificate {
    fn eq(&self, other: &Self) -> bool {
        self.der == other.der
    }
}

impl Eq for Certificate {}

impl Certificate {
    pub fn from_pem(text: &str) -> Option<Self> {
        Self::chain_from_pem(text).into_iter().next()
    }

    pub fn chain_from_pem(text: &str) -> Vec<Self> {
        let mut certificates: Vec<Self> = Vec::new();
        let mut rest: &str = text;
        while let Some(end_index) = rest.find(PEM_END_BOUNDARY) {
            let block_end: usize = end_index + PEM_END_BOUNDARY.len();
            let Some(begin_index) = rest[..block_end].find(PEM_BEGIN_BOUNDARY) else {
                break;
            };
            let block: &str = &rest[begin_index..block_end];
            let Some(certificate) = x509_cert::Certificate::from_pem(block)
                .ok()
                .and_then(Self::from_parsed)
            else {
                break;
            };
            certificates.push(certificate);
            rest = &rest[block_end..];
        }
        certificates
    }

    pub fn from_der(der: &[u8]) -> Option<Self> {
        let parsed: x509_cert::Certificate = x509_cert::Certificate::from_der(der).ok()?;
        Self::from_parsed(parsed)
    }

    fn from_parsed(parsed: x509_cert::Certificate) -> Option<Self> {
        let der: Vec<u8> = parsed.to_der().ok()?;
        Some(Self { der, parsed })
    }

    pub fn to_pem(&self) -> String {
        self.parsed
            .to_pem(LineEnding::LF)
            .expect("a parsed certificate always re-encodes to pem")
    }

    pub fn der(&self) -> &[u8] {
        &self.der
    }

    pub fn signature(&self) -> &[u8] {
        self.parsed.signature.raw_bytes()
    }

    pub fn subject(&self) -> String {
        self.parsed.tbs_certificate.subject.to_string()
    }

    pub fn parsed(&self) -> &x509_cert::Certificate {
        &self.parsed
    }

    pub fn public_key(&self) -> Option<RsaPublicKey> {
        let spki_der: Vec<u8> = self
            .parsed
            .tbs_certificate
            .subject_public_key_info
            .to_der()
            .ok()?;
        RsaPublicKey::from_public_key_der(&spki_der).ok()
    }
}

pub fn verify256(certificate: &Certificate, data: &[u8], signature: &[u8]) -> bool {
    let Some(public_key) = certificate.public_key() else {
        return false;
    };
    let Ok(parsed_signature) = Signature::try_from(signature) else {
        return false;
    };
    let verifying_key: VerifyingKey<Sha256> = VerifyingKey::new(public_key);
    verifying_key.verify(data, &parsed_signature).is_ok()
}

fn build_self_signed(key: &PrivateKey, common_name: &str) -> Result<Certificate> {
    let crypto_error =
        |what: &str, error: &dyn fmt::Display| GameStreamError::Crypto(format!("{what}: {error}"));

    let mut serial_bytes: Vec<u8> = rand_bytes(SERIAL_BYTES);
    serial_bytes[0] &= 0x7f;
    let serial_number: SerialNumber =
        SerialNumber::new(&serial_bytes).map_err(|error| crypto_error("serial number", &error))?;

    let not_before: SystemTime = SystemTime::now();
    let not_after: SystemTime = not_before + CERTIFICATE_VALIDITY;
    let validity = Validity {
        not_before: Time::try_from(not_before)
            .map_err(|error| crypto_error("not before", &error))?,
        not_after: Time::try_from(not_after).map_err(|error| crypto_error("not after", &error))?,
    };

    let common_name_value = Any::from(
        Utf8StringRef::new(common_name).map_err(|error| crypto_error("common name", &error))?,
    );
    let attribute = AttributeTypeAndValue {
        oid: OID_COMMON_NAME,
        value: common_name_value,
    };
    let relative: RelativeDistinguishedName = SetOfVec::try_from(vec![attribute])
        .map_err(|error| crypto_error("common name set", &error))?
        .into();
    let name: Name = RdnSequence(vec![relative]);

    let public_der = key
        .public_key()
        .to_public_key_der()
        .map_err(|error| crypto_error("public key", &error))?;
    let subject_public_key_info: SubjectPublicKeyInfoOwned =
        SubjectPublicKeyInfoOwned::from_der(public_der.as_bytes())
            .map_err(|error| crypto_error("public key info", &error))?;

    let algorithm = AlgorithmIdentifierOwned {
        oid: OID_SHA256_WITH_RSA,
        parameters: Some(Any::null()),
    };

    let tbs_certificate = TbsCertificate {
        version: Version::V3,
        serial_number,
        signature: algorithm.clone(),
        issuer: name.clone(),
        validity,
        subject: name,
        subject_public_key_info,
        issuer_unique_id: None,
        subject_unique_id: None,
        extensions: None,
    };

    let tbs_der: Vec<u8> = tbs_certificate
        .to_der()
        .map_err(|error| crypto_error("tbs certificate", &error))?;
    let signature_bytes: Vec<u8> = key.sign256(&tbs_der);
    if signature_bytes.is_empty() {
        return Err(GameStreamError::Crypto(
            "certificate signature failed".to_string(),
        ));
    }
    let signature: BitString = BitString::from_bytes(&signature_bytes)
        .map_err(|error| crypto_error("signature bit string", &error))?;

    let parsed = x509_cert::Certificate {
        tbs_certificate,
        signature_algorithm: algorithm,
        signature,
    };
    Certificate::from_parsed(parsed).ok_or_else(|| {
        GameStreamError::Crypto("generated certificate does not re-encode".to_string())
    })
}

pub fn gen_creds(common_name: &str, key_bits: usize) -> Result<Credentials> {
    let key: PrivateKey = PrivateKey::generate(key_bits)?;
    let certificate: Certificate = build_self_signed(&key, common_name)?;
    Ok(Credentials {
        x509: certificate.to_pem(),
        pkey: key.to_pem()?,
    })
}

#[derive(Debug, Clone, Default)]
pub struct CertChain {
    trusted: Vec<Certificate>,
}

impl CertChain {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, certificate: Certificate) {
        self.trusted.push(certificate);
    }

    pub fn clear(&mut self) {
        self.trusted.clear();
    }

    pub fn verify(&self, certificate: &Certificate) -> std::result::Result<(), &'static str> {
        for trusted in &self.trusted {
            if trusted == certificate {
                return Ok(());
            }
        }
        Err(UNPAIRED_CERTIFICATE_ERROR)
    }
}

#[derive(Clone)]
pub struct EcbCipher {
    cipher: Aes128,
}

impl EcbCipher {
    pub fn new(key: &[u8; 16]) -> Self {
        Self {
            cipher: Aes128::new(GenericArray::from_slice(key)),
        }
    }

    pub fn encrypt(&self, plaintext: &[u8]) -> Option<Vec<u8>> {
        if !plaintext.len().is_multiple_of(16) {
            return None;
        }
        let mut output: Vec<u8> = plaintext.to_vec();
        let (blocks, _) = output.as_chunks_mut::<16>();
        for block in blocks {
            self.cipher
                .encrypt_block(GenericArray::from_mut_slice(block));
        }
        Some(output)
    }

    pub fn decrypt(&self, ciphertext: &[u8]) -> Vec<u8> {
        let padded_length: usize = ciphertext.len().div_ceil(16) * 16;
        let mut output: Vec<u8> = vec![0; padded_length];
        let whole_blocks: usize = ciphertext.len() / 16 * 16;
        output[..whole_blocks].copy_from_slice(&ciphertext[..whole_blocks]);
        let (blocks, _) = output[..whole_blocks].as_chunks_mut::<16>();
        for block in blocks {
            self.cipher
                .decrypt_block(GenericArray::from_mut_slice(block));
        }
        output
    }
}

#[derive(Clone)]
pub struct GcmCipher {
    cipher: Aes128Gcm,
}

impl fmt::Debug for GcmCipher {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("GcmCipher(..)")
    }
}

impl GcmCipher {
    pub fn new(key: &[u8]) -> Option<Self> {
        let cipher: Aes128Gcm = Aes128Gcm::new_from_slice(key).ok()?;
        Some(Self { cipher })
    }

    pub fn encrypt(
        &self,
        iv: &[u8; GCM_IV_SIZE],
        plaintext: &[u8],
    ) -> Option<([u8; GCM_TAG_SIZE], Vec<u8>)> {
        let mut buffer: Vec<u8> = plaintext.to_vec();
        let tag = self
            .cipher
            .encrypt_in_place_detached(Nonce::from_slice(iv), b"", &mut buffer)
            .ok()?;
        let mut tag_bytes: [u8; GCM_TAG_SIZE] = [0; GCM_TAG_SIZE];
        tag_bytes.copy_from_slice(tag.as_slice());
        Some((tag_bytes, buffer))
    }

    pub fn decrypt(&self, iv: &[u8; GCM_IV_SIZE], tagged_cipher: &[u8]) -> Option<Vec<u8>> {
        if tagged_cipher.len() < GCM_TAG_SIZE {
            return None;
        }
        let (tag, cipher_text) = tagged_cipher.split_at(GCM_TAG_SIZE);
        let mut buffer: Vec<u8> = cipher_text.to_vec();
        self.cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(iv),
                b"",
                &mut buffer,
                GenericArray::from_slice(tag),
            )
            .ok()?;
        Some(buffer)
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::OnceLock;

    use super::*;

    pub(crate) const SUNSHINE_TEST_PRIVATE_KEY: &str = "-----BEGIN PRIVATE KEY-----
MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQDLePNlWN06FLlM
ujWzIX8UICO7SWfH5DXlafVjpxwi/WCkdO6FxixqRNGu71wMvJXFbDlNR8fqX2xo
+eq17J3uFKn+qdjmP3L38bkqxhoJ/nCrXkeGyCTQ+Daug63ZYSJeW2Mmf+LAR5/i
/fWYfXpSlbcf5XJQPEWvENpLqWu+NOU50dJXIEVYpUXRx2+x4ZbwkH7tVJm94L+C
OUyiJKQPyWgU2aFsyJGwHFfePfSUpfYHqbHZV/ILpY59VJairBwE99bx/mBvMI7a
hBmJTSDuDffJcPDhFF5kZa0UkQPrPvhXcQaSRti7v0VonEQj8pTSnGYr9ktWKk92
wxDyn9S3AgMBAAECggEAbEhQ14WELg2rUz7hpxPTaiV0fo4hEcrMN+u8sKzVF3Xa
QYsNCNoe9urq3/r39LtDxU3D7PGfXYYszmz50Jk8ruAGW8WN7XKkv3i/fxjv8JOc
6EYDMKJAnYkKqLLhCQddX/Oof2udg5BacVWPpvhX6a1NSEc2H6cDupfwZEWkVhMi
bCC3JcNmjFa8N7ow1/5VQiYVTjpxfV7GY1GRe7vMvBucdQKH3tUG5PYXKXytXw/j
KDLaECiYVT89KbApkI0zhy7I5g3LRq0Rs5fmYLCjVebbuAL1W5CJHFJeFOgMKvnO
QSl7MfHkTnzTzUqwkwXjgNMGsTosV4UloL9gXVF6GQKBgQD5fI771WETkpaKjWBe
6XUVSS98IOAPbTGpb8CIhSjzCuztNAJ+0ey1zklQHonMFbdmcWTkTJoF3ECqAos9
vxB4ROg+TdqGDcRrXa7Twtmhv66QvYxttkaK3CqoLX8CCTnjgXBCijo6sCpo6H1T
+y55bBDpxZjNFT5BV3+YPBfWQwKBgQDQyNt+saTqJqxGYV7zWQtOqKORRHAjaJpy
m5035pky5wORsaxQY8HxbsTIQp9jBSw3SQHLHN/NAXDl2k7VAw/axMc+lj9eW+3z
2Hv5LVgj37jnJYEpYwehvtR0B4jZnXLyLwShoBdRPkGlC5fs9+oWjQZoDwMLZfTg
eZVOJm6SfQKBgQDfxYcB/kuKIKsCLvhHaSJpKzF6JoqRi6FFlkScrsMh66TCxSmP
0n58O0Cqqhlyge/z5LVXyBVGOF2Pn6SAh4UgOr4MVAwyvNp2aprKuTQ2zhSnIjx4
k0sGdZ+VJOmMS/YuRwUHya+cwDHp0s3Gq77tja5F38PD/s/OD8sUIqJGvQKBgBfI
6ghy4GC0ayfRa+m5GSqq14dzDntaLU4lIDIAGS/NVYDBhunZk3yXq99Mh6/WJQVf
Uc77yRsnsN7ekeB+as33YONmZm2vd1oyLV1jpwjfMcdTZHV8jKAGh1l4ikSQRUoF
xTdMb5uXxg6xVWtvisFq63HrU+N2iAESmMnAYxRZAoGAVEFJRRjPrSIUTCCKRiTE
br+cHqy6S5iYRxGl9riKySBKeU16fqUACIvUqmqlx4Secj3/Hn/VzYEzkxcSPwGi
qMgdS0R+tacca7NopUYaaluneKYdS++DNlT/m+KVHqLynQr54z1qBlThg9KGrpmM
LGZkXtQpx6sX7v3Kq56PkNk=
-----END PRIVATE KEY-----";

    pub(crate) const SUNSHINE_TEST_CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----
MIIC6zCCAdOgAwIBAgIBATANBgkqhkiG9w0BAQsFADA5MQswCQYDVQQGEwJJVDEW
MBQGA1UECgwNR2FtZXNPbldoYWxlczESMBAGA1UEAwwJbG9jYWxob3N0MB4XDTIy
MDQwOTA5MTYwNVoXDTQyMDQwNDA5MTYwNVowOTELMAkGA1UEBhMCSVQxFjAUBgNV
BAoMDUdhbWVzT25XaGFsZXMxEjAQBgNVBAMMCWxvY2FsaG9zdDCCASIwDQYJKoZI
hvcNAQEBBQADggEPADCCAQoCggEBAMt482VY3ToUuUy6NbMhfxQgI7tJZ8fkNeVp
9WOnHCL9YKR07oXGLGpE0a7vXAy8lcVsOU1Hx+pfbGj56rXsne4Uqf6p2OY/cvfx
uSrGGgn+cKteR4bIJND4Nq6DrdlhIl5bYyZ/4sBHn+L99Zh9elKVtx/lclA8Ra8Q
2kupa7405TnR0lcgRVilRdHHb7HhlvCQfu1Umb3gv4I5TKIkpA/JaBTZoWzIkbAc
V9499JSl9gepsdlX8guljn1UlqKsHAT31vH+YG8wjtqEGYlNIO4N98lw8OEUXmRl
rRSRA+s++FdxBpJG2Lu/RWicRCPylNKcZiv2S1YqT3bDEPKf1LcCAwEAATANBgkq
hkiG9w0BAQsFAAOCAQEAqPBqzvDjl89pZMll3Ge8RS7HeDuzgocrhOcT2jnk4ag7
/TROZuISjDp6+SnL3gPEt7E2OcFAczTg3l/wbT5PFb6vM96saLm4EP0zmLfK1FnM
JDRahKutP9rx6RO5OHqsUB+b4jA4W0L9UnXUoLKbjig501AUix0p52FBxu+HJ90r
HlLs3Vo6nj4Z/PZXrzaz8dtQ/KJMpd/g/9xlo6BKAnRk5SI8KLhO4hW6zG0QA56j
X4wnh1bwdiidqpcgyuKossLOPxbS786WmsesaAWPnpoY6M8aija+ALwNNuWWmyMg
9SVDV76xJzM36Uq7Kg3QJYTlY04WmPIdJHkCtXWf9g==
-----END CERTIFICATE-----";

    static CREDENTIALS: [OnceLock<Credentials>; 4] = [
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
        OnceLock::new(),
    ];

    pub(crate) fn shared_credentials(slot: usize) -> Credentials {
        CREDENTIALS[slot]
            .get_or_init(|| {
                gen_creds(&format!("Test Credentials {slot}"), 2048)
                    .expect("test credentials generate")
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{
        SUNSHINE_TEST_CERTIFICATE, SUNSHINE_TEST_PRIVATE_KEY, shared_credentials,
    };
    use super::*;

    #[test]
    fn generated_credentials_follow_sunshine_gen_creds() {
        let credentials: Credentials = shared_credentials(0);
        assert!(
            credentials
                .x509
                .starts_with("-----BEGIN CERTIFICATE-----\n")
        );
        assert!(
            credentials
                .pkey
                .starts_with("-----BEGIN PRIVATE KEY-----\n")
        );

        let certificate: Certificate =
            Certificate::from_pem(&credentials.x509).expect("generated certificate parses");
        let tbs: &TbsCertificate = &certificate.parsed().tbs_certificate;
        assert_eq!(tbs.version, Version::V3);
        assert_eq!(certificate.subject(), "CN=Test Credentials 0");
        assert_eq!(tbs.issuer, tbs.subject);
        assert!(tbs.extensions.is_none());
        assert_eq!(tbs.signature.oid, OID_SHA256_WITH_RSA);
        assert_eq!(
            certificate.parsed().signature_algorithm.oid,
            OID_SHA256_WITH_RSA
        );
        assert_eq!(certificate.signature().len(), 256);

        let serial: &[u8] = tbs.serial_number.as_bytes();
        assert!(serial.len() <= 20);
        assert_eq!(serial[0] & 0x80, 0);

        let not_before: SystemTime = tbs.validity.not_before.to_system_time();
        let not_after: SystemTime = tbs.validity.not_after.to_system_time();
        assert_eq!(
            not_after.duration_since(not_before).expect("ordered"),
            Duration::from_secs(20 * 365 * 24 * 3600)
        );
        let age: Duration = SystemTime::now()
            .duration_since(not_before)
            .expect("not before is in the past");
        assert!(age < Duration::from_secs(600));

        let key: PrivateKey = PrivateKey::from_pem(&credentials.pkey).expect("key parses");
        let public_key: RsaPublicKey = certificate.public_key().expect("rsa public key");
        assert_eq!(public_key, key.public_key());
        assert_eq!(rsa::traits::PublicKeyParts::size(&public_key), 256);
    }

    #[test]
    fn certificate_and_key_pem_round_trip_exactly() {
        let credentials: Credentials = shared_credentials(0);
        let certificate: Certificate = Certificate::from_pem(&credentials.x509).expect("parse");
        assert_eq!(certificate.to_pem(), credentials.x509);
        let key: PrivateKey = PrivateKey::from_pem(&credentials.pkey).expect("parse");
        assert_eq!(key.to_pem().expect("pem"), credentials.pkey);
    }

    #[test]
    fn signatures_verify_against_the_certificate() {
        let credentials: Credentials = shared_credentials(0);
        let certificate: Certificate = Certificate::from_pem(&credentials.x509).expect("parse");
        let key: PrivateKey = PrivateKey::from_pem(&credentials.pkey).expect("parse");
        let signature: Vec<u8> = key.sign256(b"payload");
        assert_eq!(signature.len(), 256);
        assert!(verify256(&certificate, b"payload", &signature));
        assert!(!verify256(&certificate, b"other", &signature));
        assert!(!verify256(&certificate, b"payload", &signature[..255]));
        assert!(!verify256(&certificate, b"payload", b"not a signature"));
        let other: Certificate = Certificate::from_pem(&shared_credentials(1).x509).expect("parse");
        assert!(!verify256(&other, b"payload", &signature));
    }

    #[test]
    fn sunshine_certificate_is_signed_by_its_own_key_material() {
        let certificate: Certificate =
            Certificate::from_pem(SUNSHINE_TEST_CERTIFICATE).expect("parse");
        let key: PrivateKey = PrivateKey::from_pem(SUNSHINE_TEST_PRIVATE_KEY).expect("parse");
        assert_eq!(
            certificate.public_key().expect("public key"),
            key.public_key()
        );
        assert_eq!(certificate.signature().len(), 256);
    }

    #[test]
    fn crlf_pem_canonicalizes_to_the_same_certificate() {
        let credentials: Credentials = shared_credentials(0);
        let crlf: String = credentials.x509.replace('\n', "\r\n");
        let from_crlf: Certificate = Certificate::from_pem(&crlf).expect("crlf parses");
        let from_lf: Certificate = Certificate::from_pem(&credentials.x509).expect("lf parses");
        assert_eq!(from_crlf, from_lf);
        assert_eq!(from_crlf.to_pem(), credentials.x509);
        assert!(Certificate::from_pem("not a certificate").is_none());
    }

    #[test]
    fn malformed_pem_never_panics() {
        for text in [
            "",
            "\n",
            "-----END CERTIFICATE-----",
            "-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----",
            "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
            "junk-----END CERTIFICATE-----",
        ] {
            assert!(Certificate::from_pem(text).is_none(), "{text:?}");
            assert!(Certificate::chain_from_pem(text).is_empty(), "{text:?}");
        }
    }

    #[test]
    fn chains_skip_leading_text_and_keep_order() {
        let first: Credentials = shared_credentials(0);
        let second: Credentials = shared_credentials(1);
        let text: String = format!("leading text\n{}\n{}", first.x509, second.x509);
        let chain: Vec<Certificate> = Certificate::chain_from_pem(&text);
        assert_eq!(chain.len(), 2);
        assert_eq!(chain[0].to_pem(), first.x509);
        assert_eq!(chain[1].to_pem(), second.x509);
        assert_eq!(
            Certificate::from_pem(&text).expect("first").to_pem(),
            first.x509
        );
    }

    #[test]
    fn der_round_trip_keeps_identity() {
        let certificate: Certificate =
            Certificate::from_pem(&shared_credentials(0).x509).expect("parse");
        let again: Certificate = Certificate::from_der(certificate.der()).expect("der parse");
        assert_eq!(certificate, again);
        assert!(Certificate::from_der(&[1, 2, 3]).is_none());
    }

    #[test]
    fn chain_requires_the_exact_paired_identity() {
        let paired: Certificate =
            Certificate::from_pem(&shared_credentials(0).x509).expect("parse");
        let other: Certificate = Certificate::from_pem(&shared_credentials(1).x509).expect("parse");
        let mut chain: CertChain = CertChain::new();
        chain.add(paired.clone());
        assert_eq!(chain.verify(&paired), Ok(()));
        assert_eq!(chain.verify(&other), Err(UNPAIRED_CERTIFICATE_ERROR));
        chain.clear();
        assert_eq!(chain.verify(&paired), Err(UNPAIRED_CERTIFICATE_ERROR));
    }

    #[test]
    fn pairing_key_matches_the_sunshine_test_vector() {
        let salt: [u8; 16] = [
            0xff, 0x5d, 0xc6, 0xed, 0xa9, 0x93, 0x39, 0xa8, 0xa0, 0x79, 0x3e, 0x21, 0x6c, 0x42,
            0x57, 0xc4,
        ];
        let key: [u8; 16] = gen_aes_key(&salt, "5338");
        let cipher: EcbCipher = EcbCipher::new(&key);
        let challenge: Vec<u8> = crate::hex::decode_lenient("741CD3D6890C16DA39D53BCA0893AAF0");
        assert_eq!(cipher.decrypt(&challenge), b"CLIENT CHALLENGE");
        assert_eq!(
            cipher.encrypt(b"CLIENT CHALLENGE").expect("aligned"),
            challenge
        );
    }

    #[test]
    fn ecb_decrypt_pads_unaligned_input_with_zeros() {
        let cipher: EcbCipher = EcbCipher::new(&[7; 16]);
        let encrypted: Vec<u8> = cipher.encrypt(&[9; 32]).expect("aligned");
        let mut truncated: Vec<u8> = encrypted.clone();
        truncated.truncate(20);
        let decrypted: Vec<u8> = cipher.decrypt(&truncated);
        assert_eq!(decrypted.len(), 32);
        assert_eq!(&decrypted[..16], &[9; 16]);
        assert_eq!(&decrypted[16..], &[0; 16]);
        assert!(cipher.encrypt(&[1; 15]).is_none());
        assert!(cipher.decrypt(&[]).is_empty());
    }

    #[test]
    fn gcm_round_trips_and_rejects_tampering() {
        let cipher: GcmCipher = GcmCipher::new(&[3; 16]).expect("16 byte key");
        assert!(GcmCipher::new(&[3; 15]).is_none());
        let iv: [u8; 12] = [1; 12];
        let (tag, encrypted) = cipher.encrypt(&iv, b"OPTIONS rtsp://x").expect("encrypt");
        let mut tagged: Vec<u8> = tag.to_vec();
        tagged.extend_from_slice(&encrypted);
        assert_eq!(
            cipher.decrypt(&iv, &tagged).expect("decrypt"),
            b"OPTIONS rtsp://x"
        );
        tagged[20] ^= 1;
        assert!(cipher.decrypt(&iv, &tagged).is_none());
        assert!(cipher.decrypt(&iv, &tagged[..10]).is_none());
    }

    #[test]
    fn random_helpers_have_the_requested_shape() {
        assert_eq!(rand_bytes(16).len(), 16);
        assert_ne!(rand_bytes(16), rand_bytes(16));
        let text: String = rand_alphabet(64, "0123456789abcdef");
        assert_eq!(text.len(), 64);
        assert!(text.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let default_text: String = rand_alphabet(16, DEFAULT_ALPHABET);
        assert!(
            default_text
                .chars()
                .all(|character| DEFAULT_ALPHABET.contains(character))
        );
    }
}
