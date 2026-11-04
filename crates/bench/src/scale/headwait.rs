//! `headwait`: a record whose run the deployment Head'ed in a field it does not write, the driver
//! fed inputs as a host would and a deployment played in process
//! (docs/spec/sync/push.yaml, `Settles`; docs/spec/fields/disclosure.yaml, `Follow`).
//!
//! The device queues a mutation that writes no collaborative field, record `c`. The deployment's
//! run of it writes the note's field all the same, so it answers `head` and names the field in
//! `heads`; its Head entry is placed later, by the sequencer.
//!
//! - `followed`: the note's page holds the field, its feed followed. Right after the answer the
//!   device still holds `c`, waiting (one settlement); once the feed brings the entry Head'ed for
//!   `c`, it holds none, and the field reads the Head's value, and nothing before.
//! - `unheld`: the answer names a field no page disclosed. The device holds nothing of `c` at once,
//!   and the one frame it sends after naming that field releases the pin the push took of it.
//!   The wait outlives a reopen, and leaves once the receipt answers placed past every page.
//! - `snapshot`: the field's feed answers past what the device holds, so it owes a snapshot,
//!   while the push of `c` is on the wire. No snapshot opens until the push is answered;
//!   the open then names `c`, and the snapshot that holds `c` resolves it.
//! - `released`: the note's page is released while `c` waits in its field. The field's feed stays
//!   subscribed, and the field held, until the entry arrives; then both leave.
//! - `left`: the note's page is left while `c` waits in its field. The feed stays subscribed until
//!   the entry arrives, then stops, the field held for the page to follow on from
//!   (docs/spec/sync/pages.yaml, Closing).
//! - `read`: the note's page is left while a mutation that only read the field waits; the feed
//!   stops once the mutation is answered, merged, rejected or with nothing to do, and a record
//!   whose bases name two fields keeps and then stops both.
//! - `early`: the feed brings the entry before the answer; it waits for the answer, then resolves
//!   `c`.
//! - `reopened`: the store reopens under a fresh driver while `c` waits; the entry still resolves it.
//! - `reclaimed`: a call answers `c` Head'ed, the next record `reclaimed` and the last
//!   `out-of-order`, while the field owes a snapshot. The replica sends nothing until it rotates,
//!   which waits for `c`; the snapshot opens, since no record the call carried may have committed
//!   unanswered, and resolves `c`.
//! - `refused`: the field's own first pin was refused, so the device holds no pin of it when `c`
//!   waits there. It takes up the pin the push answered for the Head entry, and keeps it.
//! - `disclosed`: the answer names a field the device let go, and a page discloses it again before
//!   the entry is placed: it reads nothing until the entry lands, then the Head's value.
//! - `rotated`: a reclaimed replica keeps a Head wait for a field it does not hold: it rotates only
//!   once the wait's receipt answers.
//! - `typed`: the device types into the field it holds, each keystroke a mutation writing it,
//!   pushed and answered merged: no read of it loads between keystrokes.
//!
//! Each count prints one `gate` line.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use remote::{Command, Effect, Input, Operations, RemoteDriver, RemoteScope, RemoteSubscription};
use sequence::v2::{self, Hashes, Mint, Placing, FOLD};
use sequence::{Diff, Entry, Writer};
use storage::{
    EmbeddedStore, Epoch, Field, FieldAt, RunEffects, RunFinish, RunPush, RunRoom, RunStart,
    RunWrite, Value,
};
use value::Object;

use super::driver::{base64, Served};
use crate::fixture::device::schema;

const ROW: &str = "r0";
const HELD: &str = "notes-r0-body";
const OTHER_ROW: &str = "r1";
const OTHER: &str = "notes-r1-body";
const UNHELD: &str = "notes-r9-body";
const CAP: &str = "00112233445566778899aabbccddeeff";
const WRITTEN: &str = "h";
static TEXT: sequence::Kind = sequence::Kind::Text;

fn field() -> Field<'static> {
    Field::new(FieldAt::new("notes", ROW, "body"), HELD.as_bytes(), &TEXT)
}

fn other() -> Field<'static> {
    Field::new(
        FieldAt::new("notes", OTHER_ROW, "body"),
        OTHER.as_bytes(),
        &TEXT,
    )
}

fn subscription(function: &str) -> Arc<RemoteSubscription> {
    Arc::new(RemoteSubscription {
        pull_fn: function.to_owned(),
        pull_args: Value::Object(Object::new()),
        result_cache_key: function.to_owned(),
        cursor: None,
        end: None,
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

const fn pull() -> Command {
    Command::Pull {
        local_progress: false,
    }
}

/// The deployment the driver speaks to: the note's page discloses the field at seq 1; a push of
/// records and a snapshot's `open` are held until the case answers them; every other call, a
/// push of pins alone among them, is granted, but for each pin a `refusing` one carries.
struct Played {
    driver: RemoteDriver,
    store: Arc<EmbeddedStore>,
    socket: u32,
    version: (u32, u64),
    /// The push calls on the wire that carry records, each its request id and the pins it
    /// carries.
    pushes: Vec<(u64, usize)>,
    /// The snapshot opens on the wire, each its request id and its request.
    opens: Vec<(u64, serde_json::Value)>,
    /// Each field's feed subscription and its slot there, by `fieldRef`.
    feeds: BTreeMap<String, (u64, usize)>,
    /// The subscriptions the driver removed.
    removed: Vec<u64>,
    /// The page served, and the `rows` reads that name it.
    served: Served,
    /// Each receipt the driver subscribed.
    placing: Vec<u64>,
    /// Every frame the driver sent.
    sent: Vec<String>,
    ended: Option<String>,
    refusing: bool,
}

impl Played {
    /// A driver over a fresh store under `dir/name`, connected to a deployment holding the note's
    /// page. The device holds the field from its start (seq 0, read), so the page's disclosure at
    /// seq 1 installs the field's snapshot there (docs/spec/fields/feeds.yaml, Snapshot), which
    /// holds an empty text; its feed is followed from seq 1.
    fn open(dir: &Path, name: &str, refusing: bool) -> Result<Self, String> {
        Self::holding(dir, name, refusing, &[field()])
    }

    fn pair(dir: &Path, name: &str) -> Result<Self, String> {
        Self::holding(dir, name, false, &[field(), other()])
    }

    fn holding(
        dir: &Path,
        name: &str,
        refusing: bool,
        fields: &[Field<'static>],
    ) -> Result<Self, String> {
        let path = dir.join(name);
        std::fs::remove_dir_all(&path).ok();
        std::fs::create_dir_all(&path).map_err(|error| error.to_string())?;
        let store_path = path.join("store").to_string_lossy().into_owned();
        let inputs =
            crate::fixture::inputs::Inputs::open(&store_path).map_err(|error| error.to_string())?;
        let mut entropy = value::Entropy::new(inputs.entropy);
        let store = Arc::new(
            EmbeddedStore::open(&store_path, "", "", entropy.read(), value::Time::ZERO)
                .map_err(|error| error.to_string())?,
        );
        (|| {
            store.migration().prepare(&schema())?;
            store.deployment().epoch_write(&Epoch::Before)?;
            fields
                .iter()
                .try_for_each(|field| store.fields().create(field))
        })()
        .map_err(|error| error.to_string())?;
        Self::attach(store, entropy.read(), refusing, Served::default())
    }

    /// A driver over `store` that ended, opened again: as a host reopens it, it holds the note's
    /// page again over a fresh socket.
    fn reopen(self) -> Result<Self, String> {
        let Self {
            driver,
            store,
            refusing,
            served,
            ..
        } = self;
        drop(driver);
        Self::attach(store, [7; 32], refusing, served)
    }

    fn attach(
        store: Arc<EmbeddedStore>,
        entropy: [u8; 32],
        refusing: bool,
        served: Served,
    ) -> Result<Self, String> {
        let config = remote::RemoteConfig::new(
            remote::DeploymentUrl::parse("http://127.0.0.1:9")
                .map_err(|error| error.to_string())?,
        );
        let mut driver = RemoteDriver::open(
            config,
            Arc::clone(&store),
            value::Entropy::new(entropy),
            value::Time::ZERO,
            Operations::default(),
        )
        .map_err(|error| error.to_string())?;
        driver.input(
            value::Time::ZERO,
            Input::Call {
                call: 1,
                command: scope(&["notes:get"], &[]),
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
            store,
            socket,
            version: (0, 0),
            pushes: Vec::new(),
            opens: Vec::new(),
            feeds: BTreeMap::new(),
            removed: Vec::new(),
            served,
            placing: Vec::new(),
            sent: Vec::new(),
            ended: None,
            refusing,
        };
        played.drain()?;
        if !played.opens.is_empty() {
            played.install(&[], 1)?;
        }
        Ok(played)
    }

    /// Queues a mutation that writes no collaborative field, record `c`, and lets the driver send
    /// its push: it answers the replica's writer and `c` as the wire counts it.
    fn queue(&mut self) -> Result<(Writer, u64), String> {
        self.queued(false)
    }

    fn queued(&mut self, reading: bool) -> Result<(Writer, u64), String> {
        self.touching("touch", reading)?;
        self.call(10, pull());
        self.drain()?;
        if self.pushes.is_empty() {
            return Err("the driver sent no push for the mutation".to_owned());
        }
        self.record()
    }

    /// Queues a mutation that writes no collaborative field, under `mutation_id`, unsent.
    fn touch(&self, mutation_id: &str) -> Result<(), String> {
        self.touching(mutation_id, false)
    }

    /// As `touch`, the run reading the note's row when `reading`.
    fn touching(&self, mutation_id: &str, reading: bool) -> Result<(), String> {
        let run = self.store.run();
        (|| {
            run.start(RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(RunPush {
                    mutation_id: mutation_id.to_owned(),
                    function: "notes:touch".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                }),
            })?;
            if reading {
                run.track("notes", ROW)?;
                if self.paired() {
                    run.track("notes", OTHER_ROW)?;
                }
            }
            run.finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })
        })()
        .map(|_| ())
        .map_err(|error| error.to_string())
    }

    /// Queues a mutation under `mutation_id` that writes `text` to the field, unsent: one
    /// keystroke.
    fn write(&self, mutation_id: &str, text: &str) -> Result<(), String> {
        let run = self.store.run();
        (|| {
            run.start(RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(RunPush {
                    mutation_id: mutation_id.to_owned(),
                    function: "notes:type".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                }),
            })?;
            let mut row = Object::new();
            row.insert("body", Value::String(text.to_owned()));
            run.write(
                &RunWrite::Patch {
                    table: "notes".to_owned(),
                    id: ROW.to_owned(),
                    unset: Vec::new(),
                    time: None,
                    root: true,
                },
                RunRoom {
                    read: usize::MAX,
                    written: usize::MAX,
                },
                &Value::Object(row).encode(),
            )?;
            run.finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })
        })()
        .map(|_| ())
        .map_err(|error| error.to_string())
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
        self.driver
            .input(value::Time::ZERO, Input::Call { call, command });
    }

    /// Answers every frame the driver sends until it sends none.
    fn drain(&mut self) -> Result<(), String> {
        loop {
            let mut frames = Vec::new();
            for effect in self.driver.effects() {
                match effect {
                    Effect::Send { frame, .. } => frames.push(frame),
                    Effect::Ended(Err(exit)) => self.ended = Some(exit.message),
                    _ => {}
                }
            }
            if frames.is_empty() {
                return Ok(());
            }
            for frame in frames {
                self.answer(&frame)?;
                self.sent.push(frame);
            }
        }
    }

    fn paired(&self) -> bool {
        self.store.fields().held(&other()).unwrap_or(false)
    }

    fn page(&self) -> String {
        let change = |row: &str, reference: &str| {
            format!(
                r#"{{"table":"notes","rowId":"{row}","fields":{{}},"merge":[{{"field":"body","ref":"{reference}","seq":1,"cap":"{CAP}"}}]}}"#
            )
        };
        if self.paired() {
            let changes = format!("{},{}", change(ROW, HELD), change(OTHER_ROW, OTHER));
            return format!(
                r#"{{"members":[{{"table":"notes","rowId":"{ROW}"}},{{"table":"notes","rowId":"{OTHER_ROW}"}}],"changes":[{changes}],"files":[],"result":[null,null],"resultRows":[{{"path":"/0","table":"notes","rowId":"{ROW}"}},{{"path":"/1","table":"notes","rowId":"{OTHER_ROW}"}}],"resultFields":[],"resultHash":"notes:get"}}"#
            );
        }
        let changes = change(ROW, HELD);
        format!(
            r#"{{"members":[{{"table":"notes","rowId":"{ROW}"}}],"changes":[{changes}],"files":[],"result":[null],"resultRows":[{{"path":"/0","table":"notes","rowId":"{ROW}"}}],"resultFields":[],"resultHash":"notes:get"}}"#
        )
    }

    fn transition(&mut self, query_set: u32, updates: &[String]) {
        let (set, ts) = self.version;
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{query_set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(ts),
            super::driver::timestamp(ts + 1),
            updates.join(",")
        );
        self.version = (query_set, ts + 1);
        self.feed(&text);
    }

    fn answer(&mut self, frame: &str) -> Result<(), String> {
        let frame: serde_json::Value = serde_json::from_str(frame).map_err(|e| e.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = u32::try_from(frame["newVersion"].as_u64().unwrap_or(0)).unwrap_or(0);
                let mut updates = Vec::new();
                for modification in frame["modifications"].as_array().into_iter().flatten() {
                    let query = modification["queryId"].as_u64().unwrap_or(0);
                    if modification["type"] == "Remove" {
                        self.removed.push(query);
                        self.served.remove(query);
                        continue;
                    }
                    let request = &modification["args"][0]["request"];
                    match request["kind"].as_str() {
                        Some("rows") => {
                            if let Some(answer) = self.served.answer(query, request) {
                                updates.push(format!(
                                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                                    answer?
                                ));
                            }
                        }
                        Some("open") => {
                            let value =
                                format!(r#"{{"pages":[{}],"spans":[{{"at":0}}]}}"#, self.page());
                            self.served.stand(query, &value);
                            updates.push(format!(
                                r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                            ));
                        }
                        Some("placed") => self.placing.push(query),
                        Some("feed") => {
                            for (at, field) in request["fields"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .enumerate()
                            {
                                let field = field["field"].as_str().unwrap_or("").to_owned();
                                self.feeds.insert(field, (query, at));
                            }
                        }
                        _ => {}
                    }
                }
                self.transition(new, &updates);
            }
            Some("Mutation") => {
                let request = &frame["args"][0]["request"];
                let id = frame["requestId"].as_u64().unwrap_or(0);
                let result = match request["kind"].as_str() {
                    Some("batch") => {
                        let pins = request["pins"].as_array().map_or(0, Vec::len);
                        if request["records"]
                            .as_array()
                            .is_some_and(|records| !records.is_empty())
                        {
                            self.pushes.push((id, pins));
                            return Ok(());
                        }
                        self.pinned(pins)
                    }
                    Some("open") => {
                        self.opens.push((id, request.clone()));
                        return Ok(());
                    }
                    Some("close") if request.get("holds").is_some() => {
                        r#"{"closed":[null]}"#.to_owned()
                    }
                    Some("remove") => "null".to_owned(),
                    _ => "{}".to_owned(),
                };
                self.feed(&format!(
                    r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{result}}}"#
                ));
            }
            _ => {}
        }
        Ok(())
    }

    /// A push of `pins` alone answered: each taken, or each refused when `refusing`.
    fn pinned(&self, pins: usize) -> String {
        let pinned = if self.refusing {
            r#"{"code":"EMBEDDED_INVALID_ARGUMENT","refusal":"capabilityStale"}"#
        } else {
            "null"
        };
        format!(
            r#"{{"answers":[],"pinned":[{}]}}"#,
            vec![pinned; pins].join(",")
        )
    }

    /// The push on the wire answered: record `counter` Head'ed, its run having queued a Head entry
    /// in each of `heads`.
    fn head(&mut self, counter: u64, heads: &[&str]) -> Result<(), String> {
        self.answered(&[Self::headed(counter, heads)])
    }

    /// One record's answer: `counter` merged, writing nothing.
    fn merged(counter: u64) -> String {
        format!(
            r#"{{"outcome":"merge","seq":0,"readyThrough":{counter},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}},"heads":[]}}"#
        )
    }

    fn none(counter: u64) -> String {
        format!(
            r#"{{"outcome":"none","readyThrough":{counter},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
        )
    }

    fn rejected(counter: u64) -> String {
        format!(
            r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"no","data":"x"}}}}"#
        )
    }

    /// One record's answer: `counter` Head'ed, naming `heads`.
    fn headed(counter: u64, heads: &[&str]) -> String {
        let heads = heads
            .iter()
            .map(|field| format!(r#"{{"field":"{field}","seq":1}}"#))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            r#"{{"outcome":"head","seq":0,"readyThrough":{counter},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}},"heads":[{heads}]}}"#
        )
    }

    /// The push on the wire answered with `answers`, one per record from its first.
    fn answered(&mut self, answers: &[String]) -> Result<(), String> {
        if self.pushes.is_empty() {
            return Err("no push is on the wire".to_owned());
        }
        let (id, pins) = self.pushes.remove(0);
        self.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{}],"pinned":[{}]}}}}"#,
            answers.join(","),
            vec!["null"; pins].join(",")
        ));
        self.drain()
    }

    /// The snapshot open on the wire answered with the deployment's field at `seq`, holding the
    /// replica's records `counters`; whether one was on the wire.
    fn install(&mut self, counters: &[u64], seq: u64) -> Result<bool, String> {
        let Some((id, request)) = self.opens.pop() else {
            return Ok(false);
        };
        let fields = request["fields"].as_array().map_or(1, Vec::len);
        let (_, pages, tops, root, _) =
            crate::fixture::deployment::Deployment::new().snapshot(Writer([0; 17]));
        let held = counters
            .iter()
            .map(|counter| format!(r#"{{"low":{counter},"high":{counter}}}"#))
            .collect::<Vec<_>>();
        let pages = pages
            .iter()
            .map(|page| format!(r#"{{"$bytes":"{}"}}"#, base64(page)))
            .collect::<Vec<_>>();
        let opened = format!(
            r#"{{"hold":"h1","seq":{seq},"root":{{"$bytes":"{}"}},"tops":{{"$bytes":"{}"}},"held":[{}],"capability":{{"seq":{seq},"cap":"{CAP}"}},"page":{{"pages":[{}],"next":{{"$bytes":""}},"done":true}},"named":[]}}"#,
            base64(&root),
            base64(&tops),
            held.join(","),
            pages.join(",")
        );
        self.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"opened":[{}]}}}}"#,
            vec![opened; fields].join(",")
        ));
        self.drain()?;
        Ok(true)
    }

    fn headings(&self) -> Result<i64, String> {
        let receipts = self
            .store
            .fields()
            .receipts()
            .map_err(|error| error.to_string())?;
        Ok(count(receipts.iter().filter(|(.., held)| !held).count()))
    }

    /// The held page's watch answers its row at a later seq, which has its field join its feed
    /// (docs/spec/fields/feeds.yaml, Parked).
    fn moved(&mut self) -> Result<(), String> {
        let query_set = self.version.0;
        let reruns = self
            .served
            .moved()?
            .into_iter()
            .map(|(query, value)| {
                format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                )
            })
            .collect::<Vec<_>>();
        self.transition(query_set, &reruns);
        self.drain()?;
        let (query, _) = self
            .served
            .spans
            .last()
            .cloned()
            .ok_or("the driver watches no page")?;
        let span = self.served.change(
            query,
            &format!(
                r#"{{"pageId":"","removed":[],"changes":[{{"table":"notes","rowId":"{ROW}","fields":{{}},"merge":[{{"field":"body","ref":"{HELD}","seq":2,"cap":"{CAP}"}}]}}],"files":[]}}"#
            ),
        )?;
        let query_set = self.version.0;
        self.transition(
            query_set,
            &[format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{span},"logLines":[]}}"#
            )],
        );
        self.drain()
    }

    /// The held field's feed answered with `entry`.
    fn entry(&mut self, entry: &Entry) -> Result<(), String> {
        self.fed(
            &format!(r#"{{"$bytes":"{}"}}"#, base64(&entry.encode())),
            entry.seq,
            1,
        )
    }

    /// The held field's feed answered with `entries`, reaching `seq`, under the capability of
    /// `cap`.
    fn fed(&mut self, entries: &str, seq: u64, cap: u64) -> Result<(), String> {
        let (query, at) = *self
            .feeds
            .get(HELD)
            .ok_or("the field's feed was never asked for")?;
        let mut tails = vec!["null".to_owned(); at];
        tails.push(format!(
            r#"{{"entries":[{entries}],"heads":[],"seq":{seq},"capability":{{"seq":{cap},"cap":"{CAP}"}},"kept":0,"named":[]}}"#
        ));
        let value = format!(r#"{{"tails":[{}]}}"#, tails.join(","));
        let query_set = self.version.0;
        self.transition(
            query_set,
            &[format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
            )],
        );
        self.drain()
    }

    /// Whether the field's feed subscription is still on the session.
    fn following(&self) -> bool {
        self.followed(HELD)
    }

    fn followed(&self, reference: &str) -> bool {
        self.feeds
            .get(reference)
            .is_some_and(|(query, _)| !self.removed.contains(query))
    }

    /// The seq the store holds the replica's pin of `reference` at.
    fn pin(&self, reference: &str) -> Result<Option<u64>, String> {
        Ok(self
            .store
            .fields()
            .pins()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|pinned| pinned.field == reference)
            .map(|pinned| pinned.seq))
    }

    /// The records the device holds whose push answered and whose entries it waits for.
    fn settlements(&self) -> Result<usize, String> {
        Ok(self
            .store
            .remote()
            .pending()
            .read()
            .map_err(|error| error.to_string())?
            .settlements)
    }

    /// The replica's writer and record `c`'s counter as the wire counts it.
    fn record(&self) -> Result<(Writer, u64), String> {
        let fields = self.store.fields();
        let replica = fields.replica().map_err(|error| error.to_string())?;
        let writer = replica.writer.ok_or("the replica holds no writer")?;
        let records = fields.records().map_err(|error| error.to_string())?;
        let [authored] = records.as_slice() else {
            return Err(format!(
                "the device holds {} records, not one",
                records.len()
            ));
        };
        if !authored.record.fields.is_empty() {
            return Err("the queued mutation's record writes a field".to_owned());
        }
        Ok((writer, authored.record.counter.saturating_sub(replica.base)))
    }
}

/// The entry Head'ed for `writer`'s record `counter` at seq 2 of an empty text: its run inserted
/// `WRITTEN`, under the record's Head writer, with the root it leaves.
fn headed(writer: Writer, counter: u64) -> Result<Entry, String> {
    let author = Writer::head(writer, counter);
    let mut head = crate::fixture::device::text();
    let edits = (|| {
        let mut b = head.clone();
        let shown = b.render()?;
        let changes = Diff::text_changes(
            (
                b.scalars(),
                std::iter::once(shown.as_str()),
                std::iter::once(shown.as_str()),
            ),
            WRITTEN,
        )?;
        let folding = Placing {
            writer,
            base: 0,
            pin: 0,
            seq: FOLD + 1,
            own: true,
            names: false,
        };
        b.resolve(changes, &folding, &mut Mint::new(author, 0))
    })()
    .map_err(|error| error.to_string())?;
    let placing = Placing {
        writer,
        base: 1,
        pin: 0,
        seq: 2,
        own: true,
        names: true,
    };
    let mut op = 0;
    let mut ops = Vec::new();
    for edit in &edits {
        let placed = head
            .place(edit, &placing, &mut op)
            .map_err(|error| error.to_string())?;
        ops.extend(placed.into_iter().map(|placed| v2::Op {
            path: Vec::new(),
            form: placed.op,
        }));
    }
    let root = head
        .root(&mut Hashes::default())
        .map_err(|error| error.to_string())?;
    Ok(Entry {
        seq: 2,
        writer: author,
        counter: 0,
        head_of: Some((writer, counter)),
        refused: None,
        root: Some(root),
        resolved: ops,
    })
}

/// One gate's line: a count the case expects to equal `expected`.
fn report(item: &str, name: &str, unit: &str, at: i64, expected: i64) -> bool {
    let pass = at == expected;
    println!(
        "{}",
        super::gate(
            item,
            name,
            unit,
            (1, 1),
            (at, at),
            &format!("= {expected}"),
            pass
        )
    );
    pass
}

fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn followed(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-followed", false)?;
    let (writer, counter) = played.queue()?;
    played.head(counter, &[HELD])?;
    let mut held = report(
        "P1",
        "head wait: answered, its entry not placed",
        "settlements",
        count(played.settlements()?),
        1,
    );
    held &= report(
        "P1",
        "head wait: answered, the field read without its Head",
        "reads answering a value",
        i64::from(played.store.fields().read(&field()).is_ok()),
        0,
    );
    played.entry(&headed(writer, counter)?)?;
    held &= report(
        "P1",
        "head wait: its entry placed",
        "settlements",
        count(played.settlements()?),
        0,
    );
    let read = played.store.fields().read(&field());
    held &= report(
        "P1",
        "head wait: the field reads the Head",
        "reads of the Head's value",
        i64::from(matches!(&read, Ok(Value::String(text)) if text == WRITTEN)),
        1,
    );
    if let Some(ended) = &played.ended {
        println!("head wait: the driver ended: {ended}");
        held = false;
    }
    Ok(held)
}

fn unheld(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-unheld", false)?;
    let (_, counter) = played.queue()?;
    let before = played.sent.len();
    played.head(counter, &[UNHELD])?;
    let mut held = report(
        "P2",
        "head wait: a field not held",
        "settlements",
        count(played.settlements()?),
        0,
    );
    let named = played.sent[before..]
        .iter()
        .filter(|frame| frame.contains(UNHELD))
        .count();
    held &= report(
        "P2",
        "head wait: a field not held, its pin released and its receipt asked",
        "frames naming it",
        count(named),
        2,
    );
    held &= report(
        "P2",
        "head wait: a field not held, its pin released",
        "pins held",
        i64::from(played.pin(UNHELD)?.is_some()),
        0,
    );
    let mut played = played.reopen()?;
    held &= report(
        "P2",
        "head wait: a field not held, reopened, its receipt asked again",
        "receipts asked",
        count(played.placing.len()),
        1,
    );
    held &= report(
        "P2",
        "head wait: a field not held, reopened, waiting for its receipt",
        "Head waits kept",
        played.headings()?,
        1,
    );
    played.call(3, scope(&[], &["notes:get"]));
    played.call(4, pull());
    played.drain()?;
    let receipt = played.placing.pop().ok_or("the driver asked no receipt")?;
    let set = played.version.0;
    played.transition(
        set,
        &[format!(
            r#"{{"type":"QueryUpdated","queryId":{receipt},"value":{{"placed":{{"heads":[]}}}},"logLines":[]}}"#
        )],
    );
    played.drain()?;
    held &= report(
        "P2",
        "head wait: a field not held, its receipt answered placed",
        "Head waits kept",
        played.headings()?,
        0,
    );
    Ok(held && played.ended.is_none())
}

fn snapshot(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-snapshot", false)?;
    let (_, counter) = played.queue()?;
    // A feed answer that names no entry though its capability reaches past the seq the device
    // holds: the field owes a snapshot.
    played.fed("", 1, 2)?;
    let mut held = report(
        "P3",
        "head wait: a snapshot owed while a push is unanswered",
        "snapshot opens",
        count(played.opens.len()),
        0,
    );
    played.head(counter, &[HELD])?;
    let named = played.opens.first().is_some_and(|(_, request)| {
        request["fields"][0]["pending"]
            .as_array()
            .is_some_and(|runs| {
                runs.iter().any(|run| {
                    run["low"].as_u64().is_some_and(|low| low <= counter)
                        && run["high"].as_u64().is_some_and(|high| high >= counter)
                })
            })
    });
    held &= report(
        "P3",
        "head wait: the open once answered names the record",
        "opens naming it",
        i64::from(named),
        1,
    );
    if !played.install(&[counter], 2)? {
        return Ok(false);
    }
    held &= report(
        "P3",
        "head wait: the snapshot holding the record",
        "settlements",
        count(played.settlements()?),
        0,
    );
    if let Some(ended) = &played.ended {
        println!("head wait: the driver ended: {ended}");
        held = false;
    }
    Ok(held)
}

fn released(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-released", false)?;
    let (writer, counter) = played.queue()?;
    played.head(counter, &[HELD])?;
    played.call(3, scope(&[], &["notes:get"]));
    played.call(4, pull());
    played.drain()?;
    let store = Arc::clone(&played.store);
    let kept = played.following() && store.fields().held(&field()).unwrap_or(false);
    let mut held = report(
        "P4",
        "head wait: released while the record waits",
        "feeds kept",
        i64::from(kept),
        1,
    );
    played.entry(&headed(writer, counter)?)?;
    let gone = !played.following() && !store.fields().held(&field()).unwrap_or(true);
    held &= report(
        "P4",
        "head wait: released once its entry is placed",
        "feeds released",
        i64::from(gone),
        1,
    );
    held &= report(
        "P4",
        "head wait: released, its entry placed",
        "settlements",
        count(played.settlements()?),
        0,
    );
    Ok(held && played.ended.is_none())
}

fn left(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-left", false)?;
    let (writer, counter) = played.queue()?;
    played.head(counter, &[HELD])?;
    played.call(
        3,
        Command::Scope(RemoteScope {
            leave: vec![subscription("notes:get")],
            ..RemoteScope::default()
        }),
    );
    played.call(4, pull());
    played.drain()?;
    let mut held = report(
        "P4",
        "head wait: left while the record waits",
        "feeds kept",
        i64::from(played.following()),
        1,
    );
    played.entry(&headed(writer, counter)?)?;
    held &= report(
        "P4",
        "head wait: left, its entry placed",
        "feeds followed",
        i64::from(played.following()),
        0,
    );
    let kept = played.store.fields().held(&field()).unwrap_or(false);
    held &= report(
        "P4",
        "head wait: left, its entry placed",
        "fields held",
        i64::from(kept),
        1,
    );
    held &= report(
        "P4",
        "head wait: left, its entry placed",
        "settlements",
        count(played.settlements()?),
        0,
    );
    Ok(held && played.ended.is_none())
}

fn floored(
    mut played: Played,
    name: &str,
    fields: &[&str],
    answer: &dyn Fn(u64) -> String,
) -> Result<bool, String> {
    let (_, counter) = played.queued(true)?;
    played.call(
        3,
        Command::Scope(RemoteScope {
            leave: vec![subscription("notes:get")],
            ..RemoteScope::default()
        }),
    );
    played.call(4, pull());
    played.drain()?;
    let following =
        |played: &Played| count(fields.iter().filter(|field| played.followed(field)).count());
    let mut held = report(
        "P4",
        &format!("read floor: {name}, left while the mutation waits"),
        "feeds kept",
        following(&played),
        count(fields.len()),
    );
    played.answered(&[answer(counter)])?;
    held &= report(
        "P4",
        &format!("read floor: {name}, left, the mutation answered"),
        "feeds followed",
        following(&played),
        0,
    );
    Ok(held && played.ended.is_none())
}

fn read(dir: &Path) -> Result<bool, String> {
    let mut held = floored(
        Played::open(dir, "headwait-read", false)?,
        "merged",
        &[HELD],
        &Played::merged,
    )?;
    held &= floored(
        Played::open(dir, "headwait-read-rejected", false)?,
        "rejected",
        &[HELD],
        &Played::rejected,
    )?;
    held &= floored(
        Played::open(dir, "headwait-read-none", false)?,
        "none",
        &[HELD],
        &Played::none,
    )?;
    held &= floored(
        Played::pair(dir, "headwait-read-pair")?,
        "two fields",
        &[HELD, OTHER],
        &Played::merged,
    )?;
    Ok(held)
}

fn early(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-early", false)?;
    let (writer, counter) = played.queue()?;
    played.entry(&headed(writer, counter)?)?;
    played.head(counter, &[HELD])?;
    let mut held = report(
        "P5",
        "head wait: its entry placed before the answer",
        "settlements",
        count(played.settlements()?),
        0,
    );
    let read = played.store.fields().read(&field());
    held &= report(
        "P5",
        "head wait: its entry placed before the answer, the field reads the Head",
        "reads of the Head's value",
        i64::from(matches!(&read, Ok(Value::String(text)) if text == WRITTEN)),
        1,
    );
    Ok(held && played.ended.is_none())
}

fn reopened(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-reopened", false)?;
    let (writer, counter) = played.queue()?;
    played.head(counter, &[HELD])?;
    let mut played = played.reopen()?;
    let mut held = report(
        "P6",
        "head wait: reopened while the record waits",
        "settlements",
        count(played.settlements()?),
        1,
    );
    played.entry(&headed(writer, counter)?)?;
    held &= report(
        "P6",
        "head wait: reopened, its entry placed",
        "settlements",
        count(played.settlements()?),
        0,
    );
    Ok(held && played.ended.is_none())
}

/// A copy of the store pushed under the replica: of one call's three records the first is
/// answered from the copy's receipt, Head'ed, waiting in the field, the second `reclaimed`, and
/// the third `out-of-order`, admitted nothing. The replica sends nothing until it rotates, which
/// waits for the first's Head entry; the field owes a snapshot, which must open, since no record
/// on the wire may have committed.
fn reclaimed(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-reclaimed", false)?;
    for mutation in ["touch-0", "touch-1", "touch-2"] {
        played.touch(mutation)?;
    }
    played.call(10, pull());
    played.drain()?;
    let fields = played.store.fields();
    let base = fields.replica().map_err(|error| error.to_string())?.base;
    let counters = fields
        .records()
        .map_err(|error| error.to_string())?
        .iter()
        .map(|authored| authored.record.counter.saturating_sub(base))
        .collect::<Vec<_>>();
    let [first, second, _] = counters.as_slice() else {
        return Err(format!(
            "the device holds {} records, not 3",
            counters.len()
        ));
    };
    let (first, second) = (*first, *second);
    played.fed("", 1, 2)?;
    played.answered(&[
        Played::headed(first, &[HELD]),
        format!(r#"{{"outcome":"reclaimed","seq":0,"readyThrough":{second},"rows":[]}}"#),
        format!(r#"{{"outcome":"out-of-order","seq":0,"readyThrough":{second},"rows":[]}}"#),
    ])?;
    let mut held = report(
        "P7",
        "head wait: reclaimed, the rest admitted nothing",
        "snapshot opens",
        count(played.opens.len()),
        1,
    );
    let installed = played.install(&[first], 2)?;
    held &= report(
        "P7",
        "head wait: reclaimed, the snapshot holding the record",
        "settlements",
        count(played.settlements()?),
        0,
    ) && installed;
    if let Some(ended) = &played.ended {
        println!("head wait: the driver ended: {ended}");
        held = false;
    }
    Ok(held)
}

/// The field's first pin refused, so the record waits in a field the replica holds no pin of but
/// the one its push's answer took (docs/spec/fields/disclosure.yaml, Follow).
fn refused(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-refused", true)?;
    let mut held = report(
        "P8",
        "head wait: its own first pin refused",
        "pins held",
        i64::from(played.pin(HELD)?.is_some()),
        0,
    );
    let (writer, counter) = played.queue()?;
    let before = played.sent.len();
    played.head(counter, &[HELD])?;
    held &= report(
        "P8",
        "head wait: its own pin refused, the Head entry's pin taken",
        "pins held at seq 1",
        i64::from(played.pin(HELD)? == Some(1)),
        1,
    );
    played.entry(&headed(writer, counter)?)?;
    held &= report(
        "P8",
        "head wait: its own pin refused, its entry placed",
        "settlements",
        count(played.settlements()?),
        0,
    );
    let released = played.sent[before..]
        .iter()
        .filter(|frame| frame.contains(HELD) && frame.contains(r#""pins""#))
        .count();
    held &= report(
        "P8",
        "head wait: its own pin refused, the entry's pin kept",
        "pin frames naming it",
        count(released),
        0,
    );
    Ok(held && played.ended.is_none() && played.pin(HELD)? == Some(1))
}

/// docs/spec/fields/sequencer.yaml, Lag
fn disclosed(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-disclosed", false)?;
    played.call(3, scope(&[], &["notes:get"]));
    played.call(4, pull());
    played.drain()?;
    let store = Arc::clone(&played.store);
    let mut held = report(
        "P9",
        "head wait: disclosed later, the page released first",
        "fields held",
        i64::from(store.fields().held(&field()).unwrap_or(true)),
        0,
    );
    let (writer, counter) = played.queue()?;
    played.head(counter, &[HELD])?;
    played.call(5, scope(&["notes:get"], &[]));
    played.call(6, pull());
    played.drain()?;
    if !played.opens.is_empty() {
        played.install(&[], 1)?;
    }
    held &= report(
        "P9",
        "head wait: disclosed before its entry is placed, the field read without its Head",
        "reads answering a value",
        i64::from(store.fields().read(&field()).is_ok()),
        0,
    );
    played.moved()?;
    played.entry(&headed(writer, counter)?)?;
    let read = store.fields().read(&field());
    held &= report(
        "P9",
        "head wait: disclosed, its entry placed, the field reads the Head",
        "reads of the Head's value",
        i64::from(matches!(&read, Ok(Value::String(text)) if text == WRITTEN)),
        1,
    );
    if let Some(ended) = &played.ended {
        println!("head wait: the driver ended: {ended}");
        held = false;
    }
    Ok(held)
}

/// docs/spec/sync/reclaim.yaml, Rotate
fn rotated(dir: &Path) -> Result<bool, String> {
    let mut played = Played::open(dir, "headwait-rotated", false)?;
    for mutation in ["touch-0", "touch-1"] {
        played.touch(mutation)?;
    }
    played.call(10, pull());
    played.drain()?;
    let store = Arc::clone(&played.store);
    let replica = || store.replica().id().map_err(|error| error.to_string());
    let before = replica()?;
    let base = store
        .fields()
        .replica()
        .map_err(|error| error.to_string())?
        .base;
    let counters = store
        .fields()
        .records()
        .map_err(|error| error.to_string())?
        .iter()
        .map(|authored| authored.record.counter.saturating_sub(base))
        .collect::<Vec<_>>();
    let [first, second] = counters.as_slice() else {
        return Err(format!(
            "the device holds {} records, not 2",
            counters.len()
        ));
    };
    played.answered(&[
        Played::headed(*first, &[UNHELD]),
        format!(r#"{{"outcome":"reclaimed","seq":0,"readyThrough":{second},"rows":[]}}"#),
    ])?;
    let mut held = report(
        "P10",
        "head wait: reclaimed while a Head wait is kept",
        "rotations",
        i64::from(replica()? != before),
        0,
    );
    played.call(3, scope(&[], &["notes:get"]));
    played.call(4, pull());
    played.drain()?;
    let receipt = played.placing.pop().ok_or("the driver asked no receipt")?;
    let set = played.version.0;
    played.transition(
        set,
        &[format!(
            r#"{{"type":"QueryUpdated","queryId":{receipt},"value":{{"placed":{{"heads":[]}}}},"logLines":[]}}"#
        )],
    );
    played.call(5, pull());
    played.drain()?;
    held &= report(
        "P10",
        "head wait: reclaimed, its receipt answered placed",
        "rotations",
        i64::from(replica()? != before),
        1,
    );
    held &= report(
        "P10",
        "head wait: reclaimed, its receipt answered placed",
        "Head waits kept",
        played.headings()?,
        0,
    );
    if let Some(ended) = &played.ended {
        println!("head wait: the driver ended: {ended}");
        held = false;
    }
    Ok(held)
}

/// docs/spec/fields/sequencer.yaml, Lag
fn typed(dir: &Path) -> Result<bool, String> {
    const TYPED: &str = "abcdefgh";
    let mut played = Played::open(dir, "headwait-typed", false)?;
    let store = Arc::clone(&played.store);
    let (mut reads, mut loading, mut own, mut answered) = (0, 0, 0, 0);
    let mut look = |text: &str| {
        reads += 1;
        match store.fields().read(&field()) {
            Ok(Value::String(shown)) if shown == text => own += 1,
            Ok(_) => {}
            Err(_) => loading += 1,
        }
    };
    for (at, call) in (0..TYPED.len()).zip(20..) {
        let text = &TYPED[..=at];
        played.write(&format!("type-{at}"), text)?;
        look(text);
        played.call(call, pull());
        played.drain()?;
        look(text);
        if !played.pushes.is_empty() {
            let fields = store.fields();
            let base = fields.replica().map_err(|error| error.to_string())?.base;
            let counter = fields
                .records()
                .map_err(|error| error.to_string())?
                .first()
                .map(|authored| authored.record.counter.saturating_sub(base))
                .ok_or("the keystroke authored no record")?;
            played.answered(&[format!(
                r#"{{"outcome":"merge","seq":0,"readyThrough":{counter},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}},"follow":[{{"field":"{HELD}","seq":1,"cap":"{CAP}"}}]}}"#
            )])?;
            answered += 1;
            look(text);
        }
    }
    let records = store
        .fields()
        .records()
        .map_err(|error| error.to_string())?
        .len();
    println!(
        "head wait: held field, own write: {} keystrokes, {answered} answered merged, {records} records pending, {reads} reads, {own} of the own write",
        TYPED.len()
    );
    let mut held = report(
        "P11",
        "head wait: held field, own write, reads loading",
        "reads loading",
        count(loading),
        0,
    );
    held &= report(
        "P11",
        "head wait: held field, own write, reads of the own write",
        "reads of the own write",
        count(own),
        count(reads),
    );
    if let Some(ended) = &played.ended {
        println!("head wait: the driver ended: {ended}");
        held = false;
    }
    Ok(held)
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let followed = followed(dir)?;
    let unheld = unheld(dir)?;
    let snapshot = snapshot(dir)?;
    let released = released(dir)?;
    let left = left(dir)?;
    let read = read(dir)?;
    let early = early(dir)?;
    let reopened = reopened(dir)?;
    let reclaimed = reclaimed(dir)?;
    let refused = refused(dir)?;
    let disclosed = disclosed(dir)?;
    let rotated = rotated(dir)?;
    let typed = typed(dir)?;
    Ok(followed
        && unheld
        && snapshot
        && released
        && left
        && read
        && early
        && reopened
        && reclaimed
        && refused
        && disclosed
        && rotated
        && typed)
}
