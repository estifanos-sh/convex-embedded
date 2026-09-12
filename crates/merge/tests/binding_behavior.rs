use std::{cell::RefCell, fs, path::PathBuf, rc::Rc};

use binding::{
    ContainerState, GroupRejectionCode, Lifecycle, PositionKind, ReadSubject, RecoveryCause,
    RecoveryGroup, RecoverySubject, RefusalId, WriterEnvelope, WriterGroup, WriterIdentityStore,
    WriterVisibilityGroup, MAX_CURSOR_BYTES, MAX_PAGE_ITEMS,
};
use protocol_model::{CanonicalValue, ContainerKind, Manifest, Scenario};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[path = "support/binding.rs"]
mod binding;
#[path = "support/binding_reference.rs"]
mod binding_reference;
#[path = "support/protocol.rs"]
mod protocol_model;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    id: String,
    field: String,
    epoch: String,
    path: String,
    container_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    delivery: Option<Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct IncomparableOrder {
    groups: Vec<RecoveryGroup>,
    terminal_ids: Vec<String>,
    expected: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Recovery {
    field: String,
    epoch: String,
    actor: String,
    groups: Vec<RecoveryGroup>,
    transient_cause: RecoveryCause,
    terminal_cause: RecoveryCause,
    terminal_code_samples: Vec<GroupRejectionCode>,
    local_write_cause: RecoveryCause,
    refusal_order: Vec<String>,
    missing_removal: MissingRemoval,
    materialized: Vec<String>,
    incomparable_order: IncomparableOrder,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MissingRemoval {
    idempotent: bool,
    emits_change: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Fixture {
    #[serde(rename = "candidateClaims")]
    _candidate_claims: Vec<String>,
    group_rejection_codes: Vec<GroupRejectionCode>,
    surface: BindingSurface,
    name: String,
    sources: Vec<Source>,
    expected: Value,
    recovery: Recovery,
    position: binding_reference::PositionFixture,
    group_token: binding_reference::GroupTokenFixture,
    identity_token: binding_reference::IdentityTokenFixture,
    list_order: binding_reference::ListOrderFixture,
    page_encoding: binding_reference::PageEncodingFixture,
    change: binding_reference::ChangeFixture,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BindingSurface {
    register: Vec<String>,
    count: Vec<String>,
    set: Vec<String>,
    map: Vec<String>,
    sequence: Vec<String>,
    text: Vec<String>,
    text_mark: Vec<String>,
    tree: Vec<String>,
    position: Vec<String>,
    forbidden_namespaces: Vec<String>,
}

impl BindingSurface {
    fn validate(&self) -> Result<(), String> {
        let exact = self.register == ["assign", "get"]
            && self.count == ["add", "get"]
            && self.set == ["add", "retract", "has", "list"]
            && self.map == ["assign", "retract", "get", "list"]
            && self.sequence == ["insert", "move", "retract", "get", "list"]
            && self.text == ["insert", "retract", "get", "list"]
            && self.text_mark == ["assign", "retract", "get", "list"]
            && self.tree == ["insert", "move", "retract", "get", "list"]
            && self.position == ["capture", "locate"]
            && self.forbidden_namespaces == ["read"];
        if exact {
            Ok(())
        } else {
            Err("binding surface must contain the exact direct method set".to_owned())
        }
    }
}

#[derive(Debug, Deserialize)]
struct LimitsFile {
    limits: std::collections::BTreeMap<String, LimitRule>,
}

#[derive(Debug, Deserialize)]
struct LimitRule {
    maximum: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OperationValue {
    operation_id: String,
    value: CanonicalValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RegisterExpected {
    entry: OperationValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CountExpected {
    value: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SetExpected {
    values: Vec<CanonicalValue>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MapEntry {
    key: String,
    operation_id: String,
    value: CanonicalValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MapExpected {
    entries: Vec<MapEntry>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SequenceEntry {
    id: String,
    position_id: String,
    value: CanonicalValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SequenceExpected {
    entries: Vec<SequenceEntry>,
    captures: Vec<Option<String>>,
    locates: Vec<(String, usize)>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TextRun {
    text: String,
    #[serde(rename = "scalarIds")]
    scalar_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TextScalar {
    id: String,
    value: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TextExpected {
    runs: Vec<TextRun>,
    gets: Vec<TextScalar>,
    absent: String,
    captures: Vec<Option<String>>,
    locates: Vec<(String, usize)>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TextMark {
    key: String,
    operation_id: String,
    value: CanonicalValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MarksExpected {
    scalar_id: String,
    entries: Vec<TextMark>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TreeEntry {
    id: String,
    parent_node_id: Option<String>,
    position_id: String,
    value: CanonicalValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct TreeExpected {
    roots: Vec<TreeEntry>,
    parent: String,
    children: Vec<TreeEntry>,
    captures: Vec<Option<String>>,
    locates: Vec<(String, usize)>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HiddenTreeExpected {
    parent: String,
    children: Vec<TreeEntry>,
    losing_position: String,
    located_index: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CycleTreeExpected {
    parent: String,
    children: Vec<TreeEntry>,
    suppressed_position: String,
    located_index: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ContainerRead {
    id: String,
    kind: ContainerKind,
    state: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ContainerSelector {
    id: String,
    kind: ContainerKind,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ContainerExpected {
    active: ContainerRead,
    dormant: ContainerRead,
    unknown: ContainerSelector,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StrictExpected {
    register: RegisterExpected,
    count: CountExpected,
    set: SetExpected,
    map: MapExpected,
    sequence: SequenceExpected,
    hidden_sequence: SequenceExpected,
    text: TextExpected,
    marks: MarksExpected,
    tree: TreeExpected,
    hidden_tree: HiddenTreeExpected,
    cycle_tree: CycleTreeExpected,
    container: ContainerExpected,
    prefix_container: ContainerExpected,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StrictRecovery {
    field: String,
    epoch: String,
    actor: String,
    groups: Vec<RecoveryGroup>,
    transient_cause: RecoveryCause,
    terminal_cause: RecoveryCause,
    terminal_code_samples: Vec<GroupRejectionCode>,
    local_write_cause: RecoveryCause,
    refusal_order: Vec<String>,
    missing_removal: MissingRemoval,
    materialized: Vec<String>,
    incomparable_order: IncomparableOrder,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StrictFixture {
    candidate_claims: Vec<String>,
    group_rejection_codes: Vec<GroupRejectionCode>,
    surface: BindingSurface,
    name: String,
    sources: Vec<Source>,
    expected: StrictExpected,
    recovery: StrictRecovery,
    position: binding_reference::PositionFixture,
    group_token: binding_reference::GroupTokenFixture,
    identity_token: binding_reference::IdentityTokenFixture,
    list_order: binding_reference::ListOrderFixture,
    page_encoding: binding_reference::PageEncodingFixture,
    change: binding_reference::ChangeFixture,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterGroupExpected {
    id: String,
    operation_id: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterVisibilityExpected {
    id: String,
    operation_id: String,
    target_group_id: String,
    visible: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterIdentityExpected {
    ordinary: WriterGroupExpected,
    visibility: WriterVisibilityExpected,
    concurrent: WriterGroupExpected,
    envelope: WriterEnvelopeExpected,
    maximum_counter: String,
    maximum_group: WriterGroupExpected,
    exhausted_state: String,
    restored_epoch: String,
    restored: WriterGroupExpected,
    writer_record: WriterRecordExpected,
    errors: WriterErrorsExpected,
    copy: WriterCopyExpected,
    eviction: WriterEvictionExpected,
    corruption: WriterCorruptionExpected,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterEntropy {
    zero_actor: String,
    primary_actor: String,
    concurrent_actor: String,
    restored_actor: String,
    draw_limit: usize,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterRecordBytesExpected {
    bytes_hex: String,
    byte_length: usize,
    checksum: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterRecordExpected {
    initial: WriterRecordBytesExpected,
    exhausted: WriterRecordBytesExpected,
    restored: WriterRecordBytesExpected,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterCrashOutcome {
    boundary: String,
    state: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterEnvelopeExpected {
    id: String,
    group_id: String,
    body_hex: String,
    byte_length: usize,
    sha256: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterErrorsExpected {
    exclusive_writer: String,
    foreign_target: String,
    non_prior_target: String,
    identity_conflict: String,
    entropy: String,
    counter: String,
    corrupt: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterCopyExpected {
    identical: String,
    divergent: String,
    locally_detectable: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterEvictionExpected {
    state: String,
    counter: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterCorruptionExpected {
    state: String,
    preserves_bytes: bool,
    unresolved_envelope_state: String,
    preserves_envelope_evidence: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WriterIdentityFixture {
    candidate_claims: Vec<String>,
    name: String,
    field: String,
    epoch: String,
    entropy: WriterEntropy,
    crash_outcomes: Vec<WriterCrashOutcome>,
    expected: WriterIdentityExpected,
}

impl WriterIdentityFixture {
    fn decode_json(bytes: &[u8]) -> Result<Self, String> {
        let fixture: Self = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        fixture.validate()?;
        Ok(fixture)
    }

    #[allow(clippy::too_many_lines)]
    fn validate(&self) -> Result<(), String> {
        if self.candidate_claims
            != [
                "group.actor-counter",
                "group.actor-scoped-visibility",
                "binding.durable-writer",
            ]
        {
            return Err("writer candidateClaims are invalid".to_owned());
        }
        let epoch = canonical_fixture_epoch(&self.epoch)?;
        let restored_epoch = canonical_fixture_epoch(&self.expected.restored_epoch)?;
        if restored_epoch <= epoch {
            return Err("restored epoch must advance as canonical u64".to_owned());
        }
        let is_actor = |actor: &str| {
            actor.len() == 32
                && actor
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        };
        if !is_actor(&self.entropy.zero_actor)
            || !is_actor(&self.entropy.primary_actor)
            || !is_actor(&self.entropy.concurrent_actor)
            || !is_actor(&self.entropy.restored_actor)
            || self.entropy.zero_actor != "0".repeat(32)
            || self.entropy.draw_limit != 16
        {
            return Err("writer entropy contract is invalid".to_owned());
        }
        for group in [
            &self.expected.ordinary,
            &self.expected.concurrent,
            &self.expected.maximum_group,
            &self.expected.restored,
        ] {
            if group.operation_id != format!("{}:0", group.id) {
                return Err("operationId must belong to its group".to_owned());
            }
        }
        if self.expected.visibility.operation_id != format!("{}:0", self.expected.visibility.id) {
            return Err("operationId must belong to its group".to_owned());
        }
        if self.expected.visibility.target_group_id != self.expected.ordinary.id {
            return Err("visibility must target the ordinary group".to_owned());
        }
        let envelope_bytes = decode_fixture_hex(&self.expected.envelope.body_hex)?;
        if self.expected.envelope.group_id != self.expected.ordinary.id
            || self.expected.envelope.body_hex.is_empty()
            || !self.expected.envelope.body_hex.len().is_multiple_of(2)
            || self.expected.envelope.byte_length != self.expected.envelope.body_hex.len() / 2
            || self.expected.envelope.sha256.len() != 64
            || !self
                .expected
                .envelope
                .body_hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            || self.expected.envelope.sha256 != format!("{:x}", Sha256::digest(envelope_bytes))
        {
            return Err("expected envelope is invalid".to_owned());
        }
        if self.expected.maximum_counter != u64::MAX.to_string() {
            return Err("maximumCounter must be u64::MAX".to_owned());
        }
        if self.expected.exhausted_state != "exhausted" {
            return Err("writer record contract is invalid".to_owned());
        }
        for record in [
            &self.expected.writer_record.initial,
            &self.expected.writer_record.exhausted,
            &self.expected.writer_record.restored,
        ] {
            let bytes = decode_fixture_hex(&record.bytes_hex)?;
            if record.byte_length != 25
                || bytes.len() != record.byte_length
                || record.checksum != format!("{:08x}", fixture_crc32(&bytes))
            {
                return Err("writer record bytes are invalid".to_owned());
            }
        }
        let boundaries = [
            ("writerCreate.beforeCommit", "absent"),
            ("writerCreate.afterCommit", "writer"),
            ("counterReserve.beforeCommit", "counterReusable"),
            ("counterReserve.afterCommit", "gap"),
            ("groupPublish.afterGroupWrite", "gapOnly"),
            ("groupPublish.afterEnvelopeWrite", "gapOnly"),
            ("groupPublish.afterCommit", "exactEnvelope"),
        ];
        if self.crash_outcomes.len() != boundaries.len()
            || boundaries.iter().any(|(boundary, state)| {
                self.crash_outcomes
                    .iter()
                    .filter(|outcome| outcome.boundary == *boundary && outcome.state == *state)
                    .count()
                    != 1
            })
        {
            return Err("crashOutcomes must cover every boundary exactly once".to_owned());
        }
        if self.expected.copy.identical != "duplicate"
            || self.expected.copy.divergent != "identityConflict"
            || self.expected.copy.locally_detectable
            || self.expected.eviction.state != "fresh"
            || self.expected.eviction.counter != "0"
            || self.expected.corruption.state != "failClosed"
            || !self.expected.corruption.preserves_bytes
            || self.expected.corruption.unresolved_envelope_state != "failClosed"
            || !self.expected.corruption.preserves_envelope_evidence
        {
            return Err("writer disposition contract is invalid".to_owned());
        }
        Ok(())
    }
}

fn decode_fixture_hex(value: &str) -> Result<Vec<u8>, String> {
    if value.is_empty() {
        return Err("hex bytes are invalid".to_owned());
    }
    merge::bytes::decode_hex(value).map_err(|_| "hex bytes are invalid".to_owned())
}

fn canonical_fixture_epoch(value: &str) -> Result<u64, String> {
    let epoch = value.parse::<u64>().map_err(|error| error.to_string())?;
    if epoch.to_string() != value {
        return Err("epoch must be canonical u64".to_owned());
    }
    Ok(epoch)
}

fn fixture_crc32(bytes: &[u8]) -> u32 {
    let mut checksum = u32::MAX;
    for byte in bytes {
        checksum ^= u32::from(*byte);
        for _ in 0..8 {
            checksum = (checksum >> 1) ^ if checksum & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    checksum ^ u32::MAX
}

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge")
}

fn fixture() -> Fixture {
    serde_json::from_slice(&fs::read(corpus().join("binding/behavior.json")).expect("fixture"))
        .expect("binding fixture decodes")
}

fn strict_fixture() -> StrictFixture {
    serde_json::from_slice(&fs::read(corpus().join("binding/behavior.json")).expect("fixture"))
        .expect("strict binding fixture decodes")
}

fn writer_identity_fixture() -> WriterIdentityFixture {
    WriterIdentityFixture::decode_json(
        &fs::read(corpus().join("binding/writer-identity.json")).expect("writer fixture"),
    )
    .expect("strict writer identity fixture decodes")
}

fn source(fixture: &Fixture, id: &str, handle: usize) -> ReadSubject {
    let source = fixture
        .sources
        .iter()
        .find(|candidate| candidate.id == id)
        .expect("source");
    let scenario = Scenario::decode_json(&fs::read(corpus().join(&source.path)).expect("scenario"))
        .expect("accepted scenario");
    ReadSubject::new(
        handle,
        source.field.clone(),
        source.epoch.clone(),
        scenario,
        source.container_id.clone(),
        source.delivery.clone(),
    )
    .expect("binding source")
}

#[test]
fn fixture_strictly_decodes_and_is_manifest_hashed() {
    let fixture = fixture();
    let strict = strict_fixture();
    let raw_bytes = fs::read(corpus().join("binding/behavior.json")).unwrap();
    let raw: Value = serde_json::from_slice(&raw_bytes).unwrap();
    assert_eq!(serde_json::to_value(&strict).unwrap(), raw);

    let mut invalid = raw.clone();
    invalid["escapeHatch"] = Value::Bool(true);
    assert!(serde_json::from_value::<StrictFixture>(invalid).is_err());
    let mut invalid_source = raw.clone();
    invalid_source["sources"][0]["escapeHatch"] = Value::Bool(true);
    assert!(serde_json::from_value::<StrictFixture>(invalid_source).is_err());
    let mut invalid_expected = raw.clone();
    invalid_expected["expected"]["register"]["entry"]["escapeHatch"] = Value::Bool(true);
    assert!(serde_json::from_value::<StrictFixture>(invalid_expected).is_err());
    let mut invalid_recovery = raw;
    invalid_recovery["recovery"]["groups"][0]["escapeHatch"] = Value::Bool(true);
    assert!(serde_json::from_value::<StrictFixture>(invalid_recovery).is_err());
    let mut invalid_code = serde_json::to_value(&strict).unwrap();
    invalid_code["groupRejectionCodes"][0] = Value::String("futureCode".to_owned());
    assert!(serde_json::from_value::<StrictFixture>(invalid_code).is_err());
    let mut invalid_sample = serde_json::to_value(&strict).unwrap();
    invalid_sample["recovery"]["terminalCodeSamples"][0] = Value::String("futureCode".to_owned());
    assert!(serde_json::from_value::<StrictFixture>(invalid_sample).is_err());

    let manifest = Manifest::decode_json(&fs::read(corpus().join("manifest.json")).unwrap())
        .expect("manifest");
    assert_eq!(manifest.binding.len(), 6);
    assert!(manifest
        .binding
        .iter()
        .any(|entry| entry.path == "binding/behavior.json"));
    fixture.surface.validate().unwrap();
    assert!(!fixture.name.is_empty());
    assert_eq!(
        strict.candidate_claims,
        [
            "binding.bounded-reads",
            "binding.stable-position",
            "binding.identity-provenance",
            "binding.recovery",
            "binding.position-token",
            "binding.group-token",
            "binding.identity-token",
            "binding.deterministic-list-order",
            "binding.materialized-change",
            "binding.direct-observation"
        ]
    );
    assert_eq!(strict.surface.register, ["assign", "get"]);
    assert_eq!(strict.surface.count, ["add", "get"]);
    assert_eq!(strict.surface.set, ["add", "retract", "has", "list"]);
    assert_eq!(strict.surface.map, ["assign", "retract", "get", "list"]);
    assert_eq!(
        strict.surface.sequence,
        ["insert", "move", "retract", "get", "list"]
    );
    assert_eq!(strict.surface.text, ["insert", "retract", "get", "list"]);
    assert_eq!(
        strict.surface.text_mark,
        ["assign", "retract", "get", "list"]
    );
    assert_eq!(
        strict.surface.tree,
        ["insert", "move", "retract", "get", "list"]
    );
    assert_eq!(strict.surface.position, ["capture", "locate"]);
    assert_eq!(strict.surface.forbidden_namespaces, ["read"]);
    let mut read_alias = serde_json::to_value(&strict).unwrap();
    read_alias["surface"]["sequence"]
        .as_array_mut()
        .unwrap()
        .push(Value::String("read".to_owned()));
    let decoded_alias: StrictFixture = serde_json::from_value(read_alias).unwrap();
    assert!(decoded_alias.surface.validate().is_err());
    strict.surface.validate().unwrap();
    assert_eq!(
        strict.group_rejection_codes,
        [
            GroupRejectionCode::IdentityConflict,
            GroupRejectionCode::StaleEpoch,
            GroupRejectionCode::LimitExceeded,
            GroupRejectionCode::DependencyRejected,
            GroupRejectionCode::DependencyExcluded,
            GroupRejectionCode::InvalidGroup,
            GroupRejectionCode::BundleRejected,
        ]
    );
    assert_eq!(fixture.group_rejection_codes, strict.group_rejection_codes);
}

#[test]
fn binding_position_tokens_match_exact_bytes_and_round_trip() {
    let fixture = fixture();
    for vector in &fixture.position.vectors {
        let value =
            binding_reference::position_from_vector(&fixture.position, vector).expect("vector");
        let encoded = binding_reference::encode_position(&value).expect("encode position");
        assert_eq!(
            binding_reference::encode_hex(&encoded),
            vector.bytes_hex,
            "{}",
            vector.name
        );
        assert_eq!(
            binding_reference::decode_position(&encoded).expect("decode position"),
            value
        );
    }
}

#[test]
fn binding_position_semantics_cover_gaps_history_and_ordinal_extension() {
    let fixture = fixture();
    let mut gap_cases = 0_usize;
    for length in &fixture.position.gap_lengths {
        for _gap in 0..=*length {
            gap_cases += 2;
        }
    }
    assert_eq!(gap_cases, 20);
    for anchor in &fixture.position.historical_anchors {
        assert_eq!(
            binding_reference::locate_historical_anchor(
                binding_reference::Affinity::Left,
                anchor.visible_before,
                anchor.emits,
            ),
            anchor.left,
            "{} left",
            anchor.state
        );
        assert_eq!(
            binding_reference::locate_historical_anchor(
                binding_reference::Affinity::Right,
                anchor.visible_before,
                anchor.emits,
            ),
            anchor.right,
            "{} right",
            anchor.state
        );
    }
    let same = &fixture.position.same_token_twice;
    let operation_a = &fixture.position.operation_a;
    let operation_b = &fixture.position.operation_b;
    let left = binding_reference::resolve_same_token_twice(
        binding_reference::Affinity::Left,
        operation_a,
        operation_b,
    );
    let right = binding_reference::resolve_same_token_twice(
        binding_reference::Affinity::Right,
        operation_a,
        operation_b,
    );
    assert_eq!(left, [operation_a, operation_a]);
    assert_eq!(right, [operation_a, operation_b]);
    assert_eq!(same.left_predecessors, ["operationA", "operationA"]);
    assert_eq!(same.right_predecessors, ["operationA", "operationB"]);
    assert_eq!(
        fixture.position.persistence,
        ["checkpoint", "reopen", "futureSuffix"]
    );
    let viewport = &fixture.position.viewport;
    let (indexes, continuation, prefix_items_read) = binding_reference::list_viewport_indexes(
        viewport.visible_length.parse().unwrap(),
        viewport.start_index.parse().unwrap(),
        viewport.page_items,
    )
    .unwrap();
    assert_eq!(
        indexes.iter().map(u64::to_string).collect::<Vec<_>>(),
        viewport.first_page_indexes
    );
    assert_eq!(
        continuation.unwrap().to_string(),
        viewport.continuation_first_index
    );
    assert_eq!(prefix_items_read, viewport.prefix_items_read);
    let large: u64 = viewport.exact_index_above_js_safe.parse().unwrap();
    assert_eq!(
        binding_reference::list_viewport_indexes(large + 1, large, 1)
            .unwrap()
            .0,
        [large]
    );
    assert_eq!(
        viewport.invalid_cases,
        ["staleEpoch", "crossParent", "cursorSelectorMismatch"]
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive malformed-token matrix"
)]
fn binding_position_tokens_fail_closed_for_malformed_and_cross_scope_inputs() {
    let fixture = fixture();
    let root = binding_reference::decode_hex_bytes(&fixture.position.vectors[0].bytes_hex).unwrap();
    let domain_length = 0;
    let container_offset = 32 + 8;
    let mut malformed = std::collections::BTreeMap::new();
    malformed.insert("empty", Vec::new());
    for (name, offset) in [
        ("unknownContainer", container_offset),
        ("unknownKind", container_offset + 1),
        ("unknownAffinity", container_offset + 2),
        ("unknownAnchor", container_offset + 3),
    ] {
        let mut changed = root.clone();
        changed[offset] = 0xff;
        malformed.insert(name, changed);
    }
    let tree = binding_reference::decode_hex_bytes(&fixture.position.vectors[3].bytes_hex).unwrap();
    let mut wrong_parent_tag = tree.clone();
    wrong_parent_tag[container_offset + 26 + 1] = 0xff;
    malformed.insert("unknownParent", wrong_parent_tag);
    let mut trailing = root.clone();
    trailing.push(0);
    malformed.insert("trailingBytes", trailing);
    malformed.insert("oversized", vec![0; 161]);
    let mut old_lineage = Vec::new();
    old_lineage.extend_from_slice(&root[..domain_length]);
    old_lineage.extend_from_slice(&[0, 1, b'x']);
    old_lineage.extend_from_slice(&root[domain_length + 32..]);
    malformed.insert("oldVariableLineage", old_lineage);
    for bytes in malformed.values() {
        assert!(binding_reference::decode_position(bytes).is_err());
    }
    let vector = &fixture.position.vectors[1];
    let value = binding_reference::position_from_vector(&fixture.position, vector).expect("vector");
    assert!(binding_reference::decode_position(&[]).is_err());
    assert!(binding_reference::validate_position_scope(
        &value,
        &[0x22; 32],
        value.epoch,
        &value.container,
        value.kind,
        value.parent,
    )
    .is_err());
    assert!(binding_reference::validate_position_scope(
        &value,
        &value.field_lineage_key,
        value.epoch + 1,
        &value.container,
        value.kind,
        value.parent,
    )
    .is_err());
    assert!(binding_reference::validate_position_scope(
        &value,
        &value.field_lineage_key,
        value.epoch,
        &binding_reference::PositionContainer::Root,
        value.kind,
        value.parent,
    )
    .is_err());
    assert!(binding_reference::validate_position_scope(
        &value,
        &value.field_lineage_key,
        value.epoch,
        &value.container,
        binding_reference::PositionKind::Tree,
        value.parent,
    )
    .is_err());
    assert!(binding_reference::validate_anchor(false, false, None, None).is_err());
    assert!(binding_reference::validate_anchor(true, true, None, None).is_err());
    assert!(binding_reference::validate_anchor(true, false, Some((2, 2)), None).is_err());
    assert!(binding_reference::validate_anchor(
        true,
        false,
        None,
        Some(binding_reference::PositionTreeParentValidity {
            encoded: Some([1; 25]),
            historical: Some([2; 25]),
        })
    )
    .is_err());
    assert!(binding_reference::validate_capture(2, 3, "left").is_err());
    assert!(binding_reference::validate_capture(2, 1, "center").is_err());
    let mut covered: std::collections::BTreeSet<_> = malformed.keys().copied().collect();
    covered.extend([
        "wrongKind",
        "wrongSurface",
        "crossContainer",
        "crossLineage",
        "crossEpoch",
        "unknownAnchorIdentity",
        "collectedAnchor",
        "scalarOutOfRange",
        "wrongTreeParent",
        "invalidCaptureIndex",
        "invalidCaptureAffinity",
    ]);
    assert_eq!(
        covered,
        fixture
            .position
            .invalid_cases
            .iter()
            .map(String::as_str)
            .collect()
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn binding_group_tokens_are_copy_owned_durable_and_scope_checked() {
    let fixture = fixture();
    let group = &fixture.group_token;
    assert_eq!(group.public_properties, ["bytes", "key"]);
    let value = binding_reference::GroupTokenValue {
        field_lineage_key: binding_reference::decode_hex_bytes(&group.field_lineage_key_hex)
            .unwrap()
            .try_into()
            .unwrap(),
        epoch: group.source_epoch.parse().unwrap(),
        raw_group_id: binding_reference::decode_hex_bytes(&group.raw_group_id_hex)
            .unwrap()
            .try_into()
            .unwrap(),
    };
    let returned = binding_reference::encode_group_token(&value).unwrap();
    assert_eq!(
        binding_reference::encode_hex(&returned),
        group.source_bytes_hex
    );
    assert_eq!(
        binding_reference::group_token_key(&returned),
        group.source_key
    );
    let persisted = returned;
    let reopened = binding_reference::decode_group_token(&persisted).unwrap();
    assert_eq!(reopened, value);
    let known = std::collections::BTreeSet::from([value.raw_group_id]);
    binding_reference::validate_group_token(
        &reopened,
        &value.field_lineage_key,
        value.epoch,
        &known,
    )
    .unwrap();

    let other: [u8; 32] = binding_reference::decode_hex_bytes(&group.other_lineage_key_hex)
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(
        binding_reference::validate_group_token(&value, &other, value.epoch, &known).unwrap_err(),
        group.expected.cross_scope
    );
    let forged = binding_reference::GroupTokenValue {
        raw_group_id: binding_reference::decode_hex_bytes(&group.unknown_group_id_hex)
            .unwrap()
            .try_into()
            .unwrap(),
        ..value.clone()
    };
    assert_eq!(
        binding_reference::validate_group_token(
            &forged,
            &value.field_lineage_key,
            value.epoch,
            &known
        )
        .unwrap_err(),
        group.expected.forged
    );
    let restored_epoch = group.restored_epoch.parse().unwrap();
    assert_eq!(
        binding_reference::validate_group_token(
            &value,
            &value.field_lineage_key,
            restored_epoch,
            &known
        )
        .unwrap_err(),
        group.expected.stale_after_restore
    );
    let restored = binding_reference::GroupTokenValue {
        epoch: restored_epoch,
        ..value.clone()
    };
    assert_eq!(
        binding_reference::encode_hex(&binding_reference::encode_group_token(&restored).unwrap()),
        group.restored_bytes_hex
    );
    assert_eq!(
        binding_reference::group_token_key(
            &binding_reference::encode_group_token(&restored).unwrap()
        ),
        group.restored_key
    );
    binding_reference::validate_group_token(
        &restored,
        &restored.field_lineage_key,
        restored.epoch,
        &known,
    )
    .unwrap();
    assert_eq!(
        group
            .restored_uses
            .iter()
            .map(|use_case| use_case.kind.as_str())
            .collect::<Vec<_>>(),
        group
            .restored_identity_kinds
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );
    for use_case in &group.restored_uses {
        let wrapped = binding_reference::wrap_restored_identity(
            restored.field_lineage_key,
            restored.epoch,
            use_case.raw_identity_hex.clone(),
            true,
        )
        .unwrap();
        assert_eq!(wrapped.1, restored_epoch);
        assert_eq!(
            binding_reference::use_restored_identity(
                &wrapped,
                &use_case.kind,
                &use_case.action,
                &restored.field_lineage_key,
                restored.epoch,
                &std::collections::BTreeSet::from([use_case.raw_identity_hex.clone()]),
            )
            .unwrap(),
            use_case.expected
        );
    }
    assert_eq!(group.expected.structured_clone, "accepted");
    assert_eq!(group.expected.reopen, "accepted");
    assert_eq!(group.expected.fresh_read_after_restore, "accepted");
}

#[test]
#[allow(clippy::too_many_lines)]
fn binding_identity_tokens_are_exact_keyed_scoped_and_restorable() {
    let fixture = fixture();
    let identity = &fixture.identity_token;
    assert_eq!(identity.public_properties, ["bytes", "key"]);
    let lineage: [u8; 32] = binding_reference::decode_hex_bytes(&identity.field_lineage_key_hex)
        .unwrap()
        .try_into()
        .unwrap();
    let raw: [u8; 25] = binding_reference::decode_hex_bytes(&identity.raw_identity_hex)
        .unwrap()
        .try_into()
        .unwrap();
    let source_epoch = identity.source_epoch.parse().unwrap();
    let known = std::collections::BTreeSet::from([raw]);
    for vector in &identity.vectors {
        let value = binding_reference::IdentityTokenValue {
            kind: vector.kind,
            field_lineage_key: lineage,
            epoch: source_epoch,
            raw_identity: raw,
        };
        let encoded = binding_reference::encode_identity_token(&value).unwrap();
        assert_eq!(vector.tag, vector.kind as u8 + 1);
        assert_eq!(binding_reference::encode_hex(&encoded), vector.bytes_hex);
        assert_eq!(binding_reference::identity_token_key(&encoded), vector.key);
        assert_eq!(
            binding_reference::decode_identity_token(&encoded).unwrap(),
            value
        );
        binding_reference::validate_identity_token(
            &value,
            &lineage,
            source_epoch,
            vector.kind,
            &known,
        )
        .unwrap();
    }

    let source = binding_reference::decode_identity_token(
        &binding_reference::decode_hex_bytes(&identity.vectors[0].bytes_hex).unwrap(),
    )
    .unwrap();
    let other: [u8; 32] = binding_reference::decode_hex_bytes(&identity.other_lineage_key_hex)
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(
        binding_reference::validate_identity_token(
            &source,
            &other,
            source_epoch,
            binding_reference::IdentityKind::Operation,
            &known,
        )
        .unwrap_err(),
        identity.expected.cross_scope
    );
    assert_eq!(
        binding_reference::validate_identity_token(
            &source,
            &lineage,
            source_epoch,
            binding_reference::IdentityKind::Element,
            &known,
        )
        .unwrap_err(),
        identity.expected.wrong_kind
    );
    let unknown = binding_reference::IdentityTokenValue {
        raw_identity: binding_reference::decode_hex_bytes(&identity.unknown_identity_hex)
            .unwrap()
            .try_into()
            .unwrap(),
        ..source.clone()
    };
    assert_eq!(
        binding_reference::validate_identity_token(
            &unknown,
            &lineage,
            source_epoch,
            binding_reference::IdentityKind::Operation,
            &known,
        )
        .unwrap_err(),
        identity.expected.forged
    );
    let restored_epoch = identity.restored_epoch.parse().unwrap();
    assert_eq!(
        binding_reference::validate_identity_token(
            &source,
            &lineage,
            restored_epoch,
            binding_reference::IdentityKind::Operation,
            &known,
        )
        .unwrap_err(),
        identity.expected.stale_after_restore
    );
    let restored = binding_reference::decode_identity_token(
        &binding_reference::decode_hex_bytes(&identity.restored_operation_bytes_hex).unwrap(),
    )
    .unwrap();
    binding_reference::validate_identity_token(
        &restored,
        &lineage,
        restored_epoch,
        binding_reference::IdentityKind::Operation,
        &known,
    )
    .unwrap();
    let restored_bytes = binding_reference::encode_identity_token(&restored).unwrap();
    assert_eq!(
        binding_reference::identity_token_key(&restored_bytes),
        identity.restored_operation_key
    );
    assert_eq!(
        binding_reference::encode_hex(
            &binding_reference::scalar_identity_bytes(&restored_bytes, identity.scalar_offset)
                .unwrap()
        ),
        identity.scalar_bytes_hex
    );
    assert_eq!(
        binding_reference::scalar_identity_key(&restored_bytes, identity.scalar_offset).unwrap(),
        identity.scalar_key
    );
    for vector in &fixture.position.vectors {
        assert_eq!(
            binding_reference::position_token_key(
                &binding_reference::decode_hex_bytes(&vector.bytes_hex).unwrap()
            ),
            vector.key
        );
    }
}

#[test]
fn binding_unordered_lists_have_canonical_paginated_order() {
    let fixture = fixture();
    let list = &fixture.list_order;
    let actual = binding_reference::derive_list_order_pages(list, None).unwrap();
    assert_eq!(actual.set, list.set.expected_pages);
    assert_eq!(actual.map, list.map.expected_pages);
    assert_eq!(actual.text_mark, list.text_mark.expected_pages);
    assert_ne!(
        binding_reference::derive_list_order_pages(list, Some("javascriptUtf16")).unwrap(),
        actual
    );
    assert_ne!(
        binding_reference::derive_list_order_pages(list, Some("insertionOrder")).unwrap(),
        actual
    );
    assert_eq!(
        binding_reference::validate_list_continuation_selector("set:root", "map:root", None)
            .unwrap_err(),
        "cursorSelectorMismatch"
    );
    binding_reference::validate_list_continuation_selector(
        "set:root",
        "map:root",
        Some("cursorWithoutSelector"),
    )
    .unwrap();
}

#[test]
fn binding_group_tokens_reject_malformed_bytes() {
    let fixture = fixture();
    let valid = binding_reference::decode_hex_bytes(&fixture.group_token.source_bytes_hex).unwrap();
    assert!(binding_reference::decode_group_token(&valid[1..]).is_err());
    let mut zero_actor = valid;
    zero_actor[44..60].fill(0);
    assert!(binding_reference::decode_group_token(&zero_actor).is_err());
}

#[test]
fn binding_encoded_page_bound_is_derived_from_actual_bytes_and_unicode_scalars() {
    let fixture = fixture();
    let page = &fixture.page_encoding;
    assert_eq!(page.maximum_bytes, 262_144);
    assert_eq!(page.maximum_value_bytes, 196_608);
    for test_case in &page.cases {
        assert_eq!(
            binding_reference::build_encoded_read_page(test_case, page.maximum_bytes, None),
            (
                test_case.expected_items,
                test_case.expected_bytes,
                test_case.continuation,
                false,
            ),
            "{}",
            test_case.name
        );
    }
    let one_over = page
        .cases
        .iter()
        .find(|test_case| test_case.name == "oneOver")
        .unwrap();
    let item_only = binding_reference::build_encoded_read_page(
        one_over,
        page.maximum_bytes,
        Some("itemCountOnly"),
    );
    assert!(item_only.1 > page.maximum_bytes);
    let post_write = binding_reference::build_encoded_read_page(
        one_over,
        page.maximum_bytes,
        Some("postWriteOverfull"),
    );
    assert!(post_write.3 && post_write.1 > page.maximum_bytes);
    assert_eq!(page.mutants, ["itemCountOnly", "postWriteOverfull"]);

    let text = &page.text_run;
    let split = binding_reference::split_text_read_page(&text.text, text.page_scalars);
    assert_eq!(split.1, text.expected_scalars);
    assert_eq!(split.2, text.expected_utf8_bytes);
    assert_eq!(split.3, text.continuation);
}

#[test]
fn binding_change_cursors_match_exact_sealed_vectors() {
    let fixture = fixture();
    let change = &fixture.change;
    assert_eq!(
        binding_reference::encode_hex(&Sha256::digest(
            [
                b"convex-embedded/merge/change-lineage\0".as_slice(),
                &u32::try_from(change.field_lineage.len())
                    .unwrap()
                    .to_be_bytes(),
                change.field_lineage.as_bytes(),
            ]
            .concat()
        )),
        change.lineage_hash
    );
    for vector in &change.cursor_vectors {
        let value = binding_reference::cursor_from_vector(vector).expect("cursor vector");
        let encoded = binding_reference::encode_cursor(
            &change.field_lineage,
            &change.replica_id,
            &change.cursor_key,
            &value,
        )
        .expect("encode cursor");
        assert_eq!(encoded, vector.cursor, "{}", vector.name);
        assert_eq!(
            binding_reference::decode_cursor(
                &change.field_lineage,
                &change.replica_id,
                &change.cursor_key,
                &encoded,
            )
            .expect("decode cursor"),
            value
        );
    }
}

#[test]
fn binding_change_cursors_reject_forgery_and_scope_mismatch() {
    let fixture = fixture();
    let change = &fixture.change;
    let valid = &change.cursor_vectors[0].cursor;
    assert!(binding_reference::decode_cursor(
        &change.field_lineage,
        &change.replica_id,
        &change.cursor_key,
        &format!("{valid}="),
    )
    .is_err());
    assert!(binding_reference::decode_cursor(
        &change.field_lineage,
        &"55".repeat(16),
        &change.cursor_key,
        valid,
    )
    .is_err());
    assert!(binding_reference::decode_cursor(
        "another-lineage",
        &change.replica_id,
        &change.cursor_key,
        valid,
    )
    .is_err());
    assert!(binding_reference::decode_cursor(
        &change.field_lineage,
        &change.replica_id,
        &change.cursor_key,
        &"A".repeat(257),
    )
    .is_err());
}

#[test]
fn binding_change_actions_derive_origins_and_all_after_image_families() {
    let fixture = fixture();
    let kinds = binding_reference::change_kinds(&fixture.change.actions);
    assert_eq!(
        kinds,
        [
            "container",
            "count",
            "map",
            "register",
            "reset",
            "sequence",
            "set",
            "text",
            "textMark",
            "tree",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    );
    let changes: Vec<_> = fixture
        .change
        .actions
        .iter()
        .enumerate()
        .flat_map(|(index, action)| {
            binding_reference::derive_changes(action, u64::try_from(index + 1).unwrap())
        })
        .collect();
    let origins: std::collections::BTreeSet<_> = changes
        .iter()
        .filter_map(|change| change.origin["type"].as_str())
        .collect();
    assert_eq!(
        origins,
        ["authoring", "import", "recovery", "restore"].into()
    );
    let text_version: Vec<_> = changes
        .iter()
        .filter(|change| change.version == 9)
        .map(|change| (change.kind.as_str(), change.is_last))
        .collect();
    assert_eq!(text_version, [("text", false), ("textMark", true)]);
    assert!(binding_reference::derive_changes(&fixture.change.actions[1], 2).is_empty());
    assert!(changes.iter().all(|change| !change.owners.is_empty()));
}

#[test]
fn binding_change_limits_are_exact_and_derived() {
    let fixture = fixture();
    let change = &fixture.change;
    let limits: LimitsFile =
        serde_json::from_slice(&fs::read(corpus().join("limits.json")).expect("limits fixture"))
            .expect("limits fixture decodes");
    assert_eq!(
        limits.limits["dynamicContainerOwnerDepth"].maximum,
        serde_json::json!(change.limits.owner_depth),
    );
    for case in &change.owner_depth_cases {
        let actual =
            match binding_reference::derive_owner_path(case.depth, change.limits.owner_depth) {
                Ok(owners) => {
                    assert_eq!(owners.len(), case.depth + 1);
                    "accepted"
                }
                Err(_) => "limitExceeded",
            };
        assert_eq!(actual, case.outcome);
    }
    let actors = &change.item_encoding.actors;
    for case in &change.overflow_cases {
        let items = match (case.count, case.total_bytes) {
            (Some(count), None) => vec![binding_reference::small_change_item(); count],
            (None, Some(total)) => {
                binding_reference::change_items_totaling(total, actors).expect("byte-exact items")
            }
            _ => panic!("overflow case must carry exactly one meter"),
        };
        let bytes =
            binding_reference::measure_change_version(&items, actors).expect("measured version");
        if let Some(count) = case.count {
            assert_eq!(items.len(), count, "{}", case.mode);
            assert!(bytes <= change.limits.version_bytes, "{}", case.mode);
        }
        if let Some(total) = case.total_bytes {
            assert_eq!(bytes, total, "{}", case.mode);
            assert!(items.len() <= change.limits.version_items, "{}", case.mode);
        }
        assert_eq!(
            binding_reference::overflow_disposition(&items, actors, &change.limits)
                .expect("disposition"),
            case.outcome,
            "{}",
            case.mode
        );
    }
    for case in &change.retention_cases {
        let mut versions: Vec<Vec<binding_reference::ChangeItem>> = Vec::new();
        match case.total_bytes {
            None => {
                versions.extend(
                    (0..case.versions).map(|_| vec![binding_reference::small_change_item()]),
                );
            }
            Some(total) => {
                let small = binding_reference::measure_change_version(
                    &[binding_reference::small_change_item()],
                    actors,
                )
                .expect("small item");
                let mut remaining = total;
                for _ in 1..case.versions {
                    versions.push(vec![binding_reference::small_change_item()]);
                    remaining -= small;
                }
                versions.push(
                    binding_reference::change_items_totaling(remaining, actors)
                        .expect("byte-exact tail"),
                );
                let measured: usize = versions
                    .iter()
                    .map(|version| {
                        binding_reference::measure_change_version(version, actors)
                            .expect("measured")
                    })
                    .sum();
                assert_eq!(measured, total, "{}", case.mode);
            }
        }
        assert_eq!(versions.len(), case.versions, "{}", case.mode);
        assert_eq!(
            binding_reference::retention_floor(&versions, actors, &change.limits)
                .expect("floor")
                .to_string(),
            case.floor,
            "{}",
            case.mode
        );
    }
    let dynamic = binding_reference::derive_changes(&change.actions[14], 15);
    assert_eq!(dynamic[0].container["ref"], "alice:8:0");
    assert_eq!(dynamic[0].owners.len(), 3);
    assert_eq!(change.limits.page_items, 64);
    assert_eq!(change.limits.cursor_bytes, 256);
}

#[test]
fn binding_change_items_encode_to_their_golden_bytes() {
    let fixture = fixture();
    let encoding = &fixture.change.item_encoding;
    assert_eq!(
        encoding
            .vectors
            .iter()
            .map(|vector| vector.item.type_name())
            .collect::<Vec<_>>(),
        [
            "reset",
            "register",
            "count",
            "set",
            "map",
            "sequence",
            "text",
            "textMark",
            "tree",
            "container"
        ]
    );
    for vector in &encoding.vectors {
        let bytes = binding_reference::encode_change_item(&vector.item, &encoding.actors)
            .unwrap_or_else(|error| panic!("{} fails to encode: {error}", vector.name));
        assert_eq!(
            binding_reference::encode_hex(&bytes),
            vector.bytes_hex,
            "{}",
            vector.name
        );
        assert_eq!(bytes.len(), vector.byte_length, "{}", vector.name);
        assert_eq!(
            vector.bytes_hex.len(),
            vector.byte_length * 2,
            "{}",
            vector.name
        );
    }
    let astral = encoding
        .vectors
        .iter()
        .find(|vector| vector.name == "text-astral-runs")
        .expect("astral vector");
    let binding_reference::ChangeItem::Text(text) = &astral.item else {
        panic!("astral vector is a text change");
    };
    let run = &text.values[0];
    assert!(run.text.encode_utf16().count() > run.text.chars().count());
    let deep = encoding
        .vectors
        .iter()
        .find(|vector| vector.name == "container-owner-depth-64")
        .expect("deep vector");
    let binding_reference::ChangeItem::Container(container) = &deep.item else {
        panic!("deep vector is a container change");
    };
    assert_eq!(container.owners.len(), 65);
    for vector in [astral, deep] {
        let proxy = serde_json::to_string(&vector.item).expect("proxy JSON");
        assert_ne!(proxy.len(), vector.byte_length);
        assert_ne!(proxy.chars().count(), vector.byte_length);
    }
}

#[test]
fn binding_change_notification_coalesces_after_author_result() {
    let fixture = fixture();
    let mut journal = binding_reference::ChangeJournal::default();
    journal.subscribe();
    let result = journal.author(&fixture.change.actions[0]);
    assert_eq!(result, Some("alice:1"));
    assert_eq!(journal.callbacks, 0);
    journal.author(&fixture.change.actions[2]);
    journal.deliver();
    assert_eq!(journal.callbacks, 1);
    journal.unsubscribe();
    journal.author(&fixture.change.actions[3]);
    journal.deliver();
    assert_eq!(journal.callbacks, 1);
    assert!(fixture.change.author_result_before_callback);
}

#[test]
fn binding_baseline_is_finite_and_lifecycle_resumption_is_registered() {
    let fixture = fixture();
    let baseline = &fixture.change.baseline;
    let mut feed = binding_reference::MvccFeed::new(&fixture.change);
    let mut cache = std::collections::BTreeMap::new();
    let first = feed.list(None, baseline.page_items).expect("first page");
    assert_eq!(feed.list(None, baseline.page_items).unwrap(), first);
    binding_reference::consume_mvcc(&mut cache, &first.page);
    feed.write("0001", Some("updated"));
    feed.write("0002", None);
    feed.write("ff00", Some("new-a"));
    feed.write("ff01", Some("new-b"));
    let mut cursor = first.continue_cursor.clone();
    let mut pages = 1_usize;
    loop {
        let decoded = binding_reference::decode_cursor(
            &fixture.change.field_lineage,
            &fixture.change.replica_id,
            &fixture.change.cursor_key,
            &cursor,
        )
        .expect("cursor");
        if !matches!(
            decoded.phase,
            binding_reference::CursorPhase::Baseline { .. }
        ) {
            break;
        }
        let page = feed
            .list(Some(&cursor), baseline.page_items)
            .expect("baseline page");
        assert_eq!(feed.list(Some(&cursor), baseline.page_items).unwrap(), page);
        binding_reference::consume_mvcc(&mut cache, &page.page);
        cursor = page.continue_cursor;
        pages += 1;
    }
    let suffix = feed
        .list(Some(&cursor), baseline.page_items)
        .expect("suffix page");
    binding_reference::consume_mvcc(&mut cache, &suffix.page);
    assert_eq!(suffix.page.len(), baseline.writes_during_scan);
    assert_eq!(cache, feed.direct());
    assert_eq!(pages, 3);
    let stale = first.continue_cursor;
    feed.trim(8);
    assert_eq!(
        feed.list(Some(&stale), baseline.page_items).unwrap().page[0].kind,
        "reset"
    );
    assert_eq!(
        fixture.change.lifecycle,
        [
            "coalesced",
            "unsubscribed",
            "suspended",
            "reopen",
            "restore"
        ]
    );
}

#[test]
fn durable_writer_identity_fixture_is_strict_and_manifest_hashed() {
    let fixture = writer_identity_fixture();
    let bytes = fs::read(corpus().join("binding/writer-identity.json")).unwrap();
    let raw: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(serde_json::to_value(&fixture).unwrap(), raw);
    let mut actor_escape_hatch = raw.clone();
    actor_escape_hatch["actorId"] = Value::String("caller-selected".to_owned());
    assert!(serde_json::from_value::<WriterIdentityFixture>(actor_escape_hatch).is_err());
    let mut forged_operation = raw.clone();
    forged_operation["expected"]["visibility"]["operationId"] =
        Value::String("forged:1:0".to_owned());
    let forged = serde_json::to_vec(&forged_operation).unwrap();
    assert!(WriterIdentityFixture::decode_json(&forged).is_err());
    let mut duplicate_boundary = raw.clone();
    duplicate_boundary["crashOutcomes"][1]["boundary"] =
        duplicate_boundary["crashOutcomes"][0]["boundary"].clone();
    assert!(
        WriterIdentityFixture::decode_json(&serde_json::to_vec(&duplicate_boundary).unwrap())
            .is_err()
    );
    let mut swapped_state = duplicate_boundary.clone();
    swapped_state["crashOutcomes"][1]["boundary"] =
        Value::String("writerCreate.afterCommit".to_owned());
    swapped_state["crashOutcomes"][0]["state"] = Value::String("writer".to_owned());
    assert!(
        WriterIdentityFixture::decode_json(&serde_json::to_vec(&swapped_state).unwrap()).is_err()
    );
    let mut bad_record_checksum = swapped_state.clone();
    bad_record_checksum["crashOutcomes"][0]["state"] = Value::String("absent".to_owned());
    bad_record_checksum["expected"]["writerRecord"]["initial"]["checksum"] =
        Value::String("00000000".to_owned());
    assert!(
        WriterIdentityFixture::decode_json(&serde_json::to_vec(&bad_record_checksum).unwrap())
            .is_err()
    );
    let mut bad_claims = raw.clone();
    bad_claims["candidateClaims"] = Value::Array(vec![Value::String("future.claim".to_owned())]);
    assert!(WriterIdentityFixture::decode_json(&serde_json::to_vec(&bad_claims).unwrap()).is_err());
    let mut bad_envelope_sha = raw.clone();
    bad_envelope_sha["expected"]["envelope"]["sha256"] = Value::String("0".repeat(64));
    assert!(
        WriterIdentityFixture::decode_json(&serde_json::to_vec(&bad_envelope_sha).unwrap())
            .is_err()
    );
    let mut uppercase_record = raw.clone();
    uppercase_record["expected"]["writerRecord"]["exhausted"]["bytesHex"] = Value::String(
        uppercase_record["expected"]["writerRecord"]["exhausted"]["bytesHex"]
            .as_str()
            .unwrap()
            .to_uppercase(),
    );
    assert!(
        WriterIdentityFixture::decode_json(&serde_json::to_vec(&uppercase_record).unwrap())
            .is_err()
    );
    let mut noncanonical_restore = raw;
    noncanonical_restore["expected"]["restoredEpoch"] = Value::String("08".to_owned());
    assert!(WriterIdentityFixture::decode_json(
        &serde_json::to_vec(&noncanonical_restore).unwrap()
    )
    .is_err());

    let manifest = Manifest::decode_json(&fs::read(corpus().join("manifest.json")).unwrap())
        .expect("manifest");
    assert!(manifest
        .binding
        .iter()
        .any(|entry| entry.path == "binding/writer-identity.json"));
    assert_eq!(
        fixture.candidate_claims,
        [
            "group.actor-counter",
            "group.actor-scoped-visibility",
            "binding.durable-writer"
        ]
    );
    assert!(!fixture.name.is_empty());
}

#[test]
fn durable_writer_reopens_same_actor_and_concurrent_writer_is_actor_isolated() {
    let fixture = writer_identity_fixture();
    let store = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        vec![
            fixture.entropy.zero_actor.clone(),
            fixture.entropy.primary_actor.clone(),
            fixture.entropy.concurrent_actor.clone(),
        ],
    );
    let mut primary = store.open().unwrap();
    assert_eq!(
        store.open_same_writer(&primary).unwrap_err(),
        fixture.expected.errors.exclusive_writer
    );
    let foreign_store = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        vec![fixture.entropy.concurrent_actor.clone()],
    );
    assert_eq!(
        foreign_store.open_same_writer(&primary).unwrap_err(),
        "writer handle belongs to another store"
    );
    let foreign_epoch = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.expected.restored_epoch.clone(),
        vec![fixture.entropy.restored_actor.clone()],
    );
    assert_eq!(
        foreign_epoch.open_same_writer(&primary).unwrap_err(),
        "writer handle belongs to another store"
    );
    let ordinary = primary.author_ordinary().unwrap();
    assert_eq!(
        ordinary,
        WriterGroup {
            id: fixture.expected.ordinary.id.clone(),
            operation_id: fixture.expected.ordinary.operation_id.clone(),
        }
    );
    primary.close();
    assert!(primary.author_ordinary().is_err());

    let reloaded_store = store.reopen().unwrap();
    let mut reopened = reloaded_store.open().unwrap();
    let visibility = reopened
        .group_visibility_assign(&ordinary.id, false)
        .unwrap();
    assert_eq!(
        visibility,
        WriterVisibilityGroup {
            id: fixture.expected.visibility.id,
            operation_id: fixture.expected.visibility.operation_id,
            target_group_id: fixture.expected.visibility.target_group_id,
            visible: fixture.expected.visibility.visible,
        }
    );

    let mut concurrent = reloaded_store.open().unwrap();
    let concurrent_ordinary = concurrent.author_ordinary().unwrap();
    assert_eq!(
        concurrent_ordinary,
        WriterGroup {
            id: fixture.expected.concurrent.id,
            operation_id: fixture.expected.concurrent.operation_id,
        }
    );
    assert_ne!(
        ordinary.id.split(':').next(),
        concurrent_ordinary.id.split(':').next()
    );
    assert_eq!(
        concurrent
            .group_visibility_assign(&ordinary.id, false)
            .unwrap_err(),
        fixture.expected.errors.foreign_target
    );
}

#[test]
fn durable_writer_reacquires_multiple_records_without_a_public_selector() {
    let fixture = writer_identity_fixture();
    let store = WriterIdentityStore::new(
        fixture.field,
        fixture.epoch,
        vec![
            fixture.entropy.primary_actor.clone(),
            fixture.entropy.concurrent_actor.clone(),
        ],
    );
    let mut primary = store.open().unwrap();
    let mut concurrent = store.open().unwrap();
    primary.close();
    concurrent.close();
    let reopened = store.reopen().unwrap();
    let mut reopened_primary = reopened.open().unwrap();
    assert_eq!(
        reopened_primary.author_ordinary().unwrap(),
        WriterGroup {
            id: fixture.expected.ordinary.id,
            operation_id: fixture.expected.ordinary.operation_id,
        }
    );
    let mut reopened_concurrent = reopened.open().unwrap();
    assert_eq!(
        reopened_concurrent.author_ordinary().unwrap(),
        WriterGroup {
            id: fixture.expected.concurrent.id,
            operation_id: fixture.expected.concurrent.operation_id,
        }
    );
}

#[test]
fn durable_writer_crash_boundaries_preserve_reservations_and_exact_outbox() {
    let fixture = writer_identity_fixture();
    for outcome in &fixture.crash_outcomes {
        let store = WriterIdentityStore::new(
            fixture.field.clone(),
            fixture.epoch.clone(),
            vec![fixture.entropy.primary_actor.clone()],
        );
        let reopened = store
            .crash_at(
                &outcome.boundary,
                WriterEnvelope {
                    id: fixture.expected.envelope.id.clone(),
                    group_id: fixture.expected.envelope.group_id.clone(),
                    body_hex: fixture.expected.envelope.body_hex.clone(),
                    byte_length: fixture.expected.envelope.byte_length,
                    sha256: fixture.expected.envelope.sha256.clone(),
                },
            )
            .unwrap();
        let snapshot = reopened.snapshot();
        match outcome.state.as_str() {
            "absent" => {
                assert_eq!(snapshot.writers, 0);
                assert_eq!(snapshot.next_counter, None);
                assert!(snapshot.writer_records.is_empty());
                assert!(snapshot.group_ids.is_empty());
                assert!(snapshot.envelopes.is_empty());
            }
            "writer" | "counterReusable" => {
                assert_eq!(snapshot.writers, 1);
                assert_eq!(snapshot.next_counter.as_deref(), Some("0"));
                assert_eq!(
                    snapshot.writer_records[0].bytes_hex,
                    fixture.expected.writer_record.initial.bytes_hex
                );
                assert!(snapshot.group_ids.is_empty());
                assert!(snapshot.envelopes.is_empty());
            }
            "gap" | "gapOnly" => {
                assert_eq!(snapshot.writers, 1);
                assert_eq!(snapshot.next_counter.as_deref(), Some("1"));
                assert!(snapshot.group_ids.is_empty());
                assert!(snapshot.envelopes.is_empty());
            }
            "exactEnvelope" => {
                assert_eq!(snapshot.writers, 1);
                assert_eq!(snapshot.next_counter.as_deref(), Some("1"));
                assert_eq!(snapshot.group_ids.len(), 1);
                assert_eq!(snapshot.group_ids[0], fixture.expected.envelope.group_id);
                assert_eq!(
                    snapshot.envelopes,
                    [WriterEnvelope {
                        id: fixture.expected.envelope.id.clone(),
                        group_id: fixture.expected.envelope.group_id.clone(),
                        body_hex: fixture.expected.envelope.body_hex.clone(),
                        byte_length: fixture.expected.envelope.byte_length,
                        sha256: fixture.expected.envelope.sha256.clone(),
                    }]
                );
            }
            other => panic!("unexpected crash state {other}"),
        }
    }
    let invalid = WriterIdentityStore::new(
        fixture.field,
        fixture.epoch,
        vec![fixture.entropy.primary_actor],
    );
    assert_eq!(
        invalid
            .crash_at(
                "unknown.boundary",
                WriterEnvelope {
                    id: fixture.expected.envelope.id,
                    group_id: fixture.expected.envelope.group_id,
                    body_hex: fixture.expected.envelope.body_hex,
                    byte_length: fixture.expected.envelope.byte_length,
                    sha256: fixture.expected.envelope.sha256,
                },
            )
            .unwrap_err(),
        "unknown writer crash boundary"
    );
}

#[test]
#[allow(clippy::too_many_lines)]
fn durable_writer_fails_closed_on_entropy_exhaustion_copying_and_corruption() {
    let fixture = writer_identity_fixture();
    let malformed_entropy = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        vec![
            "not-an-actor".to_owned(),
            fixture.entropy.primary_actor.clone(),
        ],
    );
    assert_eq!(
        malformed_entropy.open().unwrap_err(),
        fixture.expected.errors.entropy
    );
    let mut last_allowed_draws =
        vec![fixture.entropy.zero_actor.clone(); fixture.entropy.draw_limit - 1];
    last_allowed_draws.push(fixture.entropy.primary_actor.clone());
    let last_allowed_entropy = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        last_allowed_draws,
    );
    assert_eq!(
        last_allowed_entropy
            .open()
            .unwrap()
            .author_ordinary()
            .unwrap(),
        WriterGroup {
            id: fixture.expected.ordinary.id.clone(),
            operation_id: fixture.expected.ordinary.operation_id.clone(),
        }
    );
    let zero_entropy = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        vec![fixture.entropy.zero_actor.clone(); fixture.entropy.draw_limit],
    );
    assert_eq!(
        zero_entropy.open().unwrap_err(),
        fixture.expected.errors.entropy
    );

    let exhausted = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        vec![fixture.entropy.primary_actor.clone()],
    );
    let mut maximum = exhausted.open().unwrap();
    exhausted.set_counter_for_test(&maximum, u64::MAX);
    assert_eq!(
        maximum.author_ordinary().unwrap(),
        WriterGroup {
            id: fixture.expected.maximum_group.id.clone(),
            operation_id: fixture.expected.maximum_group.operation_id.clone(),
        }
    );
    assert_eq!(
        maximum.author_ordinary().unwrap_err(),
        fixture.expected.errors.counter
    );
    let exhausted_snapshot = exhausted.snapshot();
    assert_eq!(
        exhausted_snapshot.next_counter.as_deref(),
        Some(fixture.expected.exhausted_state.as_str())
    );
    assert_eq!(
        exhausted_snapshot.writer_records[0].bytes_hex,
        fixture.expected.writer_record.exhausted.bytes_hex
    );
    maximum.close();
    assert_eq!(
        exhausted
            .reopen()
            .unwrap()
            .open()
            .unwrap()
            .author_ordinary()
            .unwrap_err(),
        fixture.expected.errors.counter
    );
    let restored = exhausted
        .restore(
            fixture.expected.restored_epoch.clone(),
            vec![fixture.entropy.restored_actor.clone()],
        )
        .unwrap();
    assert_eq!(restored.epoch(), fixture.expected.restored_epoch);
    let mut restored_writer = restored.open().unwrap();
    assert_eq!(
        restored.snapshot().writer_records[0].bytes_hex,
        fixture.expected.writer_record.restored.bytes_hex
    );
    assert_eq!(
        restored_writer.author_ordinary().unwrap(),
        WriterGroup {
            id: fixture.expected.restored.id.clone(),
            operation_id: fixture.expected.restored.operation_id.clone(),
        }
    );
    assert_eq!(
        exhausted
            .restore(
                "08".to_owned(),
                vec![fixture.entropy.restored_actor.clone()]
            )
            .unwrap_err(),
        "writer epoch must be canonical u64"
    );
    assert_eq!(
        exhausted
            .restore("6".to_owned(), vec![fixture.entropy.restored_actor.clone()])
            .unwrap_err(),
        "restore epoch must advance as canonical u64"
    );

    let original = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        vec![fixture.entropy.primary_actor.clone()],
    );
    original.open().unwrap().close();
    let left = original.reopen().unwrap();
    let right = original.reopen().unwrap();
    let mut left_handle = left.open().unwrap();
    let mut right_handle = right.open().unwrap();
    let right_group = right_handle.author_ordinary_with_body("00").unwrap();
    assert_eq!(left.accept_external(&right_group, "00"), "accepted");
    assert_eq!(
        left_handle.author_ordinary_with_body("ff").unwrap_err(),
        fixture.expected.errors.identity_conflict
    );
    assert_eq!(
        left.accept_external(&right_group, "00"),
        fixture.expected.copy.identical
    );
    assert_eq!(
        left.accept_external(&right_group, "ff"),
        fixture.expected.copy.divergent
    );
    assert!(!fixture.expected.copy.locally_detectable);

    let causal = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        vec![fixture.entropy.primary_actor.clone()],
    );
    let mut causal_writer = causal.open().unwrap();
    causal_writer.author_ordinary().unwrap();
    for counter in [1_u64, 2] {
        let target = WriterGroup {
            id: format!("{}:{counter}", fixture.entropy.primary_actor),
            operation_id: format!("{}:{counter}:0", fixture.entropy.primary_actor),
        };
        assert_eq!(causal.accept_external(&target, "00"), "accepted");
        assert_eq!(
            causal_writer
                .group_visibility_assign(&target.id, false)
                .unwrap_err(),
            fixture.expected.errors.non_prior_target
        );
    }

    let before_corruption = original.snapshot();
    original.corrupt_for_test();
    let injected_corruption = original.snapshot();
    assert_eq!(
        original.reopen().unwrap_err(),
        fixture.expected.errors.corrupt
    );
    let after_corruption = original.snapshot();
    assert_eq!(after_corruption, injected_corruption);
    assert_ne!(
        after_corruption.writer_records[0].bytes_hex,
        before_corruption.writer_records[0].bytes_hex
    );
    assert_eq!(
        after_corruption.writer_records[0].checksum,
        before_corruption.writer_records[0].checksum
    );
    let invalid_state = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        vec![fixture.entropy.primary_actor.clone()],
    );
    invalid_state.open().unwrap().close();
    invalid_state.corrupt_state_tag_for_test();
    let injected_version = invalid_state.snapshot();
    assert_eq!(
        invalid_state.reopen().unwrap_err(),
        fixture.expected.errors.corrupt
    );
    assert_eq!(invalid_state.snapshot(), injected_version);
    assert_eq!(
        invalid_state.snapshot().writer_records[0]
            .bytes_hex
            .get(32..34),
        Some("02")
    );

    let unresolved = WriterIdentityStore::new(
        fixture.field.clone(),
        fixture.epoch.clone(),
        vec![fixture.entropy.primary_actor.clone()],
    )
    .crash_at(
        "groupPublish.afterCommit",
        WriterEnvelope {
            id: fixture.expected.envelope.id.clone(),
            group_id: fixture.expected.envelope.group_id.clone(),
            body_hex: fixture.expected.envelope.body_hex.clone(),
            byte_length: fixture.expected.envelope.byte_length,
            sha256: fixture.expected.envelope.sha256.clone(),
        },
    )
    .unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest([0_u8, 255_u8])),
        fixture.expected.envelope.sha256
    );
    unresolved.lose_writer_record_for_test().unwrap();
    assert_eq!(
        unresolved.reopen().unwrap_err(),
        fixture.expected.errors.corrupt
    );
    let unresolved_snapshot = unresolved.snapshot();
    assert_eq!(unresolved_snapshot.writers, 0);
    assert_eq!(
        unresolved_snapshot.envelopes,
        [WriterEnvelope {
            id: fixture.expected.envelope.id.clone(),
            group_id: fixture.expected.envelope.group_id.clone(),
            body_hex: fixture.expected.envelope.body_hex.clone(),
            byte_length: fixture.expected.envelope.byte_length,
            sha256: fixture.expected.envelope.sha256.clone(),
        }]
    );

    let evicted = original.evict(vec![fixture.entropy.concurrent_actor.clone()]);
    assert_eq!(
        evicted.open().unwrap().author_ordinary().unwrap().id,
        format!("{}:0", fixture.entropy.concurrent_actor)
    );
}

#[test]
fn fixture_names_exact_read_shapes() {
    let strict = strict_fixture();
    assert_eq!(
        strict
            .sources
            .iter()
            .map(|source| source.id.as_str())
            .collect::<Vec<_>>(),
        [
            "register",
            "count",
            "set",
            "map",
            "sequence",
            "sequence-peer",
            "hidden-sequence",
            "text",
            "marks",
            "tree",
            "hidden-tree",
            "container",
            "cycle-tree",
            "prefix-container"
        ]
    );
    assert_eq!(
        strict.sources[6].delivery.as_deref(),
        Some(
            [
                "alice:1".to_owned(),
                "bob:1".to_owned(),
                "alice:2".to_owned()
            ]
            .as_slice()
        )
    );
    // Only the two sources that deliberately read a partial delivery carry one, and both name a
    // prefix their fixture declares, which is what makes their materialized state differ from the
    // whole scenario's.
    assert_eq!(
        strict
            .sources
            .iter()
            .filter(|source| source.delivery.is_some())
            .map(|source| source.id.as_str())
            .collect::<Vec<_>>(),
        ["hidden-sequence", "prefix-container"]
    );

    assert_eq!(strict.expected.register.entry.operation_id, "bob:1:0");
    assert_eq!(strict.expected.count.value, "1");
    assert_eq!(strict.expected.set.values.len(), 1);
    assert_eq!(strict.expected.map.entries[0].operation_id, "bob:1:0");
    assert_eq!(strict.expected.sequence.entries[0].position_id, "alice:2:0");
    assert!(strict.expected.hidden_sequence.entries.is_empty());
    assert_eq!(
        strict.expected.text.runs[0].scalar_ids,
        ["alice:1:0/0", "alice:1:0/2"]
    );
    assert_eq!(strict.expected.text.gets.len(), 2);
    assert_eq!(strict.expected.text.absent, "alice:1:0/1");
    assert_eq!(strict.expected.marks.scalar_id, "alice:1:0/0");
    assert_eq!(strict.expected.marks.entries[0].operation_id, "alice:2:1");
    assert_eq!(strict.expected.tree.roots[0].position_id, "alice:3:0");
    assert_eq!(
        strict.expected.tree.children[0].parent_node_id.as_deref(),
        Some("alice:1:0")
    );
    assert_eq!(strict.expected.hidden_tree.losing_position, "seed:1:2");
    assert_eq!(strict.expected.container.active.state, "active");
    assert_eq!(strict.expected.container.dormant.state, "dormant");
    assert_eq!(strict.expected.container.unknown.id, "ghost:1:0");
}

#[test]
fn fixture_names_recovery_and_accepted_sources() {
    let fixture = fixture();
    let strict = strict_fixture();
    assert_eq!(fixture.recovery.actor, "local");
    assert_eq!(fixture.recovery.field, "recovery-field");
    assert_eq!(fixture.recovery.epoch, "9");
    assert!(fixture.recovery.missing_removal.idempotent);
    assert!(!fixture.recovery.missing_removal.emits_change);
    assert_eq!(strict.recovery.groups.len(), 4);
    assert_eq!(strict.recovery.groups[2].dependencies, ["local:2"]);
    assert_eq!(strict.recovery.groups[2].bytes, "BwgJ");
    assert_eq!(strict.recovery.groups[2].value, "C");
    assert_eq!(
        strict.recovery.transient_cause.code.as_deref(),
        Some("EMBEDDED_REPLICATION")
    );
    assert_eq!(
        strict.recovery.terminal_cause.code.as_deref(),
        Some("APPLICATION_REFUSED")
    );
    assert_eq!(strict.recovery.local_write_cause.code, None);
    assert_eq!(
        strict.recovery.terminal_code_samples,
        [
            GroupRejectionCode::LimitExceeded,
            GroupRejectionCode::InvalidGroup,
            GroupRejectionCode::StaleEpoch,
        ]
    );
    assert_eq!(
        strict.recovery.local_write_cause.message,
        "local commit failed"
    );
    assert_eq!(
        strict.recovery.refusal_order,
        ["local:3", "local:2", "local:1"]
    );
    assert!(strict.recovery.missing_removal.idempotent);
    assert!(!strict.recovery.missing_removal.emits_change);
    assert_eq!(strict.recovery.materialized, ["A", "B", "C", "D"]);
    for source in &fixture.sources {
        let scenario = Scenario::decode_json(
            &fs::read(corpus().join(&source.path)).expect("accepted scenario file"),
        )
        .expect("accepted scenario");
        assert_eq!(scenario.epoch, source.epoch);
        assert_eq!(scenario.containers[0].id, source.container_id);
        assert_ne!(scenario.expected, Value::Null);
    }
}

#[test]
fn scalar_collection_and_container_reads_match_shapes() {
    let fixture = fixture();
    let expected = strict_fixture().expected;

    let register = source(&fixture, "register", 20);
    assert_eq!(
        register.register_get().unwrap(),
        Some(binding::RegisterEntry {
            operation_id: expected.register.entry.operation_id,
            value: expected.register.entry.value,
        })
    );
    assert_eq!(
        source(&fixture, "count", 21).count_get().unwrap(),
        expected.count.value
    );

    let mut set = source(&fixture, "set", 22);
    assert_eq!(set.set_page(8, None).unwrap().page, expected.set.values);
    let set_value = set.set_page(8, None).unwrap().page[0].clone();
    assert!(set.set_has(&set_value).unwrap());

    let mut map = source(&fixture, "map", 23);
    let expected_map = expected
        .map
        .entries
        .into_iter()
        .map(|entry| binding::MapEntry {
            key: entry.key,
            operation_id: entry.operation_id,
            value: entry.value,
        })
        .collect::<Vec<_>>();
    assert_eq!(map.map_page(8, None).unwrap().page, expected_map);
    assert_eq!(map.map_get("color").unwrap(), expected_map.first().cloned());
    assert_eq!(map.map_get("absent").unwrap(), None);

    let container = source(&fixture, "container", 24);
    assert_eq!(
        container
            .container_get(
                &expected.container.active.id,
                expected.container.active.kind
            )
            .unwrap(),
        Some(binding::ContainerRead {
            id: expected.container.active.id,
            kind: expected.container.active.kind,
            state: ContainerState::Active,
        })
    );
    assert_eq!(
        container
            .container_get(
                &expected.container.dormant.id,
                expected.container.dormant.kind
            )
            .unwrap(),
        Some(binding::ContainerRead {
            id: expected.container.dormant.id,
            kind: expected.container.dormant.kind,
            state: ContainerState::Dormant,
        })
    );
    assert_eq!(
        container
            .container_get(
                &expected.container.unknown.id,
                expected.container.unknown.kind
            )
            .unwrap(),
        None
    );
}

/// A source pinned to a partial delivery must read the state that delivery produces, not the whole
/// scenario's. Both containers exist under either reading, so nothing but the materialized state
/// separates them, and the two sources' active and dormant ids are exact inverses.
#[test]
fn a_source_at_a_prefix_delivery_reads_that_prefix_state() {
    let fixture = fixture();
    let expected = strict_fixture().expected;
    assert_eq!(
        expected.prefix_container.active.id,
        expected.container.dormant.id
    );
    assert_eq!(
        expected.prefix_container.dormant.id,
        expected.container.active.id
    );
    let at_prefix = source(&fixture, "prefix-container", 25);
    assert_eq!(
        at_prefix
            .container_get(
                &expected.prefix_container.active.id,
                expected.prefix_container.active.kind
            )
            .unwrap(),
        Some(binding::ContainerRead {
            id: expected.prefix_container.active.id,
            kind: expected.prefix_container.active.kind,
            state: ContainerState::Active,
        })
    );
    assert_eq!(
        at_prefix
            .container_get(
                &expected.prefix_container.dormant.id,
                expected.prefix_container.dormant.kind
            )
            .unwrap(),
        Some(binding::ContainerRead {
            id: expected.prefix_container.dormant.id,
            kind: expected.prefix_container.dormant.kind,
            state: ContainerState::Dormant,
        })
    );
}

#[test]
fn sequence_reads_and_historical_anchors_match_fixture() {
    let fixture = fixture();
    let strict = strict_fixture();
    let mut subject = source(&fixture, "sequence", 1);
    let expected = &strict.expected.sequence;
    let expected_entries = expected
        .entries
        .iter()
        .map(|entry| binding::SequenceEntry {
            id: entry.id.clone(),
            position_id: entry.position_id.clone(),
            value: entry.value.clone(),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        subject.sequence_page(1, None).unwrap().page,
        expected_entries
    );
    assert_eq!(
        subject.sequence_get(&expected_entries[0].id).unwrap(),
        expected_entries.first().cloned()
    );
    assert_eq!(subject.sequence_get("ghost:1:0").unwrap(), None);
    for (index, value) in expected.captures.iter().enumerate() {
        assert_eq!(
            subject.sequence_capture(index).unwrap().id.as_deref(),
            value.as_deref()
        );
    }
    for (id, index) in &expected.locates {
        let position = subject.position(PositionKind::Sequence, Some(id.to_owned()), None);
        assert_eq!(subject.sequence_locate(&position).unwrap(), *index);
    }

    let mut hidden = source(&fixture, "hidden-sequence", 11);
    assert_eq!(
        hidden.sequence_page(8, None).unwrap().page,
        Vec::<binding::SequenceEntry>::new()
    );
    for (id, index) in &strict.expected.hidden_sequence.locates {
        let position = hidden.position(PositionKind::Sequence, Some(id.clone()), None);
        assert_eq!(hidden.sequence_locate(&position).unwrap(), *index);
    }
}

#[test]
fn text_counts_unicode_scalars_and_keeps_retracted_anchor() {
    let fixture = fixture();
    let strict = strict_fixture();
    let mut subject = source(&fixture, "text", 2);
    let expected = &strict.expected.text;
    assert_eq!(
        subject.text_page(2, None).unwrap().page,
        expected
            .runs
            .iter()
            .map(|run| binding::TextRun {
                text: run.text.clone(),
                scalar_ids: run.scalar_ids.clone(),
            })
            .collect::<Vec<_>>()
    );
    assert_eq!(expected.runs[0].text.chars().count(), 2);
    for get in &expected.gets {
        assert_eq!(
            subject.text_get(&get.id).unwrap(),
            Some(binding::TextScalarEntry {
                id: get.id.clone(),
                value: get.value.clone(),
            })
        );
    }
    assert_eq!(subject.text_get(&expected.absent).unwrap(), None);
    for (index, value) in expected.captures.iter().enumerate() {
        assert_eq!(
            subject.text_capture(index).unwrap().id.as_deref(),
            value.as_deref()
        );
    }
    for (id, index) in &expected.locates {
        let position = subject.position(PositionKind::Text, Some(id.to_owned()), None);
        assert_eq!(subject.text_locate(&position).unwrap(), *index);
    }

    let marks = &strict.expected.marks;
    let mut mark_subject = source(&fixture, "marks", 12);
    let expected_marks = marks
        .entries
        .iter()
        .map(|entry| binding::TextMark {
            key: entry.key.clone(),
            operation_id: entry.operation_id.clone(),
            value: entry.value.clone(),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        mark_subject
            .text_mark_page(&marks.scalar_id, 8, None)
            .unwrap()
            .page,
        expected_marks
    );
    assert_eq!(
        mark_subject
            .text_mark_get(&marks.scalar_id, &marks.entries[0].key)
            .unwrap(),
        expected_marks.first().cloned()
    );
}

#[test]
fn tree_locates_losing_placements_under_historical_and_hidden_parents() {
    let fixture = fixture();
    let strict = strict_fixture();
    let expected = &strict.expected.tree;
    let parent = expected.parent.as_str();
    let mut subject = source(&fixture, "tree", 3);
    let roots = expected
        .roots
        .iter()
        .map(|entry| binding::TreeEntry {
            id: entry.id.clone(),
            parent_node_id: entry.parent_node_id.clone(),
            position_id: entry.position_id.clone(),
            value: entry.value.clone(),
        })
        .collect::<Vec<_>>();
    assert_eq!(subject.tree_page(None, 8, None).unwrap().page, roots);
    let children = expected
        .children
        .iter()
        .map(|entry| binding::TreeEntry {
            id: entry.id.clone(),
            parent_node_id: entry.parent_node_id.clone(),
            position_id: entry.position_id.clone(),
            value: entry.value.clone(),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        subject.tree_page(Some(parent), 8, None).unwrap().page,
        children
    );
    for entry in roots.iter().chain(&children) {
        assert_eq!(subject.tree_get(&entry.id).unwrap(), Some(entry.clone()));
    }
    for (index, value) in expected.captures.iter().enumerate() {
        assert_eq!(
            subject
                .tree_capture(Some(parent), index)
                .unwrap()
                .id
                .as_deref(),
            value.as_deref()
        );
    }
    for (id, index) in &expected.locates {
        let position = subject.position(
            PositionKind::Tree,
            Some(id.clone()),
            Some(parent.to_owned()),
        );
        assert_eq!(
            subject.tree_locate(&position).unwrap(),
            (Some(parent.to_owned()), *index)
        );
    }
    let hidden_expected = &strict.expected.hidden_tree;
    let hidden_parent = hidden_expected.parent.as_str();
    let mut hidden = source(&fixture, "hidden-tree", 4);
    assert!(hidden
        .tree_page(Some(hidden_parent), 8, None)
        .unwrap()
        .page
        .is_empty());
    let position = hidden.position(
        PositionKind::Tree,
        Some(hidden_expected.losing_position.clone()),
        Some(hidden_parent.to_owned()),
    );
    assert_eq!(
        hidden.tree_locate(&position).unwrap(),
        (
            Some(hidden_parent.to_owned()),
            hidden_expected.located_index
        )
    );

    // A placement this subject's own selection calls the winner, under a parent the engine's
    // cycle break moved it away from: locatable at its historical rank, contributing no visible
    // item. Without that reconciliation a locate degrades into a naive placement count.
    let cycle_expected = &strict.expected.cycle_tree;
    let cycle_parent = cycle_expected.parent.as_str();
    let mut cycle = source(&fixture, "cycle-tree", 4);
    assert!(cycle
        .tree_page(Some(cycle_parent), 8, None)
        .unwrap()
        .page
        .is_empty());
    let position = cycle.position(
        PositionKind::Tree,
        Some(cycle_expected.suppressed_position.clone()),
        Some(cycle_parent.to_owned()),
    );
    assert_eq!(
        cycle.tree_locate(&position).unwrap(),
        (Some(cycle_parent.to_owned()), cycle_expected.located_index)
    );
}

#[test]
fn cursor_limits_scope_snapshot_and_reopen_are_bounded() {
    let fixture = fixture();
    let mut subject = source(&fixture, "tree", 5);
    assert!(subject.tree_page(None, MAX_PAGE_ITEMS + 1, None).is_err());
    assert!(subject.tree_page(None, MAX_PAGE_ITEMS, None).is_ok());
    assert!(subject
        .tree_page(None, 1, Some(&"😀".repeat(64)))
        .unwrap_err()
        .contains("scope"));
    assert!(subject
        .tree_page(None, 1, Some(&"😀".repeat(65)))
        .unwrap_err()
        .contains(&MAX_CURSOR_BYTES.to_string()));
    let first = subject.tree_page(None, 1, None).unwrap();
    assert!(first.continue_cursor.len() <= MAX_CURSOR_BYTES);
    let parent = fixture.expected["tree"]["parent"].as_str().unwrap();
    assert!(subject
        .tree_page(Some(parent), 1, Some(&first.continue_cursor))
        .unwrap_err()
        .contains("scope"));
    let mut reopened = subject.reopen(6).unwrap();
    assert!(reopened
        .tree_page(None, 1, Some(&first.continue_cursor))
        .unwrap_err()
        .contains("scope"));
    subject.invalidate().unwrap();
    assert!(subject
        .tree_page(None, 1, Some(&first.continue_cursor))
        .unwrap_err()
        .contains("stale"));
}

#[test]
fn identity_provenance_reopen_and_close_are_runtime_checked() {
    let fixture = fixture();
    let mut subject = source(&fixture, "sequence", 7);
    let peer = source(&fixture, "sequence-peer", 8);
    let valid = subject.position(PositionKind::Sequence, Some("alice:2:0".to_owned()), None);
    assert!(peer.sequence_locate(&valid).is_err());
    for invalid in [
        binding::Position {
            epoch: "2".to_owned(),
            ..valid.clone()
        },
        binding::Position {
            container_id: "other".to_owned(),
            ..valid.clone()
        },
        binding::Position {
            kind: PositionKind::Text,
            ..valid.clone()
        },
    ] {
        assert!(subject.sequence_locate(&invalid).is_err());
    }
    let mut reopened = subject.reopen(9).unwrap();
    assert_eq!(
        reopened.sequence_page(8, None).unwrap().page,
        subject.sequence_page(8, None).unwrap().page
    );
    subject.close();
    assert!(subject.sequence_page(1, None).is_err());
    assert!(subject.sequence_capture(0).is_err());
    assert!(subject.reopen(10).is_err());
}

#[test]
fn listeners_see_committed_state_and_exceptions_are_isolated() {
    let fixture = fixture();
    let mut subject = RecoverySubject::new(
        fixture.recovery.field.clone(),
        fixture.recovery.epoch.clone(),
    );
    let values = Rc::new(RefCell::new(0));
    let value_trace = Rc::clone(&values);
    let value_subscription = subject
        .subscribe_value(move || {
            *value_trace.borrow_mut() += 1;
            panic!("listener");
        })
        .unwrap();
    let statuses = Rc::new(RefCell::new(Vec::new()));
    let status_trace = Rc::clone(&statuses);
    let status_subscription = subject.subscribe_status(move |status| {
        status_trace.borrow_mut().push(status.clone());
        panic!("listener");
    });
    assert_eq!(
        statuses.borrow().as_slice(),
        &[binding::Status {
            lifecycle: Lifecycle::Ready,
            dirty: false,
            error: None,
            refused: 0,
        }]
    );
    assert!(subject.author(fixture.recovery.groups[0].clone()).is_ok());
    assert_eq!(*values.borrow(), 1);
    assert!(statuses.borrow().last().unwrap().dirty);
    subject.unsubscribe_value(value_subscription);
    subject.unsubscribe_status(status_subscription);
    subject.unsubscribe_value(value_subscription);
    subject.unsubscribe_status(status_subscription);
    assert!(subject.author(fixture.recovery.groups[1].clone()).is_ok());
    assert_eq!(*values.borrow(), 1);
    assert_eq!(statuses.borrow().len(), 2);
}

#[test]
fn transient_reopen_exact_reoffer_and_local_flush_retry_preserve_status() {
    let fixture = fixture();
    let mut subject = RecoverySubject::new(
        fixture.recovery.field.clone(),
        fixture.recovery.epoch.clone(),
    );
    subject.author(fixture.recovery.groups[0].clone()).unwrap();
    let fence = subject.flush_fence().unwrap();
    subject.author(fixture.recovery.groups[1].clone()).unwrap();
    subject.flush_complete(fence).unwrap();
    subject
        .inject_transient("local:1", fixture.recovery.transient_cause.clone())
        .unwrap();
    assert_eq!(
        subject.status(),
        binding::Status {
            lifecycle: Lifecycle::Ready,
            dirty: true,
            error: Some(fixture.recovery.transient_cause.clone()),
            refused: 0,
        }
    );
    let mut copied_status = subject.status();
    copied_status.error.as_mut().unwrap().message = "mutated copy".to_owned();
    assert_eq!(
        subject.status().error,
        Some(fixture.recovery.transient_cause.clone())
    );
    let mut reopened = subject.reopen().unwrap();
    assert_eq!(reopened.status(), subject.status());
    assert_eq!(
        reopened.materialized().unwrap(),
        fixture.recovery.groups[..2]
            .iter()
            .map(|group| group.value.clone())
            .collect::<Vec<_>>()
    );
    reopened.inject_writable().unwrap();
    assert_eq!(
        reopened.take_reoffers().unwrap(),
        fixture.recovery.groups[..2]
    );
    assert_eq!(reopened.status().error, None);
    reopened
        .inject_local_write_failure(fixture.recovery.local_write_cause.clone())
        .unwrap();
    let retry_fence = reopened.flush_fence().unwrap();
    assert!(reopened.flush_complete(retry_fence).is_err());
    assert_eq!(reopened.status().lifecycle, Lifecycle::Ready);
    assert_eq!(
        reopened.status().error,
        Some(fixture.recovery.local_write_cause.clone())
    );
    assert!(reopened.flush_complete(retry_fence).is_ok());
    assert_eq!(reopened.status().error, None);
    reopened
        .inject_local_write_failure(fixture.recovery.local_write_cause.clone())
        .unwrap();
    let close_statuses = Rc::new(RefCell::new(Vec::new()));
    let close_trace = Rc::clone(&close_statuses);
    reopened.subscribe_status(move |status| {
        close_trace.borrow_mut().push(status.clone());
    });
    reopened.subscribe_value(|| {}).unwrap();
    assert_eq!(reopened.listener_counts(), (1, 1));
    assert!(reopened.close().is_err());
    assert_eq!(reopened.listener_counts(), (0, 0));
    assert_eq!(
        close_statuses.borrow().last().unwrap().lifecycle,
        Lifecycle::Closed
    );
    let observed = close_statuses.borrow().len();
    assert!(reopened.close().is_ok());
    assert_eq!(close_statuses.borrow().len(), observed);
    assert_eq!(
        reopened.status(),
        binding::Status {
            lifecycle: Lifecycle::Closed,
            dirty: true,
            error: Some(fixture.recovery.local_write_cause),
            refused: 0,
        }
    );
}

#[test]
#[expect(clippy::too_many_lines)]
fn terminal_refusal_is_scoped_paginated_copy_isolated_and_reverse_causally_removed() {
    let fixture = fixture();
    let mut subject = terminal_subject(&fixture);
    assert_eq!(
        subject.status(),
        binding::Status {
            lifecycle: Lifecycle::Ready,
            dirty: true,
            error: Some(fixture.recovery.transient_cause.clone()),
            refused: 3,
        }
    );
    assert_eq!(
        subject.materialized().unwrap(),
        fixture.recovery.materialized
    );
    let local_three = subject.refusal_id("local:3");
    let mut copied = subject.refusal_get(&local_three).unwrap().unwrap();
    assert_eq!(
        copied,
        binding::Refusal {
            id: "local:3".to_owned(),
            code: GroupRejectionCode::DependencyRejected,
            cause: fixture.recovery.terminal_cause.clone(),
        }
    );
    copied.cause.message = "mutated copy".to_owned();
    assert_eq!(
        subject.refusal_get(&local_three).unwrap().unwrap().cause,
        fixture.recovery.terminal_cause
    );
    assert_eq!(
        subject.refusal_get(&subject.refusal_id("local:4")).unwrap(),
        None
    );
    assert!(subject
        .refusal_get(&RefusalId {
            field: "other-field".to_owned(),
            ..local_three.clone()
        })
        .is_err());
    assert!(subject
        .refusal_get(&RefusalId {
            epoch: "other-epoch".to_owned(),
            ..local_three.clone()
        })
        .is_err());

    let first = subject.refusal_list(1, None).unwrap();
    let stale_cursor = first.continue_cursor.clone();
    let second = subject
        .refusal_list(1, Some(&first.continue_cursor))
        .unwrap();
    let third = subject
        .refusal_list(1, Some(&second.continue_cursor))
        .unwrap();
    assert_eq!(
        [
            first.page[0].id.clone(),
            second.page[0].id.clone(),
            third.page[0].id.clone()
        ],
        fixture.recovery.refusal_order.as_slice()
    );
    assert!(third.is_done);
    assert!(subject
        .refusal_remove(&subject.refusal_id("local:1"))
        .is_err());
    let next = group_after_refusals();
    assert!(subject.author(next.clone()).is_err());
    subject.refusal_remove(&local_three).unwrap();
    assert_eq!(subject.materialized().unwrap(), vec!["A", "B", "D"]);
    assert!(subject.author(next.clone()).is_err());
    assert!(subject
        .refusal_list(1, Some(&stale_cursor))
        .unwrap_err()
        .contains("stale"));
    subject
        .refusal_remove(&subject.refusal_id("local:2"))
        .unwrap();
    assert_eq!(subject.materialized().unwrap(), vec!["A", "D"]);
    assert!(subject.author(next.clone()).is_err());
    subject
        .refusal_remove(&subject.refusal_id("local:1"))
        .unwrap();
    subject
        .refusal_remove(&subject.refusal_id("local:1"))
        .unwrap();
    assert_eq!(subject.materialized().unwrap(), vec!["D"]);
    assert_eq!(
        subject.status(),
        binding::Status {
            lifecycle: Lifecycle::Ready,
            dirty: true,
            error: Some(fixture.recovery.transient_cause),
            refused: 0,
        }
    );
    let mut depends_on_discarded = group_after_refusals();
    depends_on_discarded.id = "local:6".to_owned();
    depends_on_discarded.dependencies = vec!["local:1".to_owned()];
    assert!(subject.author(depends_on_discarded).is_err());
    assert!(subject.author(next).is_ok());
}

#[test]
fn incomparable_refusals_order_by_descending_group_id_not_authoring_order() {
    let fixture = fixture();
    let section = &fixture.recovery.incomparable_order;
    let mut subject = RecoverySubject::new(
        fixture.recovery.field.clone(),
        fixture.recovery.epoch.clone(),
    );
    for group in &section.groups {
        subject.author(group.clone()).unwrap();
    }
    for id in &section.terminal_ids {
        subject
            .inject_terminal(
                id,
                fixture.recovery.terminal_code_samples[0],
                &fixture.recovery.terminal_cause,
            )
            .unwrap();
    }

    let listed = subject
        .refusal_list(section.groups.len(), None)
        .unwrap()
        .page
        .iter()
        .map(|refusal| refusal.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(listed, section.expected);

    // The byte ordering never overrides the causal constraint that makes reverse-causal
    // removal possible: every refusal still precedes the one it depends on.
    for group in &section.groups {
        for dependency in &group.dependencies {
            let at = |id: &str| listed.iter().position(|listed| listed == id).unwrap();
            assert!(at(&group.id) < at(dependency));
        }
    }
}

fn terminal_subject(fixture: &Fixture) -> RecoverySubject {
    let mut subject = RecoverySubject::new(
        fixture.recovery.field.clone(),
        fixture.recovery.epoch.clone(),
    );
    for group in &fixture.recovery.groups {
        subject.author(group.clone()).unwrap();
    }
    subject
        .inject_terminal(
            "local:1",
            fixture.recovery.terminal_code_samples[0],
            &fixture.recovery.terminal_cause,
        )
        .unwrap();
    subject
        .inject_transient("local:4", fixture.recovery.transient_cause.clone())
        .unwrap();
    subject
}

fn group_after_refusals() -> RecoveryGroup {
    RecoveryGroup {
        id: "local:5".to_owned(),
        dependencies: Vec::new(),
        bytes: "Cg==".to_owned(),
        value: "E".to_owned(),
    }
}

#[test]
fn terminal_cascade_preserves_root_code_and_classifies_descendants_as_dependency_rejected() {
    let fixture = fixture();
    let subject = terminal_subject(&fixture);
    let code = |id| {
        subject
            .refusal_get(&subject.refusal_id(id))
            .unwrap()
            .unwrap()
            .code
    };
    assert_eq!(
        [code("local:1"), code("local:2"), code("local:3")],
        [
            fixture.recovery.terminal_code_samples[0],
            GroupRejectionCode::DependencyRejected,
            GroupRejectionCode::DependencyRejected,
        ]
    );
}

#[test]
fn terminal_rejection_code_is_closed_and_distinct_from_optional_cause_code() {
    let fixture = fixture();
    let mut observed = Vec::new();
    for (index, code) in fixture
        .recovery
        .terminal_code_samples
        .iter()
        .copied()
        .enumerate()
    {
        let mut subject = RecoverySubject::new(
            fixture.recovery.field.clone(),
            fixture.recovery.epoch.clone(),
        );
        subject.author(fixture.recovery.groups[0].clone()).unwrap();
        let cause = RecoveryCause {
            code: (index == 1).then(|| "APPLICATION_REFUSED".to_owned()),
            message: format!("terminal sample {index}"),
        };
        subject.inject_terminal("local:1", code, &cause).unwrap();
        let refusal = subject
            .refusal_get(&subject.refusal_id("local:1"))
            .unwrap()
            .unwrap();
        observed.push((refusal.code, refusal.cause.code));
    }
    assert_eq!(
        observed,
        [
            (GroupRejectionCode::LimitExceeded, None),
            (
                GroupRejectionCode::InvalidGroup,
                Some("APPLICATION_REFUSED".to_owned())
            ),
            (GroupRejectionCode::StaleEpoch, None),
        ]
    );
}

#[test]
fn cause_messages_are_bounded_by_unicode_scalar_count() {
    let fixture = fixture();
    let mut subject = RecoverySubject::new(
        fixture.recovery.field.clone(),
        fixture.recovery.epoch.clone(),
    );
    subject.author(fixture.recovery.groups[0].clone()).unwrap();
    subject
        .inject_transient(
            "local:1",
            RecoveryCause {
                code: None,
                message: "😀".repeat(513),
            },
        )
        .unwrap();
    let cause = subject.status().error.unwrap();
    assert_eq!(cause.code, None);
    assert_eq!(cause.message.chars().count(), 512);
}

#[test]
fn closed_recovery_handle_rejects_every_surface_except_status_observation() {
    let fixture = fixture();
    let mut subject = RecoverySubject::new(
        fixture.recovery.field.clone(),
        fixture.recovery.epoch.clone(),
    );
    subject.author(fixture.recovery.groups[0].clone()).unwrap();
    let attached_statuses = Rc::new(RefCell::new(Vec::new()));
    let attached_trace = Rc::clone(&attached_statuses);
    subject.subscribe_status(move |status| {
        attached_trace.borrow_mut().push(status.clone());
    });
    assert!(subject.close().is_ok());
    assert!(subject.close().is_ok());
    assert_eq!(
        attached_statuses
            .borrow()
            .iter()
            .map(|status| status.lifecycle)
            .collect::<Vec<_>>(),
        [Lifecycle::Ready, Lifecycle::Closed]
    );
    let statuses = Rc::new(RefCell::new(Vec::new()));
    let status_trace = Rc::clone(&statuses);
    let subscription = subject.subscribe_status(move |status| {
        status_trace.borrow_mut().push(status.clone());
    });
    assert_eq!(statuses.borrow()[0].lifecycle, Lifecycle::Closed);
    subject.unsubscribe_status(subscription);
    assert!(subject.subscribe_value(|| {}).is_err());
    assert!(subject.author(fixture.recovery.groups[1].clone()).is_err());
    assert!(subject.flush_fence().is_err());
    assert!(subject.flush_complete(1).is_err());
    assert!(subject
        .inject_local_write_failure(fixture.recovery.local_write_cause)
        .is_err());
    assert!(subject
        .inject_transient("local:1", fixture.recovery.transient_cause)
        .is_err());
    assert!(subject.inject_writable().is_err());
    assert!(subject.take_reoffers().is_err());
    assert!(subject
        .inject_terminal(
            "local:1",
            fixture.recovery.terminal_code_samples[0],
            &fixture.recovery.terminal_cause,
        )
        .is_err());
    assert!(subject.materialized().is_err());
    let id = subject.refusal_id("local:1");
    assert!(subject.refusal_get(&id).is_err());
    assert!(subject.refusal_list(1, None).is_err());
    assert!(subject.refusal_remove(&id).is_err());
    assert_eq!(subject.status().lifecycle, Lifecycle::Closed);
}
