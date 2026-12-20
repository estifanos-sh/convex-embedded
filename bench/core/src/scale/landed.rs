//! The deployment `watched`'s landed read plays against, answering by hand: a watch of an id no
//! mapping names, the insert the device files under it and its settlement landing it
//! (docs/spec/sync/pages.yaml, Echo, Applied).

use bench_driver::scale::driver::TRACE;
use std::collections::{BTreeMap, VecDeque};
use std::path::Path;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};

const RUN: &str = "stand";

const READ: u32 = 5;
const HIDDEN: &str = "hidden";

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object)
}

/// Whether the deployment's row `at` is filtered out: the first page's read and three of every
/// seven rows after it.
const fn hidden(at: u32) -> bool {
    at < READ || at % 7 >= 4
}

struct Deployment {
    count: u32,
    socket: u32,
    version: u64,
    seen: u64,
    served: super::driver::Served,
    identified: bool,
    query_set: u64,
    inserts: VecDeque<u32>,
    windows: Vec<(u64, serde_json::Value)>,
    mints: BTreeMap<String, String>,
}

impl Deployment {
    fn id(at: u32) -> String {
        super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX))
    }

    fn body(at: u32) -> String {
        if hidden(at) {
            return HIDDEN.to_owned();
        }
        format!("{at}:")
    }

    fn window(&self, request: &serde_json::Value) -> String {
        let args = &request["args"];
        let (lo, hi) = (
            args["lo"].as_f64().unwrap_or(0.0),
            args["hi"].as_f64().unwrap_or(0.0),
        );
        let (mut members, mut changes, mut spliced) = (Vec::new(), Vec::new(), Vec::new());
        let rows = (0..self.count).filter(|at| (lo..hi).contains(&f64::from(*at)));
        for (index, at) in rows.enumerate() {
            let id = Self::id(at);
            let body = Self::body(at);
            let n = f64::from(at);
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"{RUN}","n":{n},"body":"{body}"}}}}"#
            ));
            spliced.push(format!(
                r#"{{"path":"/{index}","table":"watch","rowId":"{id}"}}"#
            ));
        }
        format!(
            r#"{{"pages":[{{"members":[[{}]],"changes":[[{}]],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"w{}:{}"}}],"spans":[{{"at":0}}]}}"#,
            members.join(","),
            changes.join(","),
            vec!["null"; spliced.len()].join(","),
            spliced.join(","),
            args["lo"],
            0
        )
    }

    fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                self.query_set = new;
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    if add["type"] != "Add" {
                        continue;
                    }
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    let request = &add["args"][0]["request"];
                    let value = match request["kind"].as_str() {
                        Some("open") if request["functionName"] == "watch:window" => {
                            self.windows.push((query, request.clone()));
                            self.window(request)
                        }
                        Some("identity") => super::driver::signed_out(),
                        Some("resolve") => self.resolve(request),
                        _ => match self.served.answer(query, request) {
                            Some(answer) => answer?,
                            None => continue,
                        },
                    };
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                    ));
                }
                let text = format!(
                    r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{new},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
                    frame["baseVersion"].as_u64().unwrap_or(0),
                    super::driver::timestamp(self.seen),
                    super::driver::timestamp(self.version + 1),
                    updates.join(",")
                );
                self.version += 1;
                self.seen = self.version;
                Ok(Some(text))
            }
            Some("Mutation") if self.identified => {
                let request = &frame["args"][0]["request"];
                let answers: Vec<String> = request["records"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|record| {
                        let counter = record["c"].as_i64().unwrap_or(-1);
                        let Some(at) = self.inserts.pop_front() else {
                            return format!(
                                r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"refused"}}}}"#
                            );
                        };
                        let id = Self::id(at);
                        if let Some(minted) = record["i"].as_str().and_then(|ids| ids.split(',').next()) {
                            self.mints.insert(minted.to_owned(), id.clone());
                        }
                        format!(
                            r#"{{"outcome":"none","readyThrough":{counter},"rows":[[{{"table":"watch","rowId":"{id}","fields":{{"_id":"{id}","_creationTime":{at},"run":"{RUN}","n":{at},"body":"{at}:"}}}}]],"effects":{{"inserts":[["{id}"]],"schedules":[],"uploads":[],"revisions":[]}}}}"#
                        )
                    })
                    .collect();
                Ok(Some(format!(
                    r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192,{TRACE}}},"ts":"{}"}}"#,
                    frame["requestId"].as_u64().unwrap_or(0),
                    answers.join(","),
                    super::driver::timestamp(self.version + 1)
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

    fn transition(&mut self, driven: &mut Driven, updates: &[String]) -> Result<(), String> {
        let frame = self.framed(updates);
        driven.drive(vec![frame])?;
        self.answer(driven)
    }

    fn framed(&mut self, updates: &[String]) -> CoreInput<'static> {
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(self.seen),
            super::driver::timestamp(self.version + 1),
            updates.join(","),
            set = self.query_set,
        );
        self.version += 1;
        self.seen = self.version;
        CoreInput::Frame {
            socket: self.socket,
            text: text.into(),
        }
    }

    fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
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
        }
    }
}

/// docs/spec/sync/pages.yaml, Echo: `n` watches of a hosted id no mapping names, one the id the
/// deployment files the device's insert under, then the insert's settlement landing it while a
/// held window lists its row, so the device keeps the row once that window answers past the
/// insert's commit (docs/spec/sync/pages.yaml, Applied). The runs the landing costs the watches of
/// ids, the publications of the watch of the landed id, and whether that id reads the row offline.
pub(super) fn landing(pack: &str, dir: &Path, n: u32) -> Result<(u64, u64, u64), String> {
    let (mut driven, mut deployment, _) = identified(pack, dir, 0, true)?;
    let at = READ + 2;
    let landed_id = Deployment::id(at);
    let holder = n + 2;
    driven.drive(vec![CoreInput::Watch {
        watch: holder,
        provider: 0,
        request: request(
            CallKind::Query,
            "watch:window",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("lo", Value::Float64(f64::from(at))),
                ("hi", Value::Float64(f64::from(at + 1))),
            ]),
        ),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let target = 1;
    for watch in target..=n + 1 {
        let id = if watch == target {
            landed_id.clone()
        } else {
            Deployment::id(10_000 + watch)
        };
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(
                CallKind::Query,
                "watch:get",
                &object(vec![("id", Value::String(id))]),
            ),
            hosted: false,
        }])?;
    }
    deployment.inserts.push_back(at);
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(0.0)),
            ("from", Value::Float64(f64::from(at))),
        ]),
    )?;
    let published = driven.published.as_ref().map_or_default(Vec::len);
    let from = driven.core.watch_causes().len();
    deployment.answer(&mut driven)?;
    if !deployment.inserts.is_empty() || deployment.mints.is_empty() {
        return Err("the device's insert never settled".to_owned());
    }
    let held = driven.core.watch_of(holder);
    let runs = driven.core.watch_causes()[from..]
        .iter()
        .filter(|(watch, _)| Some(*watch) != held)
        .count();
    let landed = driven
        .published
        .iter()
        .flatten()
        .skip(published)
        .filter(|publication| publication.subscribers.contains(&target))
        .count();
    deployment.count = at + 1;
    let updates: Vec<String> = deployment
        .windows
        .iter()
        .map(|(query, request)| {
            format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                deployment.window(request)
            )
        })
        .collect();
    deployment.transition(&mut driven, &updates)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let read = driven.call(
        CallKind::Query,
        "watch:get",
        &object(vec![("id", Value::String(landed_id.clone()))]),
    )?;
    // docs/spec/storage/ids.md, Minted: the hosted id reads the row under the id the device minted.
    let kept = read.is_some_and(|row| {
        row.get("_id")
            .and_then(Value::as_str)
            .and_then(|id| deployment.mints.get(id))
            == Some(&landed_id)
    });
    Ok((runs as u64, landed as u64, u64::from(kept)))
}

fn started(driven: &mut Driven, root: &str, online: bool) -> Result<(), String> {
    if let Some(failure) = driven.install(root.to_owned(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let call = driven.next_call();
    let start = CoreInput::Start {
        call,
        options: super::device::remote_options(root)?,
    };
    let jobs = CoreInput::Jobs { local: true };
    driven.drive(if online {
        vec![jobs, start]
    } else {
        vec![CoreInput::Network { online: false }, jobs, start]
    })
}

/// [`opened`], its deployment answering the device's pushes when `identified`.
fn identified(
    pack: &str,
    dir: &Path,
    count: u32,
    identified: bool,
) -> Result<(Driven, Deployment, String), String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Deployment {
        count,
        socket: 0,
        version: 0,
        seen: 0,
        served: super::driver::Served::default(),
        identified,
        query_set: 0,
        inserts: VecDeque::new(),
        windows: Vec::new(),
        mints: BTreeMap::new(),
    };
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    Ok((driven, deployment, root))
}
