//! iroh-relay's client protocol, sans-IO (iroh-relay 1.7.0 `protos/{common,relay,handshake}.rs`,
//! `http.rs`; MIT OR Apache-2.0), byte-compatible with a stock `iroh-relay` server: an HTTP/1.1
//! upgrade to a WebSocket at `relay` under the relay URL's path naming `iroh-relay-v3`, the
//! challenge handshake bound to that URL, then one binary WebSocket message a relay frame, a QUIC
//! varint frame type and its body. Over `https` the bytes pass through rustls first. A host that
//! opens the WebSocket itself (a browser worker's) hands over and takes whole messages, and the
//! upgrade and TLS are its.
//!
//! No clock: the relay pings and this answers. A dead relay is its socket's close or error
//! (`docs/spec/principles.yaml`, Events), never a ping of ours left unanswered.

use std::collections::VecDeque;
#[cfg(feature = "stream")]
use std::io::{Read as _, Write as _};
use std::sync::Arc;

use bytes::{Buf as _, BytesMut};

#[cfg(feature = "stream")]
use super::PROTOCOL;
use super::owed::Owed;
use super::tls::Signer;
use super::{Down, Key, Url};

const CHALLENGE: u8 = 0;
const CLIENT_AUTH: u8 = 1;
const CONFIRMS: u8 = 2;
const DENIES: u8 = 3;
const TO_RELAY: u8 = 4;
const FROM_RELAY: u8 = 6;
const FROM_RELAY_BATCH: u8 = 7;
const PING: u8 = 9;
const PONG: u8 = 10;

/// iroh-relay 1.7.0 `protos/handshake.rs`, `DOMAIN_SEP_CHALLENGE_V3`: the domain the challenge and
/// the dialed relay's URL are signed under.
const SIGNED: &str = "iroh-relay handshake v3 challenge signature";

/// The largest WebSocket message a stock client takes from a relay: a frame type and at most
/// `MAX_PACKET_SIZE` bytes after it (iroh-relay 1.7.0 `protos/relay.rs`, 64 KiB).
const LARGEST: usize = 1 + 64 * 1024;

/// That message on the wire: a relay's frames are unmasked, so its header is at most two bytes
/// and an eight-byte length.
pub const MESSAGE: usize = 10 + LARGEST;

#[derive(Debug, PartialEq, Eq)]
enum State {
    #[cfg(feature = "stream")]
    Asked,
    Challenged,
    Ready {
        served: bool,
    },
}

/// What the relay's bytes carried.
pub(crate) enum Received {
    Datagram {
        from: Key,
        ecn: u8,
        segment: Option<u16>,
        contents: BytesMut,
    },
    Ready,
}

/// What the relay's socket owes: `bytes`, and over a WebSocket the host opened the end of each
/// binary message in it, counted from the first byte owed, one message a relay frame; both
/// drained by the socket's writer.
pub struct Outbound<'a> {
    pub bytes: &'a mut Owed,
    pub ends: &'a mut Vec<usize>,
}

/// How the relay's frames reach its socket.
enum Carried {
    /// The endpoint's own WebSocket over the host's byte stream, sealed by TLS over `https`.
    #[cfg(feature = "stream")]
    Stream {
        addr: std::net::SocketAddr,
        tls: Option<Box<rustls::ClientConnection>>,
        /// The WebSocket's bytes before TLS seals them; empty over plain HTTP, where `out` is
        /// written directly.
        plain: Vec<u8>,
        /// What TLS opened, waiting for whole messages.
        opened: BytesMut,
    },
    /// The host's WebSocket.
    Socket,
}

pub(crate) struct Relay {
    state: State,
    signer: Arc<Signer>,
    /// The relay's URL as its handshake signs it ([`Url::canonical`]).
    bound: String,
    carried: Carried,
    /// Bytes for the relay's socket, written by its owner and drained by it.
    out: Owed,
    /// Over the host's WebSocket, where each message queued in `out` ends.
    ends: Vec<usize>,
    pub(crate) copied: u64,
}

impl Relay {
    /// The relay over a byte stream the host dialed: the WebSocket's upgrade request is queued at
    /// once.
    #[cfg(feature = "stream")]
    pub(crate) fn stream(
        url: &Url,
        addr: std::net::SocketAddr,
        token: Option<&str>,
        signer: Arc<Signer>,
        config: &Arc<rustls::ClientConfig>,
        nonce: [u8; 16],
    ) -> Result<Self, Down> {
        let tls = if url.secure {
            let name = rustls::pki_types::ServerName::try_from(url.host.clone())
                .map_err(|_| Down::Address)?;
            Some(Box::new(
                rustls::ClientConnection::new(Arc::clone(config), name).map_err(|_| Down::Tls)?,
            ))
        } else {
            None
        };
        let mut relay = Self {
            state: State::Asked,
            signer,
            bound: url.canonical(),
            carried: Carried::Stream {
                addr,
                tls,
                plain: Vec::new(),
                opened: BytesMut::new(),
            },
            out: Owed::default(),
            ends: Vec::new(),
            copied: 0,
        };
        let mut request = format!(
            "GET {}relay HTTP/1.1\r\nHost: {}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Protocol: {PROTOCOL}\r\n",
            url.path,
            url.authority(),
            base64(&nonce),
        );
        if let Some(token) = token {
            request.push_str("Authorization: Bearer ");
            request.push_str(token);
            request.push_str("\r\n");
        }
        request.push_str("\r\n");
        relay.queue(request.as_bytes());
        relay.seal()?;
        Ok(relay)
    }

    /// The relay at `url` over the host's WebSocket, already upgraded under `iroh-relay-v3`: the
    /// relay's challenge is its first frame.
    pub(crate) fn socket(signer: Arc<Signer>, url: &Url) -> Self {
        Self {
            state: State::Challenged,
            signer,
            bound: url.canonical(),
            carried: Carried::Socket,
            out: Owed::default(),
            ends: Vec::new(),
            copied: 0,
        }
    }

    #[cfg(feature = "stream")]
    pub(crate) const fn addr(&self) -> Option<std::net::SocketAddr> {
        match self.carried {
            Carried::Stream { addr, .. } => Some(addr),
            Carried::Socket => None,
        }
    }

    pub(crate) const fn ready(&self) -> bool {
        matches!(self.state, State::Ready { .. })
    }

    pub(crate) const fn served(&self) -> bool {
        matches!(self.state, State::Ready { served: true })
    }

    fn queue(&mut self, bytes: &[u8]) {
        match &mut self.carried {
            #[cfg(feature = "stream")]
            Carried::Stream {
                tls: Some(_),
                plain,
                ..
            } => plain.extend_from_slice(bytes),
            _ => self.out.extend(bytes),
        }
    }

    /// Seals what the WebSocket queued into `out`, as few records as rustls cuts it into. What
    /// rustls does not take before its handshake stays queued for the next seal.
    #[cfg(feature = "stream")]
    fn seal(&mut self) -> Result<(), Down> {
        let Carried::Stream {
            tls: Some(tls),
            plain,
            ..
        } = &mut self.carried
        else {
            return Ok(());
        };
        let mut sealed = 0;
        loop {
            while tls.wants_write() {
                tls.write_tls(self.out.tail()).map_err(|_| Down::Tls)?;
            }
            let rest = &plain[sealed..];
            if rest.is_empty() {
                break;
            }
            match tls.writer().write(rest).map_err(|_| Down::Tls)? {
                0 => break,
                wrote => sealed += wrote,
            }
        }
        plain.drain(..sealed);
        Ok(())
    }

    #[cfg(not(feature = "stream"))]
    #[expect(
        clippy::unused_self,
        clippy::unnecessary_wraps,
        clippy::missing_const_for_fn,
        reason = "without a stream carrier nothing is sealed: the host's WebSocket does TLS"
    )]
    fn seal(&mut self) -> Result<(), Down> {
        Ok(())
    }

    /// What the relay's socket owes, everything queued since sealed.
    pub(crate) fn sealed(&mut self) -> Result<Outbound<'_>, Down> {
        self.seal()?;
        Ok(Outbound {
            bytes: &mut self.out,
            ends: &mut self.ends,
        })
    }

    /// One relay frame, `head` then `body`: over a stream a binary WebSocket message masked with
    /// the zero key (RFC 6455 requires a client to mask, and the zero key makes masking the
    /// identity, so the payload is written once and never masked byte by byte); over the host's
    /// WebSocket the message itself, its end noted.
    fn message(&mut self, opcode: u8, head: &[u8], body: &[u8]) {
        if matches!(self.carried, Carried::Socket) {
            self.out.extend(head);
            self.out.extend(body);
            self.ends.push(self.out.len());
            self.copied += body.len() as u64;
            return;
        }
        let len = head.len() + body.len();
        let mut frame = [0u8; 14];
        frame[0] = 0x80 | opcode;
        let used = match len {
            0..=125 => {
                frame[1] = 0x80 | len.to_be_bytes()[size_of::<usize>() - 1];
                2
            }
            126..=65_535 => {
                frame[1] = 0xfe;
                frame[2..4].copy_from_slice(&len.to_be_bytes()[size_of::<usize>() - 2..]);
                4
            }
            _ => {
                frame[1] = 0xff;
                frame[2..10].copy_from_slice(&(len as u64).to_be_bytes());
                10
            }
        };
        self.queue(&frame[..used + 4]);
        self.queue(head);
        self.queue(body);
        self.copied += body.len() as u64;
    }

    /// A QUIC packet for `to` through the relay, sealed with the rest of its turn's.
    pub(crate) fn send(&mut self, to: &Key, contents: &[u8]) {
        let mut head = [0u8; 34];
        head[0] = TO_RELAY;
        head[1..33].copy_from_slice(&to.0);
        self.message(0x2, &head, contents);
    }

    /// One binary message of the host's WebSocket: a relay frame, whole.
    pub(crate) fn take(
        &mut self,
        message: BytesMut,
        received: &mut VecDeque<Received>,
    ) -> Result<(), Down> {
        if message.len() > LARGEST {
            return Err(Down::Frame);
        }
        self.frame(message, received)
    }

    /// Takes what the relay's stream gave: whole WebSocket messages are split off where they lie,
    /// a partial one stays for the next read.
    #[cfg(feature = "stream")]
    pub(crate) fn feed(
        &mut self,
        inbound: &mut BytesMut,
        received: &mut VecDeque<Received>,
    ) -> Result<(), Down> {
        let result = match &mut self.carried {
            Carried::Stream {
                tls: Some(tls),
                opened,
                ..
            } => {
                let mut sealed = &inbound[..];
                while !sealed.is_empty() {
                    tls.read_tls(&mut sealed).map_err(|_| Down::Tls)?;
                    let state = tls.process_new_packets().map_err(|_| Down::Tls)?;
                    let plain = state.plaintext_bytes_to_read();
                    if plain > 0 {
                        let at = opened.len();
                        opened.resize(at + plain, 0);
                        tls.reader()
                            .read_exact(&mut opened[at..])
                            .map_err(|_| Down::Tls)?;
                    }
                    if state.peer_has_closed() {
                        return Err(Down::Closed);
                    }
                }
                inbound.clear();
                let mut opened = std::mem::take(opened);
                let parsed = self.parse(&mut opened, received);
                if let Carried::Stream { opened: kept, .. } = &mut self.carried {
                    *kept = opened;
                }
                parsed
            }
            _ => self.parse(inbound, received),
        };
        self.seal()?;
        result
    }

    #[cfg(feature = "stream")]
    fn parse(
        &mut self,
        inbound: &mut BytesMut,
        received: &mut VecDeque<Received>,
    ) -> Result<(), Down> {
        loop {
            if self.state == State::Asked {
                let Some(end) = inbound.windows(4).position(|four| four == b"\r\n\r\n") else {
                    return if inbound.len() > LARGEST {
                        Err(Down::Upgrade)
                    } else {
                        Ok(())
                    };
                };
                let head = std::str::from_utf8(&inbound[..end]).map_err(|_| Down::Upgrade)?;
                // iroh-relay 1.7.0 answers 426 to a client offering none of its versions.
                if head.starts_with("HTTP/1.1 426") {
                    return Err(Down::Version);
                }
                if !head.starts_with("HTTP/1.1 101") {
                    return Err(Down::Upgrade);
                }
                if !head.lines().any(|line| {
                    line.split_once(':').is_some_and(|(name, value)| {
                        name.eq_ignore_ascii_case("sec-websocket-protocol")
                            && value.trim() == PROTOCOL
                    })
                }) {
                    return Err(Down::Version);
                }
                inbound.advance(end + 4);
                self.state = State::Challenged;
                continue;
            }
            let [first, second, ..] = inbound[..] else {
                return Ok(());
            };
            let opcode = first & 0x0f;
            if second & 0x80 != 0 || first & 0x80 == 0 {
                return Err(Down::Frame);
            }
            let (len, at) = match second & 0x7f {
                126 => match inbound.get(2..4) {
                    Some(&[high, low]) => (usize::from(u16::from_be_bytes([high, low])), 4),
                    _ => return Ok(()),
                },
                127 => match inbound
                    .get(2..10)
                    .and_then(|eight| <[u8; 8]>::try_from(eight).ok())
                {
                    Some(eight) => (
                        usize::try_from(u64::from_be_bytes(eight)).unwrap_or(usize::MAX),
                        10,
                    ),
                    None => return Ok(()),
                },
                short => (usize::from(short), 2),
            };
            if len > LARGEST {
                return Err(Down::Frame);
            }
            if inbound.len() < at + len {
                return Ok(());
            }
            let mut message = inbound.split_to(at + len);
            message.advance(at);
            match opcode {
                0x2 => self.frame(message, received)?,
                0x0 | 0x1 => return Err(Down::Frame),
                0x8 => return Err(Down::Closed),
                0x9 => self.message(0xa, &message, &[]),
                _ => {}
            }
        }
    }

    fn frame(
        &mut self,
        mut frame: BytesMut,
        received: &mut VecDeque<Received>,
    ) -> Result<(), Down> {
        let Some(&kind) = frame.first() else {
            return Err(Down::Frame);
        };
        frame.advance(1);
        match (kind, &mut self.state) {
            (CHALLENGE, State::Challenged) => {
                let challenge = frame.get(..16).ok_or(Down::Frame)?;
                let signed = blake3::Hasher::new_derive_key(SIGNED)
                    .update(challenge)
                    .update(self.bound.as_bytes())
                    .finalize();
                let signature = self.signer.sign(signed.as_bytes());
                let mut body = [0u8; 98];
                body[0] = CLIENT_AUTH;
                body[1..33].copy_from_slice(&self.signer.key().0);
                body[33] = 64;
                body[34..].copy_from_slice(&signature);
                self.message(0x2, &body, &[]);
            }
            (CONFIRMS, State::Challenged) => {
                self.state = State::Ready { served: false };
                received.push_back(Received::Ready);
            }
            (DENIES, _) => return Err(Down::Denied),
            (FROM_RELAY | FROM_RELAY_BATCH, State::Ready { served }) => {
                *served = true;
                let header = if kind == FROM_RELAY_BATCH { 35 } else { 33 };
                if frame.len() < header {
                    return Err(Down::Frame);
                }
                let from = Key(frame[..32].try_into().map_err(|_| Down::Frame)?);
                let ecn = frame[32];
                let segment = (kind == FROM_RELAY_BATCH)
                    .then(|| u16::from_be_bytes([frame[33], frame[34]]))
                    .filter(|size| *size > 0);
                frame.advance(header);
                received.push_back(Received::Datagram {
                    from,
                    ecn,
                    segment,
                    contents: frame,
                });
            }
            (PING, State::Ready { served }) => {
                *served = true;
                let mut body = [0u8; 9];
                body[0] = PONG;
                body[1..].copy_from_slice(frame.get(..8).ok_or(Down::Frame)?);
                self.message(0x2, &body, &[]);
            }
            _ => {}
        }
        Ok(())
    }
}

/// RFC 4648 base64 with padding, for the 16 bytes of `Sec-WebSocket-Key`.
#[cfg(feature = "stream")]
fn base64(bytes: &[u8; 16]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(24);
    for three in bytes.chunks(3) {
        let word = three.iter().enumerate().fold(0u32, |word, (at, byte)| {
            word | u32::from(*byte) << (16 - 8 * at)
        });
        for at in 0..4 {
            if at <= three.len() {
                text.push(char::from(
                    ALPHABET[((word >> (18 - 6 * at)) & 63) as usize],
                ));
            } else {
                text.push('=');
            }
        }
    }
    text
}
