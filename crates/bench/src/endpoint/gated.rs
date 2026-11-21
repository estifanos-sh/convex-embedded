//! `bench endpoint gated`: the handshake's one gate (docs/spec/sync/peers.yaml, Gated) between two
//! vendored endpoints in this process, their datagrams handed across in memory and the clock a
//! simulated instant. A peer on another contract fails the TLS handshake with no link opened and no
//! byte of any stream; one on another schema negotiates the short offer and is refused `schema`
//! before its link opens; a dial of a key the far end does not hold fails TLS and is refused
//! `identity`; an acceptor surfaces no link it refused before it opened; a link refused after it
//! opened carries each reason to the far end on the close code alone. Each case counts the links opened, the stream bytes delivered, the datagrams
//! and bytes on the wire, and the reasons each end was told.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use host::endpoint::{Addr, Config, Ended, Endpoint, Event, Link, Protocol, Refusal};

/// The lengths the product's runtime has: a wire contract id (`sha256:` and 64 hex digits) and a
/// schema hash (64 hex digits).
pub(super) const CONTRACT: &str =
    "sha256:2fbcc191f790c82718f0b8ee7f33fc98219aba4e6e8a4833d5ec3593df13fe0a";
const OTHER_CONTRACT: &str =
    "sha256:0000000000000000000000000000000000000000000000000000000000000000";
pub(super) const SCHEMA: &str = "9f1c6b0e4d2a8b7c3e5f6a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d";
const OTHER_SCHEMA: &str = "1111111111111111111111111111111111111111111111111111111111111111";

/// What the dialer writes once its link opens, standing in for the first bytes after `hello`.
const FIRST: &[u8] = &[7; 64];

/// The rounds a case may take before it fails: a hang guard for the harness.
const ROUNDS: usize = 10_000;

/// One end of a case: its endpoint, its address and what it was told.
struct End {
    endpoint: Endpoint,
    at: SocketAddr,
    opened: Vec<Link>,
    received: usize,
    ended: Vec<Ended>,
    /// The datagrams it put on the wire and their bytes, a stateless refusal's among them.
    sent: (u64, u64),
}

impl End {
    fn new(seed: u8, contract: &str, schema: &str, port: u16) -> Option<Self> {
        let endpoint = Endpoint::new(
            &[seed; 32],
            Config {
                protocol: Protocol {
                    contract: contract.to_owned(),
                    schema: schema.to_owned(),
                },
                relay: None,
                roots: None,
            },
        )?;
        Some(Self {
            endpoint,
            at: host::endpoint::mapped(SocketAddr::from(([127, 0, 0, 1], port))),
            opened: Vec::new(),
            received: 0,
            ended: Vec::new(),
            sent: (0, 0),
        })
    }

    fn hear(&mut self) {
        for event in self.endpoint.events() {
            match event {
                Event::Opened { link, .. } => self.opened.push(link),
                Event::Received { bytes, .. } => self.received += bytes.len(),
                Event::Writable { .. } => {}
                Event::Ended { ended, .. } => self.ended.push(ended),
            }
        }
    }
}

/// What a case counted.
struct Counted {
    opened: (usize, usize),
    received: usize,
    datagrams: u64,
    bytes: u64,
    dialer: Vec<Ended>,
    acceptor: Vec<Ended>,
}

/// Hands every datagram either end owes to the other until neither owes one and `then`, run after
/// each round with both ends, did nothing; each round a millisecond later on the simulated clock.
fn settle(
    now: &mut Instant,
    dialer: &mut End,
    acceptor: &mut End,
    then: &mut dyn FnMut(Instant, &mut End, &mut End) -> bool,
) -> bool {
    for _ in 0..ROUNDS {
        let mut flight: Vec<(SocketAddr, SocketAddr, Vec<u8>)> = Vec::new();
        for end in [&mut *dialer, &mut *acceptor] {
            let from = end.at;
            end.endpoint.drive(*now, &mut |to, bytes| {
                end.sent.0 += 1;
                end.sent.1 += bytes.len() as u64;
                flight.push((from, to, bytes.to_vec()));
            });
            end.hear();
        }
        let quiet = !then(*now, dialer, acceptor) && flight.is_empty();
        for (from, to, bytes) in flight {
            let end = if host::endpoint::mapped(to) == dialer.at {
                &mut *dialer
            } else {
                &mut *acceptor
            };
            end.endpoint
                .datagram(*now, from, None, BytesMut::from(bytes.as_slice()));
        }
        if quiet {
            return true;
        }
        *now += Duration::from_millis(1);
    }
    false
}

/// A dial from an end on `(CONTRACT, SCHEMA)` to one on `far`, of the acceptor's key or, with
/// `stranger`, of a key it does not hold; once a link opens on both ends the dialer writes
/// [`FIRST`], and `refuse` closes the acceptor's link refused for it.
fn case(far: (&str, &str), refuse: Option<Refusal>, stranger: bool) -> Option<Counted> {
    let mut dialer = End::new(1, CONTRACT, SCHEMA, 4001)?;
    let mut acceptor = End::new(2, far.0, far.1, 4002)?;
    let key = if stranger {
        End::new(3, CONTRACT, SCHEMA, 4003)?.endpoint.key()
    } else {
        acceptor.endpoint.key()
    };
    let mut now = Instant::now();
    dialer.endpoint.dial(
        now,
        &Addr {
            key,
            direct: vec![acceptor.at],
            relay: false,
        },
    )?;
    let mut written = false;
    let mut refused = false;
    let settled = settle(
        &mut now,
        &mut dialer,
        &mut acceptor,
        &mut |now, dialer, acceptor| {
            if let (false, Some(&link)) = (written, dialer.opened.first())
                && !acceptor.opened.is_empty()
            {
                written = dialer.endpoint.send(link, FIRST) == FIRST.len();
                return true;
            }
            if let (Some(refusal), false, Some(&link)) = (refuse, refused, acceptor.opened.first())
                && acceptor.received == FIRST.len()
            {
                acceptor.endpoint.refuse(now, link, refusal);
                refused = true;
                return true;
            }
            false
        },
    );
    settled.then(|| Counted {
        opened: (dialer.opened.len(), acceptor.opened.len()),
        received: acceptor.received,
        datagrams: dialer.sent.0 + acceptor.sent.0,
        bytes: dialer.sent.1 + acceptor.sent.1,
        dialer: dialer.ended,
        acceptor: acceptor.ended,
    })
}

/// A case's name, the far end's `(contract, schema)`, the refusal its acceptor closes with,
/// whether the dial names a key the acceptor does not hold, and what its counts must hold.
type Case<'a> = (
    &'a str,
    (&'a str, &'a str),
    Option<Refusal>,
    bool,
    &'a dyn Fn(&Counted) -> bool,
);

fn names(ended: &[Ended]) -> String {
    let names: Vec<&str> = ended.iter().map(|ended| ended.name()).collect();
    if names.is_empty() {
        "none".to_owned()
    } else {
        names.join(",")
    }
}

/// Every case, each line its counts and whether it holds the rule; false when any does not.
pub(crate) fn gated() -> bool {
    let offers = Protocol {
        contract: CONTRACT.to_owned(),
        schema: SCHEMA.to_owned(),
    }
    .offers();
    println!(
        "gate endpoint gated: offers {} B and {} B, {} B in the ClientHello's ALPN extension",
        offers[0].len(),
        offers[1].len(),
        2 + offers.iter().map(|offer| 1 + offer.len()).sum::<usize>(),
    );
    let refused = |refusal| Ended::Refused(refusal);
    let cases: [Case; 6] = [
        (
            "same runtime",
            (CONTRACT, SCHEMA),
            None,
            false,
            &|counted| counted.opened == (1, 1) && counted.received == FIRST.len(),
        ),
        (
            "another contract",
            (OTHER_CONTRACT, SCHEMA),
            None,
            false,
            &|counted| {
                counted.opened == (0, 0)
                    && counted.received == 0
                    && counted.dialer == [refused(Refusal::Contract)]
                    && counted.acceptor.is_empty()
            },
        ),
        (
            "another schema",
            (CONTRACT, OTHER_SCHEMA),
            None,
            false,
            &|counted| {
                counted.opened == (0, 0)
                    && counted.received == 0
                    && counted.dialer == [refused(Refusal::Schema)]
                    && counted.acceptor.is_empty()
            },
        ),
        ("another key", (CONTRACT, SCHEMA), None, true, &|counted| {
            counted.opened == (0, 0)
                && counted.received == 0
                && counted.dialer == [refused(Refusal::Identity)]
                && counted.acceptor.is_empty()
        }),
        (
            "refused identity",
            (CONTRACT, SCHEMA),
            Some(Refusal::Identity),
            false,
            &|counted| {
                counted.opened == (1, 1)
                    && counted.dialer == [refused(Refusal::Identity)]
                    && counted.acceptor == [refused(Refusal::Identity)]
            },
        ),
        (
            "refused limit",
            (CONTRACT, SCHEMA),
            Some(Refusal::Limit),
            false,
            &|counted| {
                counted.opened == (1, 1)
                    && counted.dialer == [refused(Refusal::Limit)]
                    && counted.acceptor == [refused(Refusal::Limit)]
            },
        ),
    ];
    let mut pass = true;
    for (name, far, refuse, stranger, holds) in cases {
        let Some(counted) = case(far, refuse, stranger) else {
            println!("gate endpoint gated {name}: FAIL (the case did not settle)");
            pass = false;
            continue;
        };
        let held = holds(&counted);
        pass &= held;
        println!(
            "gate endpoint gated {name}: {} (opened {}/{}, stream bytes {}, {} datagrams {} B, dialer told {}, acceptor told {})",
            if held { "pass" } else { "FAIL" },
            counted.opened.0,
            counted.opened.1,
            counted.received,
            counted.datagrams,
            counted.bytes,
            names(&counted.dialer),
            names(&counted.acceptor),
        );
    }
    pass
}
