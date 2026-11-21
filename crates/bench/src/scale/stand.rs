//! `stand <pack> [dir]`: `watch:shown` paged online, then offline after inserts between each
//! page's stand and its sealed cursor, against a deployment whose pages spend their read on
//! filtered rows (docs/spec/sync/pages.yaml, Stand; docs/spec/queries/pagination.yaml, Short,
//! Reloaded, Complete, Taken, Refused): no row listed twice, missed or out of order, and no early
//! `done`; and the pages read back after the store reopens offline, each from the copy it retained
//! (docs/spec/queries/watches.yaml, Online).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput, Stand};
use kernel::Queued;
use value::{Object, Value};

use super::device::{Driven, request};

const RUN: &str = "stand";
const PAGE: u32 = 4;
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
    behind: u32,
    unstood: u32,
    unstood_ends: bool,
    ends: usize,
    withheld: Vec<u32>,
    identified: bool,
    items: Items,
    query_set: u64,
    inserts: VecDeque<u32>,
    patches: VecDeque<(u32, String)>,
    windows: Vec<(u64, serde_json::Value)>,
    opens: Vec<(u64, serde_json::Value)>,
    moved: BTreeMap<u32, f64>,
    split: Option<u32>,
    asked: Vec<(u64, serde_json::Value)>,
    deleted: BTreeSet<u32>,
    edited: BTreeMap<u32, String>,
    mints: BTreeMap<String, String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Items {
    Plain,
    Reversed,
    Boxed,
    Mixed,
}

impl Items {
    const fn query(self) -> &'static str {
        match self {
            Self::Plain => "watch:shown",
            Self::Reversed => "watch:reversed",
            Self::Boxed => "watch:boxed",
            Self::Mixed => "watch:mixed",
        }
    }
}

struct Ended {
    read: Vec<u32>,
    returned: Vec<u32>,
    cursor: u32,
    done: bool,
}

impl Deployment {
    fn id(at: u32) -> String {
        super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX))
    }

    fn unsealed(token: &str) -> Option<u32> {
        token.strip_prefix('s')?.parse().ok()
    }

    /// The row `boundary` names, else, for a row this deployment never held, the first at or
    /// past the values it names, as a deleted row's boundary stands before every row holding them.
    fn bound(&self, boundary: &serde_json::Value) -> Option<(u32, bool)> {
        let row = boundary["rowId"].as_str()?;
        if let Some(at) = (0..self.count).find(|at| Self::id(*at) == row) {
            return Some((at, true));
        }
        let n = boundary["values"]
            .as_array()?
            .iter()
            .find(|value| value["field"] == "n")?["value"]
            .as_f64()?;
        Some((
            (0..self.count)
                .find(|at| f64::from(*at) >= n)
                .unwrap_or(self.count),
            false,
        ))
    }

    fn ended(&self, open: &serde_json::Value) -> Ended {
        let options = &open["args"]["paginationOpts"];
        let start = options["cursor"]
            .as_str()
            .and_then(Self::unsealed)
            .map(|at| at + 1)
            .or_else(|| {
                let (at, exact) = self.bound(&open["boundary"])?;
                Some(if exact { at + 1 } else { at })
            })
            .unwrap_or(0);
        let pinned = open["end"]["cursor"]
            .as_str()
            .and_then(Self::unsealed)
            .or_else(|| match self.bound(&open["end"])? {
                (at, true) => Some(at),
                (at, false) => at.checked_sub(1),
            });
        let open = open.get("end").is_none();
        let (mut read, mut returned) = (Vec::new(), Vec::new());
        for at in start..self.count {
            if pinned.is_some_and(|end| at > end) {
                break;
            }
            let arrived = self.moved.iter().filter(|(_, to)| {
                let to = **to;
                to > f64::from(at) - 1.0 && to < f64::from(at)
            });
            let here = (!self.moved.contains_key(&at)).then_some(at);
            let rows = arrived.map(|(row, _)| *row).chain(here);
            for row in rows.filter(|row| !self.deleted.contains(row)) {
                read.push(row);
                if !hidden(row) {
                    returned.push(row);
                }
                let counted = |rows: &[u32], most: &str, default: u32| {
                    let most = options[most].as_f64().unwrap_or_else(|| f64::from(default));
                    u32::try_from(rows.len()).is_ok_and(|rows| f64::from(rows) >= most)
                };
                if open
                    && (counted(&returned, "numItems", PAGE)
                        || counted(&read, "maximumRowsRead", READ))
                {
                    return Ended {
                        read,
                        returned,
                        cursor: row,
                        done: false,
                    };
                }
            }
        }
        let cursor = pinned.or_else(|| returned.last().copied()).unwrap_or(start);
        Ended {
            read,
            returned,
            cursor,
            done: pinned.is_none(),
        }
    }

    fn pages(&self) -> u32 {
        let (mut pages, mut cursor) = (1, serde_json::Value::Null);
        loop {
            let ended = self
                .ended(&serde_json::json!({ "args": { "paginationOpts": { "cursor": cursor } } }));
            if ended.done {
                return pages;
            }
            pages += 1;
            cursor = serde_json::Value::String(format!("s{}", ended.cursor));
        }
    }

    fn cursor(cursor: u32, stand: Option<u32>) -> String {
        stand.map_or_else(
            || format!(r#"{{\"e\":\"s{cursor}\"}}"#),
            |stand| {
                format!(
                    r#"{{\"k\":[[{stand}],[{stand}],[\"{}\"]],\"e\":\"s{cursor}\"}}"#,
                    Self::id(stand)
                )
            },
        )
    }

    fn n(&self, at: u32) -> f64 {
        self.moved
            .get(&at)
            .copied()
            .unwrap_or_else(|| f64::from(at))
    }

    fn body(&self, at: u32) -> String {
        if hidden(at) {
            return HIDDEN.to_owned();
        }
        self.edited
            .get(&at)
            .cloned()
            .unwrap_or_else(|| format!("{at}:"))
    }

    fn page(&mut self, open: &serde_json::Value, again: bool) -> String {
        let ended = self.ended(open);
        let ends = if ended.done || self.split == Some(ended.cursor) {
            0
        } else {
            self.ends
        };
        let (status, split) = self.halved(&ended);
        let mut withheld: Vec<u32> = if again {
            ended
                .returned
                .iter()
                .copied()
                .filter(|at| self.withheld.contains(at))
                .collect()
        } else if self.items == Items::Reversed {
            ended.returned.iter().take(ends).copied().collect()
        } else {
            ended.returned.iter().rev().take(ends).copied().collect()
        };
        withheld.sort_unstable();
        let stand = ended
            .returned
            .iter()
            .rev()
            .copied()
            .find(|at| !withheld.contains(at));
        let named = stand.filter(|_| !(self.unstood_ends && open.get("end").is_some()));
        for at in &withheld {
            if !self.withheld.contains(at) {
                self.withheld.push(*at);
            }
        }
        if !ended.done {
            match stand {
                None => self.unstood += 1,
                Some(stand) if stand < ended.cursor => self.behind += 1,
                Some(_) => {}
            }
        }
        let (mut members, mut changes, mut skeleton, mut spliced) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for at in &ended.read {
            let id = Self::id(*at);
            let body = self.body(*at);
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            if withheld.contains(at) {
                changes.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
                continue;
            }
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"{RUN}","n":{},"body":"{body}"}}}}"#,
                self.n(*at)
            ));
        }
        let order: Vec<u32> = if self.items == Items::Reversed {
            ended.returned.iter().rev().copied().collect()
        } else {
            ended.returned.clone()
        };
        let author = Self::id(self.count + 1);
        if self.items == Items::Mixed {
            members.push(format!(r#"{{"table":"watch","rowId":"{author}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{author}","fields":{{"_creationTime":0,"run":"{RUN}:author","n":0,"body":"author"}}}}"#
            ));
        }
        for (index, at) in order.iter().enumerate() {
            let (item, carried) = self.item(*at, withheld.contains(at), &author);
            skeleton.push(item);
            if let Some((path, row)) = carried {
                spliced.push(format!(
                    r#"{{"path":"/page/{index}{path}","table":"watch","rowId":"{row}"}}"#
                ));
            }
        }
        format!(
            r#"{{"members":[{}],"changes":[{}],"files":[],"result":{{"page":[{}],"isDone":{},"continueCursor":"{}","pageStatus":{},"splitCursor":{}}},"resultRows":[{}],{}"resultHash":"{}:{}:{}:{}"}}"#,
            members.join(","),
            changes.join(","),
            skeleton.join(","),
            ended.done,
            Self::cursor(ended.cursor, named),
            status,
            split,
            spliced.join(","),
            if withheld.is_empty() {
                ""
            } else {
                r#""withheld":true,"#
            },
            ended.read.first().copied().unwrap_or(self.count),
            ended.cursor,
            self.moved.len(),
            order
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join("."),
        )
    }

    fn halved(&self, ended: &Ended) -> (&'static str, String) {
        match self
            .split
            .filter(|at| ended.read.contains(at) && *at != ended.cursor && !ended.done)
        {
            None => ("null", "null".to_owned()),
            Some(at) => (
                r#""SplitRecommended""#,
                format!(r#""{}""#, Self::cursor(at, Some(at))),
            ),
        }
    }

    fn item(
        &self,
        at: u32,
        withheld: bool,
        author: &str,
    ) -> (String, Option<(&'static str, String)>) {
        let id = Self::id(at);
        match (self.items, withheld) {
            (Items::Mixed, true) => (
                format!(r#"{{"_id":"{id}","n":{at},"author":null}}"#),
                Some(("/author", author.to_owned())),
            ),
            (Items::Mixed, false) => (
                format!(
                    r#"{{"_id":"{id}","_creationTime":{at},"run":"{RUN}","n":{at},"body":"{at}:","author":null}}"#
                ),
                Some(("/author", author.to_owned())),
            ),
            (Items::Boxed, true) => (
                format!(r#"{{"row":{{"_id":"{id}","n":{at}}},"n":{at}}}"#),
                None,
            ),
            (Items::Boxed, false) => (format!(r#"{{"row":null,"n":{at}}}"#), Some(("/row", id))),
            (_, true) => (format!(r#"{{"_id":"{id}","n":{}}}"#, self.n(at)), None),
            (_, false) => ("null".to_owned(), Some(("", id))),
        }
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
            let body = self.body(at);
            let n = self
                .moved
                .get(&at)
                .copied()
                .unwrap_or_else(|| f64::from(at));
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"{RUN}","n":{n},"body":"{body}"}}}}"#
            ));
            spliced.push(format!(
                r#"{{"path":"/{index}","table":"watch","rowId":"{id}"}}"#
            ));
        }
        format!(
            r#"{{"pages":[{{"members":[{}],"changes":[{}],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"w{}:{}"}}],"spans":[{{"at":0}}]}}"#,
            members.join(","),
            changes.join(","),
            vec!["null"; spliced.len()].join(","),
            spliced.join(","),
            args["lo"],
            self.moved.len()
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
                    if add["type"] == "Remove" {
                        self.opens.retain(|(query, _)| add["queryId"] != *query);
                    }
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
                        Some("open") => {
                            let mut pinned = request.clone();
                            if pinned.get("end").is_none() {
                                pinned["end"] = serde_json::json!({
                                    "cursor": format!("s{}", self.ended(request).cursor)
                                });
                            }
                            self.asked.push((query, pinned.clone()));
                            self.opens.push((query, pinned));
                            let value = format!(
                                r#"{{"pages":[{}],"spans":[{{"at":0,"cursor":{}}}]}}"#,
                                self.page(request, false),
                                request["args"]["paginationOpts"]["cursor"]
                            );
                            self.served.keep(&value);
                            value
                        }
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
                        let counter = record["counter"].as_i64().unwrap_or(-1);
                        let Some(at) = self.inserts.pop_front() else {
                            if let Some(answer) = self.patched(record, counter) {
                                return answer;
                            }
                            return format!(
                                r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"refused"}}}}"#
                            );
                        };
                        let id = Self::id(at);
                        if let Some(minted) = record["inserts"][0]["localId"].as_str() {
                            self.mints.insert(minted.to_owned(), id.clone());
                        }
                        format!(
                            r#"{{"outcome":"none","readyThrough":{counter},"rows":[{{"op":"put","table":"watch","rowId":"{id}","fields":{{"_id":"{id}","_creationTime":{at},"run":"{RUN}","n":{at},"body":"{at}:"}},"plainHash":"h"}}],"effects":{{"inserts":[{{"ordinal":0,"table":"watch","id":"{id}"}}],"schedules":[],"uploads":[],"revisions":[]}}}}"#
                        )
                    })
                    .collect();
                Ok(Some(format!(
                    r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192}},"ts":"{}"}}"#,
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

    fn patched(&mut self, record: &serde_json::Value, counter: i64) -> Option<String> {
        let at = record["args"]["n"].as_f64().and_then(|n| {
            self.patches
                .iter()
                .position(|(at, _)| f64::from(*at).to_bits() == n.to_bits())
        })?;
        let (at, body) = self.patches.remove(at)?;
        let (id, n) = (Self::id(at), self.n(at));
        Some(format!(
            r#"{{"outcome":"none","readyThrough":{counter},"rows":[{{"op":"put","table":"watch","rowId":"{id}","fields":{{"_id":"{id}","_creationTime":{at},"run":"{RUN}","n":{n},"body":"{body}"}},"plainHash":"h"}}],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
        ))
    }

    fn ends(&self) -> Vec<u32> {
        let (mut ends, mut cursor) = (Vec::new(), serde_json::Value::Null);
        loop {
            let ended = self
                .ended(&serde_json::json!({ "args": { "paginationOpts": { "cursor": cursor } } }));
            if ended.done {
                return ends;
            }
            ends.extend(ended.returned.last());
            cursor = serde_json::Value::String(format!("s{}", ended.cursor));
        }
    }

    /// The first row of the page after the first that returns any, where that page is split.
    fn halving(&self) -> Option<u32> {
        let mut cursor = serde_json::Value::Null;
        let mut returning = false;
        loop {
            let ended = self
                .ended(&serde_json::json!({ "args": { "paginationOpts": { "cursor": cursor } } }));
            if returning {
                return (ended.returned.len() >= 2).then(|| ended.returned[0]);
            }
            if ended.done {
                return None;
            }
            returning = !ended.returned.is_empty();
            cursor = serde_json::Value::String(format!("s{}", ended.cursor));
        }
    }

    fn shift(&mut self, driven: &mut Driven, at: u32, to: f64) -> Result<(), String> {
        let read = |this: &Self| -> Vec<u64> {
            this.opens
                .iter()
                .filter(|(_, request)| this.ended(request).read.contains(&at))
                .map(|(query, _)| *query)
                .collect()
        };
        let mut reached = read(self);
        self.moved.insert(at, to);
        reached.extend(read(self));
        let mut updates: Vec<String> = self
            .windows
            .iter()
            .map(|(query, request)| {
                format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                    self.window(request)
                )
            })
            .collect();
        for (query, request) in self.opens.clone() {
            if !reached.contains(&query) {
                continue;
            }
            let value = format!(
                r#"{{"pages":[{}],"spans":[{{"at":0,"cursor":{}}}]}}"#,
                self.page(&request, true),
                request["args"]["paginationOpts"]["cursor"]
            );
            self.served.keep(&value);
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
            ));
        }
        self.transition(driven, &updates)
    }

    fn transition(&mut self, driven: &mut Driven, updates: &[String]) -> Result<(), String> {
        let frame = self.framed(updates);
        driven.drive(vec![frame])?;
        self.answer(driven)
    }

    /// Row `at` takes `body`, which moves no key: every open and window that read it answered again.
    fn edit(&mut self, at: u32, body: &str) -> Vec<String> {
        self.edited.insert(at, body.to_owned());
        let update = |query: u64, value: &str| {
            format!(r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#)
        };
        let mut updates = Vec::new();
        for (query, request) in self.opens.clone() {
            if !self.ended(&request).read.contains(&at) {
                continue;
            }
            let value = format!(
                r#"{{"pages":[{}],"spans":[{{"at":0,"cursor":{}}}]}}"#,
                self.page(&request, true),
                request["args"]["paginationOpts"]["cursor"]
            );
            self.served.keep(&value);
            updates.push(update(query, &value));
        }
        for (query, request) in &self.windows {
            let args = &request["args"];
            let (lo, hi) = (args["lo"].as_f64(), args["hi"].as_f64());
            if lo
                .zip(hi)
                .is_some_and(|(lo, hi)| (lo..hi).contains(&f64::from(at)))
            {
                updates.push(update(*query, &self.window(request)));
            }
        }
        updates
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

    /// Deletes `rows`, answering again every open and `rows` read whose page read one.
    fn delete(&mut self, rows: &[u32]) -> Result<Vec<String>, String> {
        let reached: Vec<(u64, serde_json::Value)> = self
            .asked
            .iter()
            .filter(|(_, request)| {
                let read = self.ended(request).read;
                rows.iter().any(|row| read.contains(row))
            })
            .cloned()
            .collect();
        self.deleted.extend(rows);
        let mut updates = Vec::new();
        let update = |query: u64, value: &str| {
            format!(r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#)
        };
        for (query, request) in reached {
            let cursor = &request["args"]["paginationOpts"]["cursor"];
            let value = format!(
                r#"{{"pages":[{}],"spans":[{{"at":0,"cursor":{cursor}}}]}}"#,
                self.page(&request, true),
            );
            self.served.keep(&value);
            if self.opens.iter().any(|(open, _)| *open == query) {
                updates.push(update(query, &value));
            }
            let named = serde_json::json!({ "at": 0, "cursor": cursor });
            for (span, answer) in self.served.spanned(&named)? {
                updates.push(update(span, &answer));
            }
        }
        Ok(updates)
    }

    fn second(&self) -> Vec<u32> {
        let first =
            self.ended(&serde_json::json!({ "args": { "paginationOpts": { "cursor": null } } }));
        let cursor = format!("s{}", first.cursor);
        self.ended(&serde_json::json!({ "args": { "paginationOpts": { "cursor": cursor } } }))
            .read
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

fn answered(driven: &Driven, watch: u32) -> Option<Value> {
    driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
}

fn listed(driven: &Driven, pages: u32) -> Result<Vec<f64>, String> {
    let mut listed = Vec::new();
    for page in 1..=pages {
        let answer =
            answered(driven, page).ok_or_else(|| format!("page {page} answers nothing"))?;
        listed.extend(rows(&answer).map_err(|error| format!("page {page}: {error}"))?);
    }
    Ok(listed)
}

fn repaged(
    driven: &mut Driven,
    deployment: &mut Deployment,
    pages: u32,
) -> Result<(Vec<f64>, u64), String> {
    let mut cursor = Value::Null;
    for page in 1..=pages {
        let held = answered(driven, page);
        driven.drive(vec![CoreInput::Watch {
            watch: page,
            provider: 0,
            request: request(
                CallKind::Query,
                deployment.items.query(),
                &shown_args(cursor),
            ),
            hosted: true,
        }])?;
        deployment.answer(driven)?;
        let next = answered(driven, page).or(held);
        cursor = match next.as_ref().map(continued).transpose()?.flatten() {
            Some(next) => next,
            None => break,
        };
    }
    answering(driven, pages)
}

fn answering(driven: &Driven, pages: u32) -> Result<(Vec<f64>, u64), String> {
    ordered(driven, pages, false)
}

fn ordered(driven: &Driven, pages: u32, reversed: bool) -> Result<(Vec<f64>, u64), String> {
    sequenced(driven, &(1..=pages).collect::<Vec<_>>(), reversed)
}

fn sequenced(driven: &Driven, pages: &[u32], reversed: bool) -> Result<(Vec<f64>, u64), String> {
    let (mut listed, mut refused) = (Vec::new(), 0);
    for &page in pages {
        match answered(driven, page) {
            Some(answer) => {
                let mut rows = rows(&answer).map_err(|error| format!("page {page}: {error}"))?;
                if reversed {
                    rows.reverse();
                }
                listed.extend(rows);
            }
            None => refused += 1,
        }
    }
    Ok((listed, refused))
}

fn checked(listed: &[f64], shown: &[f64]) -> (u64, u64, u64) {
    let twice = listed
        .iter()
        .enumerate()
        .filter(|(at, n)| listed[..*at].contains(n))
        .count();
    let missed = shown.iter().filter(|n| !listed.contains(n)).count();
    let back = listed.windows(2).filter(|pair| pair[1] < pair[0]).count();
    let count = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
    (count(twice), count(missed), count(back))
}

struct Paged {
    early: u64,
    venues: [(u64, u64, u64); 3],
    behind: u32,
    unstood: u32,
}

fn watched(
    driven: &mut Driven,
    deployment: &mut Deployment,
    page: u32,
    cursor: Value,
) -> Result<Value, String> {
    asked(driven, deployment, page, vec![("cursor", cursor)])
}

fn paginated(options: Vec<(&str, Value)>) -> Value {
    let mut paged = vec![
        ("numItems", Value::Float64(f64::from(PAGE))),
        ("maximumRowsRead", Value::Float64(f64::from(READ))),
    ];
    paged.extend(options);
    object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("paginationOpts", object(paged)),
    ])
}

fn shown_args(cursor: Value) -> Value {
    paginated(vec![("cursor", cursor)])
}

fn asked(
    driven: &mut Driven,
    deployment: &mut Deployment,
    page: u32,
    options: Vec<(&str, Value)>,
) -> Result<Value, String> {
    driven.drive(vec![CoreInput::Watch {
        watch: page,
        provider: 0,
        request: request(
            CallKind::Query,
            deployment.items.query(),
            &paginated(options),
        ),
        hosted: true,
    }])?;
    deployment.answer(driven)?;
    answered(driven, page).ok_or_else(|| format!("page {page} answered nothing"))
}

fn continued(answer: &Value) -> Result<Option<Value>, String> {
    if answer.get("isDone") == Some(&Value::Boolean(true)) {
        return Ok(None);
    }
    answer
        .get("continueCursor")
        .cloned()
        .map(Some)
        .ok_or_else(|| "a page has no continueCursor".to_owned())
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

fn opened(pack: &str, dir: &Path, count: u32) -> Result<(Driven, Deployment, String), String> {
    identified(pack, dir, count, false)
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
        behind: 0,
        unstood: 0,
        unstood_ends: false,
        ends: 0,
        withheld: Vec::new(),
        identified,
        items: Items::Plain,
        query_set: 0,
        inserts: VecDeque::new(),
        patches: VecDeque::new(),
        windows: Vec::new(),
        opens: Vec::new(),
        moved: BTreeMap::new(),
        split: None,
        asked: Vec::new(),
        deleted: BTreeSet::new(),
        edited: BTreeMap::new(),
        mints: BTreeMap::new(),
    };
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    Ok((driven, deployment, root))
}

/// docs/spec/queries/pagination.yaml, Complete: pages opened offline past the ones held online.
fn unheld(pack: &str, dir: &Path, count: u32, held: u32) -> Result<((u64, u64, u64), u64), String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    let mut cursor = Value::Null;
    for page in 1..=held {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before going offline")?;
    }
    let stored = listed(&driven, held)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut pages = held;
    while pages <= held + count {
        pages += 1;
        let answer = watched(&mut driven, &mut deployment, pages, cursor)?;
        let Some(next) = continued(&answer)? else {
            break;
        };
        cursor = next;
    }
    Ok((
        checked(&listed(&driven, pages)?, &stored),
        u64::from(pages - held - 1),
    ))
}

/// docs/spec/queries/pagination.yaml, Complete: pages reopened offline, then a row deleted; and
/// the pages among them that answered done offline, none of whose copies is done (Short).
fn reloaded(pack: &str, dir: &Path, count: u32) -> Result<((u64, u64, u64), u64), String> {
    const HELD: u32 = 3;
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    let mut cursor = Value::Null;
    for page in 1..=HELD {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before the reload")?;
    }
    let mut held = listed(&driven, HELD)?;
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    let mut second = None;
    let mut done = 0;
    for page in 1..=HELD {
        let answer = watched(&mut driven, &mut deployment, page, cursor.clone())?;
        if page == 2 {
            second = answer
                .get("page")
                .and_then(Value::as_array)
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("n"))
                .and_then(|n| match n {
                    Value::Float64(n) => Some(*n),
                    _ => None,
                });
        }
        match continued(&answer)? {
            Some(next) => cursor = next,
            None => done += 1,
        }
    }
    let dropped = second.ok_or("the reloaded second page lists no row")?;
    driven.call(
        CallKind::Mutation,
        "watch:drop",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(dropped)),
        ]),
    )?;
    held.retain(|n| n.to_bits() != dropped.to_bits());
    Ok((checked(&listed(&driven, HELD)?, &held), done))
}

/// docs/spec/queries/pagination.yaml, Refused: pages opened offline past the ones held online, the
/// first ending on a row this device inserted, then online, where the deployment refuses it.
fn refused(
    pack: &str,
    dir: &Path,
    count: u32,
    held: u32,
    withheld: bool,
) -> Result<Refused, String> {
    let (mut driven, mut deployment, _) = identified(pack, dir, count, true)?;
    deployment.ends = usize::from(withheld);
    let mut cursor = Value::Null;
    for page in 1..=held {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before going offline")?;
    }
    let from = listed(&driven, held)?.last().copied().unwrap_or_default();
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(f64::from(PAGE + 1))),
            ("bytes", Value::Float64(8.0)),
            ("from", Value::Float64(from + 0.5)),
        ]),
    )?;
    let mut pages = held;
    loop {
        pages += 1;
        let answer = watched(&mut driven, &mut deployment, pages, cursor)?;
        let Some(next) = continued(&answer)? else {
            break;
        };
        cursor = next;
        if pages > count {
            return Err("the offline list never ended".to_owned());
        }
    }
    driven.drive(vec![CoreInput::Network { online: true }])?;
    deployment.answer(&mut driven)?;
    while let Some(next) = answered(&driven, pages)
        .as_ref()
        .map(continued)
        .transpose()?
        .flatten()
    {
        pages += 1;
        driven.drive(vec![CoreInput::Watch {
            watch: pages,
            provider: 0,
            request: request(CallKind::Query, deployment.items.query(), &shown_args(next)),
            hosted: true,
        }])?;
        deployment.answer(&mut driven)?;
        if pages > 2 * count {
            return Err("the online list never ended".to_owned());
        }
    }
    let (listed, loading) = answering(&driven, pages)?;
    let shown = shown(count);
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

struct Refused {
    listed: Listed,
    loading: u64,
    foreign: u64,
}

fn rows(answer: &Value) -> Result<Vec<f64>, String> {
    answer
        .get("page")
        .and_then(Value::as_array)
        .ok_or("a page answers no page")?
        .iter()
        .map(|row| match row.get("n") {
            Some(Value::Float64(n)) => Ok(*n),
            _ => Err("a page lists a row with no `n`".to_owned()),
        })
        .collect()
}

/// docs/spec/queries/pagination.yaml, Taken: a page reloaded offline with no copy of its own
/// answers the longer copy a split's first half left from its start.
fn taken(pack: &str, dir: &Path, count: u32) -> Result<(u64, u64, u64), String> {
    const SPANNED: u32 = 3;
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    deployment.unstood_ends = true;
    let mut cursor = Value::Null;
    for page in 1..=SPANNED {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before the split")?;
    }
    let half = asked(
        &mut driven,
        &mut deployment,
        SPANNED + 1,
        vec![("cursor", Value::Null), ("endCursor", cursor)],
    )?;
    let held = rows(&half)?;
    driven.drive(
        (1..=SPANNED)
            .map(|watch| CoreInput::Unwatch { watch })
            .collect(),
    )?;
    deployment.answer(&mut driven)?;
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    let mut pages = 0;
    loop {
        pages += 1;
        let options = vec![("cursor", cursor), ("id", Value::Float64(2.0))];
        let answer = asked(&mut driven, &mut deployment, pages, options)?;
        let Some(next) = continued(&answer)? else {
            break;
        };
        cursor = next;
        if pages > count {
            return Err("the reloaded list never ended".to_owned());
        }
    }
    Ok(checked(&listed(&driven, pages)?, &held))
}

struct Reread {
    pages: u64,
    rows: u64,
    changed: u64,
    loading: u64,
    traced: u64,
    operations: u64,
    listed: Listed,
}

/// The page `watch` last published, or `None` while its last publication is not a value.
fn published(driven: &Driven, watch: u32) -> Option<Vec<Value>> {
    let publication = driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))?;
    match &publication.answer {
        Some(CoreAnswer::Returned { value }) => Value::decode(value)
            .ok()?
            .get("page")
            .and_then(Value::as_array)
            .map(<[Value]>::to_vec),
        _ => None,
    }
}

fn insert(driven: &mut Driven, deployment: &mut Deployment, at: u32) -> Result<(), String> {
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
    deployment.answer(driven)?;
    if !deployment.inserts.is_empty() || deployment.mints.is_empty() {
        return Err("the device's insert never settled".to_owned());
    }
    Ok(())
}

fn halve(
    driven: &mut Driven,
    deployment: &mut Deployment,
    asks: &mut Vec<(u32, Vec<(&str, Value)>)>,
    pages: u32,
) -> Result<(), String> {
    let at = (1..=pages)
        .find(|page| {
            answered(driven, *page)
                .and_then(|answer| answer.get("splitCursor").cloned())
                .is_some_and(|half| matches!(half, Value::String(_)))
        })
        .ok_or("the deployment split no page")?;
    let split = answered(driven, at).ok_or("the split page answered nothing")?;
    let half = split
        .get("splitCursor")
        .cloned()
        .ok_or("the split page has no half")?;
    let end = continued(&split)?.ok_or("the split page is done")?;
    let place = usize::try_from(at - 1).unwrap_or(usize::MAX);
    let start = asks
        .get(place)
        .and_then(|(_, options)| options.first())
        .map(|(_, cursor)| cursor.clone())
        .ok_or("the split page was never asked")?;
    let halves = [
        (
            pages + 1,
            vec![("cursor", start), ("endCursor", half.clone())],
        ),
        (pages + 2, vec![("cursor", half), ("endCursor", end)]),
    ];
    for (watch, options) in &halves {
        asked(driven, deployment, *watch, options.clone())?;
    }
    driven.drive(vec![CoreInput::Unwatch { watch: at }])?;
    deployment.answer(driven)?;
    asks.splice(place..=place, halves);
    Ok(())
}

/// docs/spec/queries/watches.yaml, Online: a list held over several pages, one of them split, a
/// row this device inserted and the deployment answered, and a row the deployment deleted, read
/// again after the store reopens offline, each page answered by the copy it retained.
fn reread(pack: &str, dir: &Path, count: u32) -> Result<Reread, String> {
    let (mut driven, mut deployment, root) = identified(pack, dir, count, true)?;
    deployment.split = deployment.halving();
    let ends = deployment.ends();
    let mut open =
        (0..count).filter(|at| !hidden(*at) && !ends.contains(at) && Some(*at) != deployment.split);
    let (Some(own), Some(gone)) = (open.next(), open.nth(3)) else {
        return Err("too few rows to insert one and delete another".to_owned());
    };
    insert(&mut driven, &mut deployment, own)?;
    let pages = through(&mut driven, &mut deployment, count)?;
    let mut asks: Vec<(u32, Vec<(&str, Value)>)> = Vec::new();
    let mut cursor = Value::Null;
    for page in 1..=pages {
        asks.push((page, vec![("cursor", cursor.clone())]));
        let answer = answered(&driven, page).ok_or("a page answered nothing")?;
        if let Some(next) = continued(&answer)? {
            cursor = next;
        }
    }
    halve(&mut driven, &mut deployment, &mut asks, pages)?;
    let updates = deployment.delete(&[gone])?;
    deployment.transition(&mut driven, &updates)?;
    let mut held = Vec::new();
    for (watch, _) in &asks {
        held.push(published(&driven, *watch).ok_or("a held page answers nothing")?);
    }
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    driven.heard = Some(Vec::new());
    let before = driven.core.store_operations();
    let inputs = asks
        .iter()
        .map(|(watch, options)| CoreInput::Watch {
            watch: *watch,
            provider: 0,
            request: request(
                CallKind::Query,
                deployment.items.query(),
                &paginated(options.clone()),
            ),
            hosted: true,
        })
        .collect();
    driven.drive(inputs)?;
    let operations = driven.core.store_operations() - before;
    let (mut changed, mut loading, mut listed) = (0, 0, Vec::new());
    for ((watch, _), held) in asks.iter().zip(&held) {
        let Some(page) = published(&driven, *watch) else {
            loading += 1;
            continue;
        };
        changed += held
            .iter()
            .zip(&page)
            .filter(|(held, page)| held != page)
            .count()
            + held.len().abs_diff(page.len());
        listed.extend(page.iter().filter_map(|row| match row.get("n") {
            Some(Value::Float64(n)) => Some(*n),
            _ => None,
        }));
    }
    let traced = driven
        .heard
        .iter()
        .flatten()
        .filter(|effect| matches!(effect, CoreEffect::Trace { .. }))
        .count();
    let mut expected = shown(count);
    expected.retain(|n| n.to_bits() != f64::from(gone).to_bits());
    let count = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
    Ok(Reread {
        pages: count(asks.len()),
        rows: count(held.iter().map(Vec::len).sum()),
        changed: count(changed),
        loading,
        traced: count(traced),
        operations,
        listed: checked(&listed, &expected),
    })
}

/// docs/spec/queries/watches.yaml, Online
fn rereads(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        reread(pack, &dir.join("reread-n"), n)?,
        reread(pack, &dir.join("reread-10n"), 10 * n)?,
    );
    let each = |reread: &Reread| reread.operations / reread.pages.max(1);
    println!(
        "stand {n} and {} rows: {} and {} pages holding {} and {} rows reopened offline, read back in {} and {} store operations ({} and {} a page)",
        10 * n,
        few.pages,
        many.pages,
        few.rows,
        many.rows,
        few.operations,
        many.operations,
        each(&few),
        each(&many)
    );
    let item = "Online";
    let venue = "pages reopened offline over a split, an own insert and a deleted row";
    let mut pass = listing(item, venue, n, few.listed, many.listed);
    for (name, unit, small, large) in [
        (
            "rows answered other than held",
            "rows",
            few.changed,
            many.changed,
        ),
        (
            "held pages answering nothing",
            "pages",
            few.loading,
            many.loading,
        ),
        ("store refusals traced", "traces", few.traced, many.traced),
    ] {
        pass &= super::none(
            item,
            &format!("{name}, {venue}"),
            unit,
            u64::from(n),
            small,
            large,
        );
    }
    pass &= super::flat(
        item,
        &format!("store operations a page, {venue}"),
        "operations",
        u64::from(n),
        each(&few),
        each(&many),
    );
    Ok(pass)
}

fn through(driven: &mut Driven, deployment: &mut Deployment, count: u32) -> Result<u32, String> {
    let mut cursor = Value::Null;
    let mut pages = 0;
    loop {
        pages += 1;
        let answer = watched(driven, deployment, pages, cursor)?;
        let Some(next) = continued(&answer)? else {
            return Ok(pages);
        };
        cursor = next;
        if pages > count {
            return Err("the list never ended".to_owned());
        }
    }
}

struct Loads {
    most: u64,
    runs: u64,
    pages: u64,
    bounded: u64,
    causes: [u64; 4],
    edit: u64,
    stale: u64,
    showing: u64,
    answered: u64,
    between: u64,
    refusing: u64,
    published: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Push {
    Answered,
    Refused,
    Offline,
}

/// The visible row a device edits once the list is loaded.
#[derive(Clone, Copy)]
enum Edit {
    First,
    Middle,
    Last,
}

impl Edit {
    const fn name(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Middle => "middle",
            Self::Last => "last",
        }
    }

    const fn answered(self) -> (Self, Push) {
        (self, Push::Answered)
    }

    fn row(self, count: u32) -> u32 {
        let visible = |at: &u32| !hidden(*at);
        match self {
            Self::First => (0..count).find(visible),
            Self::Middle => (count / 2..count).find(visible),
            Self::Last => (0..count).rev().find(visible),
        }
        .unwrap_or(0)
    }
}

/// `loads` at `n` and at `10 * n` rows, their stores `label` with `-n` and `-10n` in `dir`.
fn pair(
    (pack, dir, label): (&str, &Path, &str),
    n: u32,
    at: (Edit, Push),
    ends: usize,
) -> Result<(Loads, Loads), String> {
    Ok((
        loads(pack, &dir.join(format!("{label}-n")), n, at, ends)?,
        loads(pack, &dir.join(format!("{label}-10n")), 10 * n, at, ends)?,
    ))
}

/// docs/spec/sync/pages.yaml, Stand: the runs each `loadMore` of a list ending on `ends` withheld
/// rows takes, those a next page's end owed the page before it, and what shows a device edit.
fn loads(
    pack: &str,
    dir: &Path,
    count: u32,
    (edit, push): (Edit, Push),
    ends: usize,
) -> Result<Loads, String> {
    let (mut driven, mut deployment, _) = identified(pack, dir, count, ends > 0)?;
    deployment.ends = ends;
    let first = watched(&mut driven, &mut deployment, 1, Value::Null)?;
    let mut cursor = continued(&first)?.ok_or("the list ended on its first page")?;
    let (mut most, mut runs, mut pages, mut causes) = (0, 0, 1, [0; 4]);
    loop {
        pages += 1;
        let before = driven.core.watch_runs();
        let from = driven.core.watch_causes().len();
        let answer = watched(&mut driven, &mut deployment, pages, cursor)?;
        let ran = driven.core.watch_runs() - before;
        most = most.max(ran);
        runs += ran;
        for (watch, cause) in &driven.core.watch_causes()[from..] {
            let at = match (*watch == pages, *watch + 1 == pages, cause) {
                (true, _, Queued::Opened) => 0,
                (true, _, Queued::Owed | Queued::Landed) => 1,
                (false, true, _) => 2,
                _ => 3,
            };
            causes[at] += 1;
        }
        let Some(next) = continued(&answer)? else {
            let before = driven.core.watch_runs();
            let since = driven.published.as_ref().map_or_default(Vec::len);
            driven.call(
                CallKind::Mutation,
                "watch:bump",
                &object(vec![
                    ("run", Value::String(RUN.to_owned())),
                    ("n", Value::Float64(f64::from(edit.row(count)))),
                    ("body", Value::String("bumped".to_owned())),
                ]),
            )?;
            let row = edit.row(count);
            let showing = (1..=pages)
                .filter(|page| shows(&driven, *page, row).is_some())
                .count();
            let shown: Vec<u32> = (1..=pages)
                .filter(|page| shows(&driven, *page, row).is_some())
                .collect();
            let stale = shown
                .iter()
                .filter(|page| shows(&driven, **page, row).is_some_and(|shown| shown != "bumped"))
                .count();
            let published = driven
                .published
                .iter()
                .flatten()
                .skip(since)
                .filter(|publication| {
                    publication
                        .subscribers
                        .iter()
                        .any(|watch| shown.contains(watch))
                })
                .count();
            let edit_runs = driven.core.watch_runs() - before;
            let (between, refusing, forever) = pushed(
                &mut driven,
                &mut deployment,
                (&shown, row),
                (push, ends > 0),
            )?;
            return Ok(Loads {
                answered: u64::try_from(forever).unwrap_or(u64::MAX),
                between: u64::try_from(between).unwrap_or(u64::MAX),
                refusing: u64::try_from(refusing).unwrap_or(u64::MAX),
                published: u64::try_from(published).unwrap_or(u64::MAX),
                stale: u64::try_from(stale).unwrap_or(u64::MAX),
                showing: u64::try_from(showing).unwrap_or(u64::MAX),
                most,
                runs,
                pages: u64::from(pages - 1),
                bounded: driven.core.watch_bounded(),
                causes,
                edit: edit_runs,
            });
        };
        cursor = next;
        if pages > count {
            return Err("the list never ended".to_owned());
        }
    }
}

/// What shows a device edit of `row` while its push is `push`: the pages still on its old content
/// between the push answer and the copy, those refused offline, and those that never lift.
fn pushed(
    driven: &mut Driven,
    deployment: &mut Deployment,
    (shown, row): (&[u32], u32),
    (push, held): (Push, bool),
) -> Result<(usize, usize, usize), String> {
    let (mut between, mut refusing, mut forever) = (0, 0, 0);
    if !held {
        return Ok((between, refusing, forever));
    }
    let left = |driven: &Driven, body: &str| {
        shown
            .iter()
            .filter(|page| shows(driven, **page, row).as_deref() != Some(body))
            .count()
    };
    match push {
        Push::Answered | Push::Offline => {
            if push == Push::Offline {
                driven.drive(vec![CoreInput::Network { online: false }])?;
                driven.wire.clear();
                refusing = shown
                    .iter()
                    .filter(|page| shows(driven, **page, row).is_none())
                    .count();
                driven.drive(vec![CoreInput::Network { online: true }])?;
            }
            deployment.patches.push_back((row, "bumped".to_owned()));
            deployment.answer(driven)?;
            if !deployment.patches.is_empty() {
                return Err("the device sent no push of its edit".to_owned());
            }
            between = left(driven, "bumped");
            let updates = deployment.edit(row, "bumped");
            deployment.transition(driven, &updates)?;
            forever = left(driven, "bumped");
        }
        Push::Refused => {
            deployment.answer(driven)?;
            let updates = deployment.edit(row, "other");
            deployment.transition(driven, &updates)?;
            forever = left(driven, "other");
        }
    }
    Ok((between, refusing, forever))
}

fn shows(driven: &Driven, watch: u32, at: u32) -> Option<String> {
    let answer = answered(driven, watch)?;
    let id = Value::String(Deployment::id(at));
    answer
        .get("page")
        .unwrap_or(&answer)
        .as_array()?
        .iter()
        .find(|row| row.get("_id") == Some(&id))?
        .get("body")?
        .as_str()
        .map(str::to_owned)
}

/// docs/spec/queries/watches.yaml, Paged: the watches showing other content of a row than the
/// store holds once another device changed only its content.
fn edited(pack: &str, dir: &Path, count: u32, merged: bool) -> Result<u64, String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    let pages = through(&mut driven, &mut deployment, count)?;
    let ends = deployment.ends();
    let at = *ends.get(ends.len() / 2).ok_or("the list has one page")?;
    let detail = pages + 1;
    let args = object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("lo", Value::Float64(f64::from(at))),
        ("hi", Value::Float64(f64::from(at + 1))),
    ]);
    deployment.edited.insert(at, "edited".to_owned());
    driven.drive(vec![CoreInput::Watch {
        watch: detail,
        provider: 0,
        request: request(CallKind::Query, "watch:window", &args),
        hosted: true,
    }])?;
    let body = if merged {
        let mut frames = Vec::new();
        for effect in std::mem::take(&mut driven.wire) {
            match effect {
                CoreEffect::Send { message, .. } => {
                    if let Some(text) = deployment.reply(&message)? {
                        frames.push(CoreInput::Frame {
                            socket: deployment.socket,
                            text: text.into(),
                        });
                    }
                }
                other => driven.wire.push(other),
            }
        }
        let updates = deployment.edit(at, "edited again");
        frames.push(deployment.framed(&updates));
        driven.drive(frames)?;
        deployment.answer(&mut driven)?;
        "edited again"
    } else {
        deployment.answer(&mut driven)?;
        let updates = deployment.edit(at, "edited");
        deployment.transition(&mut driven, &updates)?;
        "edited"
    };
    let listed = (1..=pages).filter(|page| shows(&driven, *page, at).is_some());
    if listed.count() == 0 {
        return Err("no page shows the edited row".to_owned());
    }
    let stale = (1..=pages)
        .filter(|page| shows(&driven, *page, at).is_some_and(|shown| shown != body))
        .count()
        + usize::from(shows(&driven, detail, at).as_deref() != Some(body));
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let stored = driven
        .call(CallKind::Query, "watch:window", &args)?
        .and_then(|rows| {
            rows.as_array()?
                .first()?
                .get("body")?
                .as_str()
                .map(str::to_owned)
        });
    if stored.as_deref() != Some(body) {
        return Err(format!("the store holds {stored:?} of the edited row"));
    }
    Ok(u64::try_from(stale).unwrap_or(u64::MAX))
}

/// docs/spec/queries/pagination.yaml, Position: the deployment deletes every row of the second
/// page while the pages past it are held, online, or while the device is closed, which reopens
/// offline over its copies and then connects.
fn emptied(pack: &str, dir: &Path, count: u32, reload: bool) -> Result<Refused, String> {
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    let pages = through(&mut driven, &mut deployment, count)?;
    let gone: Vec<f64> = deployment.second().into_iter().map(f64::from).collect();
    let mut shown = shown(count);
    shown.retain(|n| !gone.contains(n));
    let rows: Vec<u32> = deployment.second();
    if !reload {
        let updates = deployment.delete(&rows)?;
        deployment.transition(&mut driven, &updates)?;
        return deleted(&driven, pages, &shown);
    }
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    deployment.delete(&rows)?;
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    for page in 1..=pages {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        match continued(&answer)? {
            Some(next) => cursor = next,
            None => break,
        }
    }
    driven.drive(vec![CoreInput::Network { online: true }])?;
    deployment.answer(&mut driven)?;
    deleted(&driven, pages, &shown)
}

fn deleted(driven: &Driven, pages: u32, shown: &[f64]) -> Result<Refused, String> {
    let (listed, loading) = answering(driven, pages)?;
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

fn shown(count: u32) -> Vec<f64> {
    (0..count)
        .filter(|at| !hidden(*at))
        .map(f64::from)
        .collect()
}

/// docs/spec/queries/watches.yaml, Unreturned
fn withheld(pack: &str, dir: &Path, count: u32) -> Result<Withheld, String> {
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    deployment.ends = 1;
    let pages = through(&mut driven, &mut deployment, count)?;
    let shown = shown(count);
    let online = checked(&listed(&driven, pages)?, &shown);
    let mut cursors = vec![Value::Null];
    for page in 1..pages {
        let answer = answered(&driven, page).ok_or("a page answered nothing online")?;
        cursors.push(continued(&answer)?.ok_or("a page before the last is done")?);
    }
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let (again_paged, mut refused) = repaged(&mut driven, &mut deployment, pages)?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(format!("{RUN}-elsewhere"))),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(8.0)),
        ]),
    )?;
    let (written, again) = answering(&driven, pages)?;
    refused += again;
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    for (page, cursor) in (1..).zip(cursors) {
        driven.drive(vec![CoreInput::Watch {
            watch: page,
            provider: 0,
            request: request(
                CallKind::Query,
                deployment.items.query(),
                &shown_args(cursor),
            ),
            hosted: true,
        }])?;
    }
    let (reloaded, again) = answering(&driven, pages)?;
    refused += again;
    let offline = [again_paged, written, reloaded]
        .iter()
        .map(|listed| checked(listed, &shown))
        .fold((0, 0, 0), |sum, venue| {
            (sum.0 + venue.0, sum.1 + venue.1, sum.2 + venue.2)
        });
    Ok(Withheld {
        online,
        offline,
        refused,
    })
}

/// How a venue's pages end: the rows each page short of the last withholds, how many of them,
/// from the first, the device then holds whole, and whether it inserted them itself.
#[derive(Clone, Copy)]
struct Ends {
    items: Items,
    withheld: usize,
    held: usize,
    own: bool,
    split: bool,
}

impl Ends {
    const fn one(items: Items) -> Self {
        Self {
            items,
            withheld: 1,
            held: 1,
            own: false,
            split: false,
        }
    }
}

/// docs/spec/queries/watches.yaml, Upgraded
fn held(pack: &str, dir: &Path, count: u32, ends: Ends) -> Result<Kept, String> {
    let (mut driven, mut deployment, _) = identified(pack, dir, count, ends.own)?;
    deployment.ends = ends.withheld;
    deployment.items = ends.items;
    if ends.split {
        deployment.split = deployment.halving();
    }
    if ends.own {
        let inserted = deployment.ends();
        deployment.inserts = inserted.iter().copied().collect();
        for at in inserted {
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
            deployment.answer(&mut driven)?;
        }
        if !deployment.inserts.is_empty() {
            return Err("the device's inserts never settled".to_owned());
        }
    }
    let pages = through(&mut driven, &mut deployment, count)?;
    let (mut held, mut unheld) = (Vec::new(), Vec::new());
    for (at, row) in deployment.withheld.iter().enumerate() {
        if at % ends.withheld < ends.held {
            held.push(*row);
        } else {
            unheld.push(*row);
        }
    }
    for (watch, at) in (pages + 1..).zip(&held) {
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("lo", Value::Float64(f64::from(*at))),
            ("hi", Value::Float64(f64::from(*at + 1))),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, "watch:window", &args),
            hosted: true,
        }])?;
        deployment.answer(&mut driven)?;
    }
    Ok(Kept {
        driven,
        deployment,
        pages,
        held,
        unheld,
    })
}

struct Kept {
    driven: Driven,
    deployment: Deployment,
    pages: u32,
    held: Vec<u32>,
    unheld: Vec<u32>,
}

/// docs/spec/queries/watches.yaml, Upgraded
fn upgraded(pack: &str, dir: &Path, count: u32, ends: Ends) -> Result<Withheld, String> {
    let reversed = ends.items == Items::Reversed;
    let Kept {
        mut driven,
        mut deployment,
        pages,
        held,
        unheld,
    } = held(pack, dir, count, ends)?;
    let first = held
        .first()
        .copied()
        .ok_or("no page ended on a withheld row")?;
    let mut shown = shown(count);
    let online = checked(&ordered(&driven, pages, reversed)?.0, &shown);
    let copies = (1..=pages)
        .map(|page| {
            answered(&driven, page)
                .map(|answer| rows(&answer))
                .transpose()
        })
        .collect::<Result<Vec<_>, String>>()?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let inserted = f64::from(first) + 0.5;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(8.0)),
            ("from", Value::Float64(inserted)),
        ]),
    )?;
    shown.push(inserted);
    shown.sort_by(f64::total_cmp);
    shown.retain(|n| {
        !unheld
            .iter()
            .any(|at| f64::from(*at).to_bits() == n.to_bits())
    });
    let (offline, refused) = ordered(&driven, pages, reversed)?;
    if !unheld.is_empty() {
        for (page, copy) in (1..).zip(copies) {
            let copy = copy.unwrap_or_default();
            if answered(&driven, page).is_none() {
                shown.retain(|n| {
                    n.to_bits() != inserted.to_bits()
                        && copy.iter().all(|row| row.to_bits() != n.to_bits())
                });
            }
        }
    }
    Ok(Withheld {
        online,
        offline: checked(&offline, &shown),
        refused,
    })
}

/// docs/spec/sync/pages.yaml, Stand: another device moves the first page's withheld row, held
/// whole, past the page after it; then a write offline in each of the first three pages runs them.
fn shifted(pack: &str, dir: &Path, count: u32) -> Result<Refused, String> {
    let Kept {
        mut driven,
        mut deployment,
        pages,
        held,
        ..
    } = held(pack, dir, count, Ends::one(Items::Plain))?;
    let (Some(row), Some(past)) = (held.first().copied(), held.get(2).copied()) else {
        return Err("too few pages ended on a withheld row".to_owned());
    };
    let to = f64::from(past) + 0.25;
    deployment.shift(&mut driven, row, to)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut shown = shown(count);
    shown.retain(|n| n.to_bits() != f64::from(row).to_bits());
    shown.push(to);
    for at in held.iter().take(3) {
        let inserted = f64::from(*at) + 0.5;
        driven.call(
            CallKind::Mutation,
            "watch:seed",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("count", Value::Float64(1.0)),
                ("bytes", Value::Float64(8.0)),
                ("from", Value::Float64(inserted)),
            ]),
        )?;
        shown.push(inserted);
    }
    shown.sort_by(f64::total_cmp);
    let (listed, loading) = answering(&driven, pages)?;
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

/// docs/spec/sync/pages.yaml, Stand: a page split, or held twice and one closed, past a moved stand.
fn seam(pack: &str, dir: &Path, count: u32, split: bool) -> Result<Refused, String> {
    let Kept {
        mut driven,
        mut deployment,
        pages,
        held,
        ..
    } = held(
        pack,
        dir,
        count,
        Ends {
            split,
            ..Ends::one(Items::Plain)
        },
    )?;
    let (Some(row), Some(end)) = (held.first().copied(), held.get(1).copied()) else {
        return Err("too few pages ended on a withheld row".to_owned());
    };
    let before = (1..=pages)
        .find(|page| {
            answered(&driven, *page)
                .and_then(|answer| rows(&answer).ok())
                .is_some_and(|rows| rows.last() == Some(&f64::from(row)))
        })
        .ok_or("no page ends on the first withheld row")?;
    let page = before + 1;
    let continues = |driven: &Driven, page: u32| {
        answered(driven, page)
            .as_ref()
            .map(continued)
            .transpose()?
            .flatten()
            .ok_or_else(|| format!("page {page} has no end"))
    };
    let (start, stop) = (continues(&driven, before)?, continues(&driven, page)?);
    let extra = pages + u32::try_from(held.len()).unwrap_or(u32::MAX) + 1;
    let mut order: Vec<u32> = (1..=pages).collect();
    let to = if split {
        let half = answered(&driven, page)
            .and_then(|answer| answer.get("splitCursor").cloned())
            .filter(|half| matches!(half, Value::String(_)))
            .ok_or("the page was not split")?;
        let at = deployment.split.ok_or("the deployment split no page")?;
        asked(
            &mut driven,
            &mut deployment,
            extra,
            vec![("cursor", start), ("endCursor", half.clone())],
        )?;
        asked(
            &mut driven,
            &mut deployment,
            extra + 1,
            vec![("cursor", half), ("endCursor", stop)],
        )?;
        let at_page = usize::try_from(page - 1).unwrap_or(usize::MAX);
        order.splice(at_page..=at_page, [extra, extra + 1]);
        driven.drive(vec![CoreInput::Unwatch { watch: page }])?;
        f64::from(at) + 0.25
    } else {
        asked(
            &mut driven,
            &mut deployment,
            extra,
            vec![("cursor", start), ("id", Value::Float64(2.0))],
        )?;
        driven.drive(vec![CoreInput::Unwatch { watch: extra }])?;
        f64::from(end) + 0.25
    };
    deployment.answer(&mut driven)?;
    deployment.shift(&mut driven, row, to)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut shown = shown(count);
    shown.retain(|n| n.to_bits() != f64::from(row).to_bits());
    shown.push(to);
    let at = order
        .iter()
        .position(|watch| *watch == before)
        .ok_or("the page before left the list")?;
    for watch in order.iter().skip(at).take(3) {
        shown.extend(inside(&mut driven, *watch)?);
    }
    shown.sort_by(f64::total_cmp);
    let (listed, loading) = sequenced(&driven, &order, false)?;
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

/// Inserts a row inside the page `watch` lists, offline, which runs it.
fn inside(driven: &mut Driven, watch: u32) -> Result<Option<f64>, String> {
    let listed = answered(driven, watch)
        .map(|answer| rows(&answer))
        .transpose()?
        .unwrap_or_default();
    let inserted = match listed.as_slice() {
        [first, second, ..] => (first + second) / 2.0,
        [first] => first - 0.5,
        [] => return Ok(None),
    };
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(8.0)),
            ("from", Value::Float64(inserted)),
        ]),
    )?;
    Ok(Some(inserted))
}

/// docs/spec/sync/pages.yaml, Stand
fn moved(pack: &str, dir: &Path, count: u32) -> Result<Refused, String> {
    let Kept {
        mut driven,
        mut deployment,
        pages,
        held,
        ..
    } = held(pack, dir, count, Ends::one(Items::Plain))?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut shown = shown(count);
    let moves = [
        (RUN, f64::from(count) + 0.25),
        ("elsewhere", 0.0),
        (RUN, -0.5),
    ];
    for (at, (into, to)) in held.iter().zip(moves) {
        driven.call(
            CallKind::Mutation,
            "watch:move",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(f64::from(*at))),
                ("into", Value::String(into.to_owned())),
                ("to", Value::Float64(to)),
            ]),
        )?;
        shown.retain(|n| n.to_bits() != f64::from(*at).to_bits());
        if into == RUN {
            shown.push(to);
        }
    }
    shown.sort_by(f64::total_cmp);
    let (listed, loading) = answering(&driven, pages)?;
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

fn list(
    driven: &mut Driven,
    deployment: &mut Deployment,
    first: u32,
    size: u32,
    id: Option<f64>,
) -> Result<Vec<u32>, String> {
    let (mut cursor, mut pages) = (Value::Null, Vec::new());
    loop {
        let watch = first + u32::try_from(pages.len()).unwrap_or(u32::MAX);
        pages.push(watch);
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(
                CallKind::Query,
                Items::Plain.query(),
                &sized(size, id, vec![("cursor", cursor)]),
            ),
            hosted: true,
        }])?;
        deployment.answer(driven)?;
        let answer =
            answered(driven, watch).ok_or_else(|| format!("page {watch} answered nothing"))?;
        let Some(next) = continued(&answer)? else {
            return Ok(pages);
        };
        cursor = next;
        if pages.len() > usize::try_from(deployment.count).unwrap_or(usize::MAX) {
            return Err("the list never ended".to_owned());
        }
    }
}

fn sized(size: u32, id: Option<f64>, options: Vec<(&str, Value)>) -> Value {
    let mut paged = vec![
        ("numItems", Value::Float64(f64::from(size))),
        ("maximumRowsRead", Value::Float64(f64::from(4 * size))),
    ];
    paged.extend(id.map(|id| ("id", Value::Float64(id))));
    paged.extend(options);
    object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("paginationOpts", object(paged)),
    ])
}

fn hold(driven: &mut Driven, deployment: &mut Deployment, first: u32) -> Result<(), String> {
    for (watch, at) in (first..).zip(deployment.withheld.clone()) {
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("lo", Value::Float64(f64::from(at))),
            ("hi", Value::Float64(f64::from(at + 1))),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, "watch:window", &args),
            hosted: true,
        }])?;
        deployment.answer(driven)?;
    }
    Ok(())
}

/// Lists of 4 and 6 rows a page, and the row ending a page of both, moved between their next ends.
struct Shared {
    driven: Driven,
    deployment: Deployment,
    short: Vec<u32>,
    long: Vec<u32>,
    at: usize,
    moved: u32,
    to: f64,
}

fn sharing(pack: &str, dir: &Path, count: u32) -> Result<Shared, String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    deployment.ends = 1;
    let short = list(&mut driven, &mut deployment, 1, PAGE, None)?;
    let long = list(&mut driven, &mut deployment, 1001, PAGE + 2, None)?;
    hold(&mut driven, &mut deployment, 2001)?;
    let lasts = |driven: &Driven, pages: &[u32]| -> Vec<Option<f64>> {
        pages
            .iter()
            .map(|page| {
                answered(driven, *page)
                    .and_then(|answer| rows(&answer).ok())
                    .and_then(|rows| rows.last().copied())
            })
            .collect()
    };
    let (ends, longer) = (lasts(&driven, &short), lasts(&driven, &long));
    let (row, to, at) = ends
        .windows(2)
        .enumerate()
        .find_map(|(at, pair)| {
            let (row, next) = (pair[0]?, pair[1]?);
            let from = longer.iter().position(|end| *end == Some(row))?;
            let further = longer.get(from + 1).copied().flatten()?;
            (further > next + 0.5).then_some((row, next + 0.25, at))
        })
        .ok_or("no row ends a page of both lists")?;
    let moved = deployment
        .withheld
        .iter()
        .copied()
        .find(|withheld| f64::from(*withheld).to_bits() == row.to_bits())
        .ok_or("the row both lists end on is not withheld")?;
    Ok(Shared {
        driven,
        deployment,
        short,
        long,
        at,
        moved,
        to,
    })
}

impl Shared {
    fn shown(&self) -> Vec<f64> {
        let mut shown = shown(self.deployment.count);
        shown.retain(|n| n.to_bits() != f64::from(self.moved).to_bits());
        shown.push(self.to);
        shown
    }

    fn counted(&self, pages: &[u32], shown: &[f64]) -> Result<Refused, String> {
        let (listed, loading) = sequenced(&self.driven, pages, false)?;
        let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
        Ok(Refused {
            listed: checked(&listed, shown),
            loading,
            foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
        })
    }

    fn offline(&mut self) -> Result<(), String> {
        self.deployment
            .shift(&mut self.driven, self.moved, self.to)?;
        self.driven
            .drive(vec![CoreInput::Network { online: false }])?;
        self.deployment.answer(&mut self.driven)
    }

    fn after(&self, page: u32) -> Result<Value, String> {
        answered(&self.driven, page)
            .as_ref()
            .map(continued)
            .transpose()?
            .flatten()
            .ok_or_else(|| format!("page {page} has no end"))
    }
}

/// docs/spec/sync/pages.yaml, Stand
fn lists(pack: &str, dir: &Path, count: u32) -> Result<[Refused; 2], String> {
    let mut shared = sharing(pack, dir, count)?;
    shared.offline()?;
    let mut shown = shared.shown();
    for watch in shared.short.clone().iter().skip(shared.at).take(3) {
        shown.extend(inside(&mut shared.driven, *watch)?);
    }
    shown.sort_by(f64::total_cmp);
    Ok([
        shared.counted(&shared.short, &shown)?,
        shared.counted(&shared.long, &shown)?,
    ])
}

/// docs/spec/sync/pages.yaml, Stand
fn siblings(pack: &str, dir: &Path, count: u32, halved: bool) -> Result<Refused, String> {
    let mut shared = sharing(pack, dir, count)?;
    let (before, after) = (shared.short[shared.at], shared.short[shared.at + 1]);
    let (start, stop) = (shared.after(before)?, shared.after(after)?);
    if halved {
        shared
            .driven
            .drive(vec![CoreInput::Unwatch { watch: after }])?;
        shared.deployment.answer(&mut shared.driven)?;
    }
    shared.offline()?;
    if halved {
        shared.driven.drive(vec![CoreInput::Watch {
            watch: 3001,
            provider: 0,
            request: request(
                CallKind::Query,
                Items::Plain.query(),
                &sized(
                    PAGE,
                    Some(2.0),
                    vec![("cursor", start), ("endCursor", stop)],
                ),
            ),
            hosted: true,
        }])?;
    } else {
        shared
            .driven
            .drive(vec![CoreInput::Unwatch { watch: after }])?;
    }
    shared.deployment.answer(&mut shared.driven)?;
    let mut shown = shared.shown();
    shown.sort_by(f64::total_cmp);
    shared.counted(&shared.long, &shown)
}

/// docs/spec/sync/pages.yaml, Stand
fn crowded(pack: &str, dir: &Path, count: u32, lists: u32) -> Result<(u64, u64), String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    deployment.ends = 1;
    let mut firsts = Vec::new();
    for at in 0..lists {
        let first = 1 + 1000 * at;
        list(
            &mut driven,
            &mut deployment,
            first,
            PAGE,
            Some(f64::from(at + 1)),
        )?;
        firsts.push(first);
    }
    hold(&mut driven, &mut deployment, 900_001)?;
    let (runs, closed) = (driven.core.watch_runs(), driven.core.watch_closed());
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    inside(&mut driven, firsts[0] + 2)?;
    Ok((
        driven.core.watch_runs() - runs,
        driven.core.watch_closed() - closed,
    ))
}

fn paged(pack: &str, dir: &Path, count: u32) -> Result<Paged, String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    let pages = through(&mut driven, &mut deployment, count)?;
    let shown = shown(count);
    let online = checked(&listed(&driven, pages)?, &shown);
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let offline = checked(&listed(&driven, pages)?, &shown);
    let mut inserted = shown;
    let gaps = std::iter::once(-1.0).chain(
        (READ..count)
            .filter(|at| hidden(*at) && !hidden(at - 1))
            .map(|at| f64::from(at) + 0.5),
    );
    for at in gaps {
        driven.call(
            CallKind::Mutation,
            "watch:seed",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("count", Value::Float64(1.0)),
                ("bytes", Value::Float64(8.0)),
                ("from", Value::Float64(at)),
            ]),
        )?;
        inserted.push(at);
    }
    let written = checked(&listed(&driven, pages)?, &inserted);
    Ok(Paged {
        early: u64::from(deployment.pages().saturating_sub(pages)),
        venues: [online, offline, written],
        behind: deployment.behind,
        unstood: deployment.unstood,
    })
}

type Listed = (u64, u64, u64);

struct Withheld {
    online: Listed,
    offline: Listed,
    refused: u64,
}

fn venue(item: &str, venue: &str, n: u32, few: &Withheld, many: &Withheld) -> bool {
    let mut pass = listing(
        item,
        &format!("online, {venue}"),
        n,
        few.online,
        many.online,
    );
    let offline = format!("offline, {venue}");
    pass &= listing(item, &offline, n, few.offline, many.offline);
    pass &= super::none(
        item,
        &format!("pages refused, {offline}"),
        "pages",
        u64::from(n),
        few.refused,
        many.refused,
    );
    pass
}

fn listing(item: &str, venue: &str, n: u32, few: Listed, many: Listed) -> bool {
    let mut pass = true;
    for (name, unit, few, many) in [
        ("rows listed twice", "rows", few.0, many.0),
        ("rows missed", "rows", few.1, many.1),
        ("rows out of order", "steps back", few.2, many.2),
    ] {
        pass &= super::none(
            item,
            &format!("{name}, {venue}"),
            unit,
            u64::from(n),
            few,
            many,
        );
    }
    pass
}

fn refusal(
    (item, foreign): (&str, &str),
    venue: &str,
    n: u32,
    few: &Refused,
    many: &Refused,
) -> bool {
    let mut pass = listing(item, venue, n, few.listed, many.listed);
    pass &= super::none(
        item,
        &format!("pages answering nothing, {venue}"),
        "pages",
        u64::from(n),
        few.loading,
        many.loading,
    );
    pass &= super::none(
        item,
        &format!("{foreign}, {venue}"),
        "rows",
        u64::from(n),
        few.foreign,
        many.foreign,
    );
    pass
}

fn upgrades(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    pass &= venue(
        "Upgraded",
        "each withheld row held whole, a row inserted after the first",
        n,
        &upgraded(pack, &dir.join("upgraded-n"), n, Ends::one(Items::Plain))?,
        &upgraded(
            pack,
            &dir.join("upgraded-10n"),
            10 * n,
            Ends::one(Items::Plain),
        )?,
    );
    pass &= venue(
        "Stand",
        "each page's rows reversed, its first withheld and held whole, a row inserted after it",
        n,
        &upgraded(pack, &dir.join("reversed-n"), n, Ends::one(Items::Reversed))?,
        &upgraded(
            pack,
            &dir.join("reversed-10n"),
            10 * n,
            Ends::one(Items::Reversed),
        )?,
    );
    pass &= venue(
        "Stand",
        "each row wrapped, the page's last withheld and held whole, a row inserted after it",
        n,
        &upgraded(pack, &dir.join("boxed-n"), n, Ends::one(Items::Boxed))?,
        &upgraded(
            pack,
            &dir.join("boxed-10n"),
            10 * n,
            Ends::one(Items::Boxed),
        )?,
    );
    let few = moved(pack, &dir.join("moved-n"), n)?;
    let many = moved(pack, &dir.join("moved-10n"), 10 * n)?;
    pass &= refusal(
        ("Stand", "rows listed where they no longer stand"),
        "withheld end rows held whole, then moved offline by index key",
        n,
        &few,
        &many,
    );
    Ok(pass)
}

fn mixes(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    let venues = [
        (
            "mixed",
            "each row joined to a carried row, the page's last withheld and held whole, a row inserted after it",
            Ends::one(Items::Mixed),
        ),
        (
            "own",
            "each page's last row inserted by this device and withheld, a row inserted after the first",
            Ends {
                own: true,
                ..Ends::one(Items::Plain)
            },
        ),
    ];
    for (name, venue_name, ends) in venues {
        pass &= venue(
            "Stand",
            venue_name,
            n,
            &upgraded(pack, &dir.join(format!("{name}-n")), n, ends)?,
            &upgraded(pack, &dir.join(format!("{name}-10n")), 10 * n, ends)?,
        );
    }
    let partial = Ends {
        withheld: 2,
        ..Ends::one(Items::Plain)
    };
    let few = upgraded(pack, &dir.join("partial-n"), n, partial)?;
    let many = upgraded(pack, &dir.join("partial-10n"), 10 * n, partial)?;
    let venue_name = "each page's last two rows withheld, the first of them held whole, a row inserted after the first";
    pass &= listing(
        "Stand",
        &format!("online, {venue_name}"),
        n,
        few.online,
        many.online,
    );
    pass &= listing(
        "Stand",
        &format!("offline, {venue_name}"),
        n,
        few.offline,
        many.offline,
    );
    println!(
        "stand {n} and {} rows, {venue_name}: {} and {} pages pending offline (docs/spec/queries/watches.yaml, Unreturned)",
        10 * n,
        few.refused,
        many.refused
    );
    let few = shifted(pack, &dir.join("shifted-n"), n)?;
    let many = shifted(pack, &dir.join("shifted-10n"), 10 * n)?;
    pass &= refusal(
        ("Stand", "rows listed where they no longer stand"),
        "offline, a withheld end row held whole moved by another device past the next page",
        n,
        &few,
        &many,
    );
    for (name, split, venue_name) in [
        (
            "split",
            true,
            "offline, the page after a withheld end row held whole split, the row moved by another device into its second half",
        ),
        (
            "twice",
            false,
            "offline, the page after a withheld end row held whole subscribed twice and one closed, the row moved by another device past it",
        ),
    ] {
        let few = seam(pack, &dir.join(format!("{name}-n")), n, split)?;
        let many = seam(pack, &dir.join(format!("{name}-10n")), 10 * n, split)?;
        pass &= refusal(
            ("Stand", "rows listed where they no longer stand"),
            venue_name,
            n,
            &few,
            &many,
        );
    }
    Ok(pass)
}

/// docs/spec/queries/pagination.yaml, Position and Reloaded; docs/spec/sync/pages.yaml, Stand
fn positions(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    const VENUES: [(bool, &str); 2] = [
        (
            false,
            "the second page's rows deleted by the deployment, online",
        ),
        (
            true,
            "the second page's rows deleted by the deployment while closed, reopened offline, then online",
        ),
    ];
    let mut pass = true;
    for (reload, venue) in VENUES {
        let name = if reload { "reload" } else { "online" };
        pass &= refusal(
            ("Position", "deleted rows listed"),
            venue,
            n,
            &emptied(pack, &dir.join(format!("emptied-{name}-n")), n, reload)?,
            &emptied(
                pack,
                &dir.join(format!("emptied-{name}-10n")),
                10 * n,
                reload,
            )?,
        );
    }
    let mut edits = Vec::new();
    for edit in [Edit::First, Edit::Middle, Edit::Last] {
        let name = edit.name();
        let (few, many) = pair((pack, dir, &format!("loads-{name}")), n, edit.answered(), 0)?;
        edits.push((edit, few, many));
    }
    let Some((_, few, many)) = edits.last() else {
        return Err("no list was loaded".to_owned());
    };
    println!(
        "stand {n} and {} rows: {} and {} loadMores took {} and {} watch runs, at most {} and {} each",
        10 * n,
        few.pages,
        many.pages,
        few.runs,
        many.runs,
        few.most,
        many.most
    );
    println!(
        "stand {n} and {} rows: runs per loadMore by cause, the new page's open {} and {}, the new page on its copy landing {} and {}, the page before {} and {}, other {} and {}",
        10 * n,
        few.causes[0],
        many.causes[0],
        few.causes[1],
        many.causes[1],
        few.causes[2],
        many.causes[2],
        few.causes[3],
        many.causes[3]
    );
    for (edit, few, many) in &edits {
        pass &= super::one(
            "Reached",
            &format!(
                "watch runs of a device edit of the {} row after the loads, a list ending on no withheld row",
                edit.name()
            ),
            "runs",
            u64::from(n),
            few.edit,
            many.edit,
        );
    }
    for (merged, venue) in [
        (
            false,
            "a row's content changed by another device, a query of the row opened before the pinned page's copy of it lands",
        ),
        (
            true,
            "a row's content changed twice by another device, the pinned page's copy of the second landing in the turn of the query's copy of the first",
        ),
    ] {
        let name = if merged { "merged" } else { "edited" };
        pass &= super::none(
            "Paged",
            &format!("watches showing a row's content the store no longer holds, {venue}"),
            "watches",
            u64::from(n),
            edited(pack, &dir.join(format!("{name}-n")), n, merged)?,
            edited(pack, &dir.join(format!("{name}-10n")), 10 * n, merged)?,
        );
    }
    pass &= super::none(
        "Stand",
        "runs of the page before a loadMore's page, a list ending on no withheld row",
        "runs",
        u64::from(n),
        few.bounded,
        many.bounded,
    );
    Ok(pass)
}

/// docs/spec/queries/watches.yaml, Unreturned
fn bumped(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    for edit in [Edit::First, Edit::Middle, Edit::Last] {
        let name = edit.name();
        let (few, many) = pair(
            (pack, dir, &format!("withheld-{name}")),
            n,
            edit.answered(),
            1,
        )?;
        println!(
            "stand {n} and {} rows: after the loads, a device edit of the {name} row took {} and {} watch runs, shown by {} and {} pages, {} and {} of them holding its old content and {} and {} publications of them until its push is answered, a list whose pages end on a withheld row",
            10 * n,
            few.edit,
            many.edit,
            few.showing,
            many.showing,
            few.stale,
            many.stale,
            few.published,
            many.published
        );
        pass &= super::none(
            "Unreturned",
            &format!(
                "pages not showing a row this device edited, the {name} row of a list whose pages end on a withheld row, once its push is answered"
            ),
            "pages",
            u64::from(n),
            few.answered,
            many.answered,
        );
        println!(
            "stand {n} and {} rows: between its push answer and the copy of the edit, {} and {} pages show the {name} row's old content",
            10 * n,
            few.between,
            many.between
        );
    }
    let edit = Edit::Middle;
    for (push, ending) in [
        (
            Push::Refused,
            "its push is refused, then another device's copy of the row lands",
        ),
        (
            Push::Offline,
            "the device goes offline while its push is unanswered, then online with the push answered and the copy landed",
        ),
    ] {
        let name = format!(
            "{}-{}",
            edit.name(),
            if push == Push::Refused {
                "refused"
            } else {
                "offline"
            }
        );
        let (few, many) = pair((pack, dir, &format!("withheld-{name}")), n, (edit, push), 1)?;
        if push == Push::Offline {
            println!(
                "stand {n} and {} rows: offline with the edit unanswered, {} and {} of the {} and {} pages showing the row are refused",
                10 * n,
                few.refusing,
                many.refusing,
                few.showing,
                many.showing
            );
        }
        pass &= super::none(
            "Unreturned",
            &format!(
                "pages still holding the middle row's old content, a list whose pages end on a withheld row, {ending}"
            ),
            "pages",
            u64::from(n),
            few.answered,
            many.answered,
        );
    }
    Ok(pass)
}

/// docs/spec/sync/pages.yaml, Stand
fn shared(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    let (few, many) = (
        lists(pack, &dir.join("lists-n"), n)?,
        lists(pack, &dir.join("lists-10n"), 10 * n)?,
    );
    for ((list, few), many) in ["4", "6"].iter().zip(&few).zip(&many) {
        pass &= refusal(
            ("Stand", "rows listed where they no longer stand"),
            &format!(
                "offline, the {list}-row list of two lists of one query, each page ending on a withheld row held whole, the row both end a page on moved by another device past the shorter list's next end"
            ),
            n,
            few,
            many,
        );
    }
    for (halved, event) in [
        (false, "the 4-row list's page after it closed"),
        (
            true,
            "a half of the 4-row list's page after it, closed before the move, opened",
        ),
    ] {
        let name = if halved { "halved" } else { "retired" };
        pass &= refusal(
            ("Stand", "rows listed where they no longer stand"),
            &format!(
                "offline, the 6-row list of two lists of one query, each page ending on a withheld row held whole, the row both end a page on moved by another device past the shorter list's next end, then {event}"
            ),
            n,
            &siblings(pack, &dir.join(format!("{name}-n")), n, halved)?,
            &siblings(pack, &dir.join(format!("{name}-10n")), 10 * n, halved)?,
        );
    }
    Ok(pass)
}

const CAP: &str = "00112233445566778899aabbccddeeff";

/// A deployment of `titles`: a run `r` of `present` rows, and one row it names in no run, which a
/// `titles:refs` read of every present row by id and of that row whole is answered over.
struct Titled {
    present: u32,
    version: u64,
    seen: u64,
    socket: u32,
    query_set: u64,
    served: super::driver::Served,
    refs: Vec<u64>,
    windows: Vec<u64>,
    window: Option<serde_json::Value>,
    edited: BTreeMap<u32, String>,
    landed: u32,
    skipped: Option<u32>,
    /// Each `titles:edit` push is answered `merge`, its held record applied, for a settle to flip.
    flipping: bool,
    /// The next `titles:edit` push is answered `reclaimed`: a copy of the store pushed under its
    /// replica (docs/spec/sync/reclaim.yaml, Refused).
    reclaiming: bool,
    /// The writer the first `titles:edit` push went under, whose markers a settle flips.
    flipped: Option<String>,
    /// The device's `markers` reads, each with the writer it asks of.
    markers: Vec<(u64, String)>,
    /// The next push holding a `titles:edit` runs, and its answer is lost on the wire.
    withholding: bool,
    /// Each `titles:edit` record the deployment ran, by its replica and mutation id: a resend under
    /// one replica is answered from its receipt, under another it runs again.
    ran: BTreeSet<(String, String)>,
    /// The `titles:window` opens the device sent, and the bytes of each answer.
    opened: usize,
    opens: Vec<usize>,
    /// The identity key and identity the identity read answers, signed out when none.
    signed: Option<(&'static str, &'static str)>,
    /// Each writer a `titles:edit` push's held records went under.
    writers: BTreeSet<String>,
}

impl Titled {
    /// Whether the device reads the markers of a writer other than the one the flip settles,
    /// as one a reclaim rotated from does, refused where that is not `rotated`.
    fn retired(&self, rotated: bool) -> Result<(), String> {
        let fresh = self
            .markers
            .iter()
            .any(|(_, writer)| self.flipped.as_ref() != Some(writer));
        if rotated == fresh {
            return Ok(());
        }
        Err(format!(
            "stand: the device reads markers of {} writers after the reclaim",
            self.markers.len()
        ))
    }

    fn new(present: u32) -> Self {
        Self {
            present,
            version: 0,
            seen: 0,
            socket: 0,
            query_set: 0,
            served: super::driver::Served::default(),
            refs: Vec::new(),
            windows: Vec::new(),
            window: None,
            edited: BTreeMap::new(),
            landed: 0,
            skipped: None,
            flipping: false,
            reclaiming: false,
            flipped: None,
            markers: Vec::new(),
            withholding: false,
            ran: BTreeSet::new(),
            opened: 0,
            opens: Vec::new(),
            signed: None,
            writers: BTreeSet::new(),
        }
    }

    fn id(at: u32) -> String {
        super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX))
    }

    fn row(&self, at: u32) -> String {
        let title = self.edited.get(&at).cloned().unwrap_or_else(|| {
            if at == self.present {
                "s".to_owned()
            } else {
                format!("t{at}")
            }
        });
        format!(
            r#"{{"table":"titles","rowId":"{}","fields":{{"_creationTime":{at},"run":"r","n":{at},"title":"{title}"}},"caps":[{{"field":"title","cap":"{CAP}","upTo":0}}]}}"#,
            Self::id(at)
        )
    }

    fn window(&self, request: &serde_json::Value) -> String {
        let args = &request["args"];
        let (lo, hi) = (
            args["lo"].as_f64().unwrap_or(0.0),
            args["hi"].as_f64().unwrap_or(0.0),
        );
        let rows: Vec<u32> = (0..self.present)
            .filter(|at| (lo..hi).contains(&f64::from(*at)) && self.skipped != Some(*at))
            .collect();
        let unreturned = Self::id(self.present + 1);
        let mut members: Vec<String> = rows
            .iter()
            .map(|at| format!(r#"{{"table":"titles","rowId":"{}"}}"#, Self::id(*at)))
            .collect();
        members.push(format!(r#"{{"table":"titles","rowId":"{unreturned}"}}"#));
        let mut changes: Vec<String> = rows.iter().map(|at| self.row(*at)).collect();
        changes.push(format!(r#"{{"table":"titles","rowId":"{unreturned}"}}"#));
        let spliced: Vec<String> = rows
            .iter()
            .enumerate()
            .map(|(index, at)| {
                format!(
                    r#"{{"path":"/{index}","table":"titles","rowId":"{}"}}"#,
                    Self::id(*at)
                )
            })
            .collect();
        format!(
            r#"{{"pages":[{{"members":[{}],"changes":[{}],"files":[],"withheld":true,"result":[{}],"resultRows":[{}],"resultHash":"w{}"}}],"spans":[{{"at":0,"query":"titles:window"}}]}}"#,
            members.join(","),
            changes.join(","),
            vec!["null"; rows.len()].join(","),
            spliced.join(","),
            self.skipped.map_or_default(|at| at + 1)
        )
    }

    fn refs(&self) -> String {
        let absent = self.present;
        let mut members: Vec<String> = (0..self.present)
            .map(|at| format!(r#"{{"table":"titles","rowId":"{}"}}"#, Self::id(at)))
            .collect();
        members.push(format!(
            r#"{{"table":"titles","rowId":"{}"}}"#,
            Self::id(absent)
        ));
        let mut changes: Vec<String> = (0..self.present)
            .map(|at| format!(r#"{{"table":"titles","rowId":"{}"}}"#, Self::id(at)))
            .collect();
        changes.push(self.row(absent));
        let ns: Vec<String> = (0..self.present).map(|at| at.to_string()).collect();
        format!(
            r#"{{"pages":[{{"members":[{}],"changes":[{}],"files":[],"withheld":true,"result":{{"ns":[{}],"shown":null}},"resultRows":[{{"path":"/shown","table":"titles","rowId":"{}"}}],"resultHash":"refs:{}"}}],"spans":[{{"at":0,"query":"titles:refs"}}]}}"#,
            members.join(","),
            changes.join(","),
            ns.join(","),
            Self::id(absent),
            self.landed
        )
    }

    fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        if frame["type"].as_str() == Some("Mutation") {
            return Ok(self.mutated(&frame));
        }
        if frame["type"].as_str() != Some("ModifyQuerySet") {
            return Ok(None);
        }
        let new = frame["newVersion"].as_u64().unwrap_or(0);
        self.query_set = new;
        let mut updates = Vec::new();
        for add in frame["modifications"].as_array().into_iter().flatten() {
            let query = add["queryId"].as_u64().unwrap_or(0);
            if add["type"] == "Remove" {
                self.markers.retain(|(open, _)| *open != query);
                self.windows.retain(|open| *open != query);
                self.refs.retain(|open| *open != query);
                self.served.remove(query);
            }
            if add["type"] != "Add" {
                continue;
            }
            let request = &add["args"][0]["request"];
            let value = match (request["kind"].as_str(), request["functionName"].as_str()) {
                (Some("open"), Some("titles:window")) => {
                    self.opened += 1;
                    self.windows.push(query);
                    self.window = Some(request.clone());
                    let answer = self.window(request);
                    self.opens.push(answer.len());
                    answer
                }
                (Some("identity"), _) => {
                    let (key, identity) = self.signed.unwrap_or(("", "null"));
                    format!(
                        r#"{{"contractId":"{}","identityKey":"{key}","identity":{identity},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
                        storage::CURRENT_WIRE_CONTRACT_ID
                    )
                }
                (Some("markers"), _) => {
                    let writer = request["writer"].as_str().unwrap_or_default();
                    self.markers.push((query, writer.to_owned()));
                    r#"{"markers":[]}"#.to_owned()
                }
                (Some("open"), Some("titles:refs")) => {
                    self.refs.push(query);
                    self.refs()
                }
                _ => match self.served.answer(query, request) {
                    Some(answer) => answer?,
                    None => continue,
                },
            };
            self.served.keep(&value);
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

    /// The push of `titles:seed` inserting the absent row, answered under the id the copy names
    /// it by, or of `titles:edit` of that row, which the gates edit only at its end.
    fn mutated(&mut self, frame: &serde_json::Value) -> Option<String> {
        let request = &frame["args"][0]["request"];
        let records = request["records"].as_array()?;
        let (at, id) = (self.present, Self::id(self.present));
        let mut answers = Vec::new();
        let mut edited = false;
        for record in records {
            let counter = record["counter"].as_i64().unwrap_or(-1);
            let edit = record["functionName"].as_str() == Some("titles:edit");
            if edit {
                edited = true;
                if let Some(writer) = request["held"]["writer"].as_str() {
                    self.writers.insert(writer.to_owned());
                }
                self.ran.insert((
                    request["replicaId"].as_str().unwrap_or_default().to_owned(),
                    record["randomSeed"].as_str().unwrap_or_default().to_owned(),
                ));
            }
            if self.reclaiming && edit {
                self.reclaiming = false;
                answers.push(format!(
                    r#"{{"outcome":"reclaimed","readyThrough":{counter},"rows":[]}}"#
                ));
                continue;
            }
            if self.flipping && edit {
                if self.flipped.is_none() {
                    self.flipped = request["held"]["writer"].as_str().map(str::to_owned);
                }
                answers.push(format!(
                    r#"{{"outcome":"merge","readyThrough":{counter},"stamp":{},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                    counter + 1
                ));
                continue;
            }
            let inserts = match record["functionName"].as_str() {
                Some("titles:seed") => format!(r#"[{{"ordinal":0,"table":"titles","id":"{id}"}}]"#),
                Some("titles:edit") if record["args"]["id"].as_str() == Some(id.as_str()) => {
                    let mut title = self
                        .edited
                        .get(&at)
                        .cloned()
                        .unwrap_or_else(|| "s".to_owned());
                    title.push_str(record["args"]["text"].as_str()?);
                    self.edited.insert(at, title);
                    "[]".to_owned()
                }
                _ => return None,
            };
            let title = self.edited.get(&at).map_or("s", String::as_str);
            answers.push(format!(
                r#"{{"outcome":"none","readyThrough":{counter},"rows":[{{"op":"put","table":"titles","rowId":"{id}","fields":{{"_id":"{id}","_creationTime":{at},"run":"r","n":{at},"title":"{title}"}},"plainHash":"h"}}],"effects":{{"inserts":{inserts},"schedules":[],"uploads":[],"revisions":[]}}}}"#
            ));
        }
        if edited && self.withholding {
            self.withholding = false;
            return None;
        }
        Some(format!(
            r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192}}}}"#,
            frame["requestId"].as_u64().unwrap_or(0),
            answers.join(",")
        ))
    }

    fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.socket = socket;
                        self.seen = 0;
                        self.refs.clear();
                        self.windows.clear();
                        self.markers.clear();
                        self.served.clear();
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

    fn transition(&mut self, driven: &mut Driven, updates: &[String]) -> Result<(), String> {
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(self.seen),
            super::driver::timestamp(self.version + 1),
            updates.join(","),
            set = self.query_set,
        );
        self.version += 1;
        self.seen = self.version;
        driven.drive(vec![CoreInput::Frame {
            socket: self.socket,
            text: text.into(),
        }])?;
        self.answer(driven)
    }

    fn updated(query: u64, value: &str) -> String {
        format!(r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#)
    }

    /// Each open of the span `query` names and each `rows` read of it, answered `value`.
    fn updates(&mut self, value: &str, query: &str, opens: &[u64]) -> Result<Vec<String>, String> {
        self.served.keep(value);
        let mut updates: Vec<String> = opens
            .iter()
            .map(|open| Self::updated(*open, value))
            .collect();
        for (read, answer) in self
            .served
            .spanned(&serde_json::json!({ "at": 0, "query": query }))?
        {
            updates.push(Self::updated(read, &answer));
        }
        Ok(updates)
    }

    /// Row `at` retitled `title` in the deployment's pages: every `titles:refs` read answered
    /// again when it is the absent row, else every `titles:window` read.
    fn retitle(&mut self, driven: &mut Driven, at: u32, title: &str) -> Result<(), String> {
        self.edited.insert(at, title.to_owned());
        if at == self.present {
            self.landed += 1;
            let value = self.refs();
            let updates = self.updates(&value, "titles:refs", &self.refs.clone())?;
            return self.transition(driven, &updates);
        }
        self.rewrite(driven)
    }

    /// A settle flips the device's first held record of row 0's title (docs/spec/fields/log.yaml,
    /// Settled): the markers read of the writer its push went under names it, and the window shows
    /// the row without it. A device holding no markers read of that writer is told nothing of the
    /// flip.
    fn flip(&mut self, driven: &mut Driven) -> Result<(), String> {
        let field = storage::reference("titles", &Self::id(0), "title");
        let mut updates: Vec<String> = self
            .markers
            .iter()
            .filter(|(_, writer)| self.flipped.as_ref() == Some(writer))
            .map(|(markers, _)| {
                Self::updated(
                    *markers,
                    &format!(
                        r#"{{"markers":[{{"id":"m1","field":"{field}","flipped":[{{"counter":1,"code":"EMBEDDED_REJECTED"}}]}}]}}"#
                    ),
                )
            })
            .collect();
        if let Some(request) = self.window.clone() {
            let value = self.window(&request);
            updates.extend(self.updates(&value, "titles:window", &self.windows.clone())?);
        }
        self.transition(driven, &updates)
    }

    fn rewrite(&mut self, driven: &mut Driven) -> Result<(), String> {
        let updates = match self.window.clone() {
            Some(request) => {
                let value = self.window(&request);
                self.updates(&value, "titles:window", &self.windows.clone())?
            }
            None => Vec::new(),
        };
        self.transition(driven, &updates)
    }
}

fn ran(driven: &Driven, from: usize, subscriber: u32) -> u64 {
    let Some(watch) = driven.core.watch_of(subscriber) else {
        return 0;
    };
    let runs = driven
        .core
        .watch_causes()
        .iter()
        .skip(from)
        .filter(|(ran, _)| *ran == watch)
        .count();
    u64::try_from(runs).unwrap_or(u64::MAX)
}

struct Copies {
    edit: u64,
    window: u64,
    landed: u64,
    shown: String,
    absent: u64,
    joined: u64,
    left: u64,
    own: u64,
}

struct Minted {
    rekeyed: u64,
    edited: u64,
    settled: u64,
    landed: u64,
    shown: String,
}

const REFS: u32 = 2;
const WINDOW: u32 = 1;

/// docs/spec/queries/watches.yaml, Copied: a watch reading `count` held rows by id and one absent
/// row, answered by the deployment's copy, beside a window of the held rows answered by theirs.
fn copied(pack: &str, dir: &Path, count: u32) -> Result<Copies, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.skipped = Some(1);
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: WINDOW,
        provider: 0,
        request: request(CallKind::Query, "titles:window", &window),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let ids = Value::Array((0..count).map(|at| Value::String(Titled::id(at))).collect());
    let refs = object(vec![
        ("ids", ids),
        ("shown", Value::String(Titled::id(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: REFS,
        provider: 0,
        request: request(CallKind::Query, "titles:refs", &refs),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let title = |value: Option<Value>| match value {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    let edit = |driven: &mut Driven, at: u32| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(at))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String("e".to_owned())),
            ]),
        )
    };
    let from = driven.core.watch_causes().len();
    deployment.retitle(&mut driven, 0, "t0x")?;
    let (edited, windowed) = (ran(&driven, from, REFS), ran(&driven, from, WINDOW));
    let held = title(
        answered(&driven, WINDOW)
            .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
            .and_then(|row| row.get("title").cloned()),
    );
    let from = driven.core.watch_causes().len();
    deployment.retitle(&mut driven, count, "sx")?;
    let landed = ran(&driven, from, REFS);
    let shown = format!(
        "{} {held}",
        title(
            answered(&driven, REFS)
                .and_then(|answer| answer.get("shown").cloned())
                .and_then(|row| row.get("title").cloned())
        )
    );
    let from = driven.core.watch_causes().len();
    edit(&mut driven, count)?;
    deployment.answer(&mut driven)?;
    let absent = ran(&driven, from, REFS);
    let filed = driven.core.watch_shown_refiled();
    deployment.skipped = None;
    deployment.rewrite(&mut driven)?;
    let joined = driven.core.watch_shown_refiled() - filed;
    let filed = driven.core.watch_shown_refiled();
    deployment.skipped = Some(1);
    deployment.rewrite(&mut driven)?;
    let left = driven.core.watch_shown_refiled() - filed;
    let own = driven.core.watch_shown_refiled();
    edit(&mut driven, 0)?;
    deployment.answer(&mut driven)?;
    let own = driven.core.watch_shown_refiled() - own;
    Ok(Copies {
        edit: edited,
        window: windowed,
        landed,
        shown,
        absent,
        joined,
        left,
        own,
    })
}

/// docs/spec/queries/watches.yaml, Copied: a watch reading `count` held rows by id and an absent
/// row, answered by the copy, when this device inserts that row and its push is answered under the
/// id the copy named it by.
fn minted(pack: &str, dir: &Path, count: u32) -> Result<Minted, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let ids = Value::Array((0..count).map(|at| Value::String(Titled::id(at))).collect());
    let refs = object(vec![
        ("ids", ids),
        ("shown", Value::String(Titled::id(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: REFS,
        provider: 0,
        request: request(CallKind::Query, "titles:refs", &refs),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let from = driven.core.watch_causes().len();
    driven.call(
        CallKind::Mutation,
        "titles:seed",
        &object(vec![
            ("run", Value::String("r".to_owned())),
            ("n", Value::Float64(f64::from(count))),
            ("title", Value::String("s".to_owned())),
        ]),
    )?;
    deployment.answer(&mut driven)?;
    let rekeyed = ran(&driven, from, REFS);
    let from = driven.core.watch_causes().len();
    driven.call(
        CallKind::Mutation,
        "titles:edit",
        &object(vec![
            ("id", Value::String(Titled::id(count))),
            ("pos", Value::Float64(99.0)),
            ("remove", Value::Float64(0.0)),
            ("text", Value::String("e".to_owned())),
        ]),
    )?;
    let edited = ran(&driven, from, REFS);
    let from = driven.core.watch_causes().len();
    deployment.answer(&mut driven)?;
    let settled = ran(&driven, from, REFS);
    let from = driven.core.watch_causes().len();
    deployment.retitle(&mut driven, count, "se")?;
    let shown = match answered(&driven, REFS)
        .and_then(|answer| answer.get("shown").cloned())
        .and_then(|row| row.get("title").cloned())
    {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    Ok(Minted {
        rekeyed,
        edited,
        settled,
        landed: ran(&driven, from, REFS),
        shown,
    })
}

/// What a refused held record left: the row's title, and each `rejected` revision of the row.
struct Rejects {
    before: String,
    shown: String,
    archived: Vec<(String, String)>,
}

/// What stands between a held record's merged push and its flip.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Between {
    Nothing,
    /// The store closes and reopens, so only what the store kept names the write's mutation.
    Reopened,
    /// A second edit of the row is pending, which the first's revision does not hold.
    Later,
    /// A second edit is answered `reclaimed`, the store rotates to a fresh writer, and then
    /// reopens: the first record waits on the retired writer's fold (docs/spec/sync/reclaim.yaml,
    /// Rotate).
    Rotated,
}

/// docs/spec/mutations/revisions.yaml, Archive: a held row of `count` this device edits, whose push
/// the deployment answers `merge` and whose held record a settle then flips (docs/spec/fields/log.yaml,
/// Settled): the row shows the deployment's title again, and the write stays as one `rejected`
/// revision holding the title as the device rendered it, whatever stands `between` the answer and
/// the flip.
fn rejected(pack: &str, dir: &Path, count: u32, between: Between) -> Result<Rejects, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    let watched = |driven: &mut Driven| {
        driven.drive(vec![CoreInput::Watch {
            watch: WINDOW,
            provider: 0,
            request: request(CallKind::Query, "titles:window", &window),
            hosted: true,
        }])
    };
    watched(&mut driven)?;
    deployment.answer(&mut driven)?;
    let edit = |driven: &mut Driven, text: &str| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String(text.to_owned())),
            ]),
        )
    };
    edit(&mut driven, "e")?;
    deployment.answer(&mut driven)?;
    deployment.reclaiming = between == Between::Rotated;
    if matches!(between, Between::Later | Between::Rotated) {
        edit(&mut driven, "f")?;
        deployment.answer(&mut driven)?;
    }
    let first = |driven: &Driven| match answered(driven, WINDOW)
        .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
        .and_then(|row| row.get("title").cloned())
    {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    let before = first(&driven);
    if matches!(between, Between::Reopened | Between::Rotated) {
        let step = driven.step;
        driven
            .core
            .close(super::device::now(step + 1))
            .map_err(|error| error.to_string())?;
        drop(driven);
        let db = dir.join("device.db").to_string_lossy().into_owned();
        driven = Driven::after(&db, true, 8, step + 2)?;
        started(&mut driven, &root, true)?;
        deployment.answer(&mut driven)?;
        driven.published = Some(Vec::new());
        watched(&mut driven)?;
        deployment.answer(&mut driven)?;
    }
    deployment.retired(between == Between::Rotated)?;
    deployment.flip(&mut driven)?;
    let shown = first(&driven);
    driven.drive(vec![CoreInput::Watch {
        watch: REFS,
        provider: 0,
        request: request(
            CallKind::Query,
            "titles:archive",
            &object(vec![("id", Value::String(Titled::id(0)))]),
        ),
        hosted: false,
    }])?;
    let archived = answered(&driven, REFS)
        .and_then(|listed| listed.as_array().map(<[Value]>::to_vec))
        .unwrap_or_default()
        .iter()
        .map(|revision| {
            let text = |name: &str| match revision.get(name) {
                Some(Value::String(text)) => text.clone(),
                _ => String::new(),
            };
            (text("title"), text("code"))
        })
        .collect();
    Ok(Rejects {
        before,
        shown,
        archived,
    })
}

/// docs/spec/mutations/revisions.yaml, Archive
fn rejects(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    for between in [
        Between::Nothing,
        Between::Reopened,
        Between::Later,
        Between::Rotated,
    ] {
        pass &= rejecting(pack, dir, n, between)?;
    }
    Ok(pass)
}

/// docs/spec/mutations/revisions.yaml, Archive, whatever stands between the push's answer and the
/// flip.
fn rejecting(pack: &str, dir: &Path, n: u32, between: Between) -> Result<bool, String> {
    let (few, many) = (
        rejected(pack, &dir.join("rejected-n"), n, between)?,
        rejected(pack, &dir.join("rejected-10n"), 10 * n, between)?,
    );
    let (venue, reopen, after) = match between {
        Between::Reopened => (", the store reopened before the flip", "; reopened", "t0"),
        Between::Later => (", a later edit pending", "; a later edit pending", "t0f"),
        Between::Rotated => (
            ", a reclaim rotated its writer and the store reopened before the flip",
            "; rotated and reopened",
            "t0",
        ),
        Between::Nothing => ("", "", "t0"),
    };
    let flipped = |rejects: &Rejects| {
        rejects
            .archived
            .iter()
            .filter(|(title, code)| title == "t0e" && code == "EMBEDDED_REJECTED")
            .count() as u64
    };
    let listed = |rejects: &Rejects| {
        rejects
            .archived
            .iter()
            .map(|(title, code)| format!("{title} {code}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "stand {n} and {} rows: a held edit of row 0 a settle flipped after its push merged{venue} showed {} and {}, then {} and {}, kept as {} and {} rejected revisions ({}; {})",
        10 * n,
        few.before,
        many.before,
        few.shown,
        many.shown,
        few.archived.len(),
        many.archived.len(),
        listed(&few),
        listed(&many)
    );
    let lost = |rejects: &Rejects| {
        u64::from(
            !rejects
                .archived
                .iter()
                .any(|(title, code)| title == "t0e" && code == "EMBEDDED_REJECTED"),
        )
    };
    let mut pass = super::none(
        "Archive",
        &format!(
            "refused held writes no rejected revision keeps, a held record a settle flipped after its push merged{venue}"
        ),
        "writes",
        u64::from(n),
        lost(&few),
        lost(&many),
    );
    pass &= super::one(
        "Archive",
        &format!("rejected revisions the flipped held write keeps{reopen}"),
        "revisions",
        u64::from(n),
        flipped(&few),
        flipped(&many),
    );
    Ok(pass && few.shown == after && many.shown == after)
}

/// What a clear left of a held edit of row 0: its title before the clear, as the watch answered
/// it again after the clear, as a fresh watch of the cleared partition answers it, once the store
/// reopened, and whether the clear answered.
struct Cleared {
    before: String,
    republished: String,
    /// What the open watch published after the clear, in order: `loading` or the row's title.
    trail: Vec<String>,
    watched: String,
    reopened: String,
    answered: bool,
}

/// docs/spec/sync/auth/partitions.yaml, Clear: a held edit of row 0 of `count` whose push the
/// deployment answered, its fold not landed, and then a clear. The partition's field copies go with
/// its rows, so the row shows the deployment's title as the cleared partition's pages answer it,
/// and again once the store reopened.
fn cleared(pack: &str, dir: &Path, count: u32) -> Result<Cleared, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    let watched = |driven: &mut Driven| {
        driven.drive(vec![CoreInput::Watch {
            watch: WINDOW,
            provider: 0,
            request: request(CallKind::Query, "titles:window", &window),
            hosted: true,
        }])
    };
    watched(&mut driven)?;
    deployment.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "titles:edit",
        &object(vec![
            ("id", Value::String(Titled::id(0))),
            ("pos", Value::Float64(99.0)),
            ("remove", Value::Float64(0.0)),
            ("text", Value::String("e".to_owned())),
        ]),
    )?;
    deployment.answer(&mut driven)?;
    let first = |driven: &Driven| match answered(driven, WINDOW)
        .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
        .and_then(|row| row.get("title").cloned())
    {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    let before = first(&driven);
    driven.published = Some(Vec::new());
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Reset { call }])?;
    let answered = matches!(driven.settled(call), Some(CoreAnswer::Done));
    deployment.answer(&mut driven)?;
    let republished = first(&driven);
    let trail = driven
        .published
        .iter()
        .flatten()
        .filter(|publication| publication.subscribers.contains(&WINDOW))
        .map(|publication| match &publication.answer {
            None => "loading".to_owned(),
            Some(CoreAnswer::Returned { value }) => Value::decode(value)
                .ok()
                .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
                .and_then(|row| row.get("title").cloned())
                .map_or_else(
                    || "no row".to_owned(),
                    |title| match title {
                        Value::String(title) => title,
                        _ => "untitled".to_owned(),
                    },
                ),
            Some(_) => "refused".to_owned(),
        })
        .collect();
    driven.drive(vec![CoreInput::Unwatch { watch: WINDOW }])?;
    watched(&mut driven)?;
    deployment.answer(&mut driven)?;
    let rewatched = first(&driven);
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, true)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    watched(&mut driven)?;
    deployment.answer(&mut driven)?;
    Ok(Cleared {
        before,
        republished,
        trail,
        watched: rewatched,
        reopened: first(&driven),
        answered,
    })
}

/// docs/spec/sync/auth/partitions.yaml, Clear
fn clears(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        cleared(pack, &dir.join("cleared-n"), n)?,
        cleared(pack, &dir.join("cleared-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows: a held edit of row 0 whose push merged showed {} and {}, then after a clear (answered {} and {}) {} and {} (the open watch published [{}] and [{}]), watched again {} and {}, then reopened {} and {}",
        10 * n,
        few.before,
        many.before,
        few.answered,
        many.answered,
        few.republished,
        many.republished,
        few.trail.join(", "),
        many.trail.join(", "),
        few.watched,
        many.watched,
        few.reopened,
        many.reopened
    );
    let shown = |cleared: &Cleared| {
        u64::from(cleared.republished != "t0")
            + u64::from(cleared.watched != "t0")
            + u64::from(cleared.reopened != "t0")
    };
    let pass = super::none(
        "Clear",
        "views not showing the partition a clear emptied, its open watch, watched again and after a reopen",
        "views",
        u64::from(n),
        shown(&few),
        shown(&many),
    );
    Ok(pass && few.answered && many.answered)
}

/// What a clear left of a held edit of row 0 whose push the deployment ran.
struct Flown {
    /// The replicas the deployment ran the edit under, each a run.
    runs: usize,
    /// Row 0's title once the session after the clear settled the edit, then once the
    /// deployment's settle flipped it, the `rejected` revisions that kept it, and the times the
    /// open window loaded since the clear.
    shown: String,
    loads: usize,
    /// The window's opens the device sent since the clear, and the bytes each answer carried.
    opens: usize,
    bytes: Vec<usize>,
    flipped: String,
    archived: usize,
    /// Whether a later edit went under another replica than the first.
    rotated: bool,
}

/// docs/spec/sync/auth/partitions.yaml, Clear and Unpushed: a held edit of row 0 whose push the
/// deployment ran, then a clear: answered before it (`flying` false), or with its answer lost on
/// the wire when the clear came. The partition's pages are pulled again while a kept record stays
/// held, and the deployment's settle then flips it (docs/spec/sync/reclaim.yaml, Rotate: an
/// answered record waits on its retired writer's markers), and a later edit goes under the
/// partition's next replica.
#[expect(clippy::too_many_lines, reason = "one scenario, a step after another")]
fn flight(pack: &str, dir: &Path, count: u32, flying: bool, clears: u32) -> Result<Flown, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: WINDOW,
        provider: 0,
        request: request(CallKind::Query, "titles:window", &window),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    deployment.withholding = flying;
    let edit = |driven: &mut Driven, text: &str| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String(text.to_owned())),
            ]),
        )
    };
    edit(&mut driven, "e")?;
    deployment.answer(&mut driven)?;
    if deployment.ran.is_empty() {
        return Err("stand: the edit was never pushed".to_owned());
    }
    driven.published = Some(Vec::new());
    let opened = deployment.opened;
    for _ in 0..clears {
        let call = driven.next_call();
        driven.drive(vec![CoreInput::Reset { call }])?;
        if !matches!(driven.settled(call), Some(CoreAnswer::Done)) {
            return Err("stand: the clear was not answered".to_owned());
        }
    }
    deployment.answer(&mut driven)?;
    let first = |driven: &Driven| match answered(driven, WINDOW)
        .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
        .and_then(|row| row.get("title").cloned())
    {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    let shown = first(&driven);
    let runs = deployment.ran.len();
    deployment.flip(&mut driven)?;
    let flipped = first(&driven);
    driven.drive(vec![CoreInput::Watch {
        watch: REFS,
        provider: 0,
        request: request(
            CallKind::Query,
            "titles:archive",
            &object(vec![("id", Value::String(Titled::id(0)))]),
        ),
        hosted: false,
    }])?;
    let archived = answered(&driven, REFS)
        .and_then(|listed| listed.as_array().map(<[Value]>::len))
        .unwrap_or_default();
    let loads = driven
        .published
        .iter()
        .flatten()
        .filter(|publication| {
            publication.subscribers.contains(&WINDOW) && publication.answer.is_none()
        })
        .count();
    let opens = deployment.opened - opened;
    let bytes = deployment.opens[deployment.opens.len() - opens..].to_vec();
    edit(&mut driven, "f")?;
    deployment.answer(&mut driven)?;
    let replicas: BTreeSet<&str> = deployment
        .ran
        .iter()
        .map(|(replica, _)| replica.as_str())
        .collect();
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    Ok(Flown {
        runs,
        shown,
        loads,
        opens,
        bytes,
        flipped,
        archived,
        rotated: replicas.len() == 2 && deployment.ran.len() == runs + 1,
    })
}

const OTHER_ISSUER: &str = "https://issuer.test";
const OTHER_KEY: &str = "https://issuer.test|other";
const OTHER_IDENTITY: &str = r#"{"tokenIdentifier":"https://issuer.test|other","issuer":"https://issuer.test","subject":"other"}"#;

/// The token of the other user the switch signs in, as a provider hands one over.
fn other_token() -> String {
    let claims = format!(r#"{{"iss":"{OTHER_ISSUER}","sub":"other"}}"#);
    let payload = super::driver::base64(claims.as_bytes())
        .replace('+', "-")
        .replace('/', "_");
    format!("e30.{}.other", payload.trim_end_matches('='))
}

/// Plays the deployment to the other user's sessions until the core idles: each token read
/// answered with the other user's token, `moved` set once the store moved to its partition.
fn signed(driven: &mut Driven, deployment: &mut Titled, moved: &mut bool) -> Result<(), String> {
    loop {
        let heard = driven.heard.replace(Vec::new()).unwrap_or_default();
        *moved |= heard
            .iter()
            .any(|effect| matches!(effect, CoreEffect::Moved { key } if key == OTHER_KEY));
        let tokens: Vec<CoreInput> = heard
            .iter()
            .filter_map(|effect| match effect {
                CoreEffect::Auth { op, .. } => Some(CoreInput::Token {
                    op: *op,
                    token: Some(other_token()),
                    failure: None,
                }),
                _ => None,
            })
            .collect();
        let quiet = tokens.is_empty() && driven.wire.is_empty();
        if quiet {
            return Ok(());
        }
        driven.drive(tokens)?;
        deployment.answer(driven)?;
    }
}

/// What another user saw after a clear kept the cleared user's held edit on the wire.
struct Foreign {
    /// The window's answers to the other user, in order: row 0's title, `loading`, or `refused`.
    trail: Vec<String>,
    /// The other user's revisions of row 0, and row 0's title after an edit of its own.
    archived: usize,
    edited: String,
    /// Whether the store stood in the other user's partition, and whether the other user's edit
    /// went under the cleared user's replica or held writer.
    moved: bool,
    crossed: bool,
}

/// docs/spec/sync/auth/partitions.yaml, Clear and Reopen: a held edit of row 0 whose answer the
/// clear met on the wire, then the next session's identity read naming another user, who reads
/// the same rows. The kept queue, its field replica, held state and id mappings stay the cleared
/// partition's: the other user's views show the deployment's rows and its own edits alone.
#[expect(clippy::too_many_lines, reason = "one scenario, a step after another")]
fn foreign(pack: &str, dir: &Path, count: u32) -> Result<Foreign, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: WINDOW,
        provider: 0,
        request: request(CallKind::Query, "titles:window", &window),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    deployment.withholding = true;
    let edit = |driven: &mut Driven, text: &str| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String(text.to_owned())),
            ]),
        )
    };
    edit(&mut driven, "e")?;
    deployment.answer(&mut driven)?;
    let (replicas, writers) = (
        deployment
            .ran
            .iter()
            .map(|(replica, _)| replica.clone())
            .collect::<BTreeSet<_>>(),
        deployment.writers.clone(),
    );
    if replicas.is_empty() {
        return Err("stand: the edit was never pushed".to_owned());
    }
    let arrive = driven.next_call();
    driven.drive(vec![CoreInput::Arrive {
        call: arrive,
        hosted: true,
    }])?;
    let Some(CoreAnswer::Provider { provider }) = driven.settled(arrive) else {
        return Err("stand: arrive numbered no provider".to_owned());
    };
    let as_other = |kind: CallKind, name: &str, args: &Value| {
        let mut asked = request(kind, name, args);
        asked.stand = Stand::Provider { provider };
        asked
    };
    deployment.signed = Some((OTHER_KEY, OTHER_IDENTITY));
    driven.heard = Some(Vec::new());
    let call = driven.next_call();
    let auth = driven.next_call();
    driven.drive(vec![
        CoreInput::Reset { call },
        CoreInput::Auth {
            call: auth,
            provider,
            source: true,
            fresh: true,
        },
    ])?;
    if !matches!(driven.settled(call), Some(CoreAnswer::Done)) {
        return Err("stand: the clear was not answered".to_owned());
    }
    let mut moved = false;
    signed(&mut driven, &mut deployment, &mut moved)?;
    driven.published = Some(Vec::new());
    driven.drive(vec![
        CoreInput::Unwatch { watch: WINDOW },
        CoreInput::Watch {
            watch: WINDOW,
            provider,
            request: as_other(CallKind::Query, "titles:window", &window),
            hosted: true,
        },
        CoreInput::Watch {
            watch: REFS,
            provider,
            request: as_other(
                CallKind::Query,
                "titles:archive",
                &object(vec![("id", Value::String(Titled::id(0)))]),
            ),
            hosted: false,
        },
    ])?;
    signed(&mut driven, &mut deployment, &mut moved)?;
    let title = |value: &Value| {
        value
            .as_array()
            .and_then(|rows| rows.first().cloned())
            .and_then(|row| row.get("title").cloned())
            .map_or_else(
                || "no row".to_owned(),
                |title| match title {
                    Value::String(title) => title,
                    _ => "untitled".to_owned(),
                },
            )
    };
    let trail = driven
        .published
        .iter()
        .flatten()
        .filter(|publication| publication.subscribers.contains(&WINDOW))
        .map(|publication| match &publication.answer {
            None => "loading".to_owned(),
            Some(CoreAnswer::Returned { value }) => Value::decode(value)
                .map_or_else(|_| "undecodable".to_owned(), |value| title(&value)),
            Some(_) => "refused".to_owned(),
        })
        .collect();
    let archived = answered(&driven, REFS)
        .and_then(|listed| listed.as_array().map(<[Value]>::len))
        .unwrap_or_default();
    let ran = deployment.ran.clone();
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Call {
        call,
        request: as_other(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String("g".to_owned())),
            ]),
        ),
    }])?;
    signed(&mut driven, &mut deployment, &mut moved)?;
    let edited =
        answered(&driven, WINDOW).map_or_else(|| "nothing".to_owned(), |value| title(&value));
    let own: Vec<&(String, String)> = deployment.ran.difference(&ran).collect();
    let crossed = own.is_empty()
        || own.iter().any(|(replica, _)| replicas.contains(replica))
        || deployment.writers.len() == writers.len();
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    Ok(Foreign {
        trail,
        archived,
        edited,
        moved,
        crossed,
    })
}

/// A device that does not replicate, answering calls under the provider its arrival numbered.
struct Alone {
    driven: Driven,
    provider: u32,
    db: String,
    root: String,
    plays: bool,
}

impl Alone {
    /// A core over `pack` at `dir` that runs its jobs itself, and the options its session would
    /// start with.
    fn open(pack: &str, dir: &Path, plays: bool) -> Result<(Self, binding::RemoteOptions), String> {
        let (driven, root) = Driven::prepared(pack, None, dir, plays, &|_| Ok(()))?;
        let options = super::device::remote_options(&root)?;
        let db = dir.join("device.db").to_string_lossy().into_owned();
        Ok((Self::arrived(driven, db, root, plays)?, options))
    }

    /// The same device closed and opened again over its store.
    fn reopened(self) -> Result<Self, String> {
        let (db, root, plays) = (self.db.clone(), self.root.clone(), self.plays);
        let step = self.driven.step + 2;
        self.close()?;
        Self::arrived(Driven::after(&db, plays, 7, step)?, db, root, plays)
    }

    fn arrived(mut driven: Driven, db: String, root: String, plays: bool) -> Result<Self, String> {
        if let Some(failure) = driven.install(root.clone(), None, Vec::new())? {
            return Err(format!("install: {}", failure.message));
        }
        let arrive = driven.next_call();
        driven.drive(vec![
            CoreInput::Jobs { local: false },
            CoreInput::Arrive {
                call: arrive,
                hosted: false,
            },
        ])?;
        let Some(CoreAnswer::Provider { provider }) = driven.settled(arrive) else {
            return Err("stand: arrive numbered no provider".to_owned());
        };
        Ok(Self {
            driven,
            provider,
            db,
            root,
            plays,
        })
    }

    fn call(&mut self, kind: CallKind, name: &str, args: &Value) -> Result<Value, String> {
        let mut asked = request(kind, name, args);
        asked.stand = Stand::Provider {
            provider: self.provider,
        };
        let call = self.driven.next_call();
        self.driven.drive(vec![CoreInput::Call {
            call,
            request: asked,
        }])?;
        match self.driven.settled(call) {
            Some(CoreAnswer::Returned { value }) => Value::decode(&value)
                .map_err(|_| format!("stand: {name} returned bytes that are not a value")),
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                Err(format!("stand: {name} failed: {}", failure.message))
            }
            _ => Err(format!("stand: {name} did not return")),
        }
    }

    /// Runs the jobs due, then answers the first job's failure that did not succeed, if one did not.
    fn ran(&mut self) -> Result<Option<String>, String> {
        for _ in 0..4 {
            self.driven.drive(Vec::new())?;
        }
        Ok(
            match self.call(CallKind::Query, "later:jobs", &object(Vec::new()))? {
                Value::Array(jobs) => jobs.iter().find_map(|job| match job.get("state") {
                    Some(Value::Object(state)) => match state.get("kind") {
                        Some(Value::String(kind)) if kind != "success" => {
                            Some(match state.get("error") {
                                Some(Value::String(error)) => format!("{kind}: {error}"),
                                _ => kind.clone(),
                            })
                        }
                        _ => None,
                    },
                    _ => None,
                }),
                _ => None,
            },
        )
    }

    fn close(mut self) -> Result<(), String> {
        let step = self.driven.step;
        self.driven
            .core
            .close(super::device::now(step + 1))
            .map_err(|error| error.to_string())
    }
}

/// What a device that does not replicate left of a scheduled append to row 0's title.
struct Unreplicated {
    /// Row 0's title after the job ran, and the job's failure, if it failed.
    title: String,
    failure: Option<String>,
    /// Beside a held edit, once the device replicated: the `titles:edit` records the deployment
    /// ran with the edit's text and with the job's, the jobs the scheduling call's record
    /// scheduled there, and row 0's title once every push was answered.
    edits: usize,
    jobs: usize,
    scheduled: usize,
    answered: String,
}

/// docs/spec/mutations/scheduler.yaml, Unreplicated: a device that does not replicate runs a
/// scheduled replicated mutation itself, and one appending `e` to a collaborative text of row 0
/// of `count` writes it as a call would: no push holds its record. `beside`, an edit appending `g`
/// to the same title is called before the job, its pushed record held, and the device then
/// replicates: it starts its session against a deployment that answers every record applied.
fn scheduled(pack: &str, dir: &Path, count: u32, beside: bool) -> Result<Unreplicated, String> {
    let (mut alone, options) = Alone::open(pack, dir, beside)?;
    for at in 0..count {
        alone.call(
            CallKind::Mutation,
            "titles:seed",
            &object(vec![
                ("run", Value::String("r".to_owned())),
                ("n", Value::Float64(f64::from(at))),
                ("title", Value::String(format!("t{at}"))),
            ]),
        )?;
    }
    let titled = |row: &Value| match row.get("title") {
        Some(Value::String(title)) => title.clone(),
        _ => "untitled".to_owned(),
    };
    let first = |listed: Value| {
        listed
            .as_array()
            .and_then(|rows| rows.first().cloned())
            .ok_or_else(|| "stand: the titles were not listed".to_owned())
    };
    let row = first(alone.call(CallKind::Query, "titles:list", &object(Vec::new()))?)?;
    let Some(id) = row.get("_id").cloned() else {
        return Err("stand: a title has no id".to_owned());
    };
    if beside {
        alone.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", id.clone()),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String("g".to_owned())),
            ]),
        )?;
    }
    alone.call(
        CallKind::Mutation,
        "later:edit",
        &object(vec![("id", id), ("text", Value::String("e".to_owned()))]),
    )?;
    let failure = alone.ran()?;
    let title = titled(&first(alone.call(
        CallKind::Query,
        "titles:list",
        &object(Vec::new()),
    )?)?);
    let mut played = super::scheduled::Played::default();
    let answered = if beside {
        let driven = &mut alone.driven;
        let start = driven.next_call();
        let hosted = driven.next_call();
        driven.drive(vec![
            CoreInput::Jobs { local: true },
            CoreInput::Start {
                call: start,
                options,
            },
            CoreInput::Arrive {
                call: hosted,
                hosted: true,
            },
        ])?;
        played.exchange(driven)?;
        let listed = alone.call(CallKind::Query, "titles:list", &object(Vec::new()))?;
        played.exchange(&mut alone.driven)?;
        listed
            .as_array()
            .and_then(|rows| {
                rows.iter()
                    .map(titled)
                    .find(|title| title.starts_with("t0"))
            })
            .unwrap_or_else(|| "nothing".to_owned())
    } else {
        String::new()
    };
    alone.close()?;
    Ok(Unreplicated {
        title,
        failure,
        edits: played.ran("titles:edit", "g"),
        jobs: played.ran("titles:edit", "e"),
        scheduled: played.scheduled("later:edit"),
        answered,
    })
}

/// docs/spec/mutations/scheduler.yaml, Unreplicated
fn schedules(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        scheduled(pack, &dir.join("scheduled-n"), n, false)?,
        scheduled(pack, &dir.join("scheduled-10n"), 10 * n, false)?,
    );
    println!(
        "stand {n} and {} rows, a device that does not replicate running a scheduled append to row 0's title: {} and {}, the job failing {} and {}",
        10 * n,
        few.title,
        many.title,
        few.failure.as_deref().unwrap_or("never"),
        many.failure.as_deref().unwrap_or("never")
    );
    let lost = |ran: &Unreplicated| u64::from(ran.title != "t0e" || ran.failure.is_some());
    let mut pass = super::none(
        "Unreplicated",
        "scheduled collaborative writes a device that does not replicate lost",
        "writes",
        u64::from(n),
        lost(&few),
        lost(&many),
    );
    let (few, many) = (
        scheduled(pack, &dir.join("beside-n"), n, true)?,
        scheduled(pack, &dir.join("beside-10n"), 10 * n, true)?,
    );
    println!(
        "stand {n} and {} rows, a held edit appending g to row 0's title, then a scheduled append of e the device ran unreplicated: {} and {}, the job failing {} and {}; once it replicated, {} and {}, the deployment running the edit {} and {} times, the job's write {} and {}, and scheduling the job {} and {}",
        10 * n,
        few.title,
        many.title,
        few.failure.as_deref().unwrap_or("never"),
        many.failure.as_deref().unwrap_or("never"),
        few.answered,
        many.answered,
        few.edits,
        many.edits,
        few.jobs,
        many.jobs,
        few.scheduled,
        many.scheduled
    );
    let order = |ran: &Unreplicated| {
        u64::from(ran.title != "t0ge" || ran.failure.is_some() || ran.edits != 1)
    };
    pass &= super::none(
        "Unreplicated",
        "a held edit and a job's write of one title not both kept in order",
        "titles",
        u64::from(n),
        order(&few),
        order(&many),
    );
    let pushed = |ran: &Unreplicated| u64::try_from(ran.jobs).unwrap_or(u64::MAX);
    pass &= super::none(
        "Unreplicated",
        "job writes the deployment ran from the device's pushes once it replicated",
        "runs",
        u64::from(n),
        pushed(&few),
        pushed(&many),
    );
    Ok(pass)
}

/// A scheduled `kinds:put` of `value` to the field `field` of the first of `count` rows, run by a
/// device that does not replicate: the field as the row shows it after, and the job's failure, or
/// a reopen of the device showing the field otherwise.
fn kinded(
    pack: &str,
    dir: &Path,
    count: u32,
    field: &str,
    value: &Value,
) -> Result<(Value, Option<String>), String> {
    let (mut alone, _) = Alone::open(pack, dir, false)?;
    let seed = |at: u32| object(vec![("run", Value::String(format!("r{at}")))]);
    let id = alone.call(CallKind::Mutation, "kinds:seed", &seed(0))?;
    for at in 1..count {
        alone.call(CallKind::Mutation, "kinds:seed", &seed(at))?;
    }
    alone.call(
        CallKind::Mutation,
        "later:put",
        &object(vec![
            ("id", id),
            ("field", Value::String(field.to_owned())),
            ("value", value.clone()),
        ]),
    )?;
    let failure = alone.ran()?;
    let row = alone.call(CallKind::Query, "kinds:get", &seed(0))?;
    let mut alone = alone.reopened()?;
    let reopened = alone.call(CallKind::Query, "kinds:get", &seed(0))?;
    alone.close()?;
    let shown = row.get(field).cloned().unwrap_or(Value::Null);
    let failure = failure.or_else(|| {
        (reopened.get(field) != Some(&shown)).then(|| "a reopen showed it otherwise".to_owned())
    });
    Ok((shown, failure))
}

/// Whether a field as the row shows it holds what a case wrote.
type Probe = Box<dyn Fn(&Value) -> bool>;

/// docs/spec/mutations/scheduler.yaml, Unreplicated: a job's write of each kind the schema
/// offers but text, which `schedules` gates, a field of the `kinds` row.
fn kinds_scheduled(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let number = |n: f64| Value::Float64(n);
    let item = |path: &str, at: &str| {
        let path = path.to_owned();
        let at = at.to_owned();
        move |shown: &Value| {
            shown
                .get(&path)
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .and_then(|item| item.get(&at))
                == Some(&Value::Float64(1.0))
        }
    };
    let rich = object(vec![
        ("text", Value::String("x".to_owned())),
        ("marks", Value::Array(Vec::new())),
    ]);
    let set = Value::Array(vec![number(1.0), number(2.0)]);
    let map = object(vec![("a", number(1.0))]);
    let listed = object(vec![(
        "list",
        Value::Array(vec![object(vec![("n", number(1.0)), ("v", number(1.0))])]),
    )]);
    let tree = object(vec![(
        "tree",
        Value::Array(vec![object(vec![
            ("v", number(1.0)),
            ("children", Value::Array(Vec::new())),
        ])]),
    )]);
    let cases: [(&str, &str, Value, Probe); 6] = [
        (
            "rich",
            "rich",
            rich.clone(),
            Box::new(move |shown| *shown == rich),
        ),
        (
            "count",
            "count",
            number(3.0),
            Box::new(|shown| *shown == Value::Float64(3.0)),
        ),
        (
            "set",
            "set",
            set.clone(),
            Box::new(move |shown| *shown == set),
        ),
        (
            "map",
            "map",
            map.clone(),
            Box::new(move |shown| *shown == map),
        ),
        ("list", "nested", listed, Box::new(item("list", "n"))),
        ("tree", "nested", tree, Box::new(item("tree", "v"))),
    ];
    let mut pass = true;
    for (kind, field, value, shown) in cases {
        let (few, many) = (
            kinded(pack, &dir.join(format!("kind-{kind}-n")), n, field, &value)?,
            kinded(
                pack,
                &dir.join(format!("kind-{kind}-10n")),
                10 * n,
                field,
                &value,
            )?,
        );
        let told = |(row, failure): &(Value, Option<String>)| {
            failure
                .clone()
                .unwrap_or_else(|| if shown(row) { "shown" } else { "not shown" }.to_owned())
        };
        println!(
            "stand {n} and {} rows, a device that does not replicate running a scheduled write of the {kind} field {field}: {} and {}",
            10 * n,
            told(&few),
            told(&many)
        );
        let lost =
            |(row, failure): &(Value, Option<String>)| u64::from(failure.is_some() || !shown(row));
        pass &= super::none(
            "Unreplicated",
            &format!("scheduled {kind} writes a device that does not replicate lost"),
            "writes",
            u64::from(n),
            lost(&few),
            lost(&many),
        );
    }
    Ok(pass)
}

/// Each open's answer bytes, in order.
fn listed_bytes(bytes: &[usize]) -> String {
    bytes
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

/// What a reclaim's rotation did to an open window.
struct Rotation {
    /// The window's opens from the reclaimed edit through a later edit under the fresh replica,
    /// the bytes each answer carried, and the subscriptions it held before and after.
    opens: usize,
    bytes: Vec<usize>,
    held: (usize, usize),
    /// The window's publications over the same span that put it back to loading.
    loads: usize,
    /// The replicas the deployment ran edits under, and the runs of the later edit.
    replicas: usize,
    later: usize,
}

/// docs/spec/sync/reclaim.yaml, Rotate, and docs/spec/sync/pages.yaml, Stateless: an edit of a
/// store whose window is open is answered `reclaimed`, the settle flips the edit before it, and
/// the store rotates to a fresh replica, which a later edit goes under.
/// The rotation keeps every page and no open names a replica, so the window opens nothing again
/// and never loads.
fn rotation(pack: &str, dir: &Path, count: u32) -> Result<Rotation, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: WINDOW,
        provider: 0,
        request: request(CallKind::Query, "titles:window", &window),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let edit = |driven: &mut Driven, text: &str| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String(text.to_owned())),
            ]),
        )
    };
    edit(&mut driven, "e")?;
    deployment.answer(&mut driven)?;
    let (opened, before) = (deployment.opened, deployment.windows.len());
    driven.published = Some(Vec::new());
    deployment.reclaiming = true;
    edit(&mut driven, "f")?;
    deployment.answer(&mut driven)?;
    deployment.flip(&mut driven)?;
    deployment.flipping = false;
    let runs = deployment.ran.len();
    edit(&mut driven, "g")?;
    deployment.answer(&mut driven)?;
    let opens = deployment.opened - opened;
    let bytes = deployment.opens[deployment.opens.len() - opens..].to_vec();
    let after = deployment.windows.len();
    let loads = driven
        .published
        .iter()
        .flatten()
        .filter(|publication| {
            publication.subscribers.contains(&WINDOW) && publication.answer.is_none()
        })
        .count();
    let replicas: BTreeSet<&str> = deployment
        .ran
        .iter()
        .map(|(replica, _)| replica.as_str())
        .collect();
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    Ok(Rotation {
        opens,
        bytes,
        held: (before, after),
        loads,
        replicas: replicas.len(),
        later: deployment.ran.len() - runs,
    })
}

/// docs/spec/sync/pages.yaml, Stateless: a reclaim's rotation under an open window reopens
/// nothing, keeps the pages held and renders no stand-in.
fn rotations(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        rotation(pack, &dir.join("rotation-n"), n)?,
        rotation(pack, &dir.join("rotation-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows, an open window, then an edit answered reclaimed and the store rotated: the window opened {} and {} times ([{}] and [{}] bytes), held {} then {} and {} then {} subscriptions, loaded {} and {} times; edits ran under {} and {} replicas, the later edit {} and {} times",
        10 * n,
        few.opens,
        many.opens,
        listed_bytes(&few.bytes),
        listed_bytes(&many.bytes),
        few.held.0,
        few.held.1,
        many.held.0,
        many.held.1,
        few.loads,
        many.loads,
        few.replicas,
        many.replicas,
        few.later,
        many.later
    );
    let mut pass = super::none(
        "Stateless",
        "opens of an open window a reclaim's rotation sent",
        "opens",
        u64::from(n),
        few.opens as u64,
        many.opens as u64,
    );
    pass &= super::none(
        "Deterministic",
        "loading stand-ins of an open window a reclaim's rotation rendered",
        "loads",
        u64::from(n),
        few.loads as u64,
        many.loads as u64,
    );
    Ok(pass
        && few.held.0 == few.held.1
        && many.held.0 == many.held.1
        && [few.replicas, many.replicas, few.later, many.later] == [2, 2, 1, 1])
}

/// docs/spec/sync/auth/partitions.yaml, Unpushed: a write lands once whatever a clear meets of its
/// push, its held record settles once the deployment's settle names it, and the partition then
/// stands on its next replica.
#[expect(clippy::too_many_lines, reason = "one venue's gates after another")]
fn flights(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    for (flying, clears, venue) in [
        (false, 1, "answered"),
        (true, 1, "its answer lost on the wire"),
        (true, 2, "its answer lost on the wire, cleared twice"),
    ] {
        let (few, many) = (
            flight(
                pack,
                &dir.join(format!("flight-{flying}-{clears}-n")),
                n,
                flying,
                clears,
            )?,
            flight(
                pack,
                &dir.join(format!("flight-{flying}-{clears}-10n")),
                10 * n,
                flying,
                clears,
            )?,
        );
        println!(
            "stand {n} and {} rows, a held edit of row 0 pushed before a clear, {venue}: ran {} and {}, showed {} and {} after the clear, {} and {} once flipped, kept as {} and {} rejected revisions, the window loading {} and {} times and opened {} and {} times ([{}] and [{}] bytes); a later edit under the next replica {} and {}",
            10 * n,
            few.runs,
            many.runs,
            few.shown,
            many.shown,
            few.flipped,
            many.flipped,
            few.archived,
            many.archived,
            few.loads,
            many.loads,
            few.opens,
            many.opens,
            listed_bytes(&few.bytes),
            listed_bytes(&many.bytes),
            few.rotated,
            many.rotated
        );
        pass &= super::one(
            "Unpushed",
            &format!("deployment runs of a held edit pushed before a clear, {venue}"),
            "runs",
            u64::from(n),
            few.runs as u64,
            many.runs as u64,
        );
        // An edit answered before the clear left with the field copies it took; one whose answer
        // the clear met is kept for its replica to settle, and a flip of it is archived.
        let archive = if flying { super::one } else { super::none };
        pass &= archive(
            "Archive",
            &format!("rejected revisions a flipped held edit pushed before a clear keeps, {venue}"),
            "revisions",
            u64::from(n),
            few.archived as u64,
            many.archived as u64,
        );
        pass &= super::one(
            "Stateless",
            &format!("opens of the open window after a clear, {venue}"),
            "opens",
            u64::from(n),
            few.opens as u64,
            many.opens as u64,
        );
        pass &= few.flipped == "t0" && many.flipped == "t0" && few.rotated && many.rotated;
    }
    pass &= rotations(pack, dir, n)?;
    let (few, many) = (
        foreign(pack, &dir.join("foreign-n"), n)?,
        foreign(pack, &dir.join("foreign-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows, a held edit of row 0 on the wire at a clear, then another user: moved {} and {}, the window answered [{}] and [{}], {} and {} revisions, after its own edit {} and {}; its edit under the cleared replica or writer {} and {}",
        10 * n,
        few.moved,
        many.moved,
        few.trail.join(", "),
        many.trail.join(", "),
        few.archived,
        many.archived,
        few.edited,
        many.edited,
        few.crossed,
        many.crossed
    );
    let wrong = |foreign: &Foreign| {
        let shown = foreign
            .trail
            .iter()
            .filter(|title| !matches!(title.as_str(), "loading" | "t0"))
            .count();
        u64::try_from(shown).unwrap_or(u64::MAX)
            + u64::try_from(foreign.archived).unwrap_or(u64::MAX)
            + u64::from(foreign.edited != "t0g")
            + u64::from(foreign.crossed)
            + u64::from(!foreign.moved)
    };
    pass &= super::none(
        "Clear",
        "another user's views showing what a clear kept of a held edit on the wire",
        "views",
        u64::from(n),
        wrong(&few),
        wrong(&many),
    );
    Ok(pass)
}

/// docs/spec/queries/watches.yaml, Copied
fn copies(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        copied(pack, &dir.join("copied-n"), n)?,
        copied(pack, &dir.join("copied-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows read by id and one absent, answered by the copy: {} and {} watch runs when a page rewrites a read row it does not show, {} and {} when the copy of the absent row is retitled (then showing {} and {}), {} and {} when this device edits the absent row; the window of the read rows took {} and {} runs for the first rewrite",
        10 * n,
        few.edit,
        many.edit,
        few.landed,
        many.landed,
        few.shown,
        many.shown,
        few.absent,
        many.absent,
        few.window,
        many.window
    );
    println!(
        "stand {n} and {} rows: {} and {} copied entries re-filed when one row of the window's copy joins, {} and {} when it leaves",
        10 * n,
        few.joined,
        many.joined,
        few.left,
        many.left
    );
    println!(
        "stand {n} and {} rows: {} and {} copied entries re-filed by one write of this device to a row of the window and the copy's answer after it",
        10 * n,
        few.own,
        many.own
    );
    let item = "Copied";
    let mut pass = few.joined > 0 && few.left > 0;
    for (name, few, many) in [
        (
            "copied entries re-filed when this device writes a row of a copy-answered window",
            few.own,
            many.own,
        ),
        (
            "copied entries re-filed when one row joins the copy of a watch",
            few.joined,
            many.joined,
        ),
        (
            "copied entries re-filed when one row leaves the copy of a watch",
            few.left,
            many.left,
        ),
    ] {
        pass &= super::flat(item, name, "entries", u64::from(n), few, many);
    }
    for (name, few, many) in [
        (
            "watch runs of a copy-answered watch reading rows by id when a page rewrites one it does not show",
            few.edit,
            many.edit,
        ),
        (
            "watch runs of a copy-answered watch when the copy of its absent row is retitled",
            few.landed,
            many.landed,
        ),
        (
            "watch runs of a copy-answered window when a page rewrites a row in it",
            few.window,
            many.window,
        ),
    ] {
        pass &= super::one(item, name, "runs", u64::from(n), few, many);
    }
    let edited = few.absent == 2 && many.absent == 2;
    println!(
        "{}",
        super::gate(
            item,
            "watch runs of a copy-answered watch when this device edits its absent row",
            "runs",
            (u64::from(n), 10 * u64::from(n)),
            (few.absent, many.absent),
            "= 2",
            edited,
        )
    );
    pass &= edited;
    let shown = "sx t0x";
    Ok(pass && few.shown == shown && many.shown == shown)
}

/// docs/spec/queries/watches.yaml, Copied
fn rekeys(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        minted(pack, &dir.join("minted-n"), n)?,
        minted(pack, &dir.join("minted-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows: the absent row inserted here and answered under its hosted id took {} and {} watch runs, its later edit {} and {}, the edit's push answered {} and {}, the copy after it {} and {}, showing {} and {}",
        10 * n,
        few.rekeyed,
        many.rekeyed,
        few.edited,
        many.edited,
        few.settled,
        many.settled,
        few.landed,
        many.landed,
        few.shown,
        many.shown
    );
    let item = "Copied";
    let mut pass = true;
    for (name, at, at_m) in [
        (
            "watch runs of a copy-answered watch when the row it splices is inserted here and answered under its hosted id",
            few.rekeyed,
            many.rekeyed,
        ),
        (
            "watch runs of a copy-answered watch when this device then edits that row",
            few.edited,
            many.edited,
        ),
        (
            "watch runs of a copy-answered watch when the deployment answers that edit's push",
            few.settled,
            many.settled,
        ),
        (
            "watch runs of a copy-answered watch when the copy lands that row as this device edited it",
            few.landed,
            many.landed,
        ),
    ] {
        pass &= super::one(item, name, "runs", u64::from(n), at, at_m);
    }
    Ok(pass && few.shown == "se" && many.shown == "se")
}

#[expect(clippy::too_many_lines, reason = "one gate after another")]
fn gates(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 40;
    for lists in [1, 3, 10] {
        let (runs, closed) = crowded(pack, &dir.join(format!("crowded-{lists}")), n, lists)?;
        println!(
            "stand {n} rows, {lists} lists sharing every end: going offline and one insert took {runs} watch runs, handed {closed} pinned ends"
        );
    }
    let small = paged(pack, &dir.join("n"), n)?;
    let large = paged(pack, &dir.join("10n"), 10 * n)?;
    println!(
        "stand {n} and {} rows: {} and {} pages ended past their stand, {} and {} with none",
        10 * n,
        small.behind,
        large.behind,
        small.unstood,
        large.unstood
    );
    let mut pass = small.behind > 0 && small.unstood > 0;
    pass &= super::none(
        "Stand",
        "pages the list ended before, online",
        "pages",
        u64::from(n),
        small.early,
        large.early,
    );
    for (at, venue) in ["online", "offline", "offline after inserts"]
        .iter()
        .enumerate()
    {
        pass &= listing("Stand", venue, n, small.venues[at], large.venues[at]);
    }
    pass &= venue(
        "Stand",
        "each page's last row withheld",
        n,
        &withheld(pack, &dir.join("withheld-n"), n)?,
        &withheld(pack, &dir.join("withheld-10n"), 10 * n)?,
    );
    pass &= upgrades(pack, dir, n)?;
    pass &= mixes(pack, dir, n)?;
    let (few, few_past) = unheld(pack, &dir.join("unheld-n"), n, 2)?;
    let (many, many_past) = unheld(pack, &dir.join("unheld-10n"), 10 * n, 2)?;
    let venue = "pages opened offline";
    pass &= listing("Complete", venue, n, few, many);
    pass &= super::none(
        "Complete",
        &format!("pages past the list's end, {venue}"),
        "pages",
        u64::from(n),
        few_past,
        many_past,
    );
    let (few, few_done) = reloaded(pack, &dir.join("reloaded-n"), n)?;
    let (many, many_done) = reloaded(pack, &dir.join("reloaded-10n"), 10 * n)?;
    let venue = "pages reloaded offline, a row deleted";
    pass &= listing("Complete", venue, n, few, many);
    pass &= super::none(
        "Complete",
        &format!("pages answered done, {venue}"),
        "pages",
        u64::from(n),
        few_done,
        many_done,
    );
    for (held, withheld) in [(0, false), (2, false), (0, true), (2, true)] {
        let few = refused(
            pack,
            &dir.join(format!("refused-{held}-{withheld}-n")),
            n,
            held,
            withheld,
        )?;
        let many = refused(
            pack,
            &dir.join(format!("refused-{held}-{withheld}-10n")),
            10 * n,
            held,
            withheld,
        )?;
        let ends = if withheld {
            ", each page's last row withheld"
        } else {
            ""
        };
        let venue =
            format!("{held} pages held{ends}, then offline ending on a refused insert, online");
        pass &= refusal(("Refused", "refused rows listed"), &venue, n, &few, &many);
    }
    pass &= positions(pack, dir, n)?;
    pass &= bumped(pack, dir, n)?;
    pass &= shared(pack, dir, n)?;
    pass &= copies(pack, dir, 50)?;
    pass &= rekeys(pack, dir, 50)?;
    pass &= rejects(pack, dir, 50)?;
    pass &= clears(pack, dir, 50)?;
    pass &= flights(pack, dir, 50)?;
    pass &= schedules(pack, dir, 5)?;
    pass &= kinds_scheduled(pack, dir, 5)?;
    pass &= listing(
        "Taken",
        "pages reloaded offline over a split's half",
        n,
        taken(pack, &dir.join("taken-n"), n)?,
        taken(pack, &dir.join("taken-10n"), 10 * n)?,
    );
    pass &= rereads(pack, dir, n)?;
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!(
            "usage: bench scale stand <pack> [dir] [copied|cleared|rejected|flight|scheduled]"
        );
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("stand-harness"),
        std::path::PathBuf::from,
    );
    let gated = match args.get(2).map(String::as_str) {
        Some("copied") => {
            let dir = dir.as_path();
            copies(pack, dir, 50).and_then(|copied| {
                Ok(copied
                    & rekeys(pack, dir, 50)?
                    & rejects(pack, dir, 50)?
                    & clears(pack, dir, 50)?)
            })
        }
        Some("cleared") => clears(pack, dir.as_path(), 50),
        Some("rejected") => rejects(pack, dir.as_path(), 50),
        Some("flight") => flights(pack, dir.as_path(), 50),
        Some("scheduled") => schedules(pack, dir.as_path(), 5)
            .and_then(|pass| Ok(pass & kinds_scheduled(pack, dir.as_path(), 5)?)),
        _ => gates(pack, &dir),
    };
    std::fs::remove_dir_all(&dir).ok();
    match gated {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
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
    let kept =
        read.is_some_and(|row| row.get("_id").and_then(Value::as_str) == Some(landed_id.as_str()));
    Ok((runs as u64, landed as u64, u64::from(kept)))
}

/// A core offline that landed `n` rows of the deployment's `watch` table under hosted ids, for a
/// replicated query to read them from the store alone.
pub(super) fn hosted(pack: &str, dir: &Path, n: u32) -> Result<(Driven, Vec<String>), String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, n)?;
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(
            CallKind::Query,
            "watch:window",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("lo", Value::Float64(0.0)),
                ("hi", Value::Float64(f64::from(n))),
            ]),
        ),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    Ok((driven, (0..n).map(Deployment::id).collect()))
}
