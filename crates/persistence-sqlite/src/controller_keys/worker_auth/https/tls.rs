//! Explicit TLS trust. Production accepts public PKI only; fixture roots have no
//! production constructor or runtime configuration switch.
use super::wire::ErrorCode;
use rustls::{
    ClientConfig, RootCertStore, ServerConfig,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub struct ServerIdentity {
    pub(in crate::controller_keys) config: Arc<ServerConfig>,
    pin: CertificatePin,
}
/// ADR 0057: SHA-256 of one exact certificate. A worker reads it together with its
/// one-use secret and then accepts no other controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CertificatePin([u8; 32]);
impl CertificatePin {
    pub fn of(certificate: &CertificateDer<'_>) -> Self {
        Self(Sha256::digest(certificate).into())
    }
}
impl TryFrom<String> for CertificatePin {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        const INVALID: &str = "invalid certificate pin";
        let mut pin = Self([0; 32]);
        for (i, byte) in pin.0.iter_mut().enumerate() {
            let digits = value.get(2 * i..2 * i + 2).ok_or(INVALID)?;
            *byte = u8::from_str_radix(digits, 16).map_err(|_| INVALID)?;
        }
        // Exactly one spelling: no sign, capital letter or further digit.
        if String::from(pin) != value {
            return Err(INVALID);
        }
        Ok(pin)
    }
}
impl From<CertificatePin> for String {
    fn from(pin: CertificatePin) -> Self {
        crate::hex(pin.0)
    }
}
fn roots() -> RootCertStore {
    RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
}
fn own_root(chain: &[CertificateDer<'static>]) -> Result<RootCertStore, ErrorCode> {
    let mut roots = RootCertStore::empty();
    let last = chain.last().ok_or(ErrorCode::InvalidProtocol)?;
    roots
        .add(last.clone())
        .map_err(|_| ErrorCode::InvalidProtocol)?;
    Ok(roots)
}
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(crate::tls_provider())
}
fn protocols() -> [&'static rustls::SupportedProtocolVersion; 2] {
    [&rustls::version::TLS13, &rustls::version::TLS12]
}
impl ServerIdentity {
    /// Trusted controller-host configuration, not an HTTP configuration endpoint.
    /// Rotation constructs a new validated identity and restarts the listener;
    /// SQLite credentials and receipts are preserved. Private/test CA roots are
    /// unsupported until a separately reviewed deployment trust policy exists.
    pub fn from_der(
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
        name: &str,
    ) -> Result<Self, ErrorCode> {
        public_validity_with(roots(), &chain, name, now()?)?;
        Self::build(chain, key)
    }
    /// Verifies a public chain for `name` exactly as [`Self::from_der`] does, and returns
    /// the last second (Unix time) at which it still verifies: the earliest expiry in the
    /// chain. Used to check renewed files before a restart and to report renewal need.
    pub fn public_validity(
        chain: &[CertificateDer<'static>],
        key: PrivateKeyDer<'static>,
        name: &str,
    ) -> Result<u64, ErrorCode> {
        checked_validity(roots(), chain, key, name, now()?)
    }
    /// The identity shown only to a trusted reverse proxy (ADR 0052) or to workers (ADR
    /// 0057), which trust exactly this certificate. Browsers never see it, so it may come
    /// from the host itself. Name, dates, chain and key are checked as for a public one, with the last
    /// configured certificate as the root.
    pub fn from_own_der(
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
        name: &str,
    ) -> Result<Self, ErrorCode> {
        public_validity_with(own_root(&chain)?, &chain, name, now()?)?;
        Self::build(chain, key)
    }
    /// [`Self::public_validity`] for the chain of [`Self::from_own_der`].
    pub fn own_validity(
        chain: &[CertificateDer<'static>],
        key: PrivateKeyDer<'static>,
        name: &str,
    ) -> Result<u64, ErrorCode> {
        checked_validity(own_root(chain)?, chain, key, name, now()?)
    }
    fn build(
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
    ) -> Result<Self, ErrorCode> {
        let pin = CertificatePin::of(chain.first().ok_or(ErrorCode::InvalidProtocol)?);
        let mut config = ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&protocols())
            .map_err(|_| ErrorCode::Unavailable)?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(|_| ErrorCode::InvalidProtocol)?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        config.max_early_data_size = 0;
        Ok(Self {
            config: Arc::new(config),
            pin,
        })
    }
    pub fn pin(&self) -> CertificatePin {
        self.pin
    }
    /// RC-04 offline-validation identity: a locally generated certificate for
    /// a loopback-only listener (enforced by configuration validation). No
    /// WebPKI trust is claimed. Exists only in the offline build.
    #[cfg(feature = "offline-validation")]
    pub(in crate::controller_keys) fn offline(
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
    ) -> Result<Self, ErrorCode> {
        if chain.is_empty() || chain.len() > 8 || chain.iter().any(|c| c.len() > 16384) {
            return Err(ErrorCode::InvalidProtocol);
        }
        Self::build(chain, key)
    }
    #[cfg(test)]
    pub(in crate::controller_keys) fn fixture(
        chain: Vec<CertificateDer<'static>>,
        key: PrivateKeyDer<'static>,
    ) -> Self {
        Self::build(chain, key).unwrap()
    }
}
fn now() -> Result<u64, ErrorCode> {
    Ok(UnixTime::now().as_secs())
}
fn checked_validity(
    roots: RootCertStore,
    chain: &[CertificateDer<'static>],
    key: PrivateKeyDer<'static>,
    name: &str,
    now: u64,
) -> Result<u64, ErrorCode> {
    let until = public_validity_with(roots, chain, name, now)?;
    // Also proves the private key matches the leaf certificate.
    ServerIdentity::build(chain.to_vec(), key)?;
    Ok(until)
}
fn public_validity_with(
    roots: RootCertStore,
    chain: &[CertificateDer<'static>],
    name: &str,
    now: u64,
) -> Result<u64, ErrorCode> {
    // A URL writes an IPv6 address in brackets.
    let name = name
        .strip_prefix('[')
        .and_then(|n| n.strip_suffix(']'))
        .unwrap_or(name);
    let name = ServerName::try_from(name.to_owned()).map_err(|_| ErrorCode::InvalidProtocol)?;
    let leaf = chain.first().ok_or(ErrorCode::InvalidProtocol)?;
    if chain.len() > 8 || chain.iter().any(|c| c.len() > 16384) {
        return Err(ErrorCode::InvalidProtocol);
    }
    let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider())
        .build()
        .map_err(|_| ErrorCode::Unavailable)?;
    let verifies = |at: u64| {
        verifier
            .verify_server_cert(
                leaf,
                &chain[1..],
                &name,
                &[],
                UnixTime::since_unix_epoch(std::time::Duration::from_secs(at)),
            )
            .is_ok()
    };
    valid_until(now, verifies).ok_or(ErrorCode::Unauthenticated)
}
/// The last second at which `verifies` holds, given that it holds at `now` and validity is
/// one interval. Publicly trusted certificates last at most 398 days, so a chain still
/// valid ten years from now is refused rather than searched further.
fn valid_until(now: u64, verifies: impl Fn(u64) -> bool) -> Option<u64> {
    let mut low = now;
    let mut high = now.checked_add(10 * 366 * 86400)?;
    if !verifies(low) || verifies(high) {
        return None;
    }
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if verifies(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    Some(low)
}
#[cfg(test)]
pub(in crate::controller_keys) fn fixture_validity(
    root: CertificateDer<'static>,
    chain: &[CertificateDer<'static>],
    name: &str,
    now: u64,
) -> Result<u64, ErrorCode> {
    let mut r = RootCertStore::empty();
    r.add(root).map_err(|_| ErrorCode::InvalidProtocol)?;
    public_validity_with(r, chain, name, now)
}
pub(in crate::controller_keys) fn client() -> Result<Arc<ClientConfig>, ErrorCode> {
    client_with_roots(roots())
}
/// Accepts one exact certificate, which must also be valid now for the requested name.
#[derive(Debug)]
struct PinnedServer {
    pin: CertificatePin,
    algorithms: WebPkiSupportedAlgorithms,
}
impl ServerCertVerifier for PinnedServer {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let refused = rustls::CertificateError::ApplicationVerificationFailure;
        if CertificatePin::of(end_entity) != self.pin {
            return Err(refused.into());
        }
        let own = own_root(&[end_entity.clone().into_owned()]).map_err(|_| refused.clone())?;
        WebPkiServerVerifier::builder_with_provider(Arc::new(own), provider())
            .build()
            .map_err(|_| refused)?
            .verify_server_cert(end_entity, &[], name, ocsp, now)
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}
pub(in crate::controller_keys) fn pinned_verifier(
    pin: CertificatePin,
) -> Arc<dyn ServerCertVerifier> {
    Arc::new(PinnedServer {
        pin,
        algorithms: provider().signature_verification_algorithms,
    })
}
/// A worker's only trust: the certificate named next to its one-use secret.
pub(in crate::controller_keys) fn pinned_client(
    pin: CertificatePin,
) -> Result<Arc<ClientConfig>, ErrorCode> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&protocols())
        .map_err(|_| ErrorCode::Unavailable)?
        .dangerous()
        .with_custom_certificate_verifier(pinned_verifier(pin))
        .with_no_client_auth();
    Ok(worker_protocol(config))
}
fn worker_protocol(mut config: ClientConfig) -> Arc<ClientConfig> {
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.enable_early_data = false;
    Arc::new(config)
}
fn client_with_roots(roots: RootCertStore) -> Result<Arc<ClientConfig>, ErrorCode> {
    let config = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&protocols())
        .map_err(|_| ErrorCode::Unavailable)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(worker_protocol(config))
}
#[cfg(test)]
pub(in crate::controller_keys) fn fixture_client(
    root: CertificateDer<'static>,
) -> Arc<ClientConfig> {
    let mut r = RootCertStore::empty();
    r.add(root).unwrap();
    client_with_roots(r).unwrap()
}

/// RC-04 offline build only: the separate verifier process trusts exactly the host's offline
/// certificate, never public PKI.
#[cfg(feature = "offline-validation")]
pub(in crate::controller_keys::worker_auth) fn offline_client(
    root: CertificateDer<'static>,
) -> Result<Arc<ClientConfig>, ErrorCode> {
    let mut r = RootCertStore::empty();
    r.add(root).map_err(|_| ErrorCode::InvalidProtocol)?;
    client_with_roots(r)
}

pub(in crate::controller_keys::worker_auth) struct SecretBytes(pub zeroize::Zeroizing<Vec<u8>>);
impl AsRef<[u8]> for SecretBytes {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
#[cfg(test)]
mod validity_tests {
    use super::*;
    fn roots_with(root: CertificateDer<'static>) -> RootCertStore {
        let mut r = RootCertStore::empty();
        r.add(root).unwrap();
        r
    }
    fn seconds(year: i32) -> u64 {
        // 00:00:00 UTC on 1 January of `year`, for years after 1970.
        let days: i64 = (1970..year)
            .map(|y| {
                if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                    366
                } else {
                    365
                }
            })
            .sum();
        (days * 86400) as u64
    }
    #[test]
    fn the_search_finds_the_last_valid_second_and_refuses_implausible_chains() {
        assert_eq!(valid_until(10, |t| t <= 1_000), Some(1_000));
        assert_eq!(valid_until(10, |t| t <= 10), Some(10));
        assert_eq!(valid_until(10, |t| t <= 9), None);
        assert_eq!(valid_until(10, |_| true), None);
        assert_eq!(valid_until(u64::MAX - 1, |_| true), None);
    }
    /// The chain letsencrypt.org served on 2026-12-27: a leaf, YE1, Root YE and Root X2,
    /// the default for ECDSA certificates. It must verify against the shipped public roots.
    #[test]
    fn the_default_public_ecdsa_chain_verifies_against_the_shipped_roots() {
        use rustls::pki_types::pem::PemObject;
        let pem = include_bytes!("testdata/letsencrypt-ecdsa-chain.pem");
        let chain: Vec<_> = CertificateDer::pem_slice_iter(pem)
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(chain.len(), 4);
        let captured = 1_798_329_600; // 2026-12-27 00:00:00 UTC
        let leaf_expiry = 1_804_445_595; // 2027-03-07 18:53:15 UTC
        let validity = |chain: &[_], name| public_validity_with(roots(), chain, name, captured);
        assert_eq!(validity(&chain, "letsencrypt.org"), Ok(leaf_expiry));
        assert!(validity(&chain, "control.example.org").is_err());
        assert!(validity(&chain[..1], "letsencrypt.org").is_err());
    }
    #[test]
    fn a_proxied_identity_may_be_private_but_not_wrong_or_expired() {
        let issue = |name: &str, until: i32| {
            let mut p = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
            p.not_before = rcgen::date_time_ymd(2020, 1, 1);
            p.not_after = rcgen::date_time_ymd(until, 1, 1);
            let key = rcgen::KeyPair::generate().unwrap();
            let chain = vec![p.self_signed(&key).unwrap().der().clone()];
            let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der());
            (chain, PrivateKeyDer::from(key))
        };
        let name = "control.example.org";
        let (chain, key) = issue(name, 2030);
        assert!(ServerIdentity::from_der(chain.clone(), key.clone_key(), name).is_err());
        assert!(ServerIdentity::from_own_der(chain.clone(), key.clone_key(), name).is_ok());
        assert!(ServerIdentity::own_validity(&chain, key.clone_key(), name).is_ok());
        assert!(ServerIdentity::from_own_der(chain.clone(), key, "other.example.org").is_err());
        let (expired, expired_key) = issue(name, 2021);
        assert!(ServerIdentity::from_own_der(expired, expired_key, name).is_err());
        let (_, other_key) = issue(name, 2030);
        assert!(ServerIdentity::from_own_der(chain, other_key.clone_key(), name).is_err());
        assert!(ServerIdentity::from_own_der(vec![], other_key, name).is_err());
    }
    #[test]
    fn the_earliest_expiry_in_a_verified_chain_is_reported_to_the_second() {
        let mut ca = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        ca.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        ca.not_before = rcgen::date_time_ymd(2030, 1, 1);
        ca.not_after = rcgen::date_time_ymd(2040, 1, 1);
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let root = ca.self_signed(&ca_key).unwrap().der().clone();
        let issuer = rcgen::Issuer::new(ca, ca_key);
        let leaf = |name: &str, until: i32| {
            let mut p = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
            p.not_before = rcgen::date_time_ymd(2030, 1, 1);
            p.not_after = rcgen::date_time_ymd(until, 1, 1);
            let k = rcgen::KeyPair::generate().unwrap();
            let cert = p.signed_by(&k, &issuer).unwrap().der().clone();
            (cert, PrivateKeyDer::Pkcs8(k.serialize_der().into()))
        };
        let chain = vec![leaf("control.example.org", 2031).0];
        let now = seconds(2030) + 86400;
        assert_eq!(
            fixture_validity(root.clone(), &chain, "control.example.org", now),
            Ok(seconds(2031))
        );
        // Wrong name, expired, not yet valid, empty and untrusted chains are refused.
        assert!(fixture_validity(root.clone(), &chain, "other.example.org", now).is_err());
        assert!(
            fixture_validity(
                root.clone(),
                &chain,
                "control.example.org",
                seconds(2031) + 1
            )
            .is_err()
        );
        assert!(
            fixture_validity(root.clone(), &chain, "control.example.org", seconds(2029)).is_err()
        );
        assert!(fixture_validity(root.clone(), &[], "control.example.org", now).is_err());
        let stranger = rcgen::KeyPair::generate().unwrap();
        let other = rcgen::CertificateParams::new(Vec::<String>::new())
            .unwrap()
            .self_signed(&stranger)
            .unwrap()
            .der()
            .clone();
        assert!(fixture_validity(other, &chain, "control.example.org", now).is_err());
        // The private key must belong to the leaf.
        let (cert, key) = leaf("control.example.org", 2031);
        let (_, other_key) = leaf("control.example.org", 2031);
        let chain = vec![cert];
        assert_eq!(
            checked_validity(
                roots_with(root.clone()),
                &chain,
                key,
                "control.example.org",
                now
            ),
            Ok(seconds(2031))
        );
        assert!(
            checked_validity(
                roots_with(root.clone()),
                &chain,
                other_key,
                "control.example.org",
                now
            )
            .is_err()
        );
        // Production verification never trusts a private root.
        assert!(
            ServerIdentity::public_validity(
                &chain,
                PrivateKeyDer::Pkcs8(rcgen::KeyPair::generate().unwrap().serialize_der().into()),
                "control.example.org"
            )
            .is_err()
        );
    }
}
