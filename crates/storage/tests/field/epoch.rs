//! A device behind a restore installs the deployment's new epoch even while its own groups of the
//! epoch the restore replaced are still waiting to settle.
//!
//! The deployment only moves a field's epoch forward, so a group of a replaced epoch can never be
//! admitted there again: holding the device on that epoch until its groups settle only authors
//! more of them, each refused `foreignEpoch` in turn. The device installs the new checkpoint at
//! once, renders it, authors its next group on it, and still pushes and settles every group of the
//! replaced epoch as the deployment answers it.

use crate::support;

use hegel::{generators as gs, tuples, Generator, TestCase};
use serde_json::Value;
use sha2::{Digest, Sha256};
use storage::*;
use support::*;

const SERVER: &str = "server";
const LINEAGE: [u8; 32] = [0x2e; 32];

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![TableDef {
            search_indexes: Vec::new(),
            name: "issues".into(),
            placement: TablePlacement::Replicated,
            columns: vec![],
            merge_fields: vec![MergeFieldDef {
                field: "body".into(),
                kind: MergeFieldKind::Text,
                optional: false,
                projection: None,
                member: None,
                shape: None,
            }],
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

/// The deployment's checkpoint of a body reading `text`, at `epoch`.
fn checkpoint(text: &str, epoch: u64) -> RemoteMergeCheckpoint {
    let origin = store("epoch_origin.db");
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
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: "o".into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: splice(&origin, &FieldAt::new("issues", "o", "body"), 0, 0, text),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .unwrap();
    let bytes = origin
        .merge()
        .materialization()
        .read("issues", "o", &[])
        .unwrap()
        .into_iter()
        .find(|field| field.field == "body")
        .unwrap()
        .bytes;
    let bytes = storage::testkit::relineage(
        &merge::checkpoint::Checkpoint::decode(&bytes)
            .unwrap()
            .rekey(epoch)
            .unwrap(),
        LINEAGE,
    );
    RemoteMergeCheckpoint {
        hash: merge::bytes::hex(&Sha256::digest(&bytes)),
        bytes,
        through_cursor: None,
    }
}

fn page(checkpoint: &RemoteMergeCheckpoint, epoch: i64) -> RemotePageWrite {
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
                r#"{{"_id":"{SERVER}","_creationTime":1,"body":""}}"#
            )),
            logical_clock: Some(1.0),
            received_time: 10,
        }],
        merge: vec![RemoteMergeChange {
            table: "issues".into(),
            document_id: SERVER.into(),
            field: "body".into(),
            kind: MergeFieldKind::Text,
            epoch,
            lineage: LINEAGE,
            checkpoint: Some(checkpoint.clone()),
            effects: Vec::new(),
            accepted_cursor: None,
            lazy: false,
        }],
        blobs: Vec::new(),
        received_time: 10,
        result: None,
    }
}

/// One edit typed at the end of the body, committed as the mutation `id` with its push queued.
struct Typed {
    id: String,
    seq: i64,
    effect: MergeWireOp,
}

fn type_at_end(store: &EmbeddedStore, row: &str, id: &str, text: &str) -> Typed {
    let at = FieldAt::new("issues", row, "body");
    let length = body(store, row).chars().count();
    let committed = store
        .doc()
        .commit(
            WriteBatch {
                merge_ops: vec![MergeOp {
                    row: RowKey {
                        table: "issues".into(),
                        document_id: row.into(),
                    },
                    field: "body".into(),
                    seed: None,
                    operation: splice(store, &at, length, 0, text),
                }],
                ..WriteBatch::default()
            },
            &terminal_options(
                MutationCall {
                    args: "{}".into(),
                    mutation_id: id.into(),
                    name: "issues:edit".into(),
                },
                "null",
                false,
                Some((
                    format!(r#"{{"mutationId":"{id}","commitSeq":0,"merge":[]}}"#),
                    1,
                )),
            ),
        )
        .unwrap();
    Typed {
        id: id.into(),
        seq: committed.commit_seq,
        effect: committed.merge_ops.into_iter().next().unwrap(),
    }
}

fn body(store: &EmbeddedStore, row: &str) -> String {
    let value: Value = serde_json::from_str(
        &store
            .merge()
            .value()
            .read(&FieldAt::new("issues", row, "body"), &[])
            .unwrap()
            .unwrap()
            .into_json(),
    )
    .unwrap();
    value.as_str().unwrap().to_owned()
}

fn epoch(store: &EmbeddedStore, row: &str) -> i64 {
    store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", row, "body"))
        .unwrap()
        .unwrap()
        .epoch
}

/// The groups this device authored at the field's current epoch that are still unsettled.
fn pending(store: &EmbeddedStore, row: &str) -> usize {
    store
        .merge()
        .effect()
        .list_after(
            &FieldAt::new("issues", row, "body"),
            epoch(store, row),
            None,
            256,
        )
        .unwrap()
        .entries
        .iter()
        .filter(|effect| effect.status == MergeEffectStatus::Pending)
        .count()
}

/// The deployment's answer to one queued push: applied when it reached the deployment before the
/// restore did, refused `foreignEpoch` otherwise.
fn settle(store: &EmbeddedStore, row: &str, typed: &Typed, applied: bool) {
    let outcome = if applied {
        RemoteSettlementOutcome::Applied {
            ids: Vec::new(),
            refused: Vec::new(),
            dropped: Vec::new(),
            schedules: Vec::new(),
            committed_at: None,
            projections: Vec::new(),
            merge: vec![MergeRemoteWrite {
                table: "issues".into(),
                id: row.into(),
                field: "body".into(),
                kind: MergeFieldKind::Text,
                effect_id: typed.effect.effect_id.clone(),
                payload: typed.effect.payload.clone(),
                hash: typed.effect.hash.clone(),
            }],
        }
    } else {
        RemoteSettlementOutcome::Rejected {
            rejection: Rejection::Inadmissible(Refusal::ForeignEpoch),
            schedules: Vec::new(),
            targets: Vec::new(),
            projections: Vec::new(),
        }
    };
    store
        .remote()
        .settlement()
        .write(&RemoteSettlementWrite {
            mutation_id: typed.id.clone(),
            expected_commit_seq: typed.seq,
            now_ms: 20,
            outcome,
        })
        .unwrap_or_else(|error| panic!("settle {}: {error:?}", typed.id));
}

#[test]
fn a_device_behind_a_restore_installs_the_new_epoch_under_its_unsettled_groups() {
    let text = || {
        gs::vecs(gs::sampled_from(vec!['a', 'b', 'c', ' ', 'é']))
            .min_size(1)
            .max_size(6)
            .map(|chars| chars.into_iter().collect::<String>())
    };
    hegel::Hegel::new(move |tc: TestCase| {
        let (base, restored, after) = tc.draw(tuples!(text(), text(), text()));
        let unsettled: Vec<(String, bool)> =
            tc.draw(gs::vecs(tuples!(text(), gs::booleans())).max_size(4));
        let order: Vec<usize> =
            tc.draw(gs::permutations((0..unsettled.len()).collect::<Vec<_>>()).print_as_debug());

        let device = store("epoch_device.db");
        device
            .remote()
            .page()
            .write(&page(&checkpoint(&base, 1), 1))
            .unwrap();
        let row = parse_docs(
            &device
                .doc()
                .page()
                .read(&ReadSpec {
                    table: "issues".into(),
                    ..ReadSpec::default()
                })
                .unwrap(),
        )
        .remove(0)["_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let typed: Vec<Typed> = unsettled
            .iter()
            .enumerate()
            .map(|(index, (text, _))| type_at_end(&device, &row, &format!("m{index}"), text))
            .collect();

        device
            .remote()
            .page()
            .write(&page(&checkpoint(&restored, 2), 2))
            .unwrap_or_else(|error| panic!("the restore's pull is refused: {error:?}"));
        assert_eq!(
            epoch(&device, &row),
            2,
            "the device installs the restore's epoch"
        );
        assert_eq!(
            body(&device, &row),
            restored,
            "it renders the restored body alone"
        );
        assert_eq!(
            device.remote().envelope().list(64).unwrap().len(),
            typed.len(),
            "every unsettled group of the replaced epoch is still pushed"
        );

        let next = type_at_end(&device, &row, "next", &after);
        assert_eq!(body(&device, &row), format!("{restored}{after}"));
        assert_eq!(
            pending(&device, &row),
            1,
            "the next group stands on the new epoch"
        );

        for &index in &order {
            settle(&device, &row, &typed[index], unsettled[index].1);
            assert_eq!(body(&device, &row), format!("{restored}{after}"));
        }
        let queued = device.remote().envelope().list(64).unwrap();
        assert_eq!(queued.len(), 1, "only the next group is left to push");
        settle(&device, &row, &next, true);
        assert_eq!(body(&device, &row), format!("{restored}{after}"));
        assert_eq!(pending(&device, &row), 0);
    })
    .settings(settings(40))
    .run();
}
