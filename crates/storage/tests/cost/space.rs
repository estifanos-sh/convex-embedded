//! A device row is stored once: its document and its index entries, with no second copy for
//! migration, which reads the source generation's documents. A Linear-shaped load stays within a
//! small multiple of its JSON, and a one-field update appends one small log frame.

use crate::support;

use storage::{
    ColValue, ColumnDef, DocWrite, EmbeddedStore, IndexDef, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};
use support::{device_options, log_bytes, stored_bytes};

const ISSUES: usize = 10_000;
const BATCH: usize = 500;
const TEAMS: u32 = 10;
const USERS: u32 = 100;
const LABELS: u32 = 50;
const STATES: [&str; 6] = ["backlog", "todo", "progress", "review", "done", "canceled"];
const WORDS: [&str; 24] = [
    "sync",
    "cache",
    "layout",
    "crash",
    "button",
    "migration",
    "index",
    "query",
    "latency",
    "offline",
    "editor",
    "comment",
    "filter",
    "sidebar",
    "search",
    "import",
    "export",
    "billing",
    "webhook",
    "keyboard",
    "shortcut",
    "tooltip",
    "render",
    "scroll",
];

fn column(name: &str) -> ColumnDef {
    ColumnDef {
        name: name.into(),
        field: None,
    }
}

fn index(name: &str, fields: &[&str]) -> IndexDef {
    IndexDef {
        name: name.into(),
        fields: fields.iter().map(|field| (*field).into()).collect(),
        columns: None,
    }
}

/// A table whose document validator declares `fields`, as the bench's schema does.
fn table(name: &str, fields: &[&str], columns: &[&str], indexes: Vec<IndexDef>) -> TableDef {
    let value: serde_json::Map<String, serde_json::Value> = fields
        .iter()
        .map(|field| {
            (
                (*field).to_owned(),
                serde_json::json!({ "fieldType": { "type": "any" }, "optional": false }),
            )
        })
        .collect();
    TableDef {
        name: name.into(),
        placement: TablePlacement::Device,
        local_fields: vec![],
        columns: columns.iter().map(|name| column(name)).collect(),
        merge_fields: vec![],
        document: Some(serde_json::json!({ "type": "object", "value": value })),
        indexes,
    }
}

/// The Linear bench's schema (`packages/embedded/tests/bench/linear/convex/schema.ts`).
fn schema() -> StoreSchema {
    StoreSchema {
        hash: "5".repeat(64),
        setup_hash: String::new(),
        tables: vec![
            table(
                "issues",
                &[
                    "key",
                    "team",
                    "state",
                    "assignee",
                    "priority",
                    "sortOrder",
                    "title",
                    "description",
                    "createdAt",
                    "updatedAt",
                ],
                &["team", "state", "sortOrder", "assignee", "updatedAt"],
                vec![
                    index("by_team_state", &["team", "state", "sortOrder"]),
                    index("by_assignee", &["assignee", "updatedAt"]),
                ],
            ),
            table("labels", &["key", "name", "color"], &[], vec![]),
            table(
                "issueLabels",
                &["issue", "label"],
                &["label", "issue"],
                vec![index("by_label", &["label"]), index("by_issue", &["issue"])],
            ),
            table(
                "comments",
                &["issue", "author", "body", "createdAt"],
                &["issue", "createdAt"],
                vec![index("by_issue", &["issue", "createdAt"])],
            ),
        ],
    }
}

/// The bench's mulberry32, so the rows hold the same kinds of values the bench's do.
struct Random(u32);

impl Random {
    fn raw(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3d));
        t ^ (t >> 14)
    }

    fn next(&mut self) -> f64 {
        f64::from(self.raw()) / 4_294_967_296.0
    }

    fn below(&mut self, bound: u32) -> u32 {
        u32::try_from((u64::from(self.raw()) * u64::from(bound)) >> 32).expect("below its bound")
    }

    fn words(&mut self, count: u32) -> String {
        (0..count)
            .map(|_| WORDS[self.below(24) as usize])
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A local id as the runtime mints it: the table, one random prefix, then a counter.
fn id(table: &str, counter: usize) -> String {
    format!("{table}|9f3a61c0d2b4e857{counter:016x}")
}

fn write(
    store: &EmbeddedStore,
    table: &str,
    id: String,
    data: &serde_json::Value,
    cols: &[&str],
) -> DocWrite {
    let cols = cols
        .iter()
        .map(|name| {
            let value = match &data[*name] {
                serde_json::Value::String(text) => ColValue::Text(text.clone()),
                serde_json::Value::Number(number) => ColValue::Real(number.as_f64().expect("f64")),
                _ => ColValue::Undefined,
            };
            ((*name).to_owned(), value)
        })
        .collect();
    DocWrite {
        table: table.into(),
        id,
        data: storage::testkit::data(&data.to_string()),
        cols,
        creation_time: store.clock().read().expect("clock"),
    }
}

fn issue(random: &mut Random, at: usize) -> serde_json::Value {
    let created = 1_700_000_000_000.0 + f64::from(u32::try_from(at).expect("issue")) * 60_000.0;
    let team = format!("team-{}", random.below(TEAMS));
    let state = STATES[random.below(6) as usize];
    let assignee = format!("user-{}", random.below(USERS));
    let priority = f64::from(random.below(5));
    let sort_order = random.next() * 1_000_000.0;
    let title = 4 + random.below(6);
    let title = random.words(title);
    let description = 30 + random.below(90);
    let description = random.words(description);
    let updated = created + f64::from(random.below(86_400_000));
    serde_json::json!({
        "key": format!("{}-{at}", team.to_uppercase()),
        "team": team,
        "state": state,
        "assignee": assignee,
        "priority": priority,
        "sortOrder": sort_order,
        "title": title,
        "description": description,
        "createdAt": created,
        "updatedAt": updated,
    })
}

/// Loads the Linear dataset at `issues` issues in batches of `BATCH` rows; answers its JSON bytes.
fn load(store: &EmbeddedStore, issues: usize) -> u64 {
    let mut random = Random(42);
    let mut app = 0u64;
    let mut pending: Vec<DocWrite> = Vec::new();
    let flush = |pending: &mut Vec<DocWrite>, app: &mut u64| {
        *app += pending
            .iter()
            .map(|write| {
                let data = storage::Value::decode(&write.data).expect("document data");
                storage::json::size(&data) as u64
            })
            .sum::<u64>();
        store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: std::mem::take(pending),
                    ..WriteBatch::default()
                },
                &device_options(),
            )
            .expect("commit");
    };
    for at in 0..LABELS as usize {
        let name = random.words(2);
        let color = format!("#{:06x}", random.below(0x00ff_ffff));
        let data =
            serde_json::json!({ "key": format!("label-{at}"), "name": name, "color": color });
        pending.push(write(store, "labels", id("labels", at), &data, &[]));
    }
    let (mut links, mut comments) = (0, 0);
    for at in 0..issues {
        let data = issue(&mut random, at);
        let created = data["createdAt"].as_f64().expect("createdAt");
        pending.push(write(
            store,
            "issues",
            id("issues", at),
            &data,
            &["team", "state", "sortOrder", "assignee", "updatedAt"],
        ));
        let mut seen = Vec::new();
        for _ in 0..random.below(4) {
            let label = random.below(LABELS);
            if seen.contains(&label) {
                continue;
            }
            seen.push(label);
            let data = serde_json::json!({ "issue": id("issues", at), "label": id("labels", label as usize) });
            pending.push(write(
                store,
                "issueLabels",
                id("issueLabels", links),
                &data,
                &["label", "issue"],
            ));
            links += 1;
        }
        for count in 0..random.below(7) {
            let author = format!("user-{}", random.below(USERS));
            let words = 8 + random.below(40);
            let body = random.words(words);
            let data = serde_json::json!({
                "issue": id("issues", at),
                "author": author,
                "body": body,
                "createdAt": created + f64::from(count + 1) * 3_600_000.0,
            });
            pending.push(write(
                store,
                "comments",
                id("comments", comments),
                &data,
                &["issue", "createdAt"],
            ));
            comments += 1;
        }
        if pending.len() >= BATCH {
            flush(&mut pending, &mut app);
        }
    }
    flush(&mut pending, &mut app);
    app
}

#[test]
fn a_linear_load_is_stored_within_its_json() {
    let path = storage::testkit::Scratch::path("space.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    let app = load(&store, ISSUES);
    store.wal().write().expect("checkpoint");
    let origins = store
        .sql_count("SELECT COUNT(*) FROM __embedded_origin WHERE kind = 2")
        .expect("count")
        .unwrap_or(0);
    let stored = stored_bytes(&path);
    let hundredths = stored * 100 / app;
    println!(
        "SPACE Linear {ISSUES} issues: {stored} bytes stored for {app} bytes of JSON ({}.{:02}x), {origins} origin records",
        hundredths / 100,
        hundredths % 100
    );
    assert_eq!(origins, 0, "device rows were copied into the origin log");
    // Binary values under their table's shape hold it at 1.13x.
    assert!(
        hundredths <= 120,
        "a Linear load of {ISSUES} issues took {stored} bytes for {app} bytes of JSON"
    );
}

/// An update of one field of one row appends one log frame of about the row: no index entry the
/// update leaves unchanged is rewritten, and neither is the row's id entry.
#[test]
fn a_one_field_update_appends_about_its_row() {
    let path = storage::testkit::Scratch::path("update.db");
    let store = EmbeddedStore::open(path.to_str().expect("utf-8"), "", "").expect("open");
    store.setup(&schema()).expect("setup");
    load(&store, 1_000);
    store.wal().write().expect("checkpoint");
    let mut random = Random(7);
    let mut data = issue(&mut random, 500);
    data["title"] = serde_json::json!("an updated title");
    let update = write(
        &store,
        "issues",
        id("issues", 500),
        &data,
        &["team", "state", "sortOrder", "assignee", "updatedAt"],
    );
    let created = update.creation_time;
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![update],
                ..WriteBatch::default()
            },
            &device_options(),
        )
        .expect("seed the row's index entries");
    data["title"] = serde_json::json!("an updated title, again");
    let mut update = write(
        &store,
        "issues",
        id("issues", 500),
        &data,
        &["team", "state", "sortOrder", "assignee", "updatedAt"],
    );
    update.creation_time = created;
    // The row as the store keeps it: its values under the table's shape, without field names.
    let storage::Value::Object(fields) = storage::Value::decode(&update.data).expect("data") else {
        panic!("an issue is an object");
    };
    let row = value::Shape::new(fields.keys().cloned())
        .encode(&fields)
        .len() as u64;
    let before = log_bytes(&path);
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![update],
                ..WriteBatch::default()
            },
            &device_options(),
        )
        .expect("update");
    let frame = log_bytes(&path) - before;
    println!("UPDATE one field of a {row} byte row appended {frame} log bytes");
    // The design's bound is row + 64. Beside the row's own op (its 43-byte key) and the 16-byte
    // frame header, the frame still carries the bootstrap commit-sequence high mark as a generic
    // table row (66 bytes) until the mark moves into the commit record, so the gate ratchets at
    // row + 130.
    assert!(
        frame <= row + 130,
        "a one-field update of a {row} byte row appended {frame} log bytes"
    );
}

/// A local field is stored once too: its row in the local-fields table, with no origin record;
/// migration reads the source generation's local fields.
#[test]
fn a_local_field_is_stored_once() {
    let store = EmbeddedStore::open(":memory:", "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "6".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "notes".into(),
                placement: TablePlacement::Replicated,
                local_fields: vec![storage::LocalFieldDef {
                    field: "draft".into(),
                    validator: None,
                }],
                columns: vec![],
                merge_fields: vec![],
                document: None,
                indexes: vec![],
            }],
        })
        .expect("setup");
    store
        .doc()
        .commit(
            WriteBatch {
                local_field_writes: (0..1_000)
                    .map(|row| storage::LocalFieldWrite {
                        table: "notes".into(),
                        id: format!("notes|{row:032}"),
                        field: "draft".into(),
                        value: serde_json::json!(format!("draft {row}")),
                    })
                    .collect(),
                ..WriteBatch::default()
            },
            &device_options(),
        )
        .expect("commit");
    let origins = store
        .sql_count("SELECT COUNT(*) FROM __embedded_origin WHERE kind = 3")
        .expect("count")
        .unwrap_or(0);
    println!("SPACE 1000 local fields: {origins} origin records");
    assert_eq!(origins, 0, "local fields were copied into the origin log");
}
