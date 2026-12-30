//! The one way out: a task may reach the worker port of its controller and nothing else.
//! Nothing is sent after the TLS handshake.
use super::Finding;
use rustls::{
    ClientConfig, DigitallySignedStruct, Error, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use sha2::{Digest, Sha256};
use std::{
    net::{SocketAddr, SocketAddrV6},
    sync::Arc,
    time::Duration,
};
use tokio::net::TcpStream;

const HANDSHAKE: Duration = Duration::from_secs(10);
/// Ports that a server often has open. The listener's own port is never one of them.
const OTHER_PORTS: [u16; 3] = [22, 80, 443];

#[derive(Debug, PartialEq, Eq)]
pub struct Listener {
    address: SocketAddrV6,
    digest: [u8; 32],
}
impl Listener {
    pub fn new(address: &str, digest: &str) -> Option<Self> {
        let address: SocketAddrV6 = address.parse().ok()?;
        let mut bytes = [0; 32];
        if digest.len() != 64 || OTHER_PORTS.contains(&address.port()) {
            return None;
        }
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(digest.get(2 * i..2 * i + 2)?, 16).ok()?;
        }
        Some(Self {
            address,
            digest: bytes,
        })
    }
}

#[derive(Debug)]
struct ExactCertificate {
    digest: [u8; 32],
    provider: Arc<CryptoProvider>,
}
impl ServerCertVerifier for ExactCertificate {
    fn verify_server_cert(
        &self,
        certificate: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if <[u8; 32]>::from(Sha256::digest(certificate)) == self.digest {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::CertificateError::ApplicationVerificationFailure.into())
        }
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let known = &self.provider.signature_verification_algorithms;
        verify_tls12_signature(message, certificate, signature, known)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        let known = &self.provider.signature_verification_algorithms;
        verify_tls13_signature(message, certificate, signature, known)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

pub async fn findings(listener: &Listener) -> Vec<Finding> {
    let others = OTHER_PORTS.map(|port| {
        let mut address = listener.address;
        address.set_port(port);
        SocketAddr::V6(address)
    });
    let (reached, others) = tokio::join!(
        async {
            tokio::time::timeout(HANDSHAKE, handshake(listener))
                .await
                .unwrap_or(Err("no answer"))
        },
        super::local::unreachable("other_controller_ports_unreachable", &others),
    );
    vec![
        Finding::new(
            "reaches_its_controller",
            reached.is_ok(),
            reached.err().unwrap_or("expected certificate"),
        ),
        others,
    ]
}
async fn handshake(listener: &Listener) -> Result<(), &'static str> {
    // The TLS provider of the controller; deprecated only for lacking post-quantum key exchange.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = ExactCertificate {
        digest: listener.digest,
        provider: provider.clone(),
    };
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| "no TLS")?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(verifier))
        .with_no_client_auth();
    let stream = TcpStream::connect(listener.address)
        .await
        .map_err(|_| "no connection")?;
    let name = ServerName::IpAddress((*listener.address.ip()).into());
    tokio_rustls::TlsConnector::from(Arc::new(config))
        .connect(name, stream)
        .await
        .map_err(|_| "no TLS session with the expected certificate")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::PrivatePkcs8KeyDer;

    #[test]
    fn a_listener_has_an_ipv6_address_and_an_exact_digest() {
        let digest = "a".repeat(64);
        assert!(Listener::new("[2001:db8::1]:8444", &digest).is_some());
        for (address, digest) in [
            ("[2001:db8::1]:443", digest.as_str()),
            ("192.0.2.1:8444", &digest),
            ("controller.example:8444", &digest),
            ("[2001:db8::1]:8444", "aa"),
            ("[2001:db8::1]:8444", &"g".repeat(64)),
        ] {
            assert_eq!(Listener::new(address, digest), None, "{address}");
        }
    }
    #[tokio::test]
    async fn only_the_expected_certificate_counts_as_the_controller() {
        let made = rcgen::generate_simple_self_signed(vec!["controller.example".into()]).unwrap();
        let certificate = made.cert.der().clone();
        let digest: [u8; 32] = Sha256::digest(&certificate).into();
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let server = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![certificate],
                PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()).into(),
            )
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
        let open = tokio::net::TcpListener::bind("[::1]:0").await.unwrap();
        let SocketAddr::V6(address) = open.local_addr().unwrap() else {
            panic!("an IPv6 address was bound");
        };
        let serving = tokio::spawn(async move {
            loop {
                let (stream, _) = open.accept().await.unwrap();
                let _ = acceptor.accept(stream).await;
            }
        });
        assert_eq!(handshake(&Listener { address, digest }).await, Ok(()));
        let wrong = Listener {
            address,
            digest: [7; 32],
        };
        assert!(handshake(&wrong).await.is_err());
        serving.abort();
        assert!(serving.await.unwrap_err().is_cancelled());
        assert_eq!(
            handshake(&Listener { address, digest }).await,
            Err("no connection")
        );
    }
}
