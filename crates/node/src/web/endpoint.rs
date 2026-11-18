//! The browser module's endpoint: the one sans-IO endpoint (`crates/endpoint`) with its relay over
//! the worker's WebSocket ([`Carrier::Socket`]), relayed only, since a page has no UDP socket. The
//! worker performs what each exchange answers: it opens the relay's WebSocket when told, hands
//! over its open, its binary messages and its close, sends the messages the endpoint owes, and
//! wakes the module at the one instant it names.
//!
//! The relay's socket waits only on events (`docs/spec/principles.yaml`, Events): the socket's
//! own, the network coming up or going down, the page becoming visible, and a dial through the
//! relay. One clock is the socket's, Convex's reconnect wait after a socket that reached the relay
//! closed ([`Backoff`]); the other is QUIC's own deadline.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use binding::{Failure, Reader, Refusal, Reply, Writer};
use bytes::{Bytes, BytesMut};
use endpoint::{Backoff, Carrier, Config, Down, Ended, Endpoint, Event, Key, Link, Url};

use super::memory;

/// The WebSocket subprotocol the relay answers its clients under (iroh-relay 1.4.1 `http.rs`).
const PROTOCOL: &str = "iroh-relay-v2";

/// The relay's WebSocket, as the worker holds it.
enum Socket {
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

struct Peer {
    endpoint: Endpoint,
    /// The worker's monotonic clock, in milliseconds, at `base`: every instant is an offset of it.
    base: Instant,
    base_ms: f64,
    socket: Socket,
    backoff: Backoff,
    relayed: bool,
    /// The events of an exchange, kept across exchanges so an answer allocates none.
    events: Vec<Event>,
}

thread_local! {
    /// Every endpoint this module has open, by handle (its index plus one), on the worker's one
    /// thread.
    static ENDPOINTS: RefCell<Vec<Option<Peer>>> = const { RefCell::new(Vec::new()) };
}

/// What one exchange told the worker, beside the endpoint's own events.
#[derive(Default)]
struct Told {
    dial: bool,
    drop: bool,
    downs: Vec<Down>,
    dialed: Vec<(Key, Option<Link>)>,
}

impl Peer {
    fn at(&self, mono_ms: f64) -> Instant {
        self.base
            + Duration::try_from_secs_f64((mono_ms - self.base_ms) / 1000.0).unwrap_or_default()
    }

    fn ms(&self, at: Instant) -> f64 {
        self.base_ms + at.saturating_duration_since(self.base).as_secs_f64() * 1000.0
    }

    /// Asks the worker for the relay's socket when it has none, ending a reconnect wait.
    fn connect(&mut self, told: &mut Told) {
        if self.endpoint.relay().is_some()
            && matches!(self.socket, Socket::Down | Socket::Waiting(_))
        {
            self.socket = Socket::Dialing;
            told.dial = true;
        }
    }

    /// The relay's socket ended: one that reached the relay is dialed again after the reconnect
    /// wait, a failed attempt waits for the next event.
    fn closed(&mut self, now: Instant) {
        self.endpoint.relay_closed();
        self.socket = match self.socket {
            Socket::Open { reached: true } => Socket::Waiting(now + self.backoff.wait()),
            _ => Socket::Down,
        };
    }

    fn fail(&mut self, now: Instant, down: Down, told: &mut Told) {
        told.drop = true;
        told.downs.push(down);
        self.closed(now);
    }

    /// One order of the worker's, read from `request`: a message's bytes are split off it where
    /// they lie.
    fn order(
        &mut self,
        now: Instant,
        request: &mut BytesMut,
        told: &mut Told,
    ) -> Result<(), Refusal> {
        let mut input = Reader::new(request);
        let tag = input.tag(8)?;
        let mut message = None;
        match tag {
            0 => {
                let key = Key(input.array()?);
                let link = self.endpoint.dial(
                    now,
                    &endpoint::Addr {
                        key,
                        direct: Vec::new(),
                        relay: true,
                    },
                );
                told.dialed.push((key, link));
                if matches!(self.socket, Socket::Down) {
                    self.connect(told);
                }
            }
            1 => {
                let link = Link(input.u32()?);
                let bytes = input.slice()?;
                self.endpoint.send(link, bytes);
            }
            2 => self.endpoint.close(now, Link(input.u32()?)),
            3 => {
                let protocol = input.text()?;
                if matches!(self.socket, Socket::Dialing) {
                    self.socket = Socket::Open { reached: false };
                    let opened = if protocol == PROTOCOL {
                        self.endpoint.relay_opened(now, Carrier::Socket)
                    } else {
                        Err(Down::Version)
                    };
                    if let Err(down) = opened {
                        self.fail(now, down, told);
                    }
                }
            }
            4 => message = Some(input.slice()?.len()),
            5 => {
                if matches!(self.socket, Socket::Dialing | Socket::Open { .. }) {
                    self.closed(now);
                }
            }
            6 => {
                if input.bool()? {
                    self.connect(told);
                } else {
                    if matches!(self.socket, Socket::Dialing | Socket::Open { .. }) {
                        told.drop = true;
                        self.endpoint.relay_closed();
                    }
                    self.socket = Socket::Down;
                }
            }
            _ => self.connect(told),
        }
        let read = input.at();
        let len = message.unwrap_or_default();
        bytes::Buf::advance(request, read - len);
        if message.is_some() {
            let message = request.split_to(len);
            if let Socket::Open { reached } = &mut self.socket {
                match self.endpoint.relay_message(now, message) {
                    Ok(()) => {
                        *reached |= self.endpoint.relayed();
                        if self.endpoint.relay_served() {
                            self.backoff.served();
                        }
                    }
                    Err(down) => self.fail(now, down, told),
                }
            }
        }
        Ok(())
    }

    /// Drives the endpoint and writes what the worker performs: whether to open or let go of the
    /// relay's socket, the events in order, the messages the socket owes, and the instant to wake
    /// the module at.
    fn answer(&mut self, now: Instant, mut told: Told) -> Writer<'static> {
        if let Socket::Waiting(at) = self.socket
            && at <= now
        {
            self.connect(&mut told);
        }
        self.endpoint.drive(now, &mut |_, _| {});
        if let Err(down) = self.endpoint.relay_out() {
            self.fail(now, down, &mut told);
        }
        let relayed = self.endpoint.relayed();
        let newly = relayed && !self.relayed;
        self.relayed = relayed;
        let mut events = std::mem::take(&mut self.events);
        events.extend(self.endpoint.events());
        let mut size = 32 + 40 * (events.len() + told.dialed.len()) + 2 * told.downs.len();
        for event in &events {
            if let Event::Received { bytes, .. } = event {
                size += bytes.len();
            }
        }
        if let Ok(Some(owed)) = self.endpoint.relay_out() {
            size += owed.bytes.len() + 4 * owed.ends.len();
        }
        let mut out = Reply::ok(size);
        out.bool(told.dial);
        out.bool(told.drop);
        out.count(events.len() + told.dialed.len() + told.downs.len() + usize::from(newly));
        for (key, link) in &told.dialed {
            out.byte(4);
            out.raw(&key.0);
            out.option(link.as_ref(), &mut |out, link| out.u32(link.0));
        }
        for down in &told.downs {
            out.byte(6);
            out.byte(*down as u8);
        }
        if newly {
            out.byte(5);
        }
        for event in &events {
            match event {
                Event::Opened { link, peer, dialed } => {
                    out.byte(0);
                    out.u32(link.0);
                    out.raw(&peer.0);
                    out.bool(*dialed);
                }
                Event::Received { link, bytes } => {
                    out.byte(1);
                    out.u32(link.0);
                    out.bytes(bytes);
                }
                Event::Writable { link } => {
                    out.byte(2);
                    out.u32(link.0);
                }
                Event::Ended { link, ended } => {
                    out.byte(3);
                    out.u32(link.0);
                    out.byte(match ended {
                        Ended::Closed => 0,
                        Ended::Idle => 1,
                        Ended::Refused => 2,
                        Ended::Lost => 3,
                    });
                }
            }
        }
        events.clear();
        self.events = events;
        match self.endpoint.relay_out() {
            Ok(Some(owed)) if matches!(self.socket, Socket::Open { .. }) => {
                out.count(owed.ends.len());
                let mut start = 0;
                for &end in owed.ends.iter() {
                    out.bytes(owed.bytes.get(start..end).unwrap_or_default());
                    start = end;
                }
                owed.bytes.clear();
                owed.ends.clear();
            }
            _ => out.count(0),
        }
        let waiting = match self.socket {
            Socket::Waiting(at) => Some(at),
            _ => None,
        };
        let wake = match (self.endpoint.deadline(), waiting) {
            (Some(due), Some(at)) => Some(due.min(at)),
            (due, at) => due.or(at),
        };
        out.option(wake.map(|at| self.ms(at)).as_ref(), &mut |out, ms| {
            out.f64(*ms);
        });
        out
    }
}

fn mono(mono_ms: f64) -> Result<f64, Failure> {
    if mono_ms.is_finite() && mono_ms >= 0.0 {
        Ok(mono_ms)
    } else {
        Err(Failure::coded(
            "EMBEDDED_INVALID_ARGUMENT",
            "a monotonic time is finite",
        ))
    }
}

/// Opens an endpoint under the Ed25519 seed the request names, speaking its protocol, reachable
/// through its relay when it names one; answers its handle and its key.
///
/// # Safety
///
/// `request` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn endpoint_open(request: *mut u8, len: usize, mono_ms: f64) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let request = unsafe { memory::request(request, len) };
    memory::reply(match open(&request, mono_ms) {
        Ok((handle, key)) => {
            let mut out = Reply::ok(40);
            out.u32(handle);
            out.raw(&key.0);
            out.finish()
        }
        Err(failure) => Reply::failed(&failure),
    })
}

fn open(request: &[u8], mono_ms: f64) -> Result<(u32, Key), Failure> {
    let mono_ms = mono(mono_ms)?;
    let mut input = Reader::new(request);
    let secret = input.array()?;
    let alpn = input.bytes()?;
    let relay = input.option(&mut |input| input.str())?;
    input.finish()?;
    let relay = match relay {
        Some(url) => Some((
            Url::decode(&url).ok_or_else(|| {
                Failure::coded("EMBEDDED_INVALID_ARGUMENT", "the relay is not a URL")
            })?,
            None,
        )),
        None => None,
    };
    let endpoint = Endpoint::new(Config {
        secret,
        alpn,
        relay,
    })
    .ok_or_else(|| {
        Failure::coded(
            "EMBEDDED_INVALID_ARGUMENT",
            "the endpoint's key or TLS did not open",
        )
    })?;
    let key = endpoint.key();
    let peer = Peer {
        endpoint,
        base: Instant::now(),
        base_ms: mono_ms,
        socket: Socket::Down,
        backoff: Backoff::default(),
        relayed: false,
        events: Vec::new(),
    };
    let index = ENDPOINTS.with_borrow_mut(|endpoints| {
        // A closed endpoint's slot is reused, so opening and closing never grows the table.
        if let Some(index) = endpoints.iter().position(Option::is_none) {
            endpoints[index] = Some(peer);
            index
        } else {
            endpoints.push(Some(peer));
            endpoints.len() - 1
        }
    });
    let handle = u32::try_from(index + 1)
        .map_err(|_| Failure::coded("EMBEDDED_INVARIANT", "too many open endpoints"))?;
    Ok((handle, key))
}

/// One exchange with the endpoint `handle` names: the worker's orders in, in order, and what it
/// performs out ([`Peer::answer`]).
///
/// # Safety
///
/// `request` and `len` must name a block `binding_alloc` returned, handed over once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn endpoint_exchange(
    handle: u32,
    request: *mut u8,
    len: usize,
    mono_ms: f64,
) -> *mut u8 {
    // SAFETY: the caller hands over a block `binding_alloc` returned.
    let request = unsafe { memory::request(request, len) };
    let answered = mono(mono_ms).and_then(|mono_ms| {
        ENDPOINTS.with_borrow_mut(|endpoints| {
            let peer = slot(endpoints, handle)
                .and_then(Option::as_mut)
                .ok_or_else(|| {
                    Failure::coded("EMBEDDED_CLOSED", "no endpoint is open under this handle")
                })?;
            let now = peer.at(mono_ms);
            let mut request = BytesMut::from(Bytes::from(request.into_vec()));
            let mut told = Told::default();
            while !request.is_empty() {
                peer.order(now, &mut request, &mut told)?;
            }
            Ok(peer.answer(now, told).message())
        })
    });
    memory::reply(match answered {
        Ok(message) => message,
        Err(failure) => Reply::failed(&failure).into(),
    })
}

/// Closes the endpoint `handle` names and frees its slot; its links end with it.
#[unsafe(no_mangle)]
pub extern "C" fn endpoint_close(handle: u32) -> *mut u8 {
    ENDPOINTS.with_borrow_mut(|endpoints| {
        if let Some(slot) = slot(endpoints, handle) {
            *slot = None;
        }
    });
    memory::reply(Reply::done(Ok(())))
}

fn slot(endpoints: &mut [Option<Peer>], handle: u32) -> Option<&mut Option<Peer>> {
    usize::try_from(handle)
        .ok()
        .and_then(|handle| handle.checked_sub(1))
        .and_then(|index| endpoints.get_mut(index))
}
