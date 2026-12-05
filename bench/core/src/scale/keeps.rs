//! `keeps <pack> <socket> [dir]`: the `ceiling` check's `keeps create ceiling` and `keeps restore
//! ceiling` stages (`packages/embedded/bench/ceiling.ts`) in process, over the bench application's
//! deployment behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). One
//! device seeds 160 rows of a run and a parent each, holds `nests:list` and `ceilings:owners` of it,
//! then searches `ceilings:keeps` as the check does: `create` between 4 and 86 calls (twice the
//! nested ceiling a cloud deployment's device found, 2026-12-02), then `restore` between 4 and the
//! largest `create` that ran, each step a `create` and a `restore` of the revisions it answered.
//! After each push the device must be online with nothing queued or in flight, the wait the
//! check's `device.idle()` makes, and every run must answer (principles.Events): a step that leaves
//! either pending is named with what the core's status held. Before the search, the check's
//! `Undercount` over `shared` at one call and at 16, and a `create` then a `restore` of one call,
//! and after it of the `restore` ceiling's: what `shared` adds per call is the same on the device
//! and the replay, and each run the device ran, never forwarded nor rejected, holds the replay's
//! spend and a call's load (docs/spec/runtime/limits/transactions.yaml, Undercounted). Each
//! `restore` runs while a watch of `ceilings:kept` holds the revisions it restores, as the check's
//! does, for the device's own leave once applied (docs/spec/mutations/revisions.yaml, Replicas).

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, ReplicationPhase};
use value::{Object, Value};

use super::device::{Driven, request};
use super::heavy::Socket;

const NESTED: u32 = 160;
const SEEDED: u32 = 20;
const MIXED: u32 = 4;
/// Twice the nested ceiling the device found on a cloud deployment (`ceiling: keeps create
/// ceiling` searched up to 86, `audit1202/ceiling.log`).
const CREATED: u32 = 86;

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn text(held: &str) -> Value {
    Value::String(held.to_owned())
}

fn number(n: u32) -> Value {
    Value::Float64(f64::from(n))
}

/// What a step's `ceilings:keeps` run answered: its revisions, or the refusal it threw.
enum Ran {
    Fits(Vec<Value>),
    Refused(String),
}

/// `queries` and `predicted` of a `spent` value: what a handler's metrics showed spent at its end,
/// and what was held back past it.
fn spent(value: Option<&Value>) -> Option<[f64; 2]> {
    let value = value?;
    let number = |value: &Value| match value {
        Value::Float64(n) => Some(*n),
        _ => None,
    };
    Some([
        number(value.get("queries")?)?,
        number(value.get("predicted")?)?,
    ])
}

/// One `ceilings:keeps` run as the check's `Undercount` reads it: the device's spend at its
/// handler's end, the replay's as it wrote it to the run's first row, and whether the device's
/// run threw and went to the deployment as a hosted run, which spends nothing of the device's.
struct Spend {
    mode: String,
    calls: u32,
    own: Option<[f64; 2]>,
    replay: Option<[f64; 2]>,
    forwarded: bool,
    /// Whether the deployment refused the run's record, which leaves its replay's spend unwritten.
    rejected: bool,
}

impl Spend {
    fn total([queries, predicted]: [f64; 2]) -> f64 {
        queries + predicted
    }

    /// docs/spec/runtime/limits/transactions.yaml, Undercounted: the device's run, its spend and
    /// what it held past it, at least the replay's and the load its next call holds back.
    fn covered(&self) -> bool {
        !self.forwarded
            && !self.rejected
            && matches!(
                (self.own.map(Self::total), self.replay.map(Self::total)),
                (Some(own), Some(replay)) if own >= replay + f64::from(u32::try_from(CALL).unwrap_or(u32::MAX))
            )
    }

    fn report(&self) -> serde_json::Value {
        serde_json::json!({
            "mode": self.mode,
            "calls": self.calls,
            "device": self.own,
            "replay": self.replay,
            "forwarded": self.forwarded,
            "rejected": self.rejected,
            "covered": self.covered(),
        })
    }
}

/// A call's load, which the device holds past the replay's spend for its next call (`Guarded`).
const CALL: usize = value::Limits::CALL_INDEX_RANGES;
/// The watches before the first of `ceilings:kept`: `nests:list` and `ceilings:owners`.
const KEPT: u32 = 2;
/// The calls of the check's shaped runs past its first (`SHAPED_CALLS`).
const SHAPED: u32 = 16;

struct Keeps {
    driven: Driven,
    socket: Socket,
    run: String,
    steps: Vec<serde_json::Value>,
    /// What the last step's run returned.
    returned: Option<Value>,
    /// The watch of `ceilings:kept` held across the next `restore`, a new one each time.
    kept: u32,
}

impl Keeps {
    /// A device over a store in `dir` and the deployment behind `program`'s socket, its run `run`.
    fn open(pack: &str, program: &str, dir: &Path, run: &str) -> Result<Self, String> {
        let driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
        let socket = Socket::open(program)?;
        let mut keeps = Self {
            driven,
            socket,
            run: run.to_owned(),
            steps: Vec::new(),
            returned: None,
            kept: KEPT,
        };
        keeps.driven.heard = Some(Vec::new());
        Ok(keeps)
    }

    /// The wait the step left pending: the run unanswered, or replication not idle.
    fn pending(&mut self, step: &str, answered: bool) -> Result<(), String> {
        let status = self
            .driven
            .heard
            .as_mut()
            .map(std::mem::take)
            .into_iter()
            .flatten()
            .rev()
            .find_map(|effect| match effect {
                CoreEffect::Status { status } => Some(status),
                _ => None,
            });
        if !answered {
            return Err(format!("{step}: the device's run never answered"));
        }
        let Some(status) = status else {
            return Ok(());
        };
        let idle = matches!(status.phase, ReplicationPhase::Online)
            && !status.queued
            && status.inflight_mutations == 0;
        if idle {
            return Ok(());
        }
        Err(format!(
            "{step}: replication never went idle: phase {:?}, queued {}, {} mutations in flight, failure {:?}",
            status.phase,
            status.queued,
            status.inflight_mutations,
            status.failure.map(|failure| failure.message)
        ))
    }

    fn keeps(&mut self, mode: &str, calls: u32, rev_ids: &[Value]) -> Result<Ran, String> {
        let args = object(&[
            ("run", text(&self.run)),
            ("calls", number(calls)),
            ("mode", text(mode)),
            ("revIds", Value::Array(rev_ids.to_vec())),
        ]);
        self.ran(
            "ceilings:keeps",
            &format!("keeps {mode} {calls} calls"),
            &args,
        )
    }

    /// One run of `name` with `args`, named `step`: its revisions, or the refusal it threw.
    fn ran(&mut self, name: &str, step: &str, args: &Value) -> Result<Ran, String> {
        let step = step.to_owned();
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, name, args),
        }])?;
        self.socket
            .answer(&mut self.driven)
            .map_err(|error| format!("{step}: {error}"))?;
        let answer = self.driven.settled(call);
        self.pending(&step, answer.is_some())?;
        let ran = match answer {
            Some(CoreAnswer::Returned { value }) => {
                let value = Value::decode(&value).map_err(|_| format!("{step}: no value"))?;
                let ids = match &value {
                    Value::Object(object) => match object.get("revIds") {
                        Some(Value::Array(ids)) => ids.clone(),
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                };
                self.returned = Some(value);
                Ran::Fits(ids)
            }
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                Ran::Refused(failure.message)
            }
            other => return Err(format!("{step}: answered {other:?}")),
        };
        self.steps.push(serde_json::json!({
            "step": step,
            "ran": match &ran {
                Ran::Fits(ids) => format!("{} revisions", ids.len()),
                Ran::Refused(said) => said.chars().take(160).collect(),
            },
        }));
        Ok(ran)
    }

    fn seed(&mut self) -> Result<(), String> {
        self.socket.answer(&mut self.driven)?;
        self.driven
            .drive(vec![CoreInput::Network { online: true }])?;
        self.socket.answer(&mut self.driven)?;
        for name in ["nests:seed", "ceilings:own"] {
            for from in (0..NESTED).step_by(SEEDED as usize) {
                let mut args = vec![
                    ("run", text(&self.run)),
                    ("from", number(from)),
                    ("count", number(SEEDED)),
                ];
                if name == "nests:seed" {
                    args.push(("body", text("a")));
                }
                self.driven.call(CallKind::Mutation, name, &object(&args))?;
                self.socket.answer(&mut self.driven)?;
            }
        }
        for (watch, name) in [(1, "nests:list"), (2, "ceilings:owners")] {
            self.driven.drive(vec![CoreInput::Watch {
                watch,
                provider: 0,
                request: request(CallKind::Query, name, &object(&[("run", text(&self.run))])),
                hosted: true,
            }])?;
            self.socket.answer(&mut self.driven)?;
        }
        self.pending("seeded", true)
    }

    /// Watches `ceilings:kept` of `ids` until it shows each revision whole, as the check does
    /// before a `restore`: the device's own revisions leave once their write is applied
    /// (docs/spec/mutations/revisions.yaml, Replicas), and a run that finds none throws and goes
    /// to the deployment hosted.
    fn hold(&mut self, ids: &[Value]) -> Result<(), String> {
        self.kept += 1;
        self.driven.drive(vec![CoreInput::Watch {
            watch: self.kept,
            provider: 0,
            request: request(
                CallKind::Query,
                "ceilings:kept",
                &object(&[
                    ("run", text(&self.run)),
                    ("revIds", Value::Array(ids.to_vec())),
                ]),
            ),
            hosted: true,
        }])?;
        self.socket.answer(&mut self.driven)?;
        let shown = self
            .driven
            .shown(self.kept)
            .and_then(|bytes| Value::decode(bytes).ok());
        let whole = shown.as_ref().and_then(Value::as_array).map(|held| {
            held.iter()
                .filter(|held| matches!(held, Value::Object(_)))
                .count()
        });
        if whole == Some(ids.len()) {
            return Ok(());
        }
        Err(format!(
            "ceilings:kept of {} revisions showed {whole:?} whole: {}",
            ids.len(),
            format!("{shown:?}").chars().take(400).collect::<String>()
        ))
    }

    fn release(&mut self) -> Result<(), String> {
        self.driven
            .drive(vec![CoreInput::Unwatch { watch: self.kept }])?;
        self.socket.answer(&mut self.driven)?;
        Ok(())
    }

    /// One run of `mode`, its spend on each port read as the check reads it.
    fn spend(&mut self, mode: &str, calls: u32, rev_ids: &[Value]) -> Result<Spend, String> {
        let args = object(&[
            ("run", text(&self.run)),
            ("calls", number(calls)),
            ("mode", text(mode)),
            ("revIds", Value::Array(rev_ids.to_vec())),
        ]);
        self.spent("ceilings:keeps", mode, calls, &args)
    }

    /// One run of `name` with `args`, `mode` at `calls`, its spend on each port read as the check
    /// reads it.
    fn spent(&mut self, name: &str, mode: &str, calls: u32, args: &Value) -> Result<Spend, String> {
        self.returned = None;
        self.socket.heard = Some(Vec::new());
        let step = format!("{name} {mode} {calls}");
        let ran = self.ran(name, &step, args)?;
        let heard = self.socket.heard.take().unwrap_or_default();
        if let Ran::Refused(said) = ran {
            return Err(format!("{step}: refused {said}"));
        }
        let replay = self
            .driven
            .shown(1)
            .and_then(|bytes| Value::decode(bytes).ok())
            .and_then(|rows| {
                spent(
                    rows.as_array()?
                        .iter()
                        .find(|row| matches!(row.get("n"), Some(Value::Float64(n)) if *n == 0.0))?
                        .get("spent"),
                )
            });
        Ok(Spend {
            mode: mode.to_owned(),
            calls,
            own: spent(self.returned.as_ref()),
            replay,
            forwarded: heard
                .iter()
                .any(|frame| frame.contains(r#""kind":"forward""#)),
            rejected: heard.iter().any(|frame| {
                frame.starts_with(r#"{"type":"MutationResponse""#)
                    && (frame.contains(r#""outcome":"rejected""#)
                        || frame.contains(r#""error":{"code":"#))
            }),
        })
    }

    /// The check's spends of `shared` at one call and at `SHAPED`, and of a `restore` of one
    /// call's revision, whose added spend and whose spends each the check holds (`Undercount`).
    fn spends(&mut self) -> Result<Vec<Spend>, String> {
        let mut spends = vec![
            self.spend("shared", 1, &[])?,
            self.spend("shared", SHAPED, &[])?,
        ];
        spends.extend(self.restored(1)?);
        spends.extend(self.restored(SHAPED)?);
        Ok(spends)
    }

    /// A `create` of `calls` calls, then a `restore` of the revisions it answered, held whole.
    fn restored(&mut self, calls: u32) -> Result<[Spend; 2], String> {
        let created = self.spend("create", calls, &[])?;
        let ids = match &self.returned {
            Some(Value::Object(object)) => match object.get("revIds") {
                Some(Value::Array(ids)) => ids.clone(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        self.hold(&ids)?;
        let restored = self.spend("restore", calls, &ids);
        self.release()?;
        Ok([created, restored?])
    }

    /// The `create` ceiling, then the `restore` ceiling, searched as the check searches them.
    fn ceilings(&mut self) -> Result<(u32, u32), String> {
        let [mut fits, mut past] = [MIXED, CREATED];
        while past - fits > 1 {
            let middle = u32::midpoint(fits, past);
            match self.keeps("create", middle, &[])? {
                Ran::Fits(_) => fits = middle,
                Ran::Refused(_) => past = middle,
            }
        }
        let created = fits;
        let [mut fits, mut past] = [MIXED, created + 1];
        while past - fits > 1 {
            let middle = u32::midpoint(fits, past);
            let Ran::Fits(ids) = self.keeps("create", middle, &[])? else {
                past = middle;
                continue;
            };
            self.hold(&ids)?;
            let restored = self.keeps("restore", middle, &ids)?;
            self.release()?;
            match restored {
                Ran::Fits(_) => fits = middle,
                Ran::Refused(_) => past = middle,
            }
        }
        Ok((created, fits))
    }
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale keeps <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/keeps"),
        std::path::PathBuf::from,
    );
    let ran = Keeps::open(pack, program, &dir.join("keeps"), "held-keeps");
    let (verdict, steps, spends) = match ran {
        Ok(mut keeps) => {
            let mut spends = keeps.seed().and_then(|()| keeps.spends());
            let searched = match &spends {
                Ok(_) => keeps.ceilings(),
                Err(error) => Err(error.clone()),
            };
            if let (Ok(held), Ok((_, restored))) = (&mut spends, &searched) {
                match keeps.restored(*restored) {
                    Ok(edge) => held.extend(edge),
                    Err(error) => spends = Err(error),
                }
            }
            let steps = std::mem::take(&mut keeps.steps);
            keeps.socket.close();
            (searched, steps, spends.unwrap_or_default())
        }
        Err(error) => (Err(error), Vec::new(), Vec::new()),
    };
    let added = |spend: &Spend| (spend.own.map(Spend::total), spend.replay.map(Spend::total));
    let shared = match (spends.first(), spends.get(1)) {
        (Some(one), Some(many)) => match (added(one), added(many)) {
            ((Some(own), Some(replay)), (Some(owns), Some(replays))) => {
                Some((owns - own, replays - replay))
            }
            _ => None,
        },
        _ => None,
    };
    let exact = shared.is_some_and(|(own, replay)| (own - replay).abs() < f64::EPSILON);
    let covered = spends.len() == 8 && spends.iter().all(Spend::covered);
    std::fs::remove_dir_all(&dir).ok();
    for step in &steps {
        println!("keeps {step}");
    }
    let pass = verdict.is_ok() && exact && covered;
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "the ceiling check's keeps create and restore ceilings searched over the deployment's own code: every run answers and replication goes idle after each push; shared's spend grows on the device as on the replay, and each run the device ran holds the replay's spend and a call's load",
            "steps": steps.len(),
            "ceilings": verdict.as_ref().ok().map(|(created, restored)| serde_json::json!({ "create": created, "restore": restored })),
            "spends": spends.iter().map(Spend::report).collect::<Vec<_>>(),
            "shared added": shared.map(|(device, replay)| serde_json::json!({ "device": device, "replay": replay, "calls": SHAPED - 1 })),
            "stalled": verdict.as_ref().err(),
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `parented <pack> <socket> [dir]`: the check's `keeps parented` at one call and at `SHAPED`, as
/// its `Undercount.step` reads them: what the device adds over the calls past one, the same as
/// the replay in process adds, and each run holding the replay's spend and a call's load
/// (docs/spec/runtime/limits/transactions.yaml, Undercounted). The check's excess on a cloud
/// deployment (`SHAPED.parented`, `packages/embedded/bench/ceiling.ts`) is that deployment's
/// replay adding less than this one's.
pub(crate) fn parented(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale parented <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/parented"),
        std::path::PathBuf::from,
    );
    let spends =
        Keeps::open(pack, program, &dir.join("parented"), "held-parented").and_then(|mut keeps| {
            let spends = keeps.seed().and_then(|()| {
                Ok([
                    keeps.spend("parented", 1, &[])?,
                    keeps.spend("parented", SHAPED, &[])?,
                ])
            });
            keeps.socket.close();
            spends
        });
    std::fs::remove_dir_all(&dir).ok();
    let [one, many] = match spends {
        Ok(spends) => spends,
        Err(error) => {
            eprintln!("parented: {error}");
            return ExitCode::FAILURE;
        }
    };
    let added = match (one.own, one.replay, many.own, many.replay) {
        (Some(own), Some(replay), Some(owns), Some(replays)) => Some((
            Spend::total(owns) - Spend::total(own),
            Spend::total(replays) - Spend::total(replay),
        )),
        _ => None,
    };
    let excess = added.map(|(device, replay)| device - replay);
    let pass =
        one.covered() && many.covered() && excess.is_some_and(|excess| excess.abs() < f64::EPSILON);
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "keeps parented: the device adds over 16 calls what the replay adds, each run holding the replay's spend and a call's load",
            "spends": [one.report(), many.report()],
            "added": added.map(|(device, replay)| serde_json::json!({ "device": device, "replay": replay, "calls": SHAPED - 1 })),
            "excess": excess,
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `undercount <pack> <socket> [dir]`: the check's `nested spend` and `ends` runs its `Undercount`
/// reads (`packages/embedded/bench/ceiling.ts`) in process: `ceilings:saves` at one call and at
/// `SHAPED`, with and without checkpoints, and `ceilings:ends` at no reads and at `ENDS`, each a
/// record whose run renders a held text of one row it names, which the deployment's replay runs,
/// throws once unjudged, tries and runs again (docs/spec/fields/log.yaml, Holding). Each run the
/// device ran must hold the replay's spend and a call's load, and no more than `OVER` times it
/// (docs/spec/runtime/limits/transactions.yaml, Undercounted).
pub(crate) fn undercount(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale undercount <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/undercount"),
        std::path::PathBuf::from,
    );
    let spends = Keeps::open(pack, program, &dir.join("undercount"), "held-undercount").and_then(
        |mut keeps| {
            let spends = keeps.seed().and_then(|()| {
                let mut spends = Vec::new();
                for checkpoints in [false, true] {
                    for calls in [1, SHAPED] {
                        let args = object(&[
                            ("run", text(&keeps.run)),
                            ("calls", number(calls)),
                            ("checkpoints", Value::Boolean(checkpoints)),
                            ("dry", Value::Boolean(false)),
                        ]);
                        let mode = if checkpoints { "checkpoints" } else { "plain" };
                        spends.push(keeps.spent("ceilings:saves", mode, calls, &args)?);
                    }
                }
                for reads in [0, ENDS] {
                    let args = object(&[
                        ("run", text(&keeps.run)),
                        ("reads", number(reads)),
                        ("dry", Value::Boolean(false)),
                    ]);
                    spends.push(keeps.spent("ceilings:ends", "reads", reads, &args)?);
                }
                Ok(spends)
            });
            keeps.socket.close();
            spends
        },
    );
    std::fs::remove_dir_all(&dir).ok();
    let spends = match spends {
        Ok(spends) => spends,
        Err(error) => {
            eprintln!("undercount: {error}");
            return ExitCode::FAILURE;
        }
    };
    let over = |spend: &Spend| match (spend.own, spend.replay) {
        (Some(own), Some(replay)) => Spend::total(own) / Spend::total(replay),
        _ => f64::INFINITY,
    };
    let pass = spends
        .iter()
        .all(|spend| spend.covered() && over(spend) <= OVER);
    for spend in &spends {
        let total = |held: Option<[f64; 2]>| held.map_or(-1.0, Spend::total);
        println!(
            "undercount {} {} {}: the device held {}, the replay {}, {:.3}x",
            spend.mode,
            spend.calls,
            if spend.covered() { "covered" } else { "SHORT" },
            total(spend.own),
            total(spend.replay),
            over(spend),
        );
    }
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "the ceiling check's Undercount in process: each run the device ran of a record rendering a held text of one row holds the replay's spend and a call's load, within 1.6x of it",
            "spends": spends.iter().map(Spend::report).collect::<Vec<_>>(),
            "pass": pass,
        })
    );
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// The reads of `ceilings:ends`' larger run.
const ENDS: u32 = 400;
/// The most the device may hold past the replay's spend, as a ratio of it: the bound a counted cost
/// holds against its floor.
const OVER: f64 = 1.6;
