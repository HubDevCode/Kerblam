//! Identità del dispositivo e TLS reciproco, come in Konnekta.
//!
//! Nessuna CA: certificati autofirmati (`CN = deviceId`, `O = Konnekta`).
//! Prima dell'associazione si accetta qualunque certificato il cui CN non sia
//! vuoto (il chiamante verifica poi che coincida con l'id annunciato); dopo,
//! il certificato deve essere identico a quello fissato.

use anyhow::{Context, Result, bail};
use rand::Rng;
use rcgen::{CertificateParams, DistinguishedName, DnType, KeyPair, SerialNumber};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, DistinguishedName as TlsDn, Error,
    ServerConfig, SignatureScheme,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use x509_parser::prelude::*;

#[derive(Clone)]
pub struct LocalIdentity {
    pub device_id: String,
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
}

impl std::fmt::Debug for LocalIdentity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalIdentity")
            .field("device_id", &self.device_id)
            .finish_non_exhaustive()
    }
}

/// 32 caratteri esadecimali minuscoli, come gli id di Konnekta.
pub fn generate_device_id() -> String {
    let bytes: [u8; 16] = rand::thread_rng().r#gen();
    hex::encode(bytes)
}

impl LocalIdentity {
    pub fn generate() -> Result<Self> {
        let device_id = generate_device_id();
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
        let mut params = CertificateParams::new(Vec::<String>::new())?;
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, device_id.as_str());
        dn.push(DnType::OrganizationName, "Konnekta");
        params.distinguished_name = dn;
        params.not_before = rcgen::date_time_ymd(2025, 1, 1);
        params.not_after = rcgen::date_time_ymd(2045, 1, 1);
        let serial: [u8; 16] = rand::thread_rng().r#gen();
        params.serial_number = Some(SerialNumber::from_slice(&serial));
        let cert = params.self_signed(&key)?;
        Ok(Self {
            device_id,
            cert_der: cert.der().to_vec(),
            key_der: key.serialize_der(),
        })
    }

    pub fn check(&self) -> Result<()> {
        if cert_common_name(&self.cert_der)? != self.device_id {
            bail!("il CN del certificato non coincide con l'id del dispositivo");
        }
        Ok(())
    }
}

fn parse(cert_der: &[u8]) -> Result<X509Certificate<'_>> {
    let (rest, cert) = X509Certificate::from_der(cert_der).context("certificato non valido")?;
    if !rest.is_empty() {
        bail!("certificato con dati in coda");
    }
    Ok(cert)
}

pub fn cert_common_name(cert_der: &[u8]) -> Result<String> {
    let cert = parse(cert_der)?;
    let cn = cert
        .subject()
        .iter_common_name()
        .next()
        .and_then(|cn| cn.as_str().ok())
        .context("certificato senza CN")?;
    Ok(cn.to_owned())
}

fn public_key_der(cert_der: &[u8]) -> Result<Vec<u8>> {
    Ok(parse(cert_der)?.tbs_certificate.subject_pki.raw.to_vec())
}

/// Codice di associazione di Konnekta:
/// `upper(hex(sha256(max(pkA,pkB) ‖ min(pkA,pkB) ‖ timestamp)))[..16]`.
pub fn verification_key(local_cert: &[u8], remote_cert: &[u8], timestamp: u64) -> Result<String> {
    let mut a = public_key_der(local_cert)?;
    let mut b = public_key_der(remote_cert)?;
    if a < b {
        std::mem::swap(&mut a, &mut b);
    }
    let mut h = Sha256::new();
    h.update(&a);
    h.update(&b);
    h.update(timestamp.to_string().as_bytes());
    Ok(hex::encode_upper(h.finalize())[..16].to_owned())
}

/// `5EE6 825F 974E D59A`
pub fn format_key(key: &str) -> String {
    key.as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Cosa ci aspettiamo dall'altro lato.
#[derive(Clone)]
pub enum Expect {
    /// Certificato identico a quello fissato.
    Pinned(Vec<u8>),
    /// Qualsiasi certificato con un CN: l'identità arriva dentro TLS e va
    /// confrontata dopo.
    Deferred,
}

#[derive(Debug)]
struct Verifier {
    pinned: Option<Vec<u8>>,
    own_cert: Vec<u8>,
    algs: WebPkiSupportedAlgorithms,
}

impl Verifier {
    fn check(&self, presented: &[u8]) -> std::result::Result<(), Error> {
        if presented == self.own_cert.as_slice() {
            return Err(Error::General("connection to ourselves".into()));
        }
        match &self.pinned {
            Some(pin) if pin.as_slice() == presented => Ok(()),
            Some(_) => Err(Error::InvalidCertificate(
                CertificateError::ApplicationVerificationFailure,
            )),
            None => match cert_common_name(presented) {
                Ok(cn) if !cn.is_empty() => Ok(()),
                _ => Err(Error::InvalidCertificate(CertificateError::BadEncoding)),
            },
        }
    }
}

impl ServerCertVerifier for Verifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, Error> {
        if !intermediates.is_empty() {
            return Err(Error::InvalidCertificate(CertificateError::BadEncoding));
        }
        self.check(end_entity.as_ref())?;
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

impl ClientCertVerifier for Verifier {
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn client_auth_mandatory(&self) -> bool {
        true
    }

    fn root_hint_subjects(&self) -> &[TlsDn] {
        &[]
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, Error> {
        if !intermediates.is_empty() {
            return Err(Error::InvalidCertificate(CertificateError::BadEncoding));
        }
        self.check(end_entity.as_ref())?;
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algs)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algs)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

// ring, come Konnekta (aws-lc non serve).
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

const VERSIONS: &[&rustls::SupportedProtocolVersion] =
    &[&rustls::version::TLS13, &rustls::version::TLS12];

fn verifier(local: &LocalIdentity, expect: Expect) -> Arc<Verifier> {
    Arc::new(Verifier {
        pinned: match expect {
            Expect::Pinned(c) => Some(c),
            Expect::Deferred => None,
        },
        own_cert: local.cert_der.clone(),
        algs: provider().signature_verification_algorithms,
    })
}

fn key(local: &LocalIdentity) -> PrivateKeyDer<'static> {
    PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(local.key_der.clone()))
}

pub fn client_config(local: &LocalIdentity, expect: Expect) -> Result<Arc<ClientConfig>> {
    let cfg = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(VERSIONS)?
        .dangerous() // pinning al posto di WebPKI, vedi sopra
        .with_custom_certificate_verifier(verifier(local, expect))
        .with_client_auth_cert(
            vec![CertificateDer::from(local.cert_der.clone())],
            key(local),
        )?;
    Ok(Arc::new(cfg))
}

pub fn server_config(local: &LocalIdentity, expect: Expect) -> Result<Arc<ServerConfig>> {
    let cfg = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(VERSIONS)?
        .with_client_cert_verifier(verifier(local, expect))
        .with_single_cert(
            vec![CertificateDer::from(local.cert_der.clone())],
            key(local),
        )?;
    Ok(Arc::new(cfg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_and_key() {
        let a = LocalIdentity::generate().unwrap();
        let b = LocalIdentity::generate().unwrap();
        a.check().unwrap();
        assert_eq!(a.device_id.len(), 32);
        let ab = verification_key(&a.cert_der, &b.cert_der, 1234).unwrap();
        let ba = verification_key(&b.cert_der, &a.cert_der, 1234).unwrap();
        assert_eq!(ab, ba);
        assert_eq!(ab.len(), 16);
        assert_eq!(format_key(&ab).len(), 19);
    }
}
