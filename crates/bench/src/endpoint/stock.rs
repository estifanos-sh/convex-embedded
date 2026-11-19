//! The stock side of the endpoint gate, each run as its own process so the measured one holds only
//! the vendored endpoint: stock iroh 1.4.1 peers that dial it, a stock iroh endpoint it dials, and
//! stock `iroh-relay` 1.4.1 servers, one plain and one with TLS and QUIC address discovery.
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "a gate harness: a process or socket that fails its round ends the gate loudly"
)]

use std::io::BufRead as _;
use std::str::FromStr as _;

use host::endpoint::Protocol;
use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode, RelayUrl, SecretKey};

/// The runtime every link of the gate speaks (`bench/spoken.ts`, `STOCK`).
pub(crate) fn protocol() -> Protocol {
    Protocol {
        contract: "gate".to_owned(),
        schema: "0".to_owned(),
    }
}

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

async fn line() -> String {
    tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).ok();
        line
    })
    .await
    .unwrap_or_default()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        text.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        text.push(char::from(b"0123456789abcdef"[usize::from(byte & 15)]));
        text
    })
}

pub(crate) fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).expect("hex"))
        .collect()
}

/// A stock endpoint: through `relay` when given, with IP transports when `ip`, trusting `root` for
/// a TLS relay.
async fn bind(relay: Option<&str>, root: Option<&[u8]>, ip: bool) -> Endpoint {
    let mut builder = Endpoint::builder(presets::Minimal)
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

async fn take(recv: &mut iroh::endpoint::RecvStream, frame: &mut [u8]) -> usize {
    let mut len = [0u8; 2];
    recv.read_exact(&mut len).await.expect("read");
    let len = usize::from(u16::from_be_bytes(len));
    recv.read_exact(&mut frame[..len]).await.expect("read");
    len
}

/// `bench endpoint peer <how> <links> <frames> <size> <key> <port> [relay]`: `links` stock
/// endpoints, each one connection and one stream to the vendored endpoint, a warm-up echo each,
/// `ready`, then on `go` `frames` echoed in all, `done`, and on `end` closed.
pub(crate) fn peers(args: &[String]) {
    let [how, links, frames, size, key, port, rest @ ..] = args else {
        panic!("usage: peer <how> <links> <frames> <size> <key> <port> [relay]");
    };
    let links: usize = links.parse().expect("links");
    let frames: usize = frames.parse().expect("frames");
    let size: usize = size.parse().expect("size");
    let key: [u8; 32] = unhex(key).try_into().expect("key");
    let id = EndpointId::from_bytes(&key).expect("key");
    let port: u16 = port.parse().expect("port");
    let relay = rest.first().cloned();
    runtime().block_on(async move {
        let mut open = Vec::new();
        for _ in 0..links {
            let (endpoint, addr) = if how == "relay" {
                let url = relay.as_deref().expect("relay");
                (
                    bind(Some(url), None, false).await,
                    EndpointAddr::new(id).with_relay_url(RelayUrl::from_str(url).expect("url")),
                )
            } else {
                (
                    bind(None, None, true).await,
                    EndpointAddr::new(id).with_ip_addr(([127, 0, 0, 1], port).into()),
                )
            };
            let connection = endpoint.connect(addr, ALPN).await.expect("connect");
            let (mut send, mut recv) = connection.open_bi().await.expect("open");
            let mut wire = Vec::new();
            let mut frame = vec![0u8; 65_535];
            put(&mut send, &[1u8; 8], &mut wire).await;
            take(&mut recv, &mut frame).await;
            open.push((endpoint, connection, send, recv));
        }
        println!("ready");
        line().await;
        let each = frames / links;
        let tasks: Vec<_> = open
            .into_iter()
            .map(|(endpoint, connection, mut send, mut recv)| {
                tokio::spawn(async move {
                    let payload = vec![0x5au8; size];
                    let mut wire = Vec::new();
                    let mut frame = vec![0u8; 65_535];
                    for _ in 0..each {
                        put(&mut send, &payload, &mut wire).await;
                        assert_eq!(take(&mut recv, &mut frame).await, size);
                    }
                    (endpoint, connection, send, recv)
                })
            })
            .collect();
        let mut held = Vec::new();
        for task in tasks {
            held.push(task.await.expect("task"));
        }
        println!("done");
        line().await;
        for (_, connection, _, _) in &held {
            connection.close(0u32.into(), b"");
        }
        for (endpoint, _, _, _) in held {
            endpoint.close().await;
        }
    });
}

/// `bench endpoint target <relay> [root]`: one stock endpoint the vendored endpoint dials,
/// reachable on 127.0.0.1 and through `relay`, echoing every frame of every stream it accepts.
/// Prints `ready <key> <port>`; ends on `end`.
pub(crate) fn target(args: &[String]) {
    let relay = args.first().cloned();
    let root = args
        .get(1)
        .filter(|root| !root.is_empty())
        .map(|root| unhex(root));
    runtime().block_on(async move {
        let endpoint = bind(relay.as_deref(), root.as_deref(), true).await;
        endpoint.online().await;
        println!(
            "ready {} {}",
            hex(endpoint.id().as_bytes()),
            endpoint.bound_sockets()[0].port()
        );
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
        line().await;
        endpoint.close().await;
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

/// `bench endpoint relay`: three stock relays on 127.0.0.1, one over plain HTTP, one over TLS
/// with a self-signed certificate and QUIC address discovery on port 7842, and one over plain HTTP
/// that admits only [`TOKEN`]. Prints `ready <http url> <https url> <certificate> <gated url>`;
/// ends on `end`.
pub(crate) fn relays() {
    use iroh_relay::server::{
        CertConfig, QuicConfig, RelayConfig, Server, ServerConfig, TlsConfig,
    };
    runtime().block_on(async move {
        let mut config = ServerConfig::default();
        config.relay = Some(RelayConfig::new(([127, 0, 0, 1], 0)));
        let plain = Server::spawn(config).await.expect("plain relay");
        let mut gated = RelayConfig::new(([127, 0, 0, 1], 0));
        gated.access = std::sync::Arc::new(Gated);
        let mut config = ServerConfig::default();
        config.relay = Some(gated);
        let gated = Server::spawn(config).await.expect("gated relay");
        let (certs, server_config) =
            iroh_relay::server::testing::self_signed_tls_certs_and_config();
        let mut relay = RelayConfig::new(([127, 0, 0, 1], 0));
        relay.tls = Some(TlsConfig::new(
            ([127, 0, 0, 1], 0),
            CertConfig::Manual {
                server_config: server_config.clone(),
            },
        ));
        let mut quic = QuicConfig::new(([127, 0, 0, 1], QAD));
        quic.server_config = Some(server_config);
        let mut config = ServerConfig::default();
        config.relay = Some(relay);
        config.quic = Some(quic);
        let secure = Server::spawn(config).await.expect("secure relay");
        let https = secure.https_addr().expect("https");
        println!(
            "ready http://{} https://localhost:{} {} http://{}",
            plain.http_addr().expect("http"),
            https.port(),
            hex(certs[0].as_ref()),
            gated.http_addr().expect("gated http"),
        );
        line().await;
        plain.shutdown().await.ok();
        secure.shutdown().await.ok();
        gated.shutdown().await.ok();
    });
}
