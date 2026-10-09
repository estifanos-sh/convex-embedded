//! A pull imports a page's groups at the cost of what they change, flat in everything beside
//! them: the row's other collaborative fields, the marks the field holds, the lists and trees a
//! document holds, and the writes the store has not yet folded. Counted in engine keys and heap
//! blocks of the one page that carries the new group.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use hegel::{generators as gs, Hegel, TestCase};
use serde_json::{json, Value};
use storage::{
    AuthoritativeRow, CommitOptions, DocWrite, EmbeddedStore, FieldAt, MergeAuthorPlan,
    MergeFieldAuthorRequest, MergeFieldDef, MergeFieldKind, MergeOp, MergeOperation, RemoteMember,
    RemoteMergeChange, RemoteMergeEffect, RemotePageWrite, RowKey, StoreSchema, TableDef,
    TablePlacement, WriteBatch,
};
use testkit::{Dimension, Scaling, Work};

use crate::support;
use crate::HEAP;

static CASE: AtomicUsize = AtomicUsize::new(0);
const HOSTED_ROW: &str = "j575pnjjhzf95ze91djp5v26b188xreb";
const LINEAGE: [u8; 32] = [0x1c; 32];

/// A table `notes` whose rows hold `texts` collaborative texts, `t0` onward, and a document `doc`.
fn schema(texts: usize) -> StoreSchema {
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

fn opened(texts: usize) -> EmbeddedStore {
    let case = CASE.fetch_add(1, Ordering::Relaxed);
    let path = storage::testkit::Scratch::path(&format!("import_{case}.db"));
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store.setup(&schema(texts)).expect("setup");
    store
}

/// A source store authoring row `n0`, and a target store pulling what it authors.
struct Exchange {
    texts: usize,
    source: EmbeddedStore,
    target: EmbeddedStore,
    sent: BTreeSet<String>,
}

impl Exchange {
    /// A fresh exchange whose actors are drawn from one seed and whose maps hash under the fixed
    /// key, so every shape lays its identities and maps out alike and the blocks counted are the
    /// same on every run.
    fn new(texts: usize) -> Self {
        merge::hash::fix(true);
        storage::testkit::actors(Some(1));
        let source = opened(texts);
        source
            .doc()
            .commit(
                WriteBatch {
                    doc_writes: vec![DocWrite {
                        table: "notes".to_owned(),
                        id: "n0".to_owned(),
                        data: storage::testkit::data("{}"),
                        cols: Vec::new(),
                        creation_time: 1.0,
                    }],
                    fresh_ids: vec![RowKey {
                        table: "notes".to_owned(),
                        document_id: "n0".to_owned(),
                    }],
                    ..WriteBatch::default()
                },
                &support::inserting("insert-n0"),
            )
            .expect("row");
        Self {
            texts,
            source,
            target: opened(texts),
            sent: BTreeSet::new(),
        }
    }

    fn commit(&self, field: &str, operation: MergeOperation) {
        self.source
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![MergeOp {
                        row: RowKey {
                            table: "notes".to_owned(),
                            document_id: "n0".to_owned(),
                        },
                        field: field.to_owned(),
                        seed: None,
                        operation,
                    }],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .expect("commit");
    }

    /// Authors `commands` into the source's document; the plan's `result`.
    fn author(&self, commands: &Value, result: &Value) -> Value {
        let plan = json!({ "commands": commands, "result": result }).to_string();
        let executed = self
            .source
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
            "doc",
            MergeOperation::Plan {
                plan: storage::testkit::plan(&plan).expect("plan"),
                group: None,
            },
        );
        executed.result
    }

    /// The page carrying every group the source holds that the target has not been sent.
    fn page(&mut self) -> RemotePageWrite {
        let exported = storage::testkit::export(&self.source, "notes", "n0", &[]).expect("export");
        let merge = exported
            .into_iter()
            .map(|value| {
                let effects: Vec<RemoteMergeEffect> = support::logged(&value.bytes, LINEAGE)
                    .into_iter()
                    .filter(|effect| self.sent.insert(effect.effect_id.clone()))
                    .collect();
                RemoteMergeChange {
                    table: "notes".into(),
                    document_id: HOSTED_ROW.into(),
                    field: value.field,
                    kind: value.kind,
                    lineage: LINEAGE,
                    checkpoint: None,
                    effects,
                    accepted_cursor: None,
                    lazy: false,
                }
            })
            .filter(|change| !change.effects.is_empty())
            .collect();
        let fields = (0..self.texts)
            .map(|at| format!(r#","t{at}":"""#))
            .collect::<Vec<_>>()
            .concat();
        RemotePageWrite {
            subscription: "notes:pulled".into(),
            members: vec![RemoteMember {
                table: "notes".into(),
                server_document_id: HOSTED_ROW.into(),
            }],
            projections: vec![AuthoritativeRow {
                table: "notes".into(),
                local_document_id: None,
                server_document_id: HOSTED_ROW.into(),
                plain_hash: "plain".into(),
                projection_hash: "projection".into(),
                current_root_id: None,
                current_node_id: None,
                row: Some(
                    storage::json::parse(&format!(
                        r#"{{"_id":"{HOSTED_ROW}","_creationTime":1{fields},"doc":{{}}}}"#
                    ))
                    .unwrap(),
                ),
                logical_clock: Some(1.0),
                received_time: 10,
            }],
            merge,
            blobs: Vec::new(),
            received_time: 10,
            result: None,
        }
    }

    /// Pulls what the source holds that the target lacks.
    fn pull(&mut self) {
        let page = self.page();
        self.target.remote().page().write(page).expect("pull");
    }

    /// What pulling the source's newest groups spends on the target.
    fn pulled(&mut self) -> Work {
        let page = self.page();
        assert!(!page.merge.is_empty(), "a group to pull");
        let before = self.target.work();
        let (usage, written) = HEAP.measure(|| self.target.remote().page().write(page));
        written.expect("pull");
        Work::new()
            .with("keys", self.target.work() - before)
            .with("blocks", usage.blocks)
    }
}

fn slot(slot: usize, output: &str) -> Value {
    json!({"type": "slot", "slot": slot, "output": output})
}

/// The selector of the scalar at `index` in text `field` of the source.
fn locate(store: &EmbeddedStore, field: &str, index: usize) -> Value {
    let read = store
        .merge()
        .materialized()
        .read(
            &FieldAt::new("notes", "n0", field),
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

/// A pulled group costs its own field, whatever the row's other collaborative fields hold, and
/// the row its page lands, which is linear in the row's width as a Convex row write is.
#[test]
fn a_pulled_group_costs_its_field_and_its_row_beside_the_rows_other_fields_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::linear("fields", 2, 4)])
        .slack("keys", 64)
        .slack("blocks", 512);
    Hegel::new(|tc: TestCase| {
        let words = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        scaling.check(&tc, &mut |shape| {
            let fields = shape.count("fields");
            let mut exchange = Exchange::new(fields);
            for field in 0..fields {
                for word in 0..words {
                    exchange.commit(
                        &format!("t{field}"),
                        support::insert_text("end", &format!(" w{word}")),
                    );
                }
            }
            exchange.pull();
            exchange.commit("t0", support::insert_text("end", " new"));
            exchange.pulled()
        });
    })
    .settings(support::settings(4))
    .run();
}

/// A pulled group of a marked text costs the chunk it lands in, however many marks the text holds
/// in chunks elsewhere.
#[test]
fn a_pulled_group_costs_its_place_beside_any_marks_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("marks", 4, 12)])
        .slack("keys", 64)
        .slack("blocks", 512);
    Hegel::new(|tc: TestCase| {
        let span = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        scaling.check(&tc, &mut |shape| {
            let mut exchange = Exchange::new(1);
            // Three insertions as long as a chunk weighs: the marks sit in the first, the pulled
            // group lands after the last.
            for _ in 0..3 {
                exchange.commit("t0", support::insert_text("end", &"m".repeat(4_096)));
            }
            for mark in 0..shape.count("marks") {
                let first = locate(&exchange.source, "t0", (mark * 13) % (4_096 - span));
                exchange.commit(
                    "t0",
                    MergeOperation::Plan {
                        plan: storage::testkit::plan(&json!({"commands": [{
                            "type": "textMarkAssign", "slot": 0, "target": {"type": "root"},
                            "scalars": [{"ref": {"type": "externalScalar", "selector": first}, "count": span}],
                            "key": if mark % 2 == 0 { "bold" } else { "italic" },
                            "value": {"type": "boolean", "value": true},
                            "affinity": {"start": "fixed", "end": "fixed"},
                        }], "result": {"type": "null"}})
                        .to_string()).expect("plan"),
                        group: None,
                    },
                );
            }
            exchange.pull();
            exchange.commit("t0", support::insert_text("end", " new"));
            exchange.pulled()
        });
    })
    .settings(support::settings(4))
    .run();
}

/// A pulled item lands in a document's list or tree at the cost of its place, within a log
/// factor of the items the container already holds.
#[test]
fn a_pulled_item_costs_its_place_in_a_list_or_tree_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::flat("items", 250, 750)])
        .slack("keys", 64)
        .slack("blocks", 1_024);
    Hegel::new(|tc: TestCase| {
        let kind = ["sequence", "tree"][tc.draw(gs::integers::<usize>().max_value(1))];
        let insert = if kind == "tree" {
            "treeInsert"
        } else {
            "sequenceInsert"
        };
        scaling.check(&tc, &mut |shape| {
            let mut exchange = Exchange::new(1);
            let token = exchange.author(
                &json!([
                    {"type": "containerCreate", "slot": 0, "kind": kind},
                    {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "items",
                     "value": {"type": "container", "kind": kind, "ref": slot(0, "container")}},
                ]),
                &slot(0, "container"),
            );
            let target = json!({"type": "external", "token": token});
            let size = shape.count("items");
            for from in (0..size).step_by(250) {
                let commands: Vec<Value> = (from..size.min(from + 250))
                    .map(|at| {
                        json!({"type": insert, "slot": at - from, "target": target,
                               "anchor": {"type": "end"},
                               "value": {"type": "string", "value": format!("i{at}")}})
                    })
                    .collect();
                exchange.author(&Value::Array(commands), &json!({"type": "null"}));
            }
            exchange.pull();
            exchange.author(
                &json!([{"type": insert, "slot": 0, "target": target, "anchor": {"type": "end"},
                         "value": {"type": "string", "value": "new"}}]),
                &json!({"type": "null"}),
            );
            exchange.pulled()
        });
    })
    .settings(support::settings(4))
    .run();
}

/// A pulled group costs its field however many writes the target holds unfolded in its log.
#[test]
fn a_pulled_group_costs_its_field_beside_an_unfolded_log_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::constant("backlog", 20, 60)])
        .slack("keys", 64)
        .slack("blocks", 512);
    Hegel::new(|tc: TestCase| {
        let words = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        scaling.check(&tc, &mut |shape| {
            let mut exchange = Exchange::new(1);
            for word in 0..words {
                exchange.commit("t0", support::insert_text("end", &format!(" w{word}")));
            }
            exchange.pull();
            for row in 0..shape.count("backlog") {
                exchange
                    .target
                    .doc()
                    .commit(
                        WriteBatch {
                            doc_writes: vec![DocWrite {
                                table: "notes".to_owned(),
                                id: format!("local{row}"),
                                data: storage::testkit::data(r#"{"title":"local"}"#),
                                cols: Vec::new(),
                                creation_time: 2.0,
                            }],
                            fresh_ids: vec![RowKey {
                                table: "notes".to_owned(),
                                document_id: format!("local{row}"),
                            }],
                            ..WriteBatch::default()
                        },
                        &support::inserting(format!("local{row}")),
                    )
                    .expect("local write");
            }
            exchange.commit("t0", support::insert_text("end", " new"));
            exchange.pulled()
        });
    })
    .settings(support::settings(4))
    .run();
}

/// A pulled group renders anew the chunk it lands in, marks and all: linear in the marks over that
/// chunk, never more.
#[test]
fn a_pulled_group_costs_the_marks_over_its_chunk_linearly_as_it_scales() {
    let scaling = Scaling::new(&[Dimension::linear("marks", 4, 12)])
        .slack("keys", 64)
        .slack("blocks", 512);
    Hegel::new(|tc: TestCase| {
        let span = tc.draw(gs::integers::<usize>().min_value(1).max_value(8));
        scaling.check(&tc, &mut |shape| {
            let mut exchange = Exchange::new(1);
            exchange.commit("t0", support::insert_text("start", &"m".repeat(2_000)));
            for mark in 0..shape.count("marks") {
                let first = locate(&exchange.source, "t0", (mark * 13) % (2_000 - span));
                exchange.commit(
                    "t0",
                    MergeOperation::Plan {
                        plan: storage::testkit::plan(&json!({"commands": [{
                            "type": "textMarkAssign", "slot": 0, "target": {"type": "root"},
                            "scalars": [{"ref": {"type": "externalScalar", "selector": first}, "count": span}],
                            "key": if mark % 2 == 0 { "bold" } else { "italic" },
                            "value": {"type": "boolean", "value": true},
                            "affinity": {"start": "fixed", "end": "fixed"},
                        }], "result": {"type": "null"}})
                        .to_string()).expect("plan"),
                        group: None,
                    },
                );
            }
            exchange.pull();
            exchange.commit("t0", support::insert_text("end", " new"));
            exchange.pulled()
        });
    })
    .settings(support::settings(4))
    .run();
}
