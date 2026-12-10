//! An iroh-wire-compatible endpoint with no IO, no clock and no thread (`iroh-vendor.md`): noq-proto,
//! iroh 1.6.0's QUIC with multipath and n0's NAT traversal, under iroh's TLS and transport
//! settings, with the relay as one more QUIC path behind a mapped address. The owner of its
//! sockets (the native loop's `host::endpoint::Net`, or the browser worker) feeds it datagrams,
//! relay bytes and the time, performs the transmits it hands back, and waits for its one deadline:
//! the earliest of its connections' loss, idle and probe timers.
//!
//! One endpoint on every host, its relay carried two ways ([`Carrier`]): over a byte stream the
//! host dials (`stream`: the HTTP upgrade, the WebSocket's framing and TLS to the relay are the
//! endpoint's, with address discovery at the relay's QUIC port), or over a WebSocket the host
//! opened itself, a browser worker's, one binary message a relay frame. A browser has no UDP, so
//! its links are relayed only.
//!
//! A link is one connection and its bidirectional streams, each a reliable ordered stream of
//! bytes: the principal stream, numbered 0, which the dialer opens and writes first, since a QUIC
//! stream reaches its peer with its first bytes, and one for each room both ends hold
//! (docs/spec/sync/peers.yaml, Room), which either end opens on its core's word and writes at
//! once, numbered by its QUIC stream id, never 0.
//!
//! What iroh runs on clocks runs here on events (`docs/spec/principles.yaml`, Events):
//!
//! - a NAT traversal round starts when an address is learned, ours (a network change, the
//!   relay's observation of us) or the peer's (its `ADD_ADDRESS`, iroh's old `CallMeMaybe`),
//!   never on iroh's 5 s retry or 60 s upgrade check;
//! - address discovery against the relay runs once a network change, not every 20 to 26 s;
//! - the relay is dead when its socket closes or errs, not when a ping of ours goes unanswered;
//! - no keep-alive and no idle deadline: a link ends on a close, a fault or a stateless reset
//!   (docs/spec/sync/peers.yaml, Connection).

mod backoff;
mod owed;
pub mod peer;
mod relay;
mod socket;
mod tls;
mod unsent;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Instant;

use bytes::{Bytes, BytesMut};
use noq_proto::{
    ClientConfig, Connection, ConnectionError, ConnectionHandle, DatagramEvent, Dir, EcnCodepoint,
    EndpointConfig, Event as Quic, FourTuple, PathEvent, PathId, PathStatus, ServerConfig,
    StreamEvent, StreamId, TransportConfig, VarInt,
};

pub use backoff::Backoff;
pub use owed::Owed;
pub use relay::{MESSAGE, Outbound};
pub use socket::{Dial, Held, PROTOCOL, Socket, Told};
pub use unsent::Unsent;

use peer::{Connected, Effect, Side, State};
use relay::{Received, Relay};
use tls::Tls;

/// iroh 1.6.0 `socket.rs`, `MAX_MULTIPATH_PATHS` and `MAX_QNT_ADDRESSES`.
const PATHS: u32 = 8;
const CANDIDATES: u8 = 32;

/// The relay's QUIC address discovery port (iroh-relay 1.6.0 `defaults.rs`).
#[cfg(feature = "stream")]
const QAD_PORT: u16 = 7842;

/// docs/spec/sync/peers.yaml, Connection
const RESET: &str = "convex-embedded endpoint 2026-12-10 stateless reset";
const CIDS: &str = "convex-embedded endpoint 2026-12-10 connection ids";

/// iroh-relay 1.6.0 `quic.rs`, `QUIC_ADDR_DISC_CLOSE_CODE` and its reason.
const QAD_CLOSE: u32 = 1;
const QAD_REASON: &[u8] = b"finished";

/// An endpoint's id: its Ed25519 public key.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Key(pub [u8; 32]);

/// RFC 4648's extended hex alphabet, lowercase: the DNSSEC base32 iroh names an endpoint by.
const DNSSEC: &[u8; 32] = b"0123456789abcdefghijklmnopqrstuv";

impl Key {
    /// The key as one DNS label, 52 characters of [`DNSSEC`]: the name a TLS dial verifies and
    /// the DNS-SD advertisement's (docs/spec/sync/peers.yaml, Advertised).
    #[must_use]
    pub fn label(&self) -> String {
        let mut label = String::with_capacity(52 + 13);
        let mut bits = 0u32;
        let mut held = 0u32;
        for byte in self.0 {
            bits = (bits << 8) | u32::from(byte);
            held += 8;
            while held >= 5 {
                held -= 5;
                label.push(char::from(DNSSEC[((bits >> held) & 31) as usize]));
            }
        }
        if held > 0 {
            label.push(char::from(DNSSEC[((bits << (5 - held)) & 31) as usize]));
        }
        label
    }

    /// The key `label` spells, `None` for any other text.
    #[must_use]
    pub fn decode(label: &str) -> Option<Self> {
        if label.len() != 52 {
            return None;
        }
        let mut key = [0u8; 32];
        let mut bits = 0u64;
        let mut held = 0u32;
        let mut at = 0;
        for symbol in label.bytes() {
            let value = DNSSEC.iter().position(|known| *known == symbol)?;
            bits = (bits << 5) | value as u64;
            held += 5;
            if held >= 8 {
                held -= 8;
                *key.get_mut(at)? = (bits >> held).to_be_bytes()[7];
                at += 1;
            }
        }
        (at == 32 && bits & ((1 << held) - 1) == 0).then_some(Self(key))
    }
}

/// A relay, as iroh names one: `https://host[:port]`, or `http://host:port` for a local one.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Url {
    pub host: String,
    pub port: u16,
    pub secure: bool,
    /// The path the relay is served under, which ends in `/`: its WebSocket is `relay` beneath it
    /// (iroh-relay 1.6.0 `RelayUrl`, `RELAY_RELATIVE_PATH`).
    pub path: String,
}

impl Url {
    /// A relay's `http`, `https`, `ws` or `wss` URL, its userinfo, query and fragment dropped as
    /// iroh-relay's canonical form drops them; `None` for any other, or a host that is empty, not
    /// ASCII, or ends in more than one dot.
    #[must_use]
    pub fn decode(text: &str) -> Option<Self> {
        let (secure, rest) = match text.split_once("://")? {
            ("https" | "wss", rest) => (true, rest),
            ("http" | "ws", rest) => (false, rest),
            _ => return None,
        };
        let (authority, rest) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
        let authority = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !authority.ends_with(']') => (host, port.parse().ok()?),
            _ => (authority, if secure { 443 } else { 80 }),
        };
        let host = host.trim_start_matches('[').trim_end_matches(']');
        let bare = host.strip_suffix('.').unwrap_or(host);
        if bare.is_empty() || bare.ends_with('.') || !host.is_ascii() {
            return None;
        }
        let mut path = String::from("/");
        path.push_str(rest.split(['?', '#']).next()?.trim_start_matches('/'));
        if !path.ends_with('/') {
            path.push('/');
        }
        Some(Self {
            host: host.to_owned(),
            port,
            secure,
            path,
        })
    }

    /// The URL a relay's handshake signs (iroh-relay 1.6.0 `RelayUrl::signature_canonical`):
    /// `http` or `https`, the host in lowercase without its trailing dot, the port only where it
    /// is not the scheme's, and the path; so every spelling of one relay signs alike.
    fn canonical(&self) -> String {
        let bare = self.host.strip_suffix('.').unwrap_or(&self.host);
        let host = if let Ok(ip) = bare.parse::<Ipv6Addr>() {
            format!("[{ip}]")
        } else if let Ok(ip) = bare.parse::<Ipv4Addr>() {
            ip.to_string()
        } else {
            bare.to_ascii_lowercase()
        };
        let (scheme, default) = if self.secure {
            ("https", 443)
        } else {
            ("http", 80)
        };
        if self.port == default {
            format!("{scheme}://{host}{}", self.path)
        } else {
            format!("{scheme}://{host}:{}{}", self.port, self.path)
        }
    }

    fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// The runtime a link speaks, the one gate its handshake holds (docs/spec/sync/peers.yaml, Gated):
/// the wire contract and the schema, offered as `ce/<contract>/<schema>` and then `ce/<contract>`,
/// so another contract fails the TLS handshake and another schema negotiates the short form.
pub struct Protocol {
    pub contract: String,
    pub schema: String,
}

impl Protocol {
    /// The application protocols each end offers, in order.
    #[must_use]
    pub fn offers(&self) -> [Vec<u8>; 2] {
        let short = format!("ce/{}", self.contract);
        [
            format!("{short}/{}", self.schema).into_bytes(),
            short.into_bytes(),
        ]
    }
}

// docs/spec/errors/codes.yaml, PeerRefused
/// Why a link was refused: the reasons of `EMBEDDED_PEER_REFUSED`, each its own QUIC application
/// close code, so the far end reads the reason from the close alone. Another contract is refused
/// by TLS itself, its `no_application_protocol` alert.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    Contract,
    Schema,
    Identity,
    Limit,
}

impl Refusal {
    /// The reason's name, as `EMBEDDED_PEER_REFUSED`'s `data.reason` spells it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Contract => "contract",
            Self::Schema => "schema",
            Self::Identity => "identity",
            Self::Limit => "limit",
        }
    }

    /// The reason `name` spells, none when it spells none.
    #[must_use]
    pub fn decode(name: &str) -> Option<Self> {
        [Self::Contract, Self::Schema, Self::Identity, Self::Limit]
            .into_iter()
            .find(|refusal| refusal.name() == name)
    }

    const fn code(self) -> u32 {
        match self {
            Self::Contract => 1,
            Self::Schema => 2,
            Self::Identity => 3,
            Self::Limit => 4,
        }
    }

    fn coded(code: VarInt) -> Option<Self> {
        match code.into_inner() {
            1 => Some(Self::Contract),
            2 => Some(Self::Schema),
            3 => Some(Self::Identity),
            4 => Some(Self::Limit),
            _ => None,
        }
    }
}

/// TLS's `no_application_protocol` alert as QUIC's `CRYPTO_ERROR` carries it (RFC 9001 4.8).
const NO_APPLICATION_PROTOCOL: u64 = 0x100 + 120;

/// What an endpoint is opened with, beside its seed.
pub struct Config {
    /// The runtime its links speak.
    pub protocol: Protocol,
    /// The relay it is reachable through, and the bearer token that relay admits.
    pub relay: Option<(Url, Option<String>)>,
    /// The certificates a relay's is checked against, DER; `None` is the `WebPKI` roots.
    #[cfg(feature = "stream")]
    pub roots: Option<Vec<Vec<u8>>>,
}

/// What carries the relay's frames.
#[derive(Clone, Copy, Debug)]
pub enum Carrier {
    /// A byte stream the host dialed to the relay, at its address: the endpoint upgrades it to the
    /// WebSocket, frames its messages and, over `https`, seals them with TLS; and asks the relay's
    /// QUIC port at that address where it sees this endpoint from.
    #[cfg(feature = "stream")]
    Stream(SocketAddr),
    /// A WebSocket the host opened at the relay's `relay` under the subprotocol `iroh-relay-v3`,
    /// which did the upgrade and TLS itself: one binary message a relay frame.
    Socket,
}

/// A link, while open: the slot it holds, freed by its `Closed`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Link(pub u32);

/// Where to reach a peer: its key, the addresses an address book holds for it, and whether its
/// relay is ours.
pub struct Addr {
    pub key: Key,
    pub direct: Vec<SocketAddr>,
    pub relay: bool,
}

/// Why a link ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ended {
    /// The peer or this end closed it.
    Closed,
    /// The idle deadline a stock iroh peer advertised passed with nothing heard.
    Idle,
    /// Either end refused the link: TLS for another contract, the wrong key or no certificate,
    /// or an end's close with the reason's code.
    Refused(Refusal),
    /// The connection failed otherwise: a transport error past the handshake, or no version or
    /// connection id left to speak.
    Lost,
}

/// Why the relay's connection is down.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Down {
    Address,
    Tls,
    Upgrade,
    Version,
    Frame,
    Denied,
    Closed,
    Socket,
}

impl Down {
    /// The name a host reports this by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Address => "address",
            Self::Tls => "tls",
            Self::Upgrade => "upgrade",
            Self::Version => "version",
            Self::Frame => "frame",
            Self::Denied => "denied",
            Self::Closed => "closed",
            Self::Socket => "socket",
        }
    }
}

/// What the endpoint's step left for its owner, in order.
pub enum Event {
    /// A link's handshake completed and its peer's key is proven.
    Opened { link: Link, peer: Key, dialed: bool },
    /// Bytes of one of a link's streams, in order, borrowed from the datagram they arrived in.
    Received {
        link: Link,
        stream: u32,
        bytes: Bytes,
    },
    /// One of a link's streams takes bytes again after refusing some.
    Writable { link: Link, stream: u32 },
    /// The peer opened another stream on the link, its first bytes the next `Received` of it.
    Streamed { link: Link, stream: u32 },
    /// A link ended; its slot is free.
    Ended { link: Link, ended: Ended },
}

impl Ended {
    /// The name a host reports this by: a refusal's is its reason's.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Closed => "closed",
            Self::Idle => "idle",
            Self::Refused(refusal) => refusal.name(),
            Self::Lost => "lost",
        }
    }

    /// The end `name` spells, none when it spells none.
    #[must_use]
    pub fn decode(name: &str) -> Option<Self> {
        match name {
            "closed" => Some(Self::Closed),
            "idle" => Some(Self::Idle),
            "lost" => Some(Self::Lost),
            _ => Refusal::decode(name).map(Self::Refused),
        }
    }

    /// A handshake refusal is QUIC's `CRYPTO_ERROR`, a TLS alert (RFC 9000 20.1), raised here or
    /// sent by the peer: no common protocol is another contract, and any other alert `identity`,
    /// the wrong key, no certificate or a handshake TLS could not complete. An application close
    /// with a reason's code is that refusal; any other transport error is a loss.
    fn reason(reason: &ConnectionError) -> Self {
        let (code, otherwise) = match reason {
            ConnectionError::TimedOut => return Self::Idle,
            ConnectionError::ApplicationClosed(close) => {
                return Refusal::coded(close.error_code).map_or(Self::Closed, Self::Refused);
            }
            ConnectionError::Reset | ConnectionError::LocallyClosed => return Self::Closed,
            ConnectionError::VersionMismatch | ConnectionError::CidsExhausted => {
                return Self::Lost;
            }
            ConnectionError::TransportError(error) => (u64::from(error.code), Self::Lost),
            ConnectionError::ConnectionClosed(close) => (u64::from(close.error_code), Self::Closed),
        };
        match code {
            NO_APPLICATION_PROTOCOL => Self::Refused(Refusal::Contract),
            0x100..0x200 => Self::Refused(Refusal::Identity),
            _ => otherwise,
        }
    }
}

/// What the endpoint counted: the wire, copies and the step's turns.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counts {
    pub opened: u64,
    pub ended: u64,
    /// Connections drained and dropped, a link's or address discovery's.
    pub released: u64,
    /// QUIC datagrams over either carrier; `relay_in` and `relay_out` count the relayed share.
    pub datagrams_in: u64,
    pub datagrams_out: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub relay_in: u64,
    pub relay_out: u64,
    /// Bytes copied into a stream's send buffer.
    pub copied_send: u64,
    /// Bytes copied into the relay's outgoing buffer.
    pub copied_relay: u64,
    pub turns: u64,
    pub direct: u64,
    pub rounds: u64,
    pub reflexive: u64,
}

enum Role {
    Peer(State<Streams>),
    #[cfg_attr(
        not(feature = "stream"),
        expect(
            dead_code,
            reason = "address discovery asks the relay's QUIC port, which only a stream to the relay names"
        )
    )]
    Qad,
}

/// docs/spec/sync/peers.yaml, Connection, Room
#[derive(Debug, PartialEq, Eq)]
struct Streams {
    stream: Option<StreamId>,
    blocked: bool,
    rooms: BTreeMap<StreamId, bool>,
}

struct Slot {
    handle: ConnectionHandle,
    conn: Connection,
    role: Role,
    /// The relay-mapped addresses its packets came from or went to, each holding its mapping.
    relayed: Vec<u32>,
}

/// A relayed peer's key behind its mapped address, and how many connections hold the mapping: it
/// is released with the last of them, or at once when a datagram from that key reached none.
struct Route {
    key: Key,
    held: u32,
}

pub struct Endpoint {
    key: Key,
    /// The full offer, `ce/<contract>/<schema>`: a link that negotiated another is refused `schema`.
    full: Vec<u8>,
    quic: noq_proto::Endpoint,
    tls: Tls,
    transport: Arc<TransportConfig>,
    #[cfg(feature = "stream")]
    qad_transport: Arc<TransportConfig>,
    relay_url: Option<(Url, Option<String>)>,
    relay: Option<Relay>,
    mapped: BTreeMap<Key, u32>,
    keys: Vec<Option<Route>>,
    unmapped: Vec<u32>,
    /// Boxed, so a turn takes a connection out of its slot without moving it.
    slots: Vec<Option<Box<Slot>>>,
    free: Vec<u32>,
    by_handle: Vec<Option<u32>>,
    local: Vec<SocketAddr>,
    reflexive: Option<SocketAddr>,
    events: Vec<Event>,
    received: VecDeque<Received>,
    responses: Vec<(SocketAddr, Vec<u8>)>,
    scratch: Vec<u8>,
    marked: Vec<bool>,
    touched: Vec<u32>,
    deadlines: BTreeSet<(Instant, u32)>,
    armed: Vec<Option<Instant>>,
    #[cfg(feature = "stream")]
    nonce: u64,
    pub counts: Counts,
}

/// `fd15:70a:510b:1::/64`, iroh's relay-mapped subnet (iroh 1.6.0 `mapped_addrs.rs`), port 12345:
/// local names noq-proto addresses a relayed peer by, never on the wire.
fn relay_mapped(index: u32) -> SocketAddr {
    let [a, b, c, d] = index.to_be_bytes();
    let segments = [
        0xfd15,
        0x070a,
        0x510b,
        0x0001,
        0,
        0,
        u16::from_be_bytes([a, b]),
        u16::from_be_bytes([c, d]),
    ];
    SocketAddr::new(IpAddr::V6(Ipv6Addr::from(segments)), 12_345)
}

fn relay_index(addr: &SocketAddr) -> Option<u32> {
    let IpAddr::V6(ip) = addr.ip() else {
        return None;
    };
    let s = ip.segments();
    (s[..6] == [0xfd15, 0x070a, 0x510b, 0x0001, 0, 0])
        .then(|| u32::from(s[6]) << 16 | u32::from(s[7]))
}

/// Addresses as a dual-stack socket reports them (IPv4 as `::ffff:a.b.c.d`), so a relay path and a
/// direct one name a peer in one form.
#[must_use]
pub fn mapped(addr: SocketAddr) -> SocketAddr {
    match addr {
        SocketAddr::V4(v4) => SocketAddr::new(IpAddr::V6(v4.ip().to_ipv6_mapped()), v4.port()),
        v6 @ SocketAddr::V6(_) => v6,
    }
}

fn canonical(addr: SocketAddr) -> SocketAddr {
    SocketAddr::new(addr.ip().to_canonical(), addr.port())
}

/// The key `conn`'s far end proved in its certificate.
fn proven(conn: &Connection) -> Option<Key> {
    conn.crypto_session()
        .peer_identity()
        .and_then(|any| {
            any.downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
                .ok()
        })
        .and_then(|certs| certs.first().and_then(|cert| tls::certified(cert)))
}

/// Whether `conn` negotiated `full`, the offer naming this end's schema; another schema
/// negotiates the short offer.
fn speaks(conn: &Connection, full: &[u8]) -> bool {
    conn.crypto_session()
        .handshake_data()
        .and_then(|any| {
            any.downcast::<noq_proto::crypto::rustls::HandshakeData>()
                .ok()
        })
        .and_then(|data| data.protocol)
        .is_some_and(|protocol| protocol == full)
}

/// What `conn`'s handshake proved as it completed, `peer` the key dialed, and the key proven: no
/// key or another than the one dialed, another schema, a rejected 0-RTT that discarded the stream
/// a dialer opened before the handshake with bytes in it or with none, or proven.
fn connected(
    conn: &Connection,
    full: &[u8],
    peer: Option<Key>,
    stream: Option<StreamId>,
    early: bool,
) -> Connected {
    let Some(proven) = proven(conn).filter(|proven| peer.is_none_or(|peer| peer == *proven)) else {
        return Connected::Unproven;
    };
    let discarded =
        !conn.accepted_0rtt() && stream.is_some_and(|id| id.initiator() == noq_proto::Side::Client);
    match (speaks(conn, full), discarded, early) {
        (false, _, _) => Connected::Short,
        (true, true, true) => Connected::Discarded,
        (true, true, false) => Connected::Rewound(proven),
        (true, false, _) => Connected::Proven(proven),
    }
}

/// A room stream's number: its QUIC stream id, which is never the principal stream's 0, for the
/// dialer's first stream is the principal one.
fn numbered(id: StreamId) -> u32 {
    u32::try_from(u64::from(id)).unwrap_or(u32::MAX)
}

/// docs/spec/sync/peers.yaml, Connection
fn transport() -> TransportConfig {
    let mut config = TransportConfig::default();
    config.max_idle_timeout(None);
    config.max_concurrent_multipath_paths(PATHS);
    config.max_remote_nat_traversal_addresses(CANDIDATES);
    config.server_handshake_migration(true);
    config
}

/// The address discovery client's transport (iroh-relay 1.6.0 `quic.rs`), without its keep-alive:
/// the connection lives until its first observation, and takes no stream and no datagram.
#[cfg(feature = "stream")]
fn qad_transport() -> TransportConfig {
    let mut config = TransportConfig::default();
    config.initial_rtt(std::time::Duration::from_millis(111));
    config.receive_observed_address_reports(true);
    config.max_concurrent_uni_streams(VarInt::from_u32(0));
    config.max_concurrent_bidi_streams(VarInt::from_u32(0));
    config.datagram_receive_buffer_size(None);
    config
}

impl Endpoint {
    /// An endpoint whose key is derived from the Ed25519 `secret`, the device's key its store's
    /// secret slot holds (docs/spec/sync/keys.yaml, Slot), read where it lies and never copied.
    #[must_use]
    pub fn new(secret: &[u8; 32], config: Config) -> Option<Self> {
        let signer = tls::Signer::new(secret)?;
        let key = signer.key();
        let offers = config.protocol.offers();
        #[cfg(feature = "stream")]
        let tls = {
            let roots = match config.roots {
                Some(certs) => {
                    let mut store = rustls::RootCertStore::empty();
                    for cert in certs {
                        store
                            .add(rustls::pki_types::CertificateDer::from(cert))
                            .ok()?;
                    }
                    store
                }
                None => tls::roots(),
            };
            Tls::new(signer, &offers, roots).ok()?
        };
        #[cfg(not(feature = "stream"))]
        let tls = Tls::new(signer, &offers).ok()?;
        let transport = Arc::new(transport());
        let mut server = ServerConfig::with_crypto(Arc::clone(&tls.server) as Arc<_>);
        server.transport_config(Arc::clone(&transport));
        // docs/spec/sync/peers.yaml, Connection
        let reset = blake3::derive_key(RESET, secret);
        let mut endpoint = EndpointConfig::new(Arc::new(ring::hmac::Key::new(
            ring::hmac::HMAC_SHA256,
            &reset,
        )));
        let cids = blake3::derive_key(CIDS, secret);
        let cids = u64::from_le_bytes(cids.first_chunk().copied().unwrap_or_default());
        endpoint.cid_generator(Arc::new(move || {
            Box::new(noq_proto::HashedConnectionIdGenerator::from_key(cids))
        }));
        // iroh 1.6.0 `socket.rs`: a stock peer drops packets whose fixed bit is clear.
        endpoint.grease_quic_bit(false);
        let [full, _] = offers;
        Some(Self {
            key,
            full,
            quic: noq_proto::Endpoint::new(Arc::new(endpoint), Some(Arc::new(server)), true),
            tls,
            transport,
            #[cfg(feature = "stream")]
            qad_transport: Arc::new(qad_transport()),
            relay_url: config.relay,
            relay: None,
            mapped: BTreeMap::new(),
            keys: Vec::new(),
            unmapped: Vec::new(),
            slots: Vec::new(),
            free: Vec::new(),
            by_handle: Vec::new(),
            local: Vec::new(),
            reflexive: None,
            events: Vec::new(),
            received: VecDeque::new(),
            responses: Vec::new(),
            scratch: Vec::new(),
            marked: Vec::new(),
            touched: Vec::new(),
            deadlines: BTreeSet::new(),
            armed: Vec::new(),
            #[cfg(feature = "stream")]
            nonce: 0,
            counts: Counts::default(),
        })
    }

    #[must_use]
    pub const fn key(&self) -> Key {
        self.key
    }

    /// The relay this endpoint is reachable through, as configured.
    #[must_use]
    pub fn relay(&self) -> Option<&Url> {
        self.relay_url.as_ref().map(|(url, _)| url)
    }

    /// The largest UDP payload a peer sends this endpoint: the `max_udp_payload_size` it
    /// advertises, past which a peer's packets are not expected to be processed (RFC 9000
    /// 18.2), and the size stock iroh reads a datagram into.
    #[must_use]
    pub fn largest_datagram(&self) -> usize {
        usize::try_from(self.quic.config().get_max_udp_payload_size()).unwrap_or(usize::MAX)
    }

    /// The relay's WebSocket a host opens itself ([`Carrier::Socket`]): `relay` under its URL's
    /// path, and the relay's token as the `token` query parameter, which iroh-relay 1.6.0 reads
    /// where a browser cannot send an `Authorization` header (`ClientRequest::auth_token`, and its
    /// own Wasm client's `ClientBuilder::auth_token`).
    #[must_use]
    pub fn relay_socket(&self) -> Option<String> {
        let (url, token) = self.relay_url.as_ref()?;
        let mut text = String::with_capacity(32);
        text.push_str(if url.secure { "wss://" } else { "ws://" });
        text.push_str(&url.authority());
        text.push_str(&url.path);
        text.push_str("relay");
        if let Some(token) = token {
            text.push_str("?token=");
            for &byte in token.as_bytes() {
                if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                    text.push(char::from(byte));
                } else {
                    const HEX: &[u8; 16] = b"0123456789ABCDEF";
                    text.push('%');
                    text.push(char::from(HEX[usize::from(byte >> 4)]));
                    text.push(char::from(HEX[usize::from(byte & 15)]));
                }
            }
        }
        Some(text)
    }

    /// Whether the relay has sent a frame past its handshake on its current socket.
    #[must_use]
    pub fn relay_served(&self) -> bool {
        self.relay.as_ref().is_some_and(Relay::served)
    }

    /// Whether the relay's handshake has completed on its current socket.
    #[must_use]
    pub fn relayed(&self) -> bool {
        self.relay.as_ref().is_some_and(Relay::ready)
    }

    /// The public address the relay last observed this endpoint's socket at.
    #[must_use]
    pub const fn reflexive(&self) -> Option<SocketAddr> {
        self.reflexive
    }

    /// The events the last inputs left, in order.
    pub fn events(&mut self) -> std::vec::Drain<'_, Event> {
        self.events.drain(..)
    }

    /// The index `key`'s relay-mapped address is named by, mapped now if it was not.
    fn map(&mut self, key: &Key) -> u32 {
        if let Some(index) = self.mapped.get(key) {
            return *index;
        }
        let mapping = Some(Route { key: *key, held: 0 });
        let index = if let Some(index) = self.unmapped.pop() {
            self.keys[index as usize] = mapping;
            index
        } else {
            self.keys.push(mapping);
            u32::try_from(self.keys.len() - 1).unwrap_or(u32::MAX)
        };
        self.mapped.insert(*key, index);
        index
    }

    /// The connection in slot `at` holds the mapping at `index`.
    fn hold(&mut self, at: u32, index: u32) {
        if let Some(Some(slot)) = self.slots.get_mut(at as usize)
            && !slot.relayed.contains(&index)
            && let Some(Some(mapping)) = self.keys.get_mut(index as usize)
        {
            slot.relayed.push(index);
            mapping.held = mapping.held.saturating_add(1);
        }
    }

    /// Releases the mapping at `index` once no connection holds it.
    fn unmap(&mut self, index: u32) {
        if let Some(entry) = self.keys.get_mut(index as usize)
            && entry.as_ref().is_some_and(|mapping| mapping.held == 0)
            && let Some(mapping) = entry.take()
        {
            self.mapped.remove(&mapping.key);
            self.unmapped.push(index);
        }
    }

    fn insert(&mut self, handle: ConnectionHandle, conn: Connection, role: Role) -> u32 {
        let slot = Some(Box::new(Slot {
            handle,
            conn,
            role,
            relayed: Vec::new(),
        }));
        let at = if let Some(at) = self.free.pop() {
            self.slots[at as usize] = slot;
            at
        } else {
            self.slots.push(slot);
            self.marked.push(false);
            self.armed.push(None);
            u32::try_from(self.slots.len() - 1).unwrap_or(u32::MAX)
        };
        if self.by_handle.len() <= handle.0 {
            self.by_handle.resize(handle.0 + 1, None);
        }
        self.by_handle[handle.0] = Some(at);
        self.touch(at);
        at
    }

    fn touch(&mut self, at: u32) {
        if let Some(marked) = self.marked.get_mut(at as usize)
            && !*marked
        {
            *marked = true;
            self.touched.push(at);
        }
    }

    /// Dials `addr`: at its first direct address when the address book holds one, else through
    /// the relay. Every other address it holds is opened as a path once the link is up.
    pub fn dial(&mut self, now: Instant, addr: &Addr) -> Option<Link> {
        let (remote, index) = match addr.direct.first() {
            Some(direct) => (mapped(*direct), None),
            None if addr.relay && self.relay_url.is_some() => {
                let index = self.map(&addr.key);
                (relay_mapped(index), Some(index))
            }
            None => return None,
        };
        let mut client = ClientConfig::new(Arc::clone(&self.tls.client) as Arc<_>);
        client.transport_config(Arc::clone(&self.transport));
        let connected = self
            .quic
            .connect(now, client, remote, &tls::name(&addr.key));
        let Ok((handle, mut conn)) = connected else {
            if let Some(index) = index {
                self.unmap(index);
            }
            return None;
        };
        let stream = conn.streams().open(Dir::Bi);
        let at = self.insert(
            handle,
            conn,
            Role::Peer(State::Handshake {
                dialed: Some(addr.key),
                early: false,
                kept: Streams {
                    stream,
                    blocked: false,
                    rooms: BTreeMap::new(),
                },
            }),
        );
        if let Some(index) = index {
            self.hold(at, index);
        }
        Some(Link(at))
    }

    /// The address book learned `direct` for `key`: each link dialed to it opens them as paths and
    /// starts a NAT traversal round.
    pub fn learned(&mut self, now: Instant, key: &Key, direct: &[SocketAddr]) {
        for at in 0..self.slots.len() {
            let Some(Some(slot)) = self.slots.get_mut(at) else {
                continue;
            };
            let Role::Peer(State::Opened {
                side: Side::Dialed,
                peer,
                ..
            }) = &slot.role
            else {
                continue;
            };
            if peer != key {
                continue;
            }
            for addr in direct {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a peer without multipath, or at its limit of paths, keeps the paths it has"
                )]
                slot.conn
                    .open_path_ensure(
                        FourTuple::new(mapped(*addr), None),
                        PathStatus::Available,
                        now,
                    )
                    .ok();
            }
            if slot.conn.initiate_nat_traversal_round(now).is_ok() {
                self.counts.rounds += 1;
            }
            self.touch(u32::try_from(at).unwrap_or(u32::MAX));
        }
    }

    /// Writes as much of `bytes` to `link`'s stream `stream` as its flow control takes, copied once
    /// into the stream's send buffer; the rest waits for its `Writable`.
    pub fn send(&mut self, link: Link, stream: u32, bytes: &[u8]) -> usize {
        self.touch(link.0);
        let Some(Some(slot)) = self.slots.get_mut(link.0 as usize) else {
            return 0;
        };
        let Role::Peer(state) = &mut slot.role else {
            return 0;
        };
        if stream != 0 {
            let (State::Handshake {
                kept: Streams { rooms, .. },
                ..
            }
            | State::Opened {
                kept: Streams { rooms, .. },
                ..
            }) = state
            else {
                return 0;
            };
            let Some((id, refused)) = rooms.iter_mut().find(|(id, _)| numbered(**id) == stream)
            else {
                return 0;
            };
            let written = slot.conn.send_stream(*id).write(bytes).unwrap_or(0);
            self.counts.copied_send += written as u64;
            *refused |= written < bytes.len();
            return written;
        }
        let (State::Handshake {
            kept:
                Streams {
                    stream: principal,
                    blocked,
                    ..
                },
            ..
        }
        | State::Withheld {
            kept:
                Streams {
                    stream: principal,
                    blocked,
                    ..
                },
            ..
        }
        | State::Opened {
            kept:
                Streams {
                    stream: principal,
                    blocked,
                    ..
                },
            ..
        }) = state
        else {
            return 0;
        };
        let Some(id) = *principal else {
            *blocked = true;
            return 0;
        };
        let written = slot.conn.send_stream(id).write(bytes).unwrap_or(0);
        self.counts.copied_send += written as u64;
        *blocked |= written < bytes.len();
        if let State::Handshake { early, .. } = state {
            *early |= written > 0;
        }
        written
    }

    /// docs/spec/sync/peers.yaml, Room: another stream on the open link `link`, for a room both
    /// ends hold, its number; none where the link is not open or the peer's limit takes no more.
    pub fn open(&mut self, link: Link) -> Option<u32> {
        self.touch(link.0);
        let Some(Some(slot)) = self.slots.get_mut(link.0 as usize) else {
            return None;
        };
        let Role::Peer(State::Opened {
            kept: Streams { rooms, .. },
            ..
        }) = &mut slot.role
        else {
            return None;
        };
        let id = slot.conn.streams().open(Dir::Bi)?;
        rooms.insert(id, false);
        Some(numbered(id))
    }

    /// The connections an input touched that no drive has run on since, which a host that goes
    /// to wait leaves holding bytes its peer cannot hear until some later wake.
    #[must_use]
    pub const fn undriven(&self) -> usize {
        self.touched.len()
    }

    /// Closes `link`, whose `Ended` is the next event.
    pub fn close(&mut self, now: Instant, link: Link) {
        self.end(now, link, Ended::Closed, VarInt::from_u32(0));
    }

    /// Closes `link` refused for `refusal`, which its peer's `Ended` names too.
    pub fn refuse(&mut self, now: Instant, link: Link, refusal: Refusal) {
        self.end(
            now,
            link,
            Ended::Refused(refusal),
            VarInt::from_u32(refusal.code()),
        );
    }

    fn end(&mut self, now: Instant, link: Link, ended: Ended, code: VarInt) {
        self.touch(link.0);
        let Some(mut slot) = self.slots.get_mut(link.0 as usize).and_then(Option::take) else {
            return;
        };
        slot.conn.close(now, code, Bytes::new());
        self.gone(now, link, &mut slot, ended);
        self.slots[link.0 as usize] = Some(slot);
    }

    /// One UDP datagram from `from`.
    pub fn datagram(
        &mut self,
        now: Instant,
        from: SocketAddr,
        ecn: Option<EcnCodepoint>,
        data: BytesMut,
    ) {
        self.counts.datagrams_in += 1;
        self.counts.bytes_in += data.len() as u64;
        self.handle(now, mapped(from), ecn, data);
    }

    /// One datagram into QUIC: the slot of the connection it reached, if one did.
    fn handle(
        &mut self,
        now: Instant,
        from: SocketAddr,
        ecn: Option<EcnCodepoint>,
        data: BytesMut,
    ) -> Option<u32> {
        self.scratch.clear();
        match self.quic.handle(
            now,
            FourTuple::new(from, None),
            ecn,
            data,
            &mut self.scratch,
        ) {
            Some(DatagramEvent::NewConnection(incoming)) => {
                self.scratch.clear();
                match self.quic.accept(incoming, now, &mut self.scratch, None) {
                    Ok((handle, conn)) => Some(self.insert(
                        handle,
                        conn,
                        Role::Peer(State::Handshake {
                            dialed: None,
                            early: false,
                            kept: Streams {
                                stream: None,
                                blocked: false,
                                rooms: BTreeMap::new(),
                            },
                        }),
                    )),
                    Err(refused) => {
                        if let Some(transmit) = refused.response {
                            self.respond(transmit.destination, transmit.size);
                        }
                        None
                    }
                }
            }
            Some(DatagramEvent::ConnectionEvent(handle, event)) => {
                let at = (*self.by_handle.get(handle.0)?)?;
                if let Some(Some(slot)) = self.slots.get_mut(at as usize) {
                    slot.conn.handle_event(event);
                }
                self.touch(at);
                Some(at)
            }
            Some(DatagramEvent::Response(transmit)) => {
                self.respond(transmit.destination, transmit.size);
                None
            }
            None => None,
        }
    }

    /// A stateless answer of `size` bytes in the scratch buffer: through the relay at once to a
    /// relayed peer, whose mapping may not outlive its datagram, else at the next drive.
    fn respond(&mut self, to: SocketAddr, size: usize) {
        let bytes = &self.scratch[..size];
        let Some(index) = relay_index(&to) else {
            self.responses.push((to, bytes.to_vec()));
            return;
        };
        if let (Some(relay), Some(Some(mapping))) =
            (self.relay.as_mut(), self.keys.get(index as usize))
            && relay.ready()
        {
            relay.send(&mapping.key, bytes);
            self.counts.datagrams_out += 1;
            self.counts.relay_out += 1;
        }
    }

    /// The relay's socket connected, `carrier` saying how: its protocol starts, and over a stream
    /// the relay is asked where it sees this endpoint from, at the stream's address.
    pub fn relay_opened(&mut self, now: Instant, carrier: Carrier) -> Result<(), Down> {
        if self.relay_url.is_none() {
            return Err(Down::Address);
        }
        match carrier {
            #[cfg(feature = "stream")]
            Carrier::Stream(addr) => {
                let Some((url, token)) = self.relay_url.as_ref() else {
                    return Err(Down::Address);
                };
                self.nonce = self.nonce.wrapping_add(1);
                let mut nonce = [0u8; 16];
                nonce[..8].copy_from_slice(&self.key.0[..8]);
                nonce[8..].copy_from_slice(&self.nonce.to_be_bytes());
                self.relay = Some(Relay::stream(
                    url,
                    addr,
                    token.as_deref(),
                    Arc::clone(&self.tls.signer),
                    &self.tls.relay,
                    nonce,
                )?);
            }
            Carrier::Socket => {
                let Some((url, _)) = self.relay_url.as_ref() else {
                    return Err(Down::Address);
                };
                self.relay = Some(Relay::socket(Arc::clone(&self.tls.signer), url));
            }
        }
        self.discover(now);
        Ok(())
    }

    /// The relay's socket closed or erred: what was queued for it is dropped, and every relayed
    /// path waits for the next socket.
    pub fn relay_closed(&mut self) {
        self.relay = None;
    }

    /// What the relay's socket owes, drained by its writer, or why the relay failed to seal it.
    pub fn relay_out(&mut self) -> Result<Option<Outbound<'_>>, Down> {
        self.relay.as_mut().map(Relay::sealed).transpose()
    }

    /// Bytes read from the relay's stream ([`Carrier::Stream`]).
    #[cfg(feature = "stream")]
    pub fn relay_bytes(&mut self, now: Instant, inbound: &mut BytesMut) -> Result<(), Down> {
        let Some(relay) = self.relay.as_mut() else {
            return Ok(());
        };
        let mut received = std::mem::take(&mut self.received);
        let fed = relay.feed(inbound, &mut received);
        self.arrived(now, &mut received);
        self.received = received;
        fed
    }

    /// One binary message the relay's WebSocket received ([`Carrier::Socket`]), a relay frame.
    pub fn relay_message(&mut self, now: Instant, message: BytesMut) -> Result<(), Down> {
        let Some(relay) = self.relay.as_mut() else {
            return Ok(());
        };
        let mut received = std::mem::take(&mut self.received);
        let taken = relay.take(message, &mut received);
        self.arrived(now, &mut received);
        self.received = received;
        taken
    }

    /// The datagrams the relay's frames carried, each into QUIC from its sender's mapped address.
    fn arrived(&mut self, now: Instant, received: &mut VecDeque<Received>) {
        while let Some(item) = received.pop_front() {
            let Received::Datagram {
                from,
                ecn,
                segment,
                mut contents,
            } = item
            else {
                continue;
            };
            let index = self.map(&from);
            let addr = relay_mapped(index);
            let ecn = EcnCodepoint::from_bits(ecn);
            let size = segment.map_or(contents.len(), usize::from).max(1);
            while !contents.is_empty() {
                let one = contents.split_to(contents.len().min(size));
                self.counts.datagrams_in += 1;
                self.counts.relay_in += 1;
                self.counts.bytes_in += one.len() as u64;
                if let Some(at) = self.handle(now, addr, ecn, one) {
                    self.hold(at, index);
                }
            }
            self.unmap(index);
        }
    }

    /// The network changed and `local` is where this endpoint's socket is reachable now: every
    /// link advertises the new set and re-checks its paths, each dialed link starts a NAT
    /// traversal round, and the relay is asked again where it sees this endpoint from.
    pub fn network_changed(&mut self, now: Instant, local: Vec<SocketAddr>) {
        let mut old = std::mem::replace(&mut self.local, local);
        old.extend(self.reflexive.take());
        for at in 0..self.slots.len() {
            let Some(Some(slot)) = self.slots.get_mut(at) else {
                continue;
            };
            let Role::Peer(State::Opened { side, .. }) = slot.role else {
                continue;
            };
            for gone in old.iter().filter(|addr| !self.local.contains(addr)) {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "an address the peer never took has nothing to withdraw"
                )]
                slot.conn.remove_nat_traversal_address(mapped(*gone)).ok();
            }
            for added in self.local.iter().filter(|addr| !old.contains(addr)) {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a peer without NAT traversal, or at its limit of addresses, keeps the paths it has"
                )]
                slot.conn.add_nat_traversal_address(mapped(*added)).ok();
            }
            slot.conn.handle_network_change(None, now);
            if side == Side::Dialed && slot.conn.initiate_nat_traversal_round(now).is_ok() {
                self.counts.rounds += 1;
            }
            self.touch(u32::try_from(at).unwrap_or(u32::MAX));
        }
        self.discover(now);
    }

    /// The relay observed this endpoint at `addr`: every open link advertises it in place of the
    /// one observed before, and each dialed link starts a NAT traversal round.
    fn reflected(&mut self, now: Instant, addr: SocketAddr) {
        let old = self.reflexive.replace(addr);
        if old == Some(addr) {
            return;
        }
        for at in 0..self.slots.len() {
            let Some(Some(slot)) = self.slots.get_mut(at) else {
                continue;
            };
            let Role::Peer(State::Opened { side, .. }) = slot.role else {
                continue;
            };
            if let Some(old) = old.filter(|old| !self.local.contains(old)) {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "an address the peer never took has nothing to withdraw"
                )]
                slot.conn.remove_nat_traversal_address(mapped(old)).ok();
            }
            #[expect(
                clippy::unused_result_ok,
                reason = "a peer without NAT traversal, or at its limit of addresses, keeps the paths it has"
            )]
            slot.conn.add_nat_traversal_address(mapped(addr)).ok();
            if side == Side::Dialed && slot.conn.initiate_nat_traversal_round(now).is_ok() {
                self.counts.rounds += 1;
            }
            self.touch(u32::try_from(at).unwrap_or(u32::MAX));
        }
    }

    /// Opens an address discovery connection to the relay's QUIC port, once at a time.
    #[cfg(not(feature = "stream"))]
    #[expect(
        clippy::unused_self,
        clippy::missing_const_for_fn,
        reason = "with no stream to the relay there is no address to ask its QUIC port at"
    )]
    fn discover(&mut self, _: Instant) {}

    /// Opens an address discovery connection to the relay's QUIC port, once at a time.
    #[cfg(feature = "stream")]
    fn discover(&mut self, now: Instant) {
        let (Some((url, _)), Some(addr)) = (
            self.relay_url.as_ref(),
            self.relay.as_ref().and_then(Relay::addr),
        ) else {
            return;
        };
        if !url.secure
            || self
                .slots
                .iter()
                .flatten()
                .any(|slot| matches!(slot.role, Role::Qad))
        {
            return;
        }
        let mut client = ClientConfig::new(Arc::clone(&self.tls.qad) as Arc<_>);
        client.transport_config(Arc::clone(&self.qad_transport));
        let target = mapped(SocketAddr::new(addr.ip(), QAD_PORT));
        let host = url.host.clone();
        if let Ok((handle, conn)) = self.quic.connect(now, client, target, &host) {
            self.insert(handle, conn, Role::Qad);
        }
    }

    /// The earliest instant a connection asks to be driven at.
    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.deadlines.first().map(|(due, _)| *due)
    }

    /// Drives every connection an input or another connection's step touched or whose deadline is
    /// due: its timers, events, stream bytes and transmits. `udp` performs one datagram to a real
    /// address; the relay's collect in [`Self::relay_out`].
    pub fn drive(&mut self, now: Instant, udp: &mut dyn FnMut(SocketAddr, &[u8])) {
        self.counts.turns += 1;
        for (to, bytes) in self.responses.drain(..) {
            udp(canonical(to), &bytes);
        }
        let mut visit = std::mem::take(&mut self.touched);
        while let Some(&(due, at)) = self.deadlines.first() {
            if due > now {
                break;
            }
            self.deadlines.pop_first();
            self.armed[at as usize] = None;
            if !self.marked[at as usize] {
                self.marked[at as usize] = true;
                visit.push(at);
            }
        }
        while !visit.is_empty() {
            for &at in &visit {
                self.marked[at as usize] = false;
            }
            for &at in &visit {
                self.step(now, at, udp);
            }
            visit.clear();
            std::mem::swap(&mut visit, &mut self.touched);
        }
        self.touched = visit;
        if let Some(relay) = self.relay.as_ref() {
            self.counts.copied_relay = relay.copied;
        }
    }

    fn step(&mut self, now: Instant, at: u32, udp: &mut dyn FnMut(SocketAddr, &[u8])) {
        let Some(mut slot) = self.slots.get_mut(at as usize).and_then(Option::take) else {
            return;
        };
        if slot.conn.poll_timeout().is_some_and(|due| due <= now) {
            slot.conn.handle_timeout(now);
        }
        while let Some(event) = slot.conn.poll_endpoint_events() {
            if let Some(event) = self.quic.handle_event(slot.handle, event) {
                slot.conn.handle_event(event);
            }
        }
        while let Some(event) = slot.conn.poll() {
            self.react(now, Link(at), &mut slot, event);
        }
        self.read(Link(at), &mut slot);
        self.transmit(now, &mut slot, udp);
        let next = slot.conn.poll_timeout();
        let armed = &mut self.armed[at as usize];
        if *armed != next {
            if let Some(old) = armed.take() {
                self.deadlines.remove(&(old, at));
            }
            if let Some(new) = next {
                self.deadlines.insert((new, at));
            }
            *armed = next;
        }
        if slot.conn.is_drained() {
            self.gone(now, Link(at), &mut slot, Ended::Closed);
            self.release(at, &slot);
        } else {
            self.slots[at as usize] = Some(slot);
        }
    }

    /// One event of a connection.
    fn react(&mut self, now: Instant, link: Link, slot: &mut Slot, event: Quic) {
        let (stream, dialer) = match &slot.role {
            Role::Qad => {
                if let Quic::Path(PathEvent::ObservedAddr { addr, .. }) = event {
                    self.reflected(now, canonical(addr));
                    self.counts.reflexive += 1;
                    slot.conn.close(
                        now,
                        VarInt::from_u32(QAD_CLOSE),
                        Bytes::from_static(QAD_REASON),
                    );
                }
                return;
            }
            Role::Peer(state) => (
                state.kept().and_then(|kept| kept.stream),
                matches!(
                    state,
                    State::Opened {
                        side: Side::Dialed,
                        ..
                    }
                ),
            ),
        };
        match event {
            // A dialer on the short offer withheld its link at `Connected` and closes once the
            // handshake is confirmed, unless the acceptor's close came first: a close before then
            // is resent until the close timer ends it (86 datagrams to 8, `bench-peer endpoint gated`).
            Quic::HandshakeConfirmed => self.live(now, link, slot, peer::Event::Confirmed),
            Quic::Connected => {
                if let Role::Peer(State::Handshake {
                    dialed,
                    early,
                    kept,
                }) = &slot.role
                {
                    let connected = connected(&slot.conn, &self.full, *dialed, kept.stream, *early);
                    self.live(now, link, slot, peer::Event::Connected(connected));
                }
            }
            Quic::Stream(StreamEvent::Opened { dir: Dir::Bi }) => {
                if stream.is_none() {
                    let accepted = slot.conn.streams().accept(Dir::Bi);
                    self.streamed(link, slot, accepted);
                }
                if stream.is_some() || !dialer {
                    self.accepted(link, slot);
                }
            }
            Quic::Stream(StreamEvent::Available { dir: Dir::Bi }) if dialer && stream.is_none() => {
                let opened = slot.conn.streams().open(Dir::Bi);
                if opened.is_some() {
                    self.streamed(link, slot, opened);
                }
            }
            Quic::Stream(StreamEvent::Writable { id }) if Some(id) != stream => {
                if let Role::Peer(State::Handshake { kept, .. } | State::Opened { kept, .. }) =
                    &mut slot.role
                    && let Some(refused) = kept.rooms.get_mut(&id)
                    && std::mem::take(refused)
                {
                    self.events.push(Event::Writable {
                        link,
                        stream: numbered(id),
                    });
                }
            }
            Quic::Stream(StreamEvent::Writable { .. }) => self.streamed(link, slot, stream),
            Quic::NatTraversal(noq_proto::n0_nat_traversal::Event::AddressAdded(_)) if dialer => {
                if slot.conn.initiate_nat_traversal_round(now).is_ok() {
                    self.counts.rounds += 1;
                }
            }
            Quic::Path(PathEvent::Established { id, .. }) => {
                let conn = &mut slot.conn;
                let direct = conn
                    .network_path(id)
                    .is_ok_and(|path| relay_index(&path.remote()).is_none());
                let relay_path = conn
                    .network_path(PathId::ZERO)
                    .is_ok_and(|path| relay_index(&path.remote()).is_some())
                    .then_some(PathId::ZERO);
                if direct && Some(id) != relay_path {
                    self.counts.direct += 1;
                    if let Some(relay) = relay_path {
                        #[expect(
                            clippy::unused_result_ok,
                            reason = "a relay path already closed needs no demotion"
                        )]
                        conn.set_path_status(relay, PathStatus::Backup).ok();
                    }
                }
            }
            Quic::ConnectionLost { reason } => {
                self.live(now, link, slot, peer::Event::Ended(Ended::reason(&reason)));
            }
            _ => {}
        }
    }

    /// docs/spec/sync/peers.yaml, Room: the streams the peer opened past the principal one, each
    /// taken as a room's, given as `Streamed` before its bytes.
    fn accepted(&mut self, link: Link, slot: &mut Slot) {
        let Role::Peer(State::Handshake { kept, .. } | State::Opened { kept, .. }) = &mut slot.role
        else {
            return;
        };
        while let Some(id) = slot.conn.streams().accept(Dir::Bi) {
            kept.rooms.insert(id, false);
            self.events.push(Event::Streamed {
                link,
                stream: numbered(id),
            });
        }
    }

    /// A link's stream is `stream` now; a link that refused bytes takes them again.
    fn streamed(&mut self, link: Link, slot: &mut Slot, now: Option<StreamId>) {
        if let Role::Peer(
            State::Handshake { kept, .. }
            | State::Withheld { kept, .. }
            | State::Opened { kept, .. },
        ) = &mut slot.role
        {
            kept.stream = now;
            if std::mem::take(&mut kept.blocked) {
                self.events.push(Event::Writable { link, stream: 0 });
            }
        }
    }

    /// Steps the link's life (`peer.rs`) and performs the endpoint's effects: the close under a
    /// refusal's code or lost, the early stream opened again, the link's open with the key the
    /// handshake proved, and its end, given once. The rest are the core's.
    fn live(&mut self, now: Instant, link: Link, slot: &mut Slot, event: peer::Event) {
        let Role::Peer(state) = &mut slot.role else {
            return;
        };
        let (next, effects) = std::mem::replace(state, State::Ended).step(event);
        *state = next;
        for effect in effects.iter() {
            match effect {
                Effect::Refuse(refusal) => {
                    slot.conn
                        .close(now, VarInt::from_u32(refusal.code()), Bytes::new());
                }
                Effect::Lose => slot.conn.close(now, VarInt::from_u32(0), Bytes::new()),
                Effect::Rewind => {
                    if let State::Opened { kept: streams, .. } = state {
                        streams.stream = None;
                    }
                }
                Effect::Open(peer) => {
                    if let State::Opened {
                        side,
                        kept: streams,
                        ..
                    } = state
                    {
                        streams.stream = self.opened(
                            link,
                            &mut slot.conn,
                            streams.stream,
                            peer,
                            *side == Side::Dialed,
                        );
                    }
                }
                Effect::Ended(ended) => {
                    self.counts.ended += 1;
                    self.events.push(Event::Ended { link, ended });
                }
                Effect::Report(_)
                | Effect::Close
                | Effect::Count
                | Effect::Uncount
                | Effect::Hello
                | Effect::Replay
                | Effect::Part
                | Effect::Undial => {}
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Connection
    fn opened(
        &mut self,
        link: Link,
        conn: &mut Connection,
        stream: Option<StreamId>,
        peer: Key,
        dialed: bool,
    ) -> Option<StreamId> {
        self.counts.opened += 1;
        for addr in self.local.iter().chain(self.reflexive.as_ref()) {
            #[expect(
                clippy::unused_result_ok,
                reason = "a peer without NAT traversal, or at its limit of addresses, keeps the paths it has"
            )]
            conn.add_nat_traversal_address(mapped(*addr)).ok();
        }
        for at in 0..self.slots.len() {
            let Some(Some(other)) = self.slots.get_mut(at) else {
                continue;
            };
            if let Role::Peer(State::Opened { peer: standing, .. }) = &other.role
                && *standing == peer
            {
                other.conn.ping();
                self.touch(u32::try_from(at).unwrap_or(u32::MAX));
            }
        }
        let stream = stream.or_else(|| {
            if dialed {
                conn.streams().open(Dir::Bi)
            } else {
                conn.streams().accept(Dir::Bi)
            }
        });
        self.events.push(Event::Opened { link, peer, dialed });
        stream
    }

    /// The bytes an open link's streams hold, each chunk a slice of the datagram it came in: the
    /// principal stream's as stream 0, each room stream's by its number.
    fn read(&mut self, link: Link, slot: &mut Slot) {
        let Role::Peer(State::Opened {
            kept:
                Streams {
                    stream: principal,
                    rooms,
                    ..
                },
            ..
        }) = &slot.role
        else {
            return;
        };
        let streams: Vec<(StreamId, u32)> = principal
            .iter()
            .map(|id| (*id, 0))
            .chain(rooms.keys().map(|id| (*id, numbered(*id))))
            .collect();
        for (id, stream) in streams {
            let mut recv = slot.conn.recv_stream(id);
            if let Ok(mut chunks) = recv.read(true) {
                while let Ok(Some(chunk)) = chunks.next(usize::MAX) {
                    self.events.push(Event::Received {
                        link,
                        stream,
                        bytes: chunk.bytes,
                    });
                }
                chunks.finalize().should_transmit();
            }
        }
    }

    /// Performs what a connection owes the wire: a datagram to a real address through `udp`, one
    /// to a relayed peer into the relay's buffer, behind its frame header.
    fn transmit(&mut self, now: Instant, slot: &mut Slot, udp: &mut dyn FnMut(SocketAddr, &[u8])) {
        loop {
            self.scratch.clear();
            let Some(transmit) = slot
                .conn
                .poll_transmit(now, NonZeroUsize::MIN, &mut self.scratch)
            else {
                return;
            };
            let bytes = &self.scratch[..transmit.size];
            self.counts.datagrams_out += 1;
            self.counts.bytes_out += bytes.len() as u64;
            let Some(index) = relay_index(&transmit.destination) else {
                udp(canonical(transmit.destination), bytes);
                continue;
            };
            if let (Some(relay), Some(Some(mapping))) =
                (self.relay.as_mut(), self.keys.get(index as usize))
                && relay.ready()
            {
                relay.send(&mapping.key, bytes);
                self.counts.relay_out += 1;
            }
        }
    }

    /// The link ended: its `Ended` is given once, to a dialer always, to an acceptor once it was
    /// opened (`peer.rs`).
    fn gone(&mut self, now: Instant, link: Link, slot: &mut Slot, ended: Ended) {
        self.live(now, link, slot, peer::Event::Ended(ended));
    }

    fn release(&mut self, at: u32, slot: &Slot) {
        if let Some(old) = self.armed[at as usize].take() {
            self.deadlines.remove(&(old, at));
        }
        if let Some(held) = self.by_handle.get_mut(slot.handle.0)
            && *held == Some(at)
        {
            *held = None;
        }
        for &index in &slot.relayed {
            if let Some(Some(mapping)) = self.keys.get_mut(index as usize) {
                mapping.held = mapping.held.saturating_sub(1);
            }
            self.unmap(index);
        }
        self.free.push(at);
        self.counts.released += 1;
    }
}
