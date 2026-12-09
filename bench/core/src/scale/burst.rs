//! `burst <pack> <socket> [dir]`: keystrokes typed online into one held text (`notes:edit`) while
//! `n`, then `10n`, keystrokes typed offline drain to the bench application's deployment in process
//! (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`), one deployment frame handed between
//! keystrokes as a socket's messages arrive apart. A device mutation resolves at its commit
//! (docs/spec/mutations/settlement.yaml): each keystroke settles in the turn that takes it, with
//! no frame of the deployment's awaited, and the store work of that turn does not grow with the
//! backlog.

use std::path::Path;
use std::process::ExitCode;

use bench_trace::{flat, none};
use binding::{CallKind, CoreInput};
use value::{Object, Value};

use super::answered::held;
use super::device::{Driven, request};
use super::heavy::Socket;

/// Past the records one call carries (docs/spec/sync/push.yaml, Carried), so the call that drains
/// first is full at both backlogs and the largest drain turn differs only by the backlog.
const N: u64 = 100;
/// The keystrokes typed while the backlog drains.
const TYPED: u32 = 50;
/// The turns a keystroke may wait before the gate calls it stuck.
const TURNS: u32 = 10_000;

fn edit(id: &str) -> Value {
    let mut object = Object::new();
    for (key, value) in [
        ("id", Value::String(id.to_owned())),
        ("pos", Value::Float64(0.0)),
        ("remove", Value::Float64(0.0)),
        ("text", Value::String("z".to_owned())),
        ("plain", Value::Boolean(true)),
    ] {
        object.insert(key, value);
    }
    Value::Object(object)
}

/// What the keystrokes typed online waited on before each settled.
#[derive(Default)]
struct Waits {
    /// The turns after the one that took it, per keystroke, summed and the most.
    turns: u64,
    most_turns: u64,
    /// The deployment's frames handed before it settled, summed and the most.
    frames: u64,
    most_frames: u64,
    /// The store's point reads and writes in the turns up to its settlement, summed and the most.
    touched: u64,
    most_touched: u64,
    /// The keystrokes that settled in the turn that took them.
    prompt: u64,
    /// The store's point reads and writes of the largest deployment frame's turns between
    /// keystrokes, which a keystroke given meanwhile waits behind, and their wall time (a footnote).
    drain: u64,
    drain_micros: u128,
}

fn burst(pack: &str, program: &str, dir: &Path, backlog: u64) -> Result<Waits, String> {
    let mut driven = Driven::opened(pack, &dir.join(backlog.to_string()), true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Waits, String> {
        let id = held(&mut driven, &mut socket)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        for _ in 0..backlog {
            driven.call(CallKind::Mutation, "notes:edit", &edit(&id))?;
        }
        driven.drive(vec![CoreInput::Network { online: true }])?;
        let mut waits = Waits::default();
        for _ in 0..TYPED {
            let call = driven.next_call();
            let mut inputs = vec![CoreInput::Call {
                call,
                request: request(CallKind::Mutation, "notes:edit", &edit(&id)),
            }];
            let (mut turns, mut frames, mut touched_sum) = (0_u64, 0_u64, 0_u64);
            let settled = loop {
                let mut busy = Ok(false);
                let mut given = Some(std::mem::take(&mut inputs));
                let keyspaces = storage::touched(&mut || {
                    busy = driven.once(given.take().unwrap_or_default());
                    Ok(())
                })
                .map_err(|error| error.to_string())?;
                touched_sum += keyspaces
                    .values()
                    .map(|[reads, writes]| reads + writes)
                    .sum::<u64>();
                let busy = busy?;
                if let Some(answer) = driven.settled(call) {
                    break answer;
                }
                turns += 1;
                if turns > u64::from(TURNS) {
                    return Err(format!("keystroke {call} never settled"));
                }
                if !busy {
                    if !socket.framed(&mut driven)? {
                        return Err(format!("keystroke {call} waits on nothing left to come"));
                    }
                    frames += 1;
                }
            };
            if !matches!(settled, binding::CoreAnswer::Returned { .. }) {
                return Err(format!("keystroke {call} did not return"));
            }
            waits.prompt += u64::from(turns == 0);
            waits.turns += turns;
            waits.most_turns = waits.most_turns.max(turns);
            waits.frames += frames;
            waits.most_frames = waits.most_frames.max(frames);
            waits.touched += touched_sum;
            waits.most_touched = waits.most_touched.max(touched_sum);
            let began = std::time::Instant::now();
            let mut handed = Ok(false);
            let keyspaces = storage::touched(&mut || {
                handed = socket.framed(&mut driven);
                Ok(())
            })
            .map_err(|error| error.to_string())?;
            handed?;
            waits.drain_micros = waits.drain_micros.max(began.elapsed().as_micros());
            waits.drain = waits.drain.max(
                keyspaces
                    .values()
                    .map(|[reads, writes]| reads + writes)
                    .sum::<u64>(),
            );
        }
        socket.answer(&mut driven)?;
        Ok(waits)
    })();
    socket.close();
    drop(driven);
    ran
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale burst <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/burst"),
        std::path::PathBuf::from,
    );
    let sizes = [N, 10 * N].map(|backlog| burst(pack, program, &dir, backlog));
    std::fs::remove_dir_all(&dir).ok();
    let [Ok(small), Ok(large)] = sizes else {
        for error in sizes.into_iter().filter_map(Result::err) {
            eprintln!("burst: {error}");
        }
        return ExitCode::FAILURE;
    };
    for (backlog, waits) in [(N, &small), (10 * N, &large)] {
        println!(
            "burst {}",
            serde_json::json!({
                "backlog": backlog,
                "typed": TYPED,
                "prompt": waits.prompt,
                "turns": waits.turns,
                "mostTurns": waits.most_turns,
                "frames": waits.frames,
                "mostFrames": waits.most_frames,
                "touched": waits.touched,
                "mostTouched": waits.most_touched,
                "drain": waits.drain,
                "drainMicros": waits.drain_micros,
            })
        );
    }
    let item = "core keystroke burst";
    let pass = [
        none(
            item,
            "turns a keystroke typed while a backlog drains waits past its own",
            "turns",
            N,
            small.turns,
            large.turns,
        ),
        none(
            item,
            "deployment frames a keystroke typed while a backlog drains waits on",
            "frames",
            N,
            small.frames,
            large.frames,
        ),
        flat(
            item,
            "store reads and writes before a keystroke typed while a backlog drains settles",
            "keys",
            N,
            small.most_touched,
            large.most_touched,
        ),
        flat(
            item,
            "store reads and writes of the largest drain turn between keystrokes",
            "keys",
            N,
            small.drain,
            large.drain,
        ),
    ];
    if pass.iter().all(|pass| *pass) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
