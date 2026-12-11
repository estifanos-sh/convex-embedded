//! iroh's TLS, vendored from iroh 1.7.0 `src/tls.rs` and `src/tls/{resolver,verifier,name}.rs`
//! (MIT OR Apache-2.0): TLS 1.3 with raw public keys (RFC 7250), mutual, Ed25519 only, SNI off,
//! no time or issuer check. The expected key travels as the synthetic server name
//! `<base32 dnssec of the key>.iroh.invalid`, never on the wire. Signing and verifying are ring's,
//! the provider QUIC already links, the key exchange [`GROUPS`] alone. Also, over a stream the
//! endpoint dials (`stream`), the relay's TLS: `WebPKI` roots, for its WebSocket and QUIC.

use std::sync::Arc;

use noq_proto::crypto::rustls::{QuicClientConfig, QuicServerConfig, X25519MLKEM768};
use ring::signature::{Ed25519KeyPair, KeyPair as _};
#[cfg(feature = "stream")]
use rustls::RootCertStore;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, SupportedKxGroup, verify_tls13_signature_with_raw_key};
use rustls::pki_types::{CertificateDer, ServerName, SubjectPublicKeyInfoDer, UnixTime, alg_id};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::sign::CertifiedKey;
use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, Error, PeerIncompatible,
    SignatureScheme,
};

use super::Key;

/// docs/spec/sync/contracts.yaml, Linked; docs/spec/sync/peers.yaml, Gated
pub static GROUPS: [&dyn SupportedKxGroup; 1] = [X25519MLKEM768];

/// iroh 1.7.0 `tls.rs`, `DEFAULT_MAX_TLS_TICKETS`.
const TICKETS: usize = 256;

/// The QUIC address discovery protocol iroh's relays answer on their QUIC port
/// (iroh-relay 1.7.0 `quic.rs`, `ALPN_QUIC_ADDR_DISC`).
#[cfg(feature = "stream")]
pub(crate) const QAD: &[u8] = b"/iroh-qad/0";

/// The synthetic server name a dial to `key` verifies against (iroh 1.7.0 `tls/name.rs`).
pub(crate) fn name(key: &Key) -> String {
    let mut name = key.label();
    name.push_str(".iroh.invalid");
    name
}

/// The key `name` spells, `None` for any other name.
fn named(name: &str) -> Option<Key> {
    Key::decode(name.strip_suffix(".iroh.invalid")?)
}

fn spki(key: &Key) -> SubjectPublicKeyInfoDer<'static> {
    rustls::sign::public_key_to_spki(&alg_id::ED25519, key.0)
}

/// The key a raw public key certificate carries, `None` for anything else.
pub(crate) fn certified(cert: &[u8]) -> Option<Key> {
    let tail = cert.get(cert.len().checked_sub(32)?..)?;
    let key = Key(tail.try_into().ok()?);
    (spki(&key).as_ref() == cert).then_some(key)
}

/// The endpoint's secret key, signing the handshake's `CertificateVerify` and the relay's
/// challenge.
pub(crate) struct Signer(Ed25519KeyPair);

impl Signer {
    pub(crate) fn new(secret: &[u8; 32]) -> Option<Self> {
        Ed25519KeyPair::from_seed_unchecked(secret).ok().map(Self)
    }

    pub(crate) fn key(&self) -> Key {
        let mut key = [0u8; 32];
        key.copy_from_slice(self.0.public_key().as_ref());
        Key(key)
    }

    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        let mut signature = [0u8; 64];
        signature.copy_from_slice(self.0.sign(message).as_ref());
        signature
    }
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Signer")
    }
}

#[derive(Debug)]
struct IdentityKey(Arc<Signer>);

impl rustls::sign::SigningKey for IdentityKey {
    fn choose_scheme(&self, offered: &[SignatureScheme]) -> Option<Box<dyn rustls::sign::Signer>> {
        offered
            .contains(&SignatureScheme::ED25519)
            .then(|| Box::new(Self(Arc::clone(&self.0))) as Box<dyn rustls::sign::Signer>)
    }

    fn algorithm(&self) -> rustls::SignatureAlgorithm {
        rustls::SignatureAlgorithm::ED25519
    }

    fn public_key(&self) -> Option<SubjectPublicKeyInfoDer<'_>> {
        Some(spki(&self.0.key()))
    }
}

impl rustls::sign::Signer for IdentityKey {
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        Ok(self.0.sign(message).to_vec())
    }

    fn scheme(&self) -> SignatureScheme {
        SignatureScheme::ED25519
    }
}

#[derive(Debug)]
struct Resolve(Arc<CertifiedKey>);

impl rustls::client::ResolvesClientCert for Resolve {
    fn resolve(&self, _: &[&[u8]], _: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }

    fn only_raw_public_keys(&self) -> bool {
        true
    }

    fn has_certs(&self) -> bool {
        true
    }
}

impl rustls::server::ResolvesServerCert for Resolve {
    fn resolve(&self, _: rustls::server::ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }

    fn only_raw_public_keys(&self) -> bool {
        true
    }
}

/// `CertificateVerify` over a raw Ed25519 key, the one scheme iroh signs with.
fn verified(
    message: &[u8],
    cert: &CertificateDer<'_>,
    dss: &DigitallySignedStruct,
    provider: &CryptoProvider,
) -> Result<HandshakeSignatureValid, Error> {
    if dss.scheme != SignatureScheme::ED25519 {
        return Err(Error::PeerIncompatible(
            PeerIncompatible::NoSignatureSchemesInCommon,
        ));
    }
    verify_tls13_signature_with_raw_key(
        message,
        &SubjectPublicKeyInfoDer::from(cert.as_ref()),
        dss,
        &provider.signature_verification_algorithms,
    )
}

#[derive(Debug)]
struct ServerCheck(Arc<CryptoProvider>);

impl ServerCertVerifier for ServerCheck {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        rest: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let ServerName::DnsName(name) = name else {
            return Err(Error::UnsupportedNameType);
        };
        let Some(key) = named(name.as_ref()) else {
            return Err(Error::InvalidCertificate(CertificateError::NotValidForName));
        };
        if !rest.is_empty() || spki(&key).as_ref() != end.as_ref() {
            return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::PeerIncompatible(PeerIncompatible::Tls12NotOffered))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verified(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

#[derive(Debug)]
struct ClientCheck(Arc<CryptoProvider>);

impl ClientCertVerifier for ClientCheck {
    fn offer_client_auth(&self) -> bool {
        true
    }

    fn verify_client_cert(
        &self,
        end: &CertificateDer<'_>,
        rest: &[CertificateDer<'_>],
        _: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        if !rest.is_empty() || certified(end.as_ref()).is_none() {
            return Err(Error::InvalidCertificate(CertificateError::UnknownIssuer));
        }
        Ok(ClientCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(Error::PeerIncompatible(PeerIncompatible::Tls12NotOffered))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verified(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ED25519]
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    fn requires_raw_public_keys(&self) -> bool {
        true
    }
}

/// The endpoint's TLS configurations, built once. rustls resumes a session only when the verifier
/// and resolver are the same `Arc`s it was issued under (iroh 1.7.0 `tls.rs`), so every dial
/// shares one client configuration.
pub(crate) struct Tls {
    pub(crate) signer: Arc<Signer>,
    pub(crate) client: Arc<QuicClientConfig>,
    pub(crate) server: Arc<QuicServerConfig>,
    #[cfg(feature = "stream")]
    pub(crate) relay: Arc<rustls::ClientConfig>,
    #[cfg(feature = "stream")]
    pub(crate) qad: Arc<QuicClientConfig>,
}

impl Tls {
    pub(crate) fn new(
        signer: Signer,
        offers: &[Vec<u8>],
        #[cfg(feature = "stream")] roots: RootCertStore,
    ) -> Result<Self, Error> {
        let provider = Arc::new(CryptoProvider {
            kx_groups: GROUPS.to_vec(),
            ..rustls::crypto::ring::default_provider()
        });
        let signer = Arc::new(signer);
        let cert = CertificateDer::from(spki(&signer.key()).as_ref().to_vec());
        let certified = CertifiedKey::new(vec![cert], Arc::new(IdentityKey(Arc::clone(&signer))));
        let resolve = Arc::new(Resolve(Arc::new(certified)));

        let mut client = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(ServerCheck(Arc::clone(&provider))))
            .with_client_cert_resolver(Arc::clone(&resolve) as Arc<_>);
        client.resumption = rustls::client::Resumption::store(Arc::new(
            rustls::client::ClientSessionMemoryCache::new(TICKETS),
        ));
        client.enable_sni = false;
        client.alpn_protocols = offers.to_vec();

        let mut server = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_client_cert_verifier(Arc::new(ClientCheck(Arc::clone(&provider))))
            .with_cert_resolver(resolve);
        server.alpn_protocols = offers.to_vec();

        #[cfg(feature = "stream")]
        let (relay, qad) = {
            let relay = rustls::ClientConfig::builder_with_provider(Arc::clone(&provider))
                .with_protocol_versions(&[&rustls::version::TLS13])?
                .with_root_certificates(Arc::new(roots))
                .with_no_client_auth();
            let mut qad = relay.clone();
            qad.alpn_protocols = vec![QAD.to_vec()];
            (relay, qad)
        };

        Ok(Self {
            signer,
            client: Arc::new(QuicClientConfig::try_from(client).map_err(unsuited)?),
            server: Arc::new(QuicServerConfig::try_from(server).map_err(unsuited)?),
            #[cfg(feature = "stream")]
            relay: Arc::new(relay),
            #[cfg(feature = "stream")]
            qad: Arc::new(QuicClientConfig::try_from(qad).map_err(unsuited)?),
        })
    }
}

/// The `WebPKI` roots a relay's certificate is checked against when no others are given.
#[cfg(feature = "stream")]
pub(crate) fn roots() -> RootCertStore {
    RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unsuited<T>(_: T) -> Error {
    Error::General("the crypto provider has no QUIC initial suite".to_owned())
}
