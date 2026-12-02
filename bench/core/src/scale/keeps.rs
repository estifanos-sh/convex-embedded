//! `keeps <pack> <socket> [dir]`: the `ceiling` check's `keeps create ceiling` and `keeps restore
//! ceiling` stages (`packages/embedded/bench/ceiling.ts`) in process, over the bench application's
//! deployment behind one sync socket (`heavy.rs`, `packages/embedded/bench/oracle/socket.ts`). One
//! device seeds 160 rows of a run and a parent each, holds `nests:list` and `ceilings:owners` of it,
//! then searches `ceilings:keeps` as the check does: `create` between 4 and 86 calls (twice the
//! nested ceiling a cloud deployment's device found, 2026-12-02), then `restore` between 4 and the
//! largest `create` that ran, each step a `create` and a `restore` of the revisions it answered.
//! After each push the device must be online with nothing queued or in flight, the wait the
//! check's `device.idle()` makes, and every run must answer (principles.Events): a step that leaves
//! either pending is named with what the core's status held.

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

struct Keeps {
    driven: Driven,
    socket: Socket,
    run: String,
    steps: Vec<serde_json::Value>,
}

impl Keeps {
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
        let step = format!("keeps {mode} {calls} calls");
        let args = object(&[
            ("run", text(&self.run)),
            ("calls", number(calls)),
            ("mode", text(mode)),
            ("revIds", Value::Array(rev_ids.to_vec())),
        ]);
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "ceilings:keeps", &args),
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
            match self.keeps("restore", middle, &ids)? {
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
    let ran = (|| -> Result<Keeps, String> {
        let driven = Driven::opened(pack, &dir.join("keeps"), true, &|_| Ok(()))?;
        let socket = Socket::open(program)?;
        let mut keeps = Keeps {
            driven,
            socket,
            run: "held-keeps".to_owned(),
            steps: Vec::new(),
        };
        keeps.driven.heard = Some(Vec::new());
        Ok(keeps)
    })();
    let (verdict, steps) = match ran {
        Ok(mut keeps) => {
            let searched = keeps.seed().and_then(|()| keeps.ceilings());
            let steps = std::mem::take(&mut keeps.steps);
            keeps.socket.close();
            (searched, steps)
        }
        Err(error) => (Err(error), Vec::new()),
    };
    std::fs::remove_dir_all(&dir).ok();
    for step in &steps {
        println!("keeps {step}");
    }
    let pass = verdict.is_ok();
    println!(
        "gate {}",
        serde_json::json!({
            "gate": "the ceiling check's keeps create and restore ceilings searched over the deployment's own code: every run answers and replication goes idle after each push",
            "steps": steps.len(),
            "ceilings": verdict.as_ref().ok().map(|(created, restored)| serde_json::json!({ "create": created, "restore": restored })),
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
