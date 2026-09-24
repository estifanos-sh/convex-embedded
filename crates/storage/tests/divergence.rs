//! Long-offline divergence: devices that share one pulled field go offline, each authors a long
//! divergent history against it, and then all reconnect through one deployment order. Every device
//! converges on the same field, and every group any of them committed is applied everywhere.
//!
//! The workload is seeded, so a run is reproducible; its cost is reported as counted work.

mod support;

use sha2::{Digest, Sha256};
use storage::*;
use support::*;

const DEVICES: usize = 3;
const OFFLINE_COMMITS: usize = 150;

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        setup_hash: String::new(),
        tables: vec![TableDef {
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            local_fields: vec![],
            columns: vec![],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                member: None,
            }],
            document: None,
            indexes: vec![],
        }],
    }
}

fn store(name: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(tmp_path(name).to_str().unwrap(), "", "").unwrap();
    store.setup(&schema()).unwrap();
    store
}

fn splice(row: &str, index: i64, delete: i64, insert: &str) -> MergeOp {
    MergeOp {
        row: RowKey {
            table: "issues".into(),
            document_id: row.into(),
        },
        field: "body".into(),
        seed: None,
        operation: MergeOperation::TextSplice {
            index,
            delete,
            insert: insert.into(),
        },
    }
}

/// The shared starting point: a deployment's fold of "base" at epoch 1.
fn base() -> RemoteMergeCheckpoint {
    let origin = store("divergence_origin.db");
    origin
        .doc()
        .commit(
            WriteBatch {
                doc_writes: vec![DocWrite {
                    table: "issues".into(),
                    id: "o".into(),
                    data: "{}".into(),
                    cols: vec![],
                    creation_time: origin.clock().read().unwrap(),
                }],
                merge_ops: vec![splice("o", 0, 0, "base")],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    let body = origin
        .merge()
        .materialization()
        .read("issues", "o", &[])
        .unwrap()
        .remove(0);
    let bytes = merge::checkpoint::Checkpoint::decode(&body.bytes)
        .unwrap()
        .rekey(1)
        .unwrap();
    RemoteMergeCheckpoint {
        hash: merge::bytes::hex(&Sha256::digest(&bytes)),
        bytes,
        through_cursor: None,
    }
}

fn page(
    checkpoint: &RemoteMergeCheckpoint,
    effects: Vec<RemoteMergeEffect>,
    cursor: &str,
) -> RemotePageWrite {
    let accepted = effects.last().map(|effect| effect.cursor.clone());
    RemotePageWrite {
        subscription: "issues:merge:{}".into(),
        members: vec![RemoteMember {
            table: "issues".into(),
            server_document_id: "server".into(),
        }],
        projections: vec![AuthoritativeRow {
            table: "issues".into(),
            local_document_id: None,
            server_document_id: "server".into(),
            plain_hash: "plain".into(),
            projection_hash: "projection".into(),
            current_root_id: None,
            current_node_id: None,
            row: Some(r#"{"_id":"server","_creationTime":1,"body":""}"#.into()),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![RemoteMergeChange {
            table: "issues".into(),
            document_id: "server".into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            epoch: 1,
            checkpoint: Some(checkpoint.clone()),
            effects,
            accepted_cursor: accepted,
            lazy: false,
        }],
        blobs: Vec::new(),
        cursor: Some(cursor.into()),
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

fn frames(state: &[u8]) -> Vec<Vec<u8>> {
    let mut frames: Vec<Vec<u8>> = merge::checkpoint::Checkpoint::decode(state)
        .unwrap()
        .frames()
        .iter()
        .map(|frame| frame.to_vec())
        .collect();
    frames.sort();
    frames
}

fn body(store: &EmbeddedStore) -> String {
    let page = store
        .doc()
        .page()
        .read(&ReadSpec {
            table: "issues".into(),
            ..ReadSpec::default()
        })
        .unwrap();
    parse_docs(&page)[0]["body"].as_str().unwrap().to_owned()
}

#[test]
fn devices_offline_for_long_divergent_histories_converge_without_losing_an_acknowledged_group() {
    let checkpoint = base();
    let devices: Vec<EmbeddedStore> = (0..DEVICES)
        .map(|device| store(&format!("divergence_device_{device}.db")))
        .collect();
    let mut row = String::new();
    for device in &devices {
        device
            .remote()
            .page()
            .write(&page(&checkpoint, Vec::new(), "cursor:base"))
            .unwrap();
        row = parse_docs(
            &device
                .doc()
                .page()
                .read(&ReadSpec {
                    table: "issues".into(),
                    ..ReadSpec::default()
                })
                .unwrap(),
        )[0]["_id"]
            .as_str()
            .unwrap()
            .to_owned();
    }

    // Offline: each device authors its own long history against its own view of the field.
    let mut seed = Seed(0x5eed);
    let mut acknowledged: Vec<Vec<MergeWireOp>> = vec![Vec::new(); DEVICES];
    for (device, store) in devices.iter().enumerate() {
        let mut length: i64 = 4;
        for commit in 0..OFFLINE_COMMITS {
            let index = i64::try_from(seed.next(u64::try_from(length).unwrap() + 1)).unwrap();
            let delete = if commit % 5 == 4 {
                (length - index).min(2)
            } else {
                0
            };
            let insert = format!("{device}{}", commit % 10);
            let result = store
                .doc()
                .commit(
                    WriteBatch {
                        merge_ops: vec![splice(&row, index, delete, &insert)],
                        ..WriteBatch::default()
                    },
                    &CommitOptions::default(),
                )
                .unwrap();
            length += 2 - delete;
            acknowledged[device].extend(result.merge_ops);
        }
    }
    for (device, store) in devices.iter().enumerate() {
        let inventory = store.recovery().inventory().list(None, 64).unwrap();
        assert_eq!(
            inventory.entries[0].groups.pending,
            u64::try_from(OFFLINE_COMMITS).unwrap(),
            "device {device} holds its whole offline history as drafts"
        );
    }

    // Reconnect: the deployment orders every device's history, one device's after another's, and
    // every device pulls that one order.
    let order: Vec<RemoteMergeEffect> = acknowledged
        .iter()
        .flatten()
        .enumerate()
        .map(|(position, op)| RemoteMergeEffect {
            effect_id: op.effect_id.clone(),
            cursor: format!("cursor:{position:06}"),
            payload: op.payload.clone(),
            hash: op.hash.clone(),
        })
        .collect();
    let exchanged: usize = order.iter().map(|effect| effect.payload.len()).sum();
    for device in &devices {
        device
            .remote()
            .page()
            .write(&page(&checkpoint, order.clone(), "cursor:reconnect"))
            .unwrap();
    }

    let at = FieldAt::new("issues", &row, "body");
    let converged = body(&devices[0]);
    let mut held_bytes = 0;
    for (device, store) in devices.iter().enumerate() {
        assert_eq!(body(store), converged, "device {device} converges");
        let cut = FieldCut::decode(&store.recovery().cut().read(&at).unwrap().encode()).unwrap();
        assert!(
            cut.drafts.is_empty(),
            "device {device} has nothing left to push"
        );
        let applied: std::collections::HashSet<&str> = cut
            .tail
            .iter()
            .map(|group| group.effect_id.as_str())
            .collect();
        for op in acknowledged.iter().flatten() {
            assert!(
                applied.contains(op.effect_id.as_str()),
                "device {device} lost acknowledged group {}",
                op.effect_id
            );
        }
        // A replica's state lists its groups in the order it admitted them, so replicas agree on
        // the set of groups, not on their order.
        assert_eq!(
            frames(&cut.state),
            frames(&devices[0].recovery().cut().read(&at).unwrap().state)
        );
        let inventory = store.recovery().inventory().list(None, 64).unwrap();
        assert_eq!(inventory.entries[0].disposition, FieldDisposition::Settled);
        held_bytes = cut.state.len();
    }
    // Every device authored at every position it saw, and each device's own groups survive in
    // the converged text.
    for device in 0..DEVICES {
        assert!(converged.contains(&device.to_string()));
    }
    assert_eq!(
        held_bytes,
        checkpoint.bytes.len() + exchanged + 4 * order.len(),
        "each device holds exactly the base and every group once, framed: no amplification"
    );
    println!(
        "divergence: {DEVICES} devices x {OFFLINE_COMMITS} offline commits; {} groups, {exchanged} \
         payload bytes exchanged, {held_bytes} state bytes held, {} converged characters",
        order.len(),
        converged.chars().count()
    );
}
