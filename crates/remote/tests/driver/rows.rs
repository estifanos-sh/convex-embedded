//! Row sync through the actor's own turn, against a model deployment: the scope's replicated
//! queries are held as pages, one inbox subscription per replica lists the dirty ones, they re-run
//! in batches of six through the write queue, and a device whose inbox reads empty holds exactly
//! what a full re-run of every page returns, across restarts. Every count comes from the model's
//! counters, never the clock.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use hegel::generators as gs;
use serde_json::{json, Value as JsonValue};

use remote::driver::rows::RowsLane;
use remote::sync::{QueryId, StateModification};

use super::*;

/// Rows per page in the model; a page past twice this splits.
const B: usize = 1;
/// Pieces one split writes before it leaves the rest as one dirty page.
const PIECES: usize = 3;
const FUNCTION: &str = "t:list";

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
    opens: usize,
    closes: usize,
    reruns: usize,
    rerun_pages: usize,
    rows_returned: usize,
    rebases: usize,
}

/// The deployment: rows, the pages the replica holds, and the one inbox it publishes.
#[derive(Default)]
struct Model {
    rows: BTreeMap<String, Row>,
    /// Every row id ever written, deleted ones included.
    ever: BTreeSet<String>,
    pages: BTreeMap<String, Page>,
    revoked: BTreeSet<u8>,
    next_page: usize,
    version: Option<StateVersion>,
    /// The newest commit timestamp, which a new session's versions continue from.
    clock: Option<remote::sync::Timestamp>,
    events: VecDeque<TransportEvent>,
    /// The row-sync epoch; `rotate` moves it and collects every page.
    epoch: i64,
    /// The replicas whose pages a removal asked the deployment to collect.
    removed: Vec<String>,
    inbox: Option<QueryId>,
    /// The epoch the inbox subscription asked at.
    inbox_epoch: i64,
    delivered: Option<Vec<String>>,
    offline: bool,
    /// A write that commits just after the next re-run reads its pages, before the inbox
    /// subscription runs again: it dirties a page the re-run cleaned, so the inbox lists again
    /// what it listed before the re-run.
    racing: Option<(String, Row)>,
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
        self.publish();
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
        self.publish();
    }

    /// An operator's `rows.rotate`: every replica is behind, and the old epoch's pages go.
    fn rotate(&mut self) {
        self.epoch += 1;
        self.pages.clear();
        self.publish();
    }

    fn rebase(&mut self) -> JsonValue {
        self.counters.rebases += 1;
        json!({ "code": "EMBEDDED_REBASE", "epoch": remote::Number::encode(self.epoch) })
    }

    fn online(&mut self) {
        self.offline = false;
        self.publish();
    }

    /// Emits a transition carrying the inbox when its value changed.
    fn publish(&mut self) {
        if self.offline {
            return;
        }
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
        let value = Value::try_from(answer).unwrap();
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
            ts: self.tick(),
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
                let group = whole(&args["group"]).parse().unwrap();
                let items = whole(&args["paginationOpts"]["numItems"]).parse().unwrap();
                let mut page = Page {
                    group,
                    after: None,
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
            Some("rerun") => {
                self.counters.reruns += 1;
                let ids = request["pageIds"].as_array().unwrap().clone();
                self.counters.rerun_pages += ids.len();
                let answers: Vec<JsonValue> = ids
                    .iter()
                    .flat_map(|id| {
                        let id = id.as_str().unwrap();
                        if self.pages.contains_key(id) {
                            self.run(id, true)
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
            let removed = if index == 0 { removed.as_slice() } else { &[] };
            answers.push(Self::answer(
                &piece_id,
                &rows,
                &prior,
                removed,
                piece.through.as_deref(),
            ));
            self.pages.insert(piece_id, piece);
        }
        if let Some(pending) = pending {
            let pending_id = self.page_id();
            self.pages.insert(pending_id.clone(), pending);
            answers.push(json!({ "pageId": pending_id, "pending": true }));
        }
        answers
    }

    /// One page's answer: every member named, full documents only for rows whose hash changed.
    fn answer(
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
                    "table": "t",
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
                    json!({ "path": format!("/page/{index}"), "table": "t", "rowId": row })
                })
                .collect::<Vec<_>>();
        json!({
            "pageId": page_id,
            "members": rows.iter().map(|(row, _)| json!({ "table": "t", "rowId": row })).collect::<Vec<_>>(),
            "changes": changes,
            "merge": [],
            "result": { "page": rows.iter().map(|_| JsonValue::Null).collect::<Vec<_>>() },
            "resultRows": paths,
            "removed": removed,
            "continueCursor": through,
        })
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
                            let args: JsonValue = serde_json::from_str(query.args.get()).unwrap();
                            let request = args
                                .get(0)
                                .map_or(&args["request"], |first| &first["request"]);
                            self.inbox_epoch = request["epoch"]
                                .as_f64()
                                .and_then(remote::Number::decode)
                                .unwrap();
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
                    self.publish();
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
                let ts = self.tick();
                self.events.push_back(TransportEvent::ServerMessage(
                    ServerMessage::MutationResponse {
                        request_id: *request_id,
                        result: FunctionResult::Value(Value::try_from(answer).unwrap()),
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

/// The scope entry for the first page of `group`, `items` rows long.
fn subscription(group: u8, items: usize) -> RemoteSubscription {
    RemoteSubscription {
        pull_fn: FUNCTION.to_owned(),
        pull_args: json!({ "group": group, "paginationOpts": { "numItems": items, "cursor": null } }),
        result_cache_key: format!("result:{group}:{items}"),
        cursor: None,
    }
}

/// A device whose app holds replicated queries: its scope is all the lane is told.
struct Device {
    driver: Option<RemoteDriver>,
    path: std::path::PathBuf,
    scope: Vec<RemoteSubscription>,
    model: Arc<Mutex<Model>>,
}

impl Device {
    fn new(name: &str, model: Model) -> Self {
        let model = Arc::new(Mutex::new(model));
        let path = storage::testkit::Scratch::path(name);
        let store = Self::store(&path);
        let mut device = Self {
            driver: None,
            path,
            scope: Vec::new(),
            model,
        };
        device.start(store);
        device
    }

    fn store(path: &std::path::Path) -> Arc<storage::EmbeddedStore> {
        let store = Arc::new(storage::EmbeddedStore::open(path.to_str().unwrap(), "", "").unwrap());
        store.setup(&storage::testkit::schema()).unwrap();
        store
    }

    fn start(&mut self, store: Arc<storage::EmbeddedStore>) {
        let mut config = test_config();
        config.pages = true;
        let mut driver = RemoteDriver::open(
            config,
            NativeStore::new(store),
            Deployment {
                model: Arc::clone(&self.model),
            },
            SystemClock::default(),
            remote::testkit::Unreachable,
        );
        driver
            .scope(RemoteScope {
                subscriptions: self.scope.clone(),
            })
            .unwrap();
        self.driver = Some(driver);
        self.settle();
    }

    /// Closes the device and opens it again over the same store; the deployment kept everything.
    fn restart(&mut self) {
        let driver = self.driver.take().unwrap();
        let store = driver.db();
        drop(driver);
        store.close().unwrap();
        drop(store);
        self.restart_closed();
    }

    /// Opens the device again over its closed store.
    fn restart_closed(&mut self) {
        let mut model = self.model();
        model.inbox = None;
        model.delivered = None;
        model.version = None;
        model.events.clear();
        drop(model);
        let store = Self::store(&self.path);
        self.start(store);
    }

    fn driver(&mut self) -> &mut RemoteDriver {
        self.driver.as_mut().unwrap()
    }

    fn model(&self) -> std::sync::MutexGuard<'_, Model> {
        self.model
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Adds a replicated query to the app's scope.
    fn hold(&mut self, group: u8, items: usize) -> RemoteTick {
        let entry = subscription(group, items);
        if !self.scope.contains(&entry) {
            self.scope.push(entry);
        }
        self.write_scope()
    }

    /// Drops a replicated query from the app's scope, and its retained result with it, as the
    /// host does once the query's last watcher leaves.
    fn drop_query(&mut self, index: usize) -> RemoteTick {
        let entry = self.scope.remove(index);
        self.driver()
            .db()
            .result()
            .delete(&entry.result_cache_key)
            .unwrap();
        self.write_scope()
    }

    fn write_scope(&mut self) -> RemoteTick {
        let scope = RemoteScope {
            subscriptions: self.scope.clone(),
        };
        self.driver().scope(scope).unwrap();
        self.settle()
    }

    fn settled(&mut self) -> bool {
        let events = self.model().events.is_empty();
        let driver = self.driver();
        events
            && driver.subscriptions.writes.active.is_none()
            && driver.subscriptions.writes.pending.is_empty()
            && !driver.rows.unobserved(&driver.session)
    }

    /// Runs the actor's pull turns until the deployment has nothing more to say and every page
    /// write has landed.
    fn settle(&mut self) -> RemoteTick {
        let mut settled = RemoteTick::default();
        for _ in 0..1_000 {
            let tick = task::block_on(self.driver().pull(|| false)).unwrap();
            settled.rows_applied += tick.rows_applied;
            settled.pull_attempted += tick.pull_attempted;
            if self.settled() {
                return settled;
            }
        }
        panic!("the device never settled");
    }

    /// The pages the device holds.
    fn pages(&mut self) -> BTreeSet<String> {
        self.driver().rows.pages.keys().cloned().collect()
    }

    /// Each held page's rows in the store, by id, with their fields.
    fn held(&mut self, page_id: &str) -> BTreeMap<String, Row> {
        let store = self.driver().db();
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

    /// The page the deployment holds for `group`'s first page.
    fn page_of(&self, group: u8) -> String {
        self.model()
            .pages
            .iter()
            .find(|(_, page)| page.group == group && page.after.is_none())
            .map(|(id, _)| id.clone())
            .unwrap()
    }
}

/// `groups` groups of `rows` rows each.
fn seeded(groups: u8, rows: usize) -> Model {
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

/// A device holding one page of `B` rows over each of `groups` groups.
fn holding(name: &str, groups: u8) -> Device {
    let mut device = Device::new(name, seeded(groups, B));
    for group in 0..groups {
        device.scope.push(subscription(group, B));
    }
    device.write_scope();
    device
}

fn tail(groups: u8) -> (usize, usize, usize, usize) {
    let mut device = holding(&format!("rows-tail-{groups}.db"), groups);
    let target = device.page_of(groups / 2);
    let row = device.model().pages[&target].members[0].0.clone();
    device.model().counters = Counters::default();
    device.model().write(
        &row,
        Some(Row {
            group: groups / 2,
            title: "renamed".to_owned(),
        }),
    );
    let tick = device.settle();
    assert_eq!(device.held(&target)[&row].title, "renamed");
    let counters = &device.model().counters;
    (
        counters.reruns,
        counters.rerun_pages,
        counters.inbox_results,
        tick.rows_applied,
    )
}

/// `pull.attempted` counts every query result a turn staged, whichever path carried it: a page
/// opened or re-run is a pull, as a live subscription's result is.
#[test]
fn a_page_answer_counts_as_a_pull() {
    let mut device = Device::new("rows-pull-count.db", seeded(3, B));
    for group in 0..3 {
        device.scope.push(subscription(group, B));
    }
    assert_eq!(device.write_scope().pull_attempted, 3);

    let target = device.page_of(1);
    let row = device.model().pages[&target].members[0].0.clone();
    device.model().write(
        &row,
        Some(Row {
            group: 1,
            title: "renamed".to_owned(),
        }),
    );
    assert_eq!(device.settle().pull_attempted, 1);
}

#[test]
fn one_change_re_runs_its_one_page_once_whatever_the_replica_holds() {
    let small = tail(4);
    let large = tail(40);
    assert_eq!(small, (1, 1, 2, 1));
    assert_eq!(small, large);
}

fn raced(groups: u8) -> (usize, usize, usize) {
    let mut device = holding(&format!("rows-raced-{groups}.db"), groups);
    let group = groups / 2;
    let target = device.page_of(group);
    let row = device.model().pages[&target].members[0].0.clone();
    device.model().counters = Counters::default();
    device.model().racing = Some((
        row.clone(),
        Row {
            group,
            title: "raced".to_owned(),
        },
    ));
    device.model().write(
        &row,
        Some(Row {
            group,
            title: "renamed".to_owned(),
        }),
    );
    let tick = device.settle();
    assert_eq!(device.held(&target)[&row].title, "raced");
    let counters = &device.model().counters;
    (counters.reruns, counters.rerun_pages, tick.rows_applied)
}

/// A page dirtied again after its re-run read it, before the inbox subscription ran again, is
/// listed by an inbox result equal to the one the re-run took up; the lane re-runs it once more.
#[test]
fn a_page_dirtied_during_its_re_run_is_re_run_again() {
    let small = raced(4);
    let large = raced(40);
    assert_eq!(small, (2, 2, 2));
    assert_eq!(small, large);
}

fn reconnect(commits: usize) -> (usize, usize, usize, usize, usize, usize) {
    const DIRTY: usize = 8;
    let mut device = holding(&format!("rows-reconnect-{commits}.db"), 20);
    let touched = (0..DIRTY)
        .map(|index| {
            let page = device.page_of(u8::try_from(index * 2).unwrap());
            device.model().pages[&page].members[0].0.clone()
        })
        .collect::<Vec<_>>();
    let mut model = device.model();
    model.offline = true;
    model.counters = Counters::default();
    for commit in 0..commits {
        let row = &touched[commit % DIRTY];
        let group = model.rows[row].group;
        let title = format!("{}", commit / DIRTY);
        model.write(row, Some(Row { group, title }));
    }
    model.online();
    drop(model);
    let tick = device.settle();
    assert!(device.model().pages.values().all(|page| !page.dirty));
    let counters = &device.model().counters;
    (
        counters.opens,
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
    assert_eq!(short, (0, 2, 8, 8, 3, 8));
    assert_eq!(short, long);
}

/// A device whose store already holds `pages` pages, restored at open, beside a deployment that
/// holds them clean.
fn subscriptions(pages: usize) -> (usize, usize, usize, usize) {
    let path = storage::testkit::Scratch::path(&format!("rows-subscriptions-{pages}.db"));
    let mut model = Model::default();
    let mut scope = Vec::new();
    let store = Device::store(&path);
    for index in 0..pages {
        let group = u8::try_from(index % 200).unwrap();
        let items = index / 200 + 1;
        let entry = subscription(group, items);
        let row = format!("r{index:06}");
        model.rows.insert(
            row.clone(),
            Row {
                group,
                title: "0".to_owned(),
            },
        );
        let id = model.page_id();
        model.pages.insert(
            id.clone(),
            Page {
                group,
                after: index.checked_sub(1).map(|below| format!("r{below:06}")),
                through: Some(row),
                members: Vec::new(),
                dirty: false,
            },
        );
        let page = storage::RemotePageWrite {
            subscription: RowsLane::key(&id),
            members: Vec::new(),
            projections: Vec::new(),
            merge: Vec::new(),
            blobs: Vec::new(),
            cursor: None,
            received_time: 0,
            result: None,
        };
        let receipt = WriteQueue::receipt(&page).unwrap();
        let remote = store.remote();
        remote
            .page()
            .attempt()
            .write(&page.subscription, &receipt.page_id)
            .unwrap();
        remote
            .held()
            .write(
                &page,
                &receipt,
                &storage::RemoteHeldPage {
                    subscription: RowsLane::key(&id),
                    scope: remote::driver::testkit::remote_subscription_key(&entry).unwrap(),
                    function: FUNCTION.to_owned(),
                    args: entry.pull_args.to_string(),
                    position: String::new(),
                    result: None,
                    epoch: 0,
                },
            )
            .unwrap();
        scope.push(entry);
    }
    store.close().unwrap();
    drop(store);
    let store = Device::store(&path);
    let rows = model.rows.keys().cloned().collect::<Vec<_>>();
    let model = Arc::new(Mutex::new(model));
    let mut device = Device {
        driver: None,
        path,
        scope,
        model,
    };
    device.start(store);
    let mut per_change = Vec::new();
    for change in 0..3 {
        let row = rows[change * rows.len() / 3].clone();
        let before = device.model().counters.inbox_results;
        let group = device.model().rows[&row].group;
        device.model().write(
            &row,
            Some(Row {
                group,
                title: format!("{change}"),
            }),
        );
        per_change.push(device.model().counters.inbox_results - before);
        device.settle();
    }
    assert!(per_change.iter().all(|results| *results == 1));
    let counters = &device.model().counters;
    (
        counters.query_adds,
        counters.opens,
        counters.reruns,
        counters.inbox_results,
    )
}

#[test]
fn a_replica_holds_one_subscription_whatever_pages_it_holds() {
    let small = subscriptions(1_000);
    let large = subscriptions(10_000);
    assert_eq!(small, (1, 0, 3, 7));
    assert_eq!(small, large);
}

/// A device reopened over the store it held pages in takes them up without re-reading one: only
/// the pages written while it was closed re-run.
fn restart(groups: u8) -> (usize, usize, usize, usize, usize) {
    let mut device = holding(&format!("rows-restart-{groups}.db"), groups);
    let dirty = [device.page_of(0), device.page_of(1)];
    for page in &dirty {
        let row = device.model().pages[page].members[0].0.clone();
        let group = device.model().rows[&row].group;
        device.model().offline = true;
        device.model().write(
            &row,
            Some(Row {
                group,
                title: "while closed".to_owned(),
            }),
        );
    }
    device.model().offline = false;
    device.model().counters = Counters::default();
    device.restart();
    for page in &dirty {
        assert!(device
            .held(page)
            .values()
            .all(|row| row.title == "while closed"));
    }
    let counters = &device.model().counters;
    (
        counters.query_adds,
        counters.opens,
        counters.reruns,
        counters.rerun_pages,
        counters.rows_returned,
    )
}

#[test]
fn a_restarted_device_resumes_from_its_inbox_without_re_reading_a_clean_page() {
    let small = restart(4);
    let large = restart(40);
    assert_eq!(small, (1, 0, 1, 2, 2));
    assert_eq!(small, large);
}

#[test]
fn an_inbox_page_the_device_does_not_hold_is_closed() {
    let mut device = holding("rows-unknown.db", 2);
    let stranger = {
        let mut model = device.model();
        let id = model.page_id();
        model.pages.insert(
            id.clone(),
            Page {
                group: 0,
                after: None,
                through: None,
                members: Vec::new(),
                dirty: true,
            },
        );
        model.counters = Counters::default();
        model.publish();
        id
    };
    device.settle();
    let model = device.model();
    assert!(!model.pages.contains_key(&stranger));
    assert_eq!(
        (model.counters.closes, model.counters.reruns),
        (1, 0),
        "the stranger is closed, never re-run"
    );
}

#[test]
fn a_page_answers_its_scope_entry_s_retained_result() {
    let mut device = Device::new("rows-result.db", seeded(1, 3));
    device.hold(0, 3);
    let key = subscription(0, 3).result_cache_key;
    let entry = device
        .driver()
        .db()
        .result()
        .read(&key)
        .unwrap()
        .expect("the page's write retains the query's result");
    let paths = String::from_utf8_lossy(&entry.paths).into_owned();
    assert_eq!(paths.matches("\"path\"").count(), 3, "{paths}");
    assert_eq!(entry.function, FUNCTION);
    let pending = device.driver().read_pending().unwrap();
    assert_eq!(pending.scope, 0, "the entry's page has landed");
}

fn responses(changes: usize) -> usize {
    let mut device = holding(&format!("rows-responses-{changes}.db"), 4);
    let page = device.page_of(1);
    let row = device.model().pages[&page].members[0].0.clone();
    for change in 0..changes {
        device.model().write(
            &row,
            Some(Row {
                group: 1,
                title: format!("{change}"),
            }),
        );
        device.settle();
    }
    device.driver().session.mutation_ts.len()
}

#[test]
fn page_mutations_leave_no_response_behind() {
    let small = responses(10);
    let large = responses(100);
    assert_eq!(small, 0);
    assert_eq!(small, large);
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Hold,
    Drop,
    Insert,
    Rename,
    Move,
    Delete,
    Revoke,
    Grant,
    Offline,
    Settle,
    Restart,
    Rotate,
}

const STEPS: [Step; 15] = [
    Step::Hold,
    Step::Hold,
    Step::Insert,
    Step::Insert,
    Step::Drop,
    Step::Insert,
    Step::Rename,
    Step::Move,
    Step::Delete,
    Step::Revoke,
    Step::Grant,
    Step::Offline,
    Step::Settle,
    Step::Restart,
    Step::Rotate,
];

/// One drawn step of the consistency law.
fn step(device: &mut Device, tc: &hegel::TestCase) {
    let step = STEPS[tc.draw(gs::integers::<usize>().max_value(STEPS.len() - 1))];
    let group = tc.draw(gs::integers::<u8>().max_value(1));
    let offline = device.model().offline;
    let rows = device.model().rows.keys().cloned().collect::<Vec<_>>();
    match step {
        Step::Hold if !offline => {
            let items = tc.draw(gs::integers::<usize>().min_value(1).max_value(4));
            device.hold(group, items);
        }
        Step::Drop if !offline && !device.scope.is_empty() => {
            let index = tc.draw(gs::integers::<usize>().max_value(device.scope.len() - 1));
            device.drop_query(index);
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
        Step::Settle if !offline => {
            device.settle();
        }
        Step::Restart if !offline => device.restart(),
        Step::Rotate => device.model().rotate(),
        _ => {}
    }
}

/// Once the inbox reads empty, the device holds a page for every replicated query its app holds,
/// every page holds exactly what a full re-run of it returns, and no row outlives every page that
/// returned it, across restarts.
#[test]
fn an_empty_inbox_leaves_every_held_page_equal_to_a_full_re_run() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut device = Device::new("rows-consistency.db", seeded(2, 4));
        let steps = tc.draw(gs::integers::<usize>().min_value(4).max_value(32));
        for _ in 0..steps {
            step(&mut device, &tc);
        }
        device.model().online();
        device.settle();
        let held = device.pages();
        let model_pages = device.model().pages.clone();
        assert_eq!(
            held,
            model_pages.keys().cloned().collect::<BTreeSet<_>>(),
            "the device holds exactly the pages the deployment holds for it"
        );
        let scopes = device
            .driver()
            .rows
            .pages
            .values()
            .map(|page| page.scope.clone())
            .collect::<BTreeSet<_>>();
        let wanted = device
            .scope
            .iter()
            .map(|entry| remote::driver::testkit::remote_subscription_key(entry).unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            scopes, wanted,
            "every held query has a page, and only those"
        );
        for entry in device.scope.clone() {
            let key = remote::driver::testkit::remote_subscription_key(&entry).unwrap();
            let mut windows = device
                .driver()
                .rows
                .pages
                .iter()
                .filter(|(_, page)| page.scope == key)
                .map(|(id, _)| model_pages[id].clone())
                .collect::<Vec<_>>();
            windows.sort_by(|left, right| left.after.cmp(&right.after));
            let expected = windows
                .iter()
                .flat_map(|page| device.model().window(page))
                .map(|(id, _)| id)
                .collect::<Vec<_>>();
            let retained = device
                .driver()
                .db()
                .result()
                .read(&entry.result_cache_key)
                .unwrap()
                .map(|result| {
                    let paths: JsonValue = serde_json::from_slice(&result.paths).unwrap();
                    paths["rows"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|row| row["rowId"].as_str().unwrap().to_owned())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            assert_eq!(
                retained, expected,
                "the entry's result spans all of its pages"
            );
        }
        let mut returned = BTreeMap::new();
        for (id, page) in &model_pages {
            assert!(!page.dirty, "page {id} is dirty behind an empty inbox");
            let expected = device
                .model()
                .window(page)
                .into_iter()
                .collect::<BTreeMap<_, _>>();
            assert_eq!(
                device.held(id),
                expected,
                "page {id} differs from a full re-run"
            );
            returned.extend(expected);
        }
        let store = device.driver().db();
        let ever = device.model().ever.clone();
        for id in &ever {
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
    device.hold(0, 3);
    let page = device.page_of(0);
    for index in 1..=9 {
        device.model().write(
            &format!("r0002{index:02}"),
            Some(Row {
                group: 0,
                title: "new".to_owned(),
            }),
        );
    }
    device.settle();
    let pieces = device.model().pages.clone();
    assert!(pieces.len() > PIECES, "the page split past its pieces");
    let mut held = BTreeMap::new();
    for (id, piece) in &pieces {
        let expected = device
            .model()
            .window(piece)
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        assert_eq!(device.held(id), expected, "piece {id} of {page}");
        held.extend(expected);
    }
    assert_eq!(held.len(), 12);
}

/// A split entry's retained result spans every piece, in order: watchers see all of its rows.
#[test]
fn a_split_entry_s_retained_result_names_every_piece_s_rows() {
    let mut device = Device::new("rows-split-result.db", seeded(1, 3));
    device.hold(0, 3);
    for index in 1..=9 {
        device.model().write(
            &format!("r0002{index:02}"),
            Some(Row {
                group: 0,
                title: "new".to_owned(),
            }),
        );
        device.settle();
    }
    let expected = device.model().rows.keys().cloned().collect::<Vec<_>>();
    let entry = device
        .driver()
        .db()
        .result()
        .read(&subscription(0, 3).result_cache_key)
        .unwrap()
        .unwrap();
    let paths: JsonValue = serde_json::from_slice(&entry.paths).unwrap();
    let rows = paths["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["path"].as_str().unwrap().to_owned(),
                row["rowId"].as_str().unwrap().to_owned(),
            )
        })
        .collect::<Vec<_>>();
    let named = (0..expected.len())
        .map(|index| (format!("/page/{index}"), expected[index].clone()))
        .collect::<Vec<_>>();
    assert!(device.model().pages.len() > 1, "the entry split");
    assert_eq!(rows, named, "the result names every piece's rows in order");
    let skeleton: JsonValue = serde_json::from_slice(&entry.skeleton).unwrap();
    assert_eq!(skeleton["page"].as_array().unwrap().len(), expected.len());
}

/// A page write a crash cut short is dropped at reopen: the deployment forgets the page, its
/// query opens a fresh one, and the device holds exactly the deployment's pages again.
#[test]
fn a_page_write_lost_to_a_crash_reopens_its_query() {
    let mut device = holding("rows-lost.db", 2);
    let lost = device.page_of(0);
    let key = RowsLane::key(&lost);
    let store = device.driver().db();
    let receipt = store.remote().page().receipt().read(&key).unwrap().unwrap();
    store.close().unwrap();
    let store = Device::store(&device.path);
    store
        .remote()
        .page()
        .attempt()
        .write(&key, &receipt.page_id.replace(['0', '1'], "2"))
        .unwrap();
    store.close().unwrap();
    drop(store);
    device.driver = None;
    device.model().counters = Counters::default();
    device.restart_closed();
    let model = device.model();
    assert!(!model.pages.contains_key(&lost), "the lost page is closed");
    assert_eq!((model.counters.closes, model.counters.opens), (1, 1));
    drop(model);
    assert_eq!(
        device.pages(),
        device
            .model()
            .pages
            .keys()
            .cloned()
            .collect::<BTreeSet<_>>()
    );
    assert_eq!(device.driver().read_pending().unwrap().scope, 0);
}

fn rebase(groups: u8) -> (usize, usize, usize, usize) {
    let mut device = holding(&format!("rows-rebase-{groups}.db"), groups);
    let before = device.pages();
    device.model().counters = Counters::default();
    device.model().rotate();
    device.settle();
    let after = device.pages();
    assert!(after.is_disjoint(&before), "every page is opened again");
    let model_pages = device.model().pages.clone();
    assert_eq!(after, model_pages.keys().cloned().collect::<BTreeSet<_>>());
    for (id, page) in &model_pages {
        let expected = device
            .model()
            .window(page)
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        assert_eq!(device.held(id), expected);
    }
    for key in before {
        assert!(device
            .driver()
            .db()
            .remote()
            .member()
            .list(&RowsLane::key(&key))
            .unwrap()
            .is_empty());
    }
    let counters = &device.model().counters;
    (
        counters.rebases,
        counters.opens,
        counters.closes,
        counters.reruns,
    )
}

/// After `rows.rotate` the replica is answered `EMBEDDED_REBASE`, opens one page per query it
/// holds at the new epoch, and releases the old pages only once the new ones hold their rows.
#[test]
fn a_rotated_epoch_rebases_the_replica_which_opens_its_pages_again() {
    let small = rebase(4);
    let large = rebase(40);
    assert_eq!(small, (1, 4, 0, 0));
    assert_eq!(large, (1, 40, 0, 0));
}

/// The epoch a replica's pages were opened at survives a restart: nothing is opened again.
#[test]
fn a_restarted_replica_keeps_the_epoch_it_rebased_to() {
    let mut device = holding("rows-rebase-restart.db", 3);
    device.model().rotate();
    device.settle();
    let held = device.pages();
    let page = device.page_of(1);
    let row = device.model().pages[&page].members[0].0.clone();
    device.model().offline = true;
    device.model().write(
        &row,
        Some(Row {
            group: 1,
            title: "while closed".to_owned(),
        }),
    );
    device.model().offline = false;
    device.model().counters = Counters::default();
    device.restart();
    assert_eq!(device.held(&page)[&row].title, "while closed");
    let rebases = device.model().counters.rebases;
    let opens = device.model().counters.opens;
    assert_eq!((rebases, opens), (0, 0));
    assert_eq!(device.pages(), held);
}

/// A cleared store's replica, and one a reclaimed replay left, are removed on the deployment
/// once, and the store forgets them.
#[test]
fn a_replica_the_store_left_is_removed_once() {
    let mut device = holding("rows-retire.db", 2);
    let store = device.driver().db();
    let cleared = store.replica().id().unwrap();
    store.identity().clear().unwrap();
    let rotated = store.replica().id().unwrap();
    store.replica().rotate().unwrap();
    device.settle();
    device.write_scope();
    let hex = |bytes: [u8; 16]| {
        remote::push::ReplicaId::decode(bytes)
            .unwrap()
            .as_str()
            .to_owned()
    };
    let mut removed = device.model().removed.clone();
    removed.sort_unstable();
    let mut expected = vec![hex(cleared), hex(rotated)];
    expected.sort_unstable();
    assert_eq!(removed, expected);
    assert!(store.remote().retired().list(8).unwrap().is_empty());
}
