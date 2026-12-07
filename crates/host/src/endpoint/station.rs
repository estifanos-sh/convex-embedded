//! The device's endpoint as a host's poll serves it: the vendored endpoint over the poll's sockets
//! ([`Net`]) and, where the platform has one in this crate, the local network's DNS-SD, with what
//! they report in order as [`Heard`]. The Node addon's endpoint thread and the native host loop
//! each hold one (docs/spec/sync/peers.yaml, Book, Dialed, Link).

use std::io;
use std::net::SocketAddr;
use std::time::Instant;

use mio::{Registry, Token};

use super::{Addr, Endpoint, Event, Key, Link, Net, Refusal, Resolve, Unsent};

/// One report of the endpoint, in order: `Browsed` and `Found` (DNS-SD), `Dialed` (a dial of `key`
/// began `link`, or none), `Opened`, `Received`, `Writable`, `Streamed` and `Ended` (a link and
/// its streams, 0 the principal one), `Relayed` (the relay's handshake completed).
pub enum Heard {
    Browsed,
    Found {
        key: Key,
        addresses: Vec<SocketAddr>,
    },
    Dialed {
        key: Key,
        link: Option<u32>,
    },
    Opened {
        link: u32,
        key: Key,
        dialed: bool,
    },
    Received {
        link: u32,
        stream: u32,
        bytes: bytes::Bytes,
    },
    Writable {
        link: u32,
        stream: u32,
    },
    /// A room's stream on `link`: one `open` asked (`opened`), none where the link took no more,
    /// or one the peer opened.
    Streamed {
        link: u32,
        stream: Option<u32>,
        opened: bool,
    },
    Ended {
        link: u32,
        ended: &'static str,
    },
    Relayed,
}

pub struct Station {
    key: Key,
    net: Net,
    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    discovery: Option<super::Discovery>,
    unsent: Unsent,
    heard: Vec<Heard>,
}

impl Station {
    /// Serves `endpoint`, its sockets registered with `registry` under `base` and the two tokens
    /// after it, on the thread whose poll that is: DNS-SD's connection stays on the thread that
    /// opened it. Where DNS-SD does not open, the endpoint is reached by its relay alone.
    pub fn open(registry: &Registry, base: Token, endpoint: Endpoint) -> io::Result<Self> {
        let key = endpoint.key();
        let net = Net::open(
            registry,
            base,
            endpoint,
            SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, 0)),
        )?;
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        let discovery =
            super::Discovery::open(registry, Token(base.0 + 2), key, net.bound().port()).ok();
        Ok(Self {
            key,
            net,
            #[cfg(any(target_vendor = "apple", target_os = "linux"))]
            discovery,
            unsent: Unsent::default(),
            heard: Vec::new(),
        })
    }

    #[must_use]
    pub const fn key(&self) -> Key {
        self.key
    }

    #[must_use]
    pub const fn port(&self) -> u16 {
        self.net.bound().port()
    }

    /// Whether the station runs the local network's DNS-SD itself; where it does not (Android),
    /// the platform does (docs/spec/sync/peers.yaml, Advertised).
    #[must_use]
    pub const fn discovers(&self) -> bool {
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        {
            self.discovery.is_some()
        }
        #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
        {
            let _ = self;
            false
        }
    }

    /// Whether `token` is one of the station's sockets; marks it ready.
    pub fn ready(&mut self, token: Token) -> bool {
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        if let Some(discovery) = &mut self.discovery
            && discovery.ready(token)
        {
            return true;
        }
        self.net.ready(token)
    }

    /// The connections an input touched that the station has not driven since ([`Endpoint::undriven`]).
    pub fn undriven(&mut self) -> usize {
        self.net.endpoint().undriven()
    }

    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.net.deadline()
    }

    /// Dials `key` at `direct`, and through the relay when `relay`.
    pub fn dial(
        &mut self,
        registry: &Registry,
        now: Instant,
        key: Key,
        direct: Vec<SocketAddr>,
        relay: bool,
    ) {
        let addr = Addr { key, direct, relay };
        let link = self.net.dial(registry, now, &addr).map(|link| link.0);
        self.heard.push(Heard::Dialed { key, link });
    }

    /// Writes `bytes` to `link`'s stream `stream`, reporting `Writable` once it took all of them.
    pub fn send(&mut self, link: u32, stream: u32, bytes: Vec<u8>) {
        if self
            .unsent
            .send(self.net.endpoint(), Link(link), stream, bytes)
        {
            self.heard.push(Heard::Writable { link, stream });
        }
    }

    /// Opens a room's stream on `link`, reported `Streamed`.
    pub fn stream(&mut self, link: u32) {
        let stream = self.net.endpoint().open(Link(link));
        self.heard.push(Heard::Streamed {
            link,
            stream,
            opened: true,
        });
    }

    pub fn close(&mut self, now: Instant, link: u32) {
        self.net.endpoint().close(now, Link(link));
    }

    pub fn refuse(&mut self, now: Instant, link: u32, refusal: Refusal) {
        self.net.endpoint().refuse(now, Link(link), refusal);
    }

    /// The keys of `add` are wanted and those of `drop` no more.
    pub fn browse(&mut self, registry: &Registry, add: &[Key], drop: &[Key]) {
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        if let Some(discovery) = &mut self.discovery {
            discovery.browse(registry, add, drop);
        }
        #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
        let _ = (registry, add, drop);
    }

    pub fn network_changed(&mut self, registry: &Registry, now: Instant) {
        self.net.network_changed(registry, now);
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        if let Some(discovery) = &mut self.discovery {
            discovery.network_changed(registry);
        }
    }

    /// The relay host whose addresses the poll's owner resolves off the poll, once.
    pub const fn resolving(&mut self) -> Option<Resolve> {
        self.net.resolving()
    }

    pub fn resolved(
        &mut self,
        registry: &Registry,
        now: Instant,
        addresses: io::Result<Vec<SocketAddr>>,
    ) {
        self.net.resolved(registry, now, addresses);
    }

    /// One turn after the poll: reads and writes every ready socket, drives the endpoint and
    /// DNS-SD, and answers what they reported since the last turn, in order. Bytes a stream took on
    /// its `Writable` leave in the turn that heard it: the endpoint is driven again until no
    /// event wrote any, so no wait for a timer carries them.
    pub fn turn(&mut self, registry: &Registry, now: Instant) -> std::vec::Drain<'_, Heard> {
        if self.net.turn(registry, now) {
            self.heard.push(Heard::Relayed);
        }
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        if let Some(discovery) = &mut self.discovery {
            discovery.turn(registry);
            for seen in discovery.seen() {
                match seen {
                    super::Seen::Browsed => self.heard.push(Heard::Browsed),
                    super::Seen::Found { key, addresses } => {
                        self.net.endpoint().learned(now, &key, &addresses);
                        self.heard.push(Heard::Found { key, addresses });
                    }
                }
            }
        }
        loop {
            let events: Vec<Event> = self.net.endpoint().events().collect();
            let mut wrote = false;
            for event in events {
                match event {
                    Event::Opened { link, peer, dialed } => {
                        self.unsent.opened(link);
                        self.heard.push(Heard::Opened {
                            link: link.0,
                            key: peer,
                            dialed,
                        });
                    }
                    Event::Received {
                        link,
                        stream,
                        bytes,
                    } => self.heard.push(Heard::Received {
                        link: link.0,
                        stream,
                        bytes,
                    }),
                    Event::Writable { link, stream } => {
                        wrote = true;
                        if self.unsent.writable(self.net.endpoint(), link, stream) {
                            self.heard.push(Heard::Writable {
                                link: link.0,
                                stream,
                            });
                        }
                    }
                    Event::Streamed { link, stream } => self.heard.push(Heard::Streamed {
                        link: link.0,
                        stream: Some(stream),
                        opened: false,
                    }),
                    Event::Ended { link, ended } => {
                        self.unsent.ended(link);
                        self.heard.push(Heard::Ended {
                            link: link.0,
                            ended: ended.name(),
                        });
                    }
                }
            }
            if !wrote {
                break;
            }
            if self.net.turn(registry, now) {
                self.heard.push(Heard::Relayed);
            }
        }
        self.heard.drain(..)
    }
}
