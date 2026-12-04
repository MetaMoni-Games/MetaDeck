use std::sync::Arc;

use rsa::RsaPublicKey;
use rsa::pkcs1v15::{Signature as Pkcs1Signature, VerifyingKey as Pkcs1VerifyingKey};
use rsa::pss::{Signature as PssSignature, VerifyingKey as PssVerifyingKey};
use rsa::signature::Verifier;
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::ring;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{CertificateError, DigitallySignedStruct, DistinguishedName, Error, ServerConfig};
use rustls::{SignatureScheme, crypto};
use sha2::digest::{Digest, FixedOutputReset};
use sha2::{Sha256, Sha384, Sha512};

use crate::crypto::Certificate;
use crate::error::{GameStreamError, Result};
use crate::identity::ServerIdentity;

const SUPPORTED_SCHEMES: [SignatureScheme; 6] = [
    SignatureScheme::RSA_PSS_SHA256,
    SignatureScheme::RSA_PSS_SHA384,
    SignatureScheme::RSA_PSS_SHA512,
    SignatureScheme::RSA_PKCS1_SHA256,
    SignatureScheme::RSA_PKCS1_SHA384,
    SignatureScheme::RSA_PKCS1_SHA512,
];

fn verify_pkcs1<D>(key: RsaPublicKey, message: &[u8], signature: &[u8]) -> bool
where
    D: Digest + const_oid::AssociatedOid,
{
    let Ok(parsed) = Pkcs1Signature::try_from(signature) else {
        return false;
    };
    Pkcs1VerifyingKey::<D>::new(key)
        .verify(message, &parsed)
        .is_ok()
}

fn verify_pss<D>(key: RsaPublicKey, message: &[u8], signature: &[u8]) -> bool
where
    D: Digest + FixedOutputReset,
{
    let Ok(parsed) = PssSignature::try_from(signature) else {
        return false;
    };
    PssVerifyingKey::<D>::new(key)
        .verify(message, &parsed)
        .is_ok()
}

fn unsupported_algorithm() -> Error {
    Error::InvalidCertificate(CertificateError::UnsupportedSignatureAlgorithmContext {
        signature_algorithm_id: Vec::new(),
        supported_algorithms: Vec::new(),
    })
}

fn verify_handshake_signature(
    message: &[u8],
    certificate: &CertificateDer<'_>,
    signed: &DigitallySignedStruct,
) -> std::result::Result<HandshakeSignatureValid, Error> {
    let parsed: Certificate = Certificate::from_der(certificate.as_ref())
        .ok_or(Error::InvalidCertificate(CertificateError::BadEncoding))?;
    let key: RsaPublicKey = parsed.public_key().ok_or_else(unsupported_algorithm)?;
    let signature: &[u8] = signed.signature();
    let valid: bool = match signed.scheme {
        SignatureScheme::RSA_PKCS1_SHA256 => verify_pkcs1::<Sha256>(key, message, signature),
        SignatureScheme::RSA_PKCS1_SHA384 => verify_pkcs1::<Sha384>(key, message, signature),
        SignatureScheme::RSA_PKCS1_SHA512 => verify_pkcs1::<Sha512>(key, message, signature),
        SignatureScheme::RSA_PSS_SHA256 => verify_pss::<Sha256>(key, message, signature),
        SignatureScheme::RSA_PSS_SHA384 => verify_pss::<Sha384>(key, message, signature),
        SignatureScheme::RSA_PSS_SHA512 => verify_pss::<Sha512>(key, message, signature),
        _ => return Err(unsupported_algorithm()),
    };
    if !valid {
        return Err(Error::InvalidCertificate(CertificateError::BadSignature));
    }
    Ok(HandshakeSignatureValid::assertion())
}

#[derive(Debug)]
pub struct AcceptAnyClientCertificate;

impl ClientCertVerifier for AcceptAnyClientCertificate {
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, Error> {
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_handshake_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        verify_handshake_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        SUPPORTED_SCHEMES.to_vec()
    }
}

pub fn build_server_config(identity: &ServerIdentity) -> Result<ServerConfig> {
    let tls_error = |what: &str, error: &dyn std::fmt::Display| {
        GameStreamError::Tls(format!("{what}: {error}"))
    };
    let provider: Arc<crypto::CryptoProvider> = Arc::new(ring::default_provider());
    let chain: Vec<CertificateDer<'static>> = identity
        .chain_der
        .iter()
        .map(|der| CertificateDer::from(der.clone()))
        .collect();
    let key: PrivateKeyDer<'static> = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        identity.private_key.to_pkcs8_der()?,
    ));
    ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| tls_error("protocol versions", &error))?
        .with_client_cert_verifier(Arc::new(AcceptAnyClientCertificate))
        .with_single_cert(chain, key)
        .map_err(|error| tls_error("server certificate", &error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::test_support::shared_credentials;

    #[test]
    fn server_config_builds_from_the_identity() {
        let credentials = shared_credentials(0);
        let identity: ServerIdentity =
            ServerIdentity::from_pem(&credentials.x509, &credentials.pkey).expect("identity");
        build_server_config(&identity).expect("config");
    }

    #[test]
    fn verifier_requires_a_client_certificate_but_trusts_any() {
        let verifier: AcceptAnyClientCertificate = AcceptAnyClientCertificate;
        assert!(verifier.offer_client_auth());
        assert!(verifier.client_auth_mandatory());
        assert!(verifier.root_hint_subjects().is_empty());
        assert_eq!(verifier.supported_verify_schemes().len(), 6);
        let credentials = shared_credentials(1);
        let certificate: Certificate = Certificate::from_pem(&credentials.x509).expect("parse");
        let der: CertificateDer<'_> = CertificateDer::from(certificate.der().to_vec());
        assert!(
            verifier
                .verify_client_cert(&der, &[], UnixTime::now())
                .is_ok()
        );
    }
}
