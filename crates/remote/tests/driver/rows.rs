//! The row-sync pull lane against a model deployment: one inbox subscription per replica, dirty
//! pages re-run in batches of six, and a device whose pages equal a full re-run once its inbox
//! reads empty. Every count comes from the model's counters, never the clock.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use hegel::generators as gs;
use serde_json::{json, Value as JsonValue};

use remote::driver::rows::{HeldPage, RowsLane};
use remote::sync::{QueryId, StateModification};

use super::*;

/// Rows per page in the model; a page past twice this splits.
const B: usize = 1;
/// Pieces one split writes before it leaves the rest as one dirty page.
const PIECES: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    group: u8,
    title: String,
}

impl Row {
    fn hash(&self) -> String {
        format!("{}:{}", self.group, self.title)
    }
}

/// A page as the deployment holds it: the rows of `group` with `after < id <= through`.
#[derive(Clone, Debug)]
struct Page {
    group: u8,
    after: Option<String>,
    through: Option<String>,
    members: Vec<(String, String)>,
    dirty: bool,
}

impl Page {
    fn contains(&self, id: &str) -> bool {
        self.after.as_deref().is_none_or(|after| id > after)
            && self.through.as_deref().is_none_or(|through| id <= through)
    }
}

#[derive(Default)]
struct Counters {
    query_adds: usize,
    inbox_results: usize,
    reruns: usize,
    rerun_pages: usize,
    rows_returned: usize,
}

/// The deployment: rows, the pages each replica holds, and the one inbox it publishes.
#[derive(Default)]
struct Model {
    rows: BTreeMap<String, Row>,
    /// Every row id ever written, deleted ones included.
    ever: BTreeSet<String>,
    pages: BTreeMap<String, Page>,
    revoked: BTreeSet<u8>,
    next_page: usize,
    version: Option<StateVersion>,
    events: VecDeque<TransportEvent>,
    inbox: Option<QueryId>,
    delivered: Option<Vec<String>>,
    offline: bool,
    counters: Counters,
}

impl Model {
    fn dirty(&self) -> Vec<String> {
        self.pages
            .iter()
            .filter(|(_, page)| page.dirty)
            .map(|(id, _)| id.clone())
            .take(remote::page::INBOX_PAGES)
            .collect()
    }

    fn page_id(&mut self) -> String {
        self.next_page += 1;
        format!("p{:06}", self.next_page)
    }

    /// The rows a full re-run of the page's window returns, or none when it is refused.
    fn window(&self, page: &Page) -> Vec<(String, Row)> {
        if self.revoked.contains(&page.group) {
            return Vec::new();
        }
        self.rows
            .iter()
            .filter(|(id, row)| row.group == page.group && page.contains(id))
            .map(|(id, row)| (id.clone(), row.clone()))
            .collect()
    }

    fn write(&mut self, id: &str, row: Option<Row>) {
        let before = self.rows.get(id).map(|row| row.group);
        let after = row.as_ref().map(|row| row.group);
        for page in self.pages.values_mut() {
            if (Some(page.group) == before || Some(page.group) == after) && page.contains(id) {
                page.dirty = true;
            }
        }
        self.ever.insert(id.to_owned());
        match row {
            Some(row) => self.rows.insert(id.to_owned(), row),
            None => self.rows.remove(id),
        };
        self.publish(Vec::new());
    }

    fn access(&mut self, group: u8, granted: bool) {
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
        self.publish(Vec::new());
    }

    fn online(&mut self) {
        self.offline = false;
        self.publish(Vec::new());
    }

    /// Emits a transition carrying `leading` events first and the inbox when its value changed.
    fn publish(&mut self, leading: Vec<TransportEvent>) {
        self.events.extend(leading);
        if self.offline {
            return;
        }
        let Some(query_id) = self.inbox else { return };
        let dirty = self.dirty();
        if self.delivered.as_ref() == Some(&dirty) {
            return;
        }
        self.delivered = Some(dirty.clone());
        self.counters.inbox_results += 1;
        let value = Value::try_from(json!({ "pageIds": dirty })).unwrap();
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

    fn transition(
        &mut self,
        query_set: Option<remote::sync::QuerySetVersion>,
        modifications: Vec<StateModification>,
    ) -> StateVersion {
        let start = self.version.unwrap_or_else(StateVersion::initial);
        let end = StateVersion {
            query_set: query_set.unwrap_or(start.query_set),
            ts: start.ts.succ().unwrap(),
            ..start
        };
        self.version = Some(end);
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

    fn serve(&mut self, request: &JsonValue) -> JsonValue {
        let answers = match request["kind"].as_str().unwrap() {
            "open" => {
                let args = &request["args"];
                let group = whole(&args["group"]).parse().unwrap();
                let items = whole(&args["paginationOpts"]["numItems"]).parse().unwrap();
                let after = request["after"]
                    .as_str()
                    .and_then(|after| self.pages.get(after))
                    .and_then(|page| page.through.clone());
                let mut page = Page {
                    group,
                    after,
                    through: None,
                    members: Vec::new(),
                    dirty: false,
                };
                let window = self.window(&page);
                if window.len() > items {
                    page.through = window.get(items - 1).map(|(id, _)| id.clone());
                }
                let id = self.page_id();
                self.pages.insert(id.clone(), page);
                self.run(&id, false)
            }
            "rerun" => {
                self.counters.reruns += 1;
                let ids = request["pageIds"].as_array().unwrap().clone();
                self.counters.rerun_pages += ids.len();
                ids.iter()
                    .flat_map(|id| {
                        let id = id.as_str().unwrap();
                        if self.pages.contains_key(id) {
                            self.run(id, true)
                        } else {
                            vec![json!({ "pageId": id, "closed": true })]
                        }
                    })
                    .collect()
            }
            _ => {
                let id = request["pageId"].as_str().unwrap();
                self.pages.remove(id);
                vec![json!({ "pageId": id, "closed": true })]
            }
        };
        json!({ "pages": answers })
    }

    /// Runs a held page over its window, splitting one past `2B` rows.
    fn run(&mut self, id: &str, split: bool) -> Vec<JsonValue> {
        let page = self.pages[id].clone();
        let prior = page.members.iter().cloned().collect::<BTreeMap<_, _>>();
        if self.revoked.contains(&page.group) {
            let held = self.pages.get_mut(id).unwrap();
            held.members.clear();
            held.dirty = false;
            let removed = prior
                .keys()
                .map(|row| json!({ "table": "t", "rowId": row }))
                .collect::<Vec<_>>();
            return vec![json!({ "pageId": id, "refused": "not a member", "removed": removed })];
        }
        let window = self.window(&page);
        let mut pieces: Vec<(Page, Vec<(String, Row)>)> = Vec::new();
        let mut pending = None;
        let mut rest = window.as_slice();
        let mut after = page.after.clone();
        loop {
            if !split || rest.len() <= 2 * B {
                pieces.push((Page { after, ..page }, rest.to_vec()));
                break;
            }
            if pieces.len() == PIECES - 1 {
                pending = Some(Page {
                    after,
                    members: Vec::new(),
                    dirty: true,
                    ..page
                });
                break;
            }
            let (head, tail) = rest.split_at(B);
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
            .map(|row| json!({ "table": "t", "rowId": row }))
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
            let changes = rows
                .iter()
                .filter(|(row, value)| prior.get(row) != Some(&value.hash()))
                .map(|(row, value)| {
                    json!({
                        "op": "put",
                        "table": "t",
                        "rowId": row,
                        "plainHash": value.hash(),
                        "fields": { "group": value.group.to_string(), "title": value.title },
                    })
                })
                .collect::<Vec<_>>();
            answers.push(json!({
                "pageId": piece_id,
                "members": rows.iter().map(|(row, _)| json!({ "table": "t", "rowId": row })).collect::<Vec<_>>(),
                "changes": changes,
                "merge": [],
                "removed": if index == 0 { removed.clone() } else { Vec::new() },
                "continueCursor": piece.through,
            }));
            self.pages.insert(piece_id, piece);
        }
        if let Some(pending) = pending {
            let pending_id = self.page_id();
            self.pages.insert(pending_id.clone(), pending);
            answers.push(json!({ "pageId": pending_id, "pending": true }));
        }
        answers
    }

    fn receive(&mut self, message: &ClientMessage) {
        match message {
            ClientMessage::ModifyQuerySet {
                new_version,
                modifications,
                ..
            } => {
                let mut added = false;
                for modification in modifications {
                    match modification {
                        QuerySetModification::Add(query)
                            if query.args.get().contains("\"inbox\"") =>
                        {
                            self.counters.query_adds += 1;
                            self.inbox = Some(query.query_id);
                            self.delivered = None;
                            added = true;
                        }
                        QuerySetModification::Add(_) => self.counters.query_adds += 1,
                        QuerySetModification::Remove { query_id } => {
                            if self.inbox == Some(*query_id) {
                                self.inbox = None;
                            }
                        }
                    }
                }
                self.transition(Some(*new_version), Vec::new());
                if added {
                    self.publish(Vec::new());
                }
            }
            ClientMessage::Mutation {
                request_id, args, ..
            } => {
                let args: JsonValue = serde_json::from_str(args.get()).unwrap();
                let request = args
                    .get(0)
                    .map_or(&args["request"], |first| &first["request"])
                    .clone();
                let answer = self.serve(&request);
                let start = self.version.unwrap_or_else(StateVersion::initial);
                let ts = start.ts.succ().unwrap();
                self.events.push_back(TransportEvent::ServerMessage(
                    ServerMessage::MutationResponse {
                        request_id: *request_id,
                        result: FunctionResult::Value(Value::try_from(answer).unwrap()),
                        ts: Some(ts),
                        log_lines: LogLinesMessage(Vec::new()),
                    },
                ));
                let before = self.delivered.clone();
                self.publish(Vec::new());
                if self.delivered == before {
                    self.transition(None, Vec::new());
                }
            }
            _ => {}
        }
    }
}

/// A whole number the wire carried as a double, as its decimal digits.
fn whole(value: &JsonValue) -> String {
    format!("{}", value.as_f64().unwrap())
}

struct Deployment {
    model: Arc<Mutex<Model>>,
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
        future::ready(Ok(())).boxed()
    }

    fn send(&mut self, message: ClientMessage) -> BoxFuture<'_, RemoteResult<()>> {
        self.lock().receive(&message);
        future::ready(Ok(())).boxed()
    }

    fn receive(&mut self, _timeout: Duration) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        let event = self
            .lock()
            .events
            .pop_front()
            .unwrap_or(TransportEvent::Timeout);
        future::ready(Ok(event)).boxed()
    }

    fn receive_wait(&mut self) -> BoxFuture<'_, RemoteResult<TransportEvent>> {
        match self.lock().events.pop_front() {
            Some(event) => future::ready(Ok(event)).boxed(),
            None => future::pending().boxed(),
        }
    }

    fn arm_wake(&mut self, _delay: Duration) {}

    fn close(&mut self) -> BoxFuture<'_, RemoteResult<()>> {
        future::ready(Ok(())).boxed()
    }
}

/// A device holding pages through the lane, over the model deployment.
struct Device {
    driver: RemoteDriver,
    lane: RowsLane,
    model: Arc<Mutex<Model>>,
}

impl Device {
    fn new(name: &str, model: Model) -> Self {
        let model = Arc::new(Mutex::new(model));
        let mut driver = test_driver(
            test_store(name),
            Deployment {
                model: Arc::clone(&model),
            },
        );
        let mut lane = RowsLane::default();
        task::block_on(lane.subscribe(&mut driver.session)).unwrap();
        let mut device = Self {
            driver,
            lane,
            model,
        };
        device.drain();
        device
    }

    fn model(&self) -> std::sync::MutexGuard<'_, Model> {
        self.model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Receives what the deployment sent, then re-runs until the inbox reads empty.
    fn drain(&mut self) -> RemoteTick {
        while !self.model().events.is_empty() {
            task::block_on(
                self.driver
                    .session
                    .receive_once(&mut self.driver.pushes, Duration::ZERO),
            )
            .unwrap();
        }
        task::block_on(self.lane.drain(
            &mut self.driver.session,
            &mut self.driver.pushes,
            &mut self.driver.subscriptions,
        ))
        .unwrap()
    }

    fn open(&mut self, group: u8, items: usize, after: Option<String>) -> Vec<String> {
        let (opened, _) = task::block_on(self.lane.open(
            &mut self.driver.session,
            &mut self.driver.pushes,
            &mut self.driver.subscriptions,
            "t:list",
            json!({ "group": group, "paginationOpts": { "numItems": items, "cursor": null } }),
            after,
        ))
        .unwrap();
        opened.into_iter().map(|opened| opened.page_id).collect()
    }

    fn close(&mut self, page_id: &str) {
        task::block_on(
            self.lane
                .close(&mut self.driver.session, &mut self.driver.pushes, page_id),
        )
        .unwrap();
    }

    /// Each held page's rows in the store, by id, with their fields.
    fn held(&self, page_id: &str) -> BTreeMap<String, Row> {
        let store = self.driver.db();
        store
            .remote()
            .member()
            .list(&RowsLane::key(page_id))
            .unwrap()
            .into_iter()
            .map(|member| {
                let row = Self::row(&store, &member.server_document_id)
                    .expect("a member's document is in the store");
                (member.server_document_id, row)
            })
            .collect()
    }

    fn row(store: &storage::EmbeddedStore, id: &str) -> Option<Row> {
        let local = store.id().local().read("t", id).unwrap()?;
        let row = store.doc().read("t", &local).unwrap()?;
        let json: JsonValue =
            serde_json::from_str(&storage::testkit::text(&row.document().unwrap())).unwrap();
        Some(Row {
            group: json["group"].as_str()?.parse().ok()?,
            title: json["title"].as_str()?.to_owned(),
        })
    }
}

fn seeded(groups: u8, rows: usize) -> Model {
    let mut model = Model::default();
    for group in 0..groups {
        for index in 0..rows {
            model.rows.insert(
                format!("r{:06}", index * 100 + usize::from(group)),
                Row {
                    group,
                    title: "0".to_owned(),
                },
            );
        }
    }
    model
}

/// Opens a tiling of `pages` pages of `B` rows over `group`, and answers their ids.
fn tile(device: &mut Device, group: u8, pages: usize) -> Vec<String> {
    let mut ids = Vec::new();
    for _ in 0..pages {
        ids.extend(device.open(group, B, ids.last().cloned()));
    }
    ids
}

fn tail(pages: usize) -> (usize, usize, usize, usize) {
    let mut device = Device::new(&format!("rows-tail-{pages}.db"), seeded(1, pages * B));
    let ids = tile(&mut device, 0, pages);
    let target = ids[pages / 2].clone();
    let row = device.model().pages[&target].members[0].0.clone();
    device.model().counters = Counters::default();
    device.model().write(
        &row,
        Some(Row {
            group: 0,
            title: "renamed".to_owned(),
        }),
    );
    let tick = device.drain();
    assert_eq!(device.held(&target)[&row].title, "renamed");
    let counters = &device.model().counters;
    (
        counters.reruns,
        counters.rerun_pages,
        counters.inbox_results,
        tick.rows_applied,
    )
}

#[test]
fn one_change_re_runs_its_one_page_once_whatever_the_replica_holds() {
    let small = tail(4);
    let large = tail(40);
    assert_eq!(small, (1, 1, 2, 1));
    assert_eq!(small, large);
}

fn reconnect(commits: usize) -> (usize, usize, usize, usize, usize) {
    const DIRTY: usize = 8;
    let mut device = Device::new(&format!("rows-reconnect-{commits}.db"), seeded(1, 20 * B));
    let ids = tile(&mut device, 0, 20);
    let touched = ids
        .iter()
        .step_by(2)
        .take(DIRTY)
        .map(|id| device.model().pages[id].members[0].0.clone())
        .collect::<Vec<_>>();
    let mut model = device.model();
    model.offline = true;
    model.counters = Counters::default();
    for commit in 0..commits {
        let row = &touched[commit % DIRTY];
        let title = format!("{}", commit / DIRTY);
        model.write(row, Some(Row { group: 0, title }));
    }
    model.online();
    drop(model);
    let tick = device.drain();
    for id in &ids {
        assert!(!device.model().pages[id].dirty);
    }
    let counters = &device.model().counters;
    (
        counters.reruns,
        counters.rerun_pages,
        counters.rows_returned,
        counters.inbox_results,
        tick.rows_applied,
    )
}

#[test]
fn a_reconnect_re_runs_the_dirty_pages_once_however_long_it_was_offline() {
    let short = reconnect(1_000);
    let long = reconnect(10_000);
    assert_eq!(short, (2, 8, 8, 3, 8));
    assert_eq!(short, long);
}

fn subscriptions(pages: usize) -> (usize, usize, usize) {
    let mut model = seeded(1, pages * B);
    let ids = model.rows.keys().cloned().collect::<Vec<_>>();
    let mut held = Vec::new();
    for chunk in ids.chunks(B) {
        let id = model.page_id();
        let page = Page {
            group: 0,
            after: held
                .last()
                .and_then(|last: &String| model.pages[last].through.clone()),
            through: chunk.last().cloned(),
            members: Vec::new(),
            dirty: false,
        };
        model.pages.insert(id.clone(), page);
        held.push(id);
    }
    let mut device = Device::new(&format!("rows-subscriptions-{pages}.db"), model);
    for id in &held {
        device.lane.pages.insert(
            id.clone(),
            HeldPage {
                function: "t:list".to_owned(),
                args: json!({ "group": 0 }),
            },
        );
    }
    let mut per_change = Vec::new();
    for change in 0..3 {
        let row = ids[change * ids.len() / 3].clone();
        let before = device.model().counters.inbox_results;
        device.model().write(
            &row,
            Some(Row {
                group: 0,
                title: format!("{change}"),
            }),
        );
        per_change.push(device.model().counters.inbox_results - before);
        device.drain();
    }
    assert!(per_change.iter().all(|results| *results == 1));
    let counters = &device.model().counters;
    (counters.query_adds, counters.reruns, counters.inbox_results)
}

#[test]
fn a_replica_holds_one_subscription_whatever_pages_it_holds() {
    let small = subscriptions(1_000);
    let large = subscriptions(10_000);
    assert_eq!(small, (1, 3, 7));
    assert_eq!(small, large);
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Open,
    Next,
    Close,
    Insert,
    Rename,
    Move,
    Delete,
    Revoke,
    Grant,
    Offline,
    Drain,
}

const STEPS: [Step; 13] = [
    Step::Open,
    Step::Insert,
    Step::Insert,
    Step::Next,
    Step::Close,
    Step::Insert,
    Step::Rename,
    Step::Move,
    Step::Delete,
    Step::Revoke,
    Step::Grant,
    Step::Offline,
    Step::Drain,
];

/// One drawn step of the consistency law.
fn step(device: &mut Device, tc: &hegel::TestCase) {
    let step = STEPS[tc.draw(gs::integers::<usize>().max_value(STEPS.len() - 1))];
    let group = tc.draw(gs::integers::<u8>().max_value(1));
    let offline = device.model().offline;
    let rows = device.model().rows.keys().cloned().collect::<Vec<_>>();
    match step {
        Step::Open if !offline => {
            let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
            device.open(group, items, None);
        }
        Step::Next if !offline => {
            let continued = device
                .model()
                .pages
                .iter()
                .filter(|(_, page)| page.through.is_some())
                .map(|(id, page)| (id.clone(), page.group))
                .collect::<Vec<_>>();
            if !continued.is_empty() {
                let (after, group) = tc.draw(gs::sampled_from(continued));
                let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(3));
                device.open(group, items, Some(after));
            }
        }
        Step::Close if !offline => {
            let held = device.lane.pages.keys().cloned().collect::<Vec<_>>();
            if !held.is_empty() {
                device.close(&tc.draw(gs::sampled_from(held)));
            }
        }
        Step::Insert => {
            let slot = tc.draw(gs::integers::<u32>().max_value(499));
            let title = tc.draw(gs::text().max_size(3));
            device
                .model()
                .write(&format!("r{slot:06}"), Some(Row { group, title }));
        }
        Step::Rename | Step::Move | Step::Delete if !rows.is_empty() => {
            let id = tc.draw(gs::sampled_from(rows));
            let row = match step {
                Step::Delete => None,
                Step::Move => Some(Row {
                    group,
                    ..device.model().rows[&id].clone()
                }),
                _ => Some(Row {
                    title: tc.draw(gs::text().max_size(3)),
                    ..device.model().rows[&id].clone()
                }),
            };
            device.model().write(&id, row);
        }
        Step::Revoke => device.model().access(group, false),
        Step::Grant => device.model().access(group, true),
        Step::Offline => {
            let mut model = device.model();
            if model.offline {
                model.online();
            } else {
                model.offline = true;
            }
        }
        Step::Drain if !offline => {
            device.drain();
        }
        _ => {}
    }
}

/// Once the inbox reads empty, every page the device holds holds exactly what a full re-run of
/// it returns, and no row outlives every page that returned it.
#[test]
fn an_empty_inbox_leaves_every_held_page_equal_to_a_full_re_run() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut device = Device::new("rows-consistency.db", seeded(2, 4));
        let steps = tc.draw(gs::integers::<usize>().min_value(4).max_value(32));
        for _ in 0..steps {
            step(&mut device, &tc);
        }
        device.model().online();
        device.drain();
        let model = device.model();
        assert_eq!(
            device.lane.pages.keys().cloned().collect::<BTreeSet<_>>(),
            model.pages.keys().cloned().collect::<BTreeSet<_>>(),
            "the device holds exactly the pages the deployment holds for it"
        );
        let mut returned = BTreeMap::new();
        for (id, page) in &model.pages {
            assert!(!page.dirty, "page {id} is dirty behind an empty inbox");
            let expected = model.window(page).into_iter().collect::<BTreeMap<_, _>>();
            assert_eq!(
                device.held(id),
                expected,
                "page {id} differs from a full re-run"
            );
            returned.extend(expected);
        }
        let store = device.driver.db();
        for id in &model.ever {
            assert_eq!(
                Device::row(&store, id),
                returned.get(id).cloned(),
                "row {id} is held by exactly the pages that return it"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A page that grew past `2B` rows splits: its later pieces hold the rows it held before, and
/// the remainder past the pieces re-runs from the inbox.
#[test]
fn a_split_hands_its_rows_to_its_pieces() {
    let mut device = Device::new("rows-split.db", seeded(1, 3));
    let [page] = device.open(0, 3, None).try_into().unwrap();
    for index in 1..=9 {
        device.model().write(
            &format!("r0002{index:02}"),
            Some(Row {
                group: 0,
                title: "new".to_owned(),
            }),
        );
    }
    device.drain();
    let model = device.model();
    assert!(model.pages.len() > PIECES, "the page split past its pieces");
    let mut held = BTreeMap::new();
    for (id, piece) in &model.pages {
        let expected = model.window(piece).into_iter().collect::<BTreeMap<_, _>>();
        assert_eq!(device.held(id), expected, "piece {id} of {page}");
        held.extend(expected);
    }
    assert_eq!(held.len(), 12);
}
