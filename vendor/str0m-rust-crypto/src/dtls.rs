//! DTLS implementation using dimpl with RustCrypto backend.

use std::sync::Arc;
use std::time::Instant;

use str0m_proto::crypto::CryptoError;
use str0m_proto::crypto::DtlsVersion;
use str0m_proto::crypto::dtls::ProtocolVersion;
use str0m_proto::crypto::dtls::{DtlsCert, DtlsImplError, DtlsInstance, DtlsOutput, DtlsProvider};

// ============================================================================
// DTLS Provider Implementation
// ============================================================================

#[derive(Debug)]
pub(super) struct RustCryptoDtlsProvider;

impl DtlsProvider for RustCryptoDtlsProvider {
    fn generate_certificate(&self) -> Option<DtlsCert> {
        self_signed().ok()
    }

    fn new_dtls(
        &self,
        cert: &DtlsCert,
        now: Instant,
        dtls_version: DtlsVersion,
        mtu: Option<usize>,
    ) -> Result<Box<dyn DtlsInstance>, CryptoError> {
        let dimpl_cert = dimpl::DtlsCertificate {
            certificate: cert.certificate.clone(),
            private_key: cert.private_key.clone(),
        };

        // Create a default dimpl Config with RustCrypto crypto provider
        // ICE verifies return routability before DTLS, making server cookies redundant.
        let mut builder = dimpl::Config::builder().use_server_cookie(false);
        if let Some(mtu) = mtu {
            builder = builder.mtu(mtu);
        }
        if self.is_test() {
            // We need the DTLS impl to be deterministic for the BWE tests.
            builder = builder.dangerously_set_rng_seed(42);
        }

        let config = builder
            .build()
            .map_err(|e| CryptoError::Other(format!("dimpl config creation failed: {}", e)))?;

        let config = Arc::new(config);
        let dtls = match dtls_version {
            DtlsVersion::Dtls12 => dimpl::Dtls::new_12(config, dimpl_cert, now),
            DtlsVersion::Dtls13 => dimpl::Dtls::new_13(config, dimpl_cert, now),
            DtlsVersion::Auto => dimpl::Dtls::new_auto(config, dimpl_cert, now),
            _ => {
                return Err(CryptoError::Other(format!(
                    "Unsupported DTLS version: {dtls_version}"
                )));
            }
        };

        Ok(Box::new(RustCryptoDtlsInstance { dtls }))
    }
}

// ============================================================================
// DTLS Instance Wrapper
// ============================================================================

struct RustCryptoDtlsInstance {
    dtls: dimpl::Dtls,
}

impl std::fmt::Debug for RustCryptoDtlsInstance {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RustCryptoDtlsInstance").finish()
    }
}

impl DtlsInstance for RustCryptoDtlsInstance {
    fn set_active(&mut self, active: bool) {
        self.dtls.set_active(active);
    }

    fn handle_packet(&mut self, packet: &[u8]) -> Result<(), DtlsImplError> {
        self.dtls.handle_packet(packet)
    }

    fn poll_output<'a>(&mut self, buf: &'a mut [u8]) -> DtlsOutput<'a> {
        self.dtls.poll_output(buf)
    }

    fn handle_timeout(&mut self, now: Instant) -> Result<(), DtlsImplError> {
        self.dtls.handle_timeout(now)
    }

    fn send_application_data(&mut self, data: &[u8]) -> Result<usize, DtlsImplError> {
        self.dtls.send_application_data(data)
    }

    fn is_active(&self) -> bool {
        self.dtls.is_active()
    }

    fn protocol_version(&self) -> Option<ProtocolVersion> {
        self.dtls.protocol_version()
    }

    fn is_closing(&self) -> bool {
        self.dtls.is_closing()
    }

    fn is_closed(&self) -> bool {
        self.dtls.is_closed()
    }

    fn close(&mut self) -> Result<(), DtlsImplError> {
        self.dtls.close()
    }
}

// ============================================================================
// Self-signed certificate (pure Rust; replaces dimpl's rcgen-based one)
// ============================================================================

/// Subject and issuer are the same name, and the certificate carries no extensions: a DTLS
/// peer is known by the fingerprint in the SDP, not by anything in the certificate.
struct SelfSigned(x509_cert::name::Name);

impl x509_cert::builder::profile::BuilderProfile for SelfSigned {
    fn get_issuer(&self, subject: &x509_cert::name::Name) -> x509_cert::name::Name {
        subject.clone()
    }

    fn get_subject(&self) -> x509_cert::name::Name {
        self.0.clone()
    }

    fn build_extensions(
        &self,
        _spk: x509_cert::spki::SubjectPublicKeyInfoRef<'_>,
        _issuer_spk: x509_cert::spki::SubjectPublicKeyInfoRef<'_>,
        _tbs: &x509_cert::certificate::TbsCertificate,
    ) -> x509_cert::builder::Result<Vec<x509_cert::ext::Extension>> {
        Ok(Vec::new())
    }
}

/// An ECDSA P-256 / SHA-256 certificate valid for a year, as dimpl's generator made: the same
/// names (O=DTLS, CN=DTLS Peer), a random 128-bit serial (it must differ across processes and
/// machines, or one browser refuses the second peer), and the key as PKCS#8 DER.
fn self_signed() -> Result<DtlsCert, Box<dyn std::error::Error>> {
    use p256::ecdsa::{DerSignature, SigningKey};
    use p256::elliptic_curve::Generate;
    use p256::pkcs8::EncodePrivateKey;
    use std::str::FromStr;
    use x509_cert::builder::{Builder, CertificateBuilder};
    use x509_cert::der::Encode;

    let key = SigningKey::generate();
    let mut serial = [0u8; 16];
    getrandom::fill(&mut serial).map_err(|e| e.to_string())?;
    // Positive, and with no leading zero byte to strip.
    serial[0] = (serial[0] & 0x7f) | 0x40;
    let builder = CertificateBuilder::new(
        SelfSigned(x509_cert::name::Name::from_str("CN=DTLS Peer,O=DTLS")?),
        x509_cert::serial_number::SerialNumber::new(&serial)?,
        x509_cert::time::Validity::from_now(std::time::Duration::from_secs(365 * 24 * 60 * 60))?,
        x509_cert::spki::SubjectPublicKeyInfo::from_key(key.verifying_key())?,
    )?;
    let cert = builder.build::<_, DerSignature>(&key)?;
    Ok(DtlsCert {
        certificate: cert.to_der()?,
        private_key: key.to_pkcs8_der()?.as_bytes().to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::pkcs8::DecodePrivateKey;
    use x509_cert::der::Decode;

    #[test]
    fn makes_a_self_signed_certificate_dimpl_can_use() {
        let a = RustCryptoDtlsProvider.generate_certificate().expect("a certificate");
        let b = RustCryptoDtlsProvider.generate_certificate().expect("a certificate");
        let cert = x509_cert::Certificate::from_der(&a.certificate).expect("DER certificate");
        assert_eq!(cert.tbs_certificate().subject(), cert.tbs_certificate().issuer());
        p256::ecdsa::SigningKey::from_pkcs8_der(&a.private_key).expect("PKCS#8 P-256 key");
        let serial = |c: &DtlsCert| x509_cert::Certificate::from_der(&c.certificate).unwrap().tbs_certificate().serial_number().clone();
        assert_ne!(serial(&a), serial(&b), "serials must differ");
        // dimpl takes it: a DTLS instance starts with it.
        RustCryptoDtlsProvider
            .new_dtls(&a, Instant::now(), DtlsVersion::Dtls12, None)
            .expect("dimpl accepts the certificate");
    }
}
