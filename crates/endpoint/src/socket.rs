//! The relay's socket as every host holds it, a WebSocket a browser worker opens itself
//! ([`Carrier::Socket`]) or a byte stream the native loop dials ([`Carrier::Stream`]): when to open
//! one, when to let it go, and Convex's reconnect wait between. Every wait ends on its event
//! (`docs/spec/principles.yaml`, Events): the socket's open, message and close, the network coming
//! up or going down, the page becoming visible, a dial through the relay; and one clock, the
//! reconnect wait after a socket that reached the relay closed ([`Backoff`]).
//!
//! The host performs what each event tells it ([`Told`]), letting go of its socket before opening
//! the next, so it holds at most one, and this holds a socket in [`Held::Dialing`] or
//! [`Held::Open`] exactly while the host does.

use std::net::SocketAddr;
use std::time::Instant;

use bytes::BytesMut;

use super::{Addr, Backoff, Carrier, Down, Endpoint, Link};

/// The WebSocket subprotocol a relay answers its clients under (iroh-relay 1.6.0 `http.rs`,
/// `ProtocolVersion::V3`): the only one offered, so a relay that would bind the handshake to no URL
/// refuses the socket rather than hear a signature it could replay to another relay.
pub const PROTOCOL: &str = "iroh-relay-v3";

/// The relay's socket, as the host holds it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Held {
    /// None, until a dial through the relay, the network coming up or the page becoming visible.
    Down,
    /// The reconnect wait runs until this instant.
    Waiting(Instant),
    Dialing,
    /// Open; `reached` once the relay's handshake completed on it.
    Open {
        reached: bool,
    },
}

/// What the host performs after an exchange's events: let go of its socket, then open one at the
/// relay's WebSocket URL, and why the relay's socket went down, in order.
#[derive(Default)]
pub struct Told {
    pub drop: bool,
    pub dial: Option<String>,
    pub downs: Vec<Down>,
}

pub struct Socket {
    held: Held,
    backoff: Backoff,
    relayed: bool,
}

impl Default for Socket {
    fn default() -> Self {
        Self::new()
    }
}

impl Socket {
    #[must_use]
    pub fn new() -> Self {
        Self {
            held: Held::Down,
            backoff: Backoff::default(),
            relayed: false,
        }
    }

    #[must_use]
    pub const fn held(&self) -> Held {
        self.held
    }

    /// Asks the host for the relay's socket when it holds none, ending a reconnect wait.
    fn connect(&mut self, endpoint: &Endpoint, told: &mut Told) {
        if matches!(self.held, Held::Down | Held::Waiting(_))
            && let Some(url) = endpoint.relay_socket()
        {
            self.held = Held::Dialing;
            told.dial = Some(url);
        }
    }

    /// The relay's socket ended: one that reached the relay is dialed again after the reconnect
    /// wait, a failed attempt waits for the next event.
    fn ended(&mut self, endpoint: &mut Endpoint, now: Instant) {
        endpoint.relay_closed();
        self.held = match self.held {
            Held::Open { reached: true } => Held::Waiting(now + self.backoff.wait()),
            _ => Held::Down,
        };
    }

    fn fail(&mut self, endpoint: &mut Endpoint, now: Instant, down: Down, told: &mut Told) {
        told.drop = true;
        told.downs.push(down);
        self.ended(endpoint, now);
    }

    /// Dials `addr`, asking for the relay's socket when the dial goes through the relay and the
    /// socket is down; a reconnect wait is waited out, as Convex's start waits for its backoff.
    pub fn dial(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        addr: &Addr,
        told: &mut Told,
    ) -> Option<Link> {
        let link = endpoint.dial(now, addr);
        if self.held == Held::Down && addr.relay && addr.direct.is_empty() {
            self.connect(endpoint, told);
        }
        link
    }

    /// The host's WebSocket opened under `protocol`. A socket this did not ask for is let go.
    pub fn opened(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        protocol: &str,
        told: &mut Told,
    ) {
        let carrier = if protocol == PROTOCOL {
            Ok(Carrier::Socket)
        } else {
            Err(Down::Version)
        };
        self.open(endpoint, now, carrier, told);
    }

    /// The host's byte stream to the relay connected, at `addr`. A stream this did not ask for is
    /// let go.
    #[cfg(feature = "stream")]
    pub fn connected(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        addr: SocketAddr,
        told: &mut Told,
    ) {
        self.open(endpoint, now, Ok(Carrier::Stream(addr)), told);
    }

    fn open(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        carrier: Result<Carrier, Down>,
        told: &mut Told,
    ) {
        match self.held {
            Held::Dialing => {}
            Held::Open { .. } => return self.fail(endpoint, now, Down::Socket, told),
            Held::Down | Held::Waiting(_) => {
                told.drop = true;
                return;
            }
        }
        self.held = Held::Open { reached: false };
        if let Err(down) = carrier.and_then(|carrier| endpoint.relay_opened(now, carrier)) {
            self.fail(endpoint, now, down, told);
        }
    }

    /// One binary message of the host's WebSocket, a relay frame; taken only while it is open.
    pub fn message(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        message: BytesMut,
        told: &mut Told,
    ) {
        if matches!(self.held, Held::Open { .. }) {
            let taken = endpoint.relay_message(now, message);
            self.took(endpoint, now, taken, told);
        }
    }

    /// Bytes read from the host's stream, those of a message cut short left in `bytes` for the
    /// next read; taken only while it is open.
    #[cfg(feature = "stream")]
    pub fn bytes(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        bytes: &mut BytesMut,
        told: &mut Told,
    ) {
        if matches!(self.held, Held::Open { .. }) {
            let fed = endpoint.relay_bytes(now, bytes);
            self.took(endpoint, now, fed, told);
        }
    }

    fn took(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        taken: Result<(), Down>,
        told: &mut Told,
    ) {
        let Held::Open { reached } = self.held else {
            return;
        };
        match taken {
            Ok(()) => {
                self.held = Held::Open {
                    reached: reached || endpoint.relayed(),
                };
                if endpoint.relay_served() {
                    self.backoff.served();
                }
            }
            Err(down) => self.fail(endpoint, now, down, told),
        }
    }

    /// The host's socket closed or erred.
    pub fn closed(&mut self, endpoint: &mut Endpoint, now: Instant) {
        if matches!(self.held, Held::Dialing | Held::Open { .. }) {
            self.ended(endpoint, now);
        }
    }

    /// The device's network hint: up dials a relay socket that is down, ending a reconnect wait
    /// as Convex's `online` does; down lets the socket go and ends the wait.
    pub fn network(&mut self, endpoint: &mut Endpoint, online: bool, told: &mut Told) {
        if online {
            self.connect(endpoint, told);
            return;
        }
        if matches!(self.held, Held::Dialing | Held::Open { .. }) {
            told.drop = true;
            endpoint.relay_closed();
        }
        self.held = Held::Down;
    }

    /// The page became visible: a relay socket that is down is dialed now.
    pub fn visible(&mut self, endpoint: &Endpoint, told: &mut Told) {
        self.connect(endpoint, told);
    }

    /// Ends a reconnect wait that is due, drives the endpoint, its datagrams to `udp`, and checks
    /// the relay can seal what it owes; answers whether the relay's handshake newly completed.
    pub fn turn(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        udp: &mut dyn FnMut(SocketAddr, &[u8]),
        told: &mut Told,
    ) -> bool {
        if let Held::Waiting(at) = self.held
            && at <= now
        {
            self.connect(endpoint, told);
        }
        endpoint.drive(now, udp);
        if let Err(down) = endpoint.relay_out() {
            self.fail(endpoint, now, down, told);
        }
        let relayed = endpoint.relayed();
        let newly = relayed && !self.relayed;
        self.relayed = relayed;
        newly
    }

    /// The earliest instant the endpoint asks to be driven at, or the reconnect wait ends.
    #[must_use]
    pub fn deadline(&self, endpoint: &Endpoint) -> Option<Instant> {
        let waiting = match self.held {
            Held::Waiting(at) => Some(at),
            _ => None,
        };
        match (endpoint.deadline(), waiting) {
            (Some(due), Some(at)) => Some(due.min(at)),
            (due, at) => due.or(at),
        }
    }
}
