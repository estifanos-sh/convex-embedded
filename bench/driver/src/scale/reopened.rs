//! The field rows of the driver entry: docs/spec/fields/log.yaml, `Followed`, `Feed`, `Seeded`.
//! The field is rich, which stays on the field log (docs/spec/fields/merge.yaml, Both).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use remote::{ChangedRow, Command, Effect, Input, Operations, RemoteDriver};
use remote::{RemoteSubscription, TickEvent};
use sequence::fold::{Bases, Fold, Op, Row};
use sequence::{Kind, Writer};
use storage::{EmbeddedStore, Value};
use value::Object;

use super::driver::Served;
use super::fold::rich;

pub mod copied;
pub mod crossed;
pub mod lingered;
pub mod paged;
pub mod plain;
use copied::{
    answered_gate, chained_gate, copied_gate, frontier_gate, overlap_gate, parked_gate, reran_gate,
    rotations_gate, subscribed_gate, walked_gate,
};
use crossed::{crossed_gate, crowded_gate, rotated_gate, unrevoked_gate};
use lingered::{
    attached, changed, flipped, fresh, lagged, landed, leave, lingered_gate, moved, read, reopen,
    rows, scope, sealed, seed, started, text, unmoved, written,
};
use paged::{
    identified_gate, opens_gate, paged_gate, past_gate, replaced, resubscribed_gate,
    unanswered_gate, unlisted_gate,
};
use plain::{MOVED, away_gate, moved_gate, plain_away_gate, plain_gate};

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
pub struct Setup {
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
pub struct Played {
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
pub enum Then {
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
            let counter = record["c"].as_i64().unwrap_or(-1);
            let dot = u64::try_from(counter + 1).unwrap_or(0);
            let late = calls
                .late
                .filter(|(id, _)| record["s"].as_str() == Some(*id))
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
        for field in record["w"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|page| page.as_array().into_iter().flatten())
        {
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
        record["w"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|page| page.as_array().into_iter().flatten())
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
        let own = record["w"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|page| page.as_array().into_iter().flatten())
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
            for field in record["w"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|page| page.as_array().into_iter().flatten())
            {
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
                format!(r#"{{"table":"notes","rowId":"{id}"}}"#)
            });
            answers.push(format!(
                r#"{{"outcome":"merge","readyThrough":0,"stamp":2,"rows":[[{rows}]],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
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

pub fn run(dir: &Path) -> Result<bool, String> {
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
