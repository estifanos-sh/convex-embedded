//! `endpoint`: the vendored iroh endpoint (`host::endpoint`) against stock iroh 1.4.1 and stock
//! `iroh-relay` 1.4.1, run locally: the per-frame cost at `n` and `10n` frames and at 8 and 80
//! links, directly and through a relay, and the interop rounds (`iroh-vendor.md`, the spike's
//! harness as a gate).
//!
//! The vendored endpoint runs on a thread of this process that waits in one poll, as the native
//! host loop does; the stock peers, the stock endpoint it dials and the relays are each a process
//! of their own, so the counters hold only the vendored side. Allocations are the loop thread's
//! own; instructions are the process's, its other threads asleep in a wait; copies are the
//! endpoint's count of bytes written into a stream's send buffer or the relay's, plus the bytes
//! the echo copied to join a frame split across chunks.
//!
//! - `gate [rounds]`: every round and every gate line;
//! - `gated`: the handshake's gate between two vendored endpoints in this process (`gated.rs`);
//! - `station`: one frame between two stations over loopback sockets, the wakes that were events
//!   against timer deadlines, and what a waiting send costs to move (`station.rs`);
//! - `hold [links]`: open links held for a heap tool;
//! - `peer`, `target`, `relay`: the stock processes the gate spawns.
#![expect(
    clippy::expect_used,
    clippy::panic,
    clippy::use_debug,
    reason = "a gate harness: a process or socket that fails its round ends the gate loudly, naming the counters it reached"
)]
#![expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "counts printed as ratios a frame, and those ratios as thousandths"
)]

mod gated;
mod station;
mod stock;
mod trace;

use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::SocketAddr;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use host::endpoint::{Addr, Config, Counts, Down, Endpoint, Event, Key, Link, Net, Url};
use mio::{Events, Poll, Token, Waker};

use crate::HEAP;

/// The longest any one wait of the gate may take before the gate fails: a hang guard for the
/// harness, never a product clock.
const GUARD: Duration = Duration::from_secs(120);

const SIZE: usize = 64;
const N: usize = 1_000;
const SHAPES: [(usize, usize); 3] = [(8, N), (8, 10 * N), (80, 10 * N)];

pub(crate) fn run(args: &[String]) -> ExitCode {
    match args.split_first() {
        Some((what, rest)) if what == "gate" => gate(
            rest.first()
                .map_or(3, |rounds| rounds.parse().expect("rounds")),
        ),
        Some((what, rest)) if what == "hold" => {
            hold(
                rest.first()
                    .map_or(80, |links| links.parse().expect("links")),
            );
            ExitCode::SUCCESS
        }
        Some((what, rest)) if what == "peer" => {
            stock::peers(rest);
            ExitCode::SUCCESS
        }
        Some((what, rest)) if what == "target" => {
            stock::target(rest);
            ExitCode::SUCCESS
        }
        Some((what, _)) if what == "relay" => {
            stock::relays();
            ExitCode::SUCCESS
        }
        Some((what, _)) if what == "gated" => {
            if gated::gated() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some((what, _)) if what == "station" => {
            if station::station() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Some((what, _)) if what == "trace" => {
            if trace::trace() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        _ => {
            eprintln!(
                "usage: bench endpoint gate [rounds] | gated | station | trace | peer | target | relay"
            );
            ExitCode::FAILURE
        }
    }
}

/// What the gate waits for the loop's counters to reach.
#[derive(Clone, Copy, Default, Debug)]
struct Want {
    frames: u64,
    opened: u64,
    ended: u64,
    released: u64,
    direct: u64,
    relayed: bool,
    reflexive: bool,
    down: bool,
}

#[derive(Clone, Copy, Default, Debug)]
struct Snapshot {
    counts: Counts,
    frames: u64,
    joined: u64,
    allocations: u64,
    allocated: u64,
    relayed: bool,
    reflexive: Option<SocketAddr>,
    down: Option<Down>,
    /// The loop thread's live heap bytes less the harness's own echo state.
    live: u64,
    /// The loop thread's heap high-water since the last `Order::Peak`, less the same.
    peak: u64,
}

impl Snapshot {
    fn take(net: &mut Net, frames: u64, joined: u64, harness: u64) -> Self {
        let usage = HEAP.thread();
        Self {
            live: usage.live.cast_unsigned() - harness,
            peak: usage.peak - harness,
            counts: net.endpoint().counts,
            frames,
            joined,
            allocations: usage.blocks,
            allocated: usage.allocated,
            relayed: net.endpoint().relayed(),
            reflexive: net.endpoint().reflexive(),
            down: net.down(),
        }
    }

    fn reaches(&self, want: &Want) -> bool {
        self.frames >= want.frames
            && self.counts.opened >= want.opened
            && self.counts.ended >= want.ended
            && self.counts.released >= want.released
            && self.counts.direct >= want.direct
            && (!want.relayed || self.relayed)
            && (!want.reflexive || self.reflexive.is_some())
            && (!want.down || self.down.is_some())
    }
}

enum Order {
    Dial {
        addr: Addr,
        done: Sender<Option<Link>>,
    },
    Send {
        link: Link,
        bytes: Vec<u8>,
    },
    Echo(bool),
    /// Lowers the loop thread's heap peak to what it holds now.
    Peak,
    Arm {
        want: Want,
        done: Sender<Snapshot>,
    },
}

/// The vendored endpoint on its loop thread, and the inbox that thread's poll wakes for.
struct Under {
    orders: Sender<Order>,
    waker: Arc<Waker>,
    key: Key,
    port: u16,
    /// Live bytes `Endpoint::new` and `Net::open` left on the loop thread.
    built: (u64, u64),
}

impl Under {
    fn open(relay: Option<&str>, roots: Option<Vec<Vec<u8>>>) -> Self {
        Self::admitted(relay, None, roots)
    }

    fn admitted(relay: Option<&str>, token: Option<&str>, roots: Option<Vec<Vec<u8>>>) -> Self {
        let mut secret = [0u8; 32];
        getrandom04::fill(&mut secret).expect("random");
        let relay = relay.map(|url| {
            (
                Url::decode(url).expect("relay url"),
                token.map(str::to_owned),
            )
        });
        let (orders, inbox) = mpsc::channel();
        let (opened, built) = mpsc::channel();
        std::thread::spawn(move || {
            let poll = Poll::new().expect("poll");
            let waker = Arc::new(Waker::new(poll.registry(), Token(0)).expect("waker"));
            let (endpoint_bytes, endpoint) = HEAP.measure(|| {
                Endpoint::new(
                    &secret,
                    Config {
                        protocol: stock::protocol(),
                        relay,
                        roots,
                    },
                )
                .expect("endpoint")
            });
            let key = endpoint.key();
            let (net_bytes, net) = HEAP.measure(|| {
                Net::open(
                    poll.registry(),
                    Token(1),
                    endpoint,
                    "127.0.0.1:0".parse().expect("addr"),
                )
                .expect("bind")
            });
            let port = net.bound().port();
            opened
                .send((
                    waker,
                    key,
                    port,
                    (
                        endpoint_bytes.live.cast_unsigned(),
                        net_bytes.live.cast_unsigned(),
                    ),
                ))
                .expect("opened");
            serve(poll, net, &inbox);
        });
        let (waker, key, port, built) = built.recv_timeout(GUARD).expect("loop thread");
        Self {
            orders,
            waker,
            key,
            port,
            built,
        }
    }

    fn give(&self, order: Order) {
        self.orders.send(order).expect("loop thread");
        self.waker.wake().expect("wake");
    }

    fn wait(&self, want: Want) -> Snapshot {
        let (done, answered) = mpsc::channel();
        self.give(Order::Arm { want, done });
        if let Ok(snapshot) = answered.recv_timeout(GUARD) {
            return snapshot;
        }
        let (done, answered) = mpsc::channel();
        self.give(Order::Arm {
            want: Want::default(),
            done,
        });
        let at = answered.recv_timeout(GUARD);
        panic!("the loop's counters never reached {want:?}: {at:?}");
    }

    fn now(&self) -> Snapshot {
        self.wait(Want::default())
    }

    fn dial(&self, addr: Addr) -> Link {
        let (done, answered) = mpsc::channel();
        self.give(Order::Dial { addr, done });
        answered.recv_timeout(GUARD).expect("dial").expect("dialed")
    }
}

/// Per link, the bytes of a frame split across chunks, and what its stream refused.
#[derive(Default)]
struct Echoed {
    partial: Vec<u8>,
    owed: Vec<u8>,
}

/// The loop: one poll for the inbox's waker and the endpoint's sockets, its timeout the endpoint's
/// deadline; each wake reads, drives, echoes every whole frame back where it lies, and drives
/// again.
fn serve(mut poll: Poll, mut net: Net, inbox: &Receiver<Order>) {
    let mut events = Events::with_capacity(64);
    let mut echo = true;
    let mut frames = 0u64;
    let mut joined = 0u64;
    let mut links: Vec<Echoed> = Vec::new();
    let mut taken: VecDeque<Event> = VecDeque::new();
    let mut armed: Option<(Want, Sender<Snapshot>)> = None;
    loop {
        let timeout = net
            .deadline()
            .map(|due| due.saturating_duration_since(Instant::now()));
        poll.poll(&mut events, timeout).expect("poll");
        let now = Instant::now();
        for event in &events {
            if event.token() != Token(0) {
                net.ready(event.token());
            }
        }
        while let Ok(order) = inbox.try_recv() {
            match order {
                Order::Dial { addr, done } => {
                    done.send(net.dial(poll.registry(), now, &addr)).ok();
                }
                Order::Send { link, bytes } => {
                    net.endpoint().send(link, &bytes);
                }
                Order::Echo(on) => echo = on,
                Order::Peak => HEAP.thread_peak_reset(),
                Order::Arm { want, done } => armed = Some((want, done)),
            }
        }
        if let Some(resolve) = net.resolving() {
            let resolved = resolve.run();
            net.resolved(poll.registry(), now, resolved);
        }
        net.turn(poll.registry(), now);
        taken.extend(net.endpoint().events());
        let mut sent = false;
        while let Some(event) = taken.pop_front() {
            match event {
                Event::Opened { link, .. } | Event::Writable { link } => {
                    let at = link.0 as usize;
                    if links.len() <= at {
                        links.resize_with(at + 1, Echoed::default);
                    }
                    let owed = std::mem::take(&mut links[at].owed);
                    if !owed.is_empty() {
                        let wrote = net.endpoint().send(link, &owed);
                        links[at].owed.extend_from_slice(&owed[wrote..]);
                        sent = true;
                    }
                }
                Event::Received { link, bytes } => {
                    let at = link.0 as usize;
                    if links.len() <= at {
                        links.resize_with(at + 1, Echoed::default);
                    }
                    let Echoed { partial, owed } = &mut links[at];
                    split(partial, &bytes, &mut joined, &mut |frame| {
                        frames += 1;
                        if echo {
                            if owed.is_empty() {
                                let wrote = net.endpoint().send(link, frame);
                                owed.extend_from_slice(&frame[wrote..]);
                            } else {
                                owed.extend_from_slice(frame);
                            }
                            sent = true;
                        }
                    });
                }
                Event::Ended { link, .. } => {
                    if let Some(echoed) = links.get_mut(link.0 as usize) {
                        *echoed = Echoed::default();
                    }
                }
            }
        }
        if sent {
            net.turn(poll.registry(), now);
        }
        if let Some((want, _)) = &armed {
            let harness = (links.capacity() * size_of::<Echoed>()
                + links
                    .iter()
                    .map(|echoed| echoed.partial.capacity() + echoed.owed.capacity())
                    .sum::<usize>()
                + taken.capacity() * size_of::<Event>()) as u64;
            let snapshot = Snapshot::take(&mut net, frames, joined, harness);
            if snapshot.reaches(want)
                && let Some((_, done)) = armed.take()
            {
                done.send(snapshot).ok();
            }
        }
    }
}

/// Hands each whole length-prefixed frame of `bytes` to `whole` where it lies; a frame split
/// across chunks is joined in `partial`, its bytes counted in `joined`.
fn split(partial: &mut Vec<u8>, bytes: &[u8], joined: &mut u64, whole: &mut dyn FnMut(&[u8])) {
    let frame = |rest: &[u8]| {
        let len = usize::from(u16::from_be_bytes([*rest.first()?, *rest.get(1)?]));
        (rest.len() >= 2 + len).then_some(2 + len)
    };
    if partial.is_empty() {
        let mut rest = bytes;
        while let Some(len) = frame(rest) {
            whole(&rest[..len]);
            rest = &rest[len..];
        }
        *joined += rest.len() as u64;
        partial.extend_from_slice(rest);
        return;
    }
    *joined += bytes.len() as u64;
    partial.extend_from_slice(bytes);
    let mut at = 0;
    while let Some(len) = frame(&partial[at..]) {
        whole(&partial[at..at + len]);
        at += len;
    }
    partial.drain(..at);
}

/// A stock process the gate drives by lines.
struct Process {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Process {
    fn spawn(args: &[&str]) -> Self {
        let mut child = Command::new(std::env::current_exe().expect("exe"))
            .arg("endpoint")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            stdout,
        }
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        self.stdout.read_line(&mut line).expect("line");
        line.trim().to_owned()
    }

    fn say(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").expect("say");
    }

    fn end(mut self) {
        writeln!(self.stdin, "end\nend").ok();
        drop(self.stdin);
        self.child.wait().ok();
    }
}

fn instructions() -> u64 {
    #[cfg(target_os = "macos")]
    {
        // SAFETY: an all-zero `rusage_info_v4` is valid, and `proc_pid_rusage` writes one in place.
        let usage = unsafe {
            let mut usage: libc::rusage_info_v4 = std::mem::zeroed();
            libc::proc_pid_rusage(
                libc::getpid(),
                libc::RUSAGE_INFO_V4,
                (&raw mut usage).cast(),
            );
            usage
        };
        usage.ri_instructions
    }
    #[cfg(not(target_os = "macos"))]
    {
        0
    }
}

/// One shape's counters a frame, the median of its rounds.
#[derive(Clone, Copy, Default)]
struct Row {
    allocations: f64,
    allocated: f64,
    instructions: f64,
    copied: f64,
    datagrams_in: f64,
    datagrams_out: f64,
    relay_out: f64,
    turns: f64,
    /// Live bytes a link once every link is open and has echoed once.
    idle: f64,
    /// Live bytes a link after the round's frames.
    held: f64,
    /// Live bytes a link the round left behind once every link ended and drained.
    retained: f64,
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// One echo round: `links` stock peers dial `under` (`how` is `direct` or `relay`) and echo
/// `frames` 64-byte frames in all through it.
fn round(under: &Under, how: &str, relay: &str, links: usize, frames: usize) -> Row {
    let base = under.now();
    let key = stock::hex(&under.key.0);
    let (links_text, frames_text, size_text, port_text) = (
        links.to_string(),
        frames.to_string(),
        SIZE.to_string(),
        under.port.to_string(),
    );
    let mut peer = Process::spawn(&[
        "peer",
        how,
        &links_text,
        &frames_text,
        &size_text,
        &key,
        &port_text,
        relay,
    ]);
    assert_eq!(peer.line(), "ready");
    let ready = under.wait(Want {
        frames: base.frames + links as u64,
        opened: base.counts.opened + links as u64,
        ..Want::default()
    });
    let before = (instructions(), under.now());
    peer.say("go");
    let after = under.wait(Want {
        frames: ready.frames + frames as u64,
        ..Want::default()
    });
    let instructions = instructions() - before.0;
    assert_eq!(peer.line(), "done");
    let before = before.1;
    peer.end();
    let ended = under.wait(Want {
        ended: base.counts.ended + links as u64,
        released: base.counts.released + links as u64,
        ..Want::default()
    });
    let each = |count: u64| count as f64 / frames as f64;
    let link = |at: &Snapshot| (at.live as f64 - base.live as f64) / links as f64;
    let row = Row {
        allocations: each(after.allocations - before.allocations),
        allocated: each(after.allocated - before.allocated),
        instructions: each(instructions),
        copied: each(
            after.counts.copied_send - before.counts.copied_send + after.counts.copied_relay
                - before.counts.copied_relay
                + after.joined
                - before.joined,
        ),
        datagrams_in: each(after.counts.datagrams_in - before.counts.datagrams_in),
        datagrams_out: each(after.counts.datagrams_out - before.counts.datagrams_out),
        relay_out: each(after.counts.relay_out - before.counts.relay_out),
        turns: each(after.counts.turns - before.counts.turns),
        idle: link(&ready),
        held: link(&after),
        retained: link(&ended),
    };
    println!(
        "{{\"how\":\"{how}\",\"links\":{links},\"frames\":{frames},\"allocations\":{:.3},\"allocated\":{:.1},\"instructions\":{:.0},\"copied\":{:.1},\"datagramsIn\":{:.3},\"datagramsOut\":{:.3},\"relayOut\":{:.3},\"turns\":{:.3},\"idleLink\":{:.0},\"heldLink\":{:.0},\"retainedLink\":{:.0}}}",
        row.allocations,
        row.allocated,
        row.instructions,
        row.copied,
        row.datagrams_in,
        row.datagrams_out,
        row.relay_out,
        row.turns,
        row.idle,
        row.held,
        row.retained,
    );
    row
}

/// Every shape `rounds` times, interleaved, and the median row of each.
fn matrix(under: &Under, how: &str, relay: &str, rounds: usize) -> Vec<Row> {
    let mut rows = vec![Vec::new(); SHAPES.len()];
    for _ in 0..rounds {
        for (at, (links, frames)) in SHAPES.iter().enumerate() {
            rows[at].push(round(under, how, relay, *links, *frames));
        }
    }
    rows.into_iter()
        .map(|rows: Vec<Row>| Row {
            allocations: median(rows.iter().map(|row| row.allocations).collect()),
            allocated: median(rows.iter().map(|row| row.allocated).collect()),
            instructions: median(rows.iter().map(|row| row.instructions).collect()),
            copied: median(rows.iter().map(|row| row.copied).collect()),
            datagrams_in: median(rows.iter().map(|row| row.datagrams_in).collect()),
            datagrams_out: median(rows.iter().map(|row| row.datagrams_out).collect()),
            relay_out: median(rows.iter().map(|row| row.relay_out).collect()),
            turns: median(rows.iter().map(|row| row.turns).collect()),
            idle: median(rows.iter().map(|row| row.idle).collect()),
            held: median(rows.iter().map(|row| row.held).collect()),
            retained: median(rows.iter().map(|row| row.retained).collect()),
        })
        .collect()
}

/// A per-frame count held flat: at the larger shape at most twice the smaller. Counts are scaled
/// by 1,000 so the gate line keeps three decimals as integers.
fn flat(how: &str, name: &str, unit: &str, (n, m): (u64, u64), small: f64, large: f64) -> bool {
    let pass = large <= 2.0 * small.max(0.001);
    println!(
        "{}",
        crate::scale::gate(
            format!("endpoint {how}"),
            name,
            unit,
            (n, m),
            (
                (small * 1_000.0).round() as u64,
                (large * 1_000.0).round() as u64
            ),
            "<= 2x",
            pass,
        )
    );
    pass
}

fn held(how: &str, name: &str, pass: bool) -> bool {
    println!(
        "{}",
        crate::scale::gate(
            format!("endpoint {how}"),
            name,
            "pass",
            (1, 1),
            (u64::from(pass), u64::from(pass)),
            "= 1",
            pass
        )
    );
    pass
}

/// One memory line: reported, never gated (`docs/engineering/size.yaml`).
fn memory(item: &str, fields: &[(&str, f64)]) {
    let fields: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("\"{name}\":{value:.0}"))
        .collect();
    println!("memory {{\"item\":\"{item}\",{}}}", fields.join(","));
}

/// Live bytes a link at 8 and 80 links: open and idle, after `10n` frames, and what the round left
/// once its links ended.
fn links(how: &str, rows: &[Row]) {
    for (row, links) in rows.iter().skip(1).zip([8, 80]) {
        memory(
            &format!("{how} link, {links} links"),
            &[
                ("idle", row.idle),
                ("after10kFrames", row.held),
                ("retainedAfterEnd", row.retained),
            ],
        );
    }
}

/// An idle endpoint's bytes: what building it left, and what its relay socket adds once ready.
fn idle(item: &str, under: &Under, at: &Snapshot) {
    let (endpoint, net) = under.built;
    memory(
        item,
        &[
            ("endpoint", endpoint as f64),
            ("sockets", net as f64),
            ("relay", at.live as f64 - (endpoint + net) as f64),
            ("live", at.live as f64),
        ],
    );
}

fn laws(how: &str, rows: &[Row]) -> bool {
    let [n, m, wide] = rows else {
        return false;
    };
    let mut pass = true;
    for (name, unit, pick) in [
        (
            "allocations a frame, n to 10n frames",
            "milli-allocations",
            (|row: &Row| row.allocations) as fn(&Row) -> f64,
        ),
        (
            "instructions a frame, n to 10n frames",
            "milli-instructions",
            |row: &Row| row.instructions,
        ),
        (
            "bytes copied a frame, n to 10n frames",
            "milli-bytes",
            |row: &Row| row.copied,
        ),
    ] {
        pass &= flat(how, name, unit, (N as u64, 10 * N as u64), pick(n), pick(m));
    }
    for (name, unit, pick) in [
        (
            "allocations a frame, 8 to 80 links",
            "milli-allocations",
            (|row: &Row| row.allocations) as fn(&Row) -> f64,
        ),
        (
            "instructions a frame, 8 to 80 links",
            "milli-instructions",
            |row: &Row| row.instructions,
        ),
        (
            "bytes copied a frame, 8 to 80 links",
            "milli-bytes",
            |row: &Row| row.copied,
        ),
    ] {
        pass &= flat(how, name, unit, (8, 80), pick(m), pick(wide));
    }
    pass
}

/// The vendored endpoint dials a stock one: directly, then through the relay with no address,
/// where a NAT traversal round must lift the link to a direct path.
fn dial(relay: &str, root: Option<&str>, how: &str) -> bool {
    let roots = root.map(|root| vec![stock::unhex(root)]);
    let under = Under::open(Some(relay), roots);
    under.wait(Want {
        relayed: true,
        ..Want::default()
    });
    let mut target = Process::spawn(&["target", relay, root.unwrap_or_default()]);
    let ready = target.line();
    let [_, key, port] = ready.split(' ').collect::<Vec<_>>()[..] else {
        panic!("target: {ready}");
    };
    let key = Key(stock::unhex(key).try_into().expect("key"));
    let port: u16 = port.parse().expect("port");
    under.give(Order::Echo(false));
    let mut pass = true;
    for (shape, direct) in [("direct", true), ("relay-first", false)] {
        under.give(Order::Peak);
        let base = under.now();
        let link = under.dial(Addr {
            key,
            direct: if direct {
                vec![([127, 0, 0, 1], port).into()]
            } else {
                Vec::new()
            },
            relay: true,
        });
        let opened = under.wait(Want {
            opened: base.counts.opened + 1,
            ..Want::default()
        });
        memory(
            &format!("{how} dial, {shape}"),
            &[
                ("handshakePeak", opened.peak as f64 - base.live as f64),
                ("openLink", opened.live as f64 - base.live as f64),
            ],
        );
        let mut frame = (SIZE as u16).to_be_bytes().to_vec();
        frame.extend_from_slice(&[7u8; SIZE]);
        under.give(Order::Send { link, bytes: frame });
        let echoed = under.wait(Want {
            frames: base.frames + 1,
            direct: base.counts.direct + u64::from(!direct),
            ..Want::default()
        });
        println!(
            "{{\"dial\":\"{how} {shape}\",\"udpIn\":{},\"udpOut\":{},\"relayIn\":{},\"relayOut\":{},\"rounds\":{},\"direct\":{}}}",
            echoed.counts.datagrams_in
                - base.counts.datagrams_in
                - (echoed.counts.relay_in - base.counts.relay_in),
            echoed.counts.datagrams_out
                - base.counts.datagrams_out
                - (echoed.counts.relay_out - base.counts.relay_out),
            echoed.counts.relay_in - base.counts.relay_in,
            echoed.counts.relay_out - base.counts.relay_out,
            echoed.counts.rounds - base.counts.rounds,
            echoed.counts.direct - base.counts.direct,
        );
        pass &= held(
            how,
            &format!("dial a stock endpoint, {shape}, echoed"),
            echoed.frames > base.frames,
        );
        if !direct {
            pass &= held(
                how,
                "relay-first link lifted to a direct path",
                echoed.counts.direct > base.counts.direct,
            );
        }
    }
    target.end();
    pass
}

/// `hold [links]`: `links` stock peers open and idle on a direct endpoint, held until a line on
/// stdin, so a heap tool can attribute what the links hold (`held <pid> <live bytes a link>`).
fn hold(links: usize) {
    let under = Under::open(None, None);
    let base = under.now();
    let (links_text, port_text) = (links.to_string(), under.port.to_string());
    let key = stock::hex(&under.key.0);
    let size = SIZE.to_string();
    let mut peer = Process::spawn(&[
        "peer",
        "direct",
        &links_text,
        &links_text,
        &size,
        &key,
        &port_text,
    ]);
    assert_eq!(peer.line(), "ready");
    let ready = under.wait(Want {
        frames: base.frames + links as u64,
        opened: base.counts.opened + links as u64,
        ..Want::default()
    });
    println!(
        "held {} {:.0}",
        std::process::id(),
        (ready.live as f64 - base.live as f64) / links as f64
    );
    std::io::stdin()
        .lock()
        .read_line(&mut String::new())
        .expect("stdin");
    peer.say("go");
    assert_eq!(peer.line(), "done");
    peer.end();
}

fn gate(rounds: usize) -> ExitCode {
    let mut relays = Process::spawn(&["relay"]);
    let ready = relays.line();
    let [_, plain, secure, cert, gated] = ready.split(' ').collect::<Vec<_>>()[..] else {
        panic!("relay: {ready}");
    };
    let (plain, secure, cert, gated) = (
        plain.to_owned(),
        secure.to_owned(),
        cert.to_owned(),
        gated.to_owned(),
    );
    let mut pass = trace::trace();

    memory(
        "noq connection struct",
        &[("bytes", size_of::<noq_proto::Connection>() as f64)],
    );
    let direct = Under::open(None, None);
    idle("idle endpoint, direct", &direct, &direct.now());
    let rows = matrix(&direct, "direct", "", rounds);
    pass &= laws("direct", &rows);
    links("direct", &rows);

    let relayed = Under::open(Some(&plain), None);
    let ready = relayed.wait(Want {
        relayed: true,
        ..Want::default()
    });
    idle("idle endpoint, plain relay", &relayed, &ready);
    let rows = matrix(&relayed, "relay", &plain, rounds);
    pass &= laws("relay", &rows);
    links("relay", &rows);

    pass &= dial(&plain, None, "plain relay");

    let secured = Under::open(Some(&secure), Some(vec![stock::unhex(&cert)]));
    let seen = secured.wait(Want {
        relayed: true,
        reflexive: true,
        ..Want::default()
    });
    idle(
        "idle endpoint, tls relay and address discovery",
        &secured,
        &seen,
    );
    println!(
        "{{\"tls\":\"{secure}\",\"relayed\":{},\"reflexive\":\"{}\",\"down\":\"{:?}\"}}",
        seen.relayed,
        seen.reflexive
            .map_or_else(String::new, |addr| addr.to_string()),
        seen.down,
    );
    pass &= held(
        "tls relay",
        "handshake over TLS reached the relay",
        seen.relayed,
    );
    pass &= held(
        "tls relay",
        "address discovery observed this socket's port",
        seen.reflexive
            .is_some_and(|addr| addr.port() == secured.port),
    );
    pass &= dial(&secure, Some(&cert), "tls relay");

    let admitted = Under::admitted(Some(&gated), Some(stock::TOKEN), None);
    let seen = admitted.wait(Want {
        relayed: true,
        ..Want::default()
    });
    pass &= held(
        "gated relay",
        "a bearer token admitted by a stock relay's access control",
        seen.relayed,
    );
    let refused = Under::open(Some(&gated), None);
    let seen = refused.wait(Want {
        down: true,
        ..Want::default()
    });
    pass &= held(
        "gated relay",
        "no token denied by a stock relay's access control",
        seen.down == Some(Down::Denied) && !seen.relayed,
    );
    relays.end();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
