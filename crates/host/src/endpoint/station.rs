//! docs/spec/runtime/host.yaml, Station

use std::io;
use std::net::SocketAddr;
use std::time::Instant;

use mio::{Registry, Token};

use super::{Addr, Endpoint, Event, Key, Link, Net, Refusal, Resolve, Resolved, Unsent};

/// docs/spec/runtime/host.yaml, Station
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
    /// docs/spec/runtime/host.yaml, Station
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
    /// docs/spec/runtime/host.yaml, Station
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

    /// docs/spec/runtime/host.yaml, Peered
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

    /// docs/spec/runtime/host.yaml, Station
    pub fn ready(&mut self, token: Token) -> bool {
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        if let Some(discovery) = &mut self.discovery
            && discovery.ready(token)
        {
            return true;
        }
        self.net.ready(token)
    }

    /// docs/spec/runtime/host.yaml, Station
    pub fn undriven(&mut self) -> usize {
        self.net.endpoint().undriven()
    }

    #[must_use]
    pub fn deadline(&self) -> Option<Instant> {
        self.net.deadline()
    }

    /// docs/spec/runtime/host.yaml, Station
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

    /// docs/spec/runtime/host.yaml, Station
    pub fn send(&mut self, link: u32, stream: u32, bytes: Vec<u8>) {
        if self
            .unsent
            .send(self.net.endpoint(), Link(link), stream, bytes)
        {
            self.heard.push(Heard::Writable { link, stream });
        }
    }

    /// docs/spec/runtime/host.yaml, Station
    pub fn stream(&mut self, link: u32) {
        let stream = self.net.endpoint().open(Link(link));
        self.heard.push(Heard::Streamed {
            link,
            stream,
            opened: true,
        });
    }

    /// docs/spec/sync/peers.yaml, Connection
    pub fn stop(&mut self, registry: &Registry, now: Instant) {
        self.net.endpoint().close_all(now);
        self.turn(registry, now).for_each(drop);
    }

    pub fn close(&mut self, now: Instant, link: u32) {
        self.net.endpoint().close(now, Link(link));
    }

    pub fn refuse(&mut self, now: Instant, link: u32, refusal: Refusal) {
        self.net.endpoint().refuse(now, Link(link), refusal);
    }

    /// docs/spec/runtime/host.yaml, Station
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

    /// docs/spec/runtime/host.yaml, Station
    pub const fn resolving(&mut self) -> Option<Resolve> {
        self.net.resolving()
    }

    pub fn resolved(&mut self, registry: &Registry, now: Instant, resolved: Resolved) {
        self.net.resolved(registry, now, resolved);
    }

    /// docs/spec/runtime/host.yaml, Station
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
