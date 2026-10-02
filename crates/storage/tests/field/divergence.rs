//! Long-offline divergence: devices that share pulled fields go offline, each authors a long
//! divergent history, and then all reconnect through one deployment order.
//!
//! The workload is drawn by Hegel, or seeded for the scale sweep, so a run replays exactly. Over a
//! text field and a document field holding a map, a sequence and a tree, it certifies that
//! - every device holding the same history holds byte-identical canonical groups of each field and
//!   renders the same value from them;
//! - every group the deployment acknowledged is applied on every device;
//! - a group the deployment rejects mid-branch takes its descendants with it, and they stay on
//!   their author as rejected groups, never replayed;
//! - a device that restores a field offline moves it to a new epoch, and its later groups stand on
//!   that epoch, which the deployment's order never carries;
//! - offline tree branches converge: drawn inserts, moves and retractions, with every device
//!   moving a shared node under the next one's (a cycle no author can see) and all of them moving
//!   one shared node at once;
//! - a group requiring a shared node's placement, which a concurrent branch moves or retracts while
//!   its author is offline, is refused `requirementNotHeld` when the deployment orders it after
//!   that branch, and stays on its author as a rejected group, bytes and all, with its descendants.
//!
//! Its cost is reported as counted work: groups, bytes held and exchanged, and allocations.

use crate::support;

use hegel::{generators as gs, TestCase};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use storage::*;
use support::*;

use crate::HEAP;

const SERVER: &str = "server";

/// The tree nodes every device holds before it goes offline.
const SHARED: usize = 5;

/// Hegel cases of the 4x150 workload.
const CASES: u64 = 6;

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

/// Authors one plan into `row`'s document and commits it under `options`: the plan's result and
/// the commit, or the typed refusal authoring answered.
fn execute(
    store: &EmbeddedStore,
    row: &str,
    commands: &Value,
    result: &Value,
    options: &CommitOptions,
) -> Result<(Value, CommitResult), StorageError> {
    let executed = store.merge().author().execute(
        MergeFieldAuthorRequest {
            table: "issues".into(),
            row_id: row.into(),
            field: "doc".into(),
            kind: MergeFieldKind::Doc,
        },
        MergeAuthorPlan::from_json(&json!({"commands": commands, "result": result}).to_string())
            .unwrap(),
    )?;
    let committed = store.doc().commit(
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
        options,
    )?;
    Ok((executed.result, committed))
}

fn author(store: &EmbeddedStore, row: &str, commands: &Value) -> Vec<MergeWireOp> {
    execute(
        store,
        row,
        commands,
        &json!({"type": "null"}),
        &CommitOptions::default(),
    )
    .unwrap()
    .1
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
/// whose `list` is an empty sequence and whose `tree` holds `SHARED` nodes at its top.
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
            {"type": "containerCreate", "slot": 2, "kind": "tree"},
            {"type": "mapAssign", "slot": 3, "target": {"type": "root"}, "key": "tree",
             "value": {"type": "container", "kind": "tree",
                       "ref": {"type": "slot", "slot": 2, "output": "container"}}},
        ]),
    );
    let tree = container(&origin, "o", "tree");
    author(
        &origin,
        "o",
        &Value::Array(
            (0..SHARED)
                .map(|node| {
                    json!({"type": "treeInsert", "slot": node,
                           "target": {"type": "external", "token": tree},
                           "anchor": {"type": "end"},
                           "value": {"type": "string", "value": format!("n{node}")}})
                })
                .collect(),
        ),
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

/// Where the workload's choices come from: a Hegel test case, or the seeded generator the scale
/// sweep replays.
trait Draw {
    /// A choice in `0..bound`.
    fn below(&mut self, bound: u64) -> u64;

    fn index(&mut self, bound: usize) -> usize {
        usize::try_from(self.below(u64::try_from(bound).unwrap())).unwrap()
    }
}

struct Seed(u64);

impl Draw for Seed {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound.max(1)
    }
}

struct Drawn<'a>(&'a TestCase);

impl Draw for Drawn<'_> {
    fn below(&mut self, bound: u64) -> u64 {
        self.0
            .draw(gs::integers::<u64>().max_value(bound.max(1) - 1))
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

/// The document's container at `key`, as this device's own token for it.
fn container(store: &EmbeddedStore, row: &str, key: &str) -> Value {
    let result = store
        .merge()
        .materialized()
        .read(
            &FieldAt::new("issues", row, "doc"),
            MergeMaterializedReadRequest::from_json(
                &json!({"address": {"kind": "map"}, "method": "get", "args": {"key": key}})
                    .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
    let entry: Value = serde_json::from_str(&result.into_json()).unwrap();
    entry["value"]["id"].clone()
}

fn list(store: &EmbeddedStore, row: &str) -> Value {
    container(store, row, "list")
}

/// One read of the document's tree.
fn tree_read(store: &EmbeddedStore, row: &str, tree: &Value, method: &str, args: &Value) -> Value {
    let result = store
        .merge()
        .materialized()
        .read(
            &FieldAt::new("issues", row, "doc"),
            MergeMaterializedReadRequest::from_json(
                &json!({"address": {"kind": "tree", "ref": {"id": tree, "kind": "tree"}},
                        "method": method, "args": args})
                .to_string(),
            )
            .unwrap(),
        )
        .unwrap();
    serde_json::from_str(&result.into_json()).unwrap()
}

/// Every operation of the document that renders nothing, with why.
fn inert(store: &EmbeddedStore, row: &str) -> Vec<Value> {
    let mut entries = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let result = store
            .merge()
            .materialized()
            .read(
                &FieldAt::new("issues", row, "doc"),
                MergeMaterializedReadRequest::from_json(
                    &json!({"address": {"kind": "map"}, "method": "inert.list",
                            "args": {"paginationOpts": {"numItems": 64, "cursor": cursor}}})
                    .to_string(),
                )
                .unwrap(),
            )
            .unwrap();
        let page: Value = serde_json::from_str(&result.into_json()).unwrap();
        entries.extend(page["page"].as_array().unwrap().iter().cloned());
        if page["isDone"] == true {
            return entries;
        }
        cursor = page["continueCursor"].clone();
    }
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
    /// The requiring group and its descendants, which the deployment refused.
    rejected: usize,
    /// Tree placements the cycle law renders inert once every branch is joined.
    cycles: usize,
    /// Tree commands drawn offline, and those authoring declined because their author could see
    /// the cycle they would close or the retraction they would stand on.
    tree: usize,
    declined: usize,
}

fn refusing(mutation_id: &str) -> CommitOptions {
    terminal_options(
        MutationCall {
            args: "{}".into(),
            mutation_id: mutation_id.into(),
            name: "issues:edit".into(),
        },
        "null",
        false,
        Some((
            format!(r#"{{"mutationId":"{mutation_id}","commitSeq":0,"merge":[]}}"#),
            1,
        )),
    )
}

fn reject(store: &EmbeddedStore, mutation_id: &str, commit_seq: i64, rejection: Rejection) {
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: mutation_id.into(),
            expected_commit_seq: commit_seq,
            now_ms: 2,
            outcome: RemoteSettlementOutcome::Rejected {
                rejection,
                schedules: Vec::new(),
                targets: Vec::new(),
                projections: Vec::new(),
            },
        })
        .unwrap();
}

fn external(token: &Value) -> Value {
    json!({"type": "external", "token": token})
}

fn anchor(draw: &mut dyn Draw) -> Value {
    json!({"type": if draw.below(2) == 0 { "start" } else { "end" }})
}

/// One device's tree while it is offline: the nodes it may name, and those it inserted, which
/// alone its drawn commands retract.
struct Branch {
    tree: Value,
    list: Value,
    shared: Vec<Value>,
    nodes: Vec<Value>,
    own: Vec<Value>,
}

impl Branch {
    fn open(store: &EmbeddedStore, row: &str) -> Self {
        let tree = container(store, row, "tree");
        let top = tree_read(
            store,
            row,
            &tree,
            "list",
            &json!({"paginationOpts": {"numItems": SHARED, "cursor": null}}),
        );
        let shared: Vec<Value> = top["page"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| node["id"].clone())
            .collect();
        assert_eq!(shared.len(), SHARED);
        Self {
            list: list(store, row),
            nodes: shared.clone(),
            shared,
            own: Vec::new(),
            tree,
        }
    }

    fn placement(&self, node: &Value, parent: Option<&Value>, anchor: &Value) -> Value {
        json!([{"type": "treeMove", "slot": 0, "target": external(&self.tree),
                "node": external(node), "parent": parent.map(external), "anchor": anchor}])
    }

    /// A drawn command over the map, the list or the tree, and whether it edits the tree. No drawn
    /// command moves `spared`, the shared node the requirement stands on: only the workload's
    /// fixed commands move or retract it.
    fn command(
        &self,
        draw: &mut dyn Draw,
        label: &str,
        commit: usize,
        spared: &Value,
    ) -> (Value, bool) {
        let value = json!({"type": "string", "value": label});
        let movable: Vec<&Value> = self.nodes.iter().filter(|node| *node != spared).collect();
        match draw.below(6) {
            0 => (
                json!([{"type": "mapAssign", "slot": 0, "target": {"type": "root"},
                        "key": format!("k{}", commit % 7), "value": value}]),
                false,
            ),
            1 => (
                json!([{"type": "sequenceInsert", "slot": 0, "target": external(&self.list),
                        "anchor": anchor(draw), "value": value}]),
                false,
            ),
            2 => {
                let parent = self.nodes.get(draw.index(self.nodes.len() + 1));
                (
                    json!([{"type": "treeInsert", "slot": 0, "target": external(&self.tree),
                            "parent": parent.map(external), "anchor": anchor(draw),
                            "value": value}]),
                    true,
                )
            }
            3 | 4 => {
                let node = movable[draw.index(movable.len())];
                let parent = self.nodes.get(draw.index(self.nodes.len() + 1));
                (self.placement(node, parent, &anchor(draw)), true)
            }
            _ => match self.own.get(draw.index(self.own.len().max(1))) {
                Some(node) => (
                    json!([{"type": "treeRetract", "slot": 0, "target": external(&self.tree),
                            "node": external(node)}]),
                    true,
                ),
                None => (
                    json!([{"type": "mapAssign", "slot": 0, "target": {"type": "root"},
                            "key": "none", "value": value}]),
                    false,
                ),
            },
        }
    }

    /// Records what an authored tree command changed of the nodes this branch may name.
    fn note(&mut self, commands: &Value, result: &Value) {
        match commands[0]["type"].as_str() {
            Some("treeInsert") => {
                self.nodes.push(result.clone());
                self.own.push(result.clone());
            }
            Some("treeRetract") => {
                let node = &commands[0]["node"]["token"];
                self.nodes.retain(|held| held != node);
                self.own.retain(|held| held != node);
            }
            _ => {}
        }
    }
}

#[expect(clippy::too_many_lines, reason = "one workload, read top to bottom")]
fn diverge(draw: &mut dyn Draw, devices: usize, commits: usize) -> Report {
    assert!(
        devices >= 3 && commits >= 4,
        "the workload names three devices"
    );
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

    // Commit 0 moves shared node `d % cycle` under the next one on every device `d`, a cycle no
    // device can see; commit 1 moves the last shared node on every device at once. The last
    // device requires the placement of a shared node neither of its own moves touches, and an
    // earlier device moves or retracts that node at a drawn commit, so the deployment, which
    // orders device by device, judges the requirement stale.
    let cycle = devices.min(SHARED - 1);
    let requirer = devices - 1;
    let spared = (0..SHARED - 1)
        .filter(|node| *node != requirer % cycle)
        .collect::<Vec<_>>();
    let spared = spared[draw.index(spared.len())];
    let stale_at = 2 + draw.index(commits - 2);
    let invalidator = draw.index(requirer);
    let invalidate_at = 2 + draw.index(commits - 2);
    let retracts = draw.below(2) == 0;

    // Offline. Device 0's branch is refused at its middle; device 1 restores its body there.
    let mut body: Vec<Vec<MergeWireOp>> = vec![Vec::new(); devices];
    let mut doc: Vec<Vec<MergeWireOp>> = vec![Vec::new(); devices];
    let (mut refused_seq, mut stale_seq) = (0, 0);
    let (mut tree, mut declined) = (0, 0);
    for (device, store) in stores.iter().enumerate() {
        let mut branch = Branch::open(store, &row);
        let spared = branch.shared[spared].clone();
        let mut length: i64 = 4;
        for commit in 0..commits {
            let index = i64::try_from(draw.below(u64::try_from(length).unwrap() + 1)).unwrap();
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
                        refusing("refused")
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

            let label = format!("{device}:{commit}");
            let (commands, options) = if commit == 0 {
                let (node, parent) = (device % cycle, (device + 1) % cycle);
                (
                    branch.placement(
                        &branch.shared[node],
                        Some(&branch.shared[parent]),
                        &json!({"type": "end"}),
                    ),
                    CommitOptions::default(),
                )
            } else if commit == 1 {
                (
                    branch.placement(&branch.shared[SHARED - 1], None, &anchor(draw)),
                    CommitOptions::default(),
                )
            } else if device == requirer && commit == stale_at {
                let held = tree_read(store, &row, &branch.tree, "get", &json!({"id": spared}));
                (
                    json!([
                        {"type": "treeRequire", "slot": 0, "target": external(&branch.tree),
                         "node": spared, "holds": "operation", "evidence": held["positionId"]},
                        {"type": "treeInsert", "slot": 1, "target": external(&branch.tree),
                         "parent": external(&spared), "anchor": {"type": "end"},
                         "value": {"type": "string", "value": label}},
                    ]),
                    refusing("stale"),
                )
            } else if device == invalidator && commit == invalidate_at {
                (
                    if retracts {
                        json!([{"type": "treeRetract", "slot": 0,
                                "target": external(&branch.tree), "node": external(&spared)}])
                    } else {
                        branch.placement(&spared, None, &json!({"type": "start"}))
                    },
                    CommitOptions::default(),
                )
            } else {
                let (commands, structural) = branch.command(draw, &label, commit, &spared);
                tree += usize::from(structural);
                (commands, CommitOptions::default())
            };
            let last = commands.as_array().unwrap().len() - 1;
            let result = if commands[last]["type"] == "treeInsert" {
                json!({"type": "slot", "slot": last, "output": "node"})
            } else {
                json!({"type": "null"})
            };
            match execute(store, &row, &commands, &result, &options) {
                Ok((result, committed)) => {
                    if device == requirer && commit == stale_at {
                        stale_seq = committed.commit_seq;
                        branch.nodes.push(result.clone());
                        branch.own.push(result);
                    } else {
                        branch.note(&commands, &result);
                    }
                    doc[device].extend(committed.merge_ops);
                }
                Err(error) => {
                    // Authoring refuses a move whose cycle its author can see, and an edit of a
                    // node it saw retracted, itself or with an ancestor.
                    let message = error.to_string();
                    assert!(
                        matches!(error, StorageError::Unsatisfiable(_))
                            && (message.ends_with("TreeCycle")
                                || message.ends_with("InvalidReference")),
                        "device {device} commit {commit}: {message}"
                    );
                    declined += 1;
                    doc[device].extend(author(
                        store,
                        &row,
                        &json!([{"type": "mapAssign", "slot": 0, "target": {"type": "root"},
                                 "key": "declined", "value": {"type": "string", "value": label}}]),
                    ));
                }
            }
        }
    }
    reject(&stores[0], "refused", refused_seq, Rejection::Rejected);

    // The deployment judges each document group against what it ordered before it, device by
    // device. The requiring group is refused there, and with it every later group of its
    // author's branch, each of which names it in its causal past.
    let mut deployment = storage::testkit::field::MergeField::default().scoped([0x1c; 32]);
    deployment
        .admit(MergeFieldKind::Doc, &base.1.bytes)
        .unwrap();
    let mut acknowledged_doc: Vec<&MergeWireOp> = Vec::new();
    let mut refusals = Vec::new();
    for (device, ops) in doc.iter().enumerate() {
        for (at, op) in ops.iter().enumerate() {
            if let Err(error) = deployment.validate(MergeFieldKind::Doc, &op.payload) {
                refusals.push((device, at, error.to_string()));
                break;
            }
            deployment.admit(MergeFieldKind::Doc, &op.payload).unwrap();
            acknowledged_doc.push(op);
        }
    }
    assert_eq!(
        refusals,
        vec![(
            requirer,
            stale_at,
            StorageError::Inadmissible(storage::Refusal::RequirementNotHeld).to_string()
        )],
        "the deployment refuses the stale requirement alone"
    );
    reject(
        &stores[requirer],
        "stale",
        stale_seq,
        Rejection::Inadmissible,
    );
    let stale = &doc[requirer][stale_at];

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

    let acknowledged: std::collections::BTreeSet<&str> = acknowledged_doc
        .iter()
        .map(|op| op.effect_id.as_str())
        .collect();
    let reference_doc = Held::read(&stores[0], &row, "doc");
    let reference_inert = inert(&stores[0], &row);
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
            inert(store, &row),
            reference_inert,
            "device {device} lists the same inert operations"
        );
        assert_eq!(
            doc.canonical()
                .map(|group| group.effect_id.as_str())
                .collect::<std::collections::BTreeSet<_>>(),
            acknowledged,
            "device {device} doc holds exactly the acknowledged history"
        );
        assert_eq!(doc.count(MergeEffectStatus::Pending), 0);
        if device == requirer {
            assert_eq!(
                doc.count(MergeEffectStatus::Rejected),
                commits - stale_at,
                "the stale group and its descendants stay on their author"
            );
            assert!(
                doc.groups
                    .iter()
                    .any(|group| group.status == MergeEffectStatus::Rejected
                        && group.effect_id == stale.effect_id
                        && group.payload == stale.payload),
                "the stale group is held rejected, bytes and all"
            );
        } else {
            assert_eq!(doc.count(MergeEffectStatus::Rejected), 0);
        }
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
        if device != 1 {
            let applied: std::collections::HashSet<&str> = body
                .canonical()
                .map(|group| group.effect_id.as_str())
                .collect();
            for op in &acknowledged_body {
                assert!(
                    applied.contains(op.effect_id.as_str()),
                    "device {device} lost acknowledged group {}",
                    op.effect_id
                );
            }
        }
        held = held.max(doc.state.len() + body.state.len());
    }
    Report {
        groups,
        exchanged,
        held,
        allocations_per_group: allocations / u64::try_from(groups * devices).unwrap().max(1),
        rejected: commits - stale_at,
        cycles: reference_inert
            .iter()
            .filter(|entry| entry["reason"] == "treeCycle")
            .count(),
        tree,
        declined,
    }
}

#[test]
fn devices_offline_for_long_divergent_histories_converge_without_losing_an_acknowledged_group() {
    hegel::Hegel::new(|tc: TestCase| {
        // Four devices, so two of them hold the whole acknowledged history and are compared.
        let report = diverge(&mut Drawn(&tc), 4, 150);
        assert_eq!(report.groups, 150 / 2 + 2 * 150 + 4 * 150 - report.rejected);
        println!(
            "divergence 4x150: {} groups, {} bytes exchanged, {} bytes held, {} allocations per \
             group per device, {} tree commands ({} declined), {} groups refused, {} placements \
             inert by the cycle law",
            report.groups,
            report.exchanged,
            report.held,
            report.allocations_per_group,
            report.tree,
            report.declined,
            report.rejected,
            report.cycles
        );
    })
    .settings(support::settings(CASES))
    .run();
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
        let report = diverge(&mut Seed(0x5eed), devices, commits);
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
/// for the body, the document's list and its tree separately. Each tree group inserts a node under
/// a drawn one and moves another drawn node under a third, unless its author sees that move close
/// a cycle.
fn import_cost(size: usize) -> (u64, u64, u64) {
    let base = base();
    let source = store(&format!("divergence_import_source_{size}.db"));
    let empty = Order {
        body: Vec::new(),
        doc: Vec::new(),
    };
    source.remote().page().write(&page(&base, &empty)).unwrap();
    let row = row_of(&source)["_id"].as_str().unwrap().to_owned();
    let list = list(&source, &row);
    let tree = container(&source, &row, "tree");
    let (mut body, mut doc, mut nodes) = (Vec::new(), Vec::new(), Vec::new());
    let mut held = Branch::open(&source, &row).shared;
    let mut seed = Seed(0x7ee);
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
        let parent = &held[seed.index(held.len())];
        let insert = json!({"type": "treeInsert", "slot": 0, "target": external(&tree),
                            "parent": external(parent), "anchor": {"type": "end"},
                            "value": {"type": "string", "value": format!("{commit}")}});
        let moved = json!({"type": "treeMove", "slot": 1, "target": external(&tree),
                           "node": external(&held[seed.index(held.len())]),
                           "parent": external(&held[seed.index(held.len())]),
                           "anchor": {"type": "start"}});
        let result = json!({"type": "slot", "slot": 0, "output": "node"});
        let (node, committed) = execute(
            &source,
            &row,
            &json!([insert, moved]),
            &result,
            &CommitOptions::default(),
        )
        .or_else(|_| {
            execute(
                &source,
                &row,
                &json!([insert]),
                &result,
                &CommitOptions::default(),
            )
        })
        .unwrap();
        held.push(node);
        nodes.extend(committed.merge_ops);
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
    let tree_cost = measure(
        Order {
            body: Vec::new(),
            doc: effects(&nodes.iter().collect::<Vec<_>>()),
        },
        "tree",
    );
    (body_cost, doc_cost, tree_cost)
}

const SMALL: usize = 100;

#[test]
fn a_pulled_tail_imports_at_a_flat_allocation_cost_per_group() {
    let small = import_cost(SMALL);
    let large = import_cost(SMALL * 4);
    println!(
        "import allocations per group: {SMALL} -> {small:?}, {} -> {large:?}",
        SMALL * 4
    );
    assert!(
        large.0 <= small.0 + small.0 / 4,
        "body: {small:?} -> {large:?}"
    );
    assert!(
        large.1 <= small.1 + small.1 / 4,
        "doc: {small:?} -> {large:?}"
    );
    assert!(
        large.2 <= small.2 + small.2 / 4,
        "tree: {small:?} -> {large:?}"
    );
}
