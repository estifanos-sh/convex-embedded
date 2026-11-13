//! `masked <pack> [dir]`: a hosted watch the deployment refused, then a write of this device to a
//! row its run reads (docs/spec/queries/watches.yaml, `OwnWrites`, Refused, Settled):
//!
//! - while the write is pending its own run answers over the refusal;
//! - once the deployment applied it, until results reach its commit, its own run still answers;
//! - results at its commit answering nothing new, the refusal from before it answers, as Convex's
//!   unchanged error does once a mutation is reflected;
//! - the deployment refusing the page again after the commit, the refusal answers;
//! - and a turn later the refusal still answers.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{request, Driven};
use super::gate;

const RUN: &str = "masked";
const WATCH: u32 = 1;
const REFUSED: &str =
    r#"{"pages":[{"refused":"too heavy","code":"EMBEDDED_INVALID_ARGUMENT"}],"spans":[{"at":0}]}"#;

pub(super) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale masked <pack> [dir]");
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

/// A deployment refusing every open of `watch:window`, applying the device's inserts.
#[derive(Default)]
struct Deployment {
    socket: u32,
    version: u64,
    seen: u64,
    query_set: u64,
    opens: Vec<u64>,
    mints: BTreeMap<String, String>,
    pushed: bool,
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
                for change in frame["modifications"].as_array().into_iter().flatten() {
                    let query = change["queryId"].as_u64().unwrap_or(0);
                    if change["type"] == "Remove" {
                        self.opens.retain(|open| *open != query);
                    }
                    if change["type"] != "Add" {
                        continue;
                    }
                    let request = &change["args"][0]["request"];
                    let value = match request["kind"].as_str() {
                        Some("identity") => super::driver::signed_out(),
                        Some("resolve") => self.resolve(request),
                        Some("open") => {
                            self.opens.push(query);
                            REFUSED.to_owned()
                        }
                        kind => return Err(format!("the device asked a {kind:?} read")),
                    };
                    updates.push(Self::updated(query, &value));
                }
                Ok(Some(self.transition((base, new), &updates)))
            }
            Some("Mutation") => {
                let request = &frame["args"][0]["request"];
                let answers: Vec<String> = request["records"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|record| {
                        let counter = record["counter"].as_i64().unwrap_or(-1);
                        let id = super::store::convex_id(1);
                        if let Some(minted) = record["inserts"][0]["localId"].as_str() {
                            self.mints.insert(minted.to_owned(), id.clone());
                        }
                        self.pushed = true;
                        format!(
                            r#"{{"outcome":"none","readyThrough":{counter},"rows":[{{"op":"put","table":"watch","rowId":"{id}","fields":{{"_id":"{id}","_creationTime":1,"run":"{RUN}","n":1,"body":"1:xx"}},"plainHash":"h"}}],"effects":{{"inserts":[{{"ordinal":0,"table":"watch","id":"{id}"}}],"schedules":[],"uploads":[],"revisions":[]}}}}"#
                        )
                    })
                    .collect();
                Ok(Some(format!(
                    r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192}},"ts":"{}"}}"#,
                    frame["requestId"].as_u64().unwrap_or(0),
                    answers.join(","),
                    super::driver::timestamp(self.version + 1),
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

    fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let pushed = self.pushed;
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
            if self.pushed && !pushed {
                self.applied = Some(answered(driven));
            }
        }
    }

    /// A transition re-answering every open with `value`, or answering nothing new when `None`.
    fn turn(&mut self, driven: &mut Driven, value: Option<&str>) -> Result<(), String> {
        let updates: Vec<String> = value.map_or_else(Vec::new, |value| {
            self.opens
                .iter()
                .map(|query| Self::updated(*query, value))
                .collect()
        });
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

fn answered(driven: &Driven) -> Answer {
    let last = driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.subscribers.contains(&WATCH));
    match last.and_then(|publication| publication.answer.as_ref()) {
        None => Answer::Nothing,
        Some(CoreAnswer::Threw { failure })
            if failure.code.as_deref() == Some("EMBEDDED_INVALID_ARGUMENT") =>
        {
            Answer::Refused
        }
        Some(CoreAnswer::Returned { value }) => match Value::decode(value) {
            Ok(Value::Array(rows)) => Answer::Rows(rows.len()),
            _ => Answer::Other,
        },
        Some(_) => Answer::Other,
    }
}

fn cases(pack: &str, dir: &Path) -> Result<bool, String> {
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
    let mut deployment = Deployment::default();
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let window = object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(10.0)),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: WATCH,
        provider: 0,
        request: request(CallKind::Query, "watch:window", &window),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let refused = answered(&driven);
    let seed = object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("count", Value::Float64(1.0)),
        ("bytes", Value::Float64(4.0)),
        ("from", Value::Float64(1.0)),
    ]);
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: request(CallKind::Mutation, "watch:seed", &seed),
    }])?;
    let pending = answered(&driven);
    deployment.answer(&mut driven)?;
    if !deployment.pushed {
        return Err("the device pushed no insert".to_owned());
    }
    let applied = deployment.applied.take().unwrap_or(Answer::Nothing);
    deployment.turn(&mut driven, None)?;
    let reflected = answered(&driven);
    deployment.turn(&mut driven, Some(REFUSED))?;
    let again = answered(&driven);
    deployment.turn(&mut driven, None)?;
    let after = answered(&driven);
    Ok(report(&[
        (
            "the refused page's watch answers the refusal",
            refused == Answer::Refused,
            &refused,
        ),
        (
            "a pending write to a row it reads answers over the refusal",
            pending == Answer::Rows(1),
            &pending,
        ),
        (
            "the write applied, before results reach its commit, its own run answers",
            applied == Answer::Rows(1),
            &applied,
        ),
        (
            "results at its commit answering nothing new, the refusal answers",
            reflected == Answer::Refused,
            &reflected,
        ),
        (
            "the page refused again after the write's commit answers the refusal",
            again == Answer::Refused,
            &again,
        ),
        (
            "a turn later, the refusal still answers",
            after == Answer::Refused,
            &after,
        ),
    ]))
}

fn report(cases: &[(&str, bool, &Answer)]) -> bool {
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
