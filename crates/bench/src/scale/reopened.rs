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
//! `resident`: the bytes the driver keeps for each held subscription once its page is open and
//! watched, at n and 10n entries; the host's `Arc` of each subscription is shared, not counted.
//! Each count prints one `gate` line.

use std::path::Path;
use std::sync::Arc;

use remote::driver::Part;
use remote::{ChangedRow, RemoteDriver};
use remote::{Command, Effect, Input, Operations, RemoteScope, RemoteSubscription};
use storage::{EmbeddedStore, Epoch, Field, FieldAt, StorageError, Value};
use value::Object;

use crate::fixture::device::schema;

const ROW: &str = "r0";
const REFERENCE: &[u8] = b"notes-r0-body";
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

const fn pull() -> Command {
    Command::Pull {
        local_progress: false,
    }
}

fn field() -> Field<'static> {
    Field::new(FieldAt::new("notes", ROW, "body"), REFERENCE, &TEXT)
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
    pages: u32,
    seq: u64,
    withholding: bool,
    withheld: Vec<String>,
    /// The rows the turns since the last look named changed.
    rows: Vec<ChangedRow>,
    ended: Ended,
}

impl Played {
    fn page(&self, function: &str) -> String {
        let disclosed = if function == "notes:list" {
            r#""lazy":true"#.to_owned()
        } else {
            format!(r#""seq":{},"cap":"{CAP}""#, self.seq)
        };
        let reference = String::from_utf8_lossy(REFERENCE);
        format!(
            r#"{{"base":0,"members":[{{"table":"notes","rowId":"{ROW}"}}],"changes":[{{"op":"put","table":"notes","rowId":"{ROW}","plainHash":"h","fields":{{}}}}],"merge":[{{"table":"notes","rowId":"{ROW}","field":"body","kind":"text","ref":"{reference}",{disclosed}}}],"files":[],"result":[null],"resultRows":[{{"path":"/0","table":"notes","rowId":"{ROW}"}}],"resultFields":[],"resultHash":"{function}"}}"#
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
                                remote::TickEvent::Row(row) => Some(row),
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
                    if add["type"] == "Add" && request["kind"] == "watch" {
                        let id = request["pageId"].as_str().unwrap_or("");
                        updates.push(format!(
                            r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"pageId":"{id}","removed":[],"base":0,"changes":[],"merge":[],"files":[]}},"logLines":[]}}"#
                        ));
                    }
                    if add["type"] != "Add" || request["kind"] != "open" {
                        continue;
                    }
                    let (pages, groups): (Vec<_>, Vec<_>) = request["opens"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|open| {
                            (
                                self.page(open["functionName"].as_str().unwrap_or("")),
                                r#"{"pages":[{"at":0}]}"#.to_owned(),
                            )
                        })
                        .unzip();
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"pages":[{}],"registration":{{"groups":[{}]}}}},"logLines":[]}}"#,
                        pages.join(","),
                        groups.join(",")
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
                let result = match request["kind"].as_str() {
                    Some("open") => {
                        let zero = "A".repeat(43);
                        let seq = self.seq;
                        format!(
                            r#"{{"opened":[{{"hold":"h1","seq":{seq},"root":{{"$bytes":"{zero}="}},"tops":{{"$bytes":""}},"count":0,"held":[],"capability":{{"seq":{seq},"cap":"{CAP}"}},"page":{{"pages":[],"next":{{"$bytes":""}},"done":true}},"named":[]}}]}}"#
                        )
                    }
                    Some("close") if request.get("holds").is_some() => {
                        r#"{"closed":[null]}"#.to_owned()
                    }
                    Some("hold") => {
                        let held = request["registration"]["groups"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|_| {
                                self.pages += 1;
                                format!(r#"{{"pageId":"pg{}"}}"#, self.pages)
                            })
                            .collect::<Vec<_>>();
                        format!(r#"{{"held":[{}]}}"#, held.join(","))
                    }
                    Some("close") => {
                        let closed = request["pageIds"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|page| format!(r#"{{"pageId":{page},"closed":true}}"#))
                            .collect::<Vec<_>>();
                        format!(r#"{{"pages":[{}]}}"#, closed.join(","))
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

    /// Answers the snapshot opens withheld so far, and every frame that follows.
    fn release(&mut self) -> Result<(), String> {
        self.withholding = false;
        for frame in std::mem::take(&mut self.withheld) {
            self.answer(&frame)?;
        }
        self.drain()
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
    match store.fields().read(&field()) {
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
    })
}

impl Played {
    /// A driver over a fresh store under `dir/name`, connected to a deployment disclosing the
    /// note's field at `seq`, holding `functions`; and the store.
    fn open(
        dir: &Path,
        name: &str,
        seq: u64,
        withholding: bool,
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
        store
            .migration()
            .prepare(&schema())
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
            pages: 0,
            seq,
            withholding,
            withheld: Vec::new(),
            rows: Vec::new(),
            ended: None,
        };
        played.drain()?;
        Ok((played, reader))
    }
}

/// Opens, closes and opens the note again: what the store answers after each, and whether the
/// reopen's turns named the row.
fn reopen(dir: &Path) -> Result<([&'static str; 3], bool), String> {
    let (mut played, reader) =
        Played::open(dir, "reopened", 0, false, &["notes:list", "notes:get"])?;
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
    Ok(([opened, closed, reopened], played.named()))
}

/// The note closes while its field's snapshot `open` is unanswered, then the open answers: how the
/// driver ended, if it did, whether its `open` was sent, and what the store answers the field.
fn letgo(dir: &Path) -> Result<(Ended, bool, &'static str), String> {
    let (mut played, reader) = Played::open(dir, "letgo", 3, true, &["notes:list", "notes:get"])?;
    let asked = !played.withheld.is_empty();
    played.call(3, scope(&[], &["notes:get"]));
    played.call(4, pull());
    played.drain()?;
    played.release()?;
    Ok((played.ended, asked, read(&reader)))
}

/// The store moves to another partition under the session holding the list, its field a
/// manifest: how the driver ended once its next store job ran, and what the field read before.
fn moved(dir: &Path) -> Result<(Ended, &'static str), String> {
    let (mut played, reader) = Played::open(dir, "moved", 0, false, &["notes:list"])?;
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

/// The bytes the driver keeps for each of `n` held subscriptions shaped as a note's, once each
/// has its page open and watched: the host keeps its own `Arc` of each, as the core does.
fn resident(dir: &Path, n: usize) -> Result<(i64, [i64; 4]), String> {
    let (mut played, _store) = Played::open(dir, &format!("resident-{n}"), 0, false, &[])?;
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

/// The resident gate at 50 and 500 held entries; prints its line.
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
    let ([opened, closed, reopened], named) = reopen(dir)?;
    let mut held = true;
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
