//! docs/spec/runtime/host.yaml, Peered

use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use binding::{CoreEffect, CoreInput, HostFailure, HostFailureKind};
use mio::{Registry, Token};

use crate::endpoint::{Config, Endpoint, Heard, Key, Protocol, Refusal, Station, Url};
use crate::runner::Event;

/// docs/spec/runtime/host.yaml, Station
const STATION: Token = Token(1);

pub(crate) struct Peer {
    station: Option<Station>,
    events: Sender<Event>,
    waker: Arc<mio::Waker>,
    #[cfg(feature = "counters")]
    peered: Peered,
}

/// docs/spec/runtime/host.yaml, Peered
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Default, Debug)]
pub struct Peered {
    pub sent: u64,
    pub sent_bytes: u64,
    pub received: u64,
    pub received_bytes: u64,
    pub dials: u64,
    pub opened: u64,
    pub ended: u64,
    pub found: u64,
}

impl Peer {
    pub(crate) const fn new(events: Sender<Event>, waker: Arc<mio::Waker>) -> Self {
        Self {
            station: None,
            events,
            waker,
            #[cfg(feature = "counters")]
            peered: Peered {
                sent: 0,
                sent_bytes: 0,
                received: 0,
                received_bytes: 0,
                dials: 0,
                opened: 0,
                ended: 0,
                found: 0,
            },
        }
    }

    /// docs/spec/runtime/host.yaml, Peered
    #[cfg(feature = "counters")]
    pub(crate) const fn peered(&self) -> Peered {
        self.peered
    }

    /// docs/spec/runtime/host.yaml, Station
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

    /// docs/spec/runtime/host.yaml, Station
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

    pub(crate) fn resolved(&mut self, registry: &Registry, resolved: crate::endpoint::Resolved) {
        if let Some(station) = &mut self.station {
            station.resolved(registry, Instant::now(), resolved);
        }
    }

    /// docs/spec/runtime/host.yaml, Peered
    fn listen(
        &mut self,
        registry: &Registry,
        seed: Option<&[u8; 32]>,
        protocol: Protocol,
        relay: Option<String>,
        platform: &mut Vec<CoreEffect>,
    ) -> CoreInput<'static> {
        let url = relay.as_deref().and_then(Url::decode);
        let relay = url.is_some().then_some(relay).flatten();
        let config = Config {
            protocol,
            relay: url.map(|url| (url, None)),
            roots: None,
        };
        let Some(endpoint) = seed.and_then(|seed| Endpoint::new(seed, config)) else {
            return unopened(
                HostFailureKind::Refused,
                "the store's slot holds no device key an endpoint opens under",
            );
        };
        match Station::open(registry, STATION, endpoint) {
            Ok(station) => {
                if !station.discovers() {
                    platform.push(CoreEffect::Advertise {
                        key: station.key().0.to_vec(),
                        port: u32::from(station.port()),
                    });
                }
                self.station = Some(station);
                CoreInput::Endpoint {
                    open: true,
                    relay,
                    failure: None,
                }
            }
            Err(error) => unopened(HostFailureKind::Network, &error.to_string()),
        }
    }

    /// docs/spec/runtime/host.yaml, Peered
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
                let protocol = Protocol { contract, schema };
                inputs.push(self.listen(registry, seed, protocol, relay, platform));
            }
            CoreEffect::Unlisten => {
                if let Some(station) = self.stop(registry) {
                    if !station.discovers() {
                        platform.push(CoreEffect::Unlisten);
                    }
                    inputs.push(CoreInput::Endpoint {
                        open: false,
                        relay: None,
                        failure: None,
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
                        #[cfg(feature = "counters")]
                        {
                            self.peered.dials += 1;
                        }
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
                    #[cfg(feature = "counters")]
                    {
                        self.peered.sent += 1;
                        self.peered.sent_bytes += bytes.len() as u64;
                    }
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

    /// docs/spec/sync/peers.yaml, Connection
    pub(crate) fn stop(&mut self, registry: &Registry) -> Option<Station> {
        let mut station = self.station.take()?;
        station.stop(registry, Instant::now());
        Some(station)
    }

    /// docs/spec/runtime/host.yaml, Station, Apart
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
                .name("embedded-lookup".to_owned())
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
            #[cfg(feature = "counters")]
            match &heard {
                Heard::Found { .. } => self.peered.found += 1,
                Heard::Opened { .. } => self.peered.opened += 1,
                Heard::Ended { .. } => self.peered.ended += 1,
                Heard::Received { bytes, .. } => {
                    self.peered.received += 1;
                    self.peered.received_bytes += bytes.len() as u64;
                }
                _ => {}
            }
            inputs.push(input(heard));
        }
    }
}

/// docs/spec/runtime/host.yaml, Peered
#[cold]
#[optimize(size)]
#[inline(never)]
fn unopened(kind: HostFailureKind, message: &str) -> CoreInput<'static> {
    CoreInput::Endpoint {
        open: false,
        relay: None,
        failure: Some(HostFailure {
            kind,
            message: message.to_owned(),
        }),
    }
}

/// docs/spec/runtime/host.yaml, Peered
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

/// docs/spec/runtime/host.yaml, Peered
fn keys(bytes: &[u8]) -> Vec<Key> {
    bytes.as_chunks::<32>().0.iter().copied().map(Key).collect()
}
