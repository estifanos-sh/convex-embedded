//! `bench endpoint trace`: the relay socket every host holds (`endpoint::Socket`) driven through
//! every event each host can deliver in every state: a browser worker's WebSocket, each event one
//! exchange of the browser module's (`crates/node/src/web/endpoint.rs`), and the native loop's TCP
//! stream, each event as `crates/host/src/endpoint/net.rs` hands it over, the upgrade and the
//! relay's frames as the stream's bytes. Each is the event, then the turn, then the host performs
//! what it was told, letting go of its socket before opening the next. After each it checks
//! (`docs/spec/principles.yaml`, Events) no stall: the socket is held dialing or open exactly while
//! the host holds one, and a reconnect wait names its wake; no double socket: a dial never finds
//! the host holding one; no lost frame: a relay frame taken on an open socket is answered, and what
//! the relay owes is written only to an open socket. The relay is this harness, speaking
//! iroh-relay 1.4.1's frames.

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use bytes::BytesMut;
use host::endpoint::{Addr, Config, Endpoint, Held, Key, PROTOCOL, Socket, Told, Url};

use super::stock;

/// The relay's frames (iroh-relay 1.4.1 `protos/relay.rs`): its challenge, its confirmation of
/// the client's answer, a ping, and a frame with no type.
const CHALLENGE: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const CONFIRMS: &[u8] = &[2];
const PING: &[u8] = &[9, 1, 2, 3, 4, 5, 6, 7, 8];
const EMPTY: &[u8] = &[];

/// The relay's answer to the stream's upgrade request, under its subprotocol and another.
const UPGRADE: &str = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Protocol: ";

/// Which host delivers the events.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A browser worker's WebSocket: opened under a subprotocol, one binary message a frame.
    Worker,
    /// The native loop's TCP stream: connected, then the relay's upgrade and frames as bytes.
    Native,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Down,
    Dialing,
    /// The worker's WebSocket open; the native stream connected, its upgrade not yet answered.
    Open,
    /// The native stream's upgrade answered.
    Upgraded,
    Reached,
    Waiting,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Input {
    Dial,
    /// A dial at an address the book holds, which needs no relay.
    DialDirect,
    Opened,
    OpenedOther,
    Upgrade,
    UpgradeOther,
    Challenge,
    Confirms,
    Ping,
    Empty,
    Closed,
    Online,
    Offline,
    Visible,
    /// The native host's network changed, the stream's interface still up.
    Network,
    /// The native host's network changed and the stream's interface is gone.
    Moved,
    Wake,
}

const WORKER: (&[State], &[Input]) = (
    &[
        State::Down,
        State::Dialing,
        State::Open,
        State::Reached,
        State::Waiting,
    ],
    &[
        Input::Dial,
        Input::Opened,
        Input::OpenedOther,
        Input::Challenge,
        Input::Confirms,
        Input::Ping,
        Input::Empty,
        Input::Closed,
        Input::Online,
        Input::Offline,
        Input::Visible,
        Input::Wake,
    ],
);

const NATIVE: (&[State], &[Input]) = (
    &[
        State::Down,
        State::Dialing,
        State::Open,
        State::Upgraded,
        State::Reached,
        State::Waiting,
    ],
    &[
        Input::Dial,
        Input::DialDirect,
        Input::Opened,
        Input::Upgrade,
        Input::UpgradeOther,
        Input::Challenge,
        Input::Confirms,
        Input::Ping,
        Input::Empty,
        Input::Closed,
        Input::Network,
        Input::Moved,
        Input::Wake,
    ],
);

/// The host's socket: none, or one it opened, which may have answered its open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Host {
    None,
    Dialing,
    Open,
}

struct Case {
    kind: Kind,
    endpoint: Endpoint,
    socket: Socket,
    host: Host,
    /// Whether the native stream's upgrade was answered.
    upgraded: bool,
    now: Instant,
    peer: Key,
    /// Writes the host made to its socket: relay frames over the worker's WebSocket, writes of
    /// the stream's bytes over the native one.
    written: usize,
    faults: Vec<String>,
}

impl Case {
    fn new(kind: Kind, peer: Key) -> Self {
        let endpoint = Endpoint::new(
            &[7; 32],
            Config {
                protocol: stock::protocol(),
                relay: Some((
                    Url::decode("http://127.0.0.1:1").expect("relay url"),
                    Some(stock::TOKEN.to_owned()),
                )),
                roots: None,
            },
        )
        .expect("endpoint");
        Self {
            kind,
            endpoint,
            socket: Socket::new(),
            host: Host::None,
            upgraded: false,
            now: Instant::now(),
            peer,
            written: 0,
            faults: Vec::new(),
        }
    }

    /// Whether the host can deliver `input` now: a socket's events come only from a socket it
    /// holds, its messages only once it opened, and a stream's frames only once it upgraded.
    const fn deliverable(&self, input: Input) -> bool {
        let open = matches!(self.host, Host::Open);
        match input {
            Input::Opened | Input::OpenedOther => matches!(self.host, Host::Dialing),
            Input::Upgrade | Input::UpgradeOther => open && !self.upgraded,
            Input::Challenge | Input::Confirms | Input::Ping | Input::Empty => {
                open && (matches!(self.kind, Kind::Worker) || self.upgraded)
            }
            Input::Closed | Input::Moved => !matches!(self.host, Host::None),
            _ => true,
        }
    }

    /// A relay frame as the host hands it over: a whole message, or a binary WebSocket message
    /// of the stream's bytes, unmasked as a relay's are.
    fn frame(&mut self, frame: &[u8], told: &mut Told) {
        let (endpoint, socket) = (&mut self.endpoint, &mut self.socket);
        match self.kind {
            Kind::Worker => socket.message(endpoint, self.now, BytesMut::from(frame), told),
            Kind::Native => {
                let mut bytes = BytesMut::with_capacity(2 + frame.len());
                bytes.extend_from_slice(&[0x82, u8::try_from(frame.len()).expect("short")]);
                bytes.extend_from_slice(frame);
                socket.bytes(endpoint, self.now, &mut bytes, told);
            }
        }
    }

    fn dial(&mut self, direct: Vec<SocketAddr>, told: &mut Told) {
        let addr = Addr {
            key: self.peer,
            direct,
            relay: true,
        };
        self.socket.dial(&mut self.endpoint, self.now, &addr, told);
    }

    /// One exchange: `input`, the turn, and what the host performs.
    fn step(&mut self, input: Input) -> Told {
        let mut told = Told::default();
        match input {
            Input::Dial => self.dial(Vec::new(), &mut told),
            Input::DialDirect => {
                self.dial(vec!["127.0.0.1:2".parse().expect("addr")], &mut told);
            }
            Input::Opened | Input::OpenedOther => {
                self.host = Host::Open;
                self.upgraded = false;
                let (endpoint, socket) = (&mut self.endpoint, &mut self.socket);
                match (self.kind, input) {
                    (Kind::Native, _) => socket.connected(
                        endpoint,
                        self.now,
                        "127.0.0.1:1".parse().expect("addr"),
                        &mut told,
                    ),
                    (Kind::Worker, Input::Opened) => {
                        socket.opened(endpoint, self.now, PROTOCOL, &mut told);
                    }
                    (Kind::Worker, _) => {
                        socket.opened(endpoint, self.now, "iroh-relay-v1", &mut told);
                    }
                }
            }
            Input::Upgrade | Input::UpgradeOther => {
                self.upgraded = true;
                let protocol = if input == Input::Upgrade {
                    PROTOCOL
                } else {
                    "iroh-relay-v1"
                };
                let mut bytes = BytesMut::from(format!("{UPGRADE}{protocol}\r\n\r\n").as_bytes());
                self.socket
                    .bytes(&mut self.endpoint, self.now, &mut bytes, &mut told);
            }
            Input::Challenge => self.frame(CHALLENGE, &mut told),
            Input::Confirms => self.frame(CONFIRMS, &mut told),
            Input::Ping => self.frame(PING, &mut told),
            Input::Empty => self.frame(EMPTY, &mut told),
            Input::Closed => {
                self.host = Host::None;
                self.socket.closed(&mut self.endpoint, self.now);
            }
            Input::Online | Input::Network => {
                self.socket.network(&mut self.endpoint, true, &mut told);
            }
            Input::Offline => self.socket.network(&mut self.endpoint, false, &mut told),
            Input::Moved => {
                self.socket.network(&mut self.endpoint, false, &mut told);
                self.socket.network(&mut self.endpoint, true, &mut told);
            }
            Input::Visible => self.socket.visible(&self.endpoint, &mut told),
            Input::Wake => {
                if let Some(at) = self.socket.deadline(&self.endpoint) {
                    self.now = self.now.max(at);
                }
            }
        }
        self.socket
            .turn(&mut self.endpoint, self.now, &mut |_, _| {}, &mut told);
        if told.drop {
            self.host = Host::None;
            self.upgraded = false;
        }
        if let Some(url) = &told.dial {
            if self.host != Host::None {
                self.faults
                    .push(format!("{input:?}: a dial while the host holds a socket"));
            }
            if url != "ws://127.0.0.1:1/relay?token=bench%20token%2F1" {
                self.faults.push(format!("{input:?}: dialed {url}"));
            }
            self.host = Host::Dialing;
            self.upgraded = false;
        }
        let owed = match self.endpoint.relay_out() {
            Ok(Some(owed)) => {
                let writes = match self.kind {
                    Kind::Worker => owed.ends.len(),
                    Kind::Native => usize::from(!owed.bytes.is_empty()),
                };
                owed.bytes.clear();
                owed.ends.clear();
                writes
            }
            _ => 0,
        };
        if owed > 0 && self.host != Host::Open {
            self.faults
                .push(format!("{input:?}: {owed} writes owed to no open socket"));
        }
        self.written += owed;
        self.check(input);
        told
    }

    /// The host holds a socket exactly while the socket is dialing or open, and a reconnect wait
    /// names its wake.
    fn check(&mut self, input: Input) {
        let held = self.socket.held();
        let agrees = matches!(
            (held, self.host),
            (Held::Down | Held::Waiting(_), Host::None)
                | (Held::Dialing, Host::Dialing)
                | (Held::Open { .. }, Host::Open)
        );
        if !agrees {
            self.faults.push(format!(
                "{input:?}: held {held:?} while the host's socket is {:?}",
                self.host
            ));
        }
        if let Held::Waiting(at) = held
            && self
                .socket
                .deadline(&self.endpoint)
                .is_none_or(|due| due > at)
        {
            self.faults
                .push(format!("{input:?}: a reconnect wait with no wake"));
        }
    }

    fn reach(kind: Kind, peer: Key, state: State) -> Self {
        use {Input as I, State as S};
        let mut case = Self::new(kind, peer);
        let up = if kind == Kind::Worker {
            I::Online
        } else {
            I::Network
        };
        let path: &[Input] = match (kind, state) {
            (_, S::Down) => &[],
            (_, S::Dialing) => &[up],
            (_, S::Open) => &[up, I::Opened],
            (_, S::Upgraded) => &[up, I::Opened, I::Upgrade],
            (Kind::Worker, S::Reached) => &[up, I::Opened, I::Challenge, I::Confirms],
            (Kind::Native, S::Reached) => &[up, I::Opened, I::Upgrade, I::Challenge, I::Confirms],
            (Kind::Worker, S::Waiting) => &[up, I::Opened, I::Challenge, I::Confirms, I::Closed],
            (Kind::Native, S::Waiting) => &[
                up,
                I::Opened,
                I::Upgrade,
                I::Challenge,
                I::Confirms,
                I::Closed,
            ],
        };
        for input in path {
            case.step(*input);
        }
        case
    }
}

fn name(held: Held) -> &'static str {
    match held {
        Held::Down => "down",
        Held::Waiting(_) => "waiting",
        Held::Dialing => "dialing",
        Held::Open { reached: false } => "open",
        Held::Open { reached: true } => "reached",
    }
}

/// What the rules say `input` leaves `state` in, where they name one. The native host's events
/// are the worker's, its network change the worker's network coming up, a change that took the
/// stream's interface its network going down and up.
const fn expected(kind: Kind, state: State, input: Input) -> Option<&'static str> {
    use {Input as I, State as S};
    let upgraded =
        (matches!(kind, Kind::Worker) && matches!(state, S::Open)) || matches!(state, S::Upgraded);
    Some(match (state, input) {
        (_, I::Offline)
        | (S::Dialing, I::Closed | I::OpenedOther)
        | (S::Open | S::Upgraded, I::Closed)
        | (S::Open, I::UpgradeOther)
        | (S::Down, I::DialDirect) => "down",
        (_, I::Empty) if upgraded => "down",
        (S::Down | S::Waiting | S::Dialing, I::Online | I::Visible | I::Network)
        | (_, I::Moved)
        | (S::Down, I::Dial)
        | (S::Waiting, I::Wake) => "dialing",
        (S::Waiting, I::Dial | I::DialDirect) | (S::Reached, I::Closed | I::Empty) => "waiting",
        (S::Dialing, I::Opened)
        | (S::Open | S::Upgraded, I::Online | I::Visible | I::Network)
        | (S::Open, I::Upgrade) => "open",
        (_, I::Confirms) if upgraded => "reached",
        (S::Reached, I::Online | I::Visible | I::Network) => "reached",
        _ => return None,
    })
}

pub(crate) fn trace() -> bool {
    let peer = Endpoint::new(
        &[9; 32],
        Config {
            protocol: stock::protocol(),
            relay: None,
            roots: None,
        },
    )
    .expect("peer")
    .key();
    let mut pass = true;
    let mut cases = 0;
    let mut skipped = 0;
    for (kind, (states, inputs)) in [(Kind::Worker, WORKER), (Kind::Native, NATIVE)] {
        for &state in states {
            for &input in inputs {
                let mut case = Case::reach(kind, peer, state);
                let reached = case.faults.len();
                if !case.deliverable(input) {
                    skipped += 1;
                    continue;
                }
                cases += 1;
                let written = case.written;
                let told = case.step(input);
                let after = name(case.socket.held());
                // The same input again: nothing it already did is done twice.
                let again = case.deliverable(input).then(|| case.step(input));
                let writes = case.written - written;
                let challenged = match kind {
                    Kind::Worker => State::Open,
                    Kind::Native => State::Upgraded,
                };
                match input {
                    Input::Challenge if state == challenged && writes < 1 => {
                        case.faults.push("the challenge went unanswered".to_owned());
                    }
                    Input::Ping if state == State::Reached && writes < 1 => {
                        case.faults.push("the ping went unanswered".to_owned());
                    }
                    _ => {}
                }
                if let Some(want) = expected(kind, state, input)
                    && want != after
                {
                    case.faults
                        .push(format!("left {after}, the rules say {want}"));
                }
                let ok = case.faults.is_empty() && reached == 0;
                pass &= ok;
                println!(
                    "{{\"trace\":\"{kind:?} {state:?} {input:?}\",\"held\":\"{after}\",\"drop\":{},\"dial\":{},\"downs\":{},\"writes\":{writes},\"again\":\"{}\",\"pass\":{ok}}}",
                    told.drop,
                    told.dial.is_some(),
                    told.downs.len(),
                    again.map_or("-", |_| name(case.socket.held())),
                );
                for fault in &case.faults {
                    println!("  fault: {fault}");
                }
            }
        }
    }
    let mut waits = Vec::new();
    for kind in [Kind::Worker, Kind::Native] {
        let mut waited = Case::reach(kind, peer, State::Waiting);
        let wait = match waited.socket.held() {
            Held::Waiting(at) => at.saturating_duration_since(waited.now),
            _ => Duration::ZERO,
        };
        let within = (Duration::from_millis(500)..=Duration::from_millis(1_500)).contains(&wait);
        waited.step(Input::Wake);
        pass &= within && waited.faults.is_empty();
        waits.push(format!(
            "{kind:?} {} ms{}",
            wait.as_millis(),
            if within {
                ""
            } else {
                ", outside Convex's 0.5–1.5 s"
            }
        ));
    }
    println!(
        "gate endpoint trace: {} ({cases} events in {} worker and {} native states, {skipped} no host delivers; first reconnect wait {})",
        if pass { "pass" } else { "FAIL" },
        WORKER.0.len(),
        NATIVE.0.len(),
        waits.join(", "),
    );
    pass
}
