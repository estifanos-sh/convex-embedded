//! `masked <pack> [dir]`: a hosted watch the deployment refused, then a write of this device to a
//! row its run reads (docs/spec/queries/watches.yaml, `OwnWrites`, Refused, Settled):
//!
//! - while the write is pending its own run answers over the refusal;
//! - once the deployment applied it, until results reach its commit, its own run still answers;
//! - results at its commit answering nothing new, the refusal from before it answers, as Convex's
//!   unchanged error does once a mutation is reflected, again and a turn later;
//! - a heal at the commit that a newer push holds back shows no refusal, then the healed copy
//!   (docs/spec/sync/pages.yaml, Quiet);
//! - a refusal answered after the commit answers at once;
//! - a write elsewhere in its table holds the refusal back until released, then the refusal answers,
//!   a row another held query lists, which the release keeps unchanged, too;
//! - and a call of it costs the same after `n` and `10n` writes to another table.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::gate;
use crate::HEAP;

const RUN: &str = "masked";
const LISTED: &str = "elsewhere";
const LATE: &str = "late";
const WATCH: u32 = 1;
const REFUSED: &str =
    r#"{"pages":[{"refused":"too heavy","code":"EMBEDDED_INVALID_ARGUMENT"}],"spans":[{"at":0}]}"#;

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale masked <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("masked-scale"),
        std::path::PathBuf::from,
    );
    let ran = cases(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("masked: {error}");
            ExitCode::FAILURE
        }
    }
}

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object)
}

/// How the deployment answers an open of `watch:window`.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Opens {
    /// A page it withholds, refused typed.
    #[default]
    Withheld,
    /// A run that throws a typed refusal, which Convex's query fails with.
    Failed,
    /// The rows of the run it holds.
    Healed,
}

/// A deployment answering every open of `watch:window` as `opens` says, applying the device's
/// inserts at the commits `commits` names, else at its next deployment time.
#[derive(Default)]
struct Deployment {
    socket: u32,
    version: u64,
    seen: u64,
    query_set: u64,
    opens: Vec<u64>,
    listed: Option<&'static str>,
    hi: f64,
    body: Option<&'static str>,
    reads: Vec<(u64, serde_json::Value)>,
    lists: Vec<u64>,
    late: Vec<u64>,
    answering: Opens,
    commits: std::collections::VecDeque<u64>,
    mints: BTreeMap<String, String>,
    rows: Vec<(String, String, f64)>,
    pushes: usize,
    minted: usize,
    applied: Option<Answer>,
}

impl Deployment {
    fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let base = frame["baseVersion"].as_u64().unwrap_or(0);
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                self.query_set = new;
                let mut updates = Vec::new();
                let mut held = 0;
                let modifications = frame["modifications"].as_array().map_or_default(Vec::len);
                for change in frame["modifications"].as_array().into_iter().flatten() {
                    let query = change["queryId"].as_u64().unwrap_or(0);
                    if change["type"] == "Remove" {
                        self.opens.retain(|open| *open != query);
                        self.reads.retain(|(read, _)| *read != query);
                        self.lists.retain(|list| *list != query);
                    }
                    if change["type"] != "Add" {
                        continue;
                    }
                    let request = &change["args"][0]["request"];
                    if request["kind"] == "open" && request["args"]["run"] == LATE {
                        self.late.push(query);
                        continue;
                    }
                    updates.push(match request["kind"].as_str() {
                        Some("identity") => Self::updated(query, &super::driver::signed_out()),
                        Some("resolve") => Self::updated(query, &self.resolve(request)),
                        Some("rows") => {
                            self.reads.push((query, request.clone()));
                            self.fetched(query, request)?
                        }
                        Some("open") if request["args"]["run"] == LISTED => {
                            self.lists.push(query);
                            self.listing(query)
                        }
                        Some("open") => {
                            self.opens.push(query);
                            self.open(query)
                        }
                        Some(kind @ ("markers" | "status" | "chunks")) => {
                            held += 1;
                            Self::updated(query, Self::unheld(kind))
                        }
                        kind => return Err(format!("the device asked a {kind:?} read")),
                    });
                }
                if held > 0 && held == modifications {
                    return Ok(Some(self.held((base, new), &updates)));
                }
                Ok(Some(self.transition((base, new), &updates)))
            }
            Some("Mutation") => {
                let request = &frame["args"][0]["request"];
                let at = self.commits.pop_front().unwrap_or(self.version + 1);
                let mut answers = Vec::new();
                for record in request["records"].as_array().into_iter().flatten() {
                    let counter = record["counter"].as_i64().unwrap_or(-1);
                    self.pushes += 1;
                    let run = record["args"]["run"].as_str().unwrap_or(RUN).to_owned();
                    let from = record["args"]["from"].as_f64().unwrap_or(1.0);
                    let (mut rows, mut inserts) = (Vec::new(), Vec::new());
                    for (ordinal, insert) in record["inserts"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .enumerate()
                    {
                        self.minted += 1;
                        let id = super::store::convex_id(self.minted);
                        if let Some(minted) = insert["localId"].as_str() {
                            self.mints.insert(minted.to_owned(), id.clone());
                        }
                        let table = insert["table"].as_str().unwrap_or("watch");
                        let n = from + f64::from(u32::try_from(ordinal).unwrap_or(u32::MAX));
                        rows.push(format!(
                            r#"{{"op":"put","table":"{table}","rowId":"{id}","fields":{{"_id":"{id}","_creationTime":1,"run":"{run}","n":{n},"body":"{n}:xx"}},"plainHash":"h{id}"}}"#
                        ));
                        inserts.push(format!(
                            r#"{{"ordinal":{ordinal},"table":"{table}","id":"{id}"}}"#
                        ));
                        if table == "watch" {
                            self.rows.push((id, run.clone(), n));
                        }
                    }
                    answers.push(format!(
                        r#"{{"outcome":"none","readyThrough":{counter},"rows":[{}],"effects":{{"inserts":[{}],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                        rows.join(","),
                        inserts.join(",")
                    ));
                }
                Ok(Some(format!(
                    r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192}},"ts":"{}"}}"#,
                    frame["requestId"].as_u64().unwrap_or(0),
                    answers.join(","),
                    super::driver::timestamp(at),
                )))
            }
            _ => Ok(None),
        }
    }

    /// docs/spec/sync/pages.yaml, Echo
    fn resolve(&self, request: &serde_json::Value) -> String {
        let named = request["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| {
                row["lineage"]
                    .as_str()
                    .and_then(|lineage| self.mints.get(lineage))
                    .map_or_else(|| "null".to_owned(), |hosted| format!(r#""{hosted}""#))
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(r#"{{"named":[{named}]}}"#)
    }

    /// The page of `run`'s window of rows the deployment holds.
    fn page(&self, run: &str) -> String {
        let (mut members, mut changes, mut spliced) = (Vec::new(), Vec::new(), Vec::new());
        let held = self
            .rows
            .iter()
            .filter(|(_, of, n)| of == run && (0.0..self.hi).contains(n));
        for (index, (id, _, n)) in held.enumerate() {
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":1,"run":"{run}","n":{n},"body":"{}"}}}}"#,
                self.body.map_or_else(|| format!("{n}:xx"), str::to_owned)
            ));
            spliced.push(format!(
                r#"{{"path":"/{index}","table":"watch","rowId":"{id}"}}"#
            ));
        }
        format!(
            r#"{{"members":[{}],"changes":[{}],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"w{}"}}"#,
            members.join(","),
            changes.join(","),
            vec!["null"; spliced.len()].join(","),
            spliced.join(","),
            members.len()
        )
    }

    fn open(&self, query: u64) -> String {
        match self.answering {
            Opens::Withheld => Self::updated(query, REFUSED),
            Opens::Failed => format!(
                r#"{{"type":"QueryFailed","queryId":{query},"errorMessage":"too heavy","logLines":[],"errorData":{{"code":"EMBEDDED_INVALID_ARGUMENT","message":"too heavy"}}}}"#
            ),
            Opens::Healed => Self::updated(
                query,
                &format!(r#"{{"pages":[{}],"spans":[{{"at":0}}]}}"#, self.page(RUN)),
            ),
        }
    }

    fn listing(&self, query: u64) -> String {
        Self::updated(
            query,
            &format!(
                r#"{{"pages":[{}],"spans":[{{"at":0}}]}}"#,
                self.page(LISTED)
            ),
        )
    }

    fn fetched(&self, query: u64, request: &serde_json::Value) -> Result<String, String> {
        let page = serde_json::from_str(&self.page(self.listed.unwrap_or(RUN)))
            .map_err(|error| error.to_string())?;
        Ok(Self::updated(
            query,
            &super::driver::fetched(&page, request)?,
        ))
    }

    fn updated(query: u64, value: &str) -> String {
        format!(r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#)
    }

    /// A transition to the next deployment time, the query set moving from `from` to `to`.
    fn transition(&mut self, (from, to): (u64, u64), updates: &[String]) -> String {
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{from},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{to},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(self.seen),
            super::driver::timestamp(self.version + 1),
            updates.join(","),
        );
        self.version += 1;
        self.seen = self.version;
        text
    }

    /// A held read's answer while the device holds no field the deployment folded.
    fn unheld(kind: &str) -> &'static str {
        match kind {
            "markers" => r#"{"markers":[]}"#,
            "status" => r#"{"status":null}"#,
            _ => r#"{"kind":"unstarted","row":{"digest":"0"}}"#,
        }
    }

    /// The held reads' first answers, at the deployment time the device last saw: they move no
    /// data, so the commits the gates time stay ahead of what the device reached.
    fn held(&self, (from, to): (u64, u64), updates: &[String]) -> String {
        let ts = super::driver::timestamp(self.seen);
        format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{from},"identity":0,"ts":"{ts}"}},"endVersion":{{"querySet":{to},"identity":0,"ts":"{ts}"}},"modifications":[{}]}}"#,
            updates.join(","),
        )
    }

    fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let pushes = self.pushes;
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.socket = socket;
                        self.seen = 0;
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        if let Some(text) = self.reply(&message)? {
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
            if self.pushes != pushes {
                self.applied = Some(answered(driven));
            }
        }
    }

    /// A transition to the deployment time `at`, else the next, answering every open again when
    /// `again`, or nothing new.
    fn turn(&mut self, driven: &mut Driven, at: Option<u64>, again: bool) -> Result<(), String> {
        if let Some(at) = at {
            self.version = at.saturating_sub(1).max(self.version);
        }
        let updates: Vec<String> = if again {
            self.opens.iter().map(|query| self.open(*query)).collect()
        } else {
            Vec::new()
        };
        let text = self.transition((self.query_set, self.query_set), &updates);
        driven.drive(vec![CoreInput::Frame {
            socket: self.socket,
            text: text.into(),
        }])?;
        self.answer(driven)
    }

    fn opened(&mut self, driven: &mut Driven) -> Result<(), String> {
        let updates: Vec<String> = std::mem::take(&mut self.late)
            .into_iter()
            .map(|query| {
                Self::updated(
                    query,
                    r#"{"pages":[{"members":[],"changes":[],"files":[],"result":[],"resultRows":[],"resultHash":"late"}],"spans":[{"at":0}]}"#,
                )
            })
            .collect();
        let text = self.transition((self.query_set, self.query_set), &updates);
        driven.drive(vec![CoreInput::Frame {
            socket: self.socket,
            text: text.into(),
        }])?;
        self.answer(driven)
    }

    fn relisted(&mut self, driven: &mut Driven, at: u64) -> Result<(), String> {
        self.version = at.saturating_sub(1).max(self.version);
        let mut updates = self
            .reads
            .iter()
            .map(|(query, request)| self.fetched(*query, request))
            .collect::<Result<Vec<_>, _>>()?;
        updates.extend(self.lists.iter().map(|query| self.listing(*query)));
        let text = self.transition((self.query_set, self.query_set), &updates);
        driven.drive(vec![CoreInput::Frame {
            socket: self.socket,
            text: text.into(),
        }])?;
        self.answer(driven)
    }
}

/// What the watch last answered.
#[derive(PartialEq, Eq)]
enum Answer {
    Nothing,
    Refused,
    Rows(usize),
    Other,
}

impl Answer {
    fn name(&self) -> String {
        match self {
            Self::Nothing => "nothing".to_owned(),
            Self::Refused => "the refusal".to_owned(),
            Self::Rows(rows) => format!("{rows} rows"),
            Self::Other => "another answer".to_owned(),
        }
    }
}

fn refusal(answer: Option<&CoreAnswer>) -> bool {
    matches!(answer, Some(CoreAnswer::Threw { failure })
        if failure.code.as_deref() == Some("EMBEDDED_INVALID_ARGUMENT"))
}

fn answered(driven: &Driven) -> Answer {
    let last = driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.subscribers.contains(&WATCH))
        .and_then(|publication| publication.answer.as_ref());
    match last {
        None => Answer::Nothing,
        answer if refusal(answer) => Answer::Refused,
        Some(CoreAnswer::Returned { value }) => match Value::decode(value) {
            Ok(Value::Array(rows)) => Answer::Rows(rows.len()),
            _ => Answer::Other,
        },
        Some(_) => Answer::Other,
    }
}

fn cases(pack: &str, dir: &Path) -> Result<bool, String> {
    let mut checks = standing(pack, &dir.join("standing"))?;
    checks.extend(behind(pack, &dir.join("behind"))?);
    checks.extend(after(pack, &dir.join("after"))?);
    checks.extend(released(pack, &dir.join("released"))?);
    checks.extend(restored(pack, &dir.join("restored"))?);
    let reported = report(&checks);
    Ok(kept(pack, dir)? && costs(pack, dir)? && reported)
}

fn costed(pack: &str, dir: &Path, n: usize) -> Result<(u64, u64), String> {
    let (mut driven, mut deployment) =
        started(pack, &dir.join(format!("cost-{n}")), Opens::Withheld)?;
    watched(&mut driven, &mut deployment)?;
    if answered(&driven) != Answer::Refused {
        return Err("the window was not refused".to_owned());
    }
    deployment.commits.push_back(deployment.version + 10);
    for from in (0..n).step_by(100) {
        let bulk = object(vec![
            ("run", Value::String("far".to_owned())),
            (
                "from",
                Value::Float64(f64::from(u32::try_from(from).unwrap_or(u32::MAX))),
            ),
            ("count", Value::Float64(100.0)),
        ]);
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "reads:bulk", &bulk),
        }])?;
        pushed(&mut driven, &mut deployment)?;
    }
    let window = object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(deployment.hi)),
    ]);
    let operations = driven.core.store_operations();
    let (usage, called) = HEAP.measure(|| {
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Query, "watch:window", &window),
        }])?;
        deployment.answer(&mut driven)?;
        Ok::<_, String>(refusal(driven.settled(call).as_ref()))
    });
    if !called? {
        return Err("the call of the refused window did not answer the refusal".to_owned());
    }
    Ok((driven.core.store_operations() - operations, usage.blocks))
}

fn costs(pack: &str, dir: &Path) -> Result<bool, String> {
    const N: usize = 100;
    let (operations, blocks) = costed(pack, dir, N)?;
    let (operations_10, blocks_10) = costed(pack, dir, 10 * N)?;
    println!(
        "masked: a refused call after {N} and {} writes elsewhere: {operations} and {operations_10} store operations; {blocks} and {blocks_10} blocks",
        10 * N
    );
    let n = N as u64;
    let mut pass = super::flat(
        "D25",
        "a refused call after applied writes to another table",
        "store operations",
        n,
        operations,
        operations_10,
    );
    pass &= super::flat(
        "D25",
        "a refused call after applied writes to another table",
        "allocations",
        n,
        blocks,
        blocks_10,
    );
    Ok(pass)
}

type Check = (&'static str, bool, Answer);

/// A core over `pack` connected to a deployment answering opens as `answering` says.
fn started(pack: &str, dir: &Path, answering: Opens) -> Result<(Driven, Deployment), String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let call = driven.next_call();
    driven.drive(vec![
        CoreInput::Jobs { local: true },
        CoreInput::Start {
            call,
            options: super::device::remote_options(&root)?,
        },
    ])?;
    let mut deployment = Deployment {
        hi: 10.0,
        answering,
        ..Deployment::default()
    };
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    Ok((driven, deployment))
}

fn watched(driven: &mut Driven, deployment: &mut Deployment) -> Result<(), String> {
    windowed(driven, deployment, (WATCH, RUN))
}

fn windowed(
    driven: &mut Driven,
    deployment: &mut Deployment,
    (watch, run): (u32, &str),
) -> Result<(), String> {
    let window = object(vec![
        ("run", Value::String(run.to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(deployment.hi)),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, "watch:window", &window),
        hosted: true,
    }])?;
    deployment.answer(driven)
}

/// Inserts row 1 of `run` on the device, a row the watch reads when `run` is its own.
fn seeded(driven: &mut Driven, run: &str) -> Result<(), String> {
    let seed = object(vec![
        ("run", Value::String(run.to_owned())),
        ("count", Value::Float64(1.0)),
        ("bytes", Value::Float64(4.0)),
        ("from", Value::Float64(1.0)),
    ]);
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "watch:seed", &seed),
    }])
}

fn pushed(driven: &mut Driven, deployment: &mut Deployment) -> Result<Answer, String> {
    let pushes = deployment.pushes;
    deployment.answer(driven)?;
    if deployment.pushes == pushes {
        return Err("the device pushed no insert".to_owned());
    }
    Ok(deployment.applied.take().unwrap_or(Answer::Nothing))
}

/// A withheld page's refusal standing through the write's commit.
fn standing(pack: &str, dir: &Path) -> Result<Vec<Check>, String> {
    let (mut driven, mut deployment) = started(pack, dir, Opens::Withheld)?;
    watched(&mut driven, &mut deployment)?;
    let refused = answered(&driven);
    seeded(&mut driven, RUN)?;
    let pending = answered(&driven);
    let applied = pushed(&mut driven, &mut deployment)?;
    deployment.turn(&mut driven, None, false)?;
    let reflected = answered(&driven);
    deployment.turn(&mut driven, None, true)?;
    let again = answered(&driven);
    deployment.turn(&mut driven, None, false)?;
    let after = answered(&driven);
    Ok(vec![
        (
            "the refused page's watch answers the refusal",
            refused == Answer::Refused,
            refused,
        ),
        (
            "a pending write to a row it reads answers over the refusal",
            pending == Answer::Rows(1),
            pending,
        ),
        (
            "the write applied, before results reach its commit, its own run answers",
            applied == Answer::Rows(1),
            applied,
        ),
        (
            "results at its commit answering nothing new, the refusal answers",
            reflected == Answer::Refused,
            reflected,
        ),
        (
            "the page refused again after the write's commit answers the refusal",
            again == Answer::Refused,
            again,
        ),
        (
            "a turn later, the refusal still answers",
            after == Answer::Refused,
            after,
        ),
    ])
}

/// A failing query healed by the write at a transition at its commit, which a newer push the
/// deployment answered before it holds back (docs/spec/sync/pages.yaml, Quiet).
fn behind(pack: &str, dir: &Path) -> Result<Vec<Check>, String> {
    let (mut driven, mut deployment) = started(pack, dir, Opens::Failed)?;
    watched(&mut driven, &mut deployment)?;
    let refused = answered(&driven);
    let first = deployment.version + 10;
    let newer = deployment.version + 20;
    deployment.commits.extend([first, newer]);
    seeded(&mut driven, RUN)?;
    pushed(&mut driven, &mut deployment)?;
    seeded(&mut driven, "elsewhere")?;
    pushed(&mut driven, &mut deployment)?;
    let healing = driven.published.as_ref().map_or_default(Vec::len);
    deployment.answering = Opens::Healed;
    deployment.turn(&mut driven, Some(first), true)?;
    let held = answered(&driven);
    deployment.turn(&mut driven, Some(newer), false)?;
    deployment.turn(&mut driven, None, false)?;
    let healed = answered(&driven);
    let swapped = driven
        .published
        .iter()
        .flatten()
        .skip(healing)
        .filter(|publication| publication.subscribers.contains(&WATCH))
        .any(|publication| refusal(publication.answer.as_ref()));
    let swapped = if swapped {
        Answer::Refused
    } else {
        Answer::Nothing
    };
    Ok(vec![
        (
            "a failing query's watch answers its refusal",
            refused == Answer::Refused,
            refused,
        ),
        (
            "healed at the write's commit behind a newer push, its own run still answers",
            held == Answer::Rows(1),
            held,
        ),
        (
            "results at the newer push, the healed copy answers",
            healed == Answer::Rows(1),
            healed,
        ),
        (
            "from the heal on, no refusal answers",
            swapped == Answer::Nothing,
            swapped,
        ),
    ])
}

/// A refusal first answered after the write's commit, which answers at once.
fn after(pack: &str, dir: &Path) -> Result<Vec<Check>, String> {
    let (mut driven, mut deployment) = started(pack, dir, Opens::Failed)?;
    seeded(&mut driven, RUN)?;
    let commit = deployment.version + 10;
    deployment.commits.push_back(commit);
    pushed(&mut driven, &mut deployment)?;
    deployment.version = deployment.version.max(commit);
    watched(&mut driven, &mut deployment)?;
    let refused = answered(&driven);
    Ok(vec![(
        "a refusal answered after the write's commit answers at once",
        refused == Answer::Refused,
        refused,
    )])
}

fn released(pack: &str, dir: &Path) -> Result<Vec<Check>, String> {
    let (mut driven, mut deployment) = started(pack, dir, Opens::Withheld)?;
    watched(&mut driven, &mut deployment)?;
    let refused = answered(&driven);
    let (first, second) = (deployment.version + 10, deployment.version + 20);
    deployment.commits.extend([first, second]);
    seeded(&mut driven, RUN)?;
    pushed(&mut driven, &mut deployment)?;
    seeded(&mut driven, "elsewhere")?;
    pushed(&mut driven, &mut deployment)?;
    deployment.turn(&mut driven, Some(first), false)?;
    let held = answered(&driven);
    deployment.turn(&mut driven, Some(second), false)?;
    deployment.turn(&mut driven, None, false)?;
    let after = answered(&driven);
    Ok(vec![
        (
            "the refused page's watch answers the refusal",
            refused == Answer::Refused,
            refused,
        ),
        (
            "run again over an unreleased write to its table, its own run answers",
            held != Answer::Refused && held != Answer::Nothing,
            held,
        ),
        (
            "that write released, the refusal answers",
            after == Answer::Refused,
            after,
        ),
    ])
}

/// A write to a row another held query lists holding the refusal back, released as that list
/// last answered it, unchanged, once a late open lets the release run.
fn restored(pack: &str, dir: &Path) -> Result<Vec<Check>, String> {
    let (mut driven, mut deployment) = started(pack, dir, Opens::Withheld)?;
    deployment.listed = Some(LISTED);
    deployment
        .rows
        .push((super::store::convex_id(1 << 20), LISTED.to_owned(), 0.0));
    watched(&mut driven, &mut deployment)?;
    windowed(&mut driven, &mut deployment, (WATCH + 1, LISTED))?;
    let commit = deployment.version + 10;
    deployment.commits.push_back(commit);
    seeded(&mut driven, LISTED)?;
    pushed(&mut driven, &mut deployment)?;
    windowed(&mut driven, &mut deployment, (WATCH + 2, LATE))?;
    deployment.relisted(&mut driven, commit)?;
    let held = answered(&driven);
    deployment.opened(&mut driven)?;
    deployment.turn(&mut driven, None, false)?;
    deployment.turn(&mut driven, None, false)?;
    let after = answered(&driven);
    Ok(vec![
        (
            "run again over an unreleased write to a listed row of its table, its own run answers",
            held != Answer::Refused && held != Answer::Nothing,
            held,
        ),
        (
            "that write released unchanged, the refusal answers",
            after == Answer::Refused,
            after,
        ),
    ])
}

fn bulk(driven: &mut Driven, deployment: &mut Deployment, rows: usize) -> Result<(), String> {
    for from in (0..rows).step_by(100) {
        let seed = object(vec![
            ("run", Value::String(LISTED.to_owned())),
            ("count", Value::Float64(100.0)),
            ("bytes", Value::Float64(4.0)),
            (
                "from",
                Value::Float64(f64::from(u32::try_from(from + 1).unwrap_or(u32::MAX))),
            ),
        ]);
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "watch:seed", &seed),
        }])?;
        pushed(driven, deployment)?;
    }
    Ok(())
}

fn bumped(driven: &mut Driven, deployment: &mut Deployment, rows: usize) -> Result<(), String> {
    for n in 1..=rows {
        let bump = object(vec![
            ("run", Value::String(LISTED.to_owned())),
            (
                "n",
                Value::Float64(f64::from(u32::try_from(n).unwrap_or(u32::MAX))),
            ),
            ("body", Value::String("edited".to_owned())),
        ]);
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "watch:bump", &bump),
        }])?;
        pushed(driven, deployment)?;
    }
    Ok(())
}

struct Released {
    runs: u64,
    visits: u64,
    rows: u64,
    refusal: Answer,
}

/// The runs of a watch that is not refused while `rows` rows a held query lists, which this
/// device inserted or edited, are released unchanged (docs/spec/queries/watches.yaml, `OwnWrites`).
/// With `refused`, a watch the deployment refused reads the table too, and `idle` more watches of
/// the device alone read rows of other runs.
fn released_runs(
    pack: &str,
    dir: &Path,
    (rows, edited, refused): (usize, bool, bool),
    idle: u32,
) -> Result<Released, String> {
    let (mut driven, mut deployment) = started(pack, dir, Opens::Withheld)?;
    deployment.hi = f64::from(u32::try_from(rows + 1).unwrap_or(u32::MAX));
    deployment.listed = Some(LISTED);
    if edited {
        deployment.body = Some("edited");
        for n in 1..=rows {
            deployment.rows.push((
                super::store::convex_id((1 << 20) + n),
                LISTED.to_owned(),
                f64::from(u32::try_from(n).unwrap_or(u32::MAX)),
            ));
        }
    }
    if refused {
        watched(&mut driven, &mut deployment)?;
    }
    for at in 0..idle {
        let point = object(vec![
            ("run", Value::String(format!("idle{at}"))),
            ("n", Value::Float64(0.0)),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch: WATCH + 10 + at,
            provider: 0,
            request: request(CallKind::Query, "local/shapes:point", &point),
            hosted: false,
        }])?;
    }
    windowed(&mut driven, &mut deployment, (WATCH + 1, LISTED))?;
    if edited {
        bumped(&mut driven, &mut deployment, rows)?;
    } else {
        bulk(&mut driven, &mut deployment, rows)?;
    }
    windowed(&mut driven, &mut deployment, (WATCH + 2, LATE))?;
    let commit = deployment.version + 10;
    let runs = driven.core.watch_runs();
    let visited = driven.core.watch_kept_visits();
    driven.heard = Some(Vec::new());
    deployment.relisted(&mut driven, commit)?;
    deployment.opened(&mut driven)?;
    for _ in 0..rows / 256 + 3 {
        deployment.turn(&mut driven, None, false)?;
    }
    let released = driven
        .heard
        .iter()
        .flatten()
        .map(|effect| match effect {
            CoreEffect::Tick { tick } => u64::from(tick.rows_applied),
            _ => 0,
        })
        .sum();
    Ok(Released {
        runs: driven.core.watch_runs() - runs,
        visits: driven.core.watch_kept_visits() - visited,
        rows: released,
        refusal: answered(&driven),
    })
}

fn kept(pack: &str, dir: &Path) -> Result<bool, String> {
    const N: usize = 300;
    let mut pass = true;
    for (edited, name) in [
        (false, "inserted rows released unchanged"),
        (true, "edited rows released unchanged"),
    ] {
        let small = released_runs(
            pack,
            &dir.join(format!("kept-{edited}-{N}")),
            (N, edited, false),
            0,
        )?;
        let large = released_runs(
            pack,
            &dir.join(format!("kept-{edited}-{}", 10 * N)),
            (10 * N, edited, false),
            0,
        )?;
        pass &= super::flat(
            "D26",
            &format!("runs of a watch not refused over {name}"),
            "runs",
            N as u64,
            small.runs,
            large.runs,
        );
        println!(
            "masked: {name}: {} and {} rows released at {N} and {} rows",
            small.rows,
            large.rows,
            10 * N
        );
        pass &= small.rows > 0 && large.rows > 0;
    }
    let (small, large) = (
        released_runs(pack, &dir.join("kept-idle-10"), (3, true, false), 10)?,
        released_runs(pack, &dir.join("kept-idle-100"), (3, true, false), 100)?,
    );
    pass &= super::flat(
        "R7",
        "watches a release tick of kept rows examines beside idle watches",
        "watches examined",
        10,
        small.visits,
        large.visits,
    );
    let refused = released_runs(pack, &dir.join("kept-refused"), (3, true, true), 0)?;
    pass &= report(&[(
        "a refused watch's run again over edited rows released unchanged, the refusal answers",
        refused.rows > 0 && refused.refusal == Answer::Refused,
        refused.refusal,
    )]);
    Ok(pass)
}

fn report(cases: &[Check]) -> bool {
    let mut pass = true;
    for (name, held, what) in cases {
        let count = u64::from(*held);
        println!(
            "{}",
            gate(
                "masked",
                name,
                "answers",
                (1, 1),
                (count, count),
                "= 1",
                *held
            )
        );
        if !held {
            eprintln!("masked: {name}: answered {}", what.name());
        }
        pass &= held;
    }
    pass
}
