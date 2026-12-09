//! The browser module's endpoint: the one sans-IO endpoint (`crates/endpoint`) with its relay over
//! the worker's WebSocket (`endpoint::Carrier::Socket`), relayed only, since a page has no UDP
//! socket. The worker performs what each exchange answers: it lets go of the relay's WebSocket and
//! opens one at the URL and under the subprotocol it is told, hands over its open, its binary messages and its close, sends
//! the messages the endpoint owes, and wakes the module at the one instant it names. When to open
//! and let go of the socket is `endpoint::Socket`'s, every wait ending on its event.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use binding::{Failure, Reader, Refusal, Reply, Writer};
use bytes::{Bytes, BytesMut};
use endpoint::{
    Addr, Config, Endpoint, Event, Key, Link, PROTOCOL, Protocol, Refusal as Refused, Socket, Told,
    Unsent, Url,
};

use super::memory;

struct Peer {
    endpoint: Endpoint,
    socket: Socket,
    unsent: Unsent,
    /// The worker's monotonic clock, in milliseconds, at `base`: every instant is an offset of it.
    base: Instant,
    base_ms: f64,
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
struct Exchanged {
    told: Told,
    dialed: Vec<(Key, Option<Link>)>,
    /// The streams that took all the bytes an order handed them, by link and stream, which the
    /// worker reports writable before any event of the exchange; one a drive's event wrote is
    /// reported at that event.
    writable: Vec<(Link, u32)>,
    /// The room streams an order opened, by link: none where the link took no more.
    streamed: Vec<(Link, Option<u32>)>,
}

impl Peer {
    fn at(&self, mono_ms: f64) -> Instant {
        self.base
            + Duration::try_from_secs_f64((mono_ms - self.base_ms) / 1000.0).unwrap_or_default()
    }

    fn ms(&self, at: Instant) -> f64 {
        self.base_ms + at.saturating_duration_since(self.base).as_secs_f64() * 1000.0
    }

    /// One order of the worker's, read from `request` whatever the socket's state, so the next
    /// order starts where this one ends: a message's bytes are split off it where they lie.
    fn order(
        &mut self,
        now: Instant,
        request: &mut BytesMut,
        exchanged: &mut Exchanged,
    ) -> Result<(), Refusal> {
        let (endpoint, socket, told) = (&mut self.endpoint, &mut self.socket, &mut exchanged.told);
        let unsent = &mut self.unsent;
        let mut input = Reader::new(request);
        let tag = input.tag(10)?;
        let mut message = None;
        match tag {
            0 => {
                let key = Key(input.array()?);
                let addr = Addr {
                    key,
                    direct: Vec::new(),
                    relay: true,
                };
                let link = socket.dial(endpoint, now, &addr, told);
                exchanged.dialed.push((key, link));
            }
            1 => {
                let link = Link(input.u32()?);
                let stream = input.u32()?;
                let bytes = input.slice()?.to_vec();
                if unsent.send(endpoint, link, stream, bytes) {
                    exchanged.writable.push((link, stream));
                }
            }
            9 => {
                let link = Link(input.u32()?);
                exchanged.streamed.push((link, endpoint.open(link)));
            }
            2 => endpoint.close(now, Link(input.u32()?)),
            3 => {
                let id = input.u32()?;
                let protocol = input.text()?;
                socket.opened(endpoint, now, id, protocol, told);
            }
            4 => message = Some((input.u32()?, input.slice()?.len())),
            5 => {
                let id = input.u32()?;
                socket.closed(endpoint, now, id, told);
            }
            6 => {
                let online = input.bool()?;
                socket.network(endpoint, online, told);
            }
            7 => socket.visible(endpoint, told),
            _ => {
                let link = Link(input.u32()?);
                match Refused::decode(input.text()?) {
                    Some(refusal) => endpoint.refuse(now, link, refusal),
                    None => endpoint.close(now, link),
                }
            }
        }
        let read = input.at();
        let len = message.map_or_default(|(_, len)| len);
        bytes::Buf::advance(request, read - len);
        if let Some((id, _)) = message {
            let message = request.split_to(len);
            socket.message(endpoint, now, id, message, told);
        }
        Ok(())
    }

    /// Drives the endpoint into `events`, a `Writable` kept only where its stream took all that
    /// waited for it, so no link is reported writable after its `Ended`; answers whether the
    /// relay's handshake newly completed. Bytes a stream took on its `Writable` are written after
    /// the drive that heard it, so the endpoint is driven again until no event wrote any.
    fn drive(&mut self, now: Instant, exchanged: &mut Exchanged, events: &mut Vec<Event>) -> bool {
        let mut newly = false;
        loop {
            newly |= self
                .socket
                .turn(&mut self.endpoint, now, &mut |_, _| {}, &mut exchanged.told);
            let heard = events.len();
            events.extend(self.endpoint.events());
            let mut wrote = false;
            let mut kept = heard;
            for at in heard..events.len() {
                let keep = match &events[at] {
                    Event::Writable { link, stream } => {
                        wrote = true;
                        self.unsent.writable(&mut self.endpoint, *link, *stream)
                    }
                    Event::Opened { link, .. } => {
                        self.unsent.opened(*link);
                        true
                    }
                    Event::Ended { link, .. } => {
                        self.unsent.ended(*link);
                        true
                    }
                    Event::Received { .. } | Event::Streamed { .. } => true,
                };
                if keep {
                    events.swap(kept, at);
                    kept += 1;
                }
            }
            events.truncate(kept);
            if !wrote {
                return newly;
            }
        }
    }

    /// Drives the endpoint and writes what the worker performs: whether to let go of the relay's
    /// socket and where and under which subprotocol to open the next, the events in order, the messages the socket owes, and
    /// the instant to wake the module at.
    fn answer(&mut self, now: Instant, mut exchanged: Exchanged) -> Writer<'static> {
        let mut events = std::mem::take(&mut self.events);
        let newly = self.drive(now, &mut exchanged, &mut events);
        let told = &exchanged.told;
        let mut size = 32
            + told
                .dial
                .as_ref()
                .map_or_default(|dial| 4 + dial.url.len() + PROTOCOL.len())
            + 40 * (events.len()
                + exchanged.dialed.len()
                + exchanged.writable.len()
                + exchanged.streamed.len())
            + 12 * told.downs.len();
        for event in &events {
            if let Event::Received { bytes, .. } = event {
                size += bytes.len();
            }
        }
        if let Ok(Some(owed)) = self.endpoint.relay_out() {
            size += owed.bytes.len() + 4 * owed.ends.len();
        }
        let mut out = Reply::ok(size);
        out.bool(told.drop);
        out.option(told.dial.as_ref(), &mut |out, dial| {
            out.u32(dial.socket);
            out.str(&dial.url);
            out.str(PROTOCOL);
        });
        out.count(
            events.len()
                + exchanged.dialed.len()
                + exchanged.writable.len()
                + exchanged.streamed.len()
                + told.downs.len()
                + usize::from(newly),
        );
        for (key, link) in &exchanged.dialed {
            out.byte(4);
            out.raw(&key.0);
            out.option(link.as_ref(), &mut |out, link| out.u32(link.0));
        }
        for down in &told.downs {
            out.byte(6);
            out.str(down.name());
        }
        if newly {
            out.byte(5);
        }
        for (link, stream) in &exchanged.writable {
            out.byte(2);
            out.u32(link.0);
            out.u32(*stream);
        }
        for (link, stream) in &exchanged.streamed {
            out.byte(7);
            out.u32(link.0);
            out.option(stream.as_ref(), &mut |out, stream| out.u32(*stream));
            out.bool(true);
        }
        for event in &events {
            written(&mut out, event);
        }
        events.clear();
        self.events = events;
        match self.endpoint.relay_out() {
            Ok(Some(owed)) => {
                out.count(owed.ends.len());
                let mut start = 0;
                for &end in owed.ends.iter() {
                    out.bytes(owed.bytes.owed().get(start..end).unwrap_or_default());
                    start = end;
                }
                owed.bytes.clear();
                owed.ends.clear();
            }
            _ => out.count(0),
        }
        let wake = self.socket.deadline(&self.endpoint);
        out.option(wake.map(|at| self.ms(at)).as_ref(), &mut |out, ms| {
            out.f64(*ms);
        });
        out
    }
}

/// One of the endpoint's events as the worker reads it: its tag, then its fields.
fn written(out: &mut Writer<'static>, event: &Event) {
    match event {
        Event::Opened { link, peer, dialed } => {
            out.byte(0);
            out.u32(link.0);
            out.raw(&peer.0);
            out.bool(*dialed);
        }
        Event::Received {
            link,
            stream,
            bytes,
        } => {
            out.byte(1);
            out.u32(link.0);
            out.u32(*stream);
            out.bytes(bytes);
        }
        Event::Writable { link, stream } => {
            out.byte(2);
            out.u32(link.0);
            out.u32(*stream);
        }
        Event::Streamed { link, stream } => {
            out.byte(7);
            out.u32(link.0);
            out.option(Some(stream), &mut |out, stream| out.u32(*stream));
            out.bool(false);
        }
        Event::Ended { link, ended } => {
            out.byte(3);
            out.u32(link.0);
            out.str(ended.name());
        }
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

/// Opens an endpoint under the device key the secret slot of the store the request names holds
/// (docs/spec/sync/keys.yaml, Slot), speaking its protocol, reachable through its relay when it
/// names one, admitted there by its token; answers its handle and its key. A store whose slot has
/// not answered yet (its `keyed` effect) opens none.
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
    let store = input.u32()?;
    let contract = input.str()?;
    let schema = input.str()?;
    let relay = input.option(&mut |input| input.str())?;
    let token = input.option(&mut |input| input.str())?;
    input.finish()?;
    let relay = match relay {
        Some(url) => Some((
            Url::decode(&url).ok_or_else(|| {
                Failure::coded("EMBEDDED_INVALID_ARGUMENT", "the relay is not a URL")
            })?,
            token,
        )),
        None => None,
    };
    let config = Config {
        protocol: Protocol { contract, schema },
        relay,
    };
    let endpoint = super::seeded(store, |seed| Endpoint::new(seed, config))
        .ok_or_else(|| {
            Failure::coded(
                "EMBEDDED_INVALID_ARGUMENT",
                "the store holds no device key yet",
            )
        })?
        .ok_or_else(|| {
            Failure::coded(
                "EMBEDDED_INVALID_ARGUMENT",
                "the endpoint's key or TLS did not open",
            )
        })?;
    let key = endpoint.key();
    let peer = Peer {
        endpoint,
        socket: Socket::new(),
        unsent: Unsent::default(),
        base: Instant::now(),
        base_ms: mono_ms,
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
            let mut exchanged = Exchanged::default();
            while !request.is_empty() {
                peer.order(now, &mut request, &mut exchanged)?;
            }
            Ok(peer.answer(now, exchanged).message())
        })
    });
    memory::reply(match answered {
        Ok(message) => message,
        Err(failure) => Reply::failed(&failure).into(),
    })
}

/// What the endpoint `handle` names counted (`endpoint::Counts`), read by a host that observes its
/// session (docs/spec/sync/peers.yaml, Observed): links opened and ended, datagrams and bytes each
/// way with their relayed share, direct paths, rounds and reflexive addresses, each an `f64`.
#[unsafe(no_mangle)]
#[expect(
    clippy::cast_precision_loss,
    reason = "a count far below 2^53, which JavaScript carries as a number"
)]
pub extern "C" fn endpoint_counts(handle: u32) -> *mut u8 {
    let counted = ENDPOINTS.with_borrow_mut(|endpoints| {
        slot(endpoints, handle)
            .and_then(|slot| slot.as_ref())
            .map(|peer| peer.endpoint.counts)
    });
    let Some(counts) = counted else {
        return memory::reply(Reply::failed(&Failure::coded(
            "EMBEDDED_CLOSED",
            "no endpoint is open under this handle",
        )));
    };
    let mut out = Reply::ok(8 * 11);
    for count in [
        counts.opened,
        counts.ended,
        counts.datagrams_in,
        counts.datagrams_out,
        counts.bytes_in,
        counts.bytes_out,
        counts.relay_in,
        counts.relay_out,
        counts.direct,
        counts.rounds,
        counts.reflexive,
    ] {
        out.f64(count as f64);
    }
    memory::reply(out.message())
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
