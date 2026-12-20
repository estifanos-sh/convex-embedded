//! docs/spec/principles.yaml, Events

use std::net::SocketAddr;
use std::time::Instant;

use bytes::BytesMut;

use super::{Addr, Backoff, Carrier, Down, Endpoint, Link};

pub const PROTOCOL: &str = "iroh-relay-v3";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Held {
    Down,
    Backoff(Instant),
    Dialed { socket: u32 },
    Open { socket: u32 },
}

// docs/spec/sync/peers.yaml, Dialed
pub struct Dial {
    pub socket: u32,
    pub url: String,
}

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

    fn ended(&mut self, endpoint: &mut Endpoint, now: Instant) {
        let reached = endpoint.relayed();
        endpoint.relay_closed();
        self.held = if reached {
            Held::Backoff(now + self.backoff.wait(endpoint.draw()))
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

    pub fn dial(
        &mut self,
        endpoint: &mut Endpoint,
        now: Instant,
        addr: &Addr,
        told: &mut Told,
    ) -> Option<Link> {
        let link = endpoint.dial(now, addr);
        if self.held == Held::Down && addr.relay {
            self.connect(endpoint, told);
        }
        link
    }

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

    pub fn visible(&mut self, endpoint: &Endpoint, told: &mut Told) {
        self.connect(endpoint, told);
    }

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
