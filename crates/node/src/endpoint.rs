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

use host::endpoint::{Config, Endpoint as Vendored, Key, Protocol, Refusal, Station, Url};
use napi::Status;
use napi::bindgen_prelude::Uint8Array;
use napi::threadsafe_function::{ThreadsafeFunction, ThreadsafeFunctionCallMode};
use napi_derive::napi;

use crate::addon::Store;

const WAKE: mio::Token = mio::Token(0);
const SOCKETS: mio::Token = mio::Token(1);

/// One report of the endpoint's thread, in order: `browsed` and `found` (DNS-SD), `dialed` (a
/// dial of `key` began `link`, or none), `opened`, `received`, `writable`, `channeled` and `ended`
/// (a link and its streams, its `channel` 0 the principal one), `relayed` (the relay's handshake
/// completed).
#[napi(object)]
pub struct Heard {
    pub kind: String,
    pub key: Option<Uint8Array>,
    pub addresses: Option<Uint8Array>,
    pub link: Option<u32>,
    pub channel: Option<u32>,
    pub dialed: Option<bool>,
    pub opened: Option<bool>,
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
            channel: None,
            dialed: None,
            opened: None,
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
        stream: u32,
        bytes: Vec<u8>,
    },
    Stream {
        link: u32,
    },
    Close {
        link: u32,
    },
    Refuse {
        link: u32,
        refusal: Refusal,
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
        let (orders, inbox) = mpsc::channel();
        let (bound, port) = mpsc::sync_channel(1);
        let thread_orders = orders.clone();
        let thread_waker = Arc::clone(&waker);
        std::thread::Builder::new()
            .name("convex-embedded-endpoint".to_owned())
            .spawn(move || {
                let station = match Station::open(poll.registry(), SOCKETS, endpoint) {
                    Ok(station) => station,
                    Err(error) => {
                        #[expect(
                            clippy::unused_result_ok,
                            reason = "the opener waits on this answer"
                        )]
                        bound.send(Err(error)).ok();
                        return;
                    }
                };
                #[expect(clippy::unused_result_ok, reason = "the opener waits on this answer")]
                bound.send(Ok(station.port())).ok();
                Thread {
                    poll,
                    station,
                    inbox,
                    orders: thread_orders,
                    waker: thread_waker,
                    reports,
                }
                .serve();
            })
            .map_err(failed)?;
        let port = port
            .recv()
            .map_err(|_| refused("the endpoint's thread ended before it opened"))?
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
    pub fn send(&self, link: u32, channel: u32, bytes: Uint8Array) -> napi::Result<()> {
        self.order(Order::Send {
            link,
            stream: channel,
            bytes: bytes.to_vec(),
        })
    }

    /// Opens a room's stream on `link`, reported `channeled` (docs/spec/sync/peers.yaml, Room).
    #[napi]
    pub fn channel(&self, link: u32) -> napi::Result<()> {
        self.order(Order::Stream { link })
    }

    #[napi(js_name = "closeLink")]
    pub fn close_link(&self, link: u32) -> napi::Result<()> {
        self.order(Order::Close { link })
    }

    /// Closes `link` refused for `reason`, an `EMBEDDED_PEER_REFUSED` reason its peer's `ended`
    /// names too.
    #[napi]
    pub fn refuse(&self, link: u32, reason: String) -> napi::Result<()> {
        let refusal = Refusal::decode(&reason).ok_or_else(|| refused("no such refusal"))?;
        self.order(Order::Refuse { link, refusal })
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
    station: Station,
    inbox: Receiver<Order>,
    orders: Sender<Order>,
    waker: Arc<mio::Waker>,
    reports: Reports,
}

impl Thread {
    fn serve(mut self) {
        let mut events = mio::Events::with_capacity(4);
        loop {
            let timeout = self
                .station
                .deadline()
                .map(|due| due.saturating_duration_since(Instant::now()));
            if self.poll.poll(&mut events, timeout).is_err() {
                return;
            }
            for event in &events {
                self.station.ready(event.token());
            }
            let now = Instant::now();
            let registry = self.poll.registry();
            let mut network = false;
            while let Ok(order) = self.inbox.try_recv() {
                match order {
                    Order::Dial { key, direct, relay } => {
                        self.station.dial(registry, now, key, direct, relay);
                    }
                    Order::Send {
                        link,
                        stream,
                        bytes,
                    } => self.station.send(link, stream, bytes),
                    Order::Stream { link } => self.station.stream(link),
                    Order::Close { link } => self.station.close(now, link),
                    Order::Refuse { link, refusal } => self.station.refuse(now, link, refusal),
                    Order::Network => network = true,
                    Order::Browse { add, drop } => self.station.browse(registry, &add, &drop),
                    Order::Resolved(addresses) => self.station.resolved(registry, now, addresses),
                    Order::Stop => return,
                }
            }
            if network {
                self.station.network_changed(registry, now);
            }
            if let Some(resolve) = self.station.resolving() {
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
            for heard in self.station.turn(registry, now) {
                self.reports
                    .call(reported(heard), ThreadsafeFunctionCallMode::NonBlocking);
            }
        }
    }
}

/// What JavaScript hears of one of the station's reports.
fn reported(heard: host::endpoint::Heard) -> Heard {
    use host::endpoint::Heard as Station;
    let key = |key: Key| Some(Uint8Array::from(key.0.to_vec()));
    match heard {
        Station::Browsed => Heard::new("browsed"),
        Station::Found {
            key: found,
            addresses,
        } => Heard {
            key: key(found),
            addresses: Some(Uint8Array::from(storage::Addresses::encode(&addresses))),
            ..Heard::new("found")
        },
        Station::Dialed { key: dialed, link } => Heard {
            key: key(dialed),
            link,
            ..Heard::new("dialed")
        },
        Station::Opened {
            link,
            key: peer,
            dialed,
        } => Heard {
            link: Some(link),
            key: key(peer),
            dialed: Some(dialed),
            ..Heard::new("opened")
        },
        Station::Received {
            link,
            stream,
            bytes,
        } => Heard {
            link: Some(link),
            channel: Some(stream),
            bytes: Some(Uint8Array::from(bytes.to_vec())),
            ..Heard::new("received")
        },
        Station::Writable { link, stream } => Heard {
            link: Some(link),
            channel: Some(stream),
            ..Heard::new("writable")
        },
        Station::Streamed {
            link,
            stream,
            opened,
        } => Heard {
            link: Some(link),
            channel: stream,
            opened: Some(opened),
            ..Heard::new("channeled")
        },
        Station::Ended { link, ended } => Heard {
            link: Some(link),
            ended: Some(ended.to_owned()),
            ..Heard::new("ended")
        },
        Station::Relayed => Heard::new("relayed"),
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
