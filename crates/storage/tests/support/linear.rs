//! The Linear bench's dataset (`packages/embedded/tests/bench/linear/data.ts`) and schema, for the
//! gates that measure a Linear-shaped store: labels, then each issue with its labels and comments.

use storage::{
    ColValue, ColumnDef, DocWrite, EmbeddedStore, IndexDef, StoreSchema, TableDef, TablePlacement,
    WriteBatch,
};

use super::device_options;

pub(crate) const ISSUES: usize = 10_000;
pub(crate) const BATCH: usize = 500;
pub(crate) const TEAMS: u32 = 10;
pub(crate) const USERS: u32 = 100;
pub(crate) const LABELS: u32 = 50;
pub(crate) const STATES: [&str; 6] = ["backlog", "todo", "progress", "review", "done", "canceled"];
pub(crate) const WORDS: [&str; 24] = [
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
        search_indexes: Vec::new(),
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
pub(crate) fn schema() -> StoreSchema {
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
pub(crate) struct Random(pub(crate) u32);

impl Random {
    pub(crate) fn raw(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut t = self.0;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 0x3d));
        t ^ (t >> 14)
    }

    pub(crate) fn next(&mut self) -> f64 {
        f64::from(self.raw()) / 4_294_967_296.0
    }

    pub(crate) fn below(&mut self, bound: u32) -> u32 {
        u32::try_from((u64::from(self.raw()) * u64::from(bound)) >> 32).expect("below its bound")
    }

    pub(crate) fn words(&mut self, count: u32) -> String {
        (0..count)
            .map(|_| WORDS[self.below(24) as usize])
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A local id as the runtime mints it: the table, one random prefix, then a counter.
pub(crate) fn id(table: &str, counter: usize) -> String {
    format!("{table}|9f3a61c0d2b4e857{counter:016x}")
}

pub(crate) fn write(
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

pub(crate) fn issue(random: &mut Random, at: usize) -> serde_json::Value {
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
pub(crate) fn load(store: &EmbeddedStore, issues: usize) -> u64 {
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
