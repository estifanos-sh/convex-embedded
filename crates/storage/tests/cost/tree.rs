//! Every tree read the device store answers costs what it returns (AGENTS.md, "Read cost laws"):
//! a tree of 1x and 10x nodes at its top, beside a drawn parent holding 1x and 10x children, read
//! right after a one-node edit elsewhere in the tree. A node, a page of the top from a drawn
//! position, and a page of the parent's children allocate the same blocks within a logarithmic
//! factor at ten times the nodes.

use hegel::{generators as gs, Hegel, TestCase};
use serde_json::{json, Value};
use storage::{
    EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeAuthorPlan, MergeFieldAuthorRequest,
    MergeFieldDef, MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation,
    MutationCall, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};

use crate::support::terminal_options;
use crate::HEAP;

const AT: FieldAt<'static> = FieldAt::new("outlines", "outline-1", "body");
const BATCH: usize = 250;

fn store(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(name)
            .to_str()
            .expect("temporary path is UTF-8"),
        "",
        "",
    )
    .expect("open");
    store
        .setup(&StoreSchema {
            hash: "9".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "outlines".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    paged: false,
                    member: None,
                }],
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup");
    store
        .id()
        .write(&IdMapping {
            table: "outlines".to_owned(),
            local_id: "outline-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-outline-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("row mapping");
    store
}

fn author(store: &EmbeddedStore, commands: &Value, result: &Value, mutation: &str) -> Value {
    let executed = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "outlines".to_owned(),
                row_id: "outline-1".to_owned(),
                field: "body".to_owned(),
                kind: MergeFieldKind::Doc,
            },
            MergeAuthorPlan::from_json(
                &json!({ "commands": commands, "result": result }).to_string(),
            )
            .expect("plan"),
        )
        .expect("author");
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "outlines".to_owned(),
                        document_id: "outline-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: executed.update,
                    },
                }],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: "{}".to_owned(),
                    mutation_id: mutation.to_owned(),
                    name: "outlines:apply".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit");
    executed.result
}

fn slot(slot: usize, output: &str) -> Value {
    json!({"type": "slot", "slot": slot, "output": output})
}

/// A doc whose `tree` holds `size` nodes at its top, the `parent`th of which holds `size` / 10
/// children of its own: the tree's token, the parent's, and the `node`th top node's.
struct Outline {
    store: EmbeddedStore,
    tree: Value,
    parent: Value,
    node: Value,
    edits: usize,
}

impl Outline {
    fn new(name: &str, size: usize, parent: usize, node: usize) -> Self {
        let store = store(name);
        let tree = author(
            &store,
            &json!([
                {"type": "containerCreate", "slot": 0, "kind": "tree"},
                {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "tree",
                 "value": {"type": "container", "kind": "tree", "ref": slot(0, "container")}},
            ]),
            &slot(0, "container"),
            "create",
        );
        let target = json!({"type": "external", "token": tree});
        let mut tokens = (Value::Null, Value::Null);
        let mut written = 0;
        while written < size {
            let batch = (size - written).min(BATCH);
            let commands = (0..batch)
                .map(|at| {
                    json!({"type": "treeInsert", "slot": at, "target": target,
                           "anchor": {"type": "end"},
                           "value": {"type": "string", "value": format!("n{}", written + at)}})
                })
                .collect::<Vec<_>>();
            let named = |index: usize| {
                if (written..written + batch).contains(&index) {
                    slot(index - written, "node")
                } else {
                    json!({"type": "null"})
                }
            };
            let result = author(
                &store,
                &Value::Array(commands),
                &json!({"type": "array", "items": [named(parent), named(node)]}),
                &format!("fill{written}"),
            );
            if !result[0].is_null() {
                tokens.0 = result[0].clone();
            }
            if !result[1].is_null() {
                tokens.1 = result[1].clone();
            }
            written += batch;
        }
        let under = json!({"type": "external", "token": tokens.0});
        let children = size / 10;
        let mut written = 0;
        while written < children {
            let batch = (children - written).min(BATCH);
            let commands = (0..batch)
                .map(|at| {
                    json!({"type": "treeInsert", "slot": at, "target": target, "parent": under,
                           "anchor": {"type": "end"},
                           "value": {"type": "string", "value": format!("c{}", written + at)}})
                })
                .collect::<Vec<_>>();
            author(
                &store,
                &Value::Array(commands),
                &json!({"type": "null"}),
                &format!("children{written}"),
            );
            written += batch;
        }
        Self {
            store,
            tree,
            parent: tokens.0,
            node: tokens.1,
            edits: 0,
        }
    }

    fn read(&self, method: &str, args: &Value) -> Value {
        let result = self
            .store
            .merge()
            .materialized()
            .read(
                &AT,
                MergeMaterializedReadRequest::from_json(
                    &json!({
                        "address": {"kind": "tree", "ref": {"id": self.tree, "kind": "tree"}},
                        "method": method,
                        "args": args,
                    })
                    .to_string(),
                )
                .expect("request"),
            )
            .expect("read");
        serde_json::from_str(&result.into_json()).expect("json")
    }

    /// One node inserted at the tree's start, so no read is answered from before it.
    fn edit(&mut self) {
        self.edits += 1;
        author(
            &self.store,
            &json!([{"type": "treeInsert", "slot": 0,
                     "target": {"type": "external", "token": self.tree},
                     "anchor": {"type": "start"},
                     "value": {"type": "string", "value": format!("edit{}", self.edits)}}]),
            &json!({"type": "null"}),
            &format!("edit{}", self.edits),
        );
    }

    /// Each read by name with the blocks it allocated, each right after its own edit.
    fn reads(&mut self, index: usize) -> Vec<(&'static str, u64)> {
        let page = json!({"numItems": 16, "cursor": null});
        let mut costs = Vec::new();
        self.edit();
        let (usage, got) = HEAP.measure(|| self.read("get", &json!({"id": self.node})));
        assert!(got.is_object(), "the drawn node is read");
        costs.push(("get", usage.blocks));
        self.edit();
        let (usage, position) = HEAP.measure(|| {
            self.read(
                "position.capture",
                &json!({"index": index.to_string(), "affinity": "right", "parentNodeId": null}),
            )
        });
        costs.push(("capture", usage.blocks));
        self.edit();
        let (usage, top) = HEAP.measure(|| {
            self.read(
                "list",
                &json!({"position": position, "paginationOpts": page}),
            )
        });
        assert_eq!(top["page"].as_array().map(Vec::len), Some(16));
        costs.push(("top", usage.blocks));
        self.edit();
        let (usage, children) = HEAP.measure(|| {
            self.read(
                "list",
                &json!({"parentNodeId": self.parent, "paginationOpts": page}),
            )
        });
        assert_eq!(children["page"].as_array().map(Vec::len), Some(16));
        costs.push(("children", usage.blocks));
        costs
    }
}

#[test]
fn every_store_tree_read_costs_its_output_not_ten_times_the_nodes() {
    Hegel::new(|tc: TestCase| {
        let parent = tc.draw(gs::integers::<usize>().min_value(0).max_value(199));
        let node = tc.draw(gs::integers::<usize>().min_value(0).max_value(199));
        let index = tc.draw(gs::integers::<usize>().min_value(0).max_value(180));
        let mut small = Outline::new("tree-1.db", 200, parent, node);
        let mut large = Outline::new("tree-10.db", 2_000, parent * 10, node * 10);
        let one = small.reads(index);
        let ten = large.reads(index * 10);
        for ((name, blocks), (_, grown)) in one.iter().zip(&ten) {
            eprintln!("STORE_TREE_READ {name} x1={blocks} x10={grown}");
            assert!(
                *grown <= blocks + blocks / 4 + 64,
                "a tree {name} grew with the nodes: {blocks} blocks at 1x, {grown} at 10x"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(2)
            .derandomize(true)
            .database(None),
    )
    .run();
}
