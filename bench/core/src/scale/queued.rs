//! `queued <pack> [dir]`: how long a device mutation waits behind the store's maintenance, over the
//! real kernel. An offline device sets one note's plain text whole `CALLS` times, 4 KiB a call, so
//! its log passes the backlog and folds and merges run. Each call is handed to the core in a turn
//! of its own, which runs at most one maintenance step (docs/spec/storage/maintenance.md, Unit),
//! under two hosts: `paused`, which runs the core until it idles before the next call, as an
//! author who stops; and `typing`, which hands the next call in the next turn while the core is
//! still busy, so the steps owed share the calls' turns and a commit past the room pays at once
//! (Backpressure). For the turn that settles each call: its wall ns, its allocations and the bytes
//! it wrote to segments, p50, p99, p999 and max, apart for turns that wrote segments and those that
//! did not; and how many calls settled after their own turn.

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use binding::{CallKind, CoreInput};
use lsm::counted::Class;
use value::{Object, Value};

use super::device::{Driven, request};
use crate::HEAP;

const CALLS: usize = 6_000;
const BYTES: usize = 4096;

/// One settling turn: wall ns, allocations, segment bytes written.
type Turn = [u64; 3];

fn segments() -> u64 {
    let at = Class::ALL
        .iter()
        .position(|class| *class == Class::Segment)
        .unwrap_or(0);
    storage::FILES.read().get(at).map_or(0, |tally| tally.bytes)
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
        let mut args = Object::new();
        args.insert("id", id.clone());
        let fill = char::from(b'a' + u8::try_from(at % 26).unwrap_or(0));
        args.insert("plain", Value::String(fill.to_string().repeat(BYTES)));
        let call = driven.next_call();
        let input = CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "notes:set", &Value::Object(args)),
        };
        let before = segments();
        let began = Instant::now();
        let (usage, busy) = HEAP.measure(|| driven.once(vec![input]));
        let ns = u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let busy = busy?;
        turns.push([ns, usage.blocks, segments() - before]);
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

fn print(label: &str, turns: &[&Turn]) {
    for (at, counter) in ["wall ns", "allocations", "segment bytes"]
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
        eprintln!("usage: bench-core scale queued <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-harness"),
        std::path::PathBuf::from,
    );
    for (paused, host) in [(true, "paused"), (false, "typing")] {
        match queued(pack, &dir, paused) {
            Ok((turns, waited)) => {
                let all: Vec<&Turn> = turns.iter().collect();
                let (wrote, buffered): (Vec<&Turn>, Vec<&Turn>) =
                    turns.iter().partition(|turn| turn[2] > 0);
                print(&format!("{host} settling turn"), &all);
                print(&format!("{host} wrote segments"), &wrote);
                print(&format!("{host} wrote none"), &buffered);
                println!("queued {host}: {waited} of {CALLS} calls settled after their turn");
            }
            Err(error) => {
                eprintln!("queued {host}: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}
