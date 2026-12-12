//! `schedule <pack> [dir]`: a replicated mutation that schedules a hosted one
//! (docs/spec/mutations/scheduler.yaml, Once), over the bench application's pack
//! (`bench/linear/convex/deferred.ts`), against a deployment the gate plays as `embedded:push`
//! answers a record.
//!
//! - `deferred:defer` commits on the device and answers an id of the device's, whose job the
//!   device holds pending and never leases; a misnamed target's call, made with the socket closed,
//!   waits for the deployment, is answered its refusal once the session returns and pushes nothing
//!   (docs/spec/mutations/online.yaml, Offline).
//! - Its record is pushed once, carrying one schedule ordinal; answered applied, the job reads
//!   `success` by the device's id and by the deployment's, which the settlement mapped to it.
//! - `deferred:cancel` of that job cancels it on the device, and its record names the
//!   deployment's id.
//! - A record the deployment refuses leaves its job `failed`: nothing runs it anywhere.
//! - A replicated query of the deployment's own table is refused `EMBEDDED_UNSUPPORTED` in the
//!   deployment's words, not as an unknown table.
//!
//! A query call waits for its page online (docs/spec/queries/watches.yaml, Call), which lands only
//! once no push is on the wire, so the job's state before its push is read with the socket
//! closed, from the store.
//!
//! Counted: records pushed and the schedule ordinals each carried, and the deferred calls a recall examines as the mutations it runs on the device again grow (S2,
//! linear: one lookup each).
//!
//! `S2`'s mutations are `deferred:defer` runs the device refuses `EMBEDDED_INVALID_ARGUMENT` while
//! the deployment is reachable, which the deployment answers (docs/spec/mutations/online.yaml,
//! Deployment), each held behind a push it has not answered until replication stops.

use bench_driver::scale::driver::TRACE;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::store::convex_id;
use crate::HEAP;

/// What the played deployment answers a `deferred:defer` the device forwarded.
const MISNAMED: &str = "the deployment schedules no deferredJobs:pong";

/// One record the played deployment answered.
struct Pushed {
    function: String,
    args: serde_json::Value,
    schedules: usize,
    jobs: Vec<String>,
}

/// The deployment the gate plays: a record is answered applied, each insert and schedule mapped
/// to an id of its own, unless its arguments name the run `refused`; a query's page discloses no
/// row, so what the device holds answers it.
#[derive(Default)]
pub(super) struct Played {
    pub(super) socket: u32,
    minted: usize,
    pushed: Vec<Pushed>,
    /// The query set the core last asked for, and the deployment's timestamp.
    query_set: u64,
    version: u64,
}

impl Played {
    pub(super) const fn connected(&mut self, socket: u32) {
        self.socket = socket;
        self.query_set = 0;
        self.version = 0;
    }

    pub(super) fn answered(&mut self, request: u64, result: &str) -> Vec<String> {
        let response = format!(
            r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":"{result}","ts":"{}","logLines":[]}}"#,
            super::driver::timestamp(self.version + 1),
        );
        vec![response, self.transition(self.query_set, &[])]
    }

    /// Answers every frame the core sent until it sends none.
    pub(super) fn exchange(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.connected(socket);
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        for text in self.reply(&message)? {
                            replies.push(CoreInput::Frame {
                                socket: self.socket,
                                text: text.into(),
                            });
                        }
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

    /// The records of `function` it answered whose `text` argument is `text`.
    pub(super) fn ran(&self, function: &str, text: &str) -> usize {
        self.pushed
            .iter()
            .filter(|pushed| pushed.function == function && pushed.args["text"] == text)
            .count()
    }

    /// The jobs the records of `function` it answered scheduled.
    pub(super) fn scheduled(&self, function: &str) -> usize {
        self.pushed
            .iter()
            .filter(|pushed| pushed.function == function)
            .map(|pushed| pushed.schedules)
            .sum()
    }

    pub(super) fn records(&self, run: &str) -> usize {
        self.pushed
            .iter()
            .filter(|pushed| pushed.args["run"] == run)
            .count()
    }

    fn mint(&mut self) -> String {
        self.minted += 1;
        convex_id(self.minted)
    }

    /// A transition of the query set to `to`, the deployment's clock one past where it stood,
    /// carrying `modifications`.
    fn transition(&mut self, to: u64, modifications: &[String]) -> String {
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{to},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            self.query_set,
            super::driver::timestamp(self.version),
            super::driver::timestamp(self.version + 1),
            modifications.join(","),
        );
        self.query_set = to;
        self.version += 1;
        text
    }

    pub(super) fn reply(&mut self, message: &str) -> Result<Vec<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        if frame["type"] == "ModifyQuerySet" {
            let to = frame["newVersion"].as_u64().unwrap_or(self.query_set);
            let mut updates = Vec::new();
            for add in frame["modifications"].as_array().into_iter().flatten() {
                let request = &add["args"][0]["request"];
                if add["type"] == "Add" && request["kind"] == "open" {
                    let value = match request["functionName"].as_str() {
                        Some("deferred:logged") => {
                            r#"{"withheld":"Replicated functions cannot access non-replicated table deferredLog.","code":"EMBEDDED_UNSUPPORTED"}"#
                        }
                        _ => {
                            r#"{"pages":[{"members":[],"changes":[],"files":[],"result":null,"resultRows":[],"resultHash":"r"}],"spans":[{"at":0}]}"#
                        }
                    };
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{},"value":{value},"logLines":[]}}"#,
                        add["queryId"].as_u64().unwrap_or(0),
                    ));
                }
                if add["type"] == "Add" && request["kind"] == "rows" {
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{},"value":{{"fingerprints":{{"$bytes":""}},"changes":[],"files":[]}},"logLines":[]}}"#,
                        add["queryId"].as_u64().unwrap_or(0),
                    ));
                }
                if add["type"] == "Add" && request["kind"] == "identity" {
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{},"value":{{"contractId":{},"identityKey":"","identity":null,"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}},"logLines":[]}}"#,
                        add["queryId"].as_u64().unwrap_or(0),
                        request["contractIds"][0]
                    ));
                }
            }
            return Ok(vec![self.transition(to, &updates)]);
        }
        let request = &frame["args"][0]["request"];
        if frame["type"] == "Mutation" && request["kind"] == "forward" {
            return Ok(vec![format!(
                r#"{{"type":"MutationResponse","requestId":{},"success":false,"result":"{MISNAMED}","logLines":[]}}"#,
                frame["requestId"].as_u64().unwrap_or(0),
            )]);
        }
        let page = match request["kind"].as_str() {
            Some("remove") => Some("null"),
            _ => None,
        };
        if let Some(result) = page.filter(|_| frame["type"] == "Mutation") {
            return Ok(vec![format!(
                r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{result},"ts":"{}","logLines":[]}}"#,
                frame["requestId"].as_u64().unwrap_or(0),
                super::driver::timestamp(self.version),
            )]);
        }
        let Some(records) = request["records"]
            .as_array()
            .filter(|_| frame["type"] == "Mutation")
        else {
            return Ok(Vec::new());
        };
        let mut answers = Vec::new();
        for record in records {
            answers.push(self.answer(record));
        }
        let response = format!(
            r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192,{TRACE}}},"ts":"{}","logLines":[]}}"#,
            frame["requestId"].as_u64().unwrap_or(0),
            answers.join(","),
            super::driver::timestamp(self.version + 1),
        );
        Ok(vec![response, self.transition(self.query_set, &[])])
    }

    fn answer(&mut self, record: &serde_json::Value) -> String {
        let args = record["a"].clone();
        let schedules = record["e"]
            .as_u64()
            .and_then(|count| usize::try_from(count).ok())
            .unwrap_or(0);
        let refused = args["run"] == "refused";
        let jobs: Vec<String> = if refused {
            Vec::new()
        } else {
            (0..schedules).map(|_| self.mint()).collect()
        };
        self.pushed.push(Pushed {
            function: record["n"].as_str().unwrap_or("").to_owned(),
            args: args.clone(),
            schedules,
            jobs: jobs.clone(),
        });
        if args["run"] == "reclaimed" {
            return r#"{"outcome":"reclaimed","readyThrough":0,"rows":[]}"#.to_owned();
        }
        if refused {
            return r#"{"outcome":"rejected","readyThrough":0,"rows":[],"error":{"code":"EMBEDDED_REJECTED","reason":"the gate refused its run"}}"#.to_owned();
        }
        let mut inserts = Vec::new();
        let mut rows = Vec::new();
        for insert in record["i"]
            .as_str()
            .into_iter()
            .flat_map(|ids| ids.split(','))
        {
            let id = self.mint();
            let table = insert.split_once('|').map_or("", |(table, _)| table);
            inserts.push(format!(r#""{id}""#));
            let mut fields = serde_json::Map::new();
            fields.insert("run".to_owned(), args["run"].clone());
            if let Some(job) = jobs.first() {
                fields.insert("job".to_owned(), serde_json::Value::String(job.clone()));
            }
            rows.push(format!(
                r#"{{"table":"{table}","rowId":"{id}","fields":{}}}"#,
                serde_json::Value::Object(fields)
            ));
        }
        let schedules = jobs
            .iter()
            .enumerate()
            .map(|(ordinal, id)| format!(r#"{{"ordinal":{ordinal},"id":"{id}"}}"#))
            .collect::<Vec<_>>();
        format!(
            r#"{{"outcome":"none","readyThrough":0,"rows":[[{}]],"effects":{{"inserts":[[{}]],"schedules":[{}],"uploads":[],"revisions":[]}}}}"#,
            rows.join(","),
            inserts.join(","),
            schedules.join(",")
        )
    }
}

pub(super) fn args(fields: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(*name, value.clone());
    }
    Value::Object(object)
}

fn text(held: &str) -> Value {
    Value::String(held.to_owned())
}

/// What `name` answered, or its failure's code and message.
fn called(driven: &mut Driven, kind: CallKind, name: &str, args: &Value) -> Result<Value, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(kind, name, args),
    }])?;
    answered(driven, call, name)
}

fn answered(driven: &mut Driven, call: u32, name: &str) -> Result<Value, String> {
    match driven.settled(call) {
        Some(CoreAnswer::Returned { value }) => {
            Value::decode(&value).map_err(|_| format!("{name} returned no value"))
        }
        Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => Err(format!(
            "{}: {}",
            failure.code.unwrap_or_default(),
            failure.message
        )),
        _ => Err(format!("{name} did not settle")),
    }
}

/// What the query `name` answered once the played deployment answered its page, or its failure's
/// code and message.
fn queried(
    (driven, played): (&mut Driven, &mut Played),
    name: &str,
    args: &Value,
) -> Result<Value, String> {
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Query, name, args),
    }])?;
    played.exchange(driven)?;
    answered(driven, call, name)
}

/// The job the run's row names and the state the device holds it in, as `deferred:read` answers.
fn read(on: (&mut Driven, &mut Played), run: &str) -> Result<(String, String), String> {
    let read = queried(on, "deferred:read", &args(&[("run", text(run))]))?;
    let field = |name: &str| {
        read.get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("deferred:read of {run} answered no {name}: {read:?}"))
    };
    Ok((field("job")?, field("state")?))
}

fn state(on: (&mut Driven, &mut Played), job: &str) -> Result<String, String> {
    let state = queried(on, "deferred:state", &args(&[("job", text(job))]))?;
    Ok(state.as_str().unwrap_or("absent").to_owned())
}

/// The allocations of `name` run with `run`, and what it answered.
fn measured(driven: &mut Driven, name: &str, run: &str) -> Result<(u64, Value), String> {
    let (usage, answered) = HEAP.measure(|| {
        called(
            driven,
            CallKind::Mutation,
            name,
            &args(&[("run", text(run))]),
        )
    });
    Ok((usage.blocks, answered?))
}

/// One store driven against the played deployment, and every law it broke.
struct Gate {
    driven: Driven,
    played: Played,
    failures: Vec<String>,
}

/// What the device did before its first push: the job id `defer` answered, and the misnamed
/// target's call it left waiting.
struct Committed {
    job: String,
    misnamed: u32,
}

/// What the deployment saw of `defer`'s record: how often it was pushed, the schedule ordinals it
/// carried, the records the misnamed run pushed, and the deployment's id of its job.
struct Pushes {
    records: usize,
    ordinals: usize,
    misnamed: usize,
    hosted: String,
}

impl Gate {
    fn report(&mut self, held: bool, what: String) {
        if !held {
            self.failures.push(what);
        }
    }

    fn committed(&mut self) -> Result<Committed, String> {
        // The session attaches first: the identity it reads places the store in its partition,
        // and the session starts again there once its reconnect clock fires.
        measured(&mut self.driven, "deferred:plain", "warm")?;
        self.played.exchange(&mut self.driven)?;
        self.driven.step += 60_000;
        self.driven.drive(Vec::new())?;
        self.played.exchange(&mut self.driven)?;
        let driven = &mut self.driven;
        measured(driven, "deferred:plain", "warm")?;
        measured(driven, "deferred:defer", "warm")?;
        measured(driven, "deferred:plain", "plain")?;
        let (_, job) = measured(driven, "deferred:defer", "a")?;
        let job = job.as_str().unwrap_or("").to_owned();
        // The socket closes before the push reaches the deployment.
        driven.wire.clear();
        driven.drive(vec![CoreInput::Closed {
            socket: self.played.socket,
            reason: "the gate reads the job before its push".to_owned(),
            code: None,
        }])?;
        let (named, held) = read((&mut self.driven, &mut self.played), "a")?;
        let misnamed = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Call {
            call: misnamed,
            request: request(
                CallKind::Mutation,
                "deferred:defer",
                &args(&[("run", text("typo")), ("misnamed", Value::Boolean(true))]),
            ),
        }])?;
        let early = self.driven.settled(misnamed);
        self.report(
            job.starts_with("_scheduled_functions|"),
            format!("defer answered {job}, not an id of the device's"),
        );
        self.report(
            named == job && held == "pending",
            format!("before its push the row names {named} in state {held}"),
        );
        self.report(
            early.is_none(),
            format!("a misnamed target answered {early:?} with its deployment out of reach"),
        );
        Ok(Committed { job, misnamed })
    }

    fn applied(&mut self, job: &str, misnamed: u32) -> Result<Pushes, String> {
        self.driven.step += 60_000;
        self.driven.drive(Vec::new())?;
        self.played.exchange(&mut self.driven)?;
        let refused = answered(&mut self.driven, misnamed, "deferred:defer");
        self.report(
            matches!(&refused, Err(error) if error.contains(MISNAMED)),
            format!("a misnamed target answered {refused:?}, not the deployment's refusal"),
        );
        let answered = &self.played.pushed;
        let defers: Vec<&Pushed> = answered
            .iter()
            .filter(|pushed| pushed.function == "deferred:defer" && pushed.args["run"] == "a")
            .collect();
        let pushes = Pushes {
            records: defers.len(),
            ordinals: defers.iter().map(|pushed| pushed.schedules).sum(),
            misnamed: answered
                .iter()
                .filter(|pushed| pushed.args["run"] == "typo")
                .count(),
            hosted: defers
                .first()
                .and_then(|pushed| pushed.jobs.first())
                .cloned()
                .unwrap_or_default(),
        };
        let settled = state((&mut self.driven, &mut self.played), job)?;
        let through = state((&mut self.driven, &mut self.played), &pushes.hosted)?;
        let Pushes {
            records,
            ordinals,
            misnamed,
            hosted,
        } = &pushes;
        self.report(
            *records == 1 && *ordinals == 1,
            format!("defer's record pushed {records} times with {ordinals} schedule ordinals"),
        );
        self.report(
            *misnamed == 0,
            format!("the misnamed run pushed {misnamed} records"),
        );
        self.report(
            settled == "success",
            format!("once applied the device's job {job} reads {settled}"),
        );
        self.report(
            through == "success",
            format!("the deployment's id {hosted} reads {through} on the device"),
        );
        Ok(pushes)
    }

    fn canceled(&mut self, job: &str, hosted: &str) -> Result<(), String> {
        called(
            &mut self.driven,
            CallKind::Mutation,
            "deferred:cancel",
            &args(&[("job", text(job))]),
        )?;
        let canceled = state((&mut self.driven, &mut self.played), job)?;
        self.played.exchange(&mut self.driven)?;
        let named: Vec<String> = self
            .played
            .pushed
            .iter()
            .filter(|pushed| pushed.function == "deferred:cancel")
            .map(|pushed| pushed.args["job"].as_str().unwrap_or("").to_owned())
            .collect();
        self.report(
            canceled == "canceled" && named == [hosted],
            format!(
                "cancel left {canceled} and its records named {named:?}, the deployment's id {hosted}"
            ),
        );
        Ok(())
    }

    /// A replicated query of the deployment's own table is refused as the deployment refuses it.
    fn hosted_table(&mut self) {
        let read = queried(
            (&mut self.driven, &mut self.played),
            "deferred:logged",
            &Value::Object(Object::new()),
        );
        self.report(
            matches!(&read, Err(error) if error
                == "EMBEDDED_UNSUPPORTED: Replicated functions cannot access non-replicated table deferredLog."),
            format!("a read of the hosted table deferredLog answered {read:?}"),
        );
    }

    fn refused(&mut self) -> Result<(), String> {
        let refused = called(
            &mut self.driven,
            CallKind::Mutation,
            "deferred:defer",
            &args(&[("run", text("refused"))]),
        )?;
        let refused = refused.as_str().unwrap_or("").to_owned();
        self.played.exchange(&mut self.driven)?;
        let failed = state((&mut self.driven, &mut self.played), &refused)?;
        self.report(
            failed == "failed",
            format!("a refused record's job reads {failed}"),
        );
        Ok(())
    }
}

/// The deferred calls compared when replication stops on `n` mutations the deployment answers,
/// each held behind a push it has not answered, and every one runs on the device again, for no
/// deployment is left to answer it (docs/spec/mutations/online.yaml, Offline).
fn recalled(pack: &str, dir: &Path, n: u32, abandon: bool) -> Result<u64, String> {
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("recalled-{n}-{abandon}")),
        true,
        &|_| Ok(()),
    )?;
    let mut played = Played::default();
    measured(&mut driven, "deferred:plain", "warm")?;
    // The session attaches in the identity's partition, then starts again there once its
    // reconnect clock fires, as `committed` and `applied` drive it.
    played.exchange(&mut driven)?;
    driven.step += 60_000;
    driven.drive(Vec::new())?;
    played.exchange(&mut driven)?;
    driven.drive(vec![CoreInput::Closed {
        socket: played.socket,
        reason: "the gate starts the session again".to_owned(),
        code: None,
    }])?;
    driven.step += 60_000;
    driven.drive(Vec::new())?;
    played.exchange(&mut driven)?;
    measured(&mut driven, "deferred:plain", "held")?;
    let misnamed = args(&[
        ("run", text("recalled")),
        ("misnamed", Value::Boolean(true)),
    ]);
    let calls: Vec<u32> = (0..n).map(|_| driven.next_call()).collect();
    driven.drive(
        calls
            .iter()
            .map(|call| CoreInput::Call {
                call: *call,
                request: request(CallKind::Mutation, "deferred:defer", &misnamed),
            })
            .collect(),
    )?;
    if let Some(answer) = calls.iter().find_map(|call| driven.settled(*call)) {
        return Err(format!(
            "a deferred mutation settled before the close: {answer:?}"
        ));
    }
    if abandon {
        driven.drive(
            calls
                .iter()
                .map(|call| CoreInput::Abandon { call: *call })
                .collect(),
        )?;
    }
    let before = driven.core.recall_visits();
    driven.wire.clear();
    let stop = driven.next_call();
    driven.drive(vec![CoreInput::Stop { call: stop }])?;
    let visits = driven.core.recall_visits() - before;
    if let Some(call) = calls.iter().find(|call| driven.settled(**call).is_none()) {
        return Err(format!("the recalled mutation {call} did not settle"));
    }
    Ok(visits)
}

fn laws(pack: &str, dir: &Path) -> Result<bool, String> {
    let mut gate = Gate {
        driven: Driven::opened(pack, &dir.join("scheduled"), true, &|_| Ok(()))?,
        played: Played::default(),
        failures: Vec::new(),
    };
    let committed = gate.committed()?;
    let pushes = gate.applied(&committed.job, committed.misnamed)?;
    gate.canceled(&committed.job, &pushes.hosted)?;
    gate.refused()?;
    gate.hosted_table();
    let n = 50;
    let recalls = super::linear(
        "S2",
        "recalled deferred mutations",
        "deferred calls the recall examines",
        u64::from(n),
        recalled(pack, dir, n, false)?,
        recalled(pack, dir, 10 * n, false)?,
    );
    let abandoned = recalled(pack, dir, n, true)?;
    println!(
        "{}",
        super::gate(
            "S2",
            "abandoned deferred mutations",
            "deferred calls the recall examines",
            (1, 1),
            (abandoned, abandoned),
            "every one is recalled",
            abandoned == u64::from(n),
        )
    );
    let failures = gate.failures;
    let pass = failures.is_empty();
    println!(
        "{}",
        super::gate(
            "S1",
            "hosted schedule",
            "laws broken",
            (1, 1),
            (failures.len(), failures.len()),
            "0",
            pass,
        )
    );
    for failure in &failures {
        eprintln!("schedule: {failure}");
    }
    Ok(pass & recalls & (abandoned == u64::from(n)))
}

/// `schedule <pack> [dir]`: the hosted schedule laws alone.
pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale schedule <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("schedule-scale"),
        std::path::PathBuf::from,
    );
    let measured = laws(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("schedule: {error}");
            ExitCode::FAILURE
        }
    }
}
