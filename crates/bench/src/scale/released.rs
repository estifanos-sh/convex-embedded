//! docs/spec/queries/watches.yaml, Landed, over the bench application's pack: two clients of one
//! store, neither with a token source yet, share one watch of a row (`fan.rs`), driven as `device`
//! drives the core. The store instance ends under the core as `Core::crash` ends it while an
//! action sleeps, so the watch owes its run for every turn until the reopened core runs it. Each
//! check counts what the core released, turn by turn:
//!
//! - `joined`: the second client joins the watch while it owes: the turns that handed it the
//!   watch's answer before the watch ran again.
//! - `committed`: the second client's mutation of the row, made as the reopened core first
//!   serves, the watch still owing: whether its settlement left before its client was handed the
//!   watch's answer holding the write.
//! - `closed`: the host closes while the ended instance stops, so no reopen follows: the commit
//!   held for the watch and the close, which never settle while anything waits.
//! - `refused`: the reopen fails (the store's directory unreadable), then the host closes; the
//!   exchange after the `ended` effect fails, as a host's core ends, and is counted beside.
//! - `clean`: a commit the watch owes a run for, a join, and a close in one exchange, the instance
//!   not ended.

use std::path::Path;

use binding::{
    CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Reply, Stand, WatchChange,
};
use value::{Object, Value};

use super::device::{request, watch_args, Driven};

const SLEEP: u32 = 50;

enum Seen {
    Settle(u32),
    Provider(u32, u32),
    Publish(u32),
    /// The exchange failed, which ends the core at a host.
    Failed,
}

struct Turned {
    busy: bool,
    wake: Option<f64>,
    seen: Vec<Seen>,
}

fn turn(driven: &mut Driven, inputs: Vec<CoreInput>) -> Result<Turned, String> {
    driven.step += 1;
    let reply = driven.core.run(super::device::now(driven.step), inputs);
    Reply::decode(&reply, &mut |input| {
        let busy = input.bool()?;
        let wake = if input.bool()? {
            Some(input.f64()?)
        } else {
            None
        };
        let mut seen = Vec::new();
        while !input.rest().is_empty() {
            match CoreEffect::decode(input)? {
                CoreEffect::Settle {
                    call,
                    answer: CoreAnswer::Provider { provider },
                } => seen.push(Seen::Provider(call, provider)),
                CoreEffect::Settle { call, .. } => seen.push(Seen::Settle(call)),
                CoreEffect::Publish { subscribers, .. } => {
                    seen.extend(subscribers.into_iter().map(Seen::Publish));
                }
                _ => {}
            }
        }
        Ok(Turned { busy, wake, seen })
    })
    .or_else(|_| {
        Ok(Turned {
            busy: false,
            wake: None,
            seen: vec![Seen::Failed],
        })
    })
}

/// Runs the core with `inputs`, then on until it idles at or past `ms` simulated milliseconds
/// from now, waking it at each instant it asks for before then; every turn's releases, in order.
fn settle(driven: &mut Driven, inputs: Vec<CoreInput>, ms: u32) -> Result<Vec<Vec<Seen>>, String> {
    let end = driven.step + ms;
    let mut turns = Vec::new();
    let mut inputs = inputs;
    for _ in 0..100_000 {
        let turned = turn(driven, std::mem::take(&mut inputs))?;
        turns.push(turned.seen);
        if turned.busy {
            continue;
        }
        if driven.step >= end {
            return Ok(turns);
        }
        let until = f64::from(end);
        let wake = turned.wake.map_or(until, |wake| wake.min(until));
        while f64::from(driven.step + 1) < wake {
            driven.step += 1;
        }
    }
    Err("the core never idled".to_owned())
}

fn watched(subscriber: u32, provider: u32) -> CoreInput<'static> {
    CoreInput::Watch {
        watch: subscriber,
        provider,
        request: request(
            CallKind::Query,
            "watch:window",
            &watch_args("r", &[("lo", 0.0), ("hi", 1.0)]),
        ),
        hosted: false,
    }
}

fn commit(call: u32) -> CoreInput<'static> {
    CoreInput::Commit {
        call,
        change: WatchChange {
            tables: vec!["watch".to_owned()],
            rows: Vec::new(),
        },
    }
}

fn bump(provider: u32, body: &str) -> CallRequest {
    let mut args = Object::new();
    args.insert("run", Value::String("r".to_owned()));
    args.insert("n", Value::Float64(0.0));
    args.insert("body", Value::String(body.to_owned()));
    let mut asked = request(CallKind::Mutation, "watch:bump", &Value::Object(args));
    asked.stand = Stand::Provider { provider };
    asked
}

/// A core whose one row of the run `r` the first of two arrived clients watches, an action
/// sleeping: the two clients' providers.
fn shared(driven: &mut Driven) -> Result<(u32, u32), String> {
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &watch_args("r", &[("count", 1.0), ("bytes", 8.0)]),
    )?;
    let (a, b) = (driven.next_call(), driven.next_call());
    let turns = settle(
        driven,
        vec![
            CoreInput::Arrive {
                call: a,
                hosted: false,
            },
            CoreInput::Arrive {
                call: b,
                hosted: false,
            },
        ],
        0,
    )?;
    let provider = |call: u32| {
        turns
            .iter()
            .flatten()
            .find_map(|seen| match seen {
                Seen::Provider(settled, provider) if *settled == call => Some(*provider),
                _ => None,
            })
            .ok_or_else(|| "a client never arrived".to_owned())
    };
    let (a, b) = (provider(a)?, provider(b)?);
    settle(driven, vec![watched(1, a)], 0)?;
    let mut args = Object::new();
    args.insert("ms", Value::Float64(f64::from(SLEEP)));
    let call = driven.next_call();
    settle(
        driven,
        vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Action,
                "local/linear:sleeper",
                &Value::Object(args),
            ),
        }],
        0,
    )
    .map(|_| ())?;
    Ok((a, b))
}

fn published(seen: &[Seen], subscriber: u32) -> bool {
    seen.iter()
        .any(|seen| matches!(seen, Seen::Publish(to) if *to == subscriber))
}

/// The calls of `calls` no turn settled, and the exchanges that failed.
fn unsettled(turns: &[Vec<Seen>], calls: &[u32]) -> (usize, usize) {
    let failed = turns
        .iter()
        .flatten()
        .filter(|seen| matches!(seen, Seen::Failed))
        .count();
    let left = calls.iter().filter(|call| !settled(turns, **call)).count();
    (left, failed)
}

fn settled(turns: &[Vec<Seen>], call: u32) -> bool {
    turns
        .iter()
        .flatten()
        .any(|seen| matches!(seen, Seen::Settle(settled) if *settled == call))
}

/// `joined` and `committed`: the turns that handed the joining client the watch's answer before
/// the watch ran again, and whether its mutation settled ahead of the answer holding it.
fn joined(pack: &str, path: &Path) -> Result<(usize, bool), String> {
    let mut driven = Driven::open(pack, path)?;
    let (_, b) = shared(&mut driven)?;
    driven.core.crash();
    let call = driven.next_call();
    let mut turns = vec![turn(&mut driven, vec![commit(call), watched(2, b)])?.seen];
    for _ in 0..100_000 {
        if driven.core.serving() {
            break;
        }
        let turned = turn(&mut driven, Vec::new())?;
        turns.push(turned.seen);
        if !turned.busy {
            if let Some(wake) = turned.wake {
                while f64::from(driven.step + 1) < wake {
                    driven.step += 1;
                }
            }
        }
    }
    let mutation = driven.next_call();
    let after = settle(
        &mut driven,
        vec![CoreInput::Call {
            call: mutation,
            request: bump(b, "written"),
        }],
        0,
    )?;
    let ahead = after
        .iter()
        .flatten()
        .find_map(|seen| match seen {
            Seen::Settle(settled) if *settled == mutation => Some(true),
            Seen::Publish(2) => Some(false),
            _ => None,
        })
        .ok_or("the mutation never settled")?;
    turns.extend(after);
    let reran = turns.iter().position(|seen| published(seen, 1));
    let early = turns
        .iter()
        .take(reran.unwrap_or(turns.len()))
        .filter(|seen| published(seen, 2))
        .count();
    println!(
        "released: joined: {early} turns handed the joining client the watch's answer before it \
         ran again (the watch reran in turn {}); committed: its mutation settled {} the answer \
         holding it",
        reran.map_or_else(|| "never".to_owned(), |at| (at + 1).to_string()),
        if ahead { "ahead of" } else { "behind" },
    );
    Ok((early, ahead))
}

/// `closed` and `refused`: the calls of the commit held for the watch and the close that never
/// settled once the host closed.
fn ended(pack: &str, path: &Path, refuse: bool) -> Result<(usize, usize), String> {
    let mut driven = Driven::open(pack, path)?;
    let (_, b) = shared(&mut driven)?;
    driven.core.crash();
    let held = driven.next_call();
    let mut turns = vec![turn(&mut driven, vec![commit(held), watched(2, b)])?.seen];
    let db = path.join("device.db");
    if refuse {
        set_mode(&db, 0o000)?;
        turns.extend(settle(&mut driven, Vec::new(), 4 * SLEEP)?);
    }
    let close = driven.next_call();
    turns.extend(settle(
        &mut driven,
        vec![CoreInput::Close { call: close }],
        4 * SLEEP,
    )?);
    if refuse {
        set_mode(&db, 0o755)?;
    }
    Ok(unsettled(&turns, &[held, close]))
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
        .map_err(|error| error.to_string())
}

/// `clean`: the calls of the commit and the close never settled.
fn clean(pack: &str, path: &Path) -> Result<(usize, usize), String> {
    let mut driven = Driven::open(pack, path)?;
    let (_, b) = shared(&mut driven)?;
    let (held, close) = (driven.next_call(), driven.next_call());
    let turns = settle(
        &mut driven,
        vec![
            commit(held),
            watched(2, b),
            CoreInput::Close { call: close },
        ],
        4 * SLEEP,
    )?;
    Ok(unsettled(&turns, &[held, close]))
}

pub(super) fn run(dir: &Path, pack: &str) -> Result<bool, String> {
    let (early, ahead) = joined(pack, &dir.join("released-joined"))?;
    let closed = ended(pack, &dir.join("released-closed"), false)?;
    let refused = ended(pack, &dir.join("released-refused"), true)?;
    let clean = clean(pack, &dir.join("released-clean"))?;
    let shown = |(left, failed): (usize, usize)| format!("{left} of 2 ({failed} exchanges failed)");
    println!(
        "released: closed: {} calls never settled after a close while the ended instance \
         stopped; refused: {} after a failed reopen and a close; clean: {} after a commit, a \
         join and a close in one exchange",
        shown(closed),
        shown(refused),
        shown(clean),
    );
    Ok(early == 0 && !ahead && [closed, refused, clean].iter().all(|(left, _)| *left == 0))
}
