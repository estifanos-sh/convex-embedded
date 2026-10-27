//! `reopened`: a note's field the device let go of, asked for again (`docs/spec/fields/feeds.md`,
//! `Arrives`), the driver fed inputs as a host would and a
//! deployment played in process, with no device.
//!
//! A list page holds the note's row and discloses its field lazily; the note's own page reads the
//! field, at seq 0, so the device holds it ready the moment the page discloses it. The app closes
//! the note: the field leaves, the row stays under the list, and a read of the field is refused
//! `EMBEDDED_FIELD_PENDING` at once, as a watch offline answers it. The app opens the note again
//! and the deployment answers the same page: the device holds the field again, and the turn that
//! holds it names its row changed, the event a watch that read the field while it was a manifest
//! runs again on. Each count prints one `gate` line.

use std::path::Path;
use std::sync::Arc;

use remote::{ChangedRow, RemoteDriver};
use remote::{Command, Effect, Input, Operations, RemoteScope, RemoteSubscription};
use storage::{EmbeddedStore, Field, FieldAt, StorageError, Value};
use value::Object;

use crate::fixture::device::schema;

const ROW: &str = "r0";
const REFERENCE: &[u8] = b"notes-r0-body";
const CAP: &str = "00112233445566778899aabbccddeeff";
static TEXT: sequence::Kind = sequence::Kind::Text;

/// The list and the note, each one page of the one row, the list reading no field of it.
fn subscription(function: &str) -> RemoteSubscription {
    RemoteSubscription {
        pull_fn: function.to_owned(),
        pull_args: Value::Object(Object::new()),
        result_cache_key: function.to_owned(),
        cursor: None,
        end: None,
    }
}

const fn pull() -> Command {
    Command::Pull {
        local_progress: false,
    }
}

fn field() -> Field<'static> {
    Field::new(FieldAt::new("notes", ROW, "body"), REFERENCE, &TEXT)
}

/// The deployment the driver speaks to: each open answers the row, its field disclosed lazily by
/// the list and at seq 0 under a capability by the note; every hold and close is granted.
struct Played {
    driver: RemoteDriver,
    socket: u32,
    version: (u32, u64),
    pages: u32,
    /// The rows the turns since the last look named changed.
    rows: Vec<ChangedRow>,
}

impl Played {
    fn page(function: &str) -> String {
        let disclosed = if function == "notes:list" {
            r#""lazy":true"#.to_owned()
        } else {
            format!(r#""seq":0,"cap":"{CAP}""#)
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
                                Self::page(open["functionName"].as_str().unwrap_or("")),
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
                let result = match request["kind"].as_str() {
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

/// Opens, closes and opens the note again: what the store answers after each, and whether the
/// reopen's turns named the row.
fn reopen(dir: &Path) -> Result<([&'static str; 3], bool), String> {
    let path = dir.join("reopened");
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
    let reader = Arc::clone(&store);
    let config = remote::RemoteConfig::new(
        remote::DeploymentUrl::parse("http://127.0.0.1:9").map_err(|error| error.to_string())?,
    );
    let mut driver = RemoteDriver::open(
        config,
        store,
        value::Entropy::new(entropy.read()),
        value::Time::ZERO,
        Operations::default(),
    )
    .map_err(|error| error.to_string())?;
    let scope = |hold: &[&str], release: &[&str]| {
        Command::Scope(RemoteScope {
            hold: hold.iter().map(|function| subscription(function)).collect(),
            release: release
                .iter()
                .map(|function| subscription(function))
                .collect(),
        })
    };
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: scope(&["notes:list", "notes:get"], &[]),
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
    let mut played = Played {
        driver,
        socket,
        version: (0, 0),
        pages: 0,
        rows: Vec::new(),
    };
    played.drain()?;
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

pub(super) fn run(dir: &Path) -> Result<bool, String> {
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
    Ok(held && named)
}
