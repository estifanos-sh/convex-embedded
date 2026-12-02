//! `rewritten`, run by `device <pack>` (docs/spec/queries/watches.yaml, Rewritten): one row of a
//! hosted page of `r` rows rewritten after the device wrote another, at `r` and `10r` rows and at
//! `h` and `10h` holders, counted past the same rewrite with no holder.

use std::path::Path;

use binding::{CallKind, CoreEffect, CoreInput};

use super::device::{Driven, request, watch_args};
use crate::HEAP;

struct Rewriting {
    socket: u32,
    version: u64,
    set: u64,
    rows: u32,
    changed: Option<(u32, String)>,
    reads: Vec<(u64, serde_json::Value)>,
}

impl Rewriting {
    fn page(&self) -> Result<serde_json::Value, String> {
        let mut members = Vec::new();
        let mut changes = Vec::new();
        let mut skeleton = Vec::new();
        let mut spliced = Vec::new();
        for at in 0..self.rows {
            let id = super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX));
            let body = match &self.changed {
                Some((row, body)) if *row == at => body.clone(),
                _ => format!("{at}:x"),
            };
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"r","n":{at},"body":"{body}"}}}}"#
            ));
            skeleton.push("null".to_owned());
            spliced.push(format!(
                r#"{{"path":"/{at}","table":"watch","rowId":"{id}"}}"#
            ));
        }
        let hash = if self.changed.is_some() { "w" } else { "r" };
        serde_json::from_str(&format!(
            r#"{{"members":[[{}]],"changes":[[{}]],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"{hash}"}}"#,
            members.join(","),
            changes.join(","),
            skeleton.join(","),
            spliced.join(",")
        ))
        .map_err(|error| error.to_string())
    }

    fn transition(&mut self, set: u64, updates: &[String]) -> String {
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            self.set,
            super::driver::timestamp(self.version),
            super::driver::timestamp(self.version + 1),
            updates.join(",")
        );
        self.set = set;
        self.version += 1;
        text
    }

    fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        if frame["type"] != "ModifyQuerySet" {
            return Ok(None);
        }
        let mut updates = Vec::new();
        for add in frame["modifications"].as_array().into_iter().flatten() {
            let query = add["queryId"].as_u64().unwrap_or(0);
            if add["type"] == "Remove" {
                self.reads.retain(|(read, _)| *read != query);
            }
            if add["type"] != "Add" {
                continue;
            }
            let request = &add["args"][0]["request"];
            if request["kind"] == "identity" {
                updates.push(format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                    super::driver::signed_out()
                ));
            }
            if request["kind"] == "open" {
                updates.push(format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"pages":[{}],"spans":[{{"at":0}}]}},"logLines":[]}}"#,
                    self.page()?
                ));
                self.reads.push((query, request.clone()));
            }
            if request["kind"] == "rows" {
                updates.push(format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                    super::driver::fetched(&self.page()?, request)?
                ));
                self.reads.push((query, request.clone()));
            }
        }
        Ok(Some(self.transition(
            frame["newVersion"].as_u64().unwrap_or(0),
            &updates,
        )))
    }

    fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.socket = socket;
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

    fn rewrite(&mut self, driven: &mut Driven, row: u32) -> Result<(), String> {
        self.changed = Some((row, format!("{row}:w")));
        let page = self.page()?;
        let updates = self
            .reads
            .iter()
            .map(|(query, _)| {
                format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"pages":[{page}],"spans":[{{"at":0}}]}},"logLines":[]}}"#
                )
            })
            .collect::<Vec<_>>();
        let text = self.transition(self.set, &updates);
        driven.drive(vec![CoreInput::Frame {
            socket: self.socket,
            text: text.into(),
        }])?;
        self.answer(driven)
    }
}

struct Took {
    operations: u64,
    blocks: u64,
    shown: usize,
}

fn rewritten(pack: &str, dir: &Path, rows: u32, holders: u32) -> Result<Took, String> {
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("rewritten-{rows}-{holders}")),
        true,
        &|_| Ok(()),
    )?;
    driven.published = Some(Vec::new());
    let mut deployment = Rewriting {
        socket: 0,
        version: 0,
        set: 0,
        rows,
        changed: None,
        reads: Vec::new(),
    };
    let held = watch_args("r", &[("lo", 0.0), ("hi", f64::from(rows))]);
    let keeper = watch_args("r", &[("lo", 1.0), ("hi", f64::from(rows))]);
    let mut watches = vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(CallKind::Query, "watch:window", &keeper),
        hosted: true,
    }];
    watches.extend((0..holders).map(|at| CoreInput::Watch {
        watch: 2 + at,
        provider: at,
        request: request(CallKind::Query, "watch:window", &held),
        hosted: true,
    }));
    driven.drive(watches)?;
    deployment.answer(&mut driven)?;
    let mut args = value::Object::new();
    args.insert("run", value::Value::String("r".to_owned()));
    args.insert("n", value::Value::Float64(0.0));
    args.insert("body", value::Value::String("0:own".to_owned()));
    driven.call(
        CallKind::Mutation,
        "watch:bump",
        &value::Value::Object(args),
    )?;
    deployment.answer(&mut driven)?;
    let before = driven.core.store_operations();
    let published = driven.published.as_ref().map_or_default(Vec::len);
    let (usage, taken) = HEAP.measure(|| deployment.rewrite(&mut driven, rows - 1));
    taken?;
    let operations = driven.core.store_operations() - before;
    let marker = format!("{}:w", rows - 1);
    let shown = driven
        .published
        .iter()
        .flatten()
        .skip(published)
        .filter(|publication| {
            publication.subscribers.iter().any(|at| *at >= 2) && shows(publication, &marker)
        })
        .count();
    Ok(Took {
        operations,
        blocks: usage.blocks,
        shown,
    })
}

fn shows(publication: &super::device::Publication, body: &str) -> bool {
    let Some(binding::CoreAnswer::Returned { value }) = &publication.answer else {
        return false;
    };
    value::Value::decode(value).is_ok_and(|value| {
        value.as_array().is_some_and(|rows| {
            rows.iter()
                .any(|row| row.get("body").and_then(value::Value::as_str) == Some(body))
        })
    })
}

pub(super) fn run(pack: &str, dir: &Path) -> Result<bool, String> {
    let (rows, holders) = (100, 2);
    let (base, base_large) = (
        rewritten(pack, dir, rows, 0)?,
        rewritten(pack, dir, 10 * rows, 0)?,
    );
    let (small, large) = (
        rewritten(pack, dir, rows, 1)?,
        rewritten(pack, dir, 10 * rows, 1)?,
    );
    let (few, many) = (
        rewritten(pack, dir, rows, holders)?,
        rewritten(pack, dir, rows, 10 * holders)?,
    );
    let shown = small.shown == 1 && large.shown == 1;
    let held = few.shown == 2 && many.shown == 20;
    if !shown || !held {
        return Err(format!(
            "holders shown the rewritten row: {} {} of 1, {} of 2, {} of 20",
            small.shown, large.shown, few.shown, many.shown
        ));
    }
    let beyond = |took: &Took, base: &Took| {
        (
            took.operations.saturating_sub(base.operations),
            took.blocks.saturating_sub(base.blocks),
        )
    };
    let (one, one_large) = (beyond(&small, &base), beyond(&large, &base_large));
    let (two, twenty) = (beyond(&few, &base), beyond(&many, &base));
    let rows = u64::from(rows);
    let mut pass = super::linear(
        "D18",
        "rewritten: a holder",
        "store operations past no holder, by the rows its rerun returns",
        rows,
        one.0,
        one_large.0,
    );
    pass &= super::linear(
        "D18",
        "rewritten: a holder, allocations",
        "allocations past no holder, by the rows its rerun returns",
        rows,
        one.1,
        one_large.1,
    );
    pass &= super::linear(
        "D18",
        "rewritten: holders",
        "store operations past no holder, by holders",
        u64::from(holders),
        two.0,
        twenty.0,
    );
    pass &= super::linear(
        "D18",
        "rewritten: holders, allocations",
        "allocations past no holder, by holders",
        u64::from(holders),
        two.1,
        twenty.1,
    );
    Ok(pass)
}
