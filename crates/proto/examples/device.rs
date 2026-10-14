//! A device over stdin and stdout, for the Node harness that talks to the deployment
//! (`packages/embedded/bench/proto`): the product store's field store (`storage::Fields`), one
//! JSON command a line, one JSON answer a line. Byte fields travel base64; every command but
//! `open` names its field, a text field of the store's one table. Each command is the store's
//! transaction, and the device, its store's host, takes the maintenance step the commit owes.
//! `state` reports the process's counted heap.

use std::collections::BTreeMap;
use std::io::{BufRead, Write};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use sequence::{Answer, Entry, Kind, Writer};
use serde_json::{json, Value as Json};
use storage::{
    EmbeddedStore, Fed, Field, FieldAt, MaintenanceWake, MergeFieldDef, MergeFieldKind,
    StorageError, StoreSchema, TableDef, TablePlacement,
};
use value::Value;

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

const TABLE: &str = "proto";
const COLUMN: &str = "text";

fn bytes(value: &Json) -> Result<Vec<u8>, String> {
    STANDARD
        .decode(value.as_str().ok_or("not a string")?)
        .map_err(|error| error.to_string())
}

fn number(value: &Json) -> usize {
    value
        .as_u64()
        .and_then(|value| usize::try_from(value).ok())
        .unwrap_or(0)
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "it maps `Result` errors, which `map_err` hands over by value"
)]
fn failed(error: StorageError) -> String {
    format!("{error:?}")
}

struct Device {
    store: EmbeddedStore,
}

impl Device {
    fn open(dir: &str, replica: &str) -> Result<Self, StorageError> {
        std::fs::create_dir_all(dir).map_err(StorageError::Owner)?;
        let store = EmbeddedStore::open(&format!("{dir}/store"), "proto", "proto")?;
        store.setup(&StoreSchema {
            hash: "0".repeat(64),
            tables: vec![TableDef {
                name: TABLE.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: COLUMN.to_owned(),
                    kind: MergeFieldKind::Text,
                    optional: false,
                    projection: None,
                    shape: None,
                    member: None,
                }],
                document: None,
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }],
        })?;
        let device = Self { store };
        device.store.fields().bind(Writer::replica(replica))?;
        device.maintain()?;
        Ok(device)
    }

    fn writer(&self) -> Result<Writer, StorageError> {
        self.store
            .fields()
            .replica()?
            .writer
            .ok_or_else(|| StorageError::Invariant("no writer".to_owned()))
    }

    /// The engine's step the last commit owes: the device is its own store's host.
    fn maintain(&self) -> Result<(), StorageError> {
        let frames = self.store.maintenance().wake(MaintenanceWake::Commit)?;
        if frames > 0 {
            self.store.maintenance().step(frames)?;
        }
        Ok(())
    }

    fn field<'a>(name: &'a str, kind: &'a Kind) -> Field<'a> {
        Field::new(FieldAt::new(TABLE, name, COLUMN), name.as_bytes(), kind)
    }

    /// The field's overlay, holding it first: the harness opens a field it has never held at
    /// seq 0 and follows the feed from there.
    fn text(&self, field: &Field<'_>) -> Result<String, StorageError> {
        self.store.fields().hold(field, 0, None)?;
        match self.store.fields().read(field)? {
            Value::String(text) => Ok(text),
            _ => Err(StorageError::Invariant("a text field's value".to_owned())),
        }
    }

    /// The handler's write on the device: `remove` scalars at `pos` replaced by `text`, authored
    /// against the overlay and sent at once.
    fn edit(&self, field: &Field<'_>, command: &Json) -> Result<Json, StorageError> {
        let base = self.text(field)?;
        let chars: Vec<char> = base.chars().collect();
        let pos = number(&command["pos"]).min(chars.len());
        let remove = number(&command["remove"]).min(chars.len() - pos);
        let mut written: String = chars[..pos].iter().collect();
        written.push_str(command["text"].as_str().unwrap_or(""));
        written.extend(&chars[pos + remove..]);
        let fields = self.store.fields();
        let replica = fields.replica()?;
        let counter = replica.next;
        let mut record = fields.author(
            counter,
            &counter.to_string(),
            &[(*field, Value::String(written))],
        )?;
        fields.batch()?;
        fields.send(counter)?;
        self.maintain()?;
        // The harness names each keystroke's base by its record's write of the field: one that
        // changes nothing travels as a write of no edits, as the prototype's device sent it.
        if record.fields.is_empty() {
            record.fields.push(sequence::Write {
                field: field.name.to_vec(),
                base: fields.seq(field)?,
                view: [0; 32],
                cap: None,
                edits: Vec::new(),
                sig: None,
            });
        }
        let image = command["image"]
            .as_bool()
            .unwrap_or(false)
            .then(|| self.text(field))
            .transpose()?;
        let mut pending = fields.pending(field)?;
        pending.retain(|held| *held != record.counter);
        Ok(json!({
            "counter": record.counter,
            "base": record.fields.first().map_or(0, |write| write.base),
            "pending": pending,
            "record": STANDARD.encode(record.encode()),
            "len": fields.len(field)?,
            "changes": record.commands(),
            "text": image,
        }))
    }

    fn answer(&self, field: &Field<'_>, command: &Json) -> Result<Json, String> {
        let mut entries = Vec::new();
        for entry in command["entries"].as_array().ok_or("no entries")? {
            entries.push(Entry::decode(&bytes(entry)?).map_err(|error| format!("{error:?}"))?);
        }
        let fields = self.store.fields();
        let before = fields.hold(field, 0, None).map_err(failed)?;
        // The harness's fields are plain texts, whose branch replays no Head record.
        let fed = fields
            .answer(field, &entries, &BTreeMap::new())
            .map_err(failed)?;
        self.maintain().map_err(failed)?;
        Ok(match fed {
            Fed::Applied { seq, own } => {
                // Every entry this answer applied, as `[writer, counter]`: when another device's
                // keystroke became visible here.
                let applied: Vec<Json> = entries
                    .iter()
                    .filter(|entry| entry.seq > before)
                    .map(|entry| json!([STANDARD.encode(entry.writer.0), entry.counter]))
                    .collect();
                json!({ "ok": true, "seq": seq, "own": own, "applied": applied })
            }
            Fed::Gap { holds, answer } => {
                json!({ "ok": false, "gap": true, "holds": holds, "answer": answer })
            }
            Fed::Wait(counter) => json!({ "ok": false, "wait": counter }),
            Fed::Mismatch(what) => json!({ "ok": false, "error": what }),
        })
    }

    fn stage(&self, field: &Field<'_>, command: &Json) -> Result<Json, String> {
        let mut pages = Vec::new();
        for page in command["pages"].as_array().ok_or("no pages")? {
            pages.push(bytes(page)?);
        }
        let root = match command.get("root") {
            Some(root) if !root.is_null() => {
                Some(<[u8; 32]>::try_from(bytes(root)?).map_err(|_| "a root is 32 bytes")?)
            }
            _ => None,
        };
        let held: Vec<u64> = command["held"].as_array().map_or_else(Vec::new, |held| {
            held.iter().filter_map(Json::as_u64).collect()
        });
        let fields = self.store.fields();
        fields.hold(field, 0, None).map_err(failed)?;
        // The harness opens one snapshot of a field at a time and reads it through before the
        // next, so the seq it pins names the answer.
        let seq = command["seq"].as_u64().unwrap_or(0);
        let staged = fields
            .stage(field, &seq.to_be_bytes(), seq, &pages, root, &held)
            .map_err(failed)?;
        self.maintain().map_err(failed)?;
        let held = staged?;
        Ok(json!({
            "ok": true,
            "seq": fields.seq(field).map_err(failed)?,
            "len": fields.len(field).map_err(failed)?,
            "own": held.unwrap_or_default(),
        }))
    }

    fn settle(&self, field: &Field<'_>, command: &Json) -> Result<Json, StorageError> {
        let counter = command["counter"].as_u64().unwrap_or(0);
        // A Head waits for the deployment's write for it; a run that wrote nothing or was
        // refused leaves at once.
        let answer = match command["outcome"].as_str().unwrap_or("merge") {
            "merge" => Answer::Merge { counter },
            "head" => Answer::Head { counter },
            "none" => Answer::None { counter },
            _ => Answer::Rejected {
                counter,
                data: None,
            },
        };
        let fields = self.store.fields();
        let reauthored = fields.settle(&answer)?;
        self.maintain()?;
        Ok(json!({ "ok": true, "len": fields.len(field)?, "reauthored": reauthored }))
    }

    fn state(&self, field: &Field<'_>) -> Result<Json, StorageError> {
        let usage = HEAP.process();
        self.store.fields().hold(field, 0, None)?;
        let shown = self.store.fields().shown(field)?;
        let text = |value: &Value| match value {
            Value::String(text) => text.clone(),
            _ => String::new(),
        };
        Ok(json!({
            "text": text(&shown.overlay),
            "canonical": text(&shown.canonical),
            "seq": shown.seq,
            "pending": shown.pending,
            "divergences": shown.divergences,
            "archive": shown.archive.iter().map(text).collect::<Vec<_>>(),
            "root": STANDARD.encode(shown.root),
            "live": usage.live,
            "peak": usage.peak,
        }))
    }
}

fn handle(device: &mut Option<Device>, command: &Json) -> Result<Json, String> {
    let op = command["op"].as_str().unwrap_or("");
    if op == "open" {
        let opened = Device::open(
            command["dir"].as_str().unwrap_or("."),
            command["replica"].as_str().unwrap_or(""),
        )
        .map_err(failed)?;
        let writer = STANDARD.encode(opened.writer().map_err(failed)?.0);
        *device = Some(opened);
        return Ok(json!({ "ok": true, "writer": writer }));
    }
    let device = device.as_ref().ok_or("not open")?;
    let name = command["field"].as_str().unwrap_or("");
    let kind = Kind::Text;
    let field = Device::field(name, &kind);
    match op {
        "pending" => {
            let fields = device.store.fields();
            fields.hold(&field, 0, None).map_err(failed)?;
            Ok(json!({ "ok": true, "pending": fields.pending(&field).map_err(failed)? }))
        }
        "seq" => {
            let fields = device.store.fields();
            let seq = fields.hold(&field, 0, None).map_err(failed)?;
            Ok(json!({ "ok": true, "seq": seq, "len": fields.len(&field).map_err(failed)? }))
        }
        "edit" => device.edit(&field, command).map_err(failed),
        "answer" => device.answer(&field, command),
        "stage" => device.stage(&field, command),
        "settle" => device.settle(&field, command).map_err(failed),
        "state" => device.state(&field).map_err(failed),
        _ => Err(format!("unknown op {op}")),
    }
}

fn main() {
    let mut device = None;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let answer = match serde_json::from_str::<Json>(&line) {
            Ok(command) => {
                handle(&mut device, &command).unwrap_or_else(|error| json!({ "error": error }))
            }
            Err(error) => json!({ "error": error.to_string() }),
        };
        if writeln!(stdout, "{answer}")
            .and_then(|()| stdout.flush())
            .is_err()
        {
            break;
        }
    }
    if let Some(device) = device {
        if let Err(error) = device.store.close() {
            eprintln!("closing the store: {error}");
        }
    }
}
