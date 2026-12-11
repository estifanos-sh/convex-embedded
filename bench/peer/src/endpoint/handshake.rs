//! Two vendored endpoints passing datagrams in memory, one flight at a time: the dialer's, then
//! the acceptor's, each delivered whole before the other side is driven. The handshake's cost is
//! counted, never timed: flights until each end opens or ends, datagrams and bytes each way, and
//! the timer wakes the exchange needed, which a refusal must not (docs/spec/sync/peers.yaml,
//! Gated; principles.Events).

use std::fmt;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::{Duration, Instant};

use bytes::BytesMut;
use host::endpoint::{Addr, Config, Endpoint, Event, Protocol};

/// The most flights an exchange takes before the count reports it unfinished.
const FLIGHTS: u32 = 64;

/// How far each flight moves the clock: a 2 ms round trip, so every timer the handshake arms
/// stays far off and a wake is the exchange waiting on one.
const HALF: Duration = Duration::from_millis(1);

#[derive(Default)]
pub(crate) struct Side {
    pub(crate) datagrams: u64,
    pub(crate) bytes: u64,
    /// The flight this end's link opened or ended on, counting from the dialer's first.
    pub(crate) opened: Option<u32>,
    pub(crate) ended: Option<(u32, &'static str)>,
}

pub(crate) struct Count {
    pub(crate) dialer: Side,
    pub(crate) acceptor: Side,
    /// The dialer's first flight: its `ClientHello`.
    pub(crate) hello: (u64, u64),
    pub(crate) flights: u32,
    pub(crate) wakes: u32,
}

impl fmt::Display for Count {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let at = |side: &Side| match (side.opened, side.ended) {
            (Some(flight), _) => format!("opened at flight {flight}"),
            (None, Some((flight, ended))) => format!("ended {ended} at flight {flight}"),
            (None, None) => "no link".to_owned(),
        };
        write!(
            formatter,
            "ClientHello {} datagram(s) {} B; dialer {}, {} datagram(s) {} B out; acceptor {}, {} datagram(s) {} B out; {} flight(s), {} timer wake(s)",
            self.hello.0,
            self.hello.1,
            at(&self.dialer),
            self.dialer.datagrams,
            self.dialer.bytes,
            at(&self.acceptor),
            self.acceptor.datagrams,
            self.acceptor.bytes,
            self.flights,
            self.wakes,
        )
    }
}

fn endpoint(contract: &str) -> Result<Endpoint, String> {
    Endpoint::new(
        &iroh::SecretKey::generate().to_bytes(),
        Config {
            protocol: Protocol {
                contract: contract.to_owned(),
                schema: "0".to_owned(),
            },
            relay: None,
            roots: None,
        },
    )
    .ok_or_else(|| "the endpoint did not open".to_owned())
}

/// The dialer, on `dialer`'s contract, dials the acceptor, on `acceptor`'s, at its address alone;
/// counts until both ends opened, the dialer's link ended, or nothing is left to send or wake for.
pub(crate) fn count(dialer: &str, acceptor: &str) -> Result<Count, String> {
    let at = [
        SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 1),
        SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 2),
    ];
    let mut ends = [endpoint(dialer)?, endpoint(acceptor)?];
    let mut clock = Instant::now();
    let key = ends[1].key();
    ends[0]
        .dial(
            clock,
            &Addr {
                key,
                direct: vec![at[1]],
                relay: false,
            },
        )
        .ok_or("the dial began no link")?;
    let mut count = Count {
        dialer: Side::default(),
        acceptor: Side::default(),
        hello: (0, 0),
        flights: 0,
        wakes: 0,
    };
    while count.flights < FLIGHTS {
        let mut moved = false;
        for from in 0..2 {
            let mut flight: Vec<Vec<u8>> = Vec::new();
            ends[from].drive(clock, &mut |_, bytes| flight.push(bytes.to_vec()));
            if !flight.is_empty() {
                moved = true;
                count.flights += 1;
                let side = if from == 0 {
                    &mut count.dialer
                } else {
                    &mut count.acceptor
                };
                side.datagrams += flight.len() as u64;
                side.bytes += flight.iter().map(|bytes| bytes.len() as u64).sum::<u64>();
                if count.flights == 1 {
                    count.hello = (side.datagrams, side.bytes);
                }
                clock += HALF;
                for bytes in flight {
                    ends[1 - from].datagram(clock, at[from], None, BytesMut::from(&bytes[..]));
                }
            }
            for (end, side) in ends
                .iter_mut()
                .zip([&mut count.dialer, &mut count.acceptor])
            {
                for event in end.events() {
                    match event {
                        Event::Opened { .. } => side.opened = side.opened.or(Some(count.flights)),
                        Event::Ended { ended, .. } if side.ended.is_none() => {
                            side.ended = Some((count.flights, ended.name()));
                        }
                        _ => {}
                    }
                }
            }
        }
        let done = (count.dialer.opened.is_some() && count.acceptor.opened.is_some())
            || count.dialer.ended.is_some();
        if done {
            return Ok(count);
        }
        if !moved {
            let Some(wake) = ends.iter().filter_map(Endpoint::deadline).min() else {
                return Ok(count);
            };
            count.wakes += 1;
            clock = clock.max(wake);
        }
    }
    Err(format!("unfinished after {FLIGHTS} flights: {count}"))
}

/// Two ends on one contract link; the counts are the handshake's.
pub(crate) fn linked() -> Result<String, String> {
    let count = count(CONTRACT, CONTRACT)?;
    if count.dialer.opened.is_none() || count.acceptor.opened.is_none() {
        return Err(format!("no link opened: {count}"));
    }
    Ok(count.to_string())
}

/// Ends on two contracts: the dialer's link ends `contract` on the acceptor's answer, with no
/// timer wake, and the acceptor opens nothing.
pub(crate) fn refused() -> Result<String, String> {
    let count = count(CONTRACT, OTHER)?;
    let line = count.to_string();
    match (count.dialer.ended, count.acceptor.opened, count.wakes) {
        (Some((_, "contract")), None, 0) if count.acceptor.datagrams > 0 => Ok(line),
        _ => Err(line),
    }
}

/// Wire contract ids as long as the generated ones, so the offers weigh what a device's do.
const CONTRACT: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
const OTHER: &str = "sha256:1111111111111111111111111111111111111111111111111111111111111111";
