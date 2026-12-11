//! Two vendored endpoints on the native loop's sockets (`host::endpoint::Net`), as a device holds
//! them, both reachable through one relay: one dials the other by key through it and has one
//! frame echoed back, then opens a room's stream on that link and has a frame echoed on it
//! (docs/spec/sync/peers.yaml, Room), and then, given a stock iroh endpoint's key on that relay,
//! dials it the same way. Every wait ends on its event or on the harness's guard.

use std::fmt::Write as _;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use host::endpoint::{Addr, Config, Down, Endpoint, Event, Key, Link, Net, Protocol, Unsent, Url};
use mio::{Events, Poll, Token};

/// What one step waits for at most before the probe reports it failed.
const GUARD: Duration = Duration::from_secs(20);

/// The idle a dialed link is watched over once its direct path is up.
const QUIET: Duration = Duration::from_secs(10);

/// The frame each link echoes: the stock peer's two-byte length, then the bytes.
const FRAME: &[u8] = b"\x00\x05probe";

/// One relay the probe reaches: its URL, the certificate its TLS is checked against when it is not
/// one the `WebPKI` roots hold, and the token it admits.
pub(crate) struct Relay<'a> {
    pub(crate) url: &'a str,
    pub(crate) root: Option<&'a [u8]>,
    pub(crate) token: Option<&'a str>,
}

struct Side {
    net: Net,
    unsent: Unsent,
    relayed: Option<Duration>,
    opened: Vec<(Link, Key)>,
    /// Bytes of room streams, and the room streams the peer opened.
    roomed: Vec<u8>,
    streamed: Vec<u32>,
    ended: Option<&'static str>,
    echo: bool,
    /// Whether its links carry a direct path: one established beside the relay's, or none ever
    /// sent through the relay.
    direct: bool,
}

struct Probe {
    poll: Poll,
    events: Events,
    sides: Vec<Side>,
    started: Instant,
}

impl Probe {
    fn open(relay: Option<&Relay<'_>>, count: usize) -> Result<Self, String> {
        let poll = Poll::new().map_err(|error| error.to_string())?;
        let mut sides = Vec::new();
        for at in 0..count {
            let endpoint = Endpoint::new(
                &iroh::SecretKey::generate().to_bytes(),
                Config {
                    protocol: Protocol {
                        contract: "gate".to_owned(),
                        schema: "0".to_owned(),
                    },
                    relay: relay
                        .map(|relay| {
                            Url::decode(relay.url)
                                .map(|url| (url, relay.token.map(str::to_owned)))
                                .ok_or_else(|| format!("{} is not a URL", relay.url))
                        })
                        .transpose()?,
                    roots: relay.and_then(|relay| relay.root.map(|root| vec![root.to_vec()])),
                },
            )
            .ok_or("the endpoint did not open")?;
            let net = Net::open(
                poll.registry(),
                Token(2 * at),
                endpoint,
                "0.0.0.0:0".parse().map_err(|_| "bind address")?,
            )
            .map_err(|error| error.to_string())?;
            sides.push(Side {
                net,
                unsent: Unsent::default(),
                relayed: None,
                opened: Vec::new(),
                roomed: Vec::new(),
                streamed: Vec::new(),
                ended: None,
                echo: at > 0,
                direct: false,
            });
        }
        Ok(Self {
            poll,
            events: Events::with_capacity(64),
            sides,
            started: Instant::now(),
        })
    }

    /// Turns every side until `done` holds, or [`GUARD`] passes.
    fn until(&mut self, done: &dyn Fn(&[Side]) -> bool) -> bool {
        self.within(GUARD, done)
    }

    /// The first side's datagrams out over `quiet` with nothing sent: none once every path it
    /// holds is either carrying the link or has ended (docs/spec/sync/peers.yaml, Connection).
    fn quiet(&mut self, quiet: Duration) -> u64 {
        let out = |probe: &mut Self| {
            probe.sides.first_mut().map_or(0, |side| {
                let counts = side.net.endpoint().counts;
                counts.datagrams_out - counts.relay_out
            })
        };
        let before = out(self);
        self.within(quiet, &|_| false);
        out(self) - before
    }

    /// Turns every side until `done` holds, or `guard` passes.
    fn within(&mut self, guard: Duration, done: &dyn Fn(&[Side]) -> bool) -> bool {
        let guard = Instant::now() + guard;
        loop {
            let now = Instant::now();
            let mut again = false;
            for side in &mut self.sides {
                if let Some(resolve) = side.net.resolving() {
                    let addresses = resolve.run();
                    side.net.resolved(self.poll.registry(), now, addresses);
                }
                if side.net.turn(self.poll.registry(), now) && side.relayed.is_none() {
                    side.relayed = Some(now - self.started);
                }
                let counts = side.net.endpoint().counts;
                side.direct = counts.direct > 0 || counts.relay_out == 0;
                let events: Vec<Event> = side.net.endpoint().events().collect();
                for event in events {
                    match event {
                        Event::Opened { link, peer, .. } => {
                            side.unsent.opened(link);
                            side.opened.push((link, peer));
                        }
                        Event::Received {
                            link,
                            stream,
                            bytes,
                        } => {
                            side.roomed.extend_from_slice(&bytes);
                            if side.echo {
                                side.unsent
                                    .send(side.net.endpoint(), link, stream, bytes.to_vec());
                                again = true;
                            }
                        }
                        Event::Writable { link, stream } => {
                            side.unsent.writable(side.net.endpoint(), link, stream);
                            again = true;
                        }
                        Event::Streamed { stream, .. } => side.streamed.push(stream),
                        Event::Ended { link, ended } => {
                            side.unsent.ended(link);
                            side.ended = Some(ended.name());
                        }
                    }
                }
            }
            if done(&self.sides) {
                return true;
            }
            if now >= guard {
                return false;
            }
            let wake = self
                .sides
                .iter()
                .filter_map(|side| side.net.deadline())
                .min()
                .map_or(guard, |deadline| deadline.min(guard));
            let wait = if again {
                Duration::ZERO
            } else {
                wake.saturating_duration_since(now)
            };
            if self.poll.poll(&mut self.events, Some(wait)).is_err() {
                return false;
            }
            for event in &self.events {
                for side in &mut self.sides {
                    if side.net.ready(event.token()) {
                        break;
                    }
                }
            }
        }
    }

    fn down(&self, at: usize) -> &'static str {
        self.sides
            .get(at)
            .and_then(|side| side.net.down())
            .map_or("none", Down::name)
    }

    /// The first side opens a room's stream on `link` and sends [`FRAME`] on it; answers whether
    /// the second side took the stream and the echo came back whole on it.
    fn room(&mut self, link: Link) -> Result<u32, String> {
        let Some(first) = self.sides.first_mut() else {
            return Err("no endpoint".to_owned());
        };
        first.roomed.clear();
        let stream = first
            .net
            .endpoint()
            .open(link)
            .ok_or("the link took no room stream")?;
        first
            .unsent
            .send(first.net.endpoint(), link, stream, FRAME.to_vec());
        if !self.until(&|sides| {
            sides.first().is_some_and(|side| side.roomed == FRAME)
                && sides.get(1).is_some_and(|side| !side.streamed.is_empty())
        }) {
            return Err("the room stream's frame was not echoed".to_owned());
        }
        Ok(stream)
    }

    /// The first side dials `key` at `direct` and through the relay when `relay`, and sends
    /// [`FRAME`] on a room stream of the link; answers whether the echo came back whole, and the link.
    fn echo(
        &mut self,
        key: Key,
        direct: Vec<SocketAddr>,
        relay: bool,
    ) -> Result<(Duration, Link), String> {
        let begun = Instant::now();
        let Some(first) = self.sides.first_mut() else {
            return Err("no endpoint".to_owned());
        };
        first.opened.clear();
        let addr = Addr { key, direct, relay };
        let link = first
            .net
            .dial(self.poll.registry(), Instant::now(), &addr)
            .ok_or("the dial began no link")?;
        if !self.until(&|sides| {
            sides
                .first()
                .is_some_and(|side| side.opened.iter().any(|(_, peer)| *peer == key))
                || sides.first().is_some_and(|side| side.ended.is_some())
        }) {
            return Err(format!("no link opened (relay down: {})", self.down(0)));
        }
        let Some(first) = self.sides.first_mut() else {
            return Err("no endpoint".to_owned());
        };
        if let Some(ended) = first.ended {
            return Err(format!("the link ended: {ended}"));
        }
        self.room(link)?;
        Ok((begun.elapsed(), link))
    }
}

/// Two endpoints of ours on `relay`: both reach it, the first dials the second and has a frame
/// echoed; with `stock`, the first then dials that stock endpoint and has a frame echoed too.
pub(crate) fn linked(relay: &Relay<'_>, stock: Option<[u8; 32]>) -> Result<String, String> {
    let mut probe = Probe::open(Some(relay), 2)?;
    if !probe.until(&|sides| sides.iter().all(|side| side.relayed.is_some())) {
        return Err(format!(
            "the relay's handshake did not complete (down: {}, {})",
            probe.down(0),
            probe.down(1)
        ));
    }
    let reached: Vec<u128> = probe
        .sides
        .iter()
        .filter_map(|side| side.relayed.map(|at| at.as_millis()))
        .collect();
    let second = probe
        .sides
        .get_mut(1)
        .map(|side| side.net.endpoint().key())
        .ok_or("no second endpoint")?;
    let (ours, linked) = probe.echo(second, Vec::new(), true)?;
    let stream = probe.room(linked)?;
    let mut line = format!(
        "handshakes at {reached:?} ms, ours to ours echoed in {} ms, and on room stream {stream}",
        ours.as_millis()
    );
    if let Some(stock) = stock {
        let (theirs, _) = probe.echo(Key(stock), Vec::new(), true)?;
        write!(line, ", ours to stock echoed in {} ms", theirs.as_millis())
            .map_err(|error| error.to_string())?;
    }
    Ok(line)
}

/// One endpoint of ours on `relay`, which must refuse it: answers why the relay's socket went down.
pub(crate) fn refused(relay: &Relay<'_>) -> Result<String, String> {
    let mut probe = Probe::open(Some(relay), 1)?;
    let reached = probe.until(&|sides| {
        sides
            .iter()
            .all(|side| side.relayed.is_some() || side.net.down().is_some())
    });
    match (reached, probe.sides.first().and_then(|side| side.relayed)) {
        (true, None) => Ok(probe.down(0).to_owned()),
        (true, Some(_)) => Err("the relay admitted it".to_owned()),
        (false, _) => Err("the relay neither admitted nor refused it".to_owned()),
    }
}

/// docs/spec/sync/peers.yaml, Dialed: the first side dials the second with `direct` in its book,
/// through `relay` when one is given: answers the echo's milliseconds and those until the dialer's
/// link carries a direct path, none when it never does within the guard.
fn dialed(
    relay: Option<&Relay<'_>>,
    direct: &dyn Fn(SocketAddr) -> Vec<SocketAddr>,
    sink: Option<&UdpSocket>,
) -> Result<String, String> {
    let mut probe = Probe::open(relay, 2)?;
    if relay.is_some() && !probe.until(&|sides| sides.iter().all(|side| side.relayed.is_some())) {
        return Err(format!(
            "the relay's handshake did not complete (down: {}, {})",
            probe.down(0),
            probe.down(1)
        ));
    }
    let second = probe.sides.get_mut(1).ok_or("no second endpoint")?;
    let at = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), second.net.bound().port());
    let key = second.net.endpoint().key();
    let begun = Instant::now();
    let (echoed, _) = probe.echo(key, direct(at), relay.is_some())?;
    let path = probe
        .until(&|sides| sides.first().is_some_and(|side| side.direct))
        .then(|| begun.elapsed().as_millis());
    let before = sink.map_or(0, drained);
    let quiet = probe.quiet(QUIET);
    let idle = sink.map_or(0, drained);
    let later = probe.quiet(QUIET);
    let after = sink.map_or(0, drained);
    let mut line = format!(
        "echoed in {} ms, direct path at {path:?} ms, {quiet} then {later} datagram(s) out over two {} s idles",
        echoed.as_millis(),
        QUIET.as_secs()
    );
    if sink.is_some() {
        write!(
            line,
            "; the unanswering address took {before}, then {idle}, then {after}"
        )
        .map_err(|error| error.to_string())?;
    }
    if later > 0 || after > 0 {
        return Err(format!("{line}; the link still sends once idle"));
    }
    Ok(line)
}

/// The datagrams `sink` holds, read and counted.
fn drained(sink: &UdpSocket) -> u64 {
    let mut buffer = [0u8; 2048];
    let mut count = 0;
    while sink.recv(&mut buffer).is_ok() {
        count += 1;
    }
    count
}

/// A book holding an address that takes datagrams and never answers beside the relay: a socket
/// of the probe's own, which counts what the link sends it.
pub(crate) fn blackholed(relay: &Relay<'_>) -> Result<String, String> {
    let sink = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| error.to_string())?;
    sink.set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let at = sink.local_addr().map_err(|error| error.to_string())?;
    dialed(Some(relay), &|_| vec![at], Some(&sink))
}

/// A book holding the peer's own address beside the relay.
pub(crate) fn direct(relay: &Relay<'_>) -> Result<String, String> {
    dialed(Some(relay), &|at| vec![at], None)
}

/// One endpoint of ours, with no relay, dials the stock endpoint `key` at 127.0.0.1:`port`, whose
/// TLS shares no key exchange group with ours: the link ends `contract` (docs/spec/sync/peers.yaml,
/// Gated).
pub(crate) fn unshared(key: [u8; 32], port: u16) -> Result<String, String> {
    let mut probe = Probe::open(None, 1)?;
    let begun = Instant::now();
    let first = probe.sides.first_mut().ok_or("no endpoint")?;
    first
        .net
        .dial(
            probe.poll.registry(),
            begun,
            &Addr {
                key: Key(key),
                direct: vec![SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)],
                relay: false,
            },
        )
        .ok_or("the dial began no link")?;
    if !probe.until(&|sides| {
        sides
            .first()
            .is_some_and(|side| side.ended.is_some() || !side.opened.is_empty())
    }) {
        return Err("the link neither opened nor ended".to_owned());
    }
    let first = probe.sides.first().ok_or("no endpoint")?;
    match first.ended {
        Some("contract") => Ok(format!(
            "ended contract in {} ms",
            begun.elapsed().as_millis()
        )),
        Some(ended) => Err(format!("ended {ended}, not contract")),
        None => Err("the link opened".to_owned()),
    }
}

/// No relay on either side: the book's address alone.
pub(crate) fn nearby() -> Result<String, String> {
    dialed(None, &|at| vec![at], None)
}
