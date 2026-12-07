//! The core's endpoint on the native loop (docs/spec/sync/peers.yaml, Members, Book, Dialed): the
//! loop performs the session's `listen`, `unlisten`, `dial`, `transmit`, `channel`, `unlink` and `browse`
//! itself on the [`Station`] its poll serves, and hands the core back what the station reports as
//! inputs; no platform sees them, but where the station runs no DNS-SD (Android) the platform
//! performs that part, handed what it must advertise and browse. A relay host is resolved on a
//! thread of its own, since resolving blocks, and its answer reaches the loop as an event.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use binding::{CoreEffect, CoreInput};
use mio::{Registry, Token};

use crate::endpoint::{Config, Endpoint, Heard, Key, Protocol, Refusal, Station, Url};
use crate::runner::Event;

/// The first of the three tokens the station's sockets take, after the inbox's waker.
const STATION: Token = Token(1);

pub(crate) struct Peer {
    station: Option<Station>,
    events: Sender<Event>,
    waker: Arc<mio::Waker>,
}

impl Peer {
    pub(crate) const fn new(events: Sender<Event>, waker: Arc<mio::Waker>) -> Self {
        Self {
            station: None,
            events,
            waker,
        }
    }

    /// The poll's timeout: the core's `delay`, or sooner when the station is due first.
    pub(crate) fn delay(&self, delay: Option<Duration>) -> Option<Duration> {
        let due = self
            .station
            .as_ref()
            .and_then(Station::deadline)
            .map(|due| due.saturating_duration_since(Instant::now()));
        match (delay, due) {
            (Some(delay), Some(due)) => Some(delay.min(due)),
            (delay, due) => delay.or(due),
        }
    }

    /// Marks each of the station's sockets the poll reported ready; answers whether there was
    /// one.
    pub(crate) fn ready(&mut self, polled: &mio::Events) -> bool {
        let Some(station) = &mut self.station else {
            return false;
        };
        let mut ready = false;
        for event in polled {
            ready |= station.ready(event.token());
        }
        ready
    }

    pub(crate) fn resolved(
        &mut self,
        registry: &Registry,
        addresses: std::io::Result<Vec<SocketAddr>>,
    ) {
        if let Some(station) = &mut self.station {
            station.resolved(registry, Instant::now(), addresses);
        }
    }

    /// Performs one of the session's effects; `seed` is the device key the store's slot holds,
    /// which `listen` opens the station under. Where the station runs no DNS-SD of its own, what
    /// DNS-SD must do goes to `platform` for the platform to perform: `advertise` once the
    /// station opens, then each `browse` and the `unlisten` that closes it.
    pub(crate) fn perform(
        &mut self,
        registry: &Registry,
        effect: CoreEffect,
        seed: Option<&[u8; 32]>,
        inputs: &mut Vec<CoreInput<'static>>,
        platform: &mut Vec<CoreEffect>,
    ) {
        let now = Instant::now();
        match effect {
            CoreEffect::Listen {
                contract,
                schema,
                relay,
            } => {
                if self.station.is_some() {
                    return;
                }
                let url = relay.as_deref().and_then(Url::decode);
                let relay = url.is_some().then_some(relay).flatten();
                let config = Config {
                    protocol: Protocol { contract, schema },
                    relay: url.map(|url| (url, None)),
                    roots: None,
                };
                self.station = seed
                    .and_then(|seed| Endpoint::new(seed, config))
                    .and_then(|endpoint| Station::open(registry, STATION, endpoint).ok());
                if let Some(station) = &self.station {
                    if !station.discovers() {
                        platform.push(CoreEffect::Advertise {
                            key: station.key().0.to_vec(),
                            port: u32::from(station.port()),
                        });
                    }
                    inputs.push(CoreInput::Endpoint { open: true, relay });
                }
            }
            CoreEffect::Unlisten => {
                if let Some(station) = self.station.take() {
                    if !station.discovers() {
                        platform.push(CoreEffect::Unlisten);
                    }
                    inputs.push(CoreInput::Endpoint {
                        open: false,
                        relay: None,
                    });
                }
            }
            CoreEffect::Dial {
                key,
                addresses,
                relay,
            } => {
                let direct = storage::Addresses::decode(&addresses);
                match (
                    &mut self.station,
                    <[u8; 32]>::try_from(key.as_slice()),
                    direct,
                ) {
                    (Some(station), Ok(peer), Some(direct)) => {
                        station.dial(registry, now, Key(peer), direct, relay);
                    }
                    _ => inputs.push(CoreInput::Dialed { key, link: None }),
                }
            }
            CoreEffect::Transmit {
                link,
                channel,
                bytes,
            } => {
                if let Some(station) = &mut self.station {
                    station.send(link, channel, bytes);
                }
            }
            CoreEffect::Channel { link } => match &mut self.station {
                Some(station) => station.stream(link),
                None => inputs.push(CoreInput::Channeled {
                    link,
                    channel: None,
                    opened: true,
                }),
            },
            CoreEffect::Unlink { link, refusal } => {
                if let Some(station) = &mut self.station {
                    match refusal.as_deref().and_then(Refusal::decode) {
                        Some(refusal) => station.refuse(now, link, refusal),
                        None => station.close(now, link),
                    }
                }
            }
            CoreEffect::Browse { add, drop } => {
                if let Some(station) = &mut self.station {
                    station.browse(registry, &keys(&add), &keys(&drop));
                    if !station.discovers() {
                        platform.push(CoreEffect::Browse { add, drop });
                    }
                }
            }
            _ => {}
        }
    }

    /// Drives the station after the poll and after a turn's effects, handing the core what it
    /// reported, and starts the resolve of a relay host it asks for.
    pub(crate) fn turn(&mut self, registry: &Registry, inputs: &mut Vec<CoreInput<'static>>) {
        let Some(station) = &mut self.station else {
            return;
        };
        if let Some(resolve) = station.resolving() {
            let events = self.events.clone();
            let waker = Arc::clone(&self.waker);
            #[expect(
                clippy::unused_result_ok,
                reason = "a resolve whose thread cannot start leaves the relay down, as a failed one does"
            )]
            std::thread::Builder::new()
                .name("convex-embedded-resolve".to_owned())
                .spawn(move || {
                    if events.send(Event::Resolved(resolve.run())).is_ok() {
                        #[expect(
                            clippy::unused_result_ok,
                            reason = "a wake fails only once the poll is gone, with its thread"
                        )]
                        waker.wake().ok();
                    }
                })
                .ok();
        }
        for heard in station.turn(registry, Instant::now()) {
            inputs.push(input(heard));
        }
    }
}

/// The core's input for one of the station's reports.
fn input(heard: Heard) -> CoreInput<'static> {
    match heard {
        Heard::Browsed => CoreInput::Browsed,
        Heard::Found { key, addresses } => CoreInput::Found {
            key: key.0.to_vec(),
            addresses: storage::Addresses::encode(&addresses),
        },
        Heard::Dialed { key, link } => CoreInput::Dialed {
            key: key.0.to_vec(),
            link,
        },
        Heard::Opened { link, key, dialed } => CoreInput::Linked {
            link,
            key: key.0.to_vec(),
            dialed,
        },
        Heard::Received {
            link,
            stream,
            bytes,
        } => CoreInput::Received {
            link,
            channel: stream,
            bytes: bytes.to_vec(),
        },
        Heard::Writable { link, stream } => CoreInput::Writable {
            link,
            channel: stream,
        },
        Heard::Streamed {
            link,
            stream,
            opened,
        } => CoreInput::Channeled {
            link,
            channel: stream,
            opened,
        },
        Heard::Ended { link, ended } => CoreInput::Unlinked {
            link,
            ended: ended.to_owned(),
        },
        Heard::Relayed => CoreInput::Relay { down: None },
    }
}

/// The keys `bytes` holds, 32 bytes each in turn; a trailing part of one is not a key.
fn keys(bytes: &[u8]) -> Vec<Key> {
    bytes.as_chunks::<32>().0.iter().copied().map(Key).collect()
}
