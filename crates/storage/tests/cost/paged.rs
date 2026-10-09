//! A paged text field grown in large groups, authored and committed the way the browser worker
//! does it. Each group's transient peak and retained growth are allocation-counted on this
//! thread, so the gate fails when a group's cost scales with the history before it.

use crate::support;
use testkit::{Dimension, Scaling, Shape, Work};

use serde_json::{json, Value};
use storage::{
    EmbeddedStore, IdMapping, IdMappingContent, MergeFieldDef, MergeFieldKind, MergeOp,
    MergeOperation, MutationCall, RowKey, StoreSchema, TableDef, TablePlacement, WriteBatch,
};
use support::{plan, request, terminal_options};

use crate::HEAP;

const CHUNK: usize = 16 * 1024;
const GROUPS: usize = 64;

/// Bytes live after `f`, and its peak, both above the live bytes before it.
fn measure<R>(f: impl FnOnce() -> R) -> (isize, usize, R) {
    let (usage, result) = HEAP.measure(f);
    (
        isize::try_from(usage.live).expect("net bytes"),
        usize::try_from(usage.peak).expect("peak bytes"),
        result,
    )
}

fn store() -> EmbeddedStore {
    let path = storage::testkit::Scratch::path("paged-field-cost");
    let store =
        EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "7".repeat(64),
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
            local_id: "note-1".to_owned(),
            mapping: IdMappingContent::Mapped {
                convex_id: "hosted-note-1".to_owned(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .expect("row mapping");
    store
}

/// Commits `plan` into the field as the browser worker does: one mutation authoring one group.
fn commit(store: &EmbeddedStore, plan: &Value, mutation_id: &str) {
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "note-1".to_owned(),
                    },
                    field: "body".to_owned(),
                    seed: None,
                    operation: MergeOperation::Plan {
                        plan: storage::testkit::plan(&plan.to_string()).expect("plan"),
                        group: None,
                    },
                }],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: storage::json::parse("{}").unwrap(),
                    mutation_id: mutation_id.to_owned(),
                    name: "notes:bodyApply".to_owned(),
                },
                "null",
                true,
                None,
            ),
        )
        .expect("commit");
}

/// Creates the field's text and answers its container token: the plan is authored once for the
/// token it names, and committed under the same writer, so the commit names the same container.
fn created(store: &EmbeddedStore) -> Value {
    let create = json!({"commands": [
        {"type": "containerCreate", "slot": 0, "kind": "text"},
        {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "body",
         "value": {"type": "container", "kind": "text", "ref": {"type": "slot", "slot": 0, "output": "container"}}},
    ], "result": {"type": "slot", "slot": 0, "output": "container"}});
    let text = store
        .merge()
        .author()
        .execute(request(), plan(create.clone()))
        .expect("create text")
        .result;
    commit(store, &create, "create");
    text
}

/// One group appending `text` to the field's text container.
fn append(container: &Value, text: &str) -> Value {
    json!({"commands": [{
        "type": "textInsert",
        "slot": 0,
        "target": {"type": "external", "token": container},
        "anchor": {"type": "end"},
        "text": text,
    }], "result": {"type": "null"}})
}

/// The worst peak and retained growth of the last groups' commits, after `groups` groups of
/// `chunk` KiB each.
fn grown(shape: &Shape) -> Work {
    let (groups, chunk) = (shape.count("groups"), shape.count("chunk") * 1024);
    let store = store();
    let text = created(&store);
    let chunk = "x".repeat(chunk);
    let mut worst = [0usize; 2];
    for group in 0..groups {
        let group_plan = append(&text, &chunk);
        let (net, peak, ()) = measure(|| commit(&store, &group_plan, &format!("group-{group}")));
        if group + 4 >= groups {
            for (most, value) in worst.iter_mut().zip([peak, net.max(0).cast_unsigned()]) {
                *most = (*most).max(value);
            }
        }
    }
    let [peak, retained] = worst.map(|bytes| u64::try_from(bytes).expect("bytes"));
    Work::new()
        .with("commit peak", peak)
        .with("commit retained", retained)
}

#[test]
fn a_paged_group_costs_its_own_size_not_the_history_before_it_as_it_scales() {
    Scaling::new(&[
        Dimension::flat("groups", 4, 16),
        Dimension::linear("chunk", 1, 16),
    ])
    .slack("commit peak", 64 * 1024)
    .slack("commit retained", 64 * 1024)
    .run(support::settings(3), grown);
}

/// What a paged field keeps per character once its groups are committed: the field's history,
/// its engine, and the order an author reads. Measured on the committing thread across 1 MiB of
/// 16 KiB groups. The author order held one 27-byte identity per character, in chunks that kept
/// their splice slack, which came to about 72 bytes; it now holds one stretch per insert. The
/// engine held every inserted character decoded as a 4-byte `char`; an ASCII insertion now reads
/// them from the operation it keeps. What is left is the text itself, once in the field's groups,
/// once in the engine's, and once in the frames.
#[test]
fn a_paged_field_retains_its_text_not_a_copy_per_character() {
    const RETAINED_TENTHS_PER_CHARACTER: usize = 40;
    let store = store();
    let text = created(&store);
    let group_plan = append(&text, &"x".repeat(CHUNK));
    let (retained, _, ()) = measure(|| {
        for group in 0..GROUPS {
            commit(&store, &group_plan, &format!("group-{group}"));
        }
    });
    let tenths = retained.max(0).cast_unsigned() * 10 / (GROUPS * CHUNK);
    let per_character = format!("{}.{}", tenths / 10, tenths % 10);
    eprintln!(
        "PAGED retained {} KiB, {per_character} bytes per character",
        retained / 1024
    );
    assert!(
        tenths <= RETAINED_TENTHS_PER_CHARACTER,
        "a paged field retains {per_character} bytes per character"
    );
}

/// Allocations one keystroke's commit makes, after `groups` single-character groups.
fn keystroke_allocations(shape: &Shape) -> Work {
    let groups = shape.count("groups");
    let store = store();
    let text = created(&store);
    let keystroke = append(&text, "y");
    for group in 0..groups {
        commit(&store, &keystroke, &format!("fill-{group}"));
    }
    let mut committed = Vec::new();
    for step in 0..8 {
        let (committing, ()) = HEAP.measure(|| commit(&store, &keystroke, &format!("key-{step}")));
        committed.push(committing.blocks);
    }
    // The least of eight: a commit that lands on the WAL's periodic checkpoint allocates for it,
    // and that is the log's cadence, not the field's history.
    Work::new().with("commit", committed.into_iter().min().unwrap_or(0))
}

/// A keystroke is a run of one scalar. Its commit allocates for the keystroke, not for the
/// single-scalar runs before it: it writes one path through the persistent trees and b-trees it
/// touches, whose depth is all that may grow.
#[test]
fn a_keystroke_allocates_the_same_whatever_the_groups_before_it_as_it_scales() {
    Scaling::new(&[Dimension::flat("groups", 50, 320)])
        .run(support::settings(3), keystroke_allocations);
}
