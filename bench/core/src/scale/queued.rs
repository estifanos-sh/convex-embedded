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
//! settled after their own turn.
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
/// (`storage::held::LOOKED`), pieces of a held view written (`storage::held::WROTE`).
type Turn = [u64; 6];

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

fn turn(driven: &mut Driven, inputs: Vec<CoreInput>) -> Result<(Turn, bool), String> {
    let (before, chars, keys, pieces) = (segments(), walked(), looked(), wrote());
    let began = Instant::now();
    let (usage, busy) = HEAP.measure(|| driven.once(inputs));
    let ns = u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
    Ok((
        [
            ns,
            usage.blocks,
            segments() - before,
            walked() - chars,
            looked() - keys,
            wrote() - pieces,
        ],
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

/// The call turns, the frame turns by the frame's type, and the calls that settled late.
type Online = (Vec<Turn>, Vec<(String, Turn)>, u64);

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
        Ok((calls, frames, waited))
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
            Ok((calls, frames, waited)) => {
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
