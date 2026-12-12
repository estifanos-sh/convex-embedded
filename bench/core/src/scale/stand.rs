//! `stand <pack> [dir]`: `watch:shown` paged online, then offline after inserts between each
//! page's stand and its sealed cursor, against a deployment whose pages spend their read on
//! filtered rows (docs/spec/sync/pages.yaml, Stand; docs/spec/queries/pagination.yaml, Short,
//! Reloaded, Complete, Taken, Refused): no row listed twice, missed or out of order, and no early
//! `done`; and the pages read back after the store reopens offline, each from the copy it retained
//! (docs/spec/queries/watches.yaml, Online).

use bench_driver::scale::driver::TRACE;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request};

mod flights;
mod lists;
mod pages;
mod titled;
mod venues;
use flights::{copies, flights, gates, kinds_scheduled, refusals, rekeys, schedules};
use lists::{
    Edit, Ends, Push, crowded, edited, emptied, lists, moved, paged, pair, seam, shifted, shown,
    siblings, through, upgraded, withheld,
};
use pages::{
    Paged, Refused, answered, answering, asked, checked, continued, identified, listed, opened,
    ordered, refused, reloaded, repaged, rereads, rows, sequenced, shown_args, started, taken,
    unheld, watched,
};
use titled::{REFS, Titled, WINDOW, clears, copied, minted, rejects};
use venues::{
    Listed, Withheld, bumped, listing, mixes, positions, refusal, shared, upgrades, venue,
};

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
                changes.push(format!(r#""watch|{id}""#));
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
            r#"{{"members":[[{}]],"changes":[[{}]],"files":[],"result":{{"page":[{}],"isDone":{},"continueCursor":"{}","pageStatus":{},"splitCursor":{}}},"resultRows":[{}],{}"resultHash":"{}:{}:{}:{}"}}"#,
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
            r#"{{"pages":[{{"members":[[{}]],"changes":[[{}]],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"w{}:{}"}}],"spans":[{{"at":0}}]}}"#,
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
                        let counter = record["c"].as_i64().unwrap_or(-1);
                        let Some(at) = self.inserts.pop_front() else {
                            if let Some(answer) = self.patched(record, counter) {
                                return answer;
                            }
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

    fn patched(&mut self, record: &serde_json::Value, counter: i64) -> Option<String> {
        let at = record["a"]["n"].as_f64().and_then(|n| {
            self.patches
                .iter()
                .position(|(at, _)| f64::from(*at).to_bits() == n.to_bits())
        })?;
        let (at, body) = self.patches.remove(at)?;
        let (id, n) = (Self::id(at), self.n(at));
        Some(format!(
            r#"{{"outcome":"none","readyThrough":{counter},"rows":[[{{"table":"watch","rowId":"{id}","fields":{{"_id":"{id}","_creationTime":{at},"run":"{RUN}","n":{n},"body":"{body}"}}}}]],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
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

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!(
            "usage: bench-core scale stand <pack> [dir] [copied|cleared|rejected|flight|refused|bumped|scheduled]"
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
        Some("refused") => refusals(pack, dir.as_path(), 40),
        Some("bumped") => bumped(pack, dir.as_path(), 40),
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
