//! The native host's endpoint in the Node and Bun addon: the vendored iroh endpoint, its sockets
//! and the local network's DNS-SD on a thread of the addon's own that waits in one poll, as the
//! native host loop does; what they report reaches JavaScript through a thread-safe function,
//! and JavaScript's orders reach the thread through its waker. JavaScript hands the core what
//! DNS-SD found (`found`, `browsed`), hands the endpoint the keys the core's `browse` effect
//! names, and dials by the key the core's book resolves (docs/spec/sync/peers.yaml, Book and
//! Dialed).
#![expect(
    clippy::needless_pass_by_value,
    reason = "a #[napi] export receives each argument as an owned value converted from JS"
)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use host::endpoint::{Addr, Config, Endpoint as Vendored, Event, Key, Link, Net, Protocol, Url};
use napi::Status;
use napi::bindgen_prelude::Uint8Array;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi_derive::napi;

use crate::addon::Store;

const WAKE: mio::Token = mio::Token(0);
const SOCKETS: mio::Token = mio::Token(1);
#[cfg(any(target_vendor = "apple", target_os = "linux"))]
const DISCOVERY: mio::Token = mio::Token(3);

/// One report of the endpoint's thread, in order: `browsed` and `found` (DNS-SD), `opened`,
/// `received` and `ended` (a link), `relayed` (the relay's handshake completed).
#[napi(object)]
pub struct Heard {
    pub kind: String,
    pub key: Option<Uint8Array>,
    pub addresses: Option<Uint8Array>,
    pub link: Option<u32>,
    pub dialed: Option<bool>,
    pub bytes: Option<Uint8Array>,
    pub ended: Option<String>,
}

impl Heard {
    fn new(kind: &str) -> Self {
        Self {
            kind: kind.to_owned(),
            key: None,
            addresses: None,
            link: None,
            dialed: None,
            bytes: None,
            ended: None,
        }
    }
}

type Reports = ThreadsafeFunction<Heard, (), Heard, Status, false>;

enum Order {
    Dial {
        key: Key,
        direct: Vec<SocketAddr>,
        relay: bool,
    },
    Send {
        link: u32,
        bytes: Vec<u8>,
    },
    Close {
        link: u32,
    },
    Network,
    Browse {
        add: Vec<Key>,
        drop: Vec<Key>,
    },
    Resolved(std::io::Result<Vec<SocketAddr>>),
    Stop,
}

/// The endpoint's thread, until `close`.
#[napi]
pub struct Endpoint {
    key: Key,
    port: u16,
    orders: Sender<Order>,
    waker: Arc<mio::Waker>,
}

#[napi]
impl Endpoint {
    /// Opens the endpoint under the device key `store`'s secret slot holds, speaking the runtime of
    /// wire contract `contract` and schema `schema` (docs/spec/sync/peers.yaml, Gated),
    /// reachable through `relay` when one is named, and starts its thread; `reports` hears what it
    /// reports. A store whose slot has not answered yet (its `keyed` effect) opens none.
    #[napi(factory)]
    pub fn open(
        store: &Store,
        contract: String,
        schema: String,
        relay: Option<String>,
        reports: Reports,
    ) -> napi::Result<Self> {
        let seed = store
            .seed()
            .ok_or_else(|| refused("the store holds no device key yet"))?;
        let relay = match relay {
            Some(url) => Some((
                Url::decode(&url).ok_or_else(|| refused("the relay is not a URL"))?,
                None,
            )),
            None => None,
        };
        let endpoint = Vendored::new(
            seed,
            Config {
                protocol: Protocol { contract, schema },
                relay,
                roots: None,
            },
        )
        .ok_or_else(|| refused("the endpoint's key or TLS did not open"))?;
        let key = endpoint.key();
        let poll = mio::Poll::new().map_err(failed)?;
        let waker = Arc::new(mio::Waker::new(poll.registry(), WAKE).map_err(failed)?);
        let net = Net::open(
            poll.registry(),
            SOCKETS,
            endpoint,
            SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, 0)),
        )
        .map_err(failed)?;
        let port = net.bound().port();
        let (orders, inbox) = mpsc::channel();
        let thread = Thread {
            poll,
            net,
            inbox,
            orders: orders.clone(),
            waker: Arc::clone(&waker),
            reports,
        };
        std::thread::Builder::new()
            .name("convex-embedded-endpoint".to_owned())
            .spawn(move || thread.serve(key, port))
            .map_err(failed)?;
        Ok(Self {
            key,
            port,
            orders,
            waker,
        })
    }

    #[napi(getter)]
    #[must_use]
    pub fn key(&self) -> Uint8Array {
        Uint8Array::from(self.key.0.to_vec())
    }

    /// The UDP port the endpoint is bound at, which its DNS-SD advertisement names.
    #[napi(getter)]
    #[must_use]
    pub const fn port(&self) -> u32 {
        self.port as u32
    }

    /// Dials `key` at the addresses the book holds for it, in the book's encoding, or through
    /// the relay when it holds none and `relay` allows it.
    #[napi]
    pub fn dial(&self, key: Uint8Array, addresses: Uint8Array, relay: bool) -> napi::Result<()> {
        let key = Key(key
            .as_ref()
            .try_into()
            .map_err(|_| refused("a key is 32 bytes"))?);
        let direct = storage::Addresses::decode(&addresses)
            .ok_or_else(|| refused("the addresses end inside one"))?;
        self.order(Order::Dial { key, direct, relay })
    }

    #[napi]
    pub fn send(&self, link: u32, bytes: Uint8Array) -> napi::Result<()> {
        self.order(Order::Send {
            link,
            bytes: bytes.to_vec(),
        })
    }

    #[napi(js_name = "closeLink")]
    pub fn close_link(&self, link: u32) -> napi::Result<()> {
        self.order(Order::Close { link })
    }

    /// The core's `browse` effect: the keys this device now wants to dial and those it no longer
    /// does, each 32 bytes in turn, which the running DNS-SD browse takes as they come.
    #[napi]
    pub fn browse(&self, add: Uint8Array, drop: Uint8Array) -> napi::Result<()> {
        self.order(Order::Browse {
            add: keys(&add)?,
            drop: keys(&drop)?,
        })
    }

    /// The host's network changed: the endpoint learns its addresses again and the browse starts
    /// over.
    #[napi]
    pub fn network(&self) -> napi::Result<()> {
        self.order(Order::Network)
    }

    /// Ends the thread, every link with it.
    #[napi]
    pub fn close(&self) -> napi::Result<()> {
        self.order(Order::Stop)
    }

    fn order(&self, order: Order) -> napi::Result<()> {
        self.orders
            .send(order)
            .map_err(|_| refused("the endpoint is closed"))?;
        self.waker.wake().map_err(failed)
    }
}

struct Thread {
    poll: mio::Poll,
    net: Net,
    inbox: Receiver<Order>,
    orders: Sender<Order>,
    waker: Arc<mio::Waker>,
    reports: Reports,
}

impl Thread {
    fn serve(mut self, key: Key, port: u16) {
        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
        let mut discovery =
            host::endpoint::Discovery::open(self.poll.registry(), DISCOVERY, key, port).ok();
        #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
        let _ = (key, port);
        let mut events = mio::Events::with_capacity(4);
        loop {
            let timeout = self
                .net
                .deadline()
                .map(|due| due.saturating_duration_since(Instant::now()));
            if self.poll.poll(&mut events, timeout).is_err() {
                return;
            }
            let mut network = false;
            for event in &events {
                let token = event.token();
                #[cfg(any(target_vendor = "apple", target_os = "linux"))]
                if let Some(discovery) = &mut discovery
                    && discovery.ready(token)
                {
                    continue;
                }
                self.net.ready(token);
            }
            let now = Instant::now();
            while let Ok(order) = self.inbox.try_recv() {
                match order {
                    Order::Dial { key, direct, relay } => {
                        let addr = Addr { key, direct, relay };
                        if self.net.dial(self.poll.registry(), now, &addr).is_none() {
                            let mut heard = Heard::new("ended");
                            heard.key = Some(Uint8Array::from(key.0.to_vec()));
                            heard.ended = Some("undialable".to_owned());
                            self.report(heard);
                        }
                    }
                    Order::Send { link, bytes } => {
                        self.net.endpoint().send(Link(link), &bytes);
                    }
                    Order::Close { link } => self.net.endpoint().close(now, Link(link)),
                    Order::Network => network = true,
                    Order::Browse { add, drop } => {
                        #[cfg(any(target_vendor = "apple", target_os = "linux"))]
                        if let Some(discovery) = &mut discovery {
                            discovery.browse(self.poll.registry(), &add, &drop);
                        }
                        #[cfg(not(any(target_vendor = "apple", target_os = "linux")))]
                        let _ = (add, drop);
                    }
                    Order::Resolved(addrs) => {
                        self.net.resolved(self.poll.registry(), now, addrs);
                    }
                    Order::Stop => return,
                }
            }
            if network {
                self.net.network_changed(self.poll.registry(), now);
                #[cfg(any(target_vendor = "apple", target_os = "linux"))]
                if let Some(discovery) = &mut discovery {
                    discovery.network_changed(self.poll.registry());
                }
            }
            if let Some(resolve) = self.net.resolving() {
                let orders = self.orders.clone();
                let waker = Arc::clone(&self.waker);
                std::thread::spawn(move || {
                    if orders.send(Order::Resolved(resolve.run())).is_ok() {
                        #[expect(
                            clippy::unused_result_ok,
                            reason = "a wake fails only once the poll is gone, with its thread"
                        )]
                        waker.wake().ok();
                    }
                });
            }
            if self.net.turn(self.poll.registry(), now) {
                self.report(Heard::new("relayed"));
            }
            #[cfg(any(target_vendor = "apple", target_os = "linux"))]
            if let Some(discovery) = &mut discovery {
                discovery.turn(self.poll.registry());
                let seen: Vec<_> = discovery.seen().collect();
                for seen in seen {
                    self.seen(now, seen);
                }
            }
            self.events();
        }
    }

    #[cfg(any(target_vendor = "apple", target_os = "linux"))]
    fn seen(&mut self, now: Instant, seen: host::endpoint::Seen) {
        match seen {
            host::endpoint::Seen::Browsed => self.report(Heard::new("browsed")),
            host::endpoint::Seen::Found { key, addresses } => {
                self.net.endpoint().learned(now, &key, &addresses);
                let mut heard = Heard::new("found");
                heard.key = Some(Uint8Array::from(key.0.to_vec()));
                heard.addresses = Some(Uint8Array::from(storage::Addresses::encode(&addresses)));
                self.report(heard);
            }
        }
    }

    fn events(&mut self) {
        let events: Vec<Event> = self.net.endpoint().events().collect();
        for event in events {
            let heard = match event {
                Event::Opened { link, peer, dialed } => {
                    let mut heard = Heard::new("opened");
                    heard.link = Some(link.0);
                    heard.key = Some(Uint8Array::from(peer.0.to_vec()));
                    heard.dialed = Some(dialed);
                    heard
                }
                Event::Received { link, bytes } => {
                    let mut heard = Heard::new("received");
                    heard.link = Some(link.0);
                    heard.bytes = Some(Uint8Array::from(bytes.to_vec()));
                    heard
                }
                Event::Writable { .. } => continue,
                Event::Ended { link, ended } => {
                    let mut heard = Heard::new("ended");
                    heard.link = Some(link.0);
                    heard.ended = Some(ended.name().to_owned());
                    heard
                }
            };
            self.report(heard);
        }
    }

    fn report(&self, heard: Heard) {
        self.reports
            .call(heard, ThreadsafeFunctionCallMode::NonBlocking);
    }
}

/// The keys `bytes` holds, 32 bytes each in turn.
fn keys(bytes: &Uint8Array) -> napi::Result<Vec<Key>> {
    let (keys, rest) = bytes.as_ref().as_chunks::<32>();
    if !rest.is_empty() {
        return Err(refused("a key is 32 bytes"));
    }
    Ok(keys.iter().copied().map(Key).collect())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(message: &str) -> napi::Error {
    napi::Error::new(Status::InvalidArg, message.to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(error: std::io::Error) -> napi::Error {
    napi::Error::new(Status::GenericFailure, error.to_string())
}
