//! `bench endpoint station`: what a host's drive costs for one frame bigger than the stream's
//! window (docs/spec/sync/peers.yaml, Link). Two stations on loopback sockets share one poll, as
//! the native host loop's does, and the dialer writes one frame; each wake of the poll is counted
//! as an event (a socket was ready) or a timer (the poll's timeout, the stations' earliest
//! deadline, ran out). Bytes a stream took on its `Writable` must leave in the turn that heard it,
//! so the timer wakes stay what the frame's tail costs and do not grow with its windows. A second
//! case writes the same frame through [`Unsent`] over two in-memory endpoints and counts the bytes
//! the waiting buffer moved, which grow with the frame and not with its windows.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use host::endpoint::{Addr, Config, Endpoint, Event, Heard, Link, Protocol, Station, Unsent};
use mio::{Events, Poll, Token};

use super::gated::{CONTRACT, SCHEMA};

const SIZES: [usize; 2] = [1 << 20, 10 << 20];

/// How long a wake may wait with no deadline before the case fails: a hang guard for the harness.
const GUARD: Duration = Duration::from_secs(10);

/// The rounds the in-memory case may take before it fails: a hang guard for the harness.
const ROUNDS: usize = 2_000_000;

fn endpoint(seed: u8) -> Option<Endpoint> {
    Endpoint::new(
        &[seed; 32],
        Config {
            protocol: Protocol {
                contract: CONTRACT.to_owned(),
                schema: SCHEMA.to_owned(),
            },
            relay: None,
            roots: None,
        },
    )
}

struct Wakes {
    events: u64,
    timers: u64,
    /// The turns that returned with a connection touched and not driven, whose bytes waited for
    /// the wake after.
    undriven: u64,
}

fn loopback(size: usize) -> Option<Wakes> {
    let mut poll = Poll::new().ok()?;
    let registry = poll.registry().try_clone().ok()?;
    let mut dialer = Station::open(&registry, Token(10), endpoint(1)?).ok()?;
    let mut acceptor = Station::open(&registry, Token(20), endpoint(2)?).ok()?;
    let key = acceptor.key();
    let at = SocketAddr::from(([127, 0, 0, 1], acceptor.port()));
    dialer.dial(&registry, Instant::now(), key, vec![at], false);
    let mut wakes = Wakes {
        events: 0,
        timers: 0,
        undriven: 0,
    };
    let mut events = Events::with_capacity(64);
    let mut received = 0;
    let mut sent = false;
    let mut pending = true;
    while received < size {
        let now = Instant::now();
        let due = [dialer.deadline(), acceptor.deadline()]
            .into_iter()
            .flatten()
            .min();
        let timeout = if pending {
            Duration::ZERO
        } else {
            due.map_or(GUARD, |due| due.saturating_duration_since(now))
        };
        poll.poll(&mut events, Some(timeout)).ok()?;
        if !pending {
            if events.is_empty() {
                due?;
                wakes.timers += 1;
            } else {
                wakes.events += 1;
            }
        }
        pending = false;
        for event in &events {
            dialer.ready(event.token());
            acceptor.ready(event.token());
        }
        let now = Instant::now();
        let mut opened = None;
        for heard in dialer.turn(&registry, now) {
            if let Heard::Opened { link, .. } = heard {
                opened = Some(link);
            }
        }
        wakes.undriven += u64::from(dialer.undriven() > 0);
        if let (false, Some(link)) = (sent, opened) {
            dialer.send(link, vec![7; size]);
            sent = true;
            pending = true;
        }
        for heard in acceptor.turn(&registry, now) {
            if let Heard::Received { bytes, .. } = heard {
                received += bytes.len();
            }
        }
        wakes.undriven += u64::from(acceptor.undriven() > 0);
    }
    Some(wakes)
}

struct Moved {
    moved: u64,
    writable: u64,
}

fn waiting(size: usize) -> Option<Moved> {
    let mut dialer = endpoint(1)?;
    let mut acceptor = endpoint(2)?;
    let at = [
        host::endpoint::mapped(SocketAddr::from(([127, 0, 0, 1], 4001))),
        host::endpoint::mapped(SocketAddr::from(([127, 0, 0, 1], 4002))),
    ];
    let key = acceptor.key();
    let mut now = Instant::now();
    dialer.dial(
        now,
        &Addr {
            key,
            direct: vec![at[1]],
            relay: false,
        },
    )?;
    let mut unsent = Unsent::default();
    let mut link: Option<Link> = None;
    let mut written = false;
    let (mut received, mut writable) = (0, 0);
    let mut flight: Vec<(usize, Vec<u8>)> = Vec::new();
    for _ in 0..ROUNDS {
        for (index, end) in [&mut dialer, &mut acceptor].into_iter().enumerate() {
            end.drive(now, &mut |_, bytes| {
                flight.push((1 - index, bytes.to_vec()));
            });
            let events: Vec<Event> = end.events().collect();
            for event in events {
                match event {
                    Event::Opened { link: opened, .. } if index == 0 => {
                        unsent.opened(opened);
                        link = Some(opened);
                    }
                    Event::Received { bytes, .. } => received += bytes.len(),
                    Event::Writable { link } if index == 0 => {
                        writable += 1;
                        unsent.writable(end, link);
                    }
                    _ => {}
                }
            }
        }
        if let (false, Some(link)) = (written, link) {
            unsent.send(&mut dialer, link, vec![7; size]);
            written = true;
        }
        if received == size {
            return Some(Moved {
                moved: unsent.moved,
                writable,
            });
        }
        for (to, bytes) in std::mem::take(&mut flight) {
            let (end, from) = if to == 0 {
                (&mut dialer, at[1])
            } else {
                (&mut acceptor, at[0])
            };
            end.datagram(now, from, None, BytesMut::from(bytes.as_slice()));
        }
        now += Duration::from_millis(1);
    }
    None
}

/// Both cases at 1 MiB and 10 MiB; false when a case did not finish, a turn left bytes undriven,
/// or the waiting buffer moved more bytes than the frame holds.
pub(crate) fn station() -> bool {
    let mut held = true;
    for size in SIZES {
        let Some(wakes) = loopback(size) else {
            println!("gate endpoint station {size} B: FAIL (the frame did not arrive)");
            return false;
        };
        let Some(moved) = waiting(size) else {
            println!("gate endpoint station {size} B: FAIL (the in-memory frame did not arrive)");
            return false;
        };
        println!(
            "gate endpoint station {size} B: {} event wakes, {} timer wakes, {} turns left bytes undriven; waiting buffer moved {} B over {} writable events",
            wakes.events, wakes.timers, wakes.undriven, moved.moved, moved.writable,
        );
        held &= wakes.undriven == 0 && moved.moved <= size as u64;
    }
    println!(
        "gate endpoint station: every turn left nothing undriven and moved each byte at most once: {}",
        if held { "pass" } else { "FAIL" },
    );
    held
}
