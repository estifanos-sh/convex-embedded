//! Long-offline divergence: devices that share pulled fields go offline, each authors a long
//! divergent history, and then all reconnect through one deployment order.
//!
//! The workload is seeded, so a run replays exactly. Over a text field and a document field
//! holding a map and a sequence, it certifies that
//! - every device holding the same history holds byte-identical canonical groups of each field and
//!   renders the same value from them;
//! - every group the deployment acknowledged is applied on every device;
//! - a group the deployment rejects mid-branch takes its descendants with it, and they stay on
//!   their author as rejected groups, never replayed;
//! - a device that restores a field offline moves it to a new epoch, and its later groups stand on
//!   that epoch, which the deployment's order never carries.
//!
//! Its cost is reported as counted work: groups, bytes held and exchanged, and allocations.

use crate::support;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use storage::*;
use support::*;

use crate::HEAP;

const SERVER: &str = "server";

fn schema() -> StoreSchema {
    let field = |field: &str, kind| MergeFieldDef {
        field: field.into(),
        kind,
        optional: false,
        projection: None,
        paged: false,
        member: None,
    };
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![],
            merge_fields: vec![
                field("body", MergeFieldKind::Text),
                field("doc", MergeFieldKind::Doc),
            ],
            document: None,
            indexes: vec![],
        }],
    }
}

fn store(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(
        storage::testkit::Scratch::path(name).to_str().unwrap(),
        "",
        "",
    )
    .unwrap();
    store.setup(&schema()).unwrap();
    store
}

fn splice(store: &EmbeddedStore, row: &str, index: i64, delete: i64, insert: &str) -> MergeOp {
    MergeOp {
        row: RowKey {
            table: "issues".into(),
            document_id: row.into(),
        },
        field: "body".into(),
        seed: None,
        operation: support::splice(
            store,
            &FieldAt::new("issues", row, "body"),
            index,
            delete,
            insert,
        ),
    }
}

/// Authors one plan into `row`'s document and commits it.
fn author(store: &EmbeddedStore, row: &str, commands: &Value) -> Vec<MergeWireOp> {
    let executed = store
        .merge()
        .author()
        .execute(
            MergeFieldAuthorRequest {
                table: "issues".into(),
                row_id: row.into(),
                field: "doc".into(),
                kind: MergeFieldKind::Doc,
            },
            MergeAuthorPlan::from_json(
                &json!({"commands": commands, "result": {"type": "null"}}).to_string(),
            )
            .unwrap(),
        )
        .unwrap();
    store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: row.into(),
                    },
                    field: "doc".into(),
                    seed: None,
                    operation: MergeOperation::FieldMerge {
                        update: executed.update,
                    },
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap()
        .merge_ops
}

fn carried(bytes: &[u8]) -> RemoteMergeCheckpoint {
    let bytes = storage::testkit::relineage(
        &merge::checkpoint::Checkpoint::decode(bytes)
            .unwrap()
            .rekey(1)
            .unwrap(),
        [0x1c; 32],
    );
    RemoteMergeCheckpoint {
        hash: merge::bytes::hex(&Sha256::digest(&bytes)),
        bytes,
        through_cursor: None,
    }
}

/// The shared starting point, a deployment's fold at epoch 1: a body of "base", and a document
/// whose `list` is an empty sequence.
fn base() -> (RemoteMergeCheckpoint, RemoteMergeCheckpoint) {
    let origin = store("divergence_origin.db");
    origin
        .id()
        .write(&IdMapping {
            table: "issues".into(),
            local_id: "o".into(),
            mapping: IdMappingContent::Mapped {
                convex_id: "origin".into(),
            },
            created_time: 1,
            updated_time: 1,
        })
        .unwrap();
    origin
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".into(),
                    id: "o".into(),
                    data: storage::testkit::data("{}"),
                    cols: vec![],
                    creation_time: origin.clock().read().unwrap(),
                }],
                merge_ops: vec![splice(&origin, "o", 0, 0, "base")],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    author(
        &origin,
        "o",
        &json!([
            {"type": "containerCreate", "slot": 0, "kind": "sequence"},
            {"type": "mapAssign", "slot": 1, "target": {"type": "root"}, "key": "list",
             "value": {"type": "container", "kind": "sequence",
                       "ref": {"type": "slot", "slot": 0, "output": "container"}}},
        ]),
    );
    let fields = origin
        .merge()
        .materialization()
        .read("issues", "o", &[])
        .unwrap();
    let bytes = |name: &str| {
        fields
            .iter()
            .find(|field| field.field == name)
            .unwrap()
            .bytes
            .clone()
    };
    (carried(&bytes("body")), carried(&bytes("doc")))
}

struct Order {
    body: Vec<RemoteMergeEffect>,
    doc: Vec<RemoteMergeEffect>,
}

fn change(
    field: &str,
    checkpoint: &RemoteMergeCheckpoint,
    kind: MergeFieldKind,
    effects: &[RemoteMergeEffect],
) -> RemoteMergeChange {
    RemoteMergeChange {
        table: "issues".into(),
        document_id: SERVER.into(),
        field: field.into(),
        kind,
        epoch: 1,
        lineage: [0x1c; 32],
        checkpoint: Some(checkpoint.clone()),
        effects: effects.to_vec(),
        accepted_cursor: effects.last().map(|effect| effect.cursor.clone()),
        lazy: false,
    }
}

fn page(base: &(RemoteMergeCheckpoint, RemoteMergeCheckpoint), order: &Order) -> RemotePageWrite {
    RemotePageWrite {
        subscription: "issues:merge:{}".into(),
        members: vec![RemoteMember {
            table: "issues".into(),
            server_document_id: SERVER.into(),
        }],
        projections: vec![AuthoritativeRow {
            table: "issues".into(),
            local_document_id: None,
            server_document_id: SERVER.into(),
            plain_hash: "plain".into(),
            projection_hash: "projection".into(),
            current_root_id: None,
            current_node_id: None,
            row: Some(format!(
                r#"{{"_id":"{SERVER}","_creationTime":1,"body":"","doc":null}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![
            change("body", &base.0, MergeFieldKind::Text, &order.body),
            change("doc", &base.1, MergeFieldKind::Doc, &order.doc),
        ],
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// A small deterministic generator, so the workload replays exactly.
struct Seed(u64);

impl Seed {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound.max(1)
    }
}

fn row_of(store: &EmbeddedStore) -> Value {
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    parse_docs(&page).remove(0)
}

/// The document's `list` container, as this device's own token for it.
fn list(store: &EmbeddedStore, row: &str) -> Value {
    let result = store
        .merge()
        .materialized()
        .read(
            &FieldAt::new("issues", row, "doc"),
            MergeMaterializedReadRequest::from_json(
                &json!({"address": {"kind": "map"}, "method": "get", "args": {"key": "list"}})
                    .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
    let entry: Value = serde_json::from_str(&result.into_json()).unwrap();
    entry["value"]["id"].clone()
}

fn effects(ops: &[&MergeWireOp]) -> Vec<RemoteMergeEffect> {
    ops.iter()
        .enumerate()
        .map(|(position, op)| RemoteMergeEffect {
            effect_id: op.effect_id.clone(),
            cursor: format!("cursor:{position:08}"),
            payload: op.payload.clone(),
            hash: op.hash.clone(),
        })
        .collect()
}

/// One field as a device holds it: its epoch, the value it renders, the checkpoint bytes its
/// current state folds to, and every group it holds at that epoch.
struct Held {
    epoch: i64,
    value: String,
    state: Vec<u8>,
    groups: Vec<MergeEffectRecord>,
}

impl Held {
    fn read(store: &EmbeddedStore, row: &str, field: &str) -> Self {
        let at = FieldAt::new("issues", row, field);
        let epoch = store.merge().manifest().read(&at).unwrap().unwrap().epoch;
        let value = store
            .merge()
            .value()
            .read(&at, &[])
            .unwrap()
            .unwrap()
            .into_json();
        let state = store
            .merge()
            .materialization()
            .read("issues", row, &[])
            .unwrap()
            .into_iter()
            .find(|materialized| materialized.field == field)
            .unwrap()
            .bytes;
        let mut groups = Vec::new();
        let mut after = None;
        loop {
            let page = store
                .merge()
                .effect()
                .list_after(&at, epoch, after.as_ref(), 256)
                .unwrap();
            groups.extend(page.entries);
            if page.is_done {
                break;
            }
            after = page.cursor;
        }
        Self {
            epoch,
            value,
            state,
            groups,
        }
    }

    fn count(&self, status: MergeEffectStatus) -> usize {
        self.groups
            .iter()
            .filter(|group| group.status == status)
            .count()
    }

    /// The canonical history's bytes in one order every replica agrees on.
    fn history(&self) -> Vec<&[u8]> {
        let mut history: Vec<&[u8]> = self
            .canonical()
            .map(|group| group.payload.as_slice())
            .collect();
        history.sort_unstable();
        history
    }

    fn canonical(&self) -> impl Iterator<Item = &MergeEffectRecord> {
        self.groups.iter().filter(|group| {
            matches!(
                group.status,
                MergeEffectStatus::Applied | MergeEffectStatus::Accepted
            )
        })
    }
}

struct Report {
    groups: usize,
    exchanged: usize,
    held: usize,
    allocations_per_group: u64,
}

fn refusing() -> CommitOptions {
    terminal_options(
        MutationCall {
            args: "{}".into(),
            mutation_id: "refused".into(),
            name: "issues:edit".into(),
        },
        "null",
        false,
        Some((
            r#"{"mutationId":"refused","commitSeq":0,"merge":[]}"#.into(),
            1,
        )),
    )
}

#[expect(clippy::too_many_lines, reason = "one workload, read top to bottom")]
fn diverge(devices: usize, commits: usize) -> Report {
    let base = base();
    let stores: Vec<EmbeddedStore> = (0..devices)
        .map(|device| store(&format!("divergence_{devices}_{commits}_{device}.db")))
        .collect();
    let empty = Order {
        body: Vec::new(),
        doc: Vec::new(),
    };
    for store in &stores {
        store.remote().page().write(&page(&base, &empty)).unwrap();
    }
    let row = row_of(&stores[0])["_id"].as_str().unwrap().to_owned();
    let middle = commits / 2;

    // Offline. Device 0's branch is refused at its middle; device 1 restores its body there.
    let mut seed = Seed(0x5eed);
    let mut body: Vec<Vec<MergeWireOp>> = vec![Vec::new(); devices];
    let mut doc: Vec<Vec<MergeWireOp>> = vec![Vec::new(); devices];
    let mut refused_seq = 0;
    for (device, store) in stores.iter().enumerate() {
        let list = list(store, &row);
        let mut length: i64 = 4;
        for commit in 0..commits {
            let index = i64::try_from(seed.next(u64::try_from(length).unwrap() + 1)).unwrap();
            let delete = if commit % 5 == 4 {
                (length - index).min(2)
            } else {
                0
            };
            let refused = device == 0 && commit == middle;
            let committed = store
                .doc()
                .commit(
                    WriteBatch {
                        merge_ops: vec![splice(
                            store,
                            &row,
                            index,
                            delete,
                            &format!("{device}{}", commit % 10),
                        )],
                        ..WriteBatch::default()
                    },
                    &if refused {
                        refusing()
                    } else {
                        CommitOptions::default()
                    },
                )
                .unwrap();
            if refused {
                refused_seq = committed.commit_seq;
            }
            length += 2 - delete;
            body[device].extend(committed.merge_ops);
            if device == 1 && commit == middle {
                let at = FieldAt::new("issues", &row, "body");
                let base = store.merge().checkpoint().read(&at, 1).unwrap().unwrap();
                store
                    .doc()
                    .commit(
                        WriteBatch {
                            merge_restores: vec![MergeRestore {
                                row: RowKey {
                                    table: "issues".into(),
                                    document_id: row.clone(),
                                },
                                field: "body".into(),
                                kind: MergeFieldKind::Text,
                                clear: false,
                                hash: Some(base.hash),
                                bytes: Some(base.bytes),
                            }],
                            ..WriteBatch::default()
                        },
                        &CommitOptions::default(),
                    )
                    .unwrap();
                // The restore reinstates the acknowledged history alone: the base.
                length = 4;
            }
            let command = if commit % 3 == 0 {
                json!({"type": "mapAssign", "slot": 0, "target": {"type": "root"},
                       "key": format!("k{}", commit % 7),
                       "value": {"type": "string", "value": format!("{device}:{commit}")}})
            } else {
                json!({"type": "sequenceInsert", "slot": 0,
                       "target": {"type": "external", "token": list},
                       "anchor": {"type": if commit % 2 == 0 { "start" } else { "end" }},
                       "value": {"type": "string", "value": format!("{device}:{commit}")}})
            };
            doc[device].extend(author(store, &row, &json!([command])));
        }
    }
    stores[0]
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: "refused".into(),
            expected_commit_seq: refused_seq,
            now_ms: 2,
            outcome: RemoteSettlementOutcome::Rejected {
                rejection: storage::Rejection::Rejected,
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
            },
        })
        .unwrap();

    // Reconnect: the deployment orders what it acknowledged. Device 0's refused group and every
    // group after it, and device 1's body, whose epoch is not the deployment's, never enter it.
    let acknowledged_body: Vec<&MergeWireOp> = body
        .iter()
        .enumerate()
        .flat_map(|(device, ops)| match device {
            0 => &ops[..middle],
            1 => &ops[..0],
            _ => &ops[..],
        })
        .collect();
    let acknowledged_doc: Vec<&MergeWireOp> = doc.iter().flatten().collect();
    let order = Order {
        body: effects(&acknowledged_body),
        doc: effects(&acknowledged_doc),
    };
    let exchanged: usize = order
        .body
        .iter()
        .chain(&order.doc)
        .map(|effect| effect.payload.len())
        .sum();
    let groups = order.body.len() + order.doc.len();
    let before = HEAP.process().blocks;
    for store in &stores {
        store.remote().page().write(&page(&base, &order)).unwrap();
    }
    let allocations = HEAP.process().blocks - before;

    let reference_doc = Held::read(&stores[devices - 1], &row, "doc");
    let reference_body = Held::read(&stores[devices - 1], &row, "body");
    let mut held = 0;
    for (device, store) in stores.iter().enumerate() {
        let doc = Held::read(store, &row, "doc");
        assert_eq!(
            doc.history(),
            reference_doc.history(),
            "device {device} doc history"
        );
        assert_eq!(doc.value, reference_doc.value, "device {device} doc value");
        assert_eq!(
            doc.canonical().count(),
            doc.groups.len(),
            "device {device} holds no doc group outside the acknowledged history"
        );
        let body = Held::read(store, &row, "body");
        match device {
            0 => {
                assert_eq!(
                    body.history(),
                    reference_body.history(),
                    "device 0 body history"
                );
                assert_eq!(body.value, reference_body.value, "device 0 body converges");
                assert_eq!(
                    body.count(MergeEffectStatus::Rejected),
                    commits - middle,
                    "the refused group and its descendants stay on their author"
                );
                assert_eq!(body.count(MergeEffectStatus::Pending), 0);
            }
            1 => {
                assert_eq!(body.epoch, 2, "device 1's restore moved its body on");
                assert_eq!(body.count(MergeEffectStatus::Pending), commits - middle - 1);
            }
            // A checkpoint holds frames in the order this replica admitted them, so replicas
            // agree on its groups and value, not its bytes.
            _ => {
                assert_eq!(
                    body.history(),
                    reference_body.history(),
                    "device {device} body history"
                );
                assert_eq!(
                    body.value, reference_body.value,
                    "device {device} body value"
                );
            }
        }
        let applied: std::collections::HashSet<&str> = doc
            .canonical()
            .chain(if device == 1 {
                None.into_iter().flatten()
            } else {
                Some(body.canonical()).into_iter().flatten()
            })
            .map(|group| group.effect_id.as_str())
            .collect();
        for op in acknowledged_doc.iter().chain(if device == 1 {
            &[][..]
        } else {
            &acknowledged_body[..]
        }) {
            assert!(
                applied.contains(op.effect_id.as_str()),
                "device {device} lost acknowledged group {}",
                op.effect_id
            );
        }
        held = held.max(doc.state.len() + body.state.len());
    }
    Report {
        groups,
        exchanged,
        held,
        allocations_per_group: allocations / u64::try_from(groups * devices).unwrap().max(1),
    }
}

#[test]
fn devices_offline_for_long_divergent_histories_converge_without_losing_an_acknowledged_group() {
    // Four devices, so two of them hold the whole acknowledged history and are compared.
    let report = diverge(4, 150);
    assert_eq!(report.groups, 150 / 2 + 2 * 150 + 4 * 150);
    println!(
        "divergence 4x150: {} groups, {} bytes exchanged, {} bytes held, {} allocations per \
         group per device",
        report.groups, report.exchanged, report.held, report.allocations_per_group
    );
}

/// The sweep the gate names: counted bytes and allocations per group as devices and offline
/// branches grow.
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only scale sweep")]
fn the_divergence_sweep_reports_counted_cost_per_group() {
    // `DIVERGENCE_SWEEP=3x1000,16x150,...` runs other points.
    let points = std::env::var("DIVERGENCE_SWEEP").map_or_else(
        // Two commits in three insert into the document's one list, so a point of more than
        // 12,288 commits in all holds a list past the 8,192 items a projection may, and its read is
        // `limitExceeded` by the bounds law.
        |_| vec![(3, 150), (8, 500), (16, 750)],
        |points| {
            points
                .split(',')
                .map(|point| {
                    let (devices, commits) = point.split_once('x').unwrap();
                    (devices.parse().unwrap(), commits.parse().unwrap())
                })
                .collect()
        },
    );
    for (devices, commits) in points {
        let report = diverge(devices, commits);
        println!(
            "divergence {devices}x{commits}: {} groups, {} bytes exchanged ({} per group), {} \
             bytes held, {} allocations per group per device",
            report.groups,
            report.exchanged,
            report.exchanged / report.groups,
            report.held,
            report.allocations_per_group
        );
    }
}

/// Allocations per group of pulling `size` groups of one device's history into a fresh device,
/// for the body and the document separately.
fn import_cost(size: usize) -> (u64, u64) {
    let base = base();
    let source = store(&format!("divergence_import_source_{size}.db"));
    let empty = Order {
        body: Vec::new(),
        doc: Vec::new(),
    };
    source.remote().page().write(&page(&base, &empty)).unwrap();
    let row = row_of(&source)["_id"].as_str().unwrap().to_owned();
    let list = list(&source, &row);
    let (mut body, mut doc) = (Vec::new(), Vec::new());
    for commit in 0..size {
        let committed = source
            .doc()
            .commit(
                WriteBatch {
                    merge_ops: vec![splice(&source, &row, 0, 0, "x")],
                    ..WriteBatch::default()
                },
                &CommitOptions::default(),
            )
            .unwrap();
        body.extend(committed.merge_ops);
        doc.extend(author(
            &source,
            &row,
            &json!([{"type": "sequenceInsert", "slot": 0,
                     "target": {"type": "external", "token": list},
                     "anchor": {"type": "end"},
                     "value": {"type": "string", "value": format!("{commit}")}}]),
        ));
    }
    let measure = |order: Order, name: &str| {
        let target = store(&format!("divergence_import_{name}_{size}.db"));
        target.remote().page().write(&page(&base, &empty)).unwrap();
        let before = HEAP.process().blocks;
        target.remote().page().write(&page(&base, &order)).unwrap();
        (HEAP.process().blocks - before) / u64::try_from(size).unwrap()
    };
    let body_cost = measure(
        Order {
            body: effects(&body.iter().collect::<Vec<_>>()),
            doc: Vec::new(),
        },
        "body",
    );
    let doc_cost = measure(
        Order {
            body: Vec::new(),
            doc: effects(&doc.iter().collect::<Vec<_>>()),
        },
        "doc",
    );
    (body_cost, doc_cost)
}

#[test]
fn a_pulled_tail_imports_at_a_flat_allocation_cost_per_group() {
    let small = import_cost(100);
    let large = import_cost(400);
    println!("import allocations per group: 100 -> {small:?}, 400 -> {large:?}");
    assert!(
        large.0 <= small.0 + small.0 / 4,
        "body: {small:?} -> {large:?}"
    );
    assert!(
        large.1 <= small.1 + small.1 / 4,
        "doc: {small:?} -> {large:?}"
    );
}
