//! The field rows of the driver entry: docs/spec/fields/log.yaml, `Followed`, `Feed`, `Seeded`.
//! The field is rich, which stays on the field log (docs/spec/fields/merge.yaml, Both).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use remote::{ChangedRow, Command, Effect, Input, Operations, RemoteDriver, RemoteScope};
use remote::{RemoteSubscription, TickEvent};
use sequence::fold::{Bases, Fold, Op, Row};
use sequence::{Kind, Writer};
use storage::{EmbeddedStore, Value};
use value::Object;

use super::driver::{Deployment, Served};
use super::fold::rich;

const ROW: &str = "r0";
const CAP: &str = "00112233445566778899aabbccddeeff";
const BODY: &str = "hello";
const OPENS: usize = 64;
const OTHER: &str = "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b";
const THIRD: &str = "0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c";

fn subscription(function: &str) -> Arc<RemoteSubscription> {
    Arc::new(RemoteSubscription {
        pull_fn: function.to_owned(),
        pull_args: Value::Object(Object::new()),
        result_cache_key: function.to_owned(),
        cursor: None,
        end: None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answers {
    Now,
    Withheld,
    Refused,
    Ungranted,
    Walked,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pushes {
    Empty,
    Unanswered,
    Merged,
}

#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of the fake deployment: what it seals, flips and returns"
)]
struct Setup {
    answers: Answers,
    sealing: bool,
    count: usize,
    optional: bool,
    pages: u64,
    pushes: Pushes,
    reach: Option<usize>,
    flips: bool,
    split: Option<u64>,
    plain: bool,
    hosted: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            answers: Answers::Now,
            sealing: false,
            count: 1,
            optional: false,
            pages: 0,
            pushes: Pushes::Empty,
            reach: None,
            flips: false,
            split: None,
            plain: false,
            hosted: false,
        }
    }
}

const fn pull() -> Command {
    Command::Pull {
        local_progress: false,
    }
}

type Ended = Option<Result<(), String>>;
type Compared = (Option<Value>, Result<Value, String>, usize, Ended);
/// Rows replayed, rows retried, store operations, waits walked and the counters the log names.
type Counted = (u64, u64, u64, u64, usize);

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of the fake deployment: what it seals, answers and withholds"
)]
struct Played {
    driver: RemoteDriver,
    socket: u32,
    version: (u32, u64),
    answers: Answers,
    sealing: bool,
    count: usize,
    withheld: Vec<u64>,
    sealed: Vec<String>,
    rows: Vec<ChangedRow>,
    ended: Ended,
    served: Served,
    feeds: BTreeMap<u64, (serde_json::Value, String)>,
    seeds: usize,
    reads: usize,
    /// Every rows read the driver added.
    watches: usize,
    /// Every `open` the driver added.
    opened: usize,
    /// Leaves every query set change unanswered.
    deaf: bool,
    granted: BTreeSet<String>,
    pushes: Pushes,
    seeding: bool,
    pushed: usize,
    log: Vec<String>,
    calls: Option<Calls>,
    bound: u64,
    settlements: usize,
    reach: Option<usize>,
    flips: Option<usize>,
    owned: BTreeSet<u64>,
    authored: u64,
    shown: u64,
    rereads: usize,
    known: usize,
    revisions: usize,
    refusals: usize,
    /// How far past the bound a page's run reads its tails.
    ahead: u64,
    /// How many rows of the log stand at or under the bound.
    under: Option<usize>,
    unbounded: std::cell::Cell<bool>,
    /// A rerun's tail reads every row from the cursor its watch names to the log's end.
    whole: bool,
    held: VecDeque<(u64, serde_json::Value)>,
    room: usize,
    opens: usize,
    quiet: bool,
    /// The rows a quiet deployment answered and holds back from its log.
    stashed: Vec<String>,
    /// The deployment's run no longer returns the rows.
    gone: bool,
    /// The query answers two pages, the rows on the one this names and none on the other.
    split: Option<u64>,
    identity: Option<u64>,
    /// Whether an identity read is answered signed out as it is asked: the one a driver opens
    /// with, and none a gate's own `Authenticate` reads.
    identifies: bool,
    /// The query returns its rows as an array, as a query that collects them does.
    plain: bool,
    /// The field rows the pushed records carried.
    fielded: usize,
    /// The bytes of every frame the driver sent.
    sent: usize,
    /// Each added `rows` read's `follows`.
    follows: Vec<serde_json::Value>,
    /// The row the next merged push's answer deletes.
    deleting: Option<String>,
    /// The hosted id the second row carries in place of `r1`.
    hosted: Option<String>,
    /// Whether a re-run is answered with the page as it reads now.
    reruns: bool,
}

#[derive(Default)]
struct Calls {
    reclaims: BTreeMap<i64, Option<&'static str>>,
    refused: BTreeSet<i64>,
    stamped: BTreeSet<i64>,
    spent: Vec<(Writer, u64)>,
    stamp: u64,
    writer: Option<Writer>,
    early: bool,
    answer: Option<String>,
    unstated: usize,
    moved: Option<u64>,
    replicas: Vec<(Writer, usize)>,
    late: Option<(&'static str, Option<&'static str>)>,
    others: Vec<u64>,
    same: bool,
    then: Then,
    later: VecDeque<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Then {
    #[default]
    Nothing,
    Typed,
    Refused,
    Third,
    Twin,
    Chained,
    Crowded,
    Shadowed,
}

impl Played {
    fn carried(&self, function: &str) -> std::ops::Range<usize> {
        if self.gone {
            return 0..0;
        }
        function
            .strip_prefix("notes:at")
            .and_then(|at| at.parse::<usize>().ok())
            .map_or(0..self.count, |at| at..at + 1)
    }

    /// What the log renders, which a row of a paged log carries as its value.
    fn body(&self) -> String {
        if self.log.is_empty() {
            BODY.to_owned()
        } else {
            "x".repeat(self.log.len())
        }
    }

    fn row(&self, at: usize) -> String {
        match &self.hosted {
            Some(hosted) if at == 1 => hosted.clone(),
            _ => format!("r{at}"),
        }
    }

    fn changes(&self, function: &str, carried: std::ops::Range<usize>) -> String {
        let body = self.body();
        carried
            .map(|at| {
                let id = self.row(at);
                if function == "notes:list" {
                    format!(
                        r#"{{"table":"notes","rowId":"{id}","fields":{{"_creationTime":{at}}}}}"#
                    )
                } else {
                    format!(
                        r#"{{"table":"notes","rowId":"{id}","fields":{{"_creationTime":{at},"body":{{"text":"{body}","marks":[]}}}},"caps":[{{"field":"body","cap":"{CAP}","upTo":{}}}]}}"#,
                        self.bound
                    )
                }
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The standing `open` answer of `function`: its one page, or both when `split`.
    fn opened(&self, function: &str, args: &serde_json::Value) -> String {
        if self.split.is_some() {
            format!(
                r#"{{"pages":[{},{}],"spans":[{{"at":0,"query":"{function}","args":{args}}},{{"at":1,"query":"{function}","args":{args}}}]}}"#,
                self.page_at(function, Some(0)),
                self.page_at(function, Some(1)),
            )
        } else {
            format!(
                r#"{{"pages":[{}],"spans":[{{"at":0,"query":"{function}","args":{args}}}]}}"#,
                self.page(function),
            )
        }
    }

    fn page(&self, function: &str) -> String {
        self.page_at(function, None)
    }

    /// The page at `at` of the query, which carries its rows only where `split` names it.
    fn page_at(&self, function: &str, at: Option<u64>) -> String {
        let (carried, hash) = match (self.split, at) {
            (Some(holder), Some(at)) => (
                if at == holder {
                    self.carried(function)
                } else {
                    0..0
                },
                format!("{function}@{at}:{holder}"),
            ),
            _ => (self.carried(function), function.to_owned()),
        };
        let members = carried
            .clone()
            .map(|at| format!(r#"{{"table":"notes","rowId":"{}"}}"#, self.row(at)))
            .collect::<Vec<_>>()
            .join(",");
        let path = if self.plain { "" } else { "/page" };
        let rows = carried
            .clone()
            .map(|at| {
                format!(
                    r#"{{"path":"{path}/{at}","table":"notes","rowId":"{}"}}"#,
                    self.row(at)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let result = vec!["null"; carried.len()].join(",");
        let result = if self.plain {
            format!("[{result}]")
        } else {
            format!(r#"{{"page":[{result}],"isDone":true,"continueCursor":"c"}}"#)
        };
        format!(
            r#"{{"members":[{members}],"changes":[{}],"files":[],"result":{result},"resultRows":[{rows}],"resultHash":"{hash}"}}"#,
            self.changes(function, carried)
        )
    }

    fn feed(&mut self, text: &str) {
        self.driver.input(
            value::Time::ZERO,
            Input::Frame {
                socket: self.socket,
                text,
            },
        );
    }

    fn call(&mut self, call: u64, command: Command) {
        self.identifies &= !matches!(command, Command::Authenticate { .. });
        self.driver
            .input(value::Time::ZERO, Input::Call { call, command });
    }

    fn drain(&mut self) -> Result<(), String> {
        for _ in 0..100_000 {
            let mut frames = Vec::new();
            for effect in self.driver.effects() {
                match effect {
                    Effect::Send { frame, .. } => {
                        self.sent += frame.len();
                        frames.push(frame);
                    }
                    Effect::Ended(ended) => {
                        self.ended = Some(ended.map_err(|exit| exit.message));
                    }
                    Effect::Tick(tick) => {
                        if let Some(pending) = &tick.pending {
                            self.settlements = pending.settlements;
                        }
                        self.revisions += tick
                            .events
                            .iter()
                            .filter(|event| matches!(event, TickEvent::Revision(_)))
                            .count();
                        self.rows
                            .extend(tick.events.into_iter().filter_map(|event| match event {
                                TickEvent::Row(row) => Some(row),
                                _ => None,
                            }));
                    }
                    _ => {}
                }
            }
            if frames.is_empty() {
                return Ok(());
            }
            for frame in frames {
                self.answer(&frame)?;
            }
        }
        Err("the driver sent frames without end".to_owned())
    }

    fn transition(&mut self, updates: &[String]) {
        let (set, ts) = self.version;
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(ts),
            super::driver::timestamp(ts + 1),
            updates.join(",")
        );
        self.version = (set, ts + 1);
        self.feed(&text);
    }

    fn tail(&self, query: u64, moved: bool) -> String {
        let Some((request, page)) = self.feeds.get(&query) else {
            return String::new();
        };
        let unreturned = self
            .split
            .is_some_and(|holder| request["at"].as_u64() != Some(holder));
        let tails = request["follows"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|follow| {
                !self.gone
                    && !unreturned
                    && (moved
                        || follow["behind"] == true
                        || follow.get("own").is_some()
                        || follow.get("upTo").is_some())
            })
            .map(|follow| self.tailed(follow))
            .collect::<Vec<_>>()
            .join(",");
        let page = if page.contains(r#""holds":true"#) {
            format!(
                r#"{{"fingerprints":{},"changes":[],"files":[]}}"#,
                request["known"]
            )
        } else {
            page.clone()
        };
        let page = page.trim_suffix('}');
        format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{page},"tails":[{tails}]}},"logLines":[]}}"#
        )
    }

    fn tailed(&self, follow: &serde_json::Value) -> String {
        if self.answers == Answers::Walked {
            return format!(
                r#"{{"field":{},"rows":[],"prefix":0,"cursor":{},"more":true,"named":[],"upTo":{}}}"#,
                follow["field"],
                follow["cursor"],
                self.up_to(follow)
            );
        }
        let at = Self::integer(&follow["cursor"]["ts"]);
        if self.unbounded.take() {
            let rows = self
                .spelled()
                .into_iter()
                .skip(at)
                .map(|row| format!(r#"{{"row":{{"$bytes":"{row}"}}}}"#))
                .collect::<Vec<_>>();
            let prefix = rows.len();
            let rows = rows.join(",");
            return format!(
                r#"{{"field":{},"rows":[{rows}],"prefix":{prefix},"cursor":{{"ts":{},"seq":0}},"more":false,"named":[],"upTo":{}}}"#,
                follow["field"],
                self.log.len(),
                self.bound + self.ahead
            );
        }
        let up_to = self.up_to(follow);
        if self.whole {
            let rows = self
                .spelled()
                .into_iter()
                .skip(at)
                .map(|row| format!(r#"{{"row":{{"$bytes":"{row}"}}}}"#))
                .collect::<Vec<_>>();
            let cursor = if rows.is_empty() {
                "null".to_owned()
            } else {
                format!(r#"{{"ts":{},"seq":0}}"#, self.log.len())
            };
            return format!(
                r#"{{"field":{},"rows":[{}],"prefix":{},"cursor":{cursor},"more":false,"named":[],"upTo":{up_to}}}"#,
                follow["field"],
                rows.join(","),
                rows.len()
            );
        }
        let bounded = self
            .under
            .filter(|_| up_to < self.bound + self.ahead)
            .unwrap_or(self.log.len());
        let reached = self
            .reach
            .map_or(self.log.len(), |reach| reach.min(self.log.len()))
            .min(bounded);
        let spelled = self.spelled();
        let (rows, cursor, more) = spelled.get(at).filter(|_| at < reached).map_or_else(
            || (String::new(), "null".to_owned(), false),
            |row| {
                let refused = if self.flips.is_some_and(|from| at >= from) {
                    r#","refused":true"#
                } else {
                    ""
                };
                (
                    format!(r#"{{"row":{{"$bytes":"{row}"}}{refused}}}"#),
                    format!(r#"{{"ts":{},"seq":0}}"#, at + 1),
                    at + 1 < reached,
                )
            },
        );
        let shown = if follow.get("own").is_some() {
            format!(r#","shown":{}"#, self.shown)
        } else {
            String::new()
        };
        format!(
            r#"{{"field":{},"rows":[{rows}],"prefix":{},"cursor":{cursor},"more":{more},"named":[],"upTo":{up_to}{shown}}}"#,
            follow["field"],
            usize::from(!rows.is_empty()),
        )
    }

    /// The log's rows as the deployment feeds them (docs/spec/fields/log.yaml, Spelled): each
    /// closed over its writer's last logged row and spelled against it.
    fn spelled(&self) -> Vec<String> {
        let mut bases = Bases::default();
        self.log
            .iter()
            .map(|row| {
                Row::decode(&super::driver::unbase64(row)).map_or_else(
                    |_| row.clone(),
                    |row| super::driver::base64(&bases.log(&row)),
                )
            })
            .collect()
    }

    fn up_to(&self, follow: &serde_json::Value) -> u64 {
        let snapshot = self.bound + self.ahead;
        follow.get("upTo").map_or(snapshot, |bound| {
            u64::try_from(Self::integer(bound)).map_or(snapshot, |bound| bound.min(snapshot))
        })
    }

    fn integer(number: &serde_json::Value) -> usize {
        if let Some(number) = number.as_u64() {
            return usize::try_from(number).unwrap_or(0);
        }
        let bytes = super::driver::unbase64(number["$integer"].as_str().unwrap_or(""));
        <[u8; 8]>::try_from(bytes.as_slice())
            .map_or_default(|bytes| usize::try_from(i64::from_le_bytes(bytes)).unwrap_or(0))
    }

    fn rotated(query: u64) -> String {
        format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"contractId":"{}","identityKey":"","identity":null,"epoch":{{"id":"rotated","first":false}},"deployment":{{"name":"d","region":null,"class":"s"}}}},"logLines":[]}}"#,
            storage::CURRENT_WIRE_CONTRACT_ID
        )
    }

    /// Counts an `open`, and notes the identity read `request` subscribed as `query`, if it is
    /// one, answering a gate's own a rotated epoch under `Answers::Refused`, or answers a re-run.
    fn asked(&mut self, query: u64, request: &serde_json::Value) -> Option<String> {
        self.opened += usize::from(request["kind"] == "open");
        if request["kind"] != "identity" {
            return self.rerun(query, request);
        }
        self.identity = Some(query);
        if self.identifies {
            return Some(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                super::driver::signed_out()
            ));
        }
        (self.answers == Answers::Refused).then(|| Self::rotated(query))
    }

    /// A re-run's answer, when re-runs are answered: the page its span reads now.
    fn rerun(&self, query: u64, request: &serde_json::Value) -> Option<String> {
        if request["kind"] != "rerun" || !self.reruns {
            return None;
        }
        let mut span = request.clone();
        if let Some(span) = span.as_object_mut() {
            for name in ["kind", "replicaId", "runtime", "known"] {
                span.remove(name);
            }
        }
        let page = self.page(request["query"].as_str().unwrap_or(""));
        Some(format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"pages":[{page}],"spans":[{span}]}},"logLines":[]}}"#
        ))
    }

    fn mutated(&mut self, frame: &serde_json::Value) -> Result<(), String> {
        let request = &frame["args"][0]["request"];
        let id = frame["requestId"].as_u64().unwrap_or(0);
        if request["kind"] == "open" {
            self.seeds += request["fields"].as_array().map_or_default(Vec::len);
            if self.sealing {
                self.sealed.push(frame.to_string());
                return Ok(());
            }
            if self.seeds > self.opens {
                return Ok(());
            }
            if self.answers == Answers::Refused {
                self.refusals += 1;
                self.feed(&format!(
                    r#"{{"type":"MutationResponse","requestId":{id},"success":false,"result":"refused","errorData":{{"code":"EMBEDDED_INVALID_ARGUMENT","refusal":"capabilityForeign","message":"refused"}}}}"#
                ));
                return Ok(());
            }
        }
        if request["kind"] == "batch" && self.pushes == Pushes::Unanswered {
            self.pushed += 1;
            self.held.push_back((id, request.clone()));
            return Ok(());
        }
        if request["kind"] == "batch" {
            self.pushed += 1;
        }
        let deleting = self.deleting.is_some();
        let result = match request["kind"].as_str() {
            Some("open") => self.seeded(request)?,
            Some("batch") if self.calls.is_some() => self.batch(request)?,
            Some("batch") if self.pushes == Pushes::Merged => self.merge(request)?,
            Some("batch") => r#"{"answers":[],"room":8192}"#.to_owned(),
            _ => "{}".to_owned(),
        };
        let ts = if deleting {
            format!(
                r#","ts":"{}""#,
                super::driver::timestamp(self.version.1 + 1)
            )
        } else {
            String::new()
        };
        let answer = format!(
            r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{result}{ts}}}"#
        );
        let reclaims = result.contains("reclaimed") || result.contains("acked");
        let replica = Writer::replica(request["replicaId"].as_str().unwrap_or(""));
        match self.calls.as_mut() {
            Some(calls) if calls.early && reclaims => {
                calls.answer = Some(answer);
            }
            Some(calls)
                if calls.then == Then::Shadowed
                    && request["kind"] == "batch"
                    && calls.writer.is_some_and(|first| first != replica) =>
            {
                calls.later.push_back(answer);
            }
            _ => self.feed(&answer),
        }
        Ok(())
    }

    fn answer(&mut self, frame: &str) -> Result<(), String> {
        let frame: serde_json::Value = serde_json::from_str(frame).map_err(|e| e.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") if self.deaf => {}
            Some("ModifyQuerySet") => {
                let new = u32::try_from(frame["newVersion"].as_u64().unwrap_or(0)).unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    let request = &add["args"][0]["request"];
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    if add["type"] == "Remove" {
                        self.feeds.remove(&query);
                        self.owned.remove(&query);
                        self.withheld.retain(|held| *held != query);
                    }
                    if add["type"] != "Add" {
                        continue;
                    }
                    if let Some(update) = self.asked(query, request) {
                        updates.push(update);
                    }
                    if request["kind"] == "rows" && request.get("since").is_some() {
                        self.rereads += 1;
                        self.bound += 1;
                        self.reach = None;
                        self.known = super::driver::unbase64(
                            request["known"]["$bytes"].as_str().unwrap_or(""),
                        )
                        .len();
                        let page = serde_json::from_str(&self.page("notes:get"))
                            .map_err(|error: serde_json::Error| error.to_string())?;
                        self.served.repage(request, page);
                    }
                    if request["kind"] == "rows" {
                        self.watches += 1;
                        self.follows.push(request["follows"].clone());
                    }
                    if request["kind"] == "rows"
                        && (self.answers == Answers::Refused || self.gone || self.split.is_some())
                    {
                        let function = request["query"].as_str().unwrap_or("");
                        let page =
                            serde_json::from_str(&self.page_at(function, request["at"].as_u64()))
                                .map_err(|error: serde_json::Error| error.to_string())?;
                        self.served.repage(request, page);
                    }
                    if let Some(answer) = self.served.answer(query, request) {
                        let answer = answer?;
                        let follows = &request["follows"];
                        if follows
                            .as_array()
                            .is_some_and(|follows| !follows.is_empty())
                        {
                            self.reads += 1;
                            if follows[0].get("own").is_some() {
                                self.owned.insert(query);
                            }
                            self.feeds.insert(query, (request.clone(), answer.clone()));
                            if matches!(
                                self.answers,
                                Answers::Now
                                    | Answers::Ungranted
                                    | Answers::Refused
                                    | Answers::Walked
                            ) {
                                updates.push(self.tail(query, false));
                                continue;
                            }
                            if self.answers == Answers::Withheld {
                                self.withheld.push(query);
                            }
                        }
                        updates.push(format!(
                            r#"{{"type":"QueryUpdated","queryId":{query},"value":{answer},"logLines":[]}}"#
                        ));
                    }
                    if request["kind"] != "open" {
                        continue;
                    }
                    let function = request["functionName"].as_str().unwrap_or("");
                    let value = self.opened(function, &request["args"]);
                    self.served.stand(query, &value);
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                    ));
                }
                let (set, ts) = self.version;
                let text = format!(
                    r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{new},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
                    super::driver::timestamp(ts),
                    super::driver::timestamp(ts + 1),
                    updates.join(",")
                );
                self.version = (new, ts + 1);
                self.feed(&text);
            }
            Some("Mutation") => self.mutated(&frame)?,
            _ => {}
        }
        Ok(())
    }

    /// Another device's edit past the bound, which the next tail answers as a watch named
    /// before the device's writes would: read to the snapshot, whatever bound it names.
    fn edited(&mut self, text: &str) -> Result<(), String> {
        self.under = Some(self.log.len());
        self.other(text)?;
        self.ahead = 1;
        self.unbounded.set(true);
        Ok(())
    }

    fn batch(&mut self, request: &serde_json::Value) -> Result<String, String> {
        let mut calls = self.calls.take().unwrap_or_default();
        let records = request["records"].as_array().cloned().unwrap_or_default();
        let writer = Writer::replica(request["replicaId"].as_str().unwrap_or(""));
        calls.writer.get_or_insert(writer);
        calls.replicas.push((writer, records.len()));
        let last = calls
            .reclaims
            .keys()
            .chain(calls.stamped.iter())
            .max()
            .copied();
        let mut answers = Vec::with_capacity(records.len());
        let mut through = None;
        for record in &records {
            let counter = record["counter"].as_i64().unwrap_or(-1);
            let dot = u64::try_from(counter + 1).unwrap_or(0);
            let late = calls
                .late
                .filter(|(id, _)| record["randomSeed"].as_str() == Some(*id))
                .map(|(_, copy)| copy);
            if let Some(copy) = late {
                calls.late = None;
                let outcome = if let Some(text) = copy.filter(|text| !text.is_empty()) {
                    let clock = Self::minting(record, calls.same, dot);
                    self.copied(writer, dot, (text, clock), &calls.spent)?;
                    "reclaimed"
                } else {
                    self.logs(record, 150 + dot)?;
                    "acked"
                };
                through = Some(counter);
                answers.push(format!(
                    r#"{{"outcome":"{outcome}","readyThrough":{counter},"rows":[]}}"#
                ));
            } else if calls.refused.remove(&counter) {
                calls.spent.push((writer, dot));
                answers.push(format!(
                    r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"refused"}}}}"#
                ));
            } else if let Some(copy) = calls.reclaims.remove(&counter) {
                let outcome = match copy {
                    Some("") => {
                        self.logs(record, 150 + dot)?;
                        "acked"
                    }
                    Some(text) => {
                        let clock = Self::minting(record, calls.same, dot);
                        self.copied(writer, dot, (text, clock), &calls.spent)?;
                        "reclaimed"
                    }
                    None => {
                        calls.spent.push((writer, dot));
                        "reclaimed"
                    }
                };
                through = last;
                let at = last.unwrap_or(counter);
                answers.push(format!(
                    r#"{{"outcome":"{outcome}","readyThrough":{at},"rows":[]}}"#
                ));
            } else if let Some(through) = through.filter(|_| !calls.stamped.contains(&counter)) {
                answers.push(format!(
                    r#"{{"outcome":"out-of-order","readyThrough":{through},"rows":[]}}"#
                ));
            } else if calls.writer.is_some_and(|first| first != writer)
                && match calls.then {
                    Then::Refused => counter == 1,
                    Then::Shadowed => counter == 1 || counter == 2,
                    _ => false,
                }
            {
                calls.spent.push((writer, dot));
                answers.push(format!(
                    r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"refused"}}}}"#
                ));
            } else {
                calls.stamp += 1;
                calls
                    .others
                    .push(Self::names(record, &Writer::replica(OTHER)));
                let carried = self.carry(&calls, writer, counter)?;
                calls.unstated += self.logs(record, 100 + calls.stamp)?;
                self.chain(&calls, writer)?;
                let fields = self.carrying(&carried);
                if calls.writer.is_some_and(|first| first != writer) {
                    let first = calls.writer.unwrap_or(writer);
                    let named = Self::names(record, &first);
                    calls.moved = Some(calls.moved.map_or(named, |held| held.min(named)));
                }
                answers.push(format!(
                    r#"{{"outcome":"merge","readyThrough":{counter},"stamp":{},"rows":[]{fields}}}"#,
                    100 + calls.stamp
                ));
            }
        }
        self.calls = Some(calls);
        Ok(format!(
            r#"{{"answers":[{}],"room":8192}}"#,
            answers.join(",")
        ))
    }

    /// Logs a pushed record's rows at `stamp`, counting the frontier entries that name no row.
    fn logs(&mut self, record: &serde_json::Value, stamp: u64) -> Result<usize, String> {
        let mut unstated = 0;
        for field in record["fields"].as_array().into_iter().flatten() {
            let bytes = field["row"]["$bytes"].as_str().unwrap_or("");
            let mut row = Row::decode(&super::driver::unbase64(bytes))
                .map_err(|_| "a pushed row does not decode")?;
            let named = row.frontier.entries().iter();
            unstated += named
                .filter(|(by, at)| *by != row.writer && !self.logged(by, *at))
                .count();
            row.stamp = stamp;
            self.log.push(super::driver::base64(&row.encode()));
        }
        Ok(unstated)
    }

    fn carry(
        &mut self,
        calls: &Calls,
        writer: Writer,
        counter: i64,
    ) -> Result<Vec<String>, String> {
        match (
            calls.then,
            calls.writer.filter(|first| *first != writer),
            counter,
        ) {
            (Then::Third, Some(_), 0) => self.third(),
            (Then::Twin, Some(first), 1) => self.twin(first, &calls.spent),
            _ => Ok(Vec::new()),
        }
    }

    fn chain(&mut self, calls: &Calls, writer: Writer) -> Result<(), String> {
        let Some(first) = calls.writer.filter(|first| *first != writer) else {
            return Ok(());
        };
        match calls.then {
            Then::Chained => self.copy(first, &calls.spent),
            Then::Crowded => {
                self.copy(first, &calls.spent)?;
                self.crowd(calls.stamp, &calls.spent)
            }
            _ => Ok(()),
        }
    }

    /// A writer of its own, one row over the whole log.
    fn crowd(&mut self, at: u64, spent: &[(Writer, u64)]) -> Result<(), String> {
        let shown = match self.folded(spent)?.value(None) {
            Ok(value) => text(&value),
            _ => String::new(),
        };
        let writer = Writer::replica(&format!("{THIRD}{at}"));
        self.copied(writer, 1, (&format!("{shown}Y"), 5000 + at * 8), spent)
    }

    fn carrying(&self, carried: &[String]) -> String {
        if carried.is_empty() {
            return String::new();
        }
        let own = self.log.last().cloned().unwrap_or_default();
        let carried = carried
            .iter()
            .map(|row| format!(r#"{{"$bytes":"{row}"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            r#","fields":[{{"field":"{}","row":{{"$bytes":"{own}"}},"carried":[{carried}]}}]"#,
            storage::reference("notes", ROW, "body")
        )
    }

    /// docs/spec/fields/merge.yaml, Carried
    fn third(&mut self) -> Result<Vec<String>, String> {
        let writer = Writer::replica(THIRD);
        let mut fold = Fold::new(Kind::Rich, Fold::TOP);
        let mut carried = Vec::new();
        for counter in 1..=3 {
            let frontier = fold.frontier();
            let ops = fold
                .write(
                    None,
                    (&writer, counter),
                    (&writer, 3000 + counter * 8),
                    &rich(&"Q".repeat(usize::try_from(counter).unwrap_or(0))),
                )
                .map_err(|error| error.to_string())?;
            let row = Row {
                writer,
                counter,
                stamp: 300 + counter,
                frontier,
                ops,
            };
            fold.apply(&row).map_err(|error| error.to_string())?;
            let row = super::driver::base64(&row.encode());
            self.log.push(row.clone());
            carried.push(row);
        }
        Ok(carried)
    }

    /// docs/spec/sync/reclaim.yaml, Copies
    fn twin(&mut self, first: Writer, spent: &[(Writer, u64)]) -> Result<Vec<String>, String> {
        self.copy(first, spent)?;
        Ok(self
            .log
            .iter()
            .filter(|row| {
                Row::decode(&super::driver::unbase64(row))
                    .is_ok_and(|row| row.writer == first && row.counter > 1)
            })
            .cloned()
            .collect())
    }

    /// docs/spec/sync/reclaim.yaml, Copies: the live copy's next row over the whole log.
    fn copy(&mut self, first: Writer, spent: &[(Writer, u64)]) -> Result<(), String> {
        let last = self
            .log
            .iter()
            .filter_map(|row| Row::decode(&super::driver::unbase64(row)).ok())
            .filter(|row| row.writer == first)
            .map(|row| row.counter)
            .max()
            .unwrap_or(0);
        let shown = match self.folded(spent)?.value(None) {
            Ok(value) => text(&value),
            _ => String::new(),
        };
        let counter = last + 1;
        self.copied(
            first,
            counter,
            (&format!("{shown}L"), 700 + counter * 8),
            spent,
        )
    }

    /// docs/spec/fields/merge.yaml, Frontier: a second writer's row over the whole log.
    fn other(&mut self, text: &str) -> Result<(), String> {
        self.other_at(text, 1)
    }

    fn other_at(&mut self, text: &str, counter: u64) -> Result<(), String> {
        let spent = self
            .calls
            .as_ref()
            .map_or_else(Vec::new, |calls| calls.spent.clone());
        let mut fold = self.folded(&spent)?;
        let writer = Writer::replica(OTHER);
        let frontier = fold.frontier();
        let ops = fold
            .write(
                None,
                (&writer, counter),
                (&writer, 1000 * counter),
                &rich(text),
            )
            .map_err(|error| error.to_string())?;
        let row = Row {
            writer,
            counter,
            stamp: 900 + counter,
            frontier,
            ops,
        };
        self.log.push(super::driver::base64(&row.encode()));
        Ok(())
    }

    /// The least counter of `writer` a pushed record's rows name.
    fn names(record: &serde_json::Value, writer: &Writer) -> u64 {
        record["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|field| {
                let bytes = field["row"]["$bytes"].as_str().unwrap_or("");
                Row::decode(&super::driver::unbase64(bytes)).ok()
            })
            .map(|row| row.frontier.get(writer))
            .min()
            .unwrap_or(u64::MAX)
    }

    fn logged(&self, writer: &Writer, counter: u64) -> bool {
        self.log.iter().any(|row| {
            Row::decode(&super::driver::unbase64(row))
                .is_ok_and(|row| row.writer == *writer && row.counter == counter)
        })
    }

    fn minting(record: &serde_json::Value, same: bool, counter: u64) -> u64 {
        let own = record["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|field| {
                let bytes = field["row"]["$bytes"].as_str().unwrap_or("");
                Row::decode(&super::driver::unbase64(bytes)).ok()
            })
            .find_map(|row| {
                row.ops
                    .iter()
                    .find_map(Op::run)
                    .map(|(first, _)| first.clock)
            });
        own.filter(|_| same).unwrap_or(500 + counter * 8)
    }

    fn copied(
        &mut self,
        writer: Writer,
        counter: u64,
        (text, clock): (&str, u64),
        spent: &[(Writer, u64)],
    ) -> Result<(), String> {
        let mut fold = self.folded(spent)?;
        let frontier = fold.frontier();
        let ops = fold
            .write(None, (&writer, counter), (&writer, clock), &rich(text))
            .map_err(|error| error.to_string())?;
        let row = Row {
            writer,
            counter,
            stamp: 150 + counter,
            frontier,
            ops,
        };
        self.log.push(super::driver::base64(&row.encode()));
        Ok(())
    }

    fn folded(&self, spent: &[(Writer, u64)]) -> Result<Fold, String> {
        let mut fold = Fold::new(Kind::Rich, Fold::TOP);
        for row in &self.log {
            let row = Row::decode(&super::driver::unbase64(row))
                .map_err(|_| "a logged row does not decode")?;
            for (writer, counter) in spent {
                if row.frontier.get(writer) >= *counter {
                    fold.spend(writer, *counter)
                        .map_err(|error| error.to_string())?;
                }
            }
            fold.apply(&row).map_err(|error| error.to_string())?;
        }
        Ok(fold)
    }

    /// The frontier entries of every row the deployment logged.
    fn entries(&self) -> usize {
        self.log
            .iter()
            .filter_map(|row| Row::decode(&super::driver::unbase64(row)).ok())
            .map(|row| row.frontier.entries().len())
            .sum()
    }

    fn rendered(&self) -> Result<Value, String> {
        let spent = self.calls.as_ref().map_or(&[][..], |calls| &calls.spent);
        self.folded(spent)?
            .value(None)
            .map_err(|error| error.to_string())
    }

    fn tails(&mut self) -> Result<(), String> {
        for _ in 0..16 {
            let updates: Vec<String> = self
                .feeds
                .keys()
                .map(|query| self.tail(*query, true))
                .collect();
            if !updates.is_empty() {
                self.transition(&updates);
                self.drain()?;
            }
        }
        Ok(())
    }

    /// Delivers the first push answer the deployment held back.
    fn later(&mut self) -> Result<(), String> {
        if let Some(answer) = self
            .calls
            .as_mut()
            .and_then(|calls| calls.later.pop_front())
        {
            self.feed(&answer);
        }
        self.drain()
    }

    fn answered(&mut self) -> Result<(), String> {
        if let Some(answer) = self.calls.as_mut().and_then(|calls| calls.answer.take()) {
            self.feed(&answer);
        }
        self.drain()
    }

    fn merge(&mut self, request: &serde_json::Value) -> Result<String, String> {
        let mut answers = Vec::new();
        for record in request["records"].as_array().into_iter().flatten() {
            for field in record["fields"].as_array().into_iter().flatten() {
                self.fielded += 1;
                let bytes = super::driver::unbase64(field["row"]["$bytes"].as_str().unwrap_or(""));
                let mut row = Row::decode(&bytes).map_err(|error| error.to_string())?;
                row.stamp = 2;
                self.authored = row.counter;
                let row = super::driver::base64(&row.encode());
                if self.quiet {
                    self.stashed.push(row);
                } else {
                    self.log.push(row);
                }
            }
            let rows = self.deleting.take().map_or_else(String::new, |id| {
                format!(r#"{{"op":"del","table":"notes","rowId":"{id}","plainHash":"h"}}"#)
            });
            answers.push(format!(
                r#"{{"outcome":"merge","readyThrough":0,"stamp":2,"rows":[{rows}],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
            ));
        }
        Ok(format!(
            r#"{{"answers":[{}],"room":{}}}"#,
            answers.join(","),
            self.room
        ))
    }

    fn answer_held(&mut self, store: &EmbeddedStore) -> Result<u64, String> {
        let (id, request) = self.held.pop_front().ok_or("no push waits")?;
        let result = self.merge(&request)?;
        let answer = format!(
            r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{result}}}"#
        );
        let operations = || store.maintenance().counters().operations;
        let before = operations();
        self.feed(&answer);
        let spent = operations() - before;
        self.drain()?;
        Ok(spent)
    }

    /// docs/spec/fields/log.yaml, Seeded: a started field's `open` keeps naming its bound.
    fn seeded(&mut self, request: &serde_json::Value) -> Result<String, String> {
        if std::mem::take(&mut self.seeding) {
            self.log.push(seed()?);
        }
        if self.answers == Answers::Ungranted {
            return Ok(r#"{"fields":[]}"#.to_owned());
        }
        let granted = request["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|field| {
                let name = storage::reference(
                    field["table"].as_str().unwrap_or(""),
                    field["rowId"].as_str().unwrap_or(""),
                    field["field"].as_str().unwrap_or(""),
                );
                let up_to = Self::integer(&field["upTo"]);
                (self.granted.insert(name.clone()) || self.pushes == Pushes::Unanswered)
                    .then(|| format!(r#"{{"field":"{name}","cap":"{CAP}","upTo":{up_to}}}"#))
            })
            .collect::<Vec<_>>()
            .join(",");
        Ok(format!(r#"{{"fields":[{granted}]}}"#))
    }

    fn release(&mut self) -> Result<(), String> {
        self.answers = Answers::Now;
        self.sealing = false;
        let updates = std::mem::take(&mut self.withheld)
            .into_iter()
            .map(|query| self.tail(query, false))
            .collect::<Vec<_>>();
        if !updates.is_empty() {
            self.transition(&updates);
        }
        for frame in std::mem::take(&mut self.sealed) {
            self.answer(&frame)?;
        }
        self.drain()
    }

    fn followed(&self) -> usize {
        self.feeds.len()
    }

    /// Each watched page answered again, handing its capabilities under the bound it holds now.
    fn handed(&mut self) -> Result<(), String> {
        let queries = self.feeds.keys().copied().collect::<Vec<_>>();
        for query in &queries {
            let request = self.feeds[query].0.clone();
            let page = serde_json::from_str(&self.page(request["query"].as_str().unwrap_or("")))
                .map_err(|error: serde_json::Error| error.to_string())?;
            self.served.repage(&request, page);
            if let Some(answer) = self.served.answer(*query, &request) {
                let answer = answer?;
                if let Some((_, held)) = self.feeds.get_mut(query) {
                    *held = answer;
                }
            }
        }
        let updates = queries
            .iter()
            .map(|query| self.tail(*query, true))
            .collect::<Vec<_>>();
        self.transition(&updates);
        Ok(())
    }

    fn passed(&mut self) -> Result<(), String> {
        self.shown = self.authored;
        let updates = self
            .owned
            .clone()
            .into_iter()
            .map(|query| self.tail(query, false))
            .collect::<Vec<_>>();
        self.transition(&updates);
        self.drain()
    }

    fn bounded(&mut self) -> Result<(), String> {
        self.bound += 1;
        self.reach = None;
        self.shown = self.authored;
        let page = serde_json::from_str::<serde_json::Value>(&self.page("notes:get"))
            .map_err(|error| error.to_string())?;
        let mut updates = Vec::new();
        for (query, moved) in self.served.moved()? {
            let mut moved = serde_json::from_str::<serde_json::Value>(&moved)
                .map_err(|error| error.to_string())?;
            moved["pages"] = serde_json::Value::Array(vec![page.clone()]);
            for span in moved["spans"].as_array_mut().into_iter().flatten() {
                if let Some(span) = span.as_object_mut() {
                    span.remove("moved");
                }
            }
            self.served.keep(&moved.to_string());
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{moved},"logLines":[]}}"#
            ));
        }
        updates.extend(
            self.owned
                .clone()
                .into_iter()
                .map(|query| self.tail(query, true)),
        );
        self.transition(&updates);
        self.drain()
    }

    fn moves(&mut self) -> (usize, usize) {
        let rows = std::mem::take(&mut self.rows);
        let whole = rows.iter().filter(|row| row.fields.is_empty()).count();
        (whole, rows.len() - whole)
    }

    fn named(&mut self) -> bool {
        std::mem::take(&mut self.rows)
            .iter()
            .any(|row| row.table == "notes" && row.id == ROW)
    }

    fn open(
        dir: &Path,
        name: &str,
        setup: Setup,
        functions: &[&str],
    ) -> Result<(Self, Arc<EmbeddedStore>), String> {
        let (store, mut entropy) = fresh(dir, name, setup)?;
        Self::over(store, &mut entropy, setup, functions)
    }

    fn over(
        store: Arc<EmbeddedStore>,
        entropy: &mut value::Entropy,
        setup: Setup,
        functions: &[&str],
    ) -> Result<(Self, Arc<EmbeddedStore>), String> {
        Self::served(store, entropy, setup, functions, Served::default())
    }

    fn served(
        store: Arc<EmbeddedStore>,
        entropy: &mut value::Entropy,
        setup: Setup,
        functions: &[&str],
        served: Served,
    ) -> Result<(Self, Arc<EmbeddedStore>), String> {
        let reader = Arc::clone(&store);
        let mut driver = super::driver::open(
            store,
            value::Entropy::new(entropy.read()),
            Operations::default(),
        )?;
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 1,
                command: scope(functions, &[]),
            },
        );
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 2,
                command: pull(),
            },
        );
        let socket =
            super::driver::connected(&driver.effects()).ok_or("the driver asked for no socket")?;
        driver.input(
            value::Time::ZERO,
            Input::Connected {
                socket,
                result: Ok(()),
            },
        );
        let mut played = Self {
            driver,
            socket,
            version: (0, 0),
            answers: setup.answers,
            sealing: setup.sealing,
            count: setup.count,
            withheld: Vec::new(),
            sealed: Vec::new(),
            rows: Vec::new(),
            ended: None,
            served,
            feeds: BTreeMap::new(),
            seeds: 0,
            reads: 0,
            watches: 0,
            opened: 0,
            deaf: false,
            granted: BTreeSet::new(),
            pushes: setup.pushes,
            seeding: setup.sealing,
            pushed: 0,
            log: rows(setup.pages)?,
            bound: 0,
            settlements: 0,
            calls: None,
            reach: setup.reach,
            flips: setup
                .flips
                .then_some(usize::try_from(setup.pages).unwrap_or(0)),
            owned: BTreeSet::new(),
            authored: 0,
            shown: 0,
            rereads: 0,
            known: 0,
            revisions: 0,
            refusals: 0,
            ahead: 0,
            under: None,
            unbounded: std::cell::Cell::new(false),
            whole: false,
            held: VecDeque::new(),
            room: 8192,
            opens: OPENS,
            quiet: false,
            stashed: Vec::new(),
            gone: false,
            split: setup.split,
            identity: None,
            identifies: true,
            plain: setup.plain,
            fielded: 0,
            sent: 0,
            follows: Vec::new(),
            deleting: None,
            hosted: setup.hosted.then(|| super::store::convex_id(900_001)),
            reruns: setup.hosted,
        };
        played.drain()?;
        Ok((played, reader))
    }

    /// Answers the identity read: the partition `key` names, signed out when empty.
    fn accepted(&mut self, key: &str) -> Result<(), String> {
        let query = self.identity.ok_or("the session read no identity")?;
        let named = key.strip_prefix("user|").map_or_else(
            || "null".to_owned(),
            |user| format!(r#"{{"tokenIdentifier":"{user}"}}"#),
        );
        let value = format!(
            r#"{{"contractId":"{}","identityKey":"{key}","identity":{named},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
            storage::CURRENT_WIRE_CONTRACT_ID
        );
        self.transition(&[format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
        )]);
        self.drain()
    }

    /// Another replica's write moving the row, each watched page's answer moving its row and tail
    /// on one transition, left for the caller to drain; how many answers it carried.
    fn moving(&mut self, text: &str, counter: u64) -> Result<usize, String> {
        self.other_at(text, counter)?;
        let queries = self.feeds.keys().copied().collect::<Vec<_>>();
        let mut updates = Vec::with_capacity(queries.len());
        for query in queries {
            let request = self.feeds[&query].0.clone();
            let page = serde_json::from_str(&self.page(request["query"].as_str().unwrap_or("")))
                .map_err(|error: serde_json::Error| error.to_string())?;
            self.served.repage(&request, page);
            if let Some(answer) = self.served.answer(query, &request) {
                let answer = answer?;
                if let Some((_, held)) = self.feeds.get_mut(&query) {
                    *held = answer;
                }
            }
            updates.push(self.tail(query, true));
        }
        self.transition(&updates);
        Ok(updates.len())
    }

    fn scoped(&mut self, call: u64, scope: Command) -> Result<(), String> {
        self.call(call, scope);
        self.call(call + 1, pull());
        self.drain()
    }
}

/// The text of a rich value.
fn text(value: &Value) -> String {
    match value {
        Value::Object(rich) => match rich.get("text") {
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

fn seed() -> Result<String, String> {
    let writer = Writer::deployment();
    let mut log = Fold::new(Kind::Rich, Fold::TOP);
    let frontier = log.frontier();
    let ops = log
        .write(None, (&writer, 1), (&writer, 1), &rich(BODY))
        .map_err(|error| error.to_string())?;
    let row = Row {
        writer,
        counter: 1,
        stamp: 1,
        frontier,
        ops,
    };
    Ok(super::driver::base64(&row.encode()))
}

fn rows(count: u64) -> Result<Vec<String>, String> {
    let writer = Writer::deployment();
    let mut log = Fold::new(Kind::Rich, Fold::TOP);
    let mut clock = 1;
    let mut text = String::new();
    let mut rows = Vec::new();
    for counter in 1..=count {
        text.push('x');
        let frontier = log.frontier();
        let ops = log
            .write(None, (&writer, counter), (&writer, clock), &rich(&text))
            .map_err(|error| error.to_string())?;
        clock += ops.iter().map(Op::minted).sum::<u64>();
        log.settle(&writer, counter, counter)
            .map_err(|error| error.to_string())?;
        let row = Row {
            writer,
            counter,
            stamp: counter,
            frontier,
            ops,
        };
        rows.push(super::driver::base64(&row.encode()));
    }
    Ok(rows)
}

fn fresh(
    dir: &Path,
    name: &str,
    setup: Setup,
) -> Result<(Arc<EmbeddedStore>, value::Entropy), String> {
    let (store, entropy) = super::driver::store(dir, name)?;
    let mut schema = crate::fixture::device::rich();
    for table in &mut schema.tables {
        let mut def = (**table).clone();
        for field in &mut def.merge_fields {
            field.optional = setup.optional;
        }
        *table = Arc::new(def);
    }
    super::driver::prepare(&store, &schema)
        .and_then(|()| store.identity().write("unauthenticated", None, None))
        .map_err(|error| error.to_string())?;
    Ok((store, entropy))
}

fn read(store: &EmbeddedStore) -> Result<&'static str, String> {
    let image = store
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    if image.is_none() {
        return Ok("absent");
    }
    Ok(if image.is_some_and(|row| row.get("body").is_some()) {
        "readable"
    } else {
        "pending"
    })
}

fn leave(function: &str) -> Command {
    Command::Scope(RemoteScope {
        leave: vec![subscription(function)],
        ..RemoteScope::default()
    })
}

fn scope(hold: &[&str], release: &[&str]) -> Command {
    Command::Scope(RemoteScope {
        hold: hold.iter().map(|function| subscription(function)).collect(),
        release: release
            .iter()
            .map(|function| subscription(function))
            .collect(),
        leave: Vec::new(),
    })
}

/// docs/spec/fields/log.yaml, Followed
fn reopen(dir: &Path) -> Result<([&'static str; 4], [bool; 2], usize), String> {
    let (mut played, reader) = Played::open(dir, "reopened", Setup::default(), &["notes:list"])?;
    let manifest = read(&reader)?;
    played.rows.clear();
    played.scoped(3, scope(&["notes:get"], &[]))?;
    let opened = read(&reader)?;
    let landed = played.named();
    played.scoped(5, scope(&[], &["notes:get"]))?;
    let closed = read(&reader)?;
    played.rows.clear();
    played.scoped(7, scope(&["notes:get"], &[]))?;
    let reopened = read(&reader)?;
    let whole = played
        .rows
        .iter()
        .filter(|row| row.fields.is_empty())
        .count();
    Ok((
        [manifest, opened, closed, reopened],
        [landed, played.named()],
        whole,
    ))
}

fn started(dir: &Path) -> Result<(usize, usize), String> {
    let setup = Setup {
        optional: true,
        ..Setup::default()
    };
    let (mut played, _reader) = Played::open(dir, "started", setup, &["notes:list"])?;
    played.rows.clear();
    played.scoped(3, scope(&["notes:get"], &[]))?;
    Ok(played.moves())
}

/// docs/spec/fields/sequencer.yaml, Lag
fn lagged(dir: &Path) -> Result<[usize; 3], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "lagged", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    let (pushed, answered) = (played.pushed, played.settlements);
    played.bounded()?;
    Ok([pushed, answered, played.settlements])
}

/// docs/spec/fields/log.yaml, Reread
fn unmoved(dir: &Path, name: &str, undo: bool) -> Result<[usize; 7], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, name, setup, &["notes:get"])?;
    let value = played.body();
    written(&mut played, &reader, "m1", &format!("{value}y"))?;
    if undo {
        written(&mut played, &reader, "m2", &value)?;
    }
    let (owed, naming, before) = (played.settlements, played.owned.len(), played.rereads);
    played.passed()?;
    Ok([
        played.pushed,
        owed,
        naming,
        before,
        played.rereads,
        played.known,
        played.settlements,
    ])
}

/// docs/spec/fields/log.yaml, Feed
fn changed(dir: &Path) -> Result<[usize; 2], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "changed", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.bounded()?;
    Ok([played.rereads, played.settlements])
}

/// docs/spec/fields/log.yaml, Flipped
fn flipped(dir: &Path) -> Result<[usize; 3], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        flips: true,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "flipped", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.passed()?;
    Ok([played.rereads, played.settlements, played.revisions])
}

fn attached(dir: &Path) -> Result<[usize; 3], String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "attached", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.scoped(5, leave("notes:get"))?;
    let left = played.settlements;
    played.scoped(7, scope(&["notes:get"], &[]))?;
    let back = played.settlements;
    played.bounded()?;
    Ok([left, back, played.settlements])
}

/// docs/spec/fields/log.yaml, Seeded
/// docs/spec/sync/pages.yaml, Closing
fn sealed(dir: &Path) -> Result<[usize; 6], String> {
    let setup = Setup {
        sealing: true,
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "sealed", setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "hellox")?;
    let (asked, waiting) = (played.sealed.len(), played.pushed);
    played.scoped(5, leave("notes:get"))?;
    let lingering = played.followed();
    played.release()?;
    let (pushed, left) = (played.pushed, played.followed());
    played.scoped(7, scope(&["notes:get"], &[]))?;
    Ok([asked, waiting, lingering, pushed, left, played.followed()])
}

fn landed(dir: &Path, count: usize, optional: bool) -> Result<[(u64, usize); 2], String> {
    let setup = Setup {
        count,
        optional,
        ..Setup::default()
    };
    let (mut played, reader) =
        Played::open(dir, &format!("landed-{count}-{optional}"), setup, &[])?;
    let operations = || reader.maintenance().counters().operations;
    let before = operations();
    played.scoped(3, scope(&["notes:get"], &[]))?;
    let first = (operations() - before, played.moves().0);
    let before = operations();
    played.scoped(5, scope(&["notes:one"], &[]))?;
    Ok([first, (operations() - before, played.moves().0)])
}

/// docs/spec/sync/auth/switch.yaml, Ends
fn moved(dir: &Path) -> Result<(Ended, &'static str), String> {
    let (mut played, reader) = Played::open(dir, "moved", Setup::default(), &["notes:list"])?;
    let manifest = read(&reader)?;
    let identity = value::Value::Object(Object::from_iter([(
        "tokenIdentifier".to_owned(),
        value::Value::String("signed".to_owned()),
    )]));
    reader
        .identity()
        .write("user|signed", Some(&identity), None)
        .map_err(|error| error.to_string())?;
    played.call(3, pull());
    played.drain()?;
    Ok((played.ended, manifest))
}

/// A first write of the row's field, the one thing that follows it (docs/spec/fields/log.yaml,
/// Followed), and the turn that reads its feed.
fn written(
    played: &mut Played,
    store: &EmbeddedStore,
    id: &str,
    value: &str,
) -> Result<(), String> {
    super::lacked::rich(store, id, ROW, value)?;
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()
}

/// docs/spec/sync/pages.yaml, Closing
fn lingered(dir: &Path, n: usize, wide: bool, left: bool) -> Result<(u64, u64), String> {
    let mut order = (0..n).collect::<Vec<_>>();
    let answers = if wide { n } else { 8 };
    if wide {
        order.sort_by_key(|at| storage::reference("notes", &format!("r{at}"), "body"));
    }
    let names = if wide {
        vec!["notes:get".to_owned()]
    } else {
        (0..n).map(|at| format!("notes:at{at}")).collect()
    };
    let functions = names.iter().map(String::as_str).collect::<Vec<_>>();
    let setup = Setup {
        pages: 3,
        count: if wide { n } else { 1 },
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(
        dir,
        &format!("lingered-{n}-{wide}-{left}"),
        setup,
        &functions,
    )?;
    let value = format!("{}y", played.body());
    played.room = 0;
    played.quiet = true;
    played.opens = usize::MAX;
    let first = order[0];
    super::lacked::rich(&reader, &format!("m{first}"), &format!("r{first}"), &value)?;
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    for at in order.into_iter().skip(1) {
        super::lacked::rich(&reader, &format!("m{at}"), &format!("r{at}"), &value)?;
    }
    played.call(
        10,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    if left {
        played.scoped(
            11,
            Command::Scope(RemoteScope {
                leave: functions
                    .iter()
                    .map(|function| subscription(function))
                    .collect(),
                ..RemoteScope::default()
            }),
        )?;
    }
    let mut spent = 0;
    for _ in 0..answers {
        spent += played.answer_held(&reader)?;
    }
    Ok((spent / answers as u64, played.pushed as u64))
}

/// docs/spec/sync/pages.yaml, Closing: the pages still lingering and asleep once `moved` has
/// happened to a page left while a record of its field waits.
fn left_by(
    dir: &Path,
    name: &str,
    moved: fn(&mut Played) -> Result<(), String>,
) -> Result<(usize, usize), String> {
    let sealing = name.ends_with("forgotten");
    let setup = Setup {
        sealing,
        pages: if sealing { 0 } else { 3 },
        pushes: if sealing {
            Pushes::Merged
        } else {
            Pushes::Unanswered
        },
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, name, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.scoped(5, leave("notes:get"))?;
    moved(&mut played)?;
    let stall = played.driver.stall();
    Ok((
        stall.matches("lingering=true").count(),
        stall.matches("dormant=true").count(),
    ))
}

/// docs/spec/sync/pages.yaml, Closing: a page left with one record unanswered, then a second
/// field of it going unanswered (`landed`: a write to a landed field; `grown`: a watch that adds
/// a row), then the first answered.
fn kept_by(dir: &Path, name: &str) -> Result<(usize, usize), String> {
    let grown = name.ends_with("grown");
    let setup = Setup {
        pages: 3,
        pushes: Pushes::Unanswered,
        count: 1 + usize::from(!grown),
        ..Setup::default()
    };
    let functions = if grown {
        vec!["notes:get", "notes:at1"]
    } else {
        vec!["notes:get"]
    };
    let (mut played, reader) = Played::open(dir, name, setup, &functions)?;
    played.room = 0;
    played.quiet = true;
    let value = format!("{}y", played.body());
    let write = |played: &mut Played, id: &str, row: &str| -> Result<(), String> {
        super::lacked::rich(&reader, id, row, &value)?;
        played.call(
            9,
            Command::Pull {
                local_progress: true,
            },
        );
        played.drain()
    };
    if name.ends_with("-landed") {
        write(&mut played, "m1", "r1")?;
        played.answer_held(&reader)?;
    }
    write(&mut played, "m2", ROW)?;
    played.scoped(5, leave("notes:get"))?;
    if grown {
        write(&mut played, "m3", "r1")?;
        played.count = 2;
        played.handed()?;
    } else {
        write(&mut played, "m3", "r1")?;
    }
    played.answer_held(&reader)?;
    let stall = played.driver.stall();
    Ok((
        stall.matches("lingering=true").count(),
        stall.matches("dormant=true").count(),
    ))
}

/// docs/spec/sync/pages.yaml, Closing: a page in use whose landed field is answered, written, then
/// left.
fn written_then_left(dir: &Path, same_turn: bool) -> Result<(usize, usize), String> {
    let setup = Setup {
        pages: 3,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(
        dir,
        &format!("kept-written-{same_turn}"),
        setup,
        &["notes:get"],
    )?;
    played.room = 0;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.answer_held(&reader)?;
    played.tails()?;
    if same_turn {
        super::lacked::rich(&reader, "m2", ROW, &format!("{value}z"))?;
    } else {
        written(&mut played, &reader, "m2", &format!("{value}z"))?;
    }
    played.scoped(5, leave("notes:get"))?;
    let stall = played.driver.stall();
    Ok((
        stall.matches("lingering=true").count(),
        stall.matches("dormant=true").count(),
    ))
}

fn emptied(played: &mut Played) -> Result<(), String> {
    let empty = serde_json::json!({
        "members": [],
        "changes": [],
        "files": [],
        "result": {"page": [], "isDone": true, "continueCursor": "c"},
        "resultRows": [],
        "resultHash": "empty"
    });
    let mut updates = Vec::new();
    let requests = played
        .feeds
        .iter()
        .map(|(query, (request, _))| (*query, request.clone()))
        .collect::<Vec<_>>();
    for (query, request) in requests {
        played.served.repage(&request, empty.clone());
        if let Some(answer) = played.served.answer(query, &request) {
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                answer?
            ));
        }
    }
    played.transition(&updates);
    played.drain()
}

fn let_go(played: &mut Played) -> Result<(), String> {
    played.answers = Answers::Walked;
    let updates = played
        .feeds
        .keys()
        .map(|query| played.tail(*query, true))
        .collect::<Vec<_>>();
    played.transition(&updates);
    played.drain()
}

fn lagged_ops(dir: &Path, n: usize) -> Result<u64, String> {
    let setup = Setup {
        pages: 3,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("lagged-{n}"), setup, &["notes:get"])?;
    played.room = 0;
    played.quiet = true;
    let value = format!("{}y", played.body());
    for at in 0..n {
        super::lacked::rich(&reader, &format!("m{at}"), ROW, &value)?;
        played.call(
            9,
            Command::Pull {
                local_progress: true,
            },
        );
        played.drain()?;
    }
    for _ in 0..n {
        played.answer_held(&reader)?;
    }
    let place = ("notes".to_owned(), ROW.to_owned(), "body".to_owned());
    let before = reader.maintenance().counters().operations;
    reader
        .fields()
        .pending(&place)
        .map_err(|error| error.to_string())?;
    Ok(reader.maintenance().counters().operations - before)
}

fn lingered_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 100;
    let mut held = true;
    for (wide, n, unit, name) in [
        (
            false,
            N,
            "store operations a push answer",
            "lingered: a push answer, pages left with records unanswered",
        ),
        (
            true,
            N / 5,
            "store operations a push answer",
            "lingered: a push answer, one wide page left, beyond the watch a page in use holds",
        ),
    ] {
        let beyond = |n: usize| -> Result<(u64, u64), String> {
            let (left, kept) = (
                lingered(dir, n, wide, true)?,
                lingered(dir, n, wide, false)?,
            );
            Ok((left.0.saturating_sub(if wide { kept.0 } else { 0 }), left.1))
        };
        let (small, large) = (beyond(n)?, beyond(10 * n)?);
        println!(
            "H8 lingered, wide {wide}: {n} rows, {} {unit}, {} pushes sent; {} rows, {} {unit}, {} pushes sent",
            small.0,
            small.1,
            10 * n,
            large.0,
            large.1
        );
        held &= super::flat("H8", name, unit, n as u64, small.0, large.0);
    }
    let (small, large) = (lagged_ops(dir, N)?, lagged_ops(dir, 10 * N)?);
    held &= super::flat(
        "H8",
        "unanswered: a field whose answered records its feed has not carried",
        "store operations a check",
        N as u64,
        small,
        large,
    );
    for (name, moved, expected) in [
        (
            "dropped",
            emptied as fn(&mut Played) -> Result<(), String>,
            (0, 1),
        ),
        ("forgotten", let_go, (0, 1)),
    ] {
        let (lingering, asleep) = left_by(dir, &format!("left-{name}"), moved)?;
        let pass = (lingering, asleep) == expected;
        println!(
            "{}",
            super::gate(
                "H8",
                &format!("lingered: a page whose field is {name}"),
                "pages lingering",
                (1, 1),
                (lingering, lingering),
                &format!("= {}, {} asleep", expected.0, expected.1),
                pass
            )
        );
        held &= pass;
    }
    for name in [
        "kept-landed",
        "kept-grown",
        "kept-written",
        "kept-same-turn",
    ] {
        let (lingering, asleep) = if name == "kept-written" || name == "kept-same-turn" {
            written_then_left(dir, name == "kept-same-turn")?
        } else {
            kept_by(dir, name)?
        };
        let pass = (lingering, asleep) == (1, 0);
        println!(
            "{}",
            super::gate(
                "H8",
                &format!("lingered: a page keeps lingering, a field going unanswered ({name})"),
                "pages lingering",
                (1, 1),
                (lingering, lingering),
                "= 1, 0 asleep",
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/fields/log.yaml, Unrendered.
fn paged(
    dir: &Path,
    pages: u64,
    left: bool,
) -> Result<(usize, &'static str, usize, usize, u64), String> {
    let setup = Setup {
        answers: if left {
            Answers::Withheld
        } else {
            Answers::Now
        },
        pages,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) =
        Played::open(dir, &format!("paged-{pages}-{left}"), setup, &["notes:get"])?;
    let operations = || reader.maintenance().counters().operations;
    let before = operations();
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    if left {
        played.scoped(5, leave("notes:get"))?;
        played.release()?;
    }
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    let rendered = match image {
        Some(Value::Object(row)) => match row.get("body") {
            Some(body) => text(body).len(),
            _ => 0,
        },
        _ => 0,
    };
    let answer = read(&reader)?;
    Ok((
        played.reads,
        answer,
        rendered,
        played.followed(),
        operations() - before,
    ))
}

fn paged_gate(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for left in [false, true] {
        let (few, many) = (3_u64, 30_u64);
        let small = paged(dir, few, left)?;
        let large = paged(dir, many, left)?;
        let shape = if left { "left" } else { "watched" };
        println!(
            "H1 paged, {shape}: {few} pages, {} reads, {} store operations ({} a page), a read finds {}, {} characters; {many} pages, {} reads, {} store operations ({} a page), a read finds {}, {} characters",
            small.0,
            small.4,
            small.4 / few,
            small.1,
            small.2,
            large.0,
            large.4,
            large.4 / many,
            large.1,
            large.2,
        );
        for (name, unit, shown, expected, pass) in [
            (
                "feed reads sent, a read a page",
                "feed reads",
                (small.0, large.0),
                "= pages + 2, the last tail's and the landing's",
                small.0 as u64 == few + 2 && large.0 as u64 == many + 2,
            ),
            (
                "a run reads the field its write landed on",
                "characters rendered",
                (small.2, large.2),
                "= pages + 1",
                small.2 as u64 == few + 1 && large.2 as u64 == many + 1 && large.1 == "readable",
            ),
            (
                "reads on the wire once it answered no more, its record unanswered",
                "feed reads on the wire",
                (small.3, large.3),
                "= 1",
                small.3 == 1 && large.3 == 1,
            ),
        ] {
            println!(
                "{}",
                super::gate(
                    "H1",
                    &format!("paged, {shape}: {name}"),
                    unit,
                    (few, many),
                    shown,
                    expected,
                    pass
                )
            );
            held &= pass;
        }
    }
    Ok(held)
}

/// docs/spec/fields/log.yaml, Seeded.
fn opens(dir: &Path) -> Result<(usize, usize, u64, usize), String> {
    let setup = Setup {
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "opens", setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "written")?;
    let asked = played.seeds;
    written(&mut played, &reader, "m2", "again")?;
    Ok((asked, played.seeds, reader.fields().let_go(), played.pushed))
}

fn opens_gate(dir: &Path) -> Result<bool, String> {
    let (asked, again, went, pushed) = opens(dir)?;
    println!(
        "H1 opens: {asked} fields opened by a first write, {again} once a second stood on it, {went} let go, {pushed} pushes"
    );
    let mut held = true;
    for (name, unit, shown, expected, pass) in [
        (
            "a started field with no row under the bound: a first write opens it",
            "fields opened",
            asked,
            "= 1",
            asked == 1,
        ),
        (
            "no log reaches the value: let go at head, a second write opens nothing",
            "fields let go",
            usize::try_from(went).unwrap_or(0),
            "= 1",
            went == 1 && again == asked && pushed == 1,
        ),
    ] {
        println!(
            "{}",
            super::gate("H1", name, unit, (1, 1), (shown, shown), expected, pass)
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/fields/log.yaml, Seeded, Unlanded.
fn unanswered(dir: &Path, again: bool) -> Result<[usize; 4], String> {
    let setup = Setup {
        answers: Answers::Ungranted,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let name = format!("unanswered-{again}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "written")?;
    if again {
        reader
            .fields()
            .grant_all(&[(
                "notes".to_owned(),
                ROW.to_owned(),
                "body".to_owned(),
                CAP.to_owned(),
                0,
            )])
            .map_err(|error| error.to_string())?;
    }
    written(&mut played, &reader, "m2", "again")?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    let went = usize::try_from(reader.fields().let_go()).unwrap_or(usize::MAX);
    Ok([played.seeds, went, waiting, played.followed()])
}

fn unanswered_gate(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for (again, opens, went) in [(false, 1, 1), (true, 2, 2)] {
        let [seeds, gone, waiting, reads] = unanswered(dir, again)?;
        let how = if again {
            "the bound granted again"
        } else {
            "the bound spent"
        };
        println!(
            "H1 unanswered, {how}: {seeds} opens, {gone} let go, {waiting} writes waiting on a feed, {reads} feed reads"
        );
        let pass = seeds == opens && gone == went && waiting == 0;
        println!(
            "{}",
            super::gate(
                "H1",
                &format!("unanswered, {how}: a write waits on no open"),
                "fields waiting",
                (1, 1),
                (waiting, waiting),
                &format!("= 0, {opens} opens, {went} let go"),
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/fields/feeds.yaml, Tail: a write waiting under its `open`'s bound, its page's runs
/// reading the tail at a later snapshot than the bound, as each run after the open does.
fn past(dir: &Path, ahead: u64) -> Result<(usize, usize), String> {
    let setup = Setup {
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("ahead-{ahead}"), setup, &["notes:get"])?;
    played.ahead = ahead;
    written(&mut played, &reader, "m1", "hellox")?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    let landed = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.landed)
        .count();
    Ok((waiting, landed))
}

fn past_gate(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    for (shift, name) in [
        (
            0,
            "a write under its open's bound, its tail read at the bound",
        ),
        (
            1,
            "a write under its open's bound, its tail read past the bound",
        ),
    ] {
        let (waiting, landed) = past(dir, shift)?;
        let pass = waiting == 0;
        println!(
            "{}",
            super::gate(
                "H1",
                name,
                "writes waiting unlanded",
                (1, 1),
                (waiting, waiting),
                &format!("= 0, {landed} landed"),
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/fields/feeds.yaml, Tail: a rerun of the watch a write's bound replaces, read past
/// the bound, files nothing the writes could not stand on.
fn resubscribed(dir: &Path) -> Result<(usize, u64, usize), String> {
    let setup = Setup {
        pages: 2,
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "resubscribed", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    super::lacked::rich(&reader, "m1", ROW, &value)?;
    played.edited("there")?;
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    played.tails()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, reader.fields().let_go(), played.pushed))
}

fn resubscribed_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, let_go, pushed) = resubscribed(dir)?;
    let pass = waiting == 0 && let_go == 0 && pushed == 1;
    println!(
        "{}",
        super::gate(
            "H1",
            "resubscribed: another device's edit past the bound of waiting writes",
            "writes let go to run at head",
            (1, 1),
            (let_go, let_go),
            &format!("= 0, {waiting} waiting, {pushed} pushed"),
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/fields/log.yaml, Unlisted: the row leaves the run before its field's write lands.
fn unlisted(dir: &Path) -> Result<(usize, u64, usize), String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "unlisted", setup, &["notes:get"])?;
    played.gone = true;
    written(&mut played, &reader, "m1", "hellox")?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, reader.fields().let_go(), played.pushed))
}

fn unlisted_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, let_go, pushed) = unlisted(dir)?;
    let pass = waiting == 0 && let_go == 1 && pushed == 1;
    println!(
        "{}",
        super::gate(
            "H1",
            "unlisted: the row leaves the run while a write of its field waits unlanded",
            "records pushed",
            (1, 1),
            (pushed, pushed),
            &format!("= 1, {waiting} waiting, {let_go} let go"),
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/sync/auth/switch.yaml, `InPlace`, `Ends`: an identity the deployment accepts in the
/// store's partition while a write of a held page's field waits unlanded.
fn identified(dir: &Path) -> Result<(usize, usize, usize, usize), String> {
    let setup = Setup {
        answers: Answers::Withheld,
        pushes: Pushes::Merged,
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "identified", setup, &["notes:get"])?;
    let logged = played.log.len();
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.call(20, Command::Authenticate { provider: None });
    played.drain()?;
    played.accepted("")?;
    played.release()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((
        waiting,
        played.pushed,
        played.log.len() - logged,
        played.followed(),
    ))
}

/// docs/spec/sync/auth/switch.yaml, `Ends`: an identity read moves the store while a held page's
/// write waits.
fn identified_away(dir: &Path) -> Result<(usize, Ended, usize, u64), String> {
    let setup = Setup {
        answers: Answers::Withheld,
        pushes: Pushes::Merged,
        pages: 1,
        ..Setup::default()
    };
    let (store, mut entropy) = fresh(dir, "identified-away", setup)?;
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    let opened = played.opened;
    played.call(20, Command::Authenticate { provider: None });
    played.drain()?;
    played.accepted(MOVED)?;
    let (opened, ended) = (played.opened - opened, played.ended.clone());
    let (pushed, queued) = replaced(played, &reader, &mut entropy, setup)?;
    Ok((opened, ended, pushed, queued))
}

/// The records pushed once a session replaced `played`, and those the left partition queues.
fn replaced(
    played: Played,
    reader: &Arc<EmbeddedStore>,
    entropy: &mut value::Entropy,
    setup: Setup,
) -> Result<(usize, u64), String> {
    let mut next = Played::restarted(played, reader, entropy, setup, false)?;
    next.drain()?;
    let failed = |error: storage::StorageError| error.to_string();
    reader
        .identity()
        .write("unauthenticated", None, None)
        .map_err(failed)?;
    let queued = reader.remote().pending().queued().map_err(failed)?.count;
    Ok((next.pushed, u64::try_from(queued).unwrap_or(u64::MAX)))
}

fn identified_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, pushed, fielded, followed) = identified(dir)?;
    let pass = waiting == 0 && pushed == 1 && fielded == 1 && followed == 1;
    println!(
        "{}",
        super::gate(
            "H1",
            "identified: authenticated in place in the partition, a write of a held page waiting",
            "field rows pushed",
            (1, 1),
            (fielded, fielded),
            &format!("= 1, {pushed} pushed, {waiting} waiting, {followed} watches following"),
            pass
        )
    );
    let (opened, ended, pushed, queued) = identified_away(dir)?;
    let closed = matches!(ended, Some(Ok(())));
    let held = opened == 0 && closed && pushed == 0 && queued == 1;
    println!(
        "{}",
        super::gate(
            "H1",
            "identified: moved to another partition, a write waiting, the session ends and restarts",
            "records pushed",
            (1, 1),
            (pushed, pushed),
            &format!(
                "= 0, {opened} opened again, ended closed {closed}, 1 restart, {queued} queued in the left (= 1)"
            ),
            held
        )
    );
    Ok(pass & held)
}

#[derive(Clone, Copy)]
enum Plain {
    Held,
    Dropped,
    Deferred,
    Reopened,
    Left,
    LeftThenDropped,
    Identity,
}

/// A driver standing over the store the played one left, with the deployment's state carried.
impl Played {
    fn restarted(
        mut played: Self,
        reader: &Arc<EmbeddedStore>,
        entropy: &mut value::Entropy,
        setup: Setup,
        quiet: bool,
    ) -> Result<Self, String> {
        let log = std::mem::take(&mut played.log);
        let stashed = std::mem::take(&mut played.stashed);
        let served = std::mem::take(&mut played.served);
        let (pushed, fielded) = (played.pushed, played.fielded);
        let Self { driver, .. } = played;
        drop(driver.retire());
        let (mut next, _) = Self::served(Arc::clone(reader), entropy, setup, &[], served)?;
        next.log = log;
        next.stashed = stashed;
        next.pushed += pushed;
        next.fielded += fielded;
        next.quiet = quiet;
        Ok(next)
    }
}

/// What the write of `plain` left: fields waiting, let go, records pushed, field rows pushed,
/// and for a dropped query the store subscriptions held once dropped and once its field landed,
/// and the bytes the driver sent between.
struct Planed {
    waiting: usize,
    let_go: u64,
    pushed: usize,
    fielded: usize,
    held: (usize, usize),
    sent: usize,
}

/// docs/spec/sync/pages.yaml, Held, Closing; docs/spec/fields/log.yaml, Unlanded, Owed: a write of
/// a field of a row only a plain query returns, the query held through its push or dropped before
/// its field's log lands or before the deployment shows its row, the store reopened or its
/// identity accepted between.
fn plain(dir: &Path, case: Plain) -> Result<Planed, String> {
    let dropped = !matches!(case, Plain::Held);
    let setup = Setup {
        answers: if matches!(case, Plain::Held | Plain::Deferred | Plain::Left) {
            Answers::Now
        } else {
            Answers::Withheld
        },
        pushes: Pushes::Merged,
        pages: 1,
        plain: true,
        ..Setup::default()
    };
    let name = match case {
        Plain::Held => "plain-held",
        Plain::Dropped => "plain-dropped",
        Plain::Deferred => "plain-deferred",
        Plain::Reopened => "plain-reopened",
        Plain::Left => "plain-left",
        Plain::LeftThenDropped => "plain-left-dropped",
        Plain::Identity => "plain-identity",
    };
    let shown = matches!(case, Plain::Deferred | Plain::Left);
    let (store, mut entropy) = fresh(dir, name, setup)?;
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    played.quiet = shown;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    let subscriptions = |store: &EmbeddedStore| {
        store
            .remote()
            .subscription()
            .list()
            .map(|list| list.len())
            .map_err(|error| error.to_string())
    };
    let mut held = (0, 0);
    let mut sent = 0;
    if dropped {
        let from = played.sent;
        match case {
            Plain::Left | Plain::LeftThenDropped => played.scoped(11, leave("notes:get"))?,
            _ => played.scoped(11, scope(&[], &["notes:get"]))?,
        }
        if matches!(case, Plain::LeftThenDropped) {
            played.scoped(13, scope(&[], &["notes:get"]))?;
        }
        sent += played.sent - from;
        played = match case {
            Plain::Reopened | Plain::Left => {
                Played::restarted(played, &reader, &mut entropy, setup, shown)?
            }
            Plain::Identity => {
                played.call(20, Command::Authenticate { provider: None });
                played.drain()?;
                played.accepted("")?;
                played
            }
            _ => played,
        };
        let held_now = |played: &Played| {
            if matches!(case, Plain::Left) {
                Ok(played.settlements)
            } else {
                subscriptions(&reader)
            }
        };
        held.0 = held_now(&played)?;
        let after = played.sent;
        played.answers = Answers::Now;
        let waiting = std::mem::take(&mut played.withheld);
        let queries = if shown {
            played.log.append(&mut played.stashed);
            played.feeds.keys().copied().collect()
        } else {
            waiting
        };
        let updates = queries
            .into_iter()
            .map(|query| played.tail(query, shown))
            .collect::<Vec<_>>();
        played.transition(&updates);
        played.drain()?;
        held.1 = held_now(&played)?;
        sent += played.sent - after;
    }
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok(Planed {
        waiting,
        let_go: reader.fields().let_go(),
        pushed: played.pushed,
        fielded: played.fielded,
        held,
        sent,
    })
}

/// docs/spec/sync/auth/switch.yaml, `Ends`; docs/spec/sync/pages.yaml, Held: an identity moves the
/// store while a dropped query's page lingers on an unanswered write.
fn plain_moved(dir: &Path) -> Result<(usize, usize, Ended, usize, u64), String> {
    let setup = Setup {
        answers: Answers::Withheld,
        pushes: Pushes::Merged,
        pages: 1,
        plain: true,
        ..Setup::default()
    };
    let (store, mut entropy) = fresh(dir, "plain-moved", setup)?;
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.scoped(11, scope(&[], &["notes:get"]))?;
    let lingering = played.followed();
    let opened = played.opened;
    played.call(20, Command::Authenticate { provider: None });
    played.drain()?;
    played.accepted(MOVED)?;
    let (opened, ended) = (played.opened - opened, played.ended.clone());
    let (pushed, queued) = replaced(played, &reader, &mut entropy, setup)?;
    Ok((lingering, opened, ended, pushed, queued))
}

fn moved_gate(dir: &Path) -> Result<bool, String> {
    let (lingering, opened, ended, pushed, queued) = plain_moved(dir)?;
    let closed = matches!(ended, Some(Ok(())));
    let held = lingering == 1 && opened == 0 && closed && pushed == 0 && queued == 1;
    println!(
        "{}",
        super::gate(
            "H1",
            "plain: moved to another partition with a dropped page lingering, the session ends and restarts",
            "records pushed",
            (1, 1),
            (pushed, pushed),
            &format!(
                "= 0, {lingering} lingering before, {opened} opened, ended closed {closed}, 1 restart, {queued} queued in the left (= 1)"
            ),
            held
        )
    );
    Ok(held)
}

/// docs/spec/sync/pages.yaml, Closing: a left page's row written offline (drain-text).
fn plain_away(dir: &Path) -> Result<(usize, usize, usize, usize), String> {
    let setup = Setup {
        pushes: Pushes::Merged,
        pages: 1,
        plain: true,
        ..Setup::default()
    };
    let (store, mut entropy) = fresh(dir, "plain-away", setup)?;
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    played.scoped(11, leave("notes:get"))?;
    super::lacked::rich(&reader, "m1", ROW, &value)?;
    let mut played = Played::restarted(played, &reader, &mut entropy, setup, false)?;
    played.drain()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, played.watches, played.pushed, played.fielded))
}

fn plain_away_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, watches, pushed, fielded) = plain_away(dir)?;
    let held = waiting == 0 && watches > 0 && pushed == 1 && fielded == 1;
    println!(
        "{}",
        super::gate(
            "H1",
            "plain: a left query's row written offline, its page watched once the store reopens",
            "field rows pushed",
            (1, 1),
            (fielded, fielded),
            &format!("= 1, {waiting} waiting, {watches} watches, {pushed} pushed"),
            held
        )
    );
    Ok(held)
}

/// What the partition moved to holds of the left one's answers, and what the left one queues.
struct Away {
    rows: i64,
    pages: usize,
    mapped: bool,
    queued: u64,
    ended: usize,
}

const MOVED: &str = "user|moved";

fn away(deployment: &Deployment, hosted: Option<&str>) -> Result<Away, String> {
    let store = &deployment.store;
    if store.identity().key() != MOVED {
        return Err("the identity read did not move the store".to_owned());
    }
    let failed = |error: storage::StorageError| error.to_string();
    let rows = store.doc().count().read("notes").map_err(failed)?;
    let pages = store.remote().held().list().map_err(failed)?.len();
    let mapped = match hosted.and_then(value::RowId::decode) {
        Some(id) => store.id().mapping("notes", id).map_err(failed)?.is_some(),
        None => false,
    };
    store
        .identity()
        .write("unauthenticated", None, None)
        .map_err(failed)?;
    let queued = store.remote().pending().queued().map_err(failed)?.count;
    Ok(Away {
        rows,
        pages,
        mapped,
        queued: u64::try_from(queued).unwrap_or(u64::MAX),
        ended: deployment.ended,
    })
}

fn partitioned(
    dir: &Path,
    name: &str,
) -> Result<(Deployment, Arc<EmbeddedStore>, value::Entropy), String> {
    let (store, mut entropy) = super::driver::store(dir, name)?;
    super::driver::prepare(&store, &crate::fixture::device::schema())
        .and_then(|()| store.identity().write("unauthenticated", None, None))
        .map_err(|error| error.to_string())?;
    let mut deployment =
        super::driver::entered(Arc::clone(&store), value::Entropy::new(entropy.read()), 1)?;
    deployment.drain()?;
    deployment.moved()?;
    Ok((deployment, store, entropy))
}

/// The identity read again and answered in [`MOVED`], nothing after it answered.
fn moved_away(deployment: &mut Deployment) -> Result<(), String> {
    deployment.input(Input::Call {
        call: 40,
        command: Command::Authenticate { provider: None },
    });
    deployment.drain()?;
    let identity = deployment.identity.ok_or("the session read no identity")?;
    let answer = format!(
        r#"{{"contractId":"{}","identityKey":"{MOVED}","identity":{{"tokenIdentifier":"moved"}},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
        storage::CURRENT_WIRE_CONTRACT_ID
    );
    deployment.transition(deployment.version.0, &[(identity, answer)]);
    deployment.sent();
    Ok(())
}

/// docs/spec/sync/auth/switch.yaml, Ends; docs/spec/sync/pages.yaml, Echo
fn staged_away(dir: &Path) -> Result<Away, String> {
    let (mut deployment, store, _) = partitioned(dir, "staged-away")?;
    super::driver::queue(&store, "pushed", None).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the driver sent no push".to_owned());
    }
    let hosted = super::store::convex_id(900_003);
    deployment
        .mints
        .insert(crate::fixture::minted("notes", 0), hosted.clone());
    deployment.resolves = Some(Vec::new());
    let watch = deployment.watch("pg0").ok_or("no watch of the page")?;
    let changed = format!(
        r#"{{"pageId":"pg0","removed":[],"changes":[{{"table":"notes","rowId":"{hosted}","fields":{{"body":{{"text":"x","marks":[]}}}}}}],"files":[]}}"#
    );
    deployment.transition(deployment.version.0, &[(watch, changed)]);
    deployment.drain()?;
    let resolves = deployment
        .resolves
        .take()
        .filter(|held| !held.is_empty())
        .ok_or("the staged page write asked no resolve")?;
    moved_away(&mut deployment)?;
    deployment.transition(deployment.version.0, &resolves);
    deployment.sent();
    away(&deployment, Some(&hosted))
}

/// docs/spec/sync/auth/switch.yaml, Ends: restored pages answered after the move.
fn restored_away(dir: &Path) -> Result<Away, String> {
    let (deployment, _, mut entropy) = partitioned(dir, "restored-away")?;
    let (store, pages) = deployment.close();
    let mut deployment =
        super::driver::entered(store, value::Entropy::new(entropy.read()), 1)?.holding(pages);
    deployment.silent = true;
    deployment.drain()?;
    let watch = deployment
        .watch("pg0")
        .ok_or("the restored page is not watched")?;
    moved_away(&mut deployment)?;
    deployment.transition(
        deployment.version.0,
        &[(watch, Deployment::page(Some("pg0"), 0, "c", "changed"))],
    );
    deployment.sent();
    away(&deployment, None)
}

fn away_gate(dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for (name, played, queued) in [
        (
            "moved away: a page write staged on its resolve, answered after the move",
            staged_away(dir)?,
            1,
        ),
        (
            "moved away: the pages restored at open, their watches answered after the move",
            restored_away(dir)?,
            0,
        ),
    ] {
        let Away {
            rows,
            pages,
            mapped,
            queued: kept,
            ended,
        } = played;
        let held = rows == 0 && pages == 0 && !mapped && kept == queued && ended == 1;
        println!(
            "{}",
            super::gate(
                "H1",
                name,
                "rows and page records of the left partition in the one moved to",
                (1, 1),
                (rows, rows),
                &format!(
                    "= 0, {pages} page records, mapped {mapped}, {kept} records queued in the left (= {queued}), {ended} ends (= 1)"
                ),
                held
            )
        );
        pass &= held;
    }
    Ok(pass)
}

fn plain_gate(dir: &Path) -> Result<bool, String> {
    let mut pass = true;
    for (case, name) in [
        (
            Plain::Held,
            "plain: a write of a field of a row a held plain query returns merges",
        ),
        (
            Plain::Dropped,
            "plain: the query dropped before the field's log lands lingers and merges",
        ),
        (
            Plain::Deferred,
            "plain: the query dropped before the deployment shows the row lingers until it does",
        ),
        (
            Plain::Reopened,
            "plain: a dropped query's page still lingers in a reopened store",
        ),
        (
            Plain::Identity,
            "plain: a dropped query's page still lingers once an identity is accepted in the partition",
        ),
        (
            Plain::Left,
            "plain: a left query's page owed a row lingers in a reopened store",
        ),
        (
            Plain::LeftThenDropped,
            "plain: a query dropped after it left, its field unanswered, is let go once answered",
        ),
    ] {
        let dropped = !matches!(case, Plain::Held);
        let Planed {
            waiting,
            let_go,
            pushed,
            fielded,
            held,
            sent,
        } = plain(dir, case)?;
        let merged = waiting == 0 && let_go == 0 && pushed == 1 && fielded == 1;
        let released = !dropped || held == (1, 0);
        println!(
            "{}",
            super::gate(
                "H1",
                name,
                "field rows pushed",
                (1, 1),
                (fielded, fielded),
                &format!(
                    "= 1, {waiting} waiting, {let_go} let go, {pushed} pushed, subscriptions {} then {}, {sent} bytes sent",
                    held.0, held.1
                ),
                merged && released
            )
        );
        pass &= merged && released;
    }
    Ok(pass)
}

/// docs/spec/fields/log.yaml, Unlisted: the row moves to the query's other page while a write of
/// its field waits, the other page's rows landing first or the row's exit from its page.
fn crossed(dir: &Path, exit_first: bool) -> Result<(usize, u64, usize), String> {
    let setup = Setup {
        answers: Answers::Withheld,
        pushes: Pushes::Merged,
        pages: 1,
        split: Some(0),
        ..Setup::default()
    };
    let name = format!("crossed-{exit_first}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    played.split = Some(1);
    let pages = (0..2)
        .map(|at| serde_json::from_str(&played.page_at("notes:get", Some(at))))
        .collect::<Result<Vec<serde_json::Value>, _>>()
        .map_err(|error| error.to_string())?;
    let mut updates = Vec::new();
    if exit_first {
        let exits = played
            .feeds
            .iter()
            .filter(|(_, (request, _))| request["at"].as_u64() == Some(0))
            .map(|(query, (request, _))| (*query, request.clone()))
            .collect::<Vec<_>>();
        for (query, request) in exits {
            let answer = super::driver::fetched(&pages[0], &request)?;
            played.served.repage(&request, pages[0].clone());
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{answer},"logLines":[]}}"#
            ));
        }
    }
    for (query, moved) in played.served.moved()? {
        let mut moved =
            serde_json::from_str::<serde_json::Value>(&moved).map_err(|error| error.to_string())?;
        moved["pages"] = serde_json::Value::Array(pages.clone());
        for span in moved["spans"].as_array_mut().into_iter().flatten() {
            if let Some(span) = span.as_object_mut() {
                span.remove("moved");
            }
        }
        played.served.keep(&moved.to_string());
        updates.push(format!(
            r#"{{"type":"QueryUpdated","queryId":{query},"value":{moved},"logLines":[]}}"#
        ));
    }
    played.transition(&updates);
    played.drain()?;
    played.answers = Answers::Now;
    let updates = std::mem::take(&mut played.withheld)
        .into_iter()
        .map(|query| played.tail(query, false))
        .collect::<Vec<_>>();
    played.transition(&updates);
    played.drain()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, reader.fields().let_go(), played.pushed))
}

fn crossed_gate(dir: &Path) -> Result<bool, String> {
    let (waiting, let_go, pushed) = crossed(dir, false)?;
    let entered = waiting == 0 && let_go == 0 && pushed == 1;
    println!(
        "{}",
        super::gate(
            "H1",
            "crossed: the row enters the query's other page, then leaves its own, a write waiting",
            "fields let go",
            (1, 1),
            (let_go, let_go),
            &format!("= 0, {waiting} waiting, {pushed} pushed"),
            entered
        )
    );
    let (waiting, let_go, pushed) = crossed(dir, true)?;
    let exited = waiting == 0 && let_go == 0 && pushed == 1;
    println!(
        "{}",
        super::gate(
            "H1",
            "crossed: the row leaves its page in the transition the query's other page lands it",
            "fields let go",
            (1, 1),
            (let_go, let_go),
            &format!("= 0, {waiting} waiting, {pushed} pushed"),
            exited
        )
    );
    Ok(entered && exited)
}

/// docs/spec/fields/feeds.yaml, Walked: a page whose run carries none of `n` fields' tails.
fn crowded(dir: &Path, n: usize) -> Result<(usize, u64, usize), String> {
    let setup = Setup {
        answers: Answers::Walked,
        count: n,
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("crowded-{n}"), setup, &["notes:get"])?;
    let first = played.reads;
    for at in 0..n {
        super::lacked::rich(&reader, &format!("m{at}"), &format!("r{at}"), "hellox")?;
    }
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    let waiting = reader
        .fields()
        .followed()
        .map_err(|error| error.to_string())?
        .iter()
        .filter(|follow| follow.unlanded && !follow.landed)
        .count();
    Ok((waiting, reader.fields().let_go(), played.reads - first))
}

fn crowded_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 3;
    let (small, large) = (crowded(dir, N)?, crowded(dir, 10 * N)?);
    println!(
        "H1 crowded: {N} fields, {} waiting, {} let go, {} reads; {} fields, {} waiting, {} let go, {} reads",
        small.0,
        small.1,
        small.2,
        10 * N,
        large.0,
        large.1,
        large.2
    );
    let n = u64::try_from(N).unwrap_or(0);
    let waiting = small.0 == 0 && large.0 == 0 && small.1 == n && large.1 == 10 * n;
    println!(
        "{}",
        super::gate(
            "H1",
            "crowded: fields' writes waiting on a page that carries no tail",
            "writes waiting unlanded",
            (n, 10 * n),
            (small.0, large.0),
            "= 0, every field let go",
            waiting
        )
    );
    let reads = small.2 == large.2;
    println!(
        "{}",
        super::gate(
            "H1",
            "crowded: rows reads to let them go",
            "rows reads",
            (n, 10 * n),
            (small.2, large.2),
            "equal at n and 10n",
            reads
        )
    );
    Ok(waiting && reads)
}

/// docs/spec/fields/feeds.yaml, Unrevoked: `n` followed fields under capabilities on one page,
/// half with writes waiting, every `open` refused in a frame of its own, then the page handing the
/// same capabilities again. Answers the rows reads from the refusals on and the opens the handing
/// sent again; `sealed` instead holds the opens on the wire while the page hands a newer bound and
/// answers the writes made after the refusals, before any page hands again, that wait under a
/// capability.
fn unrevoked(dir: &Path, n: usize, sealed: bool) -> Result<[usize; 3], String> {
    let setup = Setup {
        answers: Answers::Withheld,
        count: n,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(
        dir,
        &format!("unrevoked-{n}-{sealed}"),
        setup,
        &["notes:get"],
    )?;
    for at in (0..n).step_by(2) {
        super::lacked::rich(&reader, &format!("m{at}"), &format!("r{at}"), "hellox")?;
    }
    played.answers = Answers::Refused;
    played.sealing = sealed;
    let (watches, refusals) = (played.watches, played.refusals);
    let withheld = std::mem::take(&mut played.withheld);
    let updates = withheld
        .iter()
        .map(|query| played.tail(*query, true))
        .collect::<Vec<_>>();
    played.transition(&updates);
    played.drain()?;
    if sealed {
        played.bound += 1;
        played.handed()?;
        played.drain()?;
    }
    played.sealing = false;
    for frame in std::mem::take(&mut played.sealed) {
        played.answer(&frame)?;
    }
    if sealed {
        played.deaf = true;
        played.drain()?;
        for at in (0..n).step_by(2) {
            super::lacked::rich(&reader, &format!("w{at}"), &format!("r{at}"), "helloxy")?;
        }
        let capped = reader
            .fields()
            .followed()
            .map_err(|error| error.to_string())?
            .iter()
            .filter(|follow| follow.cap.is_some() && !follow.landed)
            .count();
        let refused = played.refusals - refusals;
        println!("H1 unrevoked {n} sealed: {refused} refused, {capped} waiting under a capability");
        return Ok([0, 0, capped]);
    }
    played.drain()?;
    played.call(
        9,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    let reads = played.watches - watches;
    let refused = played.refusals - refusals;
    let seeds = played.seeds;
    played.call(
        11,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    played.handed()?;
    played.drain()?;
    let again = played.seeds - seeds;
    println!("H1 unrevoked {n}: {refused} refused, {reads} reads, {again} opens again");
    Ok([reads, again, 0])
}

fn unrevoked_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 4;
    let (small, large) = (unrevoked(dir, N, false)?, unrevoked(dir, 10 * N, false)?);
    let (early, late) = (unrevoked(dir, N, true)?, unrevoked(dir, 10 * N, true)?);
    let n = u64::try_from(N).unwrap_or(0);
    let reads = small[0] == large[0];
    println!(
        "{}",
        super::gate(
            "H1",
            "unrevoked: rows reads from the refusals on, one page held",
            "rows reads",
            (n, 10 * n),
            (small[0], large[0]),
            "equal at n and 10n",
            reads
        )
    );
    let again = small[1] + large[1] == 0;
    println!(
        "{}",
        super::gate(
            "H1",
            "unrevoked: opens sent again when the page hands the refused capability",
            "opens",
            (n, 10 * n),
            (small[1], large[1]),
            "= 0",
            again
        )
    );
    let capped = early[2] + late[2] == 0;
    println!(
        "{}",
        super::gate(
            "H1",
            "unrevoked: writes after the refusal waiting under a capability",
            "follows",
            (n, 10 * n),
            (early[2], late[2]),
            "= 0",
            capped
        )
    );
    Ok(reads && again && capped)
}

/// docs/spec/sync/drift.yaml, Rotated
fn rotated(dir: &Path) -> Result<(usize, Ended), String> {
    let (store, mut entropy) = fresh(dir, "rotated", Setup::default())?;
    let setup = Setup {
        answers: Answers::Withheld,
        ..Setup::default()
    };
    let (mut played, reader) = Played::over(store, &mut entropy, setup, &["notes:get"])?;
    written(&mut played, &reader, "m1", "written")?;
    let Played { driver, .. } = played;
    drop(driver.retire());
    let setup = Setup {
        answers: Answers::Refused,
        pushes: Pushes::Unanswered,
        ..Setup::default()
    };
    let (mut played, _) = Played::over(reader, &mut entropy, setup, &["notes:get"])?;
    played.call(3, pull());
    played.drain()?;
    played.call(4, Command::Authenticate { provider: None });
    played.drain()?;
    Ok((played.refusals, played.ended))
}

fn rotated_gate(dir: &Path) -> Result<bool, String> {
    let (refused, ended) = rotated(dir)?;
    let reset = matches!(&ended, Some(Err(why)) if why.contains("reset"));
    println!("H1 rotated: {refused} opens refused, the epoch ended the driver: {reset}");
    let pass = refused == 1 && reset;
    println!(
        "{}",
        super::gate(
            "H1",
            "rotated: a refused capability ends with its epoch",
            "drivers running on",
            (1, 1),
            (usize::from(!pass), usize::from(!pass)),
            "= 0",
            pass
        )
    );
    Ok(pass)
}

#[derive(Clone, Copy)]
enum Record {
    Field(&'static str),
    Plain,
}

struct Copied {
    name: &'static str,
    records: &'static [Record],
    copy: &'static [(i64, Option<&'static str>)],
    refused: &'static [i64],
    stamped: &'static [i64],
    late: Option<(&'static str, Option<&'static str>)>,
    settled: &'static str,
    same: bool,
    then: Then,
}

const COPIES: [Copied; 17] = [
    Copied {
        name: "at its counter",
        records: &[Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, Some("xaT"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "cxaT",
    },
    Copied {
        name: "below a reclaimed row",
        records: &[Record::Plain, Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, Some("xaS")), (2, Some("xaST"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "cxaST",
    },
    Copied {
        name: "no row in the field",
        records: &[Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, None)],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "cxa",
    },
    Copied {
        name: "past the field's own record",
        records: &[Record::Plain, Record::Plain, Record::Field("xab")],
        copy: &[(1, Some("xaS")), (2, Some("xaST"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "xaSTb",
    },
    Copied {
        name: "under a reclaimed row",
        records: &[Record::Plain, Record::Field("xab")],
        copy: &[(1, Some("xaS")), (2, None)],
        refused: &[],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "xaS",
    },
    Copied {
        name: "below a refused row",
        records: &[Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, Some("xaT"))],
        refused: &[2],
        stamped: &[],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "xaT",
    },
    Copied {
        name: "below a refused row, a later record merged",
        records: &[Record::Field("xab"), Record::Field("cxab")],
        copy: &[(1, Some("xaT"))],
        refused: &[2],
        stamped: &[],
        late: Some(("cxaT", None)),
        same: false,
        then: Then::Nothing,
        settled: "cxaT",
    },
    Copied {
        name: "under a receipt",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("xabcd"),
        ],
        copy: &[(1, Some(""))],
        refused: &[],
        stamped: &[2],
        late: None,
        same: false,
        then: Then::Nothing,
        settled: "xabcd",
    },
    Copied {
        name: "under a receipt, a later record acked",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("xabcd"),
        ],
        copy: &[(1, Some(""))],
        refused: &[],
        stamped: &[2],
        late: Some(("cxabcd", Some(""))),
        same: false,
        then: Then::Nothing,
        settled: "cxabcd",
    },
    Copied {
        name: "under a receipt, a later record reclaimed",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("xabcd"),
        ],
        copy: &[(1, Some(""))],
        refused: &[],
        stamped: &[2],
        late: Some(("cxabcd", Some("xabcdL"))),
        same: false,
        then: Then::Nothing,
        settled: "xabcdL",
    },
    Copied {
        name: "at its counter, the copy minting its ids, a moved record naming them",
        records: &[Record::Field("xab"), Record::Field("xabc")],
        copy: &[(1, Some("xaT"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Nothing,
        settled: "xaTc",
    },
    Copied {
        name: "at its counter, the copy minting its ids, a moved record deleting across its inserts",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("xabcd"),
            Record::Field("x"),
        ],
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Nothing,
        settled: "xUTV",
    },
    Copied {
        name: "deleting across its inserts, then typed while the moved records wait",
        records: DELETING,
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Typed,
        settled: "xUTVW",
    },
    Copied {
        name: "deleting across its inserts, the second moved record refused",
        records: DELETING,
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Refused,
        settled: "xaUTdV",
    },
    Copied {
        name: "deleting across its inserts, a third writer's rows carried",
        records: DELETING,
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Third,
        settled: "xUTVQQQ",
    },
    Copied {
        name: "moved before the copy's ids, typed, the second moved record and the typed one refused",
        records: &[
            Record::Field("xab"),
            Record::Field("xabc"),
            Record::Field("Pxabc"),
            Record::Field("QPxabc"),
        ],
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Shadowed,
        settled: "PxaUTV",
    },
    Copied {
        name: "deleting across its inserts, a live twin's carried row naming a moved one",
        records: DELETING,
        copy: &[(1, Some("xaU")), (2, Some("xaUTV"))],
        refused: &[],
        stamped: &[],
        late: None,
        same: true,
        then: Then::Twin,
        settled: "xUTVL",
    },
];

const DELETING: &[Record] = &[
    Record::Field("xab"),
    Record::Field("xabc"),
    Record::Field("xabcd"),
    Record::Field("x"),
];

/// docs/spec/sync/reclaim.yaml, Reclaimed, Rotate, Wait
fn copied(
    dir: &Path,
    (index, case): (usize, &Copied),
    awake: bool,
    early: bool,
) -> Result<(Compared, Option<u64>, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let name = format!("copied-{index}-{awake}-{early}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    played.calls = Some(Calls {
        early,
        ..Calls::default()
    });
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    if !awake {
        played.scoped(5, leave("notes:get"))?;
    }
    if let Some(calls) = played.calls.as_mut() {
        calls.reclaims = case.copy.iter().copied().collect();
        calls.refused = case.refused.iter().copied().collect();
        calls.stamped = case.stamped.iter().copied().collect();
        calls.same = case.same;
        calls.then = case.then;
    }
    for (at, record) in case.records.iter().enumerate() {
        let id = format!("m{}", at + 1);
        match record {
            Record::Field(value) => super::lacked::rich(&reader, &id, ROW, value)?,
            Record::Plain => super::lacked::plain(&reader, &id, ROW)?,
        }
    }
    played.scoped(7, pull())?;
    if early {
        if !awake {
            played.scoped(9, scope(&["notes:get"], &[]))?;
        }
        played.tails()?;
        played.answered()?;
    }
    played.scoped(11, pull())?;
    played.scoped(13, pull())?;
    if matches!(case.then, Then::Typed | Then::Shadowed) {
        let Some(seen) = shown(&reader)?.as_ref().map(text) else {
            return Err("no body is shown".to_owned());
        };
        super::lacked::rich(&reader, "m5", ROW, &format!("{seen}W"))?;
        played.scoped(23, pull())?;
        played.later()?;
        played.scoped(25, pull())?;
    }
    if let Some((value, copy)) = case.late {
        if let Some(calls) = played.calls.as_mut() {
            calls.late = copy.map(|copy| ("m9", Some(copy)));
        }
        super::lacked::rich(&reader, "m9", ROW, value)?;
        played.scoped(17, pull())?;
        played.scoped(19, pull())?;
        played.answered()?;
        played.scoped(21, pull())?;
    }
    if !early && !awake {
        played.scoped(15, scope(&["notes:get"], &[]))?;
    }
    played.tails()?;
    if case.then == Then::Shadowed {
        played.later()?;
        played.scoped(27, pull())?;
        played.tails()?;
    }
    reader.fields().forget();
    played.other(&format!("{}Z", case.settled))?;
    played.tails()?;
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    let shown = match image {
        Some(Value::Object(row)) => row.get("body").cloned(),
        _ => None,
    };
    let unstated = played.calls.as_ref().map_or_default(|calls| calls.unstated);
    let moved = played.calls.as_ref().and_then(|calls| calls.moved);
    let current = reader
        .fields()
        .writer()
        .map_err(|error| error.to_string())?;
    let spends = reader
        .fields()
        .spent(&("notes".to_owned(), ROW.to_owned(), "body".to_owned()))
        .map_err(|error| error.to_string())?;
    let spent = spends
        .iter()
        .filter(|(writer, _)| Some(*writer) != current)
        .count();
    Ok((
        (shown, played.rendered(), unstated, played.ended),
        moved,
        spent,
    ))
}

/// docs/spec/sync/reclaim.yaml, Rotate, Cost
fn answered(dir: &Path, n: usize, then: Then) -> Result<(Compared, Counted), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let chained = then == Then::Chained;
    let crowded = then == Then::Crowded;
    let name = format!("answered-{n}-{chained}-{crowded}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    played.calls = Some(Calls {
        same: true,
        then,
        ..Calls::default()
    });
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    played.scoped(5, leave("notes:get"))?;
    if let Some(calls) = played.calls.as_mut() {
        calls.reclaims = (1..=n)
            .map(|at| {
                let copy: &'static str =
                    Box::leak(format!("xa{}", "T".repeat(at)).into_boxed_str());
                (i64::try_from(at).unwrap_or(i64::MAX), Some(copy))
            })
            .collect();
    }
    let mut value = String::from("xa");
    for at in 1..=2 * n {
        value.push(if at <= n { 'b' } else { 'c' });
        super::lacked::rich(&reader, &format!("m{at}"), ROW, &value)?;
    }
    let operations = || reader.maintenance().counters().operations;
    let before = (
        reader.fields().replayed(),
        reader.fields().retried(),
        operations(),
        reader.fields().walked(),
    );
    played.scoped(7, pull())?;
    played.scoped(11, pull())?;
    played.scoped(13, pull())?;
    played.scoped(15, scope(&["notes:get"], &[]))?;
    played.tails()?;
    reader.fields().forget();
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    let shown = match image {
        Some(Value::Object(row)) => row.get("body").cloned(),
        _ => None,
    };
    let entries = played.entries();
    let unstated = played.calls.as_ref().map_or_default(|calls| calls.unstated);
    Ok((
        (shown, played.rendered(), unstated, played.ended),
        (
            reader.fields().replayed() - before.0,
            reader.fields().retried() - before.1,
            operations() - before.2,
            reader.fields().walked() - before.3,
            entries,
        ),
    ))
}

#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
fn answered_gate(dir: &Path) -> Result<bool, String> {
    let (
        ((small, small_log, _, small_ended), (replayed, retried, at, _, _)),
        ((large, large_log, _, large_ended), (replayed_m, retried_m, at_m, _, _)),
    ) = (
        answered(dir, 4, Then::Nothing)?,
        answered(dir, 40, Then::Nothing)?,
    );
    println!(
        "H1 answered: {replayed} and {replayed_m} rows replayed, {retried} and {retried_m} parked rows retried, {at} and {at_m} store operations ({} and {} per moved answer) at 4 and 40 records, shown {small:?} and {large:?}, ended {small_ended:?} and {large_ended:?}",
        at / 4,
        at_m / 40
    );
    let same = small.is_some()
        && small.as_ref() == small_log.as_ref().ok()
        && large.is_some()
        && large.as_ref() == large_log.as_ref().ok();
    let linear = |at: u64, at_m: u64| at_m <= 10 * at.max(1);
    let pass = same
        && small_ended.is_none()
        && large_ended.is_none()
        && linear(replayed, replayed_m)
        && linear(retried, retried_m)
        && linear(at, at_m);
    println!(
        "{}",
        super::gate(
            "H1",
            "answered: a copy's rows below the rows moved past them, asleep",
            "store operations",
            (4, 40),
            (at, at_m),
            "<= 10x, rows replayed and parked rows retried <= 10x, the log rendered, no driver ended",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/sync/reclaim.yaml, Copies, Cost: each moved row's bound names the copy's row naming
/// the moved row before it, a chain as deep as the rows moved.
#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
fn chained_gate(dir: &Path) -> Result<bool, String> {
    let (
        ((small, small_log, _, small_ended), (replayed, retried, _, _, _)),
        ((large, large_log, _, large_ended), (replayed_m, retried_m, _, _, _)),
    ) = (
        answered(dir, 4, Then::Chained)?,
        answered(dir, 40, Then::Chained)?,
    );
    println!(
        "H1 chained: {replayed} and {replayed_m} rows replayed, {retried} and {retried_m} parked rows retried at 4 and 40 records, shown {small:?} and {large:?}, ended {small_ended:?} and {large_ended:?}"
    );
    let same = small.is_some()
        && small.as_ref() == small_log.as_ref().ok()
        && large.is_some()
        && large.as_ref() == large_log.as_ref().ok();
    let linear = |at: u64, at_m: u64| at_m <= 10 * at.max(1);
    let pass = same
        && small_ended.is_none()
        && large_ended.is_none()
        && linear(replayed, replayed_m)
        && linear(retried, retried_m);
    println!(
        "{}",
        super::gate(
            "H1",
            "chained: a live copy's row between each two moved rows, naming the first",
            "parked rows retried",
            (4, 40),
            (retried, retried_m),
            "<= 10x, rows replayed <= 10x, the log rendered, no driver ended",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/sync/reclaim.yaml, Cost: the chain with a writer of its own beside each copy row,
/// each parked on its own counter of a writer whose rows fold one at a time.
#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
fn parked_gate(dir: &Path) -> Result<bool, String> {
    let (
        ((small, small_log, _, small_ended), (replayed, retried, _, walked, named)),
        ((large, large_log, _, large_ended), (replayed_m, retried_m, _, walked_m, named_m)),
    ) = (
        answered(dir, 4, Then::Crowded)?,
        answered(dir, 40, Then::Crowded)?,
    );
    println!(
        "H1 parked: {replayed} and {replayed_m} rows replayed, {retried} and {retried_m} parked rows retried of {named} and {named_m} counters the log's rows name, {walked} and {walked_m} waits walked at 4 and 40 records, shown {small:?} and {large:?}, ended {small_ended:?} and {large_ended:?}"
    );
    let same = small.is_some()
        && small.as_ref() == small_log.as_ref().ok()
        && large.is_some()
        && large.as_ref() == large_log.as_ref().ok();
    let linear = |at: u64, at_m: u64| at_m <= 10 * at.max(1);
    let pass = same
        && small_ended.is_none()
        && large_ended.is_none()
        && linear(replayed, replayed_m)
        && u64::try_from(named).is_ok_and(|named| retried <= named)
        && u64::try_from(named_m).is_ok_and(|named| retried_m <= named)
        && linear(walked, walked_m);
    println!(
        "{}",
        super::gate(
            "H1",
            "parked: a writer of its own beside each live copy's row, parked on the chain",
            "waits walked",
            (4, 40),
            (walked, walked_m),
            "<= 10x, rows replayed <= 10x, parked rows retried <= the counters the log names, the log rendered, no driver ended",
            pass
        )
    );
    Ok(pass)
}

fn shown(reader: &EmbeddedStore) -> Result<Option<Value>, String> {
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    Ok(match image {
        Some(Value::Object(row)) => row.get("body").cloned(),
        _ => None,
    })
}

/// docs/spec/sync/reclaim.yaml, Ahead
fn ahead(dir: &Path, busy: bool) -> Result<Compared, String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let name = format!("copied-ahead-{busy}");
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:get"])?;
    played.calls = Some(Calls {
        early: busy,
        ..Calls::default()
    });
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    let writer = played
        .calls
        .as_ref()
        .and_then(|calls| calls.writer)
        .ok_or("no batch named a writer")?;
    if busy {
        if let Some(calls) = played.calls.as_mut() {
            calls.reclaims.insert(1, None);
        }
        super::lacked::rich(&reader, "m1", ROW, "xab")?;
        played.scoped(7, pull())?;
    }
    let spent = played
        .calls
        .as_ref()
        .map_or_else(Vec::new, |calls| calls.spent.clone());
    let counter = if busy { 3 } else { 2 };
    played.copied(writer, counter, ("xaT", 500 + counter * 8), &spent)?;
    played.tails()?;
    let Some(seen) = shown(&reader)?.as_ref().map(text) else {
        return Err("no body is shown".to_owned());
    };
    super::lacked::rich(&reader, "m2", ROW, &format!("c{seen}"))?;
    played.scoped(9, pull())?;
    played.answered()?;
    played.scoped(11, pull())?;
    played.scoped(13, pull())?;
    played.tails()?;
    let unstated = played.calls.as_ref().map_or_default(|calls| calls.unstated);
    Ok((shown(&reader)?, played.rendered(), unstated, played.ended))
}

/// docs/spec/storage/fields/cost.md, Resident
fn stands(dir: &Path) -> Result<(usize, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "stands", setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    let reading = reader.fields().reads();
    played.scoped(5, leave("notes:get"))?;
    Ok((reading, reader.fields().reads()))
}

/// docs/spec/mutations/online.yaml, Barrier; docs/spec/sync/reclaim.yaml, Rotate
fn retired(dir: &Path) -> Result<[usize; 6], String> {
    let setup = Setup {
        pages: 1,
        reach: Some(1),
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "retired", setup, &["notes:get"])?;
    played.calls = Some(Calls {
        reclaims: BTreeMap::from([(2, None)]),
        ..Calls::default()
    });
    written(&mut played, &reader, "m0", "xa")?;
    let before = played.settlements;
    super::lacked::rich(&reader, "m1", ROW, "xab")?;
    super::lacked::plain(&reader, "m2", ROW)?;
    played.scoped(7, pull())?;
    played.scoped(9, pull())?;
    super::lacked::plain(&reader, "m3", ROW)?;
    played.scoped(11, pull())?;
    played.scoped(13, pull())?;
    played.tails()?;
    let writers = played.calls.as_ref().map_or_default(|calls| {
        calls
            .replicas
            .iter()
            .map(|(writer, _)| writer)
            .collect::<BTreeSet<_>>()
            .len()
    });
    let (read, owed) = (played.rereads, played.settlements);
    played.bounded()?;
    played.tails()?;
    Ok([
        before,
        writers,
        read,
        owed,
        played.rereads - read,
        played.settlements,
    ])
}

struct Asleep {
    left: usize,
    calls: usize,
    followed: usize,
    fresh: bool,
    moved: usize,
    shown: Option<Value>,
    log: Result<Value, String>,
    ended: Ended,
}

/// docs/spec/sync/push.yaml, Serial and Settles; docs/spec/sync/reclaim.yaml, Rotate
fn asleep(dir: &Path) -> Result<Asleep, String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "asleep", setup, &["notes:get"])?;
    played.scoped(3, leave("notes:get"))?;
    let left = played.followed();
    played.calls = Some(Calls {
        reclaims: BTreeMap::from([(1, None)]),
        ..Calls::default()
    });
    super::lacked::rich(&reader, "m1", ROW, "xa")?;
    played.scoped(5, pull())?;
    super::lacked::rich(&reader, "m2", ROW, "xab")?;
    super::lacked::rich(&reader, "m3", ROW, "cxab")?;
    played.scoped(7, pull())?;
    played.scoped(9, pull())?;
    let followed = played.followed();
    let replicas = played
        .calls
        .as_ref()
        .map_or_else(Vec::new, |calls| calls.replicas.clone());
    played.scoped(11, scope(&["notes:get"], &[]))?;
    played.tails()?;
    let image = reader
        .doc()
        .image("notes", ROW)
        .map_err(|error| error.to_string())?;
    let shown = match image {
        Some(Value::Object(row)) => row.get("body").cloned(),
        _ => None,
    };
    let first = replicas.first().map(|(writer, _)| *writer);
    let (fresh, moved) = replicas.last().map_or((false, 0), |(writer, moved)| {
        (Some(*writer) != first, *moved)
    });
    Ok(Asleep {
        left,
        calls: replicas.len(),
        followed,
        fresh,
        moved,
        shown,
        log: played.rendered(),
        ended: played.ended,
    })
}

#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
fn rotations_gate(dir: &Path) -> Result<bool, String> {
    let [before, writers, read, owed, later, landed] = retired(dir)?;
    let played = asleep(dir)?;
    let same = played.shown.as_ref() == played.log.as_ref().ok();
    println!(
        "H1 retired: {before} owed before, {writers} writers, {read} page reads once rotated, {owed} owed after it, {later} page reads once bounded again, {landed} owed once bounded again; asleep: {} feed reads once left, {} calls while its entry waited, {} feed reads through them, fresh writer {}, {} moved, shown {:?}, the log renders {:?}, ended {:?}",
        played.left,
        played.calls,
        played.followed,
        played.fresh,
        played.moved,
        played.shown,
        played.log,
        played.ended
    );
    let mut held = true;
    for (name, measured, expected) in [
        ("retired: answered, its rows unbrought: owed", before, 1),
        ("retired: the store rotated", writers, 2),
        ("retired: rotated: no page read again", read, 0),
        ("retired: rotated, its rows unbrought: still owed", owed, 1),
        ("retired: bounded again: no page read again", later, 0),
        ("retired: its rows brought: idle", landed, 0),
        ("asleep: left, feeds followed", played.left, 0),
        (
            "asleep: rotated under its entry, feeds followed",
            played.followed,
            0,
        ),
        ("asleep: calls past an outstanding entry", played.calls, 3),
        ("asleep: records the fresh writer carried", played.moved, 1),
        (
            "asleep: calls under the retired writer",
            usize::from(!played.fresh),
            0,
        ),
        (
            "asleep: held again, the row against the log",
            usize::from(!same),
            0,
        ),
        (
            "asleep: the driver ended",
            usize::from(played.ended.is_some()),
            0,
        ),
    ] {
        let pass = measured == expected;
        println!(
            "{}",
            super::gate(
                "H1",
                name,
                "counted",
                (1, 1),
                (measured, measured),
                &format!("= {expected}"),
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

#[expect(clippy::use_debug, reason = "a red gate prints what it compared")]
fn copied_gate(dir: &Path) -> Result<bool, String> {
    let (reading, left) = stands(dir)?;
    println!("H1 feed reads the store holds: {reading} standing, {left} once it ended");
    let mut held = (reading, left) == (1, 0);
    for busy in [false, true] {
        let name = format!(
            "copy's row ahead, {}",
            if busy { "a push out" } else { "no push out" }
        );
        let (shown, log, unstated, ended) = ahead(dir, busy)?;
        let wanted = rich("cxaT");
        let same = shown.as_ref() == Some(&wanted) && log.as_ref().ok() == Some(&wanted);
        println!(
            "H1 {name}: shown {shown:?}, the log renders {log:?}, {unstated} unstated, ended {ended:?}"
        );
        held &= same && unstated == 0 && ended.is_none();
    }
    for (index, case) in COPIES.iter().enumerate() {
        for (awake, early) in [(true, false), (false, false), (true, true), (false, true)] {
            let ((shown, log, unstated, ended), moved, spent) =
                copied(dir, (index, case), awake, early)?;
            let fresh = case.late.is_some_and(|(_, copy)| copy.is_none());
            let receipt = case.stamped.iter().max().map_or_default(|at| {
                let named = moved.unwrap_or(0);
                usize::from(named <= u64::try_from(*at).unwrap_or(0))
            });
            let name = format!(
                "copy's row {}: {}, feed {} rotation",
                case.name,
                if awake { "awake" } else { "asleep" },
                if early { "before" } else { "after" }
            );
            let wanted = rich(&format!("{}Z", case.settled));
            let same = shown.as_ref() == Some(&wanted) && log.as_ref().ok() == Some(&wanted);
            println!(
                "H1 {name}: shown {shown:?}, the log renders {log:?}, {unstated} unstated, ended {ended:?}, a moved row names its first writer through {moved:?}, {spent} spends held"
            );
            let mut lines = vec![
                ("the row against the log", usize::from(!same), 0),
                ("a moved row naming less than its receipt", receipt, 0),
                ("frontiers naming no row", unstated, 0),
                ("the driver ended", usize::from(ended.is_some()), 0),
            ];
            if fresh {
                lines.push(("spends held once the fresh writer's row passed", spent, 0));
            }
            for (what, measured, expected) in lines {
                let pass = measured == expected;
                println!(
                    "{}",
                    super::gate(
                        "H1",
                        &format!("{name}: {what}"),
                        "counted",
                        (1, 1),
                        (measured, measured),
                        &format!("= {expected}"),
                        pass
                    )
                );
                held &= pass;
            }
        }
    }
    Ok(held)
}

/// docs/spec/fields/feeds.yaml, Tail
fn frontier(dir: &Path, n: u64) -> Result<u64, String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("frontier-{n}"), setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    for counter in 1..=n {
        played.other_at("y", counter)?;
        played.tails()?;
    }
    super::lacked::rich(&reader, "m1", ROW, "xab")?;
    played.scoped(7, pull())?;
    played.tails()?;
    played
        .calls
        .as_ref()
        .and_then(|calls| calls.others.last().copied())
        .ok_or_else(|| "no record named the second writer".to_owned())
}

fn frontier_gate(dir: &Path) -> Result<bool, String> {
    const N: u64 = 8;
    let (small, large) = (frontier(dir, N)?, frontier(dir, 10 * N)?);
    let pass = small == N && large == 10 * N;
    println!(
        "{}",
        super::gate(
            "H1",
            "frontier: another writer's counter a record names",
            "behind that writer's last row, with none in flight",
            (N, 10 * N),
            (N - small.min(N), 10 * N - large.min(10 * N)),
            "= 0",
            pass
        )
    );
    Ok(pass)
}

/// docs/spec/fields/feeds.yaml, Walked
fn walked(dir: &Path) -> Result<[usize; 5], String> {
    let setup = Setup {
        pages: 1,
        answers: Answers::Walked,
        pushes: Pushes::Merged,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "walked", setup, &["notes:get"])?;
    let value = format!("{}y", played.body());
    written(&mut played, &reader, "m1", &value)?;
    let first = played.reads;
    played.tails()?;
    let stood = played.reads - first;
    let value = format!("{value}z");
    written(&mut played, &reader, "m2", &value)?;
    let landed = played.reads - first - stood;
    Ok([
        first,
        stood,
        landed,
        played.pushed,
        usize::from(read(&reader)? == "readable"),
    ])
}

fn walked_gate(dir: &Path) -> Result<bool, String> {
    let [first, stood, landed, pushed, readable] = walked(dir)?;
    println!(
        "H1 walked: {first} reads to the first answer, {stood} once it answered more unread, {landed} once a device write landed, {pushed} writes pushed, the row readable {readable}"
    );
    let mut held = true;
    for (name, measured, expected, pass) in [
        (
            "walked: reads once the field answered more unread",
            stood,
            "<= 1",
            stood <= 1,
        ),
        (
            "walked: reads once a device write landed",
            landed,
            "<= 1",
            landed <= 1,
        ),
        (
            "walked: the row reads its value",
            readable,
            "= 1",
            readable == 1,
        ),
        (
            "walked: both device writes pushed",
            pushed,
            "= 2",
            pushed == 2,
        ),
    ] {
        println!(
            "{}",
            super::gate(
                "H1",
                name,
                "rows reads",
                (1, 1),
                (measured, measured),
                expected,
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

/// docs/spec/fields/feeds.yaml, Tail
fn overlap(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("overlap-{n}"), setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    let place = ("notes".to_owned(), ROW.to_owned(), "body".to_owned());
    let cursor = |reader: &EmbeddedStore| -> Result<i64, String> {
        Ok(reader
            .fields()
            .followed()
            .map_err(|error| error.to_string())?
            .iter()
            .find(|follow| {
                (&follow.table, &follow.row, &follow.field) == (&place.0, &place.1, &place.2)
            })
            .and_then(|follow| follow.cursor)
            .map_or_default(|cursor| cursor.ts))
    };
    let before = cursor(&reader)?;
    let mut carried = 0;
    for counter in 1..=n {
        played.other_at("y", u64::try_from(counter).unwrap_or(0))?;
        let updates: Vec<String> = played
            .feeds
            .keys()
            .map(|query| played.tail(*query, true))
            .collect();
        carried += 2 * updates
            .iter()
            .map(|update| update.matches(r#"{"row":"#).count())
            .sum::<usize>();
        played.transition(&updates);
        played.transition(&updates);
        played.drain()?;
    }
    let moved = usize::try_from(cursor(&reader)? - before).unwrap_or(0);
    Ok((carried, moved))
}

/// docs/spec/fields/feeds.yaml, Tail: another device's edits, each rerunning the page's watch,
/// whose tail reads from the cursor the watch names to the log's end.
fn reran(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &format!("reran-{n}"), setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    played.whole = true;
    let place = ("notes".to_owned(), ROW.to_owned(), "body".to_owned());
    let cursor = |reader: &EmbeddedStore| -> Result<i64, String> {
        Ok(reader
            .fields()
            .followed()
            .map_err(|error| error.to_string())?
            .iter()
            .find(|follow| {
                (&follow.table, &follow.row, &follow.field) == (&place.0, &place.1, &place.2)
            })
            .and_then(|follow| follow.cursor)
            .map_or_default(|cursor| cursor.ts))
    };
    let before = cursor(&reader)?;
    let reads = played.reads;
    let mut carried = 0;
    for counter in 1..=n {
        played.other_at("y", u64::try_from(counter).unwrap_or(0))?;
        let updates: Vec<String> = played
            .feeds
            .keys()
            .map(|query| played.tail(*query, true))
            .collect();
        carried += updates
            .iter()
            .map(|update| update.matches(r#"{"row":"#).count())
            .sum::<usize>();
        played.transition(&updates);
        played.drain()?;
    }
    let moved = usize::try_from(cursor(&reader)? - before).unwrap_or(0);
    Ok((carried, moved, played.reads - reads))
}

/// docs/spec/fields/feeds.yaml, Tail: edits whose rerun answer moves the row and its tail; the
/// reads subscribed after, and how many named the cursor of the read before them.
fn subscribed(dir: &Path, n: usize) -> Result<(usize, usize, usize), String> {
    let setup = Setup {
        pages: 1,
        ..Setup::default()
    };
    let (mut played, reader) =
        Played::open(dir, &format!("subscribed-{n}"), setup, &["notes:get"])?;
    played.calls = Some(Calls::default());
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    let (watches, asked) = (played.watches, played.follows.len());
    let mut answered = 0;
    for counter in 1..=n {
        answered += played.moving("y", u64::try_from(counter).unwrap_or(0))?;
        played.drain()?;
    }
    let repeated = played.follows[asked.saturating_sub(1)..]
        .windows(2)
        .filter(|pair| pair[0] == pair[1])
        .count();
    Ok((played.watches - watches, answered, repeated))
}

/// docs/spec/sync/pages.yaml, Untaken: an answer moving the row and its tail read before a delete
/// settled since, its entry left before the page is read again and entered once more: the rows
/// reads after it, whether its page is watched, and whether a result is still held as unwritten.
fn untaken(dir: &Path) -> Result<(usize, bool, bool), String> {
    let setup = Setup {
        pages: 1,
        count: 2,
        pushes: Pushes::Merged,
        hosted: true,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "untaken", setup, &["notes:get"])?;
    written(&mut played, &reader, "m0", "xa")?;
    played.tails()?;
    super::lacked::plain(&reader, "m1", ROW)?;
    played.deleting.clone_from(&played.hosted);
    played.call(
        11,
        Command::Pull {
            local_progress: true,
        },
    );
    played.drain()?;
    played.transition(&[]);
    played.drain()?;
    played.moving("z", 1)?;
    played.hosted = None;
    let watches = played.watches;
    played.call(20, leave("notes:get"));
    played.drain()?;
    played.scoped(22, scope(&["notes:get"], &[]))?;
    let stall = played.driver.stall();
    Ok((
        played.watches - watches,
        stall.contains(" watched=true") && !stall.contains("unwatched=true"),
        stall.contains("fresh=true"),
    ))
}

fn subscribed_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 8;
    let (small, large) = (subscribed(dir, N)?, subscribed(dir, 10 * N)?);
    let (entered, watched, unwritten) = untaken(dir)?;
    println!(
        "H1 subscribed: {} answers, {} rows reads subscribed, {} naming the cursor before them; {} answers, {}, {}; an untaken answer left and entered again: {entered} rows reads, watched {watched}, a result held unwritten {unwritten}",
        small.1, small.0, small.2, large.1, large.0, large.2
    );
    let pass = small.0 == small.1
        && large.0 == large.1
        && small.2 == 0
        && large.2 == 0
        && watched
        && !unwritten;
    println!(
        "{}",
        super::gate(
            "H1",
            "subscribed: rows reads an answer moving its row and tail",
            "rows reads",
            (
                u64::try_from(small.1).unwrap_or(0),
                u64::try_from(large.1).unwrap_or(0)
            ),
            (small.0, large.0),
            "= 1 an answer, none naming the cursor it replaces; an untaken page entered again watched",
            pass
        )
    );
    Ok(pass)
}

fn reran_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 8;
    let (small, large) = (reran(dir, N)?, reran(dir, 10 * N)?);
    println!(
        "H1 reran: {N} edits, {} rows carried, {} filed, {} watches; {} edits, {} rows carried, {} filed, {} watches",
        small.0,
        small.1,
        small.2,
        10 * N,
        large.0,
        large.1,
        large.2
    );
    let carried = small.1 == N && large.1 == 10 * N && small.0 * large.1 == large.0 * small.1;
    println!(
        "{}",
        super::gate(
            "H1",
            "reran: rows a rerun's tail carried a row filed",
            "rows carried over rows filed",
            (
                u64::try_from(N).unwrap_or(0),
                u64::try_from(10 * N).unwrap_or(0)
            ),
            (small.0 / small.1.max(1), large.0 / large.1.max(1)),
            "equal at n and 10n, every row filed",
            carried
        )
    );
    let churn = small.2 <= N && large.2 <= 10 * N;
    println!(
        "{}",
        super::gate(
            "H1",
            "reran: watches an edit",
            "rows reads",
            (
                u64::try_from(N).unwrap_or(0),
                u64::try_from(10 * N).unwrap_or(0)
            ),
            (small.2, large.2),
            "<= 1 an edit",
            churn
        )
    );
    Ok(carried && churn)
}

fn overlap_gate(dir: &Path) -> Result<bool, String> {
    const N: usize = 8;
    let (small, large) = (overlap(dir, N)?, overlap(dir, 10 * N)?);
    println!(
        "H1 overlap: {N} rows, {} carried, {} filed; {} rows, {} carried, {} filed",
        small.0,
        small.1,
        10 * N,
        large.0,
        large.1
    );
    let pass = small.1 == N && large.1 == 10 * N && small.0 * large.1 == large.0 * small.1;
    println!(
        "{}",
        super::gate(
            "H1",
            "overlap: rows the tails carried a row filed",
            "rows carried over rows filed, each answer given twice",
            (
                u64::try_from(N).unwrap_or(0),
                u64::try_from(10 * N).unwrap_or(0)
            ),
            (small.0 / small.1.max(1), large.0 / large.1.max(1)),
            "equal at n and 10n, every row filed",
            pass
        )
    );
    Ok(pass)
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let mut held = frontier_gate(dir)?;
    held &= overlap_gate(dir)?;
    held &= reran_gate(dir)?;
    held &= subscribed_gate(dir)?;
    held &= walked_gate(dir)?;
    held &= copied_gate(dir)?;
    held &= answered_gate(dir)?;
    held &= chained_gate(dir)? & parked_gate(dir)?;
    held &= rotations_gate(dir)?;
    held &= paged_gate(dir)?;
    held &= opens_gate(dir)?;
    held &= unanswered_gate(dir)? & past_gate(dir)?;
    held &= resubscribed_gate(dir)? & crowded_gate(dir)? & lingered_gate(dir)?;
    held &= unlisted_gate(dir)?
        & crossed_gate(dir)?
        & identified_gate(dir)?
        & plain_gate(dir)?
        & moved_gate(dir)?
        & away_gate(dir)?
        & plain_away_gate(dir)?;
    held &= rotated_gate(dir)? & unrevoked_gate(dir)?;
    let ([manifest, opened, closed, reopened], [landed, again], whole) = reopen(dir)?;
    println!(
        "H1 reopened field: {manifest}, {opened}, {closed}, {reopened}; first landing named the row {landed}, the second {again}, {whole} rows moved whole"
    );
    for (name, answer, expected) in [
        ("reopened field: lacked by the list", manifest, "pending"),
        ("reopened field: opened", opened, "readable"),
        ("reopened field: closed", closed, "readable"),
        ("reopened field: opened again", reopened, "readable"),
    ] {
        let pass = answer == expected;
        println!(
            "{}",
            super::gate(
                "H1",
                name,
                &format!("store read ({answer})"),
                (1, 1),
                (u8::from(pass), u8::from(pass)),
                &format!("= {expected}"),
                pass
            )
        );
        held &= pass;
    }
    println!(
        "{}",
        super::gate(
            "H1",
            "reopened field: its row answered",
            "turns naming the row",
            (1, 1),
            (u8::from(landed), u8::from(landed)),
            ">= 1",
            landed
        )
    );
    held &= landed;
    println!(
        "{}",
        super::gate(
            "H1",
            "reopened field: the page held again names no row",
            "turns naming the row",
            (1, 1),
            (u8::from(again), u8::from(again)),
            "= 0",
            !again
        )
    );
    held &= !again;
    held &= starts(dir, whole)?;
    held &= landings(dir)?;
    held &= relocated(dir)?;
    Ok(held)
}

fn relocated(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let (ended, manifest) = moved(dir)?;
    let closed = matches!(ended, Some(Ok(())));
    for (name, unit, shown, expected, pass) in [
        (
            "moved store: field a manifest before",
            "store read pending",
            u8::from(manifest == "pending"),
            "= 1",
            manifest == "pending",
        ),
        (
            "moved store: session ends closed",
            "failed ends",
            u8::from(!closed),
            "= 0",
            closed,
        ),
    ] {
        if let (false, Some(Err(why))) = (pass, &ended) {
            println!("{name}: the driver ended: {why}");
        }
        println!(
            "{}",
            super::gate("H3", name, unit, (1, 1), (shown, shown), expected, pass)
        );
        held &= pass;
    }
    Ok(held)
}

fn starts(dir: &Path, reopened: usize) -> Result<bool, String> {
    let mut held = reopened == 0;
    println!(
        "{}",
        super::gate(
            "H1",
            "reopened field: its row not moved whole",
            "rows moved whole",
            (1, 1),
            (reopened, reopened),
            "= 0",
            held
        )
    );
    let (moved, by_field) = started(dir)?;
    println!("H5 started field: {moved} whole, {by_field} by the field");
    let pass = moved >= 1;
    println!(
        "{}",
        super::gate(
            "H5",
            "started field: row moved whole",
            "rows moved whole",
            (1, 1),
            (moved, moved),
            ">= 1",
            pass
        )
    );
    held &= pass;
    held &= lagged_gate(dir)?;
    held &= sealed_gate(dir)?;
    Ok(held)
}

fn lagged_gate(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let [pushed, answered, landed] = lagged(dir)?;
    let [one, owed, naming, before, read, known, stuck] = unmoved(dir, "unmoved", false)?;
    let [two, undone_owed, _, _, undone_read, _, undone] = unmoved(dir, "undone", true)?;
    let [moved_read, moved] = changed(dir)?;
    let [flip_read, flip_owed, flips] = flipped(dir)?;
    let [left, back, attached] = attached(dir)?;
    println!(
        "H7 lagged: {pushed} pushed, {answered} owed once answered, {landed} once the feed brought its row; unmoved: {one} pushed, {owed} owed, {naming} feed naming its writer, {read} page read again naming {known} bytes of fingerprints, {stuck} owed once its row came; undone: {two} pushed, {undone_read} read, {undone} owed; moved: {moved_read} read, {moved} owed; flipped: {flip_read} read, {flip_owed} owed, {flips} kept; attached: {left} owed left, {back} back, {attached} landed"
    );
    for (name, shown, expected) in [
        ("lagged: the record goes", pushed, 1),
        ("lagged: answered, its row unrendered: owed", answered, 1),
        ("lagged: its row brought: idle", landed, 0),
        ("unmoved: the record goes", one, 1),
        ("unmoved: answered: owed", owed, 1),
        ("unmoved: its feed names its writer", naming, 1),
        ("unmoved: no page read before the fold", before, 0),
        ("unmoved: a fold with no row reads the page", read, 1),
        ("unmoved: the row's fingerprint left out", known, 0),
        ("unmoved: its row brought: idle", stuck, 0),
        ("undone: both records go", two, 2),
        ("undone: owed though the value stands", undone_owed, 1),
        ("undone: the fold reads the page", undone_read, 1),
        ("undone: its rows brought: idle", undone, 0),
        ("moved: the row's change reads no page", moved_read, 0),
        ("moved: its row brought: idle", moved, 0),
        ("flipped: the fold reads the page", flip_read, 1),
        ("flipped: its row refused: idle", flip_owed, 0),
        ("flipped: a revision kept", flips, 1),
        ("attached: its page left: owed while it lingers", left, 1),
        ("attached: a page lists it again: owed", back, 1),
        ("attached: its row brought: idle", attached, 0),
    ] {
        let pass = shown == expected;
        println!(
            "{}",
            super::gate(
                "H7",
                name,
                "records",
                (1, 1),
                (shown, shown),
                &format!("= {expected}"),
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

fn sealed_gate(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let [asked, waiting, lingering, pushed, left, woken] = sealed(dir)?;
    println!(
        "H5 sealed open: {asked} on the wire, {waiting} pushed under it, {lingering} reads left under it; released: {pushed} pushed, {left} reads, held again {woken}"
    );
    for (name, unit, shown, expected) in [
        (
            "sealed: the write asks one open",
            "opens on the wire",
            asked,
            1,
        ),
        ("sealed: the record waits under it", "pushes", waiting, 0),
        (
            "sealed: left, its read stays through the wait",
            "feed reads on the wire",
            lingering,
            1,
        ),
        ("released: the record goes", "pushes", pushed, 1),
        (
            "released and answered: asleep, its read gone",
            "feed reads on the wire",
            left,
            0,
        ),
        (
            "held again: followed anew",
            "feed reads on the wire",
            woken,
            1,
        ),
    ] {
        let pass = shown == expected;
        println!(
            "{}",
            super::gate(
                "H5",
                name,
                unit,
                (1, 1),
                (shown, shown),
                &format!("= {expected}"),
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

fn landings(dir: &Path) -> Result<bool, String> {
    let n = 64;
    let mut held = true;
    for optional in [false, true] {
        let ([small, small_again], [large, large_again]) =
            (landed(dir, n, optional)?, landed(dir, 10 * n, optional)?);
        let field = if optional { "optional" } else { "required" };
        for (turn, (ops, whole), (ops_m, whole_m)) in [
            ("landing", small, large),
            ("carried again", small_again, large_again),
        ] {
            println!(
                "H6 {field} {turn}: {ops} and {ops_m} store operations, {whole} and {whole_m} rows moved whole"
            );
        }
        let pass = small_again.1 == 0 && large_again.1 == 0;
        println!(
            "{}",
            super::gate(
                "H6",
                &format!("{field} field carried again: rows moved whole"),
                "rows moved whole",
                (n as u64, 10 * n as u64),
                (small_again.1, large_again.1),
                "= 0",
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}
