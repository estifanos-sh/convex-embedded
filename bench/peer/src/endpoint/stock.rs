//! The stock side of the endpoint gate: stock iroh peers that dial the vendored endpoint, stock
//! iroh endpoints it dials, and stock `iroh-relay` servers, one plain, one with TLS and QUIC
//! address discovery, and one admitting by token (the iroh and `iroh-relay` releases the root
//! `Cargo.toml` pins). The `gate` runs them on a thread beside the
//! vendored endpoint.
#![expect(
    clippy::expect_used,
    reason = "a gate harness: a process or socket that fails its round ends the gate loudly"
)]

use std::str::FromStr as _;

use iroh::endpoint::presets;
use iroh::{Endpoint, RelayMap, RelayMode, RelayUrl, SecretKey};

/// The full form of [`protocol`]'s offers, the one a stock peer offers and accepts.
pub(crate) const ALPN: &[u8] = b"ce/gate/0";

/// The port the TLS relay answers QUIC address discovery on, the one iroh's relays use.
const QAD: u16 = 7842;

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
}

/// A stock endpoint: through `relay` when given, with IP transports when `ip`, trusting `root` for
/// a TLS relay.
async fn bind(relay: Option<&str>, root: Option<&[u8]>, ip: bool) -> Endpoint {
    built(Endpoint::builder(presets::Minimal), relay, root, ip).await
}

async fn built(
    builder: iroh::endpoint::Builder,
    relay: Option<&str>,
    root: Option<&[u8]>,
    ip: bool,
) -> Endpoint {
    let mut builder = builder
        .secret_key(SecretKey::generate())
        .alpns(vec![ALPN.to_vec()])
        .clear_ip_transports();
    builder = match relay {
        Some(url) => builder.relay_mode(RelayMode::Custom(RelayMap::from(
            RelayUrl::from_str(url).expect("url"),
        ))),
        None => builder.relay_mode(RelayMode::Disabled),
    };
    if let Some(root) = root {
        builder = builder.ca_tls_config(iroh::tls::CaTlsConfig::custom_roots([
            rustls::pki_types::CertificateDer::from(root.to_vec()),
        ]));
    }
    if ip {
        builder = builder.bind_addr("127.0.0.1:0").expect("bind addr");
    }
    builder.bind().await.expect("bind")
}

async fn put(send: &mut iroh::endpoint::SendStream, frame: &[u8], wire: &mut Vec<u8>) {
    wire.clear();
    wire.extend_from_slice(&u16::try_from(frame.len()).expect("frame").to_be_bytes());
    wire.extend_from_slice(frame);
    send.write_all(wire).await.expect("write");
}

/// Echoes every frame of every stream `endpoint` accepts, each a two-byte length and its bytes.
fn echo(endpoint: &Endpoint) {
    let accepting = endpoint.clone();
    tokio::spawn(async move {
        while let Some(incoming) = accepting.accept().await {
            tokio::spawn(async move {
                let Ok(connection) = incoming.await else {
                    return;
                };
                while let Ok((mut send, mut recv)) = connection.accept_bi().await {
                    tokio::spawn(async move {
                        let mut wire = Vec::new();
                        let mut frame = vec![0u8; 65_535];
                        loop {
                            let mut len = [0u8; 2];
                            if recv.read_exact(&mut len).await.is_err() {
                                return;
                            }
                            let len = usize::from(u16::from_be_bytes(len));
                            if recv.read_exact(&mut frame[..len]).await.is_err() {
                                return;
                            }
                            put(&mut send, &frame[..len], &mut wire).await;
                        }
                    });
                }
            });
        }
    });
}

/// The token the gated relay admits: a space and a slash, so a client that carries it in a URL
/// must percent-encode it.
pub(crate) const TOKEN: &str = "bench token/1";

/// Admits a client whose request carries [`TOKEN`], as an `Authorization: Bearer` header or a
/// `token` query parameter (`ClientRequest::auth_token`), and denies any other.
#[derive(Debug)]
struct Gated;

impl iroh_relay::server::AccessControl for Gated {
    fn on_connect(
        &self,
        request: &iroh_relay::server::ClientRequest,
    ) -> impl Future<Output = iroh_relay::server::Access> + Send {
        std::future::ready(if request.auth_token().as_deref() == Some(TOKEN) {
            iroh_relay::server::Access::Allow
        } else {
            iroh_relay::server::Access::Deny { reason: None }
        })
    }
}

/// Stock relays on 127.0.0.1, each told the URL its clients dial so it offers the relay protocol
/// v3: one over plain HTTP, one over TLS with a self-signed certificate and QUIC address discovery
/// on port 7842, and one over plain HTTP that admits only [`TOKEN`]; and one over plain HTTP told
/// no URL, which offers v2 at most.
struct Relays {
    plain: iroh_relay::server::Server,
    secure: iroh_relay::server::Server,
    gated: iroh_relay::server::Server,
    unbound: iroh_relay::server::Server,
    http: String,
    https: String,
    certificate: Vec<u8>,
    admits: String,
    older: String,
}

/// A listener on 127.0.0.1 at a port the system picks, and the URL a client dials it at.
fn listener(scheme: &str, host: &str) -> (std::net::TcpListener, String) {
    listener_at(scheme, host, 0)
}

fn listener_at(scheme: &str, host: &str, port: u16) -> (std::net::TcpListener, String) {
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).expect("listener");
    let port = listener.local_addr().expect("listener address").port();
    (listener, format!("{scheme}://{host}:{port}"))
}

fn urls(url: &str) -> iroh_relay::server::RelayUrls {
    iroh_relay::server::RelayUrls::new([RelayUrl::from_str(url).expect("url")]).expect("relay urls")
}

impl Relays {
    /// `public`: the port the plain relay binds and the URL its clients dial it at from elsewhere,
    /// such as a portal in front of it.
    async fn spawn(public: Option<(u16, &str)>) -> Self {
        use iroh_relay::server::{
            CertConfig, QuicConfig, RelayConfig, Server, ServerConfig, TlsConfig,
        };
        let (bound, http) = match public {
            Some((port, url)) => (listener_at("http", "127.0.0.1", port).0, url.to_owned()),
            None => listener("http", "127.0.0.1"),
        };
        let mut relay = RelayConfig::from_http_listener(bound).expect("plain relay");
        relay.relay_urls = Some(urls(&http));
        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        let plain = Server::spawn(config).await.expect("plain relay");
        let (bound, admits) = listener("http", "127.0.0.1");
        let mut relay = RelayConfig::from_http_listener(bound).expect("gated relay");
        relay.relay_urls = Some(urls(&admits));
        relay.access = std::sync::Arc::new(Gated);
        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        let gated = Server::spawn(config).await.expect("gated relay");
        let (certs, server_config) =
            iroh_relay::server::testing::self_signed_tls_certs_and_config();
        let (bound, https) = listener("https", "localhost");
        let mut relay = RelayConfig::new(([127, 0, 0, 1], 0));
        relay.tls = Some(
            TlsConfig::from_https_listener(
                bound,
                CertConfig::Manual {
                    server_config: server_config.clone(),
                },
            )
            .expect("secure relay"),
        );
        relay.relay_urls = Some(urls(&https));
        let mut quic = QuicConfig::new(([127, 0, 0, 1], QAD));
        quic.server_config = Some(server_config);
        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        config.quic = Some(quic);
        let secure = Server::spawn(config).await.expect("secure relay");
        let (bound, older) = listener("http", "127.0.0.1");
        let mut config = ServerConfig::default();
        config.relay = Some(RelayConfig::from_http_listener(bound).expect("unbound relay"));
        let unbound = Server::spawn(config).await.expect("unbound relay");
        Self {
            plain,
            secure,
            gated,
            unbound,
            http,
            https,
            certificate: certs[0].as_ref().to_vec(),
            admits,
            older,
        }
    }

    async fn shutdown(self) {
        self.plain.shutdown().await.ok();
        self.secure.shutdown().await.ok();
        self.gated.shutdown().await.ok();
        self.unbound.shutdown().await.ok();
    }
}

/// What the stock side of the gate serves: the relays' URLs, the TLS relay's certificate, and the
/// keys of a stock endpoint on the plain relay and one on the TLS relay.
pub(crate) struct Stock {
    pub(crate) http: String,
    pub(crate) https: String,
    pub(crate) certificate: Vec<u8>,
    pub(crate) admits: String,
    pub(crate) older: String,
    pub(crate) plain: [u8; 32],
    pub(crate) secure: [u8; 32],
    /// A stock endpoint whose TLS offers X25519 alone, on 127.0.0.1 at `classical.1`.
    pub(crate) classical: ([u8; 32], u16),
}

/// The stock side of the gate on a thread of its own: the [`Relays`] and an echoing stock endpoint
/// on each of the plain and TLS relays, reachable through it alone, until `end` sends.
pub(crate) fn serve(
    ready: std::sync::mpsc::Sender<Stock>,
    end: tokio::sync::oneshot::Receiver<()>,
) {
    runtime().block_on(async move {
        let relays = Relays::spawn(None).await;
        let plain = bind(Some(&relays.http), None, false).await;
        let secure = bind(Some(&relays.https), Some(&relays.certificate), false).await;
        let classical = built(
            Endpoint::builder(presets::Minimal).crypto_provider(std::sync::Arc::new(
                rustls::crypto::CryptoProvider {
                    kx_groups: vec![rustls::crypto::ring::kx_group::X25519],
                    ..rustls::crypto::ring::default_provider()
                },
            )),
            None,
            None,
            true,
        )
        .await;
        plain.online().await;
        secure.online().await;
        echo(&plain);
        echo(&secure);
        echo(&classical);
        ready
            .send(Stock {
                http: relays.http.clone(),
                https: relays.https.clone(),
                certificate: relays.certificate.clone(),
                admits: relays.admits.clone(),
                older: relays.older.clone(),
                plain: *plain.id().as_bytes(),
                secure: *secure.id().as_bytes(),
                classical: (
                    *classical.id().as_bytes(),
                    classical.bound_sockets()[0].port(),
                ),
            })
            .ok();
        end.await.ok();
        plain.close().await;
        secure.close().await;
        classical.close().await;
        relays.shutdown().await;
    });
}
