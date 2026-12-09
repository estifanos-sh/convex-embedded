//! The relay's socket as every host holds it, a WebSocket a browser worker opens itself
//! ([`Carrier::Socket`]) or a byte stream the native loop dials ([`Carrier::Stream`]): when to open
//! one, when to let it go, and Convex's reconnect wait between. Every wait ends on its event
//! (`docs/spec/principles.yaml`, Events): the socket's open, message and close, the network coming
//! up or going down, the page becoming visible, a dial through the relay; and one clock, the
//! reconnect wait after a socket that reached the relay closed ([`Backoff`]).
//!
//! The host performs what each event tells it ([`Told`]), letting go of its socket before opening
//! the next, so it holds at most one, and this holds a socket in [`Held::Dialed`] or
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
    Backoff(Instant),
    Dialed {
        socket: u32,
    },
    Open {
        socket: u32,
    },
}

// docs/spec/sync/peers.yaml, Dialed
pub struct Dial {
    pub socket: u32,
    pub url: String,
}

/// What the host performs after an exchange's events: let go of its socket, then open one at the
/// relay's WebSocket URL, and why the relay's socket went down, in order.
#[derive(Default)]
pub struct Told {
    pub drop: bool,
    pub dial: Option<Dial>,
    pub downs: Vec<Down>,
}

pub struct Socket {
    held: Held,
    backoff: Backoff,
    relayed: bool,
    dialed: u32,
    pub stale: u64,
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
            dialed: 0,
            stale: 0,
        }
    }

    #[must_use]
    pub const fn held(&self) -> Held {
        self.held
    }

    /// Asks the host for the relay's socket when it holds none, ending a reconnect wait.
    fn connect(&mut self, endpoint: &Endpoint, told: &mut Told) {
        if matches!(self.held, Held::Down | Held::Backoff(_))
            && let Some(url) = endpoint.relay_socket()
        {
            self.dialed = self.dialed.wrapping_add(1);
            let socket = self.dialed;
            self.held = Held::Dialed { socket };
            told.dial = Some(Dial { socket, url });
        }
    }

    /// The relay's socket ended: one that reached the relay is dialed again after the reconnect
    /// wait, a failed attempt waits for the next event.
    fn ended(&mut self, endpoint: &mut Endpoint, now: Instant) {
        let reached = endpoint.relayed();
        endpoint.relay_closed();
        self.held = if reached {
            Held::Backoff(now + self.backoff.wait())
        } else {
            Held::Down
        };
    }

    // docs/spec/sync/peers.yaml, Dialed
    fn holds(&mut self, socket: u32) -> bool {
        let held = self.held == Held::Open { socket };
        if !held {
            self.stale += 1;
        }
        held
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

    /// The host's WebSocket `socket` opened under `protocol`.
    pub fn opened(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        socket: u32,
        protocol: &str,
        told: &mut Told,
    ) {
        let carrier = if protocol == PROTOCOL {
            Ok(Carrier::Socket)
        } else {
            Err(Down::Version)
        };
        self.open(endpoint, now, socket, carrier, told);
    }

    /// The host's byte stream `socket` to the relay connected, at `addr`.
    #[cfg(feature = "stream")]
    pub fn connected(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        socket: u32,
        addr: SocketAddr,
        told: &mut Told,
    ) {
        self.open(endpoint, now, socket, Ok(Carrier::Stream(addr)), told);
    }

    fn open(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        socket: u32,
        carrier: Result<Carrier, Down>,
        told: &mut Told,
    ) {
        match self.held {
            Held::Dialed { socket: held } if held == socket => {}
            Held::Open { socket: held } if held == socket => {
                return self.fail(endpoint, now, Down::Socket, told);
            }
            Held::Dialed { .. } | Held::Open { .. } | Held::Down | Held::Backoff(_) => {
                self.stale += 1;
                return;
            }
        }
        self.held = Held::Open { socket };
        if let Err(down) = carrier.and_then(|carrier| endpoint.relay_opened(now, carrier)) {
            self.fail(endpoint, now, down, told);
        }
    }

    /// One binary message of the host's WebSocket `socket`, a relay frame.
    pub fn message(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        socket: u32,
        message: BytesMut,
        told: &mut Told,
    ) {
        if self.holds(socket) {
            let taken = endpoint.relay_message(now, message);
            self.took(endpoint, now, taken, told);
        }
    }

    /// Bytes read from the host's stream `socket`, those of a message cut short left in `bytes`
    /// for the next read.
    #[cfg(feature = "stream")]
    pub fn bytes(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        socket: u32,
        bytes: &mut BytesMut,
        told: &mut Told,
    ) {
        if self.holds(socket) {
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
        match taken {
            Ok(()) => {
                if endpoint.relay_served() {
                    self.backoff.served();
                }
            }
            Err(down) => self.fail(endpoint, now, down, told),
        }
    }

    /// The host's socket `socket` closed or erred, or its dial found no address: the host lets go
    /// of what it holds of it.
    pub fn closed(&mut self, endpoint: &mut Endpoint, now: Instant, socket: u32, told: &mut Told) {
        match self.held {
            Held::Dialed { socket: held } | Held::Open { socket: held } if held == socket => {
                told.drop = true;
                self.ended(endpoint, now);
            }
            Held::Dialed { .. } | Held::Open { .. } | Held::Down | Held::Backoff(_) => {
                self.stale += 1;
            }
        }
    }

    /// The device's network hint: up dials a relay socket that is down, ending a reconnect wait
    /// as Convex's `online` does; down lets the socket go and ends the wait.
    pub fn network(&mut self, endpoint: &mut Endpoint, online: bool, told: &mut Told) {
        if online {
            self.connect(endpoint, told);
            return;
        }
        if matches!(self.held, Held::Dialed { .. } | Held::Open { .. }) {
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
        if let Held::Backoff(at) = self.held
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
            Held::Backoff(at) => Some(at),
            _ => None,
        };
        match (endpoint.deadline(), waiting) {
            (Some(due), Some(at)) => Some(due.min(at)),
            (due, at) => due.or(at),
        }
    }
}
