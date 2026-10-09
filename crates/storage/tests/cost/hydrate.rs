//! A field the store no longer holds hydrated (a reopen) is hydrated by the first edit that needs
//! it, at a cost linear in what the field holds (its groups, marks, nodes or items) and flat in
//! everything beside it: how many actors wrote it, how many other collaborative fields its row
//! holds, and how many writes wait to be pushed. Counted in engine keys and heap blocks.

use std::sync::atomic::{AtomicUsize, Ordering};

use hegel::{generators as gs, Hegel, TestCase};
use serde_json::{json, Value};
use storage::{
    CommitOptions, DocWrite, EmbeddedStore, FieldAt, MergeAuthorPlan, MergeFieldAuthorRequest,
    MergeFieldDef, MergeFieldKind, MergeOp, MergeOperation, MutationCall, RowKey, StoreSchema,
    TableDef, TablePlacement, WriteBatch,
};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support::{self, terminal_options};
use crate::HEAP;

static CASE: AtomicUsize = AtomicUsize::new(0);

/// A table `notes` whose rows hold `texts` collaborative texts, `t0` onward, and a document `doc`.
pub(super) fn schema(texts: usize) -> StoreSchema {
    let field = |field: String, kind| MergeFieldDef {
        field,
        kind,
        optional: false,
        projection: None,
        member: None,
        shape: None,
    };
    StoreSchema {
        hash: format!("{texts:064}"),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "notes".to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields: (0..texts)
                .map(|at| field(format!("t{at}"), MergeFieldKind::Text))
                .chain([field("doc".to_owned(), MergeFieldKind::Doc)])
                .collect(),
            document: None,
            indexes: Vec::new(),
        }],
    }
}

/// A store at a fresh path, its rows `n0` onward inserted.
pub(super) struct Fixture {
    path: std::path::PathBuf,
    texts: usize,
    pub(super) store: EmbeddedStore,
}

impl Fixture {
    /// A fresh store whose actors are drawn from one seed and whose maps hash under the fixed
    /// key, so every shape lays its identities and maps out alike and the blocks counted are the
    /// same on every run.
    pub(super) fn new(texts: usize, rows: usize) -> Self {
        merge::hash::fix(true);
        storage::testkit::actors(Some(1));
        let case = CASE.fetch_add(1, Ordering::Relaxed);
        let path = storage::testkit::Scratch::path(&format!("hydrate_{case}.db"));
        let store = Self::opened(&path, texts);
        store
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: (0..rows)
                        .map(|row| DocWrite {
                            table: "notes".to_owned(),
                            id: format!("n{row}"),
                            data: storage::testkit::data("{}"),
                            cols: Vec::new(),
                            creation_time: 1.0,
                        })
                        .collect(),
                    fresh_ids: (0..rows)
                        .map(|row| RowKey {
                            table: "notes".to_owned(),
                            document_id: format!("n{row}"),
                        })
                        .collect(),
                    ..WriteBatch::default()
                },
                &support::inserting("rows"),
            )
            .expect("rows");
        Self { path, texts, store }
    }

    fn opened(path: &std::path::Path, texts: usize) -> EmbeddedStore {
        let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
        store.setup(&schema(texts)).expect("setup");
        store
    }

    /// The store closed and opened again, holding nothing hydrated.
    pub(super) fn reopen(self) -> Self {
        self.store.close().expect("close");
        drop(self.store);
        let store = Self::opened(&self.path, self.texts);
        Self { store, ..self }
    }

    pub(super) fn commit(
        &self,
        row: &str,
        field: &str,
        operation: MergeOperation,
        options: &CommitOptions,
    ) {
        self.store
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "notes".to_owned(),
                            document_id: row.to_owned(),
                        },
                        field: field.to_owned(),
                        seed: None,
                        operation,
                    }],
                    ..WriteBatch::default()
                },
                options,
            )
            .expect("commit");
    }

    /// Authors `commands` into row `n0`'s document; the plan's `result`.
    pub(super) fn author(&self, commands: &Value, result: &Value) -> Value {
        let plan = json!({ "commands": commands, "result": result }).to_string();
        let executed = self
            .store
            .merge()
            .author()
            .execute(
                MergeFieldAuthorRequest {
                    table: "notes".to_owned(),
                    row_id: "n0".to_owned(),
                    field: "doc".to_owned(),
                    kind: MergeFieldKind::Doc,
                },
                MergeAuthorPlan::from_json(&plan).expect("plan"),
            )
            .expect("author");
        self.commit(
            "n0",
            "doc",
            MergeOperation::Plan {
                plan: storage::testkit::plan(&plan).expect("plan"),
                group: None,
            },
            &CommitOptions::default(),
        );
        executed.result
    }

    /// What `run`, which hydrates a field, spends in engine keys and heap blocks.
    fn spent(&self, run: impl FnOnce()) -> Work {
        let hydrated = storage::testkit::HYDRATIONS.with(std::cell::Cell::get);
        let before = self.store.work();
        let (usage, ()) = HEAP.measure(run);
        assert!(
            storage::testkit::HYDRATIONS.with(std::cell::Cell::get) > hydrated,
            "the edit hydrated its field"
        );
        Work::new()
            .with("keys", self.store.work() - before)
            .with("blocks", usage.blocks)
    }

    /// What the first edit of row `n0`'s text `t0` spends: a letter at its start.
    fn first_text_edit(&self) -> Work {
        self.spent(|| {
            let operation =
                support::splice(&self.store, &FieldAt::new("notes", "n0", "t0"), 0, 0, "x");
            self.commit("n0", "t0", operation, &CommitOptions::default());
        })
    }

    /// What the first edit of row `n0`'s document spends: one key assigned.
    fn first_doc_edit(&self) -> Work {
        self.spent(|| {
            self.author(
                &json!([{"type": "mapAssign", "slot": 0, "target": {"type": "root"},
                         "key": "edited", "value": {"type": "string", "value": "yes"}}]),
                &json!({"type": "null"}),
            );
        })
    }
}

pub(super) fn slot(slot: usize, output: &str) -> Value {
    json!({"type": "slot", "slot": slot, "output": output})
}

/// A text of `groups` appended words, each its own group.
pub(super) fn words(fixture: &Fixture, row: &str, field: &str, groups: usize) {
    for at in 0..groups {
        fixture.commit(
            row,
            field,
            support::insert_text("end", &format!(" w{at}")),
            &CommitOptions::default(),
        );
    }
}

/// Hydrating a field costs its own groups, whatever the row's other collaborative fields hold:
/// the first edit after a reopen is linear in the field's groups and flat in the fields beside it.
#[test]
fn a_reopened_text_hydrates_its_own_groups_beside_its_rows_other_fields_as_it_scales() {
    let scaling = Scaling::new(&[
        Dimension::linear("groups", 8, 24),
        Dimension::constant("fields", 2, 4),
    ])
    .slack("keys", 64)
    .slack("blocks", 512);
    Hegel::new(|tc: TestCase| {
        scaling.check(&tc, &mut |shape| {
            let fields = shape.count("fields");
            let fixture = Fixture::new(fields, 1);
            for field in 0..fields {
                words(&fixture, "n0", &format!("t{field}"), shape.count("groups"));
            }
            fixture.reopen().first_text_edit()
        });
    })
    .settings(support::settings(4))
    .run();
}

/// Hydrating a text costs its own groups however many writes wait to be pushed: the first edit
/// after a reopen stays flat in the outbox of other rows' writes.
#[test]
fn a_reopened_text_hydrates_beside_any_outbox_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("outbox", 4, 12)])
        .slack("keys", 64)
        .slack("blocks", 512);
    Hegel::new(|tc: TestCase| {
        let groups = tc.draw(gs::integers::<usize>().min_value(1).max_value(16));
        scaling.check(&tc, &mut |shape| {
            let outbox = shape.count("outbox");
            let fixture = Fixture::new(1, outbox + 1);
            words(&fixture, "n0", "t0", groups);
            for row in 1..=outbox {
                fixture.commit(
                    &format!("n{row}"),
                    "t0",
                    support::insert_text("end", "queued"),
                    &terminal_options(
                        MutationCall {
                            args: storage::json::parse("{}").unwrap(),
                            mutation_id: format!("queued-{row}"),
                            name: "notes:edit".to_owned(),
                        },
                        "null",
                        false,
                        Some((
                            format!(r#"{{"mutationId":"queued-{row}","commitSeq":0,"merge":[]}}"#),
                            1,
                        )),
                    ),
                );
            }
            fixture.reopen().first_text_edit()
        });
    })
    .settings(support::settings(4))
    .run();
}

/// Hydrating a text costs its marks linearly: each mark is a group the history replays.
#[test]
fn a_reopened_text_hydrates_linearly_in_its_marks_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::linear("marks", 4, 12)])
        .slack("keys", 64)
        .slack("blocks", 512);
    Hegel::new(|tc: TestCase| {
        let span = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        scaling.check(&tc, &mut |shape| {
            let fixture = Fixture::new(1, 1);
            fixture.commit(
                "n0",
                "t0",
                support::insert_text("start", &"m".repeat(400)),
                &CommitOptions::default(),
            );
            let at = FieldAt::new("notes", "n0", "t0");
            for mark in 0..shape.count("marks") {
                let from = (mark * 7) % (400 - span);
                let first = locate(&fixture.store, &at, from);
                let operation = MergeOperation::Plan {
                    plan: storage::testkit::plan(&json!({"commands": [{
                        "type": "textMarkAssign", "slot": 0, "target": {"type": "root"},
                        "scalars": [{"ref": {"type": "externalScalar", "selector": first}, "count": span}],
                        "key": if mark % 2 == 0 { "bold" } else { "italic" },
                        "value": {"type": "boolean", "value": true},
                        "affinity": {"start": "fixed", "end": "fixed"},
                    }], "result": {"type": "null"}})
                    .to_string()).expect("plan"),
                    group: None,
                };
                fixture.commit("n0", "t0", operation, &CommitOptions::default());
            }
            fixture.reopen().first_text_edit()
        });
    })
    .settings(support::settings(4))
    .run();
}

/// The selector of the scalar at `index` in text `at`.
pub(super) fn locate(store: &EmbeddedStore, at: &FieldAt<'_>, index: usize) -> Value {
    let read = store
        .merge()
        .materialized()
        .read(
            at,
            storage::testkit::read_request(
                &json!({
                    "address": {"kind": "text", "ref": null},
                    "method": "locate",
                    "args": {"index": index.to_string()},
                })
                .to_string(),
            )
            .expect("a locate request"),
        )
        .expect("locate");
    let scalar: Value = serde_json::from_str(&storage::testkit::read_json(&read)).expect("json");
    json!({"operationId": scalar["id"]["operationId"], "scalarOffset": scalar["id"]["scalarOffset"]})
}

/// A document holding a `kind` (`sequence` or `tree`) of `size` items, inserted 250 a group.
pub(super) fn container(fixture: &Fixture, kind: &str, size: usize) {
    let token = fixture.author(
        &json!([
            {"type": "containerCreate", "slot": 0, "kind": kind},
            {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "items",
             "value": {"type": "container", "kind": kind, "ref": slot(0, "container")}},
        ]),
        &slot(0, "container"),
    );
    let target = json!({"type": "external", "token": token});
    let insert = if kind == "tree" {
        "treeInsert"
    } else {
        "sequenceInsert"
    };
    for from in (0..size).step_by(250) {
        let commands: Vec<Value> = (from..size.min(from + 250))
            .map(|at| {
                json!({"type": insert, "slot": at - from, "target": target,
                       "anchor": {"type": "end"},
                       "value": {"type": "string", "value": format!("i{at}")}})
            })
            .collect();
        fixture.author(&Value::Array(commands), &json!({"type": "null"}));
    }
}

/// Hydrating a document costs the list and tree it holds linearly, never their square.
#[test]
fn a_reopened_document_hydrates_linearly_in_its_lists_and_trees_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::linear("items", 250, 750)])
        .slack("keys", 64)
        .slack("blocks", 2_048);
    Hegel::new(|tc: TestCase| {
        let kind = ["sequence", "tree"][tc.draw(gs::integers::<usize>().max_value(1))];
        scaling.check(&tc, &mut |shape: &Shape| {
            let fixture = Fixture::new(1, 1);
            container(&fixture, kind, shape.count("items"));
            fixture.reopen().first_doc_edit()
        });
    })
    .settings(support::settings(4))
    .run();
}

pub(super) const HOSTED_ROW: &str = "j575pnjjhzf95ze91djp5v26b188xreb";
pub(super) const LINEAGE: [u8; 32] = [0x1c; 32];

/// The local id a pull gives the hosted row, as the store derives it.
pub(super) fn pulled_id() -> String {
    use sha2::Digest as _;
    let mut hash = sha2::Sha256::new();
    hash.update(b"embedded:projection-local-id");
    hash.update([0]);
    hash.update(b"notes");
    hash.update([0]);
    hash.update(HOSTED_ROW.as_bytes());
    format!("notes|{}", merge::bytes::hex(&hash.finalize()[..16]))
}

/// The effects of `groups` appended words, each group authored by the next of `writers` actors.
pub(super) fn written(writers: usize, groups: usize) -> Vec<storage::RemoteMergeEffect> {
    use sha2::Digest as _;
    let mut engine = merge::Engine::new(merge::protocol::ContainerKind::Text).scoped(LINEAGE);
    let mut counters = vec![0_u64; writers];
    let mut last = None;
    (0..groups)
        .map(|at| {
            let writer = at % writers;
            let actor = [u8::try_from(writer + 1).expect("writer"); 16];
            let word = format!(" w{at}");
            let frame = merge::encode_group(
                &merge::GroupHeader {
                    lineage: LINEAGE,
                    actor,
                    counter: counters[writer],
                    context_root: engine.context_root(),
                    witness: engine.context_witness(&actor),
                },
                &[merge::AuthoredOperation::TextInsert {
                    container: None,
                    after: last,
                    text: word.clone(),
                }],
            )
            .expect("frame");
            counters[writer] += 1;
            let group = merge::decode_group(&frame).expect("group");
            engine.deliver(&group);
            let mut scalar = [0; 28];
            scalar[..24].copy_from_slice(&frame[4..28]);
            scalar[26..].copy_from_slice(
                &u16::try_from(word.chars().count() - 1)
                    .expect("an offset")
                    .to_be_bytes(),
            );
            last = Some(scalar);
            let hash = merge::bytes::hex(&sha2::Sha256::digest(&frame));
            storage::RemoteMergeEffect {
                learned: None,
                effect_id: format!("pulled:{hash}"),
                cursor: format!("0:{at:08}"),
                payload: frame,
                hash,
            }
        })
        .collect()
}

pub(super) fn pulled(effects: Vec<storage::RemoteMergeEffect>) -> storage::RemotePageWrite {
    storage::RemotePageWrite {
        subscription: "notes:pulled".into(),
        members: vec![storage::RemoteMember {
            table: "notes".into(),
            server_document_id: HOSTED_ROW.into(),
        }],
        projections: vec![storage::AuthoritativeRow {
            table: "notes".into(),
            local_document_id: None,
            server_document_id: HOSTED_ROW.into(),
            plain_hash: "plain".into(),
            projection_hash: "projection".into(),
            current_root_id: None,
            current_node_id: None,
            row: Some(
                storage::json::parse(&format!(
                    r#"{{"_id":"{HOSTED_ROW}","_creationTime":1,"t0":"","doc":{{}}}}"#
                ))
                .unwrap(),
            ),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![storage::RemoteMergeChange {
            table: "notes".into(),
            document_id: HOSTED_ROW.into(),
            field: "t0".into(),
            kind: MergeFieldKind::Text,
            lineage: LINEAGE,
            checkpoint: None,
            effects,
            accepted_cursor: None,
            lazy: false,
        }],
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// Hydrating a pulled text costs its groups, however many actors wrote them: the first read that
/// needs the field after a reopen stays flat in its writers.
#[test]
fn a_reopened_text_hydrates_flat_in_its_writers_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("writers", 2, 4)])
        .slack("keys", 64)
        .slack("blocks", 512);
    Hegel::new(|tc: TestCase| {
        let groups = tc.draw(gs::integers::<usize>().min_value(40).max_value(80));
        scaling.check(&tc, &mut |shape| {
            let fixture = Fixture::new(1, 0);
            fixture
                .store
                .remote()
                .page()
                .write(pulled(written(shape.count("writers"), groups)))
                .expect("pull");
            let fixture = fixture.reopen();
            let row = pulled_id();
            let at = FieldAt::new("notes", &row, "t0");
            fixture.spent(|| {
                locate(&fixture.store, &at, groups);
            })
        });
    })
    .settings(support::settings(4))
    .run();
}

/// Law: a keystroke digests the group it authors once, and a field the store hydrates again after
/// a reopen digests nothing it held: its checkpoint and effects were checked when it first held
/// them. Counted over drawn histories, so the first edit after the reopen spends the one digest of
/// its own group whatever the field holds.
#[test]
fn a_keystroke_digests_its_group_once_and_a_hydration_none() {
    let digests = || storage::testkit::PAYLOAD_DIGESTS.with(std::cell::Cell::get);
    Hegel::new(|tc: TestCase| {
        let groups = tc.draw(gs::integers::<usize>().min_value(1).max_value(40));
        let fixture = Fixture::new(1, 1);
        words(&fixture, "n0", "t0", groups);
        let before = digests();
        words(&fixture, "n0", "t0", 1);
        assert_eq!(digests() - before, 1, "a keystroke's digests");
        let fixture = fixture.reopen();
        let before = digests();
        fixture.first_text_edit();
        assert_eq!(digests() - before, 1, "a hydrating keystroke's digests");
    })
    .settings(support::settings(6))
    .run();
}
