//! `bench endpoint trace`: the relay socket a browser worker holds (`endpoint::Socket`) driven
//! through every event its host can deliver in every state, each as one exchange of the browser
//! module's (`crates/node/src/web/endpoint.rs`): the event, then the turn, then the host performs
//! what it was told, letting go of its socket before opening the next. After each it checks
//! (`docs/spec/principles.yaml`, Events) no stall: the socket is held dialing or open exactly while
//! the host holds one, and a reconnect wait names its wake; no double socket: a dial never finds
//! the host holding one; no lost frame: a relay frame taken on an open socket is answered, and what
//! the relay owes is written only to an open socket. The relay is this harness, speaking
//! iroh-relay 1.4.1's frames.

use std::time::{Duration, Instant};

use bytes::BytesMut;
use host::endpoint::{Config, Endpoint, Held, Key, PROTOCOL, Socket, Told, Url};

use super::stock;

/// The relay's frames (iroh-relay 1.4.1 `protos/relay.rs`): its challenge, its confirmation of
/// the client's answer, a ping, and a frame with no type.
const CHALLENGE: &[u8] = &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const CONFIRMS: &[u8] = &[2];
const PING: &[u8] = &[9, 1, 2, 3, 4, 5, 6, 7, 8];
const EMPTY: &[u8] = &[];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum State {
    Down,
    Dialing,
    Open,
    Reached,
    Waiting,
}

#[derive(Clone, Copy, Debug)]
enum Input {
    Dial,
    Opened,
    OpenedOther,
    Challenge,
    Confirms,
    Ping,
    Empty,
    Closed,
    Online,
    Offline,
    Visible,
    Wake,
}

const STATES: [State; 5] = [
    State::Down,
    State::Dialing,
    State::Open,
    State::Reached,
    State::Waiting,
];
const INPUTS: [Input; 12] = [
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
];

/// The worker's socket: none, or one it opened, which may have answered its open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Host {
    None,
    Dialing,
    Open,
}

struct Case {
    endpoint: Endpoint,
    socket: Socket,
    host: Host,
    now: Instant,
    peer: Key,
    /// Relay frames the host wrote to its socket.
    written: usize,
    faults: Vec<String>,
}

impl Case {
    fn new(peer: Key) -> Self {
        let endpoint = Endpoint::new(Config {
            secret: [7; 32],
            alpn: stock::ALPN.to_vec(),
            relay: Some((
                Url::decode("http://127.0.0.1:1").expect("relay url"),
                Some(stock::TOKEN.to_owned()),
            )),
            roots: None,
        })
        .expect("endpoint");
        Self {
            endpoint,
            socket: Socket::new(),
            host: Host::None,
            now: Instant::now(),
            peer,
            written: 0,
            faults: Vec::new(),
        }
    }

    /// Whether the host can deliver `input` now: a socket's events come only from a socket it
    /// holds, and its messages only once it opened.
    const fn deliverable(&self, input: Input) -> bool {
        match input {
            Input::Opened | Input::OpenedOther => matches!(self.host, Host::Dialing),
            Input::Challenge | Input::Confirms | Input::Ping | Input::Empty => {
                matches!(self.host, Host::Open)
            }
            Input::Closed => !matches!(self.host, Host::None),
            _ => true,
        }
    }

    /// One exchange: `input`, the turn, and what the host performs.
    fn step(&mut self, input: Input) -> Told {
        let mut told = Told::default();
        let (endpoint, socket) = (&mut self.endpoint, &mut self.socket);
        let message = |bytes: &[u8]| BytesMut::from(bytes);
        match input {
            Input::Dial => {
                socket.dial(endpoint, self.now, self.peer, &mut told);
            }
            Input::Opened | Input::OpenedOther => {
                self.host = Host::Open;
                let protocol = if matches!(input, Input::Opened) {
                    PROTOCOL
                } else {
                    "iroh-relay-v1"
                };
                socket.opened(endpoint, self.now, protocol, &mut told);
            }
            Input::Challenge => socket.message(endpoint, self.now, message(CHALLENGE), &mut told),
            Input::Confirms => socket.message(endpoint, self.now, message(CONFIRMS), &mut told),
            Input::Ping => socket.message(endpoint, self.now, message(PING), &mut told),
            Input::Empty => socket.message(endpoint, self.now, message(EMPTY), &mut told),
            Input::Closed => {
                self.host = Host::None;
                socket.closed(endpoint, self.now);
            }
            Input::Online => socket.network(endpoint, true, &mut told),
            Input::Offline => socket.network(endpoint, false, &mut told),
            Input::Visible => socket.visible(endpoint, &mut told),
            Input::Wake => {
                if let Some(at) = socket.deadline(endpoint) {
                    self.now = self.now.max(at);
                }
            }
        }
        socket.turn(endpoint, self.now, &mut told);
        if told.drop {
            self.host = Host::None;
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
        }
        let owed = match self.endpoint.relay_out() {
            Ok(Some(owed)) => {
                let frames = owed.ends.len();
                owed.bytes.clear();
                owed.ends.clear();
                frames
            }
            _ => 0,
        };
        if owed > 0 && self.host != Host::Open {
            self.faults
                .push(format!("{input:?}: {owed} frames owed to no open socket"));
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

    fn reach(peer: Key, state: State) -> Self {
        let mut case = Self::new(peer);
        let path: &[Input] = match state {
            State::Down => &[],
            State::Dialing => &[Input::Online],
            State::Open => &[Input::Online, Input::Opened],
            State::Reached => &[
                Input::Online,
                Input::Opened,
                Input::Challenge,
                Input::Confirms,
            ],
            State::Waiting => &[
                Input::Online,
                Input::Opened,
                Input::Challenge,
                Input::Confirms,
                Input::Closed,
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

/// What the rules say `input` leaves `state` in, where they name one.
const fn expected(state: State, input: Input) -> Option<&'static str> {
    use {Input as I, State as S};
    Some(match (state, input) {
        (_, I::Offline)
        | (S::Dialing, I::Closed | I::OpenedOther)
        | (S::Open, I::Closed | I::Empty) => "down",
        (S::Down | S::Waiting | S::Dialing, I::Online | I::Visible)
        | (S::Down, I::Dial)
        | (S::Waiting, I::Wake) => "dialing",
        (S::Waiting, I::Dial) | (S::Reached, I::Closed | I::Empty) => "waiting",
        (S::Dialing, I::Opened) | (S::Open, I::Online | I::Visible) => "open",
        (S::Open, I::Confirms) | (S::Reached, I::Online | I::Visible) => "reached",
        _ => return None,
    })
}

pub(crate) fn trace() -> bool {
    let peer = Endpoint::new(Config {
        secret: [9; 32],
        alpn: stock::ALPN.to_vec(),
        relay: None,
        roots: None,
    })
    .expect("peer")
    .key();
    let mut pass = true;
    let mut cases = 0;
    let mut skipped = 0;
    for state in STATES {
        for input in INPUTS {
            let mut case = Case::reach(peer, state);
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
            let frames = case.written - written;
            match input {
                Input::Challenge if state == State::Open && frames < 1 => {
                    case.faults.push("the challenge went unanswered".to_owned());
                }
                Input::Ping if state == State::Reached && frames < 1 => {
                    case.faults.push("the ping went unanswered".to_owned());
                }
                _ => {}
            }
            if let Some(want) = expected(state, input)
                && want != after
            {
                case.faults
                    .push(format!("left {after}, the rules say {want}"));
            }
            let ok = case.faults.is_empty() && reached == 0;
            pass &= ok;
            println!(
                "{{\"trace\":\"{state:?} {input:?}\",\"held\":\"{after}\",\"drop\":{},\"dial\":{},\"downs\":{},\"frames\":{frames},\"again\":\"{}\",\"pass\":{ok}}}",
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
    let mut waited = Case::reach(peer, State::Waiting);
    let wait = match waited.socket.held() {
        Held::Waiting(at) => at.saturating_duration_since(waited.now),
        _ => Duration::ZERO,
    };
    let within = (Duration::from_millis(500)..=Duration::from_millis(1_500)).contains(&wait);
    waited.step(Input::Wake);
    pass &= within;
    println!(
        "gate endpoint trace: {} ({cases} events in {} states, {skipped} no host delivers; first reconnect wait {} ms{})",
        if pass { "pass" } else { "FAIL" },
        STATES.len(),
        wait.as_millis(),
        if within {
            ""
        } else {
            ", outside Convex's 0.5–1.5 s"
        },
    );
    pass
}
