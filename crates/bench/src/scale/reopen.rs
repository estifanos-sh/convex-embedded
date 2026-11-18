//! The core's reopen of a store instance that ended under it (docs/spec/storage/end.md, Reopen),
//! driven as `device` drives the core, the instance ended as a panicking store job ends it
//! (`Core::crash`). Each check counts what the core released as a host reads it, at `n` and `10n`:
//!
//! - `rerouted watches`: `n` watches of the deployment's query, each waiting for a row inserted
//!   offline to map, publish nothing once the reopened core replays them: the install replayed
//!   ahead of them routes them to the session again, never to the device's functions.
//! - `sequence across reopen`: after `n` commits, a watch the reopened core replays publishes at no
//!   sequence below one it published before, so a page that saw one never drops the next as stale.
//! - `ended replays`: `n` replays of the deployment's mutation, each one a receipt says an earlier
//!   core's session took, send no frame: only that session could send one again under its request
//!   id, so each is indeterminate.
//! - `settlement order`: a commit that reached `n` watches as the instance ended settles after each
//!   restored watch has published (`Settle` leaves behind the publications of what it changed).
//! - `calls carried across a corrupt end`: `n` mutations in flight when the engine finds the store
//!   corrupt are answered by the reopened, emptied core and none is refused
//!   (docs/spec/storage/end.md, Corrupt).
//! - `commits held across a corrupt end`: `n` commits held for a watch when the engine finds the
//!   store corrupt settle as indeterminate, never committed, once the store is emptied, and those
//!   whose push the outbox replays as the replay settles (docs/spec/storage/end.md, Watches).
//! - `turns while stopping`: the turns from the end until the restored watch publishes, while an
//!   action sleeps `n` ms: the stopping core idles until the action's wake, its suspended watch
//!   owing no turn.
//! - `install across a reopen`: an install whose pack's schema differs from the one the store
//!   stands on, the instance ended by a failed durable sync or corrupt bytes after each of the
//!   migration's units: the host's install answers once, as done or a typed refusal, and a done
//!   one left the store on the pack's schema, so a later install migrates nothing; after a
//!   failed sync, the reopened instance resumes the setup from the candidate, running again only
//!   a unit for each stage it re-enters (`R10`).
//! - `refused install across a reopen`: after the host heard an install refused, the instance
//!   ended by a failed durable sync, `n` mutations are answered by the pack that served before
//!   it, which the reopened core installs again: never the refused one.

use std::path::Path;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Replay, Reply, WatchChange};
use value::{Object, Value};

use super::device::{Driven, Played, id, now, place, request, schema, watch_args};
use super::scheduled::args;

enum Seen {
    Settle(u32, bool),
    Publish { watch: u32, at: i64, failed: bool },
    Landed(i64),
}

struct Turned {
    busy: bool,
    wake: Option<f64>,
}

/// One exchange with `inputs`, keeping the settlements and publications it released in order.
fn turn(
    driven: &mut Driven,
    inputs: Vec<CoreInput>,
    seen: &mut Vec<Seen>,
) -> Result<Turned, String> {
    driven.step += 1;
    let reply = driven.core.run(super::device::now(driven.step), inputs);
    Reply::decode(&reply, &mut |input| {
        let busy = input.bool()?;
        let wake = if input.bool()? {
            Some(input.f64()?)
        } else {
            None
        };
        while !input.rest().is_empty() {
            match CoreEffect::decode(input)? {
                CoreEffect::Settle { call, answer } => seen.push(Seen::Settle(
                    call,
                    matches!(answer, CoreAnswer::Committed { .. }),
                )),
                CoreEffect::Publish {
                    subscribers,
                    at,
                    answer,
                    ..
                } => {
                    let failed = matches!(
                        answer,
                        Some(CoreAnswer::Failed { .. } | CoreAnswer::Threw { .. })
                    );
                    seen.extend(subscribers.into_iter().map(|watch| Seen::Publish {
                        watch,
                        at,
                        failed,
                    }));
                }
                CoreEffect::Landed { at } => seen.push(Seen::Landed(at)),
                _ => {}
            }
        }
        Ok(Turned { busy, wake })
    })
    .map_err(|failure| failure.message)
}

/// Hands the core `inputs`, then runs it until it idles.
fn idle(driven: &mut Driven, inputs: Vec<CoreInput>, seen: &mut Vec<Seen>) -> Result<(), String> {
    let mut inputs = inputs;
    for _ in 0..10_000 {
        if !turn(driven, std::mem::take(&mut inputs), seen)?.busy {
            return Ok(());
        }
    }
    Err("the core never idled".to_owned())
}

fn watch(watch: u32, name: &str, args: &Value, hosted: bool) -> CoreInput<'static> {
    CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, name, args),
        hosted,
    }
}

/// A core whose `n` watches read the one row of the run `r`.
fn windows(pack: &str, path: &Path, n: u32, seen: &mut Vec<Seen>) -> Result<Driven, String> {
    let mut driven = Driven::open(pack, path)?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &watch_args("r", &[("count", 1.0), ("bytes", 8.0)]),
    )?;
    let args = watch_args("r", &[("lo", 0.0), ("hi", 1.0)]);
    let watches = (1..=n)
        .map(|at| watch(at, "watch:window", &args, false))
        .collect();
    idle(&mut driven, watches, seen)?;
    Ok(driven)
}

/// The host's commit of the table the watches read, as the instance ends.
fn commit(call: u32) -> CoreInput<'static> {
    CoreInput::Commit {
        call,
        change: WatchChange {
            tables: vec!["watch".to_owned()],
            rows: Vec::new(),
        },
    }
}

/// The failures `n` replayed watches of the deployment's query published after the reopen.
fn rerouted(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("rerouted-{n}")))?;
    let mut watches = Vec::new();
    for at in 1..=n {
        let note = driven.note()?;
        watches.push(watch(at, "history:get", &id(note), true));
    }
    driven.drive(watches)?;
    driven.core.crash();
    let mut seen = Vec::new();
    idle(&mut driven, Vec::new(), &mut seen)?;
    Ok(count(
        seen.iter()
            .filter(|seen| matches!(seen, Seen::Publish { failed: true, .. }))
            .count(),
    ))
}

#[derive(Clone, Copy)]
enum End {
    Unsynced,
    Corrupt,
}

impl End {
    const fn name(self) -> &'static str {
        match self {
            Self::Unsynced => "a failed sync",
            Self::Corrupt => "corrupt bytes",
        }
    }

    fn end(self, core: &kernel::Core) {
        match self {
            Self::Unsynced => core.unsynced(),
            Self::Corrupt => core.corrupted(),
        }
    }
}

/// What the host heard of the install the instance's end interrupted.
struct Installed {
    /// The phase of each migration unit the core ran, those before the turn that answered the
    /// install, and whether the end came before it answered.
    units: Vec<String>,
    answered: usize,
    ended: bool,
    /// The answers to the install, and the refusal's code among them.
    answers: usize,
    refused: Option<String>,
    /// The units a later install over the same store ran.
    again: usize,
}

/// The migrated units and the install's answers in one exchange of `driven`'s core.
fn installing(
    driven: &mut Driven,
    inputs: Vec<CoreInput>,
    call: u32,
    units: &mut Vec<String>,
    answers: &mut Vec<CoreAnswer>,
) -> Result<bool, String> {
    driven.step += 1;
    let reply = driven.core.run(now(driven.step), inputs);
    Reply::decode(&reply, &mut |input| {
        let busy = input.bool()?;
        if input.bool()? {
            input.f64()?;
        }
        while !input.rest().is_empty() {
            match CoreEffect::decode(input)? {
                CoreEffect::Migrated { phase, .. } => units.push(phase),
                CoreEffect::Settle {
                    call: settled,
                    answer,
                } if settled == call => answers.push(answer),
                _ => {}
            }
        }
        Ok(busy)
    })
    .map_err(|failure| failure.message)
}

/// The pack's install over a store laid out for another schema, its instance ended by `end` once
/// `after` of the migration's units ran (never, with `None`), then a second core's install over
/// the store the first left (docs/spec/storage/end.md, Reopen; docs/spec/storage/migration.md,
/// Install).
fn installs(pack: &str, dir: &Path, after: Option<usize>, end: End) -> Result<Installed, String> {
    let path = dir.join(format!(
        "installs-{}-{}",
        matches!(end, End::Corrupt),
        after.map_or(0, |after| after + 1)
    ));
    std::fs::remove_dir_all(&path).ok();
    std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
    let placed = place(pack, &path.join("pack"))?;
    let db = path.join("device.db").to_string_lossy().into_owned();
    let target = schema(&placed)?;
    let laid = storage::StoreSchema {
        hash: "1".repeat(64),
        tables: target.tables,
    };
    {
        let store =
            storage::EmbeddedStore::open(&db, "", super::driver::SIGNED_OUT, [9; 32], now(1))
                .map_err(|error| error.to_string())?;
        store
            .migration()
            .prepare(&laid)
            .map_err(|error| error.to_string())?;
    }
    let install = |call| CoreInput::Install {
        call,
        root: placed.root.clone(),
        files: Vec::new(),
        icu: None,
        key: None,
        cache: None,
    };
    let mut driven = Driven::after(&db, false, 7, 1)?;
    let (mut units, mut answers, mut ended) = (Vec::new(), Vec::new(), false);
    let mut answered = None;
    let mut inputs = vec![install(1)];
    for _ in 0..10_000 {
        if !ended && after.is_some_and(|after| units.len() >= after) && answers.is_empty() {
            end.end(&driven.core);
            ended = true;
        }
        let prior = units.len();
        let busy = installing(
            &mut driven,
            std::mem::take(&mut inputs),
            1,
            &mut units,
            &mut answers,
        )?;
        if answered.is_none() && !answers.is_empty() {
            answered = Some(prior);
        }
        if !busy {
            break;
        }
    }
    driven
        .core
        .close(now(driven.step + 1))
        .map_err(|error| error.to_string())?;
    let refused = answers.iter().find_map(|answer| match answer {
        CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure } => {
            Some(failure.code.clone().unwrap_or_default())
        }
        _ => None,
    });
    let mut again = Vec::new();
    let mut later = Driven::after(&db, false, 8, driven.step + 2)?;
    let mut inputs = vec![install(1)];
    for _ in 0..10_000 {
        if !installing(
            &mut later,
            std::mem::take(&mut inputs),
            1,
            &mut again,
            &mut Vec::new(),
        )? {
            break;
        }
    }
    later
        .core
        .close(now(later.step + 1))
        .map_err(|error| error.to_string())?;
    Ok(Installed {
        answered: answered.unwrap_or(units.len()),
        units,
        ended,
        answers: answers.len(),
        refused,
        again: again.len(),
    })
}

/// R8: the host's install across a reopen, the instance ended after each unit its migration runs
/// before the install answers; the deletions after it are no setup the host waits on.
#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
fn installs_gate(pack: &str, dir: &Path) -> Result<bool, String> {
    let whole = installs(pack, dir, None, End::Unsynced)?;
    let mut pass = whole.answers == 1 && whole.refused.is_none() && whole.again == 0;
    println!(
        "R8 install across a reopen, no end: {} units, {} before its answer, {} answers, refused \
         {:?}, {} units again",
        whole.units.len(),
        whole.answered,
        whole.answers,
        whole.refused,
        whole.again
    );
    let mut rerun = 0;
    for end in [End::Unsynced, End::Corrupt] {
        let (mut unended, mut unanswered, mut twice, mut untyped, mut unmigrated) =
            (0_u64, 0_u64, 0_u64, 0_u64, 0_u64);
        for after in 0..=whole.answered {
            let ran = installs(pack, dir, Some(after), end)?;
            println!(
                "R8 install across a reopen, {} after {after} of {} units: ended {}, {} units, {} \
                 answers, refused {:?}, {} units again",
                end.name(),
                whole.answered,
                ran.ended,
                ran.units.len(),
                ran.answers,
                ran.refused,
                ran.again
            );
            if matches!(end, End::Unsynced) {
                let again = ran.units.len().saturating_sub(whole.units.len());
                println!(
                    "R10 units run again after a failed sync after {after}: {again} ({})",
                    phases(&ran.units, &whole.units)
                );
                rerun = rerun.max(again);
            }
            unended += u64::from(!ran.ended);
            unanswered += u64::from(ran.answers == 0);
            twice += u64::from(ran.answers > 1);
            untyped += u64::from(
                ran.refused
                    .as_deref()
                    .is_some_and(|code| !code.starts_with("EMBEDDED_")),
            );
            unmigrated += u64::from(ran.refused.is_none() && ran.again > 0);
        }
        let n = count(whole.answered + 1);
        for (name, unit, measured) in [
            (
                "install across a reopen",
                "installs answered before their instance ended",
                unended,
            ),
            (
                "install across a reopen",
                "installs never answered",
                unanswered,
            ),
            ("install across a reopen", "installs answered twice", twice),
            (
                "install across a reopen",
                "installs refused untyped",
                untyped,
            ),
            (
                "install across a reopen",
                "installs answered done whose store a later install migrated",
                unmigrated,
            ),
        ] {
            pass &= super::none(
                "R8",
                &format!("{name}, {}", end.name()),
                unit,
                n,
                measured,
                measured,
            );
        }
    }
    let resumed = count(rerun) <= RESUMED;
    println!(
        "{}",
        super::gate(
            "R10",
            "setup resumed across a reopen",
            "migration units run again after a failed sync after any unit",
            (count(whole.answered + 1), count(whole.answered + 1)),
            (count(rerun), count(rerun)),
            "<= the stages it re-enters (6)",
            resumed
        )
    );
    pass &= resumed;
    Ok(pass)
}

/// The stages a resumed setup re-enters before the one the end interrupted, each with one unit
/// that finds it done: preparation, copy, queue policy, finalization, materialization and check
/// (docs/spec/storage/migration.md, Units).
const RESUMED: u64 = 6;

/// The units `ran` ran beyond `whole`, by phase.
fn phases(ran: &[String], whole: &[String]) -> String {
    let mut tally = std::collections::BTreeMap::<&str, i64>::new();
    for phase in ran {
        *tally.entry(phase.as_str()).or_default() += 1;
    }
    for phase in whole {
        *tally.entry(phase.as_str()).or_default() -= 1;
    }
    tally
        .into_iter()
        .filter(|(_, extra)| *extra != 0)
        .map(|(phase, extra)| format!("{phase} {extra}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// R9: the `n` mutations the pack that served did not answer after an install the host heard
/// refused and the instance's end, and whether that install was refused (docs/spec/storage/end.md,
/// Reopen).
fn refused(pack: &str, dir: &Path, n: u32) -> Result<(u64, bool, String), String> {
    let path = dir.join(format!("refused-{n}"));
    let mut driven = Driven::open(pack, &path)?;
    let absent = path.join("absent").join("manifest");
    let refused = driven
        .install(absent.to_string_lossy().into_owned(), None, Vec::new())?
        .is_some();
    driven.core.unsynced();
    let create = |call| CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "notes:create",
            &Value::Object(Object::new()),
        ),
    };
    // The call that meets the end answers as the end does (docs/spec/storage/end.md, Sync).
    let met = driven.next_call();
    driven.drive(vec![create(met)])?;
    let calls: Vec<u32> = (0..n).map(|_| driven.next_call()).collect();
    driven.drive(calls.iter().map(|call| create(*call)).collect())?;
    let mut first = String::new();
    let mut unanswered = 0;
    for call in calls {
        match driven.settled(call) {
            Some(CoreAnswer::Returned { .. }) => {}
            Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
                unanswered += 1;
                if first.is_empty() {
                    first = failure.message;
                }
            }
            _ => unanswered += 1,
        }
    }
    Ok((count(unanswered), refused, first))
}

/// The publications after the reopen at a sequence below one published before it, `n` commits on.
fn sequence(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut seen = Vec::new();
    let mut driven = windows(pack, &dir.join(format!("sequence-{n}")), 1, &mut seen)?;
    for at in 0..n {
        let mut args = Object::new();
        args.insert("run", Value::String("r".to_owned()));
        args.insert("n", Value::Float64(0.0));
        args.insert("body", Value::String(format!("0:{at}")));
        let call = driven.next_call();
        let bump = CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "watch:bump", &Value::Object(args)),
        };
        idle(&mut driven, vec![bump], &mut seen)?;
    }
    let before = seen
        .iter()
        .filter_map(|seen| match seen {
            Seen::Publish { at, .. } => Some(*at),
            Seen::Settle(..) | Seen::Landed(_) => None,
        })
        .max()
        .ok_or("the watch never published")?;
    seen.clear();
    driven.core.crash();
    idle(&mut driven, Vec::new(), &mut seen)?;
    Ok(count(
        seen.iter()
            .filter(|seen| matches!(seen, Seen::Publish { at, .. } if *at < before))
            .count(),
    ))
}

/// The frames of `n` replays of the deployment's mutation, each one a receipt an earlier core wrote
/// says its session took.
fn replays(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::opened(pack, &dir.join(format!("replays-{n}")), true, &|store| {
        for at in 0..n {
            store
                .mutation()
                .receipt()
                .send("worker", &format!("m{at}"))?;
        }
        Ok(())
    })?;
    let mut played = Played {
        socket: 0,
        version: 0,
        rows: 0,
        covered: false,
        opens: 0,
    };
    // A watch whose page the deployment answers, which opens the session.
    let args = watch_args("r", &[("lo", 0.0), ("hi", 1.0)]);
    let mut sent = Vec::new();
    let attach = driven.next_call();
    exchange(
        &mut driven,
        &mut played,
        vec![
            CoreInput::Attach {
                call: attach,
                worker: "worker".to_owned(),
                client: "worker".to_owned(),
                hosted: false,
                carries: true,
                held: false,
                reset: false,
                carried: Vec::new(),
            },
            watch(1, "watch:window", &args, true),
        ],
        &mut sent,
    )?;
    let notes = (0..n)
        .map(|_| driven.note())
        .collect::<Result<Vec<_>, _>>()?;
    exchange(&mut driven, &mut played, Vec::new(), &mut sent)?;
    let mut replayed = Vec::new();
    for (at, note) in (0..n).zip(notes) {
        let mut asked = request(CallKind::Mutation, "history:save", &id(note));
        asked.replay = Some(Replay {
            mutation_id: format!("m{at}"),
            owner: "worker".to_owned(),
            carried: true,
        });
        let call = driven.next_call();
        replayed.push(CoreInput::Call {
            call,
            request: asked,
        });
    }
    sent.clear();
    exchange(&mut driven, &mut played, replayed, &mut sent)?;
    Ok(count(
        sent.iter()
            .filter(|message| message.contains("history:save"))
            .count(),
    ))
}

/// Hands the core `inputs` and answers what it sends as the deployment does, keeping every frame.
fn exchange(
    driven: &mut Driven,
    played: &mut Played,
    inputs: Vec<CoreInput>,
    sent: &mut Vec<String>,
) -> Result<(), String> {
    driven.drive(inputs)?;
    loop {
        let mut replies = Vec::new();
        for effect in std::mem::take(&mut driven.wire) {
            match effect {
                CoreEffect::Connect { socket, .. } => {
                    played.socket = socket;
                    replies.push(CoreInput::Connected {
                        socket,
                        failure: None,
                    });
                }
                CoreEffect::Send { message, .. } => {
                    if let Some(text) = played.reply(&message)? {
                        replies.push(CoreInput::Frame {
                            socket: played.socket,
                            text: text.into(),
                        });
                    }
                    sent.push(message);
                }
                _ => {}
            }
        }
        if replies.is_empty() {
            return Ok(());
        }
        driven.drive(replies)?;
    }
}

/// The `n` watches a commit reached as the instance ended that published after its settlement.
fn order(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut seen = Vec::new();
    let mut driven = windows(pack, &dir.join(format!("order-{n}")), n, &mut seen)?;
    seen.clear();
    driven.core.crash();
    let call = driven.next_call();
    idle(&mut driven, vec![commit(call)], &mut seen)?;
    let settled = seen
        .iter()
        .position(|seen| matches!(seen, Seen::Settle(settled, _) if *settled == call))
        .ok_or("the commit never settled")?;
    Ok(count((1..=n)
        .filter(|watch| {
            !seen[..settled]
                .iter()
                .any(|seen| matches!(seen, Seen::Publish { watch: published, .. } if published == watch))
        })
        .count()))
}

/// The turns from the end until the restored watch publishes while an action sleeps `ms`, the core
/// woken only when it is busy or at the instant it asks for.
fn stopping(pack: &str, dir: &Path, ms: u32) -> Result<u64, String> {
    let mut seen = Vec::new();
    let mut driven = windows(pack, &dir.join(format!("stopping-{ms}")), 1, &mut seen)?;
    let mut args = Object::new();
    args.insert("ms", Value::Float64(f64::from(ms)));
    driven.call(
        CallKind::Action,
        "local/linear:sleeper",
        &Value::Object(args),
    )?;
    seen.clear();
    driven.core.crash();
    let call = driven.next_call();
    let mut inputs = vec![commit(call)];
    for turns in 1..=100_000 {
        let turned = turn(&mut driven, std::mem::take(&mut inputs), &mut seen)?;
        if seen.iter().any(|seen| matches!(seen, Seen::Publish { .. })) {
            return Ok(turns);
        }
        if turned.busy {
            continue;
        }
        let wake = turned.wake.ok_or("the stopping core idled with no wake")?;
        while f64::from(driven.step + 1) < wake {
            driven.step += 1;
        }
    }
    Err("the restored watch never published".to_owned())
}

/// The `n` mutations in flight when the engine finds the store corrupt that the reopened core did
/// not run to an answer.
fn corrupted(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("corrupted-{n}")))?;
    driven.core.corrupted();
    let mut ids = Vec::new();
    let mut inputs = Vec::new();
    for at in 0..n {
        let call = driven.next_call();
        let args = watch_args(&format!("r{at}"), &[("count", 1.0), ("bytes", 8.0)]);
        ids.push(call);
        inputs.push(CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "watch:seed", &args),
        });
    }
    driven.drive(inputs)?;
    Ok(count(
        ids.into_iter()
            .filter(|call| !matches!(driven.settled(*call), Some(CoreAnswer::Returned { .. })))
            .count(),
    ))
}

/// The `n` commits held for watches as the engine finds the store corrupt that settled as
/// committed in the emptied store.
fn lost(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut seen = Vec::new();
    let mut driven = windows(pack, &dir.join(format!("lost-{n}")), 1, &mut seen)?;
    seen.clear();
    driven.core.corrupted();
    let calls: Vec<u32> = (0..n).map(|_| driven.next_call()).collect();
    idle(
        &mut driven,
        calls.iter().map(|call| commit(*call)).collect(),
        &mut seen,
    )?;
    Ok(count(
        seen.iter()
            .filter(|seen| matches!(seen, Seen::Settle(call, true) if calls.contains(call)))
            .count(),
    ))
}

#[derive(Clone, Copy, PartialEq)]
enum Next {
    Settle,
    Close,
    Crash,
}

#[derive(Default)]
struct Tally {
    unknown: u64,
    claimed: u64,
    unanswered: u64,
    unmet: u64,
}

impl Tally {
    const fn wrong(&self) -> u64 {
        self.unknown + self.claimed + self.unanswered
    }
}

/// Held replays answered indeterminate though applied, committed though refused, not at all, or
/// not indeterminate where the run `unknown` names.
fn tally(driven: &mut Driven, calls: Vec<(u32, &str)>, unknown: &str) -> Tally {
    let mut tally = Tally::default();
    for (call, run) in calls {
        let answer = driven.settled(call);
        let indeterminate = matches!(&answer, Some(CoreAnswer::Failed { failure })
            if failure.code.as_deref() == Some("EMBEDDED_COMMIT_INDETERMINATE"));
        if run == unknown {
            tally.unmet += u64::from(!indeterminate);
            continue;
        }
        match answer {
            None => tally.unanswered += 1,
            Some(_) if run == "applied" && indeterminate => tally.unknown += 1,
            Some(CoreAnswer::Returned { .. }) if run == "refused" => tally.claimed += 1,
            Some(_) => {}
        }
    }
    tally
}

fn replayed(pack: &str, dir: &Path, n: u32, next: Next) -> Result<Tally, String> {
    let path = dir.join(format!("replayed-{n}-{}", next as u8));
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    let mut played = super::scheduled::Played::default();
    played.exchange(&mut driven)?;
    let (runs, unknown): (&[&str], &str) = match next {
        Next::Settle => (&["applied", "refused", "reclaimed"], "reclaimed"),
        Next::Close => (&["applied"], "applied"),
        Next::Crash => (&["applied", "refused"], ""),
    };
    let watches = (1..)
        .zip(runs)
        .map(|(at, run)| {
            watch(
                at,
                "deferred:read",
                &args(&[("run", Value::String((*run).to_owned()))]),
                false,
            )
        })
        .collect();
    driven.drive(watches)?;
    played.exchange(&mut driven)?;
    driven
        .core
        .corrupt_after(u32::try_from(runs.len()).unwrap_or(u32::MAX) * n);
    let mut calls = Vec::new();
    let mut inputs = Vec::new();
    for run in runs {
        for _ in 0..n {
            let call = driven.next_call();
            calls.push((call, *run));
            inputs.push(CoreInput::Call {
                call,
                request: request(
                    CallKind::Mutation,
                    "deferred:plain",
                    &args(&[("run", Value::String((*run).to_owned()))]),
                ),
            });
        }
    }
    driven.drive(inputs)?;
    match next {
        Next::Close => {
            let call = driven.next_call();
            driven.wire.clear();
            driven.drive(vec![CoreInput::Close { call }])?;
        }
        Next::Crash => {
            driven.core.crash();
            driven.drive(Vec::new())?;
            played.exchange(&mut driven)?;
        }
        Next::Settle => played.exchange(&mut driven)?,
    }
    if next != Next::Close {
        for run in runs {
            let replayed = played.records(run);
            if replayed != usize::try_from(n).unwrap_or(usize::MAX) {
                return Err(format!(
                    "{replayed} replays of {run} reached the deployment of {n}"
                ));
            }
        }
    }
    Ok(tally(&mut driven, calls, unknown))
}

fn count(counted: usize) -> u64 {
    u64::try_from(counted).unwrap_or(u64::MAX)
}

/// The R7 rows of the replays a corrupt end leaves waiting.
fn held(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    let settled = (
        replayed(pack, dir, n, Next::Settle)?,
        replayed(pack, dir, 10 * n, Next::Settle)?,
    );
    let closed = (
        replayed(pack, dir, n, Next::Close)?,
        replayed(pack, dir, 10 * n, Next::Close)?,
    );
    let crashed = (
        replayed(pack, dir, n, Next::Crash)?,
        replayed(pack, dir, 10 * n, Next::Crash)?,
    );
    for (name, unit, small, large) in [
        (
            "replays applied across a corrupt end",
            "held replicated mutations answered indeterminate though the replay committed",
            settled.0.unknown,
            settled.1.unknown,
        ),
        (
            "replays refused across a corrupt end",
            "held replicated mutations answered committed though the replay was refused",
            settled.0.claimed,
            settled.1.claimed,
        ),
        (
            "replays unanswered across a corrupt end",
            "held replicated mutations left unanswered once every replay settled",
            settled.0.unanswered,
            settled.1.unanswered,
        ),
        (
            "replays reclaimed across a corrupt end",
            "held replicated mutations whose replay was reclaimed answered other than indeterminate",
            settled.0.unmet,
            settled.1.unmet,
        ),
        (
            "replays waiting when the core closes",
            "held replicated mutations still waiting on a replay at close answered other than indeterminate",
            closed.0.unmet,
            closed.1.unmet,
        ),
        (
            "replays kept across a second reopen",
            "held replicated mutations a reopen that is not a close answered wrongly or left unanswered once every replay settled",
            crashed.0.wrong(),
            crashed.1.wrong(),
        ),
    ] {
        pass &= super::none("R7", name, unit, u64::from(n), small, large);
    }
    Ok(pass)
}

pub(super) fn run(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 2;
    let (small, large) = (rerouted(pack, dir, n)?, rerouted(pack, dir, 10 * n)?);
    let mut pass = super::none(
        "R1",
        "rerouted watches",
        "failures published by the deployment's watches after a reopen",
        u64::from(n),
        small,
        large,
    );
    let (small, large) = (sequence(pack, dir, n)?, sequence(pack, dir, 10 * n)?);
    pass &= super::none(
        "R2",
        "sequence across reopen",
        "publications after a reopen below a sequence published before it",
        u64::from(n),
        small,
        large,
    );
    let (small, large) = (replays(pack, dir, n)?, replays(pack, dir, 10 * n)?);
    pass &= super::none(
        "R3",
        "ended replays",
        "replayed mutation frames sent for a mutation an earlier core's session took",
        u64::from(n),
        small,
        large,
    );
    let (small, large) = (order(pack, dir, n)?, order(pack, dir, 10 * n)?);
    pass &= super::none(
        "R4",
        "settlement order",
        "watches a commit reached that published after it settled across a reopen",
        u64::from(n),
        small,
        large,
    );
    let ms = 100;
    let (small, large) = (stopping(pack, dir, ms)?, stopping(pack, dir, 10 * ms)?);
    pass &= super::flat(
        "R5",
        "turns while stopping",
        "turns from an instance's end to its restored watch's publication, an action asleep n ms",
        u64::from(ms),
        small,
        large,
    );
    let (small, large) = (corrupted(pack, dir, n)?, corrupted(pack, dir, 10 * n)?);
    pass &= super::none(
        "R6",
        "calls carried across a corrupt end",
        "mutations in flight when the store is found corrupt that the reopened core did not answer",
        u64::from(n),
        small,
        large,
    );
    let (small, large) = (lost(pack, dir, n)?, lost(pack, dir, 10 * n)?);
    pass &= super::none(
        "R7",
        "commits held across a corrupt end",
        "held commits of the device's store settled as committed once the store was emptied",
        u64::from(n),
        small,
        large,
    );
    pass &= held(pack, dir, n)?;
    pass &= installs_gate(pack, dir)?;
    let (small, large) = (refused(pack, dir, n)?, refused(pack, dir, 10 * n)?);
    println!(
        "R9 refused install across a reopen: the install refused {} and {}; first failure '{}'",
        small.1, large.1, small.2
    );
    let served = super::none(
        "R9",
        "refused install across a reopen",
        "mutations after a refused install and a failed sync the serving pack did not answer",
        u64::from(n),
        small.0,
        large.0,
    );
    pass &= small.1 && large.1 && served;
    Ok(pass)
}

/// docs/spec/fields/base.yaml, Landed: `WRITES` declared writes of a note's text, each naming the
/// landing its host last heard, half before the store instance ends under the core and half after
/// it reopened. Answers whether every write after the first named a landing past the one the write
/// before it named: each commit files a row, so a host that heard no later landing names a
/// landing short of the rows its watch showed it. Prints the writes that did not.
pub(super) fn landed(path: &Path, pack: &str) -> Result<bool, String> {
    const WRITES: usize = 8;
    let mut driven = Driven::open(pack, path)?;
    let note = driven.note()?;
    let mut seen = Vec::new();
    idle(
        &mut driven,
        vec![watch(1, "notes:whole", &id(note.clone()), false)],
        &mut seen,
    )?;
    let mut named = Vec::with_capacity(WRITES);
    for at in 0..WRITES {
        if at == WRITES / 2 {
            driven.core.crash();
            idle(&mut driven, Vec::new(), &mut seen)?;
        }
        let token = seen
            .iter()
            .rev()
            .find_map(|seen| match seen {
                Seen::Landed(at) => Some(*at),
                _ => None,
            })
            .or(driven.landed);
        let mut args = Object::new();
        args.insert("id", note.clone());
        args.insert("title", Value::String(format!("title {at}")));
        let mut asked = request(CallKind::Mutation, "notes:retitle", &Value::Object(args));
        asked.landed = token;
        let call = driven.next_call();
        idle(
            &mut driven,
            vec![CoreInput::Call {
                call,
                request: asked,
            }],
            &mut seen,
        )?;
        if !seen
            .iter()
            .any(|seen| matches!(seen, Seen::Settle(settled, _) if *settled == call))
        {
            return Err(format!("write {at} did not settle"));
        }
        named.push(token.unwrap_or(0));
    }
    let stale = named
        .windows(2)
        .filter(|pair| pair.last() <= pair.first())
        .count();
    let named: Vec<String> = named.iter().map(ToString::to_string).collect();
    println!(
        "based: reopened: {WRITES} writes, a reopen after {}: {stale} named no landing past the \
         write's before it; named {}",
        WRITES / 2,
        named.join(", "),
    );
    Ok(stale == 0)
}

/// The reopen checks alone: `reopen <pack> [dir]`.
pub(super) fn run_alone(args: &[String]) -> std::process::ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale reopen <pack> [dir]");
        return std::process::ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("reopen-scale"),
        std::path::PathBuf::from,
    );
    let ran = run(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(true) => std::process::ExitCode::SUCCESS,
        Ok(false) => std::process::ExitCode::FAILURE,
        Err(error) => {
            eprintln!("reopen: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
