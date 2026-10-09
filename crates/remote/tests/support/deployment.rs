//! A model deployment speaking the row-sync page protocol: it holds rows and the pages a replica
//! opened over them, publishes the replica's one inbox, answers `embedded:page` opens, re-runs,
//! splits and closes, serves the merge history reads a page's manifest asks for, and settles every
//! other mutation from a script. Every count a test asserts comes from its counters, never the
//! clock.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Bound;

use serde_json::{json, Value as JsonValue};

use remote::driver::rows::RowsLane;
use remote::sync::{QueryId, StateModification};

use super::stepped::{Pace, Stepped};
use super::*;

/// Rows per page past which a page splits, at twice this: a model's `bound` unless it sets its own.
pub(crate) const B: usize = 1;
/// Pieces one split writes before it leaves the rest as one dirty page.
pub(crate) const PIECES: usize = 3;
/// Pieces one open writes before it leaves the rest as one dirty page, as the deployment's
/// `OPEN_PIECES`.
pub(crate) const OPEN: usize = 32;
pub(crate) const FUNCTION: &str = "t:list";
/// Turns in a row that move nothing before a device short of settled is stuck.
const IDLE_TURNS: usize = 3;
/// Turns a device may keep moving for before it counts as looping rather than settling.
const BUSY_TURNS: usize = 2_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) group: u8,
    pub(crate) title: String,
}

impl Row {
    pub(crate) fn new(group: u8, title: &str) -> Self {
        Self {
            group,
            title: title.to_owned(),
        }
    }

    pub(crate) fn hash(&self) -> String {
        format!("{}:{}", self.group, self.title)
    }
}

/// A page as the deployment holds it: the rows of `group` with `after < id <= through`.
#[derive(Clone, Debug)]
pub(crate) struct Page {
    pub(crate) group: u8,
    pub(crate) after: Option<String>,
    pub(crate) through: Option<String>,
    pub(crate) members: Vec<(String, String)>,
    pub(crate) dirty: bool,
    /// Registered for a replica that watches it: it has no holders, so no write dirties it.
    pub(crate) watched: bool,
}

impl Page {
    fn contains(&self, id: &str) -> bool {
        self.after.as_deref().is_none_or(|after| id > after)
            && self.through.as_deref().is_none_or(|through| id <= through)
    }
}

#[derive(Default)]
pub(crate) struct Counters {
    pub(crate) query_adds: usize,
    /// Watches the replica took up, and the answers they delivered after their first.
    pub(crate) watches: usize,
    pub(crate) watch_results: usize,
    pub(crate) inbox_results: usize,
    pub(crate) opens: usize,
    /// Opens of a later page no held page continues: from its hosted cursor or boundary row.
    pub(crate) lone: usize,
    pub(crate) closes: usize,
    pub(crate) reruns: usize,
    pub(crate) rerun_pages: usize,
    pub(crate) rows_returned: usize,
    /// The most rows one page mutation returned.
    pub(crate) most_rows: usize,
    pub(crate) rebases: usize,
    /// One-shot merge history reads the replica put on the wire.
    pub(crate) history_reads: usize,
    /// History reads the replica took off the wire again.
    pub(crate) history_removes: usize,
    /// Mutations other than `embedded:page`: pushes and progress reports.
    pub(crate) pushes: usize,
}

/// The deployment: rows, the pages the replica holds, and the one inbox it publishes.
pub(crate) struct Model {
    /// The table every row belongs to.
    pub(crate) table: String,
    /// Rows per page: an open or re-run past twice this splits.
    pub(crate) bound: usize,
    /// Pieces a re-run of one page writes before it leaves the rest pending.
    pub(crate) pieces: usize,
    pub(crate) rows: BTreeMap<String, Row>,
    /// Every row id ever written, deleted ones included.
    pub(crate) ever: BTreeSet<String>,
    pub(crate) pages: BTreeMap<String, Page>,
    pub(crate) revoked: BTreeSet<u8>,
    /// Page opens and re-runs to refuse for a reason a retry can change (a read limit), whatever
    /// their group: the next this many.
    pub(crate) refusing: usize,
    pub(crate) next_page: usize,
    pub(crate) version: Option<StateVersion>,
    /// The newest commit timestamp, which a new session's versions continue from.
    pub(crate) clock: Option<remote::sync::Timestamp>,
    pub(crate) events: VecDeque<TransportEvent>,
    /// The row-sync epoch; `rotate` moves it and collects every page.
    pub(crate) epoch: i64,
    /// The replicas whose pages a removal asked the deployment to collect.
    pub(crate) removed: Vec<String>,
    pub(crate) inbox: Option<QueryId>,
    /// Each page a replica watches, by its watch's query, with the answer last delivered.
    watching: BTreeMap<QueryId, (String, Option<JsonValue>)>,
    /// The epoch the inbox subscription asked at.
    pub(crate) inbox_epoch: i64,
    pub(crate) delivered: Option<Vec<String>>,
    pub(crate) offline: bool,
    /// A write that commits just after the next re-run reads its pages, before the inbox
    /// subscription runs again: it dirties a page the re-run cleaned, so the inbox lists again
    /// what it listed before the re-run.
    pub(crate) racing: Option<(String, Row)>,
    pub(crate) counters: Counters,
    /// The merge manifest entry a page answer discloses for a row it returns, by row id. A row
    /// with more than one queued moves on to the next once a run has disclosed it.
    pub(crate) merge: BTreeMap<String, VecDeque<JsonValue>>,
    /// The answers to one-shot merge history reads, in the order they are asked. A read with no
    /// answer queued is never answered.
    pub(crate) history: VecDeque<Value>,
    /// A field's log, oldest first, that a causal read answers from once no scripted answer is
    /// queued: the effects past the cursor it asks from, `log_page` at a time.
    pub(crate) log: Vec<JsonValue>,
    pub(crate) log_page: usize,
    /// The cursor each causal read the log answered asked from.
    pub(crate) asked: Vec<Option<String>>,
    /// Rows a history read answered `stale` deletes: the membership moved under the page.
    pub(crate) evict: Vec<String>,
    /// Connects to refuse before one succeeds.
    pub(crate) connect_failures: usize,
    /// History reads to leave unanswered until the device's clock runs past their deadline, as a
    /// read the socket lost under load; the read after it is answered from `history` as usual.
    pub(crate) stalls: usize,
    stalled: bool,
    /// The device's clock, which a stalled read moves past its deadline.
    pub(crate) hand: Option<StepClock>,
    /// The settlements of the other mutations, in order; an unscripted one answers `null`.
    pub(crate) settlements: VecDeque<FunctionResult>,
    /// Every message the replica sent.
    pub(crate) sent: Vec<ClientMessage>,
    /// Events the replica took off the socket.
    pub(crate) taken: usize,
    /// The newest snapshot, in milliseconds, at which each row and title an answer carried was
    /// still what the deployment answered: an open's read and a page mutation's at their own
    /// commit, and a watch's at every transition through which it stayed delivered.
    pub(crate) read_at: BTreeMap<(String, String), f64>,
    /// A write that commits while the next history read is answered, before its answer.
    pub(crate) concurrent: Option<(String, Row)>,
    /// Answers the next transition delivers, whose rows it stamps with its timestamp.
    unstamped: Vec<JsonValue>,
}

impl Default for Model {
    fn default() -> Self {
        Self::new("t")
    }
}

impl Model {
    pub(crate) fn new(table: &str) -> Self {
        Self {
            table: table.to_owned(),
            bound: B,
            pieces: PIECES,
            rows: BTreeMap::new(),
            ever: BTreeSet::new(),
            pages: BTreeMap::new(),
            revoked: BTreeSet::new(),
            refusing: 0,
            next_page: 0,
            version: None,
            clock: None,
            events: VecDeque::new(),
            epoch: 0,
            removed: Vec::new(),
            inbox: None,
            watching: BTreeMap::new(),
            inbox_epoch: 0,
            delivered: None,
            offline: false,
            racing: None,
            counters: Counters::default(),
            merge: BTreeMap::new(),
            history: VecDeque::new(),
            log: Vec::new(),
            log_page: 1,
            asked: Vec::new(),
            evict: Vec::new(),
            connect_failures: 0,
            stalls: 0,
            stalled: false,
            hand: None,
            settlements: VecDeque::new(),
            sent: Vec::new(),
            taken: 0,
            read_at: BTreeMap::new(),
            concurrent: None,
            unstamped: Vec::new(),
        }
    }

    /// The next event on the socket, counted as taken. A stalled read with nothing left to
    /// deliver moves the device's clock past every deadline instead.
    fn take(&mut self) -> Option<TransportEvent> {
        if self.stalled && self.events.is_empty() {
            self.stalled = false;
            if let Some(hand) = &self.hand {
                hand.advance(60_000);
            }
            return Some(TransportEvent::Timeout);
        }
        let event = self.events.pop_front()?;
        self.taken += 1;
        Some(event)
    }

    fn dirty(&self) -> Vec<String> {
        self.pages
            .iter()
            .filter(|(_, page)| page.dirty)
            .map(|(id, _)| id.clone())
            .take(remote::page::INBOX_PAGES)
            .collect()
    }

    pub(crate) fn page_id(&mut self) -> String {
        self.next_page += 1;
        format!("p{:06}", self.next_page)
    }

    /// The rows a full re-run of the page's window returns, or none when it is refused.
    pub(crate) fn window(&self, page: &Page) -> Vec<(String, Row)> {
        if self.revoked.contains(&page.group) {
            return Vec::new();
        }
        if let (Some(after), Some(through)) = (&page.after, &page.through) {
            if after >= through {
                return Vec::new();
            }
        }
        let after = page
            .after
            .as_ref()
            .map_or(Bound::Unbounded, Bound::Excluded);
        let through = page
            .through
            .as_ref()
            .map_or(Bound::Unbounded, Bound::Included);
        self.rows
            .range::<String, _>((after, through))
            .filter(|(_, row)| row.group == page.group)
            .map(|(id, row)| (id.clone(), row.clone()))
            .collect()
    }

    pub(crate) fn write(&mut self, id: &str, row: Option<Row>) {
        let before = self.rows.get(id).map(|row| row.group);
        let after = row.as_ref().map(|row| row.group);
        self.touch(id, before, after);
        self.ever.insert(id.to_owned());
        match row {
            Some(row) => self.rows.insert(id.to_owned(), row),
            None => self.rows.remove(id),
        };
        self.publish();
    }

    fn touch(&mut self, id: &str, before: Option<u8>, after: Option<u8>) {
        for page in self.pages.values_mut() {
            if !page.watched
                && (Some(page.group) == before || Some(page.group) == after)
                && page.contains(id)
            {
                page.dirty = true;
            }
        }
    }

    pub(crate) fn access(&mut self, group: u8, granted: bool) {
        if granted {
            self.revoked.remove(&group);
        } else {
            self.revoked.insert(group);
        }
        for page in self.pages.values_mut() {
            if page.group == group {
                page.dirty = true;
            }
        }
        self.publish();
    }

    /// An operator's `rows.rotate`: every replica is behind, and the old epoch's pages go.
    pub(crate) fn rotate(&mut self) {
        self.epoch += 1;
        self.pages.clear();
        self.publish();
    }

    fn rebase(&mut self) -> JsonValue {
        self.counters.rebases += 1;
        json!({ "code": "EMBEDDED_REBASE", "epoch": remote::Number::encode(self.epoch) })
    }

    pub(crate) fn online(&mut self) {
        self.offline = false;
        self.publish();
    }

    /// Emits a transition carrying the inbox when its value changed.
    pub(crate) fn publish(&mut self) {
        if self.offline {
            return;
        }
        self.republish();
        let Some(query_id) = self.inbox else { return };
        let behind = self.inbox_epoch != self.epoch;
        let dirty = if behind {
            vec![format!("rebase:{}", self.epoch)]
        } else {
            self.dirty()
        };
        if self.delivered.as_ref() == Some(&dirty) {
            return;
        }
        self.delivered = Some(dirty.clone());
        self.counters.inbox_results += 1;
        let answer = if behind {
            self.rebase()
        } else {
            json!({ "pageIds": dirty })
        };
        let value = remote::sync::decode(answer).unwrap();
        self.transition(
            None,
            vec![StateModification::QueryUpdated {
                query_id,
                value,
                log_lines: LogLinesMessage(Vec::new()),
                journal: None,
            }],
        );
    }

    /// A watching replica's read of an open or re-run. The model holds what it reads at once, and
    /// the registration it answers names those pages for the hold that follows.
    fn read(&mut self, request: &JsonValue) -> JsonValue {
        let answered = self.serve(request);
        let Some(pages) = answered["pages"].as_array() else {
            return answered;
        };
        let slots = pages
            .iter()
            .map(|page| match page["closed"] {
                JsonValue::Bool(true) => json!({ "pageId": page["pageId"], "closed": true }),
                _ => json!({ "pageId": page["pageId"] }),
            })
            .collect::<Vec<_>>();
        json!({ "pages": pages, "registration": { "slots": slots } })
    }

    /// A read's answer, as the transition for its one-shot query carries it.
    fn answered(&mut self, query_id: QueryId, request: &JsonValue) -> StateModification {
        let read = self.read(request);
        self.unstamped.push(read.clone());
        StateModification::QueryUpdated {
            query_id,
            value: remote::sync::decode(read).unwrap(),
            log_lines: LogLinesMessage(Vec::new()),
            journal: None,
        }
    }

    /// The pages a replica's watch subscriptions name.
    pub(crate) fn watched_pages(&self) -> BTreeSet<String> {
        self.watching
            .values()
            .map(|(page, _)| page.clone())
            .collect()
    }

    /// Takes up a replica's watch of a page and answers it as the page reads now.
    fn watched(&mut self, query_id: QueryId, request: &JsonValue) -> StateModification {
        self.counters.watches += 1;
        let page = request["pageId"].as_str().unwrap().to_owned();
        let answer = self.watch(&page);
        self.unstamped.push(answer.clone());
        self.watching.insert(query_id, (page, Some(answer.clone())));
        StateModification::QueryUpdated {
            query_id,
            value: remote::sync::decode(answer).unwrap(),
            log_lines: LogLinesMessage(Vec::new()),
            journal: None,
        }
    }

    /// Delivers each watch whose answer changed: Convex re-runs a subscription whose reads moved.
    fn republish(&mut self) {
        let watching = self
            .watching
            .iter()
            .map(|(query, (page, _))| (*query, page.clone()))
            .collect::<Vec<_>>();
        let mut modifications = Vec::new();
        for (query_id, page) in watching {
            let answer = self.watch(&page);
            let Some((_, delivered)) = self.watching.get_mut(&query_id) else {
                continue;
            };
            if delivered.as_ref() == Some(&answer) {
                continue;
            }
            *delivered = Some(answer.clone());
            self.counters.watch_results += 1;
            self.unstamped.push(answer.clone());
            modifications.push(StateModification::QueryUpdated {
                query_id,
                value: remote::sync::decode(answer).unwrap(),
                log_lines: LogLinesMessage(Vec::new()),
                journal: None,
            });
        }
        if !modifications.is_empty() {
            self.transition(None, modifications);
        }
    }

    /// A watch of `id` as it reads now: the page's window against what it was held with, or
    /// `split` once it no longer fits one page.
    fn watch(&self, id: &str) -> JsonValue {
        let Some(page) = self.pages.get(id) else {
            return json!({ "pageId": id, "closed": true });
        };
        let prior = page.members.iter().cloned().collect::<BTreeMap<_, _>>();
        let removed = |kept: &BTreeSet<String>| {
            prior
                .keys()
                .filter(|row| !kept.contains(*row))
                .map(|row| json!({ "table": self.table, "rowId": row }))
                .collect::<Vec<_>>()
        };
        if self.revoked.contains(&page.group) {
            return json!({ "pageId": id, "refused": "not a member", "removed": removed(&BTreeSet::new()) });
        }
        let window = self.window(page);
        if (page.dirty && page.members.is_empty()) || window.len() > 2 * self.bound {
            return json!({ "pageId": id, "split": true });
        }
        let kept = window
            .iter()
            .map(|(row, _)| row.clone())
            .collect::<BTreeSet<_>>();
        self.answer(
            id,
            &window,
            &prior,
            &removed(&kept),
            page.through.as_deref(),
        )
    }

    fn transition(
        &mut self,
        query_set: Option<remote::sync::QuerySetVersion>,
        modifications: Vec<StateModification>,
    ) -> StateVersion {
        let start = self.version.unwrap_or_else(StateVersion::initial);
        let end = StateVersion {
            query_set: query_set.unwrap_or(start.query_set),
            ts: self.tick(),
            ..start
        };
        self.version = Some(end);
        let delivered = self
            .watching
            .values()
            .filter_map(|(_, answer)| answer.clone())
            .collect::<Vec<_>>();
        for answer in std::mem::take(&mut self.unstamped).iter().chain(&delivered) {
            self.stamp(answer, end.ts);
        }
        self.events
            .push_back(TransportEvent::ServerMessage(ServerMessage::Transition {
                start_version: start,
                end_version: end,
                modifications,
                client_clock_skew: None,
                server_ts: None,
            }));
        end
    }

    /// Records `answer`'s rows as read at `ts`.
    fn stamp(&mut self, answer: &JsonValue, ts: remote::sync::Timestamp) {
        let at = remote::Number::encode(i64::try_from(u64::from(ts)).unwrap()) / 1_000_000.0;
        let pages = answer["pages"]
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![answer.clone()]);
        for page in pages {
            for change in page["changes"].as_array().into_iter().flatten() {
                if let (Some(row), Some(title)) =
                    (change["rowId"].as_str(), change["fields"]["title"].as_str())
                {
                    self.read_at.insert((row.to_owned(), title.to_owned()), at);
                }
            }
        }
    }

    /// The next commit timestamp.
    fn tick(&mut self) -> remote::sync::Timestamp {
        let next = self
            .clock
            .unwrap_or_else(|| StateVersion::initial().ts)
            .succ()
            .unwrap();
        self.clock = Some(next);
        next
    }

    fn serve(&mut self, request: &JsonValue) -> JsonValue {
        if request["kind"] == "hold" {
            if request["epoch"].as_f64().and_then(remote::Number::decode) != Some(self.epoch) {
                return self.rebase();
            }
            return json!({ "held": request["registration"]["slots"] });
        }
        if request["kind"] == "remove" {
            self.removed
                .push(request["replicaId"].as_str().unwrap().to_owned());
            return json!({ "pages": [] });
        }
        if request["epoch"].as_f64().and_then(remote::Number::decode) != Some(self.epoch) {
            return self.rebase();
        }
        let answers = match request["kind"].as_str() {
            Some("open") => {
                self.counters.opens += 1;
                let args = &request["args"];
                let whole = |value: &JsonValue| value.as_f64().and_then(remote::Number::decode);
                let group = whole(&args["group"]).map_or(0, |group| u8::try_from(group).unwrap());
                let items = whole(&args["paginationOpts"]["numItems"])
                    .map_or(usize::MAX, |items| usize::try_from(items).unwrap());
                let hosted = args["paginationOpts"]["cursor"].as_str().map(str::to_owned);
                let boundary = request["boundary"]["rowId"].as_str().map(str::to_owned);
                assert!(
                    hosted.is_none() || boundary.is_none(),
                    "a page starts at a hosted cursor or a boundary row, not both"
                );
                if let Some(after) = request["after"].as_str() {
                    assert!(
                        hosted.is_some()
                            && self.pages.get(after).map(|before| &before.through) == Some(&hosted),
                        "a page opens after the page its cursor continues"
                    );
                } else if hosted.is_some() || boundary.is_some() {
                    self.counters.lone += 1;
                }
                let cursor = hosted.or(boundary);
                let mut page = Page {
                    group,
                    after: cursor,
                    through: None,
                    members: Vec::new(),
                    dirty: false,
                    watched: request["watch"] == JsonValue::Bool(true),
                };
                match request.get("end") {
                    Some(JsonValue::Null) => {}
                    Some(end) => page.through = end["rowId"].as_str().map(str::to_owned),
                    None => {
                        let window = self.window(&page);
                        if window.len() > items {
                            page.through = window.get(items - 1).map(|(id, _)| id.clone());
                        }
                    }
                }
                let id = self.page_id();
                self.pages.insert(id.clone(), page);
                self.run(&id, OPEN)
            }
            Some("rerun") => {
                self.counters.reruns += 1;
                let ids = request["pageIds"].as_array().unwrap().clone();
                self.counters.rerun_pages += ids.len();
                let answers: Vec<JsonValue> = ids
                    .iter()
                    .flat_map(|id| {
                        let id = id.as_str().unwrap();
                        if self.pages.contains_key(id) {
                            self.run(id, self.pieces)
                        } else {
                            vec![json!({ "pageId": id, "closed": true })]
                        }
                    })
                    .collect();
                if let Some((id, row)) = self.racing.take() {
                    self.write(&id, Some(row));
                }
                answers
            }
            Some("close") => {
                self.counters.closes += 1;
                let id = request["pageId"].as_str().unwrap();
                self.pages.remove(id);
                vec![json!({ "pageId": id, "closed": true })]
            }
            _ => return JsonValue::Null,
        };
        let rows = answers
            .iter()
            .map(|answer| answer["members"].as_array().map_or(0, Vec::len))
            .sum::<usize>();
        self.counters.most_rows = self.counters.most_rows.max(rows);
        json!({ "pages": answers })
    }

    /// Runs a held page over its window, splitting one past twice the bound into at most `cap`
    /// pieces: an open writes every piece, a re-run `PIECES` and leaves the rest pending.
    fn run(&mut self, id: &str, cap: usize) -> Vec<JsonValue> {
        let page = self.pages[id].clone();
        let prior = page.members.iter().cloned().collect::<BTreeMap<_, _>>();
        if self.refusing > 0 {
            self.refusing -= 1;
            let held = self.pages.get_mut(id).unwrap();
            held.members.clear();
            held.dirty = false;
            let removed = prior
                .keys()
                .map(|row| json!({ "table": self.table, "rowId": row }))
                .collect::<Vec<_>>();
            return vec![json!({ "pageId": id, "refused": "too many reads", "removed": removed })];
        }
        if self.revoked.contains(&page.group) {
            let held = self.pages.get_mut(id).unwrap();
            held.members.clear();
            held.dirty = false;
            let removed = prior
                .keys()
                .map(|row| json!({ "table": self.table, "rowId": row }))
                .collect::<Vec<_>>();
            return vec![json!({ "pageId": id, "refused": "not a member", "removed": removed })];
        }
        let window = self.window(&page);
        let mut pieces: Vec<(Page, Vec<(String, Row)>)> = Vec::new();
        let mut pending = None;
        let mut rest = window.as_slice();
        let mut after = page.after.clone();
        loop {
            if rest.len() <= 2 * self.bound {
                pieces.push((Page { after, ..page }, rest.to_vec()));
                break;
            }
            if pieces.len() == cap - 1 {
                pending = Some(Page {
                    after,
                    members: Vec::new(),
                    dirty: true,
                    ..page
                });
                break;
            }
            let (head, tail) = rest.split_at(self.bound);
            let through = head.last().map(|(row, _)| row.clone());
            pieces.push((
                Page {
                    after: after.clone(),
                    through: through.clone(),
                    ..page.clone()
                },
                head.to_vec(),
            ));
            after = through;
            rest = tail;
        }
        let kept = pieces
            .iter()
            .flat_map(|(_, rows)| rows.iter().map(|(row, _)| row.clone()))
            .collect::<BTreeSet<_>>();
        let removed = prior
            .keys()
            .filter(|row| !kept.contains(*row))
            .map(|row| json!({ "table": self.table, "rowId": row }))
            .collect::<Vec<_>>();
        let mut answers = Vec::new();
        for (index, (mut piece, rows)) in pieces.into_iter().enumerate() {
            let piece_id = if index == 0 {
                id.to_owned()
            } else {
                self.page_id()
            };
            self.counters.rows_returned += rows.len();
            piece.members = rows
                .iter()
                .map(|(row, value)| (row.clone(), value.hash()))
                .collect();
            piece.dirty = false;
            let removed = if index == 0 { removed.as_slice() } else { &[] };
            answers.push(self.answer(&piece_id, &rows, &prior, removed, piece.through.as_deref()));
            for (row, _) in &rows {
                if let Some(manifests) = self.merge.get_mut(row).filter(|queued| queued.len() > 1) {
                    manifests.pop_front();
                }
            }
            self.pages.insert(piece_id, piece);
        }
        if let Some(pending) = pending {
            let pending_id = self.page_id();
            self.pages.insert(pending_id.clone(), pending);
            answers.push(json!({ "pageId": pending_id, "pending": true }));
        }
        answers
    }

    /// One page's answer: every member named, full documents only for rows whose hash changed,
    /// and the merge manifest of every row it returns that has one.
    fn answer(
        &self,
        page_id: &str,
        rows: &[(String, Row)],
        prior: &BTreeMap<String, String>,
        removed: &[JsonValue],
        through: Option<&str>,
    ) -> JsonValue {
        let changes = rows
            .iter()
            .filter(|(row, value)| prior.get(row) != Some(&value.hash()))
            .map(|(row, value)| {
                json!({
                    "op": "put",
                    "table": self.table,
                    "rowId": row,
                    "plainHash": value.hash(),
                    "fields": { "group": value.group.to_string(), "title": value.title },
                })
            })
            .collect::<Vec<_>>();
        let paths = rows
            .iter()
            .enumerate()
            .map(|(index, (row, _))| {
                json!({ "path": format!("/page/{index}"), "table": self.table, "rowId": row })
            })
            .collect::<Vec<_>>();
        let merge = rows
            .iter()
            .filter_map(|(row, _)| self.merge.get(row)?.front().cloned())
            .collect::<Vec<_>>();
        json!({
            "pageId": page_id,
            "members": rows.iter().map(|(row, _)| json!({ "table": self.table, "rowId": row })).collect::<Vec<_>>(),
            "files": [],
            "changes": changes,
            "merge": merge,
            "result": {
                "page": rows.iter().map(|_| JsonValue::Null).collect::<Vec<_>>(),
                "isDone": through.is_none(),
                "continueCursor": through.unwrap_or(""),
            },
            "resultRows": paths,
            "removed": removed,
            "continueCursor": through,
        })
    }

    /// A merge history read's answer: the next one queued, none while a stall holds it, and none
    /// while no answer is queued.
    fn history(&mut self, query_id: QueryId, request: &JsonValue) -> Option<StateModification> {
        self.counters.history_reads += 1;
        if let Some((id, row)) = self.concurrent.take() {
            self.write(&id, Some(row));
        }
        if self.stalls > 0 {
            self.stalls -= 1;
            self.stalled = true;
            return None;
        }
        // A causal read names its fields together and is answered for each, in order; an image
        // transfer is answered alone.
        let reads = match request["reads"].as_array() {
            Some(reads) => reads.clone(),
            None => vec![request.clone()],
        };
        if self.log.is_empty() && self.history.len() < reads.len() {
            return None;
        }
        let answers = reads
            .iter()
            .map(|read| match self.history.pop_front() {
                Some(value) => remote::sync::json(&value),
                None => remote::sync::json(&self.logged(read)),
            })
            .collect::<Vec<_>>();
        if answers.iter().any(|answer| answer["kind"] == "stale") {
            for row in std::mem::take(&mut self.evict) {
                self.write(&row, None);
            }
        }
        let value = if request["kind"] == "causal" {
            remote::sync::decode(json!({ "answers": answers })).unwrap()
        } else {
            remote::sync::decode(answers.into_iter().next().unwrap_or(JsonValue::Null)).unwrap()
        };
        Some(StateModification::QueryUpdated {
            query_id,
            value,
            log_lines: LogLinesMessage(Vec::new()),
            journal: None,
        })
    }

    /// The page of the log past the cursor `read` asks from.
    fn logged(&mut self, read: &JsonValue) -> Value {
        let after = read["cursor"].as_str().map(str::to_owned);
        self.asked.push(after.clone());
        let past = self
            .log
            .iter()
            .filter(|effect| {
                after
                    .as_deref()
                    .is_none_or(|after| effect["cursor"].as_str() > Some(after))
            })
            .collect::<Vec<_>>();
        let page = &past[..past.len().min(self.log_page)];
        let done = page.len() == past.len();
        remote::sync::decode(json!({
            "effects": page,
            "continueCursor": if done { JsonValue::Null } else { page.last().map_or(JsonValue::Null, |last| last["cursor"].clone()) },
            "isDone": done,
        }))
        .unwrap()
    }

    /// The `request` a mutation or query carried.
    fn request(args: &str) -> JsonValue {
        let args: JsonValue = serde_json::from_str(args).unwrap();
        args.get(0)
            .map_or(&args["request"], |first| &first["request"])
            .clone()
    }

    /// A new socket is a new session: the deployment holds none of the old one's queries, and
    /// nothing queued for the old one arrives on it.
    fn connected(&mut self) {
        self.inbox = None;
        self.delivered = None;
        self.version = None;
        self.watching.clear();
        self.events.clear();
    }

    fn receive(&mut self, message: &ClientMessage) {
        self.sent.push(message.clone());
        match message {
            ClientMessage::ModifyQuerySet {
                new_version,
                modifications,
                ..
            } => {
                let mut added = false;
                let mut answered = Vec::new();
                for modification in modifications {
                    match modification {
                        QuerySetModification::Add(query) => {
                            self.counters.query_adds += 1;
                            let request = Self::request(query.args.get());
                            match request["kind"].as_str() {
                                Some("inbox") => {
                                    self.inbox_epoch = request["epoch"]
                                        .as_f64()
                                        .and_then(remote::Number::decode)
                                        .unwrap();
                                    self.inbox = Some(query.query_id);
                                    self.delivered = None;
                                    added = true;
                                }
                                Some("open" | "rerun") => {
                                    answered.push(self.answered(query.query_id, &request));
                                }
                                Some("watch") => {
                                    answered.push(self.watched(query.query_id, &request));
                                }
                                Some("causal" | "checkpoint") => {
                                    answered.extend(self.history(query.query_id, &request));
                                }
                                _ => {}
                            }
                        }
                        QuerySetModification::Remove { query_id } => {
                            if self.watching.remove(query_id).is_some() {
                                continue;
                            }
                            if self.inbox == Some(*query_id) {
                                self.inbox = None;
                            } else {
                                self.counters.history_removes += 1;
                            }
                        }
                    }
                }
                self.transition(Some(*new_version), answered);
                if added {
                    self.publish();
                }
            }
            ClientMessage::Mutation {
                request_id,
                udf_path,
                args,
            } => {
                let mut served = None;
                let result = if udf_path.get() == storage::WIRE_ENDPOINT_PAGE {
                    let answer = self.serve(&Self::request(args.get()));
                    served = Some(answer.clone());
                    FunctionResult::Value(remote::sync::decode(answer).unwrap())
                } else {
                    self.counters.pushes += 1;
                    self.settlements
                        .pop_front()
                        .unwrap_or(FunctionResult::Value(Value::Null))
                };
                let ts = self.tick();
                if let Some(answer) = served {
                    self.stamp(&answer, ts);
                }
                self.events.push_back(TransportEvent::ServerMessage(
                    ServerMessage::MutationResponse {
                        request_id: *request_id,
                        result,
                        ts: Some(ts),
                        log_lines: LogLinesMessage(Vec::new()),
                    },
                ));
                let before = self.delivered.clone();
                self.publish();
                if self.delivered == before {
                    self.transition(None, Vec::new());
                }
            }
            _ => {}
        }
    }
}

pub(crate) struct Deployment {
    pub(crate) model: Arc<Mutex<Model>>,
}

impl Deployment {
    fn lock(&self) -> std::sync::MutexGuard<'_, Model> {
        self.model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl RemoteTransport for Deployment {
    fn connect(&mut self, _request: ConnectRequest) -> BoxFuture<'_, RemoteResult<()>> {
        let mut model = self.lock();
        if model.connect_failures > 0 {
            model.connect_failures -= 1;
            return future::ready(Err(RemoteError::Transport(
                "injected connect failure".to_owned(),
            )))
            .boxed();
        }
        model.connected();
        future::ready(Ok(())).boxed()
    }

    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        self.lock().receive(&message);
        future::ready(Ok(())).boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let event = self.lock().take().unwrap_or(TransportEvent::Timeout);
        future::ready(Ok(event)).boxed()
    }

    /// The event leaves the socket when the wait resolves, not when it is asked for: the actor
    /// races this wait against a page write and drops it when the write lands first.
    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let deployment = &*self;
        std::future::poll_fn(move |_| match deployment.lock().take() {
            Some(event) => std::task::Poll::Ready(Ok(event)),
            None => std::task::Poll::Pending,
        })
        .boxed()
    }

    fn arm_wake(&mut self, _delay: Duration) {}

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }
}

/// The messages of the query refusals `tick` began, in the order it reported them.
pub(crate) fn refused(tick: &RemoteTick) -> Vec<&str> {
    tick.refusals
        .iter()
        .filter_map(|refusal| refusal.message.as_deref())
        .collect()
}

/// The scope entry for the first page of `group`, `items` rows long.
pub(crate) fn subscription(group: u8, items: usize) -> RemoteSubscription {
    RemoteSubscription {
        pull_fn: FUNCTION.to_owned(),
        pull_args: remote::sync::decode(
            json!({ "group": group, "paginationOpts": { "numItems": items, "cursor": null } }),
        )
        .unwrap(),
        result_cache_key: format!("result:{group}:{items}"),
        cursor: None,
        end: None,
    }
}

/// The scope entry for the page of `group` after hosted `cursor`, `items` rows long.
pub(crate) fn later(group: u8, items: usize, cursor: &str) -> RemoteSubscription {
    RemoteSubscription {
        pull_fn: FUNCTION.to_owned(),
        pull_args: remote::sync::decode(
            json!({ "group": group, "paginationOpts": { "numItems": items, "cursor": cursor } }),
        )
        .unwrap(),
        result_cache_key: format!("result:{group}:{items}:{cursor}"),
        cursor: None,
        end: None,
    }
}

/// A device whose app holds replicated queries: its scope is all the lane is told.
pub(crate) struct Device {
    pub(crate) driver: Option<RemoteDriver>,
    pub(crate) path: std::path::PathBuf,
    pub(crate) schema: storage::StoreSchema,
    pub(crate) scope: Vec<RemoteSubscription>,
    /// The scope the running actor holds, as the device last wrote it.
    pub(crate) written: Vec<RemoteSubscription>,
    pub(crate) model: Arc<Mutex<Model>>,
    /// How long each queued store write waits on the polls of the turns beside it.
    pub(crate) pace: Pace,
    /// Whether the device watches its pages rather than taking them up from its inbox.
    pub(crate) watch: bool,
}

impl Device {
    pub(crate) fn new(name: &str, model: Model) -> Self {
        Self::with_schema(name, storage::testkit::schema(), model)
    }

    pub(crate) fn with_schema(name: &str, schema: storage::StoreSchema, model: Model) -> Self {
        let path = storage::testkit::Scratch::path(name);
        let store = Self::open(&path, &schema);
        Self::on(path, schema, model, store)
    }

    /// A device that watches the pages it holds.
    pub(crate) fn watching(name: &str, model: Model) -> Self {
        Self::watching_with(name, storage::testkit::schema(), model)
    }

    pub(crate) fn watching_with(name: &str, schema: storage::StoreSchema, model: Model) -> Self {
        let path = storage::testkit::Scratch::path(name);
        let store = Self::open(&path, &schema);
        Self::start_on(path, schema, model, store, true)
    }

    /// A device over a store the test already filled.
    pub(crate) fn on(
        path: std::path::PathBuf,
        schema: storage::StoreSchema,
        model: Model,
        store: Arc<storage::EmbeddedStore>,
    ) -> Self {
        Self::start_on(path, schema, model, store, false)
    }

    fn start_on(
        path: std::path::PathBuf,
        schema: storage::StoreSchema,
        model: Model,
        store: Arc<storage::EmbeddedStore>,
        watch: bool,
    ) -> Self {
        let mut device = Self {
            driver: None,
            path,
            schema,
            scope: Vec::new(),
            written: Vec::new(),
            model: Arc::new(Mutex::new(model)),
            pace: Pace::default(),
            watch,
        };
        device.start(store);
        device
    }

    pub(crate) fn open(
        path: &std::path::Path,
        schema: &storage::StoreSchema,
    ) -> Arc<storage::EmbeddedStore> {
        let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
        store.setup(schema).unwrap();
        store
    }

    pub(crate) fn store(path: &std::path::Path) -> Arc<storage::EmbeddedStore> {
        Self::open(path, &storage::testkit::schema())
    }

    /// The transport a driver over this device's deployment speaks through.
    pub(crate) fn transport(&self) -> Deployment {
        Deployment {
            model: Arc::clone(&self.model),
        }
    }

    pub(crate) fn start(&mut self, store: Arc<storage::EmbeddedStore>) {
        self.begin(store);
        self.settle();
    }

    /// Opens an actor over `store` and writes the app's scope, running no turn.
    pub(crate) fn begin(&mut self, store: Arc<storage::EmbeddedStore>) {
        // The clock never moves: every answer is queued before the driver waits for it, so no
        // deadline is ever reached, and a turn under load cannot time out where it did not before.
        let mut config = test_config();
        config.watch = self.watch;
        let clock = StepClock::default();
        self.model().hand = Some(clock.clone());
        let mut driver = RemoteDriver::open(
            config,
            Stepped::new(store, self.pace.clone()),
            self.transport(),
            clock,
            remote::testkit::Unreachable,
            remote::testkit::Unreachable,
        );
        driver.scope(crate::held(self.scope.clone()));
        self.written.clone_from(&self.scope);
        self.driver = Some(driver);
    }

    /// Closes the device and opens it again over the same store; the deployment kept everything.
    pub(crate) fn restart(&mut self) {
        self.close();
        self.restart_closed();
    }

    /// Closes the actor and its store.
    pub(crate) fn close(&mut self) {
        let driver = self.driver.take().unwrap();
        let store = driver.db();
        drop(driver);
        store.close().unwrap();
    }

    /// Opens the device again over its closed store.
    pub(crate) fn restart_closed(&mut self) {
        self.reopen();
        self.settle();
    }

    /// Opens a fresh actor over the device's closed store, running no turn.
    pub(crate) fn reopen(&mut self) {
        let store = Self::open(&self.path, &self.schema);
        self.model().connected();
        self.begin(store);
    }

    /// Starts a fresh actor over `store`, as a host does once its actor exits.
    pub(crate) fn restart_on(&mut self, store: Arc<storage::EmbeddedStore>) {
        self.model().connected();
        self.start(store);
    }

    pub(crate) fn driver(&mut self) -> &mut RemoteDriver {
        self.driver.as_mut().unwrap()
    }

    pub(crate) fn model(&self) -> std::sync::MutexGuard<'_, Model> {
        self.model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Adds a replicated query to the app's scope.
    pub(crate) fn hold(&mut self, group: u8, items: usize) -> RemoteTick {
        self.watch(subscription(group, items))
    }

    /// Adds `entry` to the app's scope.
    pub(crate) fn watch(&mut self, entry: RemoteSubscription) -> RemoteTick {
        if !self.scope.contains(&entry) {
            self.scope.push(entry);
        }
        self.write_scope()
    }

    /// Drops a replicated query from the app's scope, and its retained result with it, as the
    /// host does once the query's last watcher leaves.
    pub(crate) fn drop_query(&mut self, index: usize) -> RemoteTick {
        let entry = self.scope.remove(index);
        self.driver()
            .db()
            .result()
            .delete(&entry.result_cache_key)
            .unwrap();
        self.write_scope()
    }

    pub(crate) fn write_scope(&mut self) -> RemoteTick {
        self.scope_write();
        self.settle()
    }

    /// Writes what moved in the app's scope since the actor last heard it, as the host does.
    pub(crate) fn scope_write(&mut self) {
        let key = |subscription: &RemoteSubscription| {
            remote::driver::testkit::remote_subscription_key(subscription)
        };
        let next = self.scope.iter().map(key).collect::<BTreeSet<_>>();
        let release = self
            .written
            .iter()
            .filter(|subscription| !next.contains(&key(subscription)))
            .cloned()
            .collect();
        let hold = self
            .scope
            .iter()
            .filter(|subscription| !self.written.contains(subscription))
            .cloned()
            .collect();
        self.written.clone_from(&self.scope);
        self.driver().scope(RemoteScope { hold, release });
    }

    pub(crate) fn settled(&mut self) -> bool {
        let events = self.model().events.is_empty();
        let driver = self.driver();
        events
            && driver.subscriptions.writes.active.is_none()
            && driver.subscriptions.writes.pending.is_empty()
            && !driver.rows.unobserved(&driver.session)
    }

    /// Runs the actor's pull turns until the deployment has nothing more to say and every page
    /// write has landed. The bound is progress, never a count of turns: a turn that sends nothing,
    /// takes nothing off the socket and lands no write moved nothing, and a device that stops
    /// moving short of settled is stuck.
    pub(crate) fn settle(&mut self) -> RemoteTick {
        let mut settled = RemoteTick::default();
        let mut idle = 0;
        for turn in 0.. {
            // A device that keeps moving without ever settling is stuck in a loop.
            assert!(
                turn < BUSY_TURNS,
                "the device kept moving without settling: {settled:?}"
            );
            let before = self.progress();
            let tick = task::block_on(self.driver().pull(|| false)).unwrap();
            settled.rows_applied += tick.rows_applied;
            settled.pull_attempted += tick.pull_attempted;
            settled.pull_snapshots += tick.pull_snapshots;
            settled.pull_diagnostics += tick.pull_diagnostics;
            settled.pull_error = settled.pull_error.or(tick.pull_error);
            settled.refusals.extend(tick.refusals);
            settled.pending = tick.pending;
            if self.settled() {
                return settled;
            }
            idle = if self.progress() == before {
                idle + 1
            } else {
                0
            };
            assert!(
                idle < IDLE_TURNS,
                "the device stopped moving short of settled"
            );
        }
        unreachable!("the turn bound ends the loop")
    }

    /// What a turn moves: messages the replica sent, events it took off the socket, and the page
    /// writes it still owes.
    fn progress(&mut self) -> (usize, usize, usize) {
        let (sent, taken) = {
            let model = self.model();
            (model.sent.len(), model.taken)
        };
        let writes = &self.driver().subscriptions.writes;
        (
            sent,
            taken,
            writes.pending.len() + usize::from(writes.active.is_some()),
        )
    }

    /// The pages the device holds.
    pub(crate) fn pages(&mut self) -> BTreeSet<String> {
        self.driver().rows.pages.keys().cloned().collect()
    }

    /// Each held page's rows in the store, by id, with their fields.
    pub(crate) fn held(&mut self, page_id: &str) -> BTreeMap<String, Row> {
        let store = self.driver().db();
        let table = self.model().table.clone();
        store
            .remote()
            .member()
            .list(&RowsLane::key(page_id))
            .unwrap()
            .into_iter()
            .map(|member| {
                let row = Self::row_in(&store, &table, &member.server_document_id)
                    .expect("a member's document is in the store");
                (member.server_document_id, row)
            })
            .collect()
    }

    pub(crate) fn row(store: &storage::EmbeddedStore, id: &str) -> Option<Row> {
        Self::row_in(store, "t", id)
    }

    pub(crate) fn row_in(store: &storage::EmbeddedStore, table: &str, id: &str) -> Option<Row> {
        let local = store.id().local().read(table, id).unwrap()?;
        let row = store.doc().read(table, &local).unwrap()?;
        let json: JsonValue =
            serde_json::from_str(&storage::testkit::text(&row.document().unwrap())).unwrap();
        Some(Row {
            group: json["group"].as_str()?.parse().ok()?,
            title: json["title"].as_str()?.to_owned(),
        })
    }

    /// The continue cursor `entry`'s retained result answers while it is not done: what the
    /// app asks its next page with.
    pub(crate) fn continued(&mut self, entry: &RemoteSubscription) -> Option<String> {
        let result = self
            .driver()
            .db()
            .result()
            .read(&entry.result_cache_key)
            .unwrap()?;
        (result.skeleton.get("isDone") == Some(&storage::Value::Boolean(false)))
            .then(|| {
                result
                    .skeleton
                    .get("continueCursor")
                    .and_then(storage::Value::as_str)
                    .map(str::to_owned)
            })
            .flatten()
    }

    /// The page the deployment holds for `group`'s first page.
    pub(crate) fn page_of(&self, group: u8) -> String {
        self.model()
            .pages
            .iter()
            .find(|(_, page)| page.group == group && page.after.is_none())
            .map(|(id, _)| id.clone())
            .unwrap()
    }
}

/// `groups` groups of `rows` rows each.
pub(crate) fn seeded(groups: u8, rows: usize) -> Model {
    let mut model = Model::default();
    for group in 0..groups {
        for index in 0..rows {
            model.rows.insert(
                format!("r{:06}", index * 1_000 + usize::from(group)),
                Row {
                    group,
                    title: "0".to_owned(),
                },
            );
        }
    }
    model
}
