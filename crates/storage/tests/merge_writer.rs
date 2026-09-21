#![cfg(feature = "testkit")]

use std::fmt::Write as _;
use std::path::Path;
use storage::FieldAt;

use merge::AuthoredOperation;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use storage::field::MergeField;
use storage::{
    CommitOptions, EmbeddedStore, MergeFieldDef, MergeFieldKind, MergeFieldManifest,
    MergeOperation, MergeRepositoryIntent, MergeRepositoryIntentKind, MergeRestore, RowKey,
    StoreSchema, TableDef, TablePlacement, WriteBatch,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterFixture {
    candidate_claims: Vec<String>,
    name: String,
    field: String,
    epoch: String,
    entropy: Entropy,
    crash_outcomes: Vec<CrashOutcome>,
    expected: Expected,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CrashOutcome {
    boundary: String,
    state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Expected {
    ordinary: ExpectedGroup,
    visibility: ExpectedVisibility,
    concurrent: ExpectedGroup,
    #[allow(
        dead_code,
        reason = "decoded strictly for the later envelope crash gate"
    )]
    envelope: ExpectedEnvelope,
    maximum_counter: String,
    maximum_group: ExpectedGroup,
    exhausted_state: String,
    restored_epoch: String,
    restored: ExpectedGroup,
    writer_record: ExpectedWriterRecord,
    errors: ExpectedErrors,
    #[allow(dead_code, reason = "decoded strictly for the later copied-store gate")]
    copy: ExpectedCopy,
    #[allow(
        dead_code,
        reason = "decoded strictly for the later writer-eviction gate"
    )]
    eviction: ExpectedEviction,
    corruption: ExpectedCorruption,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedGroup {
    id: String,
    operation_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedVisibility {
    id: String,
    operation_id: String,
    target_group_id: String,
    visible: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entropy {
    zero_actor: String,
    primary_actor: String,
    concurrent_actor: String,
    restored_actor: String,
    draw_limit: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(
    dead_code,
    reason = "strictly decoded for the later envelope crash gate"
)]
struct ExpectedEnvelope {
    id: String,
    group_id: String,
    body_hex: String,
    byte_length: usize,
    sha256: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedWriterRecord {
    initial: ExpectedRecord,
    exhausted: ExpectedRecord,
    restored: ExpectedRecord,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedRecord {
    bytes_hex: String,
    byte_length: usize,
    checksum: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedErrors {
    #[allow(
        dead_code,
        reason = "decoded strictly for the later exclusive-handle gate"
    )]
    exclusive_writer: String,
    #[allow(
        dead_code,
        reason = "decoded strictly for the later visibility-authoring gate"
    )]
    foreign_target: String,
    #[allow(
        dead_code,
        reason = "decoded strictly for the later visibility-authoring gate"
    )]
    non_prior_target: String,
    #[allow(dead_code, reason = "decoded strictly for the later copied-store gate")]
    identity_conflict: String,
    entropy: String,
    counter: String,
    corrupt: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(dead_code, reason = "strictly decoded for the later copied-store gate")]
struct ExpectedCopy {
    identical: String,
    divergent: String,
    locally_detectable: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(
    dead_code,
    reason = "strictly decoded for the later writer-eviction gate"
)]
struct ExpectedEviction {
    state: String,
    counter: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedCorruption {
    state: String,
    preserves_bytes: bool,
    #[allow(
        dead_code,
        reason = "decoded strictly for the later envelope corruption gate"
    )]
    unresolved_envelope_state: String,
    #[allow(
        dead_code,
        reason = "decoded strictly for the later envelope corruption gate"
    )]
    preserves_envelope_evidence: bool,
}

fn fixture() -> WriterFixture {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/binding/writer-identity.json");
    let fixture: WriterFixture =
        serde_json::from_str(&std::fs::read_to_string(path).expect("read writer identity fixture"))
            .expect("decode writer identity fixture");
    fixture.validate();
    fixture
}

impl WriterFixture {
    fn validate(&self) {
        assert_eq!(
            self.candidate_claims,
            [
                "group.actor-counter",
                "group.actor-scoped-visibility",
                "binding.durable-writer",
            ]
        );
        assert_eq!(
            self.name,
            "durable exclusive writer identity and crash recovery"
        );
        assert_eq!(self.entropy.zero_actor, "0".repeat(32));
        assert_eq!(self.entropy.draw_limit, 16);
        for actor in [
            &self.entropy.primary_actor,
            &self.entropy.concurrent_actor,
            &self.entropy.restored_actor,
        ] {
            assert_eq!(actor.len(), 32);
            assert!(actor.bytes().all(|byte| byte.is_ascii_hexdigit()));
        }
        for group in [
            &self.expected.ordinary,
            &self.expected.concurrent,
            &self.expected.maximum_group,
            &self.expected.restored,
        ] {
            assert_eq!(group.operation_id, format!("{}:0", group.id));
        }
        assert_eq!(
            self.expected.visibility.operation_id,
            format!("{}:0", self.expected.visibility.id)
        );
        assert_eq!(
            self.expected.visibility.target_group_id,
            self.expected.ordinary.id
        );
        assert!(!self.expected.visibility.visible);
        assert_eq!(
            self.expected.concurrent.id,
            format!("{}:0", self.entropy.concurrent_actor)
        );
        assert_eq!(self.expected.maximum_counter, u64::MAX.to_string());
        assert_eq!(
            self.expected.maximum_group.id,
            format!("{}:{}", self.entropy.primary_actor, u64::MAX)
        );
        assert_eq!(self.expected.exhausted_state, "exhausted");
        assert_eq!(
            self.expected.restored.id,
            format!("{}:0", self.entropy.restored_actor)
        );
        for record in [
            &self.expected.writer_record.initial,
            &self.expected.writer_record.exhausted,
            &self.expected.writer_record.restored,
        ] {
            assert_eq!(record.bytes_hex.len(), record.byte_length * 2);
            assert_eq!(record.checksum.len(), 8);
        }
        assert_eq!(
            self.crash_outcomes
                .iter()
                .map(|outcome| (outcome.boundary.as_str(), outcome.state.as_str()))
                .collect::<Vec<_>>(),
            [
                ("writerCreate.beforeCommit", "absent"),
                ("writerCreate.afterCommit", "writer"),
                ("counterReserve.beforeCommit", "counterReusable"),
                ("counterReserve.afterCommit", "gap"),
                ("groupPublish.afterGroupWrite", "gapOnly"),
                ("groupPublish.afterEnvelopeWrite", "gapOnly"),
                ("groupPublish.afterCommit", "exactEnvelope"),
            ]
        );
    }
}

fn store_at(path: &Path, field: &str) -> EmbeddedStore {
    let store = EmbeddedStore::open(path.to_str().expect("temporary path is UTF-8"), "", "")
        .expect("open writer store");
    store
        .setup(&StoreSchema {
            hash: "4".repeat(64),
            setup_hash: String::new(),
            tables: vec![TableDef {
                name: "issues".to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![MergeFieldDef {
                    field: field.to_owned(),
                    kind: MergeFieldKind::Count,
                    optional: false,
                    projection: None,
                    member: None,
                }],
                local_fields: Vec::new(),
                document: None,
                indexes: Vec::new(),
            }],
        })
        .expect("setup writer store");
    store
}

fn manifest(field: &str, epoch: i64, version: i64) -> MergeFieldManifest {
    MergeFieldManifest {
        table: "issues".to_owned(),
        row_id: "row-1".to_owned(),
        field: field.to_owned(),
        kind: MergeFieldKind::Count,
        epoch,
        version,
        frontier: Vec::new(),
        accepted_frontier: Vec::new(),
        accepted_cursor: None,
        checkpoint: None,
        held: true,
    }
}

fn request(
    field: &str,
    effect_id: &str,
    actor_id: &str,
    created_time: i64,
) -> MergeRepositoryIntent {
    MergeRepositoryIntent {
        effect_id: effect_id.to_owned(),
        actor_id: actor_id.to_owned(),
        table: "issues".to_owned(),
        row_id: "row-1".to_owned(),
        field: field.to_owned(),
        kind: MergeFieldKind::Count,
        intent: MergeRepositoryIntentKind::Operation(MergeOperation::CountAdd { delta: 1.0 }),
        created_time,
    }
}

fn actor(group_id: &str) -> &str {
    group_id.split_once(':').expect("group id").0
}

fn actor_bytes(value: &str) -> [u8; 16] {
    merge::bytes::decode_hex(value)
        .expect("actor hex")
        .try_into()
        .expect("16-byte actor")
}

fn install_primary_entropy(fixture: &WriterFixture) {
    storage::testkit::set_merge_actor_draws(vec![
        actor_bytes(&fixture.entropy.zero_actor),
        actor_bytes(&fixture.entropy.primary_actor),
    ]);
}

fn assert_record(actual: &(Vec<u8>, String), expected: &ExpectedRecord) {
    assert_eq!(actual.0.len(), expected.byte_length);
    assert_eq!(merge::bytes::hex(&actual.0), expected.bytes_hex);
    assert_eq!(actual.1, expected.checksum);
}

fn counter(group_id: &str) -> &str {
    group_id.split_once(':').expect("group id").1
}

fn hash(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        write!(output, "{byte:02x}").expect("write hash");
    }
    output
}

#[test]
fn authored_group_uses_the_field_manifest_epoch() {
    let fixture = fixture();
    install_primary_entropy(&fixture);
    let epoch = fixture.epoch.parse().expect("fixture epoch");
    let path = storage::testkit::tmp_path("merge-writer-epoch.db");
    let store = store_at(&path, &fixture.field);
    store
        .merge()
        .manifest()
        .write(&manifest(&fixture.field, epoch, 1))
        .expect("install manifest");

    let effect = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "epoch",
            &fixture.entropy.concurrent_actor,
            1,
        ))
        .expect("apply intent")
        .expect("authored effect");
    let group = merge::decode_group(&effect.payload).expect("decode authored group");

    assert_eq!(group.epoch, fixture.epoch);
    assert_eq!(effect.epoch.to_string(), group.epoch);
    assert_eq!(group.id, fixture.expected.ordinary.id);
    assert_eq!(
        effect.actor_id.as_deref(),
        Some(fixture.entropy.concurrent_actor.as_str())
    );
}

#[test]
fn aborted_publish_leaves_a_permanent_counter_gap() {
    let fixture = fixture();
    install_primary_entropy(&fixture);
    assert!(fixture.crash_outcomes.iter().any(|outcome| {
        outcome.boundary == "groupPublish.afterGroupWrite" && outcome.state == "gapOnly"
    }));
    let path = storage::testkit::tmp_path("merge-writer-gap.db");
    let store = store_at(&path, &fixture.field);
    let actor = &fixture.entropy.concurrent_actor;

    storage::testkit::fail_next_merge_publish();
    assert!(store
        .merge()
        .intent()
        .apply(&request(&fixture.field, "aborted", actor, 1))
        .is_err());

    let effect = store
        .merge()
        .intent()
        .apply(&request(&fixture.field, "after-abort", actor, 2))
        .expect("apply after abort")
        .expect("authored effect");
    let group = merge::decode_group(&effect.payload).expect("decode authored group");

    assert_eq!(group.id, fixture.expected.visibility.id);
}

#[test]
fn counter_reservation_is_durable_before_operation_encoding() {
    let fixture = fixture();
    install_primary_entropy(&fixture);
    assert!(fixture.crash_outcomes.iter().any(|outcome| {
        outcome.boundary == "counterReserve.afterCommit" && outcome.state == "gap"
    }));
    let path = storage::testkit::tmp_path("merge-writer-reserve.db");
    let store = store_at(&path, &fixture.field);
    let actor = &fixture.entropy.concurrent_actor;
    let mut invalid = request(&fixture.field, "invalid", actor, 1);
    invalid.intent =
        MergeRepositoryIntentKind::Operation(MergeOperation::CountAdd { delta: f64::NAN });

    assert!(store.merge().intent().apply(&invalid).is_err());

    let effect = store
        .merge()
        .intent()
        .apply(&request(&fixture.field, "after-invalid", actor, 2))
        .expect("apply after invalid operation")
        .expect("authored effect");
    let group = merge::decode_group(&effect.payload).expect("decode authored group");

    assert_eq!(group.id, fixture.expected.visibility.id);
}

#[test]
fn reopen_continues_the_same_actor_and_counter() {
    let fixture = fixture();
    install_primary_entropy(&fixture);
    let path = storage::testkit::tmp_path("merge-writer-reopen.db");
    let store = store_at(&path, &fixture.field);
    let actor = &fixture.entropy.concurrent_actor;
    let first = store
        .merge()
        .intent()
        .apply(&request(&fixture.field, "before-reopen", actor, 1))
        .expect("apply before reopen")
        .expect("authored effect");
    assert_eq!(
        merge::decode_group(&first.payload)
            .expect("decode first group")
            .id,
        fixture.expected.ordinary.id
    );
    drop(store);

    let reopened = store_at(&path, &fixture.field);
    let second = reopened
        .merge()
        .intent()
        .apply(&request(&fixture.field, "after-reopen", actor, 2))
        .expect("apply after reopen")
        .expect("authored effect");
    assert_eq!(
        merge::decode_group(&second.payload)
            .expect("decode second group")
            .id,
        fixture.expected.visibility.id
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn restore_rotates_the_actor_and_resets_the_counter() {
    let fixture = fixture();
    install_primary_entropy(&fixture);
    let epoch = fixture.epoch.parse().expect("fixture epoch");
    let restored_epoch: i64 = fixture
        .expected
        .restored_epoch
        .parse()
        .expect("fixture restored epoch");
    let path = storage::testkit::tmp_path("merge-writer-restore.db");
    let store = store_at(&path, &fixture.field);
    let replica = storage::testkit::replica_id_read(&store).expect("read replica");
    storage::testkit::install_merge_insert_provenance(
        &store,
        "issues",
        "row-1",
        &fixture.field,
        &[0x42; 32],
        "writer-restore",
        0,
    )
    .expect("install insert provenance");
    store
        .merge()
        .manifest()
        .write(&manifest(&fixture.field, epoch, 1))
        .expect("install manifest");
    let pre_restore_actor = &fixture.entropy.concurrent_actor;
    let first = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "before-restore",
            pre_restore_actor,
            1,
        ))
        .expect("apply before restore")
        .expect("authored effect");
    let first_group = merge::decode_group(&first.payload).expect("decode first group");

    let checkpoint = MergeField::default().checkpoint_bytes();
    storage::testkit::set_merge_actor_draws(vec![actor_bytes(&fixture.entropy.restored_actor)]);
    store
        .doc()
        .commit(
            WriteBatch {
                merge_restores: vec![MergeRestore {
                    row: RowKey {
                        table: "issues".to_owned(),
                        document_id: "row-1".to_owned(),
                    },
                    field: fixture.field.clone(),
                    kind: MergeFieldKind::Count,
                    clear: false,
                    hash: Some(hash(&checkpoint)),
                    bytes: Some(checkpoint),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("restore field");
    let second = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "after-restore",
            pre_restore_actor,
            2,
        ))
        .expect("apply after restore")
        .expect("authored effect");
    let second_group = merge::decode_group(&second.payload).expect("decode restored group");

    assert_ne!(actor(&second_group.id), actor(&first_group.id));
    assert_eq!(
        counter(&second_group.id),
        counter(&fixture.expected.restored.id)
    );
    assert_eq!(second_group.epoch, restored_epoch.to_string());
    assert_eq!(second_group.id, fixture.expected.restored.id);
    assert_eq!(
        storage::testkit::replica_id_read(&store).expect("read replica after restore"),
        replica
    );
    assert_eq!(
        second.actor_id.as_deref(),
        Some(fixture.entropy.concurrent_actor.as_str())
    );

    let record = storage::testkit::merge_writer_record_read(
        &store,
        "issues",
        "row-1",
        &fixture.field,
        restored_epoch,
    )
    .expect("read writer record")
    .expect("writer record");
    let encoded = storage::testkit::merge_writer_record_encode(
        actor_bytes(&fixture.entropy.restored_actor),
        Some(1),
    );
    assert_eq!(record, encoded);
}

#[test]
fn a_group_authored_after_a_nonempty_restore_carries_the_restored_epoch() {
    let fixture = fixture();
    install_primary_entropy(&fixture);
    let path = storage::testkit::tmp_path("merge-writer-restore-wire-epoch.db");
    let store = store_at(&path, &fixture.field);
    storage::testkit::install_merge_insert_provenance(
        &store,
        "issues",
        "row-1",
        &fixture.field,
        &[0x42; 32],
        "writer-restore-wire-epoch",
        0,
    )
    .expect("install insert provenance");
    store
        .merge()
        .manifest()
        .write(&manifest(&fixture.field, 3, 1))
        .expect("install manifest");

    let mut restored = MergeField::default();
    restored
        .author(
            MergeFieldKind::Count,
            [0x39; 16],
            41,
            &[AuthoredOperation::CountAdd {
                container: None,
                delta: "2".to_owned(),
            }],
        )
        .expect("author restored checkpoint");
    let checkpoint = restored.checkpoint_bytes();
    store
        .doc()
        .commit(
            WriteBatch {
                merge_restores: vec![MergeRestore {
                    row: RowKey {
                        table: "issues".to_owned(),
                        document_id: "row-1".to_owned(),
                    },
                    field: fixture.field.clone(),
                    kind: MergeFieldKind::Count,
                    clear: false,
                    hash: Some(hash(&checkpoint)),
                    bytes: Some(checkpoint),
                }],
                ..WriteBatch::default()
            },
            &CommitOptions::default(),
        )
        .expect("restore field");

    let effect = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "after-nonempty-restore",
            &fixture.entropy.concurrent_actor,
            1,
        ))
        .expect("author after restore")
        .expect("authored effect");
    let group = merge::decode_group(&effect.payload).expect("decode authored group");

    assert_eq!(effect.epoch, 4);
    assert_eq!(group.epoch, "4");
    let installed = store
        .merge()
        .manifest()
        .read(&FieldAt::new("issues", "row-1", &fixture.field))
        .expect("read manifest")
        .expect("manifest");
    assert_eq!(installed.epoch, 4);
    let carried = store
        .merge()
        .checkpoint()
        .read(&FieldAt::new("issues", "row-1", &fixture.field), 4)
        .expect("read checkpoint")
        .expect("restored checkpoint");
    let mut at = 0;
    while at < carried.bytes.len() {
        let length =
            u32::from_be_bytes(carried.bytes[at..at + 4].try_into().expect("length")) as usize;
        let held = merge::decode_group(&carried.bytes[at + 4..at + 4 + length]).expect("group");
        assert_eq!(
            held.epoch, "4",
            "restored frames are carried into the new epoch"
        );
        at += 4 + length;
    }
}

#[test]
fn writer_record_uses_the_fixture_codec_and_checksum() {
    let fixture = fixture();

    assert_eq!(fixture.entropy.draw_limit, 16);

    assert_record(
        &storage::testkit::merge_writer_record_encode(
            actor_bytes(&fixture.entropy.primary_actor),
            Some(0),
        ),
        &fixture.expected.writer_record.initial,
    );
    assert_record(
        &storage::testkit::merge_writer_record_encode(
            actor_bytes(&fixture.entropy.primary_actor),
            None,
        ),
        &fixture.expected.writer_record.exhausted,
    );
    assert_record(
        &storage::testkit::merge_writer_record_encode(
            actor_bytes(&fixture.entropy.restored_actor),
            Some(0),
        ),
        &fixture.expected.writer_record.restored,
    );
}

#[test]
fn writer_actor_survives_changes_to_the_transport_peer() {
    let fixture = fixture();
    install_primary_entropy(&fixture);
    let path = storage::testkit::tmp_path("merge-writer-owner.db");
    let store = store_at(&path, &fixture.field);

    let first = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "first-transport",
            &fixture.entropy.concurrent_actor,
            1,
        ))
        .expect("first intent")
        .expect("first effect");
    let second = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "second-transport",
            &fixture.entropy.restored_actor,
            2,
        ))
        .expect("second intent")
        .expect("second effect");

    assert_eq!(
        merge::decode_group(&first.payload).expect("first group").id,
        fixture.expected.ordinary.id
    );
    assert_eq!(
        merge::decode_group(&second.payload)
            .expect("second group")
            .id,
        fixture.expected.visibility.id
    );
    assert_eq!(
        first.actor_id.as_deref(),
        Some(fixture.entropy.concurrent_actor.as_str())
    );
    assert_eq!(
        second.actor_id.as_deref(),
        Some(fixture.entropy.restored_actor.as_str())
    );
}

#[test]
fn maximum_counter_is_authored_once_then_the_writer_is_exhausted() {
    let fixture = fixture();
    let epoch = fixture.epoch.parse().expect("fixture epoch");
    let path = storage::testkit::tmp_path("merge-writer-exhausted.db");
    let store = store_at(&path, &fixture.field);
    store
        .merge()
        .manifest()
        .write(&manifest(&fixture.field, epoch, 1))
        .expect("install manifest");
    storage::testkit::merge_writer_record_write(
        &store,
        "issues",
        "row-1",
        &fixture.field,
        epoch,
        actor_bytes(&fixture.entropy.primary_actor),
        Some(u64::MAX),
    )
    .expect("install maximum counter");

    let effect = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "maximum",
            &fixture.entropy.concurrent_actor,
            1,
        ))
        .expect("author maximum counter")
        .expect("maximum effect");
    assert_eq!(
        merge::decode_group(&effect.payload)
            .expect("maximum group")
            .id,
        fixture.expected.maximum_group.id
    );
    assert_record(
        &storage::testkit::merge_writer_record_read(
            &store,
            "issues",
            "row-1",
            &fixture.field,
            epoch,
        )
        .expect("read exhausted writer")
        .expect("exhausted writer"),
        &fixture.expected.writer_record.exhausted,
    );

    let error = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "past-maximum",
            &fixture.entropy.concurrent_actor,
            2,
        ))
        .expect_err("exhausted writer must reject another group");
    assert!(error.to_string().contains(&fixture.expected.errors.counter));
}

#[test]
fn actor_entropy_exhaustion_does_not_create_a_writer() {
    let fixture = fixture();
    storage::testkit::set_merge_actor_draws(vec![
        actor_bytes(&fixture.entropy.zero_actor);
        fixture.entropy.draw_limit
    ]);
    let path = storage::testkit::tmp_path("merge-writer-entropy.db");
    let store = store_at(&path, &fixture.field);

    let error = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "entropy",
            &fixture.entropy.concurrent_actor,
            1,
        ))
        .expect_err("zero entropy draws must fail closed");
    assert!(error.to_string().contains(&fixture.expected.errors.entropy));
    assert!(storage::testkit::merge_writer_record_raw_read(
        &store,
        "issues",
        "row-1",
        &fixture.field,
        0,
    )
    .expect("read absent writer")
    .is_none());
}

#[test]
fn corrupt_writer_checksum_fails_closed_and_preserves_the_bytes() {
    let fixture = fixture();
    install_primary_entropy(&fixture);
    let path = storage::testkit::tmp_path("merge-writer-corrupt.db");
    let store = store_at(&path, &fixture.field);
    store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "before-corruption",
            &fixture.entropy.concurrent_actor,
            1,
        ))
        .expect("create writer")
        .expect("first effect");
    let mut corrupted = storage::testkit::merge_writer_record_raw_read(
        &store,
        "issues",
        "row-1",
        &fixture.field,
        0,
    )
    .expect("read writer bytes")
    .expect("writer bytes");
    *corrupted.last_mut().expect("checksum byte") ^= 1;
    storage::testkit::merge_writer_record_raw_write(
        &store,
        "issues",
        "row-1",
        &fixture.field,
        0,
        &corrupted,
    )
    .expect("corrupt writer checksum");

    let error = store
        .merge()
        .intent()
        .apply(&request(
            &fixture.field,
            "after-corruption",
            &fixture.entropy.concurrent_actor,
            2,
        ))
        .expect_err("corrupt writer must fail closed");
    assert!(error.to_string().contains(&fixture.expected.errors.corrupt));
    assert_eq!(fixture.expected.corruption.state, "failClosed");
    assert!(fixture.expected.corruption.preserves_bytes);
    assert_eq!(
        storage::testkit::merge_writer_record_raw_read(
            &store,
            "issues",
            "row-1",
            &fixture.field,
            0,
        )
        .expect("read preserved writer bytes")
        .expect("preserved writer bytes"),
        corrupted
    );
}
