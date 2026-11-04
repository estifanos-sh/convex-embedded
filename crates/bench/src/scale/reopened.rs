//! `reopened`: a note's field the device let go of, asked for again (`docs/spec/fields/feeds.yaml`,
//! `Arrives`), the driver fed inputs as a host would and a
//! deployment played in process, with no device.
//!
//! A list page holds the note's row and discloses its field lazily; the note's own page reads the
//! field, at seq 0, so the device holds it ready the moment the page discloses it. The app closes
//! the note: the field leaves, the row stays under the list, and a read of the field is refused
//! `EMBEDDED_FIELD_PENDING` at once, as a watch offline answers it. The app opens the note again
//! and the deployment answers the same page: the device holds the field again, and the turn that
//! holds it names its row changed, the event a watch that read the field while it was a manifest
//! runs again on.
//!
//! `letgo`: the note's page discloses the field past seq 0, so the device owes it a snapshot,
//! and the app closes the note while the snapshot's `open` is unanswered: the install stages
//! nothing, closes its hold, and the driver runs on, the field a manifest
//! (`docs/spec/fields/feeds.yaml`, `LetGo`).
//!
//! `moved`: the list holds the row, its field a manifest, and the store moves to another
//! partition under the session, as the core moves it on a sign-in it already knows: the session's
//! next store job finds it moved and ends, closed, with no failure for the watches to read as the
//! deployment out of reach (`docs/spec/sync/auth/switch.yaml`, `Ends`).
//!
//! `started`: an optional field absent on the device, then disclosed lazily or under a capability,
//! moves its row whole; one it held as a manifest, by the field alone (`docs/spec/fields/feeds.yaml`,
//! `Arrives`). `landed`: a page of `n` and `10n` rows lands, then a second page carries them again.

use std::path::Path;
use std::sync::Arc;

use remote::driver::Part;
use remote::{ChangedRow, RemoteDriver};
use remote::{Command, Effect, Input, Operations, RemoteScope, RemoteSubscription};
use storage::{EmbeddedStore, Epoch, Field, FieldAt, StorageError, Value};
use value::Object;

use crate::fixture::device::schema;

const ROW: &str = "r0";
const CAP: &str = "00112233445566778899aabbccddeeff";
static TEXT: sequence::Kind = sequence::Kind::Text;

/// The list and the note, each one page of the one row, the list reading no field of it.
fn subscription(function: &str) -> Arc<RemoteSubscription> {
    Arc::new(RemoteSubscription {
        pull_fn: function.to_owned(),
        pull_args: Value::Object(Object::new()),
        result_cache_key: function.to_owned(),
        cursor: None,
        end: None,
    })
}

#[derive(Clone, Copy)]
struct Setup {
    seq: u64,
    withholding: bool,
    count: usize,
    optional: bool,
    lazy: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            seq: 0,
            withholding: false,
            count: 1,
            optional: false,
            lazy: true,
        }
    }
}

const fn pull() -> Command {
    Command::Pull {
        local_progress: false,
    }
}

fn field(reference: &str) -> Field<'_> {
    Field::new(
        FieldAt::new("notes", ROW, "body"),
        reference.as_bytes(),
        &TEXT,
    )
}

/// How the driver ended, if it did: closed, or by the error it names.
type Ended = Option<Result<(), String>>;

/// The deployment the driver speaks to: each open answers the row, its field disclosed lazily by
/// the list and at `seq` under a capability by the note; every hold and close is granted, and a
/// snapshot's `open` is answered at once or, `withholding`, once the gate hands it over.
struct Played {
    driver: RemoteDriver,
    socket: u32,
    version: (u32, u64),
    seq: u64,
    withholding: bool,
    count: usize,
    lazy: bool,
    withheld: Vec<String>,
    /// The rows the turns since the last look named changed.
    rows: Vec<ChangedRow>,
    ended: Ended,
    served: super::driver::Served,
    /// The re-run last added, left unanswered.
    rerun: Option<u64>,
    /// The fields each feed the driver holds subscribed follows, by its query.
    feeds: std::collections::BTreeMap<u64, usize>,
    snapshots: usize,
}

impl Played {
    /// The rows a page of `function` carries: `notes:at<i>` the row `r<i>` alone, any other all.
    fn carried(&self, function: &str) -> std::ops::Range<usize> {
        function
            .strip_prefix("notes:at")
            .and_then(|at| at.parse::<usize>().ok())
            .map_or(0..self.count, |at| at..at + 1)
    }

    fn changes(&self, function: &str) -> String {
        let disclosed = if function == "notes:lazy" || (function == "notes:list" && self.lazy) {
            Some(r#""lazy":true"#.to_owned())
        } else if function == "notes:list" {
            None
        } else {
            Some(format!(r#""seq":{},"cap":"{CAP}""#, self.seq))
        };
        self.carried(function)
            .map(|at| {
                let merge = disclosed.as_ref().map_or_else(String::new, |disclosed| {
                    let reference = storage::reference("notes", &format!("r{at}"), "body");
                    format!(r#"{{"field":"body","ref":"{reference}",{disclosed}}}"#)
                });
                format!(r#"{{"table":"notes","rowId":"r{at}","fields":{{}},"merge":[{merge}]}}"#)
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn page(&self, function: &str) -> String {
        let carried = self.carried(function);
        let members = carried
            .clone()
            .map(|at| format!(r#"{{"table":"notes","rowId":"r{at}"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let rows = carried
            .clone()
            .map(|at| format!(r#"{{"path":"/{at}","table":"notes","rowId":"r{at}"}}"#))
            .collect::<Vec<_>>()
            .join(",");
        let result = vec!["null"; carried.len()].join(",");
        format!(
            r#"{{"members":[{members}],"changes":[{}],"files":[],"result":[{result}],"resultRows":[{rows}],"resultFields":[],"resultHash":"{function}"}}"#,
            self.changes(function)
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
        self.driver
            .input(value::Time::ZERO, Input::Call { call, command });
    }

    /// Answers every frame the driver sends until it sends none, keeping the rows its turns name.
    fn drain(&mut self) -> Result<(), String> {
        loop {
            let mut frames = Vec::new();
            for effect in self.driver.effects() {
                match effect {
                    Effect::Send { frame, .. } => frames.push(frame),
                    Effect::Ended(ended) => {
                        self.ended = Some(ended.map_err(|exit| exit.message));
                    }
                    Effect::Tick(tick) => {
                        self.rows
                            .extend(tick.events.into_iter().filter_map(|event| match event {
                                remote::TickEvent::Row(row) | remote::TickEvent::Ahead(row) => {
                                    Some(row)
                                }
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
    }

    fn answer(&mut self, frame: &str) -> Result<(), String> {
        let frame: serde_json::Value = serde_json::from_str(frame).map_err(|e| e.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = u32::try_from(frame["newVersion"].as_u64().unwrap_or(0)).unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    let request = &add["args"][0]["request"];
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    if add["type"] == "Remove" {
                        self.feeds.remove(&query);
                    }
                    if add["type"] == "Add" && request["kind"] == "feed" {
                        let fields = request["fields"].as_array().map_or(0, Vec::len);
                        self.feeds.insert(query, fields);
                    }
                    if add["type"] == "Add" {
                        if let Some(answer) = self.served.answer(query, request) {
                            updates.push(format!(
                                r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                                answer?
                            ));
                        }
                    }
                    if add["type"] == "Add" && request["kind"] == "rerun" {
                        self.rerun = Some(query);
                    }
                    if add["type"] != "Add" || request["kind"] != "open" {
                        continue;
                    }
                    let function = request["functionName"].as_str().unwrap_or("");
                    let value = format!(
                        r#"{{"pages":[{}],"spans":[{{"at":0,"query":"{function}","args":{}}}]}}"#,
                        self.page(function),
                        request["args"]
                    );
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
            Some("Mutation") => {
                let request = &frame["args"][0]["request"];
                let id = frame["requestId"].as_u64().unwrap_or(0);
                if self.withholding && request["kind"] == "open" {
                    self.withheld.push(frame.to_string());
                    return Ok(());
                }
                let named = |list: &str| request[list].as_array().map_or(1, Vec::len);
                let result = match request["kind"].as_str() {
                    Some("open") => {
                        self.snapshots += named("fields");
                        self.opened(named("fields"))
                    }
                    Some("close") if request.get("holds").is_some() => {
                        format!(
                            r#"{{"closed":[{}]}}"#,
                            vec!["null"; named("holds")].join(",")
                        )
                    }
                    Some("batch") => {
                        let pins = request["pins"].as_array().map_or(0, Vec::len);
                        format!(
                            r#"{{"answers":[],"pinned":[{}]}}"#,
                            vec!["null"; pins].join(",")
                        )
                    }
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

    /// A snapshot `open` of `fields` fields answered with each at `seq`.
    fn opened(&self, fields: usize) -> String {
        let (_, pages, tops, root, _) =
            crate::fixture::deployment::Deployment::new().snapshot(sequence::Writer([0; 17]));
        let pages = pages
            .iter()
            .map(|page| format!(r#"{{"$bytes":"{}"}}"#, super::driver::base64(page)))
            .collect::<Vec<_>>()
            .join(",");
        let (seq, root, tops) = (
            self.seq,
            super::driver::base64(&root),
            super::driver::base64(&tops),
        );
        let opened = format!(
            r#"{{"hold":"h1","seq":{seq},"root":{{"$bytes":"{root}"}},"tops":{{"$bytes":"{tops}"}},"held":[],"capability":{{"seq":{seq},"cap":"{CAP}"}},"page":{{"pages":[{pages}],"next":{{"$bytes":""}},"done":true}},"named":[]}}"#
        );
        format!(r#"{{"opened":[{}]}}"#, vec![opened; fields].join(","))
    }

    /// Answers the snapshot opens withheld so far, and every frame that follows.
    fn release(&mut self) -> Result<(), String> {
        self.withholding = false;
        for frame in std::mem::take(&mut self.withheld) {
            self.answer(&frame)?;
        }
        self.drain()
    }

    fn moves(&mut self) -> (usize, usize) {
        let rows = std::mem::take(&mut self.rows);
        let whole = rows.iter().filter(|row| row.fields.is_empty()).count();
        (whole, rows.len() - whole)
    }

    /// Whether a turn since the last look named the field's row changed, whole or by the field.
    fn named(&mut self) -> bool {
        std::mem::take(&mut self.rows).iter().any(|row| {
            row.table == "notes"
                && row.id == ROW
                && (row.fields.is_empty() || row.fields.iter().any(|field| field == "body"))
        })
    }
}

/// What the store answers a read of the field: readable, refused pending, or another failure.
fn read(store: &EmbeddedStore) -> &'static str {
    let reference = storage::reference("notes", ROW, "body");
    match store.fields().read(&field(&reference)) {
        Ok(_) => "readable",
        Err(StorageError::FieldPending(_)) => "pending",
        Err(_) => "failed",
    }
}

/// The scope that holds `hold` and releases `release`.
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

impl Played {
    /// A driver over a fresh store under `dir/name`, connected to a deployment disclosing the
    /// note's field at `seq`, holding `functions`; and the store.
    fn open(
        dir: &Path,
        name: &str,
        setup: Setup,
        functions: &[&str],
    ) -> Result<(Self, Arc<EmbeddedStore>), String> {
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
        let mut schema = schema();
        for table in &mut schema.tables {
            let mut def = (**table).clone();
            for field in &mut def.merge_fields {
                field.optional = setup.optional;
            }
            *table = Arc::new(def);
        }
        store
            .migration()
            .prepare(&schema)
            .map_err(|error| error.to_string())?;
        // A store opens no snapshot before an identity read names its epoch
        // (docs/spec/sync/reset.md, Pushed): this one has read it.
        store
            .deployment()
            .epoch_write(&Epoch::Before)
            .map_err(|error| error.to_string())?;
        let reader = Arc::clone(&store);
        let config = remote::RemoteConfig::new(
            remote::DeploymentUrl::parse("http://127.0.0.1:9")
                .map_err(|error| error.to_string())?,
        );
        let mut driver = RemoteDriver::open(
            config,
            store,
            value::Entropy::new(entropy.read()),
            value::Time::ZERO,
            Operations::default(),
        )
        .map_err(|error| error.to_string())?;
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
        let socket = driver
            .effects()
            .iter()
            .rev()
            .find_map(|effect| match effect {
                Effect::Connect { socket, .. } => Some(*socket),
                _ => None,
            })
            .ok_or("the driver asked for no socket")?;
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
            seq: setup.seq,
            withholding: setup.withholding,
            count: setup.count,
            lazy: setup.lazy,
            withheld: Vec::new(),
            rows: Vec::new(),
            ended: None,
            served: super::driver::Served::default(),
            rerun: None,
            feeds: std::collections::BTreeMap::new(),
            snapshots: 0,
        };
        played.drain()?;
        Ok((played, reader))
    }
}

/// Opens, closes and opens the note again: what the store answers after each, and whether the
/// reopen's turns named the row.
fn reopen(dir: &Path) -> Result<([&'static str; 3], bool, usize), String> {
    let (mut played, reader) = Played::open(
        dir,
        "reopened",
        Setup::default(),
        &["notes:list", "notes:get"],
    )?;
    let opened = read(&reader);
    played.call(3, scope(&[], &["notes:get"]));
    played.call(4, pull());
    played.drain()?;
    let closed = read(&reader);
    played.rows.clear();
    played.call(5, scope(&["notes:get"], &[]));
    played.call(6, pull());
    played.drain()?;
    let reopened = read(&reader);
    let whole = played
        .rows
        .iter()
        .filter(|row| row.fields.is_empty())
        .count();
    Ok(([opened, closed, reopened], played.named(), whole))
}

fn started(dir: &Path, sealed: bool, manifest: bool) -> Result<(usize, usize, bool), String> {
    let name = format!("started-{sealed}-{manifest}");
    let setup = Setup {
        optional: true,
        lazy: manifest,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, &name, setup, &["notes:list"])?;
    played.rows.clear();
    let function = if sealed { "notes:get" } else { "notes:lazy" };
    played.call(3, scope(&[function], &[]));
    played.call(4, pull());
    played.drain()?;
    let (whole, by_field) = played.moves();
    let held = reader
        .doc()
        .held("notes", &[ROW.to_owned()], &["body".to_owned()])
        .map_err(|error| error.to_string())?;
    Ok((whole, by_field, held.first() == Some(&true)))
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
    played.call(3, scope(&["notes:get"], &[]));
    played.call(4, pull());
    played.drain()?;
    let first = (operations() - before, played.moves().0);
    let before = operations();
    played.call(5, scope(&["notes:one"], &[]));
    played.call(6, pull());
    played.drain()?;
    Ok([first, (operations() - before, played.moves().0)])
}

/// The note closes while its field's snapshot `open` is unanswered, then the open answers: how the
/// driver ended, if it did, whether its `open` was sent, and what the store answers the field.
fn letgo(dir: &Path) -> Result<(Ended, bool, &'static str), String> {
    let setup = Setup {
        seq: 3,
        withholding: true,
        ..Setup::default()
    };
    let (mut played, reader) = Played::open(dir, "letgo", setup, &["notes:list", "notes:get"])?;
    let asked = !played.withheld.is_empty();
    played.call(3, scope(&[], &["notes:get"]));
    played.call(4, pull());
    played.drain()?;
    played.release()?;
    Ok((played.ended, asked, read(&reader)))
}

/// docs/spec/fields/feeds.yaml, Ahead
fn behind(dir: &Path) -> Result<([&'static str; 3], u64, [bool; 2]), String> {
    let (mut played, reader) = Played::open(dir, "behind", Setup::default(), &["notes:get"])?;
    let held = read(&reader);
    played.seq = 1;
    played.withholding = true;
    played.call(3, scope(&["notes:one"], &[]));
    played.call(4, pull());
    played.drain()?;
    let disclosed = read(&reader);
    let left = played.named();
    played.release()?;
    let landed = read(&reader);
    let reference = storage::reference("notes", ROW, "body");
    let seq = reader
        .fields()
        .seq(&field(&reference))
        .map_err(|error| error.to_string())?;
    Ok(([held, disclosed, landed], seq, [left, played.named()]))
}

/// The store moves to another partition under the session holding the list, its field a
/// manifest: how the driver ended once its next store job ran, and what the field read before.
fn moved(dir: &Path) -> Result<(Ended, &'static str), String> {
    let (mut played, reader) = Played::open(dir, "moved", Setup::default(), &["notes:list"])?;
    let manifest = read(&reader);
    let identity = value::Value::Object(Object::from_iter([(
        "tokenIdentifier".to_owned(),
        value::Value::String("signed".to_owned()),
    )]));
    reader
        .identity()
        .write("user|signed", Some(&identity))
        .map_err(|error| error.to_string())?;
    played.call(3, pull());
    played.drain()?;
    Ok((played.ended, manifest))
}

/// docs/spec/sync/pages.yaml, Closing
pub(super) struct Lulled {
    pub(super) followed: usize,
    pub(super) asleep: usize,
    pub(super) woken: usize,
    pub(super) snapshots: usize,
    pub(super) fetches: usize,
    /// The allocations, store operations and entries stepped of the leave, then of the hold again.
    pub(super) costs: [(u64, u64, u64); 2],
}

impl Played {
    fn followed(&self) -> usize {
        self.feeds.values().sum()
    }

    fn rewatch(&mut self) -> Result<(), String> {
        let updates = self
            .served
            .moved()?
            .into_iter()
            .map(|(query, value)| {
                format!(
                    r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                )
            })
            .collect::<Vec<_>>();
        let (set, ts) = self.version;
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(ts),
            super::driver::timestamp(ts + 1),
            updates.join(",")
        );
        self.version = (set, ts + 1);
        self.feed(&text);
        self.drain()
    }

    fn move_to(&mut self, seq: u64) -> Result<(), String> {
        self.rewatch()?;
        self.seq = seq;
        let mut updates = Vec::new();
        for (query, key) in self.served.spans.clone() {
            let Some(function) = key
                .split(';')
                .find_map(|named| named.strip_prefix("query="))
            else {
                continue;
            };
            let changed = format!(
                r#"{{"changes":[{}]}}"#,
                self.changes(function.trim_matches('"'))
            );
            let value = self.served.change(query, &changed)?;
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
            ));
        }
        let (set, ts) = self.version;
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::driver::timestamp(ts),
            super::driver::timestamp(ts + 1),
            updates.join(",")
        );
        self.version = (set, ts + 1);
        self.feed(&text);
        self.drain()
    }
}

pub(super) fn lulled(dir: &Path, n: usize) -> Result<Lulled, String> {
    let functions = (0..n).map(|at| format!("notes:at{at}")).collect::<Vec<_>>();
    let named = functions.iter().map(String::as_str).collect::<Vec<_>>();
    let setup = Setup {
        seq: 1,
        count: n,
        ..Setup::default()
    };
    let (mut played, store) = Played::open(dir, &format!("lulled-{n}"), setup, &named)?;
    played.move_to(2)?;
    let followed = played.followed();
    let entries = || {
        named
            .iter()
            .map(|function| subscription(function))
            .collect()
    };
    let scoped = |played: &mut Played, call: u64, scope: RemoteScope| {
        let counters = store.maintenance().counters();
        let (usage, drained) = crate::HEAP.measure(|| {
            played.call(call, Command::Scope(scope));
            played.call(call + 1, pull());
            played.drain()
        });
        let after = store.maintenance().counters();
        drained.map(|()| {
            (
                usage.blocks,
                after.operations - counters.operations,
                after.steps - counters.steps,
            )
        })
    };
    let leaving = scoped(
        &mut played,
        3,
        RemoteScope {
            leave: entries(),
            ..RemoteScope::default()
        },
    )?;
    let asleep = played.followed();
    let (snapshots, fetches) = (played.snapshots, played.served.fetches);
    let held = scoped(
        &mut played,
        5,
        RemoteScope {
            hold: entries(),
            ..RemoteScope::default()
        },
    )?;
    Ok(Lulled {
        followed,
        asleep,
        woken: played.followed(),
        snapshots: played.snapshots - snapshots,
        fetches: played.served.fetches - fetches,
        costs: [leaving, held],
    })
}

/// docs/spec/sync/pages.yaml, Closing
fn lingered(dir: &Path) -> Result<(usize, usize), String> {
    let setup = Setup {
        seq: 3,
        withholding: true,
        ..Setup::default()
    };
    let (mut played, _store) = Played::open(dir, "lingered", setup, &["notes:get"])?;
    if played.withheld.is_empty() {
        return Err("no snapshot is on the wire".to_owned());
    }
    played.call(
        3,
        Command::Scope(RemoteScope {
            leave: vec![subscription("notes:get")],
            ..RemoteScope::default()
        }),
    );
    played.call(4, pull());
    played.drain()?;
    played.release()?;
    let left = played.followed();
    played.call(
        5,
        Command::Scope(RemoteScope {
            hold: vec![subscription("notes:get")],
            ..RemoteScope::default()
        }),
    );
    played.call(6, pull());
    played.drain()?;
    Ok((left, played.followed()))
}

/// docs/spec/sync/pages.yaml, Closing
fn relanded(dir: &Path) -> Result<(usize, usize, usize), String> {
    let setup = Setup {
        seq: 1,
        ..Setup::default()
    };
    let (mut played, _store) = Played::open(dir, "relanded", setup, &["notes:get"])?;
    played.move_to(2)?;
    let (query, _) = played
        .served
        .spans
        .last()
        .cloned()
        .ok_or("no page is watched")?;
    let (set, ts) = played.version;
    let text = format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{{"type":"QueryUpdated","queryId":{query},"value":{{"split":true}},"logLines":[]}}]}}"#,
        super::driver::timestamp(ts),
        super::driver::timestamp(ts + 1),
    );
    played.version = (set, ts + 1);
    played.feed(&text);
    played.drain()?;
    let on_wire = played.rerun.ok_or("no re-run is on the wire")?;
    played.call(
        3,
        Command::Scope(RemoteScope {
            leave: vec![subscription("notes:get")],
            ..RemoteScope::default()
        }),
    );
    played.call(4, pull());
    played.drain()?;
    let page = played.page("notes:get");
    let value = format!(r#"{{"pages":[{page}],"spans":[{{"at":0,"query":"notes:get"}}]}}"#);
    let (set, ts) = played.version;
    let text = format!(
        r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{{"type":"QueryUpdated","queryId":{on_wire},"value":{value},"logLines":[]}}]}}"#,
        super::driver::timestamp(ts),
        super::driver::timestamp(ts + 1),
    );
    played.version = (set, ts + 1);
    played.feed(&text);
    played.drain()?;
    let left = played.followed();
    let landed = played.rerun.map_or(0, |_| 1);
    played.call(
        5,
        Command::Scope(RemoteScope {
            hold: vec![subscription("notes:get")],
            ..RemoteScope::default()
        }),
    );
    played.call(6, pull());
    played.drain()?;
    Ok((left, played.followed(), landed))
}

fn left_gate(dir: &Path) -> Result<bool, String> {
    let (left, woken) = lingered(dir)?;
    let (relanded, rewoken, rerun) = relanded(dir)?;
    let mut held = true;
    for (name, followed, expected) in [
        ("left under a snapshot: installed, feeds followed", left, 0),
        (
            "left under a snapshot: held again, feeds followed",
            woken,
            1,
        ),
        ("left under a re-run: landed, feeds followed", relanded, 0),
        (
            "left under a re-run: held again, feeds followed",
            rewoken,
            1,
        ),
        ("left under a re-run: re-runs on the wire", rerun, 1),
    ] {
        let pass = followed == expected;
        println!(
            "{}",
            super::gate(
                "H1",
                name,
                "fields a feed follows",
                (1, 1),
                (followed, followed),
                &format!("= {expected}"),
                pass
            )
        );
        held &= pass;
    }
    Ok(held)
}

fn resident(dir: &Path, n: usize) -> Result<(i64, [i64; 4]), String> {
    let (mut played, _store) = Played::open(dir, &format!("resident-{n}"), Setup::default(), &[])?;
    let held = (0..n)
        .map(|at| {
            let note = format!("k{at:031}");
            Arc::new(RemoteSubscription {
                pull_fn: "notes:get".to_owned(),
                pull_args: Value::Object(Object::from_iter([(
                    "noteId".to_owned(),
                    Value::String(note.clone()),
                )])),
                result_cache_key: value::Hex::encode(&value::Domain::VALUE.hash(note.as_bytes())),
                cursor: None,
                end: None,
            })
        })
        .collect::<Vec<_>>();
    let before = crate::HEAP.thread().live;
    played.call(
        3,
        Command::Scope(RemoteScope {
            hold: held.iter().map(Arc::clone).collect(),
            release: Vec::new(),
            leave: Vec::new(),
        }),
    );
    played.call(4, pull());
    played.drain()?;
    let live = crate::HEAP.thread().live - before;
    let per = i64::try_from(n).unwrap_or(i64::MAX);
    let parts = [Part::Rows, Part::Feeds, Part::Client, Part::Scope].map(|part| {
        let kept = crate::HEAP.thread().live;
        played.driver.shed(part);
        (kept - crate::HEAP.thread().live) / per
    });
    Ok((live / per, parts))
}

fn residents(dir: &Path) -> Result<bool, String> {
    let n = 50;
    let ((small, few), (large, many)) = (resident(dir, n)?, resident(dir, 10 * n)?);
    for (held, [rows, feeds, client, scope]) in [(n, few), (10 * n, many)] {
        println!(
            "H4 at {held}: rows lane {rows} B, feeds {feeds} B, sync client {client} B, scope {scope} B an entry"
        );
    }
    let held = large <= 2 * small.max(1);
    println!(
        "{}",
        super::gate(
            "H4",
            "held subscriptions: resident",
            "live bytes an entry",
            (n as u64, 10 * n as u64),
            (small, large),
            "<= 2x",
            held
        )
    );
    Ok(held)
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let resident = residents(dir)?;
    let ([opened, closed, reopened], named, whole) = reopen(dir)?;
    let mut held = left_gate(dir)?;
    for (name, answer, expected) in [
        ("reopened field: opened", opened, "readable"),
        ("reopened field: closed", closed, "pending"),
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
            (u8::from(named), u8::from(named)),
            ">= 1",
            named
        )
    );
    held &= starts(dir, whole)?;
    held &= landings(dir)?;
    let (ended, asked, field) = letgo(dir)?;
    let ran = ended.is_none();
    for (name, unit, shown, expected, pass) in [
        (
            "let-go field: snapshot asked",
            "snapshot opens sent",
            u8::from(asked),
            ">= 1",
            asked,
        ),
        (
            "let-go field: driver runs on",
            "driver ends",
            u8::from(!ran),
            "= 0",
            ran,
        ),
        (
            "let-go field: held as a manifest",
            "store read pending",
            u8::from(field == "pending"),
            "= 1",
            field == "pending",
        ),
    ] {
        if let (false, Some(Err(why))) = (pass, &ended) {
            println!("{name}: the driver ended: {why}");
        }
        println!(
            "{}",
            super::gate("H2", name, unit, (1, 1), (shown, shown), expected, pass)
        );
        held &= pass;
    }
    held &= behinds(dir)?;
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
    Ok(held && named && resident)
}

fn behinds(dir: &Path) -> Result<bool, String> {
    let mut held = true;
    let ([before, disclosed, landed], seq, [left, named]) = behind(dir)?;
    for (name, answer, expected) in [
        ("field behind its page: held", before, "readable"),
        (
            "field behind its page: disclosed past it",
            disclosed,
            "pending",
        ),
        ("field behind its page: snapshot landed", landed, "readable"),
    ] {
        let pass = answer == expected;
        println!(
            "{}",
            super::gate(
                "H7",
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
            "H7",
            "field behind its page: disclosure names its row",
            "turns naming the row",
            (1, 1),
            (u8::from(left), u8::from(left)),
            ">= 1",
            left
        )
    );
    held &= left;
    let pass = seq == 1 && named;
    println!(
        "{}",
        super::gate(
            "H7",
            "field behind its page: landing names its row",
            "seq held, turns naming the row",
            (1, 1),
            (seq, u64::from(named)),
            "= 1, >= 1",
            pass
        )
    );
    held &= pass;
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
    for (name, sealed, manifest, whole, expected) in [
        (
            "started field: lazily, row moved whole",
            false,
            false,
            1,
            ">= 1",
        ),
        (
            "started field: sealed, row moved whole",
            true,
            false,
            1,
            ">= 1",
        ),
        (
            "manifest field: sealed, row not moved whole",
            true,
            true,
            0,
            "= 0",
        ),
    ] {
        let (moved, by_field, present) = started(dir, sealed, manifest)?;
        println!("H5 {name}: {moved} whole, {by_field} by the field, a manifest after: {present}");
        let pass = present
            && if whole == 0 {
                moved == 0
            } else {
                moved >= whole
            };
        println!(
            "{}",
            super::gate(
                "H5",
                name,
                "rows moved whole",
                (1, 1),
                (moved, moved),
                expected,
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
