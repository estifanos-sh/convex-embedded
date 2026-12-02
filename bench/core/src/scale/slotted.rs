//! `slotted`, run by `device <pack>` (docs/spec/queries/watches.yaml, Overlay): `kinds:slots`
//! watched offline after `d` of its notes and rows were deleted, its copy answering, at `10d` and a
//! `10x` answer.

use std::path::Path;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};
use super::store::convex_id;
use crate::HEAP;

struct Slots {
    socket: u32,
    version: u64,
    rows: usize,
    notes: usize,
}

impl Slots {
    fn note(&self, at: usize) -> String {
        convex_id(self.rows + at)
    }

    /// The result's `copy`, a row no read returns, leaves it uncovered and marks it published.
    fn page(&self) -> Result<serde_json::Value, String> {
        let row = |id: &str, run: &str, n: usize| {
            format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{n},"run":"{run}","n":{n},"body":"{n}:x"}}}}"#
            )
        };
        let mut members = Vec::new();
        let mut changes = Vec::new();
        let mut spliced = Vec::new();
        for at in 0..self.rows {
            let id = convex_id(at);
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(row(&id, "r", at));
            spliced.push(format!(
                r#"{{"path":"/page/{at}","table":"watch","rowId":"{id}"}}"#
            ));
        }
        let mut slots = Vec::new();
        for at in 0..self.notes {
            let id = self.note(at);
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(row(&id, "n", at));
            spliced.push(format!(
                r#"{{"path":"/notes/n{at}","table":"watch","rowId":"{id}"}}"#
            ));
            slots.push(format!(r#""n{at}":null"#));
        }
        let skeleton = vec!["null"; self.rows].join(",");
        serde_json::from_str(&format!(
            r#"{{"members":[[{}]],"changes":[[{}]],"files":[],"result":{{"page":[{skeleton}],"isDone":false,"continueCursor":"{{\"e\":\"s{}\"}}","pageStatus":null,"splitCursor":null,"notes":{{{}}},"copy":{{"_id":"copy"}}}},"resultRows":[{}],"resultHash":"s"}}"#,
            members.join(","),
            changes.join(","),
            self.rows,
            slots.join(","),
            spliced.join(",")
        ))
        .map_err(|error| error.to_string())
    }

    fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        if frame["type"] != "ModifyQuerySet" {
            return Ok(None);
        }
        let mut updates = Vec::new();
        for add in frame["modifications"].as_array().into_iter().flatten() {
            if add["type"] != "Add" {
                continue;
            }
            let query = add["queryId"].as_u64().unwrap_or(0);
            let request = &add["args"][0]["request"];
            let value = match request["kind"].as_str() {
                Some("open" | "rerun") => {
                    format!(r#"{{"pages":[{}],"spans":[{{"at":0}}]}}"#, self.page()?)
                }
                Some("rows") => super::driver::fetched(&self.page()?, request)?,
                Some("identity") => super::driver::signed_out(),
                _ => continue,
            };
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
            ));
        }
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            frame["baseVersion"].as_u64().unwrap_or(0),
            super::driver::timestamp(self.version),
            frame["newVersion"].as_u64().unwrap_or(0),
            super::driver::timestamp(self.version + 1),
            updates.join(",")
        );
        self.version += 1;
        Ok(Some(text))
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
}

fn deleting(driven: &mut Driven, run: &str, n: usize) -> Result<(), String> {
    let mut args = Object::new();
    args.insert("run", Value::String(run.to_owned()));
    args.insert(
        "n",
        Value::Float64(f64::from(u32::try_from(n).unwrap_or(u32::MAX))),
    );
    driven.call(CallKind::Mutation, "watch:drop", &Value::Object(args))?;
    Ok(())
}

struct Took {
    operations: u64,
    blocks: u64,
}

fn slotted(
    pack: &str,
    dir: &Path,
    rows: usize,
    notes: usize,
    deleted: usize,
) -> Result<Took, String> {
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("slotted-{rows}-{notes}-{deleted}")),
        true,
        &|_| Ok(()),
    )?;
    driven.published = Some(Vec::new());
    let mut deployment = Slots {
        socket: 0,
        version: 0,
        rows,
        notes,
    };
    let mut options = Object::new();
    options.insert(
        "numItems",
        Value::Float64(f64::from(u32::try_from(rows).unwrap_or(u32::MAX))),
    );
    options.insert("cursor", Value::Null);
    let mut args = Object::new();
    args.insert("run", Value::String("r".to_owned()));
    args.insert(
        "notes",
        Value::Array(
            (0..notes)
                .map(|at| Value::String(deployment.note(at)))
                .collect(),
        ),
    );
    args.insert("paginationOpts", Value::Object(options));
    let slots = request(CallKind::Query, "kinds:slots", &Value::Object(args));
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: slots.clone(),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    for at in 0..deleted {
        deleting(&mut driven, "r", at)?;
        deleting(&mut driven, "n", at)?;
    }
    let before = driven.core.store_operations();
    let published = driven.published.as_ref().map_or_default(Vec::len);
    let (usage, taken) = HEAP.measure(|| {
        driven.drive(vec![CoreInput::Watch {
            watch: 2,
            provider: 1,
            request: slots,
            hosted: true,
        }])
    });
    taken?;
    let operations = driven.core.store_operations() - before;
    let shown = driven
        .published
        .iter()
        .flatten()
        .skip(published)
        .filter_map(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
        .last()
        .ok_or("the watch published nothing")?;
    let copy = shown.get("copy").is_some();
    let page = shown
        .get("page")
        .and_then(Value::as_array)
        .map_or_default(<[Value]>::len);
    let slots = shown.get("notes");
    let cleared = (0..notes)
        .filter(|at| slots.and_then(|slots| slots.get(&format!("n{at}"))) == Some(&Value::Null))
        .count();
    if !copy || page != rows - deleted || cleared != deleted {
        return Err(format!(
            "slotted {rows} rows, {notes} notes, {deleted} deleted: copy {copy}, page {page} of \
             {}, notes cleared {cleared} of {deleted}",
            rows - deleted
        ));
    }
    println!(
        "slotted: {rows} rows, {notes} notes, {deleted} deleted: {operations} operations, {} \
         allocations",
        usage.blocks
    );
    Ok(Took {
        operations,
        blocks: usage.blocks,
    })
}

pub(super) fn run(pack: &str, dir: &Path) -> Result<bool, String> {
    let (rows, notes, deleted) = (200, 40, 4);
    let few = slotted(pack, dir, rows, notes, deleted)?;
    let many = slotted(pack, dir, rows, notes, 10 * deleted)?;
    let large = slotted(pack, dir, 10 * rows, 10 * notes, deleted)?;
    let n = deleted as u64;
    let mut pass = super::flat(
        "D19",
        "slotted: deleted rows",
        "store operations of a watch opened offline",
        n,
        few.operations,
        many.operations,
    );
    pass &= super::flat(
        "D19",
        "slotted: deleted rows, allocations",
        "allocations of a watch opened offline",
        n,
        few.blocks,
        many.blocks,
    );
    let answer = (rows + notes) as u64;
    pass &= super::linear(
        "D19",
        "slotted: answer",
        "store operations of a watch opened offline, by the rows and notes answered",
        answer,
        few.operations,
        large.operations,
    );
    pass &= super::linear(
        "D19",
        "slotted: answer, allocations",
        "allocations of a watch opened offline, by the rows and notes answered",
        answer,
        few.blocks,
        large.blocks,
    );
    Ok(pass)
}
