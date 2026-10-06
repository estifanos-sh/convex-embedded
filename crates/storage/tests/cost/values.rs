//! A document's plain value is bounded by the row it lives in (a Convex document's 1 MiB, the
//! `fits` law), never by a read's page: the device store reads a value past a page's bytes whole,
//! in work linear in the value.

use merge::protocol::{CanonicalValue, Container, ContainerKind};
use merge::{encode_group, AuthoredOperation, Engine, GroupHeader};
use serde_json::{json, Value};
use storage::{
    ColValue, DocWrite, EmbeddedStore, FieldAt, IdMapping, IdMappingContent, MergeFieldDef,
    MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation, MutationCall, RowKey,
    StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use testkit::{Dimension, Scaling, Shape, Work};

use crate::support::terminal_options;
use crate::HEAP;

const ACTOR: [u8; 16] = [0x55; 16];

fn call(mutation_id: &str) -> MutationCall {
    MutationCall {
        args: "{}".to_owned(),
        mutation_id: mutation_id.to_owned(),
        name: "notes:apply".to_owned(),
    }
}

/// A store holding one row whose document field maps `large` to a string of `bytes` bytes.
fn holding(bytes: usize) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path("rs_cost_values.db");
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "d".repeat(64),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: "body".to_owned(),
                    kind: MergeFieldKind::Doc,
                    optional: false,
                    projection: None,
                    member: None,
                    shape: None,
                }],
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup");
    store
        .id()
        .write(&IdMapping {
            table: "notes".to_owned(),
            local_id: "n1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-n1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("row mapping");
    let lineage = storage::testkit::final_lineage("notes", "hosted-n1", "body");
    let field = Engine::new(&[Container {
        id: String::new(),
        kind: ContainerKind::Map,
    }])
    .expect("an empty field")
    .scoped(lineage);
    let frame = encode_group(
        &GroupHeader {
            lineage,
            actor: ACTOR,
            counter: 0,
            context_root: field.context_root().expect("root"),
            witness: field.context_witness(&ACTOR).expect("witness"),
        },
        &[AuthoredOperation::MapAssign {
            container: None,
            key: "large".to_owned(),
            value: CanonicalValue::String {
                value: "v".repeat(bytes),
            },
        }],
    )
    .expect("encodes");
    store
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "notes".to_owned(),
                    id: "n1".to_owned(),
                    data: storage::testkit::data(r#"{"body":{}}"#),
                    cols: Vec::<(String, ColValue)>::new(),
                    creation_time: 1.0,
                }],
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "n1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::FieldMerge { update: frame },
                }],
                ..WriteBatch::default()
            },
            &terminal_options(call("seed"), "null", true, None),
        )
        .expect("the value commits");
    store
}

fn listed(shape: &Shape) -> Work {
    let bytes = shape.count("kib") * 1_024;
    let store = holding(bytes);
    let request = MergeMaterializedReadRequest::from_json(
        &json!({
            "address": {"kind": "map", "ref": null},
            "method": "list",
            "args": {"paginationOpts": {"numItems": 64, "cursor": null}},
        })
        .to_string(),
    )
    .expect("request");
    let (spent, answer) = HEAP.measure(|| {
        store
            .merge()
            .materialized()
            .read(&FieldAt::new("notes", "n1", "body"), request)
            .expect("a value past a page reads whole")
    });
    let page: Value = serde_json::from_str(&answer.into_json()).expect("json");
    assert_eq!(page["isDone"], json!(true));
    assert_eq!(
        page["page"][0]["value"]["value"].as_str().map(str::len),
        Some(bytes)
    );
    Work::new()
        .with("bytes", spent.allocated)
        .with("blocks", spent.blocks)
}

/// A value of 20 to 40 KiB and ten times that, past the 192 KiB a value read once held and the
/// 256 KiB a page did, reads whole in allocations linear in it.
#[test]
fn a_value_past_a_page_reads_whole_and_linearly_as_it_scales() {
    Scaling::new(&[Dimension::linear("kib", 20, 40)])
        .slack("bytes", 65_536)
        .slack("blocks", 256)
        .run(testkit::settings(3), listed);
}
