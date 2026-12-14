//! `queued <pack> [dir]`: how long a device mutation waits behind the store's maintenance, over the
//! real kernel. An offline device sets one note's plain text whole `CALLS` times, 4 KiB a call, so
//! its log passes the backlog and folds and merges run. Each call is handed to the core in a turn
//! of its own, which runs at most one maintenance step (docs/spec/storage/maintenance.md, Unit),
//! under two hosts: `paused`, which runs the core until it idles before the next call, as an
//! author who stops; and `typing`, which hands the next call in the next turn while the core is
//! still busy, so the steps owed share the calls' turns and a commit past the room pays at once
//! (Backpressure). For the turn that settles each call: its wall ns, its allocations and the bytes
//! it wrote to segments and the chars it walked to find a byte offset in a held text's piece, p50,
//! p99, p999 and max, apart for turns that wrote segments and those that did not; and how many calls
//! settled after their own turn. Then the slowest turns of each, beside the mean turn: the
//! store phases each spent its own time in (`lsm::counted::PHASES`, `storage::PHASES`), the
//! syncs and the bytes each file class took, so a tail names the event it paid for.
//!
//! `queued <pack> <socket> [dir]` runs `ONLINE` of the same calls online, into a note the device holds by a
//! hosted `notes:whole` watch on the bench application's deployment in process (`heavy.rs`), so
//! the turns also carry the driver's pushes, the deployment's answers and the watch's updates.
//! Each deployment frame is handed in a turn of its own: `paused online` hands every frame and
//! idles before the next call; `typing online` hands one frame between calls, as frames arrive
//! while the author types. The frame turns are reported beside the call turns, by the frame's
//! type, since a call handed meanwhile waits behind them. Wall ns, allocations and bytes count
//! only the core's turn, never the deployment's exchange.
//!
//! A `Transition` frame lands the watched note's new text, `BYTES` chars each call: the most any
//! such turn allocates, the most keys it compares finding cells in the held view
//! (`storage::held::LOOKED`), and the most pieces of the view it writes (`storage::held::WROTE`),
//! the gaps of the text it replaced leaving with them once every client passed it, are each gated
//! below one a landed char, for a landing's work is a run's, a chunk's or a piece's, each holding
//! many chars, never a char's (docs/spec/principles.yaml, Cost).

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use binding::{CallKind, CoreInput};
use lsm::counted::Class;
use value::{Object, Value};

use super::answered::held;
use super::device::{Driven, request};
use super::heavy::Socket;
use crate::HEAP;

const CALLS: usize = 6_000;
const BYTES: usize = 4096;
/// The calls online, fewer than offline: the deployment in process keeps every version it wrote.
const ONLINE: usize = 2_000;

/// One turn: wall ns, allocations, segment bytes written, chars walked to find a byte offset in a
/// held text's piece (`storage::held::WALKED`), keys compared finding cells in a held view
/// (`storage::held::LOOKED`), pieces of a held view written (`storage::held::WROTE`), and what it
/// spent them on.
struct Turn {
    counts: [u64; 6],
    why: Why,
}

impl std::ops::Index<usize> for Turn {
    type Output = u64;

    fn index(&self, at: usize) -> &u64 {
        &self.counts[at]
    }
}

/// A turn's own ns in each store phase, its syncs and orders (an order is the barrier a
/// freeze takes on the journal, docs/spec/storage/outbox.md, Order), and the bytes each file
/// class took.
struct Why {
    phases: Vec<(&'static str, u64)>,
    /// The process's page faults, minor and major, from `/proc/self/stat`.
    faults: u64,
    /// The thread's ns on a CPU and waiting for one, from `/proc/thread-self/schedstat`: a turn's
    /// wall beyond the two is time it was blocked.
    ran: [u64; 2],
    syncs: u64,
    orders: u64,
    bytes: [u64; Class::ALL.len()],
}

/// The phase hooks' clock: each open phase's label, start and its children's ns, and the turn's
/// own ns a label.
mod clock {
    use std::cell::RefCell;
    use std::time::Instant;

    thread_local! {
        static OPEN: RefCell<Vec<(&'static str, Instant, u64)>> = RefCell::new(Vec::with_capacity(64));
        static SPENT: RefCell<Vec<(&'static str, u64)>> = RefCell::new(Vec::with_capacity(64));
    }

    pub(super) fn enter(label: &'static str) {
        OPEN.with(|open| open.borrow_mut().push((label, Instant::now(), 0)));
    }

    pub(super) fn leave() {
        let Some((label, began, inner)) = OPEN.with(|open| open.borrow_mut().pop()) else {
            return;
        };
        let ns = u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
        OPEN.with(|open| {
            if let Some(parent) = open.borrow_mut().last_mut() {
                parent.2 += ns;
            }
        });
        SPENT.with(|spent| {
            let mut spent = spent.borrow_mut();
            let own = ns.saturating_sub(inner);
            match spent.iter_mut().find(|(each, _)| *each == label) {
                Some((_, total)) => *total += own,
                None => spent.push((label, own)),
            }
        });
    }

    pub(super) fn installed() {
        storage::PHASES.get_or_init(|| (enter, leave));
        lsm::counted::PHASES.get_or_init(|| (enter, leave));
    }

    pub(super) fn taken() -> Vec<(&'static str, u64)> {
        SPENT.with(|spent| std::mem::take(&mut *spent.borrow_mut()))
    }
}

fn segments() -> u64 {
    let at = Class::ALL
        .iter()
        .position(|class| *class == Class::Segment)
        .unwrap_or(0);
    storage::FILES.read().get(at).map_or(0, |tally| tally.bytes)
}

fn walked() -> u64 {
    storage::held::WALKED.load(std::sync::atomic::Ordering::Relaxed)
}

fn looked() -> u64 {
    storage::held::LOOKED.load(std::sync::atomic::Ordering::Relaxed)
}

fn wrote() -> u64 {
    storage::held::WROTE.load(std::sync::atomic::Ordering::Relaxed)
}

/// The process's minor and major page faults so far, where the host reports them.
fn faults() -> u64 {
    std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|stat| {
            let fields: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
            Some(fields.get(7)?.parse::<u64>().ok()? + fields.get(9)?.parse::<u64>().ok()?)
        })
        .unwrap_or(0)
}

/// The thread's ns on a CPU and waiting in the run queue so far, where the host reports them.
fn ran() -> [u64; 2] {
    let stat = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap_or_default();
    let mut fields = stat
        .split_whitespace()
        .map(|field| field.parse::<u64>().unwrap_or(0));
    [fields.next().unwrap_or(0), fields.next().unwrap_or(0)]
}

fn turn(driven: &mut Driven, inputs: Vec<CoreInput>) -> Result<(Turn, bool), String> {
    let (before, chars, keys, pieces) = (segments(), walked(), looked(), wrote());
    let files = storage::FILES.read();
    let faulted = faults();
    let started = ran();
    drop(clock::taken());
    let began = Instant::now();
    let (usage, busy) = HEAP.measure(|| driven.once(inputs));
    let ns = u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
    let after = storage::FILES.read();
    let mut phases = clock::taken();
    phases.sort_unstable_by_key(|(_, ns)| std::cmp::Reverse(*ns));
    let why = Why {
        phases,
        faults: faults() - faulted,
        ran: {
            let ended = ran();
            [ended[0] - started[0], ended[1] - started[1]]
        },
        syncs: after
            .iter()
            .zip(files.iter())
            .map(|(after, before)| after.syncs - before.syncs)
            .sum(),
        orders: after
            .iter()
            .zip(files.iter())
            .map(|(after, before)| after.orders - before.orders)
            .sum(),
        bytes: std::array::from_fn(|at| after[at].bytes - files[at].bytes),
    };
    Ok((
        Turn {
            counts: [
                ns,
                usage.blocks,
                segments() - before,
                walked() - chars,
                looked() - keys,
                wrote() - pieces,
            ],
            why,
        },
        busy?,
    ))
}

fn set(id: &Value, at: usize) -> Value {
    let mut args = Object::new();
    args.insert("id", id.clone());
    let fill = char::from(b'a' + u8::try_from(at % 26).unwrap_or(0));
    args.insert("plain", Value::String(fill.to_string().repeat(BYTES)));
    Value::Object(args)
}

/// The call turns, the frame turns by the frame's type, the calls that settled late, and the
/// outbox's file end and live bytes once the run ends.
type Online = (Vec<Turn>, Vec<(String, Turn)>, u64, (u64, u64));

fn kind(input: Option<&CoreInput>) -> String {
    match input {
        Some(CoreInput::Frame { text, .. }) => text
            .strip_prefix(r#"{"type":""#)
            .and_then(|rest| rest.split('"').next())
            .unwrap_or("frame")
            .to_owned(),
        Some(_) => "socket".to_owned(),
        None => "none".to_owned(),
    }
}

fn frame(
    driven: &mut Driven,
    socket: &mut Socket,
    frames: &mut Vec<(String, Turn)>,
) -> Result<bool, String> {
    let Some(input) = socket.next(driven)? else {
        return Ok(false);
    };
    let label = kind(input.first());
    let (counted, _) = turn(driven, input)?;
    frames.push((label, counted));
    Ok(true)
}

fn online(pack: &str, program: &str, dir: &Path, paused: bool) -> Result<Online, String> {
    let name = if paused {
        "queued-paused-online"
    } else {
        "queued-typing-online"
    };
    let mut driven = Driven::opened(pack, &dir.join(name), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Online, String> {
        let id = Value::String(held(&mut driven, &mut socket)?);
        let (mut calls, mut frames, mut waited) = (Vec::with_capacity(ONLINE), Vec::new(), 0);
        for at in 0..ONLINE {
            let call = driven.next_call();
            let input = CoreInput::Call {
                call,
                request: request(CallKind::Mutation, "notes:set", &set(&id, at)),
            };
            let (counted, _) = turn(&mut driven, vec![input])?;
            calls.push(counted);
            if driven.settled(call).is_none() {
                waited += 1;
            }
            if paused {
                loop {
                    if !frame(&mut driven, &mut socket, &mut frames)? {
                        driven.drive(Vec::new())?;
                        if driven.wire.is_empty() {
                            break;
                        }
                    }
                }
            } else {
                frame(&mut driven, &mut socket, &mut frames)?;
            }
        }
        socket.answer(&mut driven)?;
        Ok((calls, frames, waited, driven.core.outbox_span()))
    })();
    socket.close();
    ran
}

fn queued(pack: &str, dir: &Path, paused: bool) -> Result<(Vec<Turn>, u64), String> {
    let name = if paused {
        "queued-paused"
    } else {
        "queued-typing"
    };
    let mut driven = Driven::open(pack, &dir.join(name))?;
    let id = driven.note()?;
    let mut turns = Vec::with_capacity(CALLS);
    let mut waited = 0;
    for at in 0..CALLS {
        let call = driven.next_call();
        let input = CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "notes:set", &set(&id, at)),
        };
        let (counted, busy) = turn(&mut driven, vec![input])?;
        turns.push(counted);
        if driven.settled(call).is_none() {
            waited += 1;
        }
        if busy && paused {
            driven.drive(Vec::new())?;
        }
    }
    driven.drive(Vec::new())?;
    Ok((turns, waited))
}

fn split(label: &str, turns: &[&Turn]) {
    let (wrote, buffered): (Vec<&Turn>, Vec<&Turn>) = turns.iter().partition(|turn| turn[2] > 0);
    print(&format!("{label} turn"), turns);
    print(&format!("{label} wrote segments"), &wrote);
    print(&format!("{label} wrote none"), &buffered);
    slowest(label, turns);
}

/// docs/spec/storage/outbox.md, Compact: one is due once dead bytes match live ones and a reserve,
/// and the file grows by at most the live bytes again while it runs.
fn compacted(host: &str, end: u64, live: u64) -> bool {
    let room = live.max(storage::RESERVE as u64);
    let held = live <= end && end <= storage::FRAMES as u64 + 4 * room;
    println!(
        "{}",
        super::gate(
            "Queued",
            &format!("{host}: the outbox file's end once the run ends, over its live bytes"),
            "bytes",
            (live, live),
            (end, end),
            "live <= end <= 4x the live bytes or a reserve",
            held,
        )
    );
    held
}

fn ms(ns: u64) -> String {
    #[expect(clippy::cast_precision_loss, reason = "a turn's ns are far below 2^52")]
    let ms = ns as f64 / 1e6;
    format!("{ms:.2} ms")
}

/// The three slowest turns beside the mean turn and the middle fifth's mean turn (the turns
/// ranked between p40 and p60 by wall), each by the phases it spent its own time in.
fn slowest(label: &str, turns: &[&Turn]) {
    mean(&format!("{label} mean turn"), turns);
    let mut ranked: Vec<&Turn> = turns.to_vec();
    ranked.sort_unstable_by_key(|turn| turn[0]);
    let n = ranked.len();
    println!(
        "queued {label} middle walls: {}",
        [30, 35, 40, 45, 50, 55, 60, 65, 70]
            .iter()
            .filter_map(|percent| ranked
                .get(n * percent / 100)
                .map(|turn| format!("p{percent} {}", ms(turn[0]))))
            .collect::<Vec<_>>()
            .join(", ")
    );
    mean(
        &format!("{label} middle turn (p40 to p60)"),
        &ranked[n * 2 / 5..n * 3 / 5],
    );
    ranked.reverse();
    for (rank, turn) in ranked.iter().take(3).enumerate() {
        let accounted: u64 = turn.why.phases.iter().map(|(_, ns)| ns).sum();
        println!(
            "queued {label} slowest #{}: {} wall, {} on a CPU, {} waiting for one, {} in no phase, {} allocations, {} page faults, {} syncs, {} orders, bytes {}; {}",
            rank + 1,
            ms(turn[0]),
            ms(turn.why.ran[0]),
            ms(turn.why.ran[1]),
            ms(turn[0].saturating_sub(accounted)),
            turn[1],
            turn.why.faults,
            turn.why.syncs,
            turn.why.orders,
            ["log", "manifest", "segment", "arena", "outbox", "kept"]
                .iter()
                .zip(turn.why.bytes)
                .filter(|(_, bytes)| *bytes > 0)
                .map(|(class, bytes)| format!("{class} {bytes}"))
                .collect::<Vec<_>>()
                .join(" "),
            turn.why
                .phases
                .iter()
                .take(5)
                .map(|(phase, ns)| format!("{phase} {}", ms(*ns)))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

/// The mean of `turns`: wall, CPU, time in no phase, syncs, orders and the six phases most
/// spent in.
fn mean(label: &str, turns: &[&Turn]) {
    let n = turns.len().max(1) as u64;
    let mut phases: Vec<(&'static str, u64)> = Vec::new();
    for turn in turns {
        for (phase, ns) in &turn.why.phases {
            match phases.iter_mut().find(|(each, _)| each == phase) {
                Some((_, total)) => *total += ns,
                None => phases.push((phase, *ns)),
            }
        }
    }
    phases.sort_unstable_by_key(|(_, ns)| std::cmp::Reverse(*ns));
    let wall = turns.iter().map(|turn| turn[0]).sum::<u64>();
    let ran = turns.iter().map(|turn| turn.why.ran[0]).sum::<u64>();
    let accounted = phases.iter().map(|(_, ns)| ns).sum::<u64>();
    let syncs = turns.iter().map(|turn| turn.why.syncs).sum::<u64>();
    let orders = turns.iter().map(|turn| turn.why.orders).sum::<u64>();
    println!(
        "queued {label}: {} wall, {} on a CPU, {} in no phase, {syncs} syncs and {orders} orders over {n} turns; {}",
        ms(wall / n),
        ms(ran / n),
        ms(wall.saturating_sub(accounted) / n),
        phases
            .iter()
            .take(6)
            .map(|(phase, ns)| format!("{phase} {}", ms(ns / n)))
            .collect::<Vec<_>>()
            .join(", ")
    );
}

fn print(label: &str, turns: &[&Turn]) {
    for (at, counter) in [
        "wall ns",
        "allocations",
        "segment bytes",
        "chars walked",
        "keys compared",
        "pieces written",
    ]
    .iter()
    .enumerate()
    {
        let mut values: Vec<u64> = turns.iter().map(|turn| turn[at]).collect();
        values.sort_unstable();
        let n = values.len();
        let q = |per_mille: usize| {
            values
                .get((n * per_mille / 1000).min(n.saturating_sub(1)))
                .copied()
                .unwrap_or(0)
        };
        println!(
            "queued {label} {counter}: p50 {} p99 {} p999 {} max {} over {n}",
            q(500),
            q(990),
            q(999),
            values.last().copied().unwrap_or(0),
        );
    }
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    clock::installed();
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale queued <pack> [socket.mjs] [dir]");
        return ExitCode::FAILURE;
    };
    let program = args.get(1).filter(|arg| {
        Path::new(arg)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mjs"))
    });
    let dir = args.get(1 + usize::from(program.is_some())).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        std::path::PathBuf::from,
    );
    for (paused, host) in [(true, "paused"), (false, "typing")] {
        match queued(pack, &dir, paused) {
            Ok((turns, waited)) => {
                split(
                    &format!("{host} settling"),
                    &turns.iter().collect::<Vec<_>>(),
                );
                println!("queued {host}: {waited} of {CALLS} calls settled after their turn");
            }
            Err(error) => {
                eprintln!("queued {host}: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(program) = program else {
        return ExitCode::SUCCESS;
    };
    let mut pass = true;
    for (paused, host) in [(true, "paused online"), (false, "typing online")] {
        match online(pack, program, &dir, paused) {
            Ok((calls, frames, waited, (end, live))) => {
                split(&format!("{host} call"), &calls.iter().collect::<Vec<_>>());
                split(
                    &format!("{host} frame"),
                    &frames.iter().map(|(_, turn)| turn).collect::<Vec<_>>(),
                );
                let mut kinds: Vec<&str> = frames.iter().map(|(kind, _)| kind.as_str()).collect();
                kinds.sort_unstable();
                kinds.dedup();
                for kind in kinds {
                    let of: Vec<&Turn> = frames
                        .iter()
                        .filter(|(each, _)| each == kind)
                        .map(|(_, turn)| turn)
                        .collect();
                    split(&format!("{host} {kind}"), &of);
                }
                let chars = BYTES as u64;
                for (at, unit, what) in [
                    (1, "allocations", "allocations"),
                    (4, "keys", "keys compared finding cells in the held view"),
                    (5, "pieces", "pieces of the held view written"),
                ] {
                    let landed = frames
                        .iter()
                        .filter(|(kind, _)| kind == "Transition")
                        .map(|(_, turn)| turn[at])
                        .max()
                        .unwrap_or(0);
                    let held = landed < chars;
                    pass &= held;
                    println!(
                        "{}",
                        super::gate(
                            "Queued",
                            &format!(
                                "{host}: the most {what} a Transition turn landing a whole note makes, below one a landed char"
                            ),
                            unit,
                            (chars, chars),
                            (landed, landed),
                            "< 1 a landed char",
                            held,
                        )
                    );
                }
                pass &= compacted(host, end, live);
                println!("queued {host}: {waited} of {ONLINE} calls settled after their turn");
            }
            Err(error) => {
                eprintln!("queued {host}: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
