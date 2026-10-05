//! The store's field receivers cost what they read: a map's get, list page, conflict listing,
//! activity and inert page, a set's has, get and list page, and a count's get, each dispatched
//! through the store on a warm field, spend the same however many entries the field holds, and so
//! does each authoring verb a mutation commits on those roots.

use ::testkit::{Dimension, Scaling, Shape, Work};
use hegel::{generators as gs, Hegel, TestCase};
use serde_json::{json, Value};
use storage::{
    CommitOptions, EmbeddedStore, IdMapping, IdMappingContent, MergeAuthorPlan, MergeFieldDef,
    MergeFieldKind, MergeMaterializedReadRequest, MergeOp, MergeOperation, RowKey, StoreSchema,
    TableDef, TablePlacement, WriteBatch,
};

use crate::HEAP;

/// Commands one plan carries, under the group's bound.
const BATCH: usize = 200;

fn field(name: &str, kind: MergeFieldKind, member: Option<Value>) -> MergeFieldDef {
    MergeFieldDef {
        field: name.to_owned(),
        kind,
        optional: false,
        projection: None,
        member: member.map(|member| serde_json::from_value(member).expect("member validator")),
        shape: None,
    }
}

fn store(name: &str) -> EmbeddedStore {
    let path = storage::testkit::Scratch::path(name);
    let store = EmbeddedStore::open(path.to_str().expect("utf-8 path"), "", "").expect("open");
    store
        .setup(&StoreSchema {
            hash: "7".repeat(64),
            tables: vec![TableDef {
                search_indexes: Vec::new(),
                name: "notes".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![
                    field("outline", MergeFieldKind::Doc, None),
                    field("votes", MergeFieldKind::Count, None),
                    field("tags", MergeFieldKind::Set, Some(json!({"type": "string"}))),
                ],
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
    store
}

fn edit(store: &EmbeddedStore, name: &str, commands: &[Value]) {
    let plan = json!({"commands": commands, "result": {"type": "null"}}).to_string();
    MergeAuthorPlan::from_json(&plan).expect("plan");
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "notes".to_owned(),
                        document_id: "n1".to_owned(),
                    },
                    field: name.to_owned(),
                    seed: None,
                    operation: MergeOperation::Plan { plan, group: None },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("commit");
}

fn string(value: &str) -> Value {
    json!({"type": "string", "value": value})
}

/// A row whose outline holds `entries` keys, each assigned once and a drawn share twice, whose
/// tags hold `entries` members, and whose votes took `entries` drawn adds.
fn filled(entries: usize, values: &[String], again: u8) -> EmbeddedStore {
    let store = store("receivers.db");
    let value = |index: usize| values[index % values.len()].clone();
    for start in (0..entries).step_by(BATCH) {
        let items = start..(start + BATCH).min(entries);
        edit(
            &store,
            "outline",
            &items
                .clone()
                .enumerate()
                .map(|(slot, index)| {
                    json!({"type": "mapAssign", "slot": slot, "target": {"type": "root"},
                        "key": format!("k{index:08}"), "value": string(&value(index))})
                })
                .collect::<Vec<_>>(),
        );
        edit(
            &store,
            "tags",
            &items
                .clone()
                .enumerate()
                .map(|(slot, index)| {
                    json!({"type": "setAdd", "slot": slot, "target": {"type": "root"},
                        "value": string(&format!("m{index:08}"))})
                })
                .collect::<Vec<_>>(),
        );
        edit(
            &store,
            "votes",
            &items
                .clone()
                .enumerate()
                .map(|(slot, index)| {
                    json!({"type": "countAdd", "slot": slot, "target": {"type": "root"},
                        "delta": (index % 7 + 1).to_string()})
                })
                .collect::<Vec<_>>(),
        );
        let reassigned: Vec<Value> = items
            .filter(|index| index % 256 < usize::from(again))
            .enumerate()
            .map(|(slot, index)| {
                json!({"type": "mapAssign", "slot": slot, "target": {"type": "root"},
                    "key": format!("k{index:08}"), "value": string(&format!("again{index}"))})
            })
            .collect();
        if !reassigned.is_empty() {
            edit(&store, "outline", &reassigned);
        }
    }
    store
}

/// Every receiver read, by name, as the request a binding hands the store.
fn reads(entries: usize, page: usize) -> Vec<(&'static str, &'static str, Value)> {
    let key = format!("k{:08}", entries / 2);
    let member = string(&format!("m{:08}", entries / 2));
    let pagination = json!({"numItems": page, "cursor": null});
    vec![
        (
            "map get",
            "outline",
            json!({"address": {"kind": "map", "ref": null}, "method": "get", "args": {"key": key}}),
        ),
        (
            "map list",
            "outline",
            json!({"address": {"kind": "map", "ref": null}, "method": "list", "args": {"paginationOpts": pagination}}),
        ),
        (
            "set has",
            "tags",
            json!({"address": {"kind": "set", "ref": null}, "method": "has", "args": {"value": member}}),
        ),
        (
            "set get",
            "tags",
            json!({"address": {"kind": "set", "ref": null}, "method": "get", "args": {"value": member}}),
        ),
        (
            "set list",
            "tags",
            json!({"address": {"kind": "set", "ref": null}, "method": "list", "args": {"paginationOpts": pagination}}),
        ),
        (
            "count get",
            "votes",
            json!({"address": {"kind": "count", "ref": null}, "method": "get", "args": {}}),
        ),
    ]
}

/// What each read spends once the field is warm.
fn spent(store: &EmbeddedStore, entries: usize, page: usize) -> Work {
    reads(entries, page)
        .into_iter()
        .fold(Work::new(), |work, (name, field, request)| {
            let at = storage::FieldAt::new("notes", "n1", field);
            let read = || {
                store
                    .merge()
                    .materialized()
                    .read(
                        &at,
                        MergeMaterializedReadRequest::from_json(&request.to_string())
                            .expect("request"),
                    )
                    .expect(name)
            };
            read();
            let before = store.work();
            let (usage, _) = HEAP.measure(read);
            work.with(format!("{name} work"), store.work() - before)
                .with(format!("{name} bytes"), usage.allocated)
                .with(format!("{name} blocks"), usage.blocks)
        })
}

fn scaling(dimensions: &[Dimension]) -> Scaling {
    Scaling::new(dimensions)
        .slack("work", 8)
        .slack("bytes", 4_096)
        .slack("blocks", 16)
}

#[test]
fn every_field_receiver_costs_its_answer_as_it_scales() {
    let scaling = scaling(&[
        Dimension::flat("entries", 500, 1_000),
        // A page holds at most 64 items.
        Dimension::linear("page", 1, 6),
    ]);
    Hegel::new(|tc: TestCase| {
        let values = tc.draw(gs::vecs(gs::text().max_size(24)).min_size(1).max_size(8));
        let again = tc.draw(gs::integers::<u8>());
        scaling.check(&tc, &mut |shape: &Shape| {
            let entries = shape.count("entries");
            spent(
                &filled(entries, &values, again),
                entries,
                shape.count("page"),
            )
        });
    })
    .settings(crate::support::settings(4))
    .run();
}

/// Every authoring verb on a root a warm field holds, by name, as the plan a mutation commits.
fn edits(entries: usize) -> Vec<(&'static str, &'static str, Value)> {
    let key = format!("k{:08}", entries / 2);
    let member = string(&format!("m{:08}", entries / 2));
    vec![
        (
            "map assign",
            "outline",
            json!({"type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": key,
                "value": string("edited")}),
        ),
        (
            "map assign new",
            "outline",
            json!({"type": "mapAssign", "slot": 0, "target": {"type": "root"}, "key": "fresh",
                "value": string("edited")}),
        ),
        (
            "map retract",
            "outline",
            json!({"type": "mapRetract", "slot": 0, "target": {"type": "root"}, "key": key}),
        ),
        (
            "set add",
            "tags",
            json!({"type": "setAdd", "slot": 0, "target": {"type": "root"},
                "value": string("fresh")}),
        ),
        (
            "set retract",
            "tags",
            json!({"type": "setRetract", "slot": 0, "target": {"type": "root"}, "value": member}),
        ),
        (
            "count add",
            "votes",
            json!({"type": "countAdd", "slot": 0, "target": {"type": "root"}, "delta": "3"}),
        ),
    ]
}

/// What each authored edit spends, committed on a warm field one after another.
fn authored(store: &EmbeddedStore, entries: usize) -> Work {
    for (_, field, request) in reads(entries, 1).into_iter().take(1) {
        let at = storage::FieldAt::new("notes", "n1", field);
        store
            .merge()
            .materialized()
            .read(
                &at,
                MergeMaterializedReadRequest::from_json(&request.to_string()).expect("request"),
            )
            .expect("warm");
    }
    edits(entries)
        .into_iter()
        .fold(Work::new(), |work, (name, field, command)| {
            let before = store.work();
            let (usage, ()) = HEAP.measure(|| edit(store, field, &[command]));
            work.with(format!("{name} work"), store.work() - before)
                .with(format!("{name} bytes"), usage.allocated)
                .with(format!("{name} blocks"), usage.blocks)
        })
}

#[test]
fn every_authoring_verb_costs_its_edit_as_it_scales() {
    let scaling = scaling(&[Dimension::flat("entries", 500, 1_000)]);
    let mut case = 0;
    Hegel::new(|tc: TestCase| {
        let values = tc.draw(gs::vecs(gs::text().max_size(24)).min_size(1).max_size(8));
        let again = tc.draw(gs::integers::<u8>());
        case += 1;
        // Each store draws its actors from one seed and hashes under the fixed key, so the shape
        // its maps take, and the allocations counted here, are the same on every run but for one
        // allocation of about 700 bytes that can land in either of two adjacent edits.
        merge::hash::fix(true);
        scaling.check(&tc, &mut |shape: &Shape| {
            let entries = shape.count("entries");
            storage::testkit::actors(Some(u64::try_from(case).expect("case")));
            authored(&filled(entries, &values, again), entries)
        });
        storage::testkit::actors(None);
        merge::hash::fix(false);
    })
    .settings(crate::support::settings(3))
    .run();
}

/// An inert listing kept between reads is renewed by the groups that arrive after it: an edit
/// whose map a concurrent retraction retires is listed `targetNotLive` once that retraction lands,
/// whichever drawn keys the two touch.
#[test]
fn an_inert_listing_is_renewed_by_the_group_that_makes_an_edit_inert() {
    use merge::protocol::{CanonicalValue, Container, ContainerKind};
    use merge::{decode_group, encode_group, AuthoredOperation, Engine, GroupHeader};

    let author = |engine: &Engine, actor: u8, operations: &[AuthoredOperation]| {
        encode_group(
            &GroupHeader {
                lineage: [0; 32],
                actor: [actor; 16],
                counter: 0,
                context_root: engine.context_root().expect("root"),
                witness: engine.context_witness(&[actor; 16]).expect("leaves"),
            },
            operations,
        )
        .expect("encodes")
    };
    Hegel::new(|tc: TestCase| {
        let published = tc.draw(gs::text().min_size(1).max_size(8));
        let edited = tc.draw(gs::text().max_size(8));
        let mut create = [0xaa; 26];
        create[16..24].copy_from_slice(&0u64.to_be_bytes());
        create[24..].copy_from_slice(&0_u16.to_be_bytes());
        let mut seen = Engine::new(&[Container {
            id: String::new(),
            kind: ContainerKind::Map,
        }])
        .expect("engine");
        let first = author(
            &seen,
            0xaa,
            &[
                AuthoredOperation::ContainerCreate { kind: 3 },
                AuthoredOperation::MapAssign {
                    container: None,
                    key: published.clone(),
                    value: CanonicalValue::Container {
                        container_id: format!("{}:0:0", merge::bytes::hex(&[0xaa; 16])),
                        kind: ContainerKind::Map,
                    },
                },
            ],
        );
        seen.deliver(&decode_group(&first).expect("decodes"))
            .expect("delivers");
        let edit = author(
            &seen,
            0xbb,
            &[AuthoredOperation::MapAssign {
                container: Some(create),
                key: edited,
                value: CanonicalValue::Null,
            }],
        );
        let retract = author(
            &seen,
            0xcc,
            &[AuthoredOperation::MapRetract {
                container: None,
                key: published,
            }],
        );
        let (before, after) =
            storage::testkit::inert_reasons(MergeFieldKind::Doc, &[first, edit], &[retract])
                .expect("admits");
        assert_eq!(before, Vec::<String>::new());
        assert_eq!(after, vec!["targetNotLive".to_owned()]);
    })
    .settings(
        hegel::Settings::new()
            .test_cases(20)
            .derandomize(true)
            .database(None),
    )
    .run();
}
