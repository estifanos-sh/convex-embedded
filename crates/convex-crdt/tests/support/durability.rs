#![expect(
    unreachable_pub,
    reason = "integration-test support is local to its test crate"
)]
#![allow(
    clippy::format_collect,
    clippy::items_after_statements,
    clippy::manual_is_multiple_of,
    clippy::struct_field_names,
    clippy::too_many_lines,
    reason = "the independent fixture oracle mirrors exact wire field names and keeps each atomic transition auditable"
)]

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fixture {
    pub format: String,
    pub status: String,
    pub proof: String,
    pub decisions: Decisions,
    pub fixture_limits: Limits,
    pub lineages: Vec<Lineage>,
    pub ordering_cases: Vec<OrderingCase>,
    pub transaction_cases: Vec<TransactionCase>,
    pub outer_retry_cases: Vec<OuterRetryCase>,
    pub local_transition_cases: Vec<LocalTransitionCase>,
    pub acknowledgement_cases: Vec<AcknowledgementCase>,
    pub feed_fold_cases: Vec<FeedFoldCase>,
    pub representation_gc_case: RepresentationGcCase,
    pub clock_patricia_case: ClockPatriciaCase,
    pub batch_case: BatchCase,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FoldBase {
    pub id: String,
    pub through_commit_ts: String,
    pub entry_count: String,
    pub root_hashes: Vec<String>,
    pub ahead_members: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FoldFeedEntry {
    pub id: String,
    pub committed_at: String,
    pub settlement_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedFoldInitial {
    pub feed: Vec<FoldFeedEntry>,
    pub checkpoints: Vec<FoldBase>,
    pub available_root_hashes: Vec<String>,
    pub retained_revision_base_ids: Vec<String>,
    pub settlement_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum FeedFoldKind {
    Ordinary,
    ExactRetry,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum FeedFoldFault {
    None,
    BeforePublication,
    AfterPublicationResponseLost,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedFoldAttemptResult {
    pub outcome: String,
    pub read_feed_ids: Vec<String>,
    pub removed_record_kinds: Vec<String>,
    pub documents_written: usize,
    pub documents_deleted: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedFoldAttempt {
    pub kind: FeedFoldKind,
    pub fault: FeedFoldFault,
    pub checkpoint: FoldBase,
    pub removal_choice: String,
    pub remove_feed_id: String,
    pub expected: FeedFoldAttemptResult,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedFoldFinal {
    pub feed_ids: Vec<String>,
    pub checkpoint_ids: Vec<String>,
    pub settlement_ids: Vec<String>,
    pub lagging_install_base_id: String,
    pub revision_restore_base_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FeedFoldCase {
    pub name: String,
    pub initial: FeedFoldInitial,
    pub attempts: Vec<FeedFoldAttempt>,
    pub expected_final: FeedFoldFinal,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum RetentionPinKind {
    Revision,
    ActiveOrigin,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetentionPin {
    pub id: String,
    pub kind: RetentionPinKind,
    pub cut_commit_ts: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct RepresentationGcResult {
    pub committed_pushes: usize,
    pub coalesced_members: usize,
    pub intermediate_member_versions: usize,
    pub rolled_back_attempts: usize,
    pub current_versions: usize,
    pub retained_historical_versions: usize,
    pub total_versions: usize,
    pub deleted_versions: usize,
    pub maximum_committed_versions: usize,
    pub maximum_affected_key_reads_per_push: usize,
    pub maximum_affected_key_deletes_per_push: usize,
    pub maximum_node_writes_per_push: usize,
    pub removal_traversal_batches: usize,
    pub maximum_removal_node_version_reads: usize,
    pub maximum_removal_current_version_reads: usize,
    pub maximum_removal_checkpoint_pin_reads: usize,
    pub maximum_removal_root_pin_reads: usize,
    pub maximum_removal_cursor_reads: usize,
    pub maximum_removal_documents_read: usize,
    pub maximum_removal_documents_written: usize,
    pub maximum_removal_deletes: usize,
    pub removal_reopens: usize,
    pub maximum_removal_cursor_frames: usize,
    pub wide_removal_node_children: usize,
    pub deep_removal_cursor_accepted: bool,
    pub duplicate_node_ref_logical_key_safe: bool,
    pub same_logical_key_historical_versions: usize,
    pub same_logical_key_version_reads: usize,
    pub single_owner_removal_safe: bool,
    pub checkpoint_version_survives_single_owner_removal: bool,
    pub removal_root_preserved_until_completion: bool,
    pub removal_postorder: bool,
    pub revision_readable_after_removal: bool,
    pub removal_owner_present_after_completion: bool,
    pub active_origin_version_survives: bool,
    pub pin_race_retries: usize,
    pub pin_race_protected: bool,
    pub same_transaction_post_state_pin_uses_replacement: bool,
    pub unresolved_commit_ts_reads: usize,
    pub source_body_reads: usize,
    pub shared_head_writes: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SameLogicalKeyVersion {
    pub from_commit_ts: String,
    pub through_commit_ts: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SameLogicalKeyProbe {
    pub logical_key_index: usize,
    pub versions: Vec<SameLogicalKeyVersion>,
    pub retained_cuts: Vec<String>,
    pub retained_kinds: Vec<String>,
    pub remove_cut_commit_ts: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepresentationGcCase {
    pub name: String,
    pub lineage_key_hex: String,
    pub owner_epoch: String,
    pub existing_logical_keys: usize,
    pub first_push_commit_ts: String,
    pub pushes: usize,
    pub members_per_push: usize,
    pub logical_keys_per_push: usize,
    pub removal_traversal_limit: usize,
    pub crash_before_traversal_batch: usize,
    pub same_logical_key_probe: SameLogicalKeyProbe,
    pub pins: Vec<RetentionPin>,
    pub expected: RepresentationGcResult,
    pub mutants: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClockPatriciaResult {
    pub one_actor_physical_nodes: usize,
    pub actor_count: usize,
    pub physical_nodes: usize,
    pub maximum_physical_path: usize,
    pub changed_actors: usize,
    pub receipt_physical_reads: usize,
    pub receipt_physical_writes: usize,
    pub receipt_semantic_hash_work_upper_bound: usize,
    pub semantic_root_hash: String,
    pub reordered_semantic_root_hash: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClockPatriciaCase {
    pub name: String,
    pub actor_seed_hex: String,
    pub actor_count: usize,
    pub changed_actors_per_receipt: usize,
    pub expected: ClockPatriciaResult,
    pub mutants: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Lineage {
    Final {
        label: String,
        table: String,
        #[serde(rename = "hostedRowId")]
        hosted_row_id: String,
        field: String,
    },
    Provisional {
        label: String,
        #[serde(rename = "digestHex")]
        digest_hex: String,
    },
}

impl Lineage {
    fn label(&self) -> &str {
        match self {
            Self::Final { label, .. } | Self::Provisional { label, .. } => label,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Decisions {
    pub hosted_group_body_table: bool,
    pub hosted_pending_groups: bool,
    pub actor_retirement: String,
    pub acknowledgement_keying: String,
    pub missing_context: String,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Limits {
    pub members_per_bundle: usize,
    pub body_bytes_per_bundle: usize,
    pub distinct_containers_per_bundle: usize,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActorHead {
    pub lineage: String,
    pub epoch: u64,
    pub actor: String,
    pub counter: u64,
    pub height: u64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    pub lineage: String,
    pub epoch: u64,
    pub actors: Vec<ContextActor>,
    pub provenance: Provenance,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ContextActor {
    pub actor: String,
    pub counter: u64,
    pub height: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum ReceiptOutcome {
    Applied,
    Rejected,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Provenance {
    CanonicalTail,
    NormalizedFacts,
    SettlementOnly,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Envelope {
    pub id: String,
    pub lineage: String,
    pub full_hex: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrderingCase {
    pub name: String,
    pub initial_actors: Vec<ActorHead>,
    pub initial_receipts: Vec<Receipt>,
    pub envelopes: Vec<Envelope>,
    pub steps: Vec<OrderingStep>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum OrderingStep {
    Eligible {
        expected: Vec<String>,
    },
    Submit {
        envelope: String,
        expected: String,
    },
    Offer {
        envelope: String,
        #[serde(default)]
        #[serde(rename = "loseResponse")]
        lose_response: bool,
        expected: String,
    },
    InstallReceipt {
        envelope: String,
        expected: String,
    },
    InstallRefusal {
        envelope: String,
        expected: String,
    },
    HostState {
        expected: HostState,
    },
    SchedulerState {
        expected: SchedulerState,
    },
    Reopen,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HostState {
    pub settlements: usize,
    pub body_rows: u8,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchedulerState {
    pub submitted: Vec<String>,
    pub parked: Vec<String>,
    pub installed: Vec<String>,
    pub blocked: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupSeed {
    pub lineage: String,
    pub full_hex: String,
    pub owner_authenticated_as: String,
    pub owner_replay_id: String,
    pub outcome: ReceiptOutcome,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActorSeed {
    pub lineage: String,
    pub actor: String,
    pub authenticated_as: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Alias {
    pub alias: String,
    pub final_lineage: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransactionInitial {
    pub groups: Vec<GroupSeed>,
    pub actors: Vec<ActorSeed>,
    pub aliases: Vec<Alias>,
    pub tombstones: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Member {
    pub full_hex: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Handler {
    pub kind: HandlerKind,
    pub reached: Vec<usize>,
    pub failing: Option<usize>,
    pub race_at_commit: Option<RaceAtCommit>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum HandlerKind {
    Success,
    ApplicationFailure,
    BareError,
    PrivateAbortCaught,
    SemanticFailure,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum RaceAtCommit {
    Tombstone,
    AliasToOther,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Bundle {
    pub id: String,
    pub replay_id: String,
    pub lineage: String,
    pub insert_alias: Option<Alias>,
    pub ordinary_writes: u64,
    pub schedules: u64,
    pub uploads: u64,
    pub members: Vec<Member>,
    pub handler: Handler,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Metrics {
    pub members: usize,
    pub body_bytes: usize,
    pub distinct_containers: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct State {
    pub outer_settlements: usize,
    pub groups: usize,
    pub actors: usize,
    pub aliases: usize,
    pub tombstones: usize,
    pub ordinary_writes: u64,
    pub schedules: u64,
    pub uploads: u64,
    pub insert_allocations: u64,
    pub result_publications: u64,
    pub body_rows: u8,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransactionResult {
    pub outcome: String,
    pub metrics: Metrics,
    pub state: State,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransactionCase {
    pub name: String,
    pub authenticated_as: String,
    pub initial: TransactionInitial,
    pub bundle: Bundle,
    pub expected: TransactionResult,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OuterClaim {
    pub authenticated_as: String,
    pub replay_id: String,
    pub ordinary_writes: u32,
    pub members: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OuterRetryCase {
    pub name: String,
    pub stored: OuterClaim,
    pub attempt: OuterClaim,
    pub expected: OuterRetryResult,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OuterRetryResult {
    pub outcome: String,
    pub effect_executions: u8,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalState {
    pub envelope: bool,
    pub outcome: bool,
    pub intent: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum CrashAfter {
    None,
    Outcome,
    Intent,
    EnvelopeRemoval,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LocalTransitionCase {
    pub name: String,
    pub terminal: String,
    pub crash_after: CrashAfter,
    pub expected: LocalState,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcknowledgementClaim {
    pub authenticated_as: String,
    pub replay_id: String,
    pub full_hex: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum ResponseDisposition {
    Valid,
    TransportFailure,
    Malformed,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcknowledgementResult {
    pub outcome: String,
    pub host_settlement: bool,
    pub local_intent: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcknowledgementCase {
    pub name: String,
    pub intent: AcknowledgementClaim,
    pub host: Option<AcknowledgementClaim>,
    pub call_authenticated_as: Option<String>,
    pub response: ResponseDisposition,
    pub retirement_crash: bool,
    pub expected: AcknowledgementResult,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BatchResponse {
    pub intent: String,
    pub outcome: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BatchCase {
    pub name: String,
    pub intents: Vec<String>,
    pub responses: Vec<BatchResponse>,
    pub expected_remaining: Vec<String>,
}

pub fn decode_fixture(bytes: &[u8]) -> Result<Fixture, String> {
    let fixture: Fixture = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    if fixture.format != "convex-crdt-durability/v1"
        || fixture.status != "normative-reference-contract"
        || fixture.proof != "independent-models-not-real-convex"
    {
        return Err("unexpected durability fixture header".into());
    }
    if fixture.decisions.hosted_group_body_table
        || fixture.decisions.hosted_pending_groups
        || fixture.decisions.actor_retirement != "none-in-v1"
        || fixture.decisions.acknowledgement_keying != "complete-intent-identity"
        || fixture.decisions.missing_context != "private-abort-no-writes"
    {
        return Err("unexpected durability fixture decisions".into());
    }
    validate_fixture(&fixture)?;
    Ok(fixture)
}

fn validate_fixture(fixture: &Fixture) -> Result<(), String> {
    for test_case in &fixture.ordering_cases {
        let mut ids = BTreeSet::new();
        for envelope in &test_case.envelopes {
            if !ids.insert(&envelope.id) {
                return Err(format!("duplicate envelope {}", envelope.id));
            }
            decode_group(&envelope.full_hex)?;
        }
    }
    for test_case in &fixture.transaction_cases {
        let bundle = &test_case.bundle;
        let _ = (&bundle.id, &bundle.handler.failing);
        if bundle.handler.kind == HandlerKind::SemanticFailure && bundle.handler.failing.is_none() {
            return Err("semanticFailure requires failing ordinal".into());
        }
        for member in &bundle.members {
            decode_group(&member.full_hex)?;
        }
        for row in &test_case.initial.groups {
            decode_group(&row.full_hex)?;
            let _ = row.outcome;
        }
    }
    for test_case in &fixture.local_transition_cases {
        if test_case.terminal != "applied" && test_case.terminal != "refused" {
            return Err("invalid terminal outcome".into());
        }
    }
    for test_case in &fixture.acknowledgement_cases {
        decode_group(&test_case.intent.full_hex)?;
        if let Some(host) = &test_case.host {
            decode_group(&host.full_hex)?;
        }
    }
    for test_case in &fixture.feed_fold_cases {
        let mut feed_ids = BTreeSet::new();
        for entry in &test_case.initial.feed {
            if !feed_ids.insert(&entry.id) {
                return Err("duplicate feed-fold entry".into());
            }
            commit_ts_decimal(&entry.committed_at)?;
        }
        for base in test_case
            .initial
            .checkpoints
            .iter()
            .chain(test_case.attempts.iter().map(|attempt| &attempt.checkpoint))
        {
            commit_ts_decimal(&base.through_commit_ts)?;
            canonical_decimal(&base.entry_count)?;
            if base.root_hashes.len() != 8
                || base.root_hashes.iter().collect::<BTreeSet<_>>().len() != 8
            {
                return Err("fold base must carry eight distinct roots".into());
            }
            for root_hash in &base.root_hashes {
                validate_hex(root_hash)?;
                if root_hash.len() != 64 {
                    return Err("fold base root must be 32 bytes".into());
                }
            }
        }
        for root_hash in &test_case.initial.available_root_hashes {
            validate_hex(root_hash)?;
            if root_hash.len() != 64 {
                return Err("available fold root must be 32 bytes".into());
            }
        }
        for attempt in &test_case.attempts {
            if attempt.removal_choice != "feedEntry" {
                return Err("fold removal choice must be feedEntry".into());
            }
            if attempt
                .expected
                .removed_record_kinds
                .iter()
                .any(|kind| kind != "feedEntry")
            {
                return Err("invalid fold removed record kind".into());
            }
        }
    }
    for test_case in &fixture.outer_retry_cases {
        for member in test_case
            .stored
            .members
            .iter()
            .chain(&test_case.attempt.members)
        {
            decode_group(member)?;
        }
    }
    let gc = &fixture.representation_gc_case;
    validate_hex(&gc.lineage_key_hex)?;
    if gc.lineage_key_hex.len() != 64 {
        return Err("representation GC lineage key must be 32 bytes".into());
    }
    canonical_decimal(&gc.owner_epoch)?;
    commit_ts_decimal(&gc.first_push_commit_ts)?;
    if gc.existing_logical_keys == 0
        || gc.removal_traversal_limit == 0
        || gc.pushes == 0
        || gc.logical_keys_per_push == 0
        || gc.crash_before_traversal_batch == 0
    {
        return Err("representation GC workload must be nonempty".into());
    }
    for pin in &gc.pins {
        let _ = (&pin.id, pin.kind);
        commit_ts_decimal(&pin.cut_commit_ts)?;
    }
    if gc.same_logical_key_probe.versions.len() < 3
        || gc.same_logical_key_probe.retained_cuts.len() != 2
        || gc.same_logical_key_probe.retained_kinds
            != ["revision".to_owned(), "checkpoint".to_owned()]
    {
        return Err("same-key version probe must carry two historical versions and current".into());
    }
    for version in &gc.same_logical_key_probe.versions {
        commit_ts_decimal(&version.from_commit_ts)?;
        if let Some(through) = &version.through_commit_ts {
            commit_ts_decimal(through)?;
        }
    }
    for cut in &gc.same_logical_key_probe.retained_cuts {
        commit_ts_decimal(cut)?;
    }
    commit_ts_decimal(&gc.same_logical_key_probe.remove_cut_commit_ts)?;
    for mutant in &gc.mutants {
        if !matches!(
            mutant.as_str(),
            "ignorePins"
                | "noReclamation"
                | "sharedRefcount"
                | "sourceLookup"
                | "partialCrash"
                | "compareUnresolvedCommitTs"
                | "unboundedPinScan"
                | "intermediateMemberVersions"
                | "missConcurrentPin"
                | "retainOldForPostStatePin"
                | "malformedRemovalCursor"
                | "preorderDeletesParent"
                | "cursorDepthOverflow"
                | "byRefRemoval"
                | "collapseHistoricalByLogicalKey"
        ) {
            return Err("unknown representation GC mutant".into());
        }
    }
    let patricia = &fixture.clock_patricia_case;
    validate_hex(&patricia.actor_seed_hex)?;
    if patricia.actor_seed_hex.len() != 64
        || patricia.actor_count == 0
        || patricia.changed_actors_per_receipt > patricia.actor_count
    {
        return Err("invalid Patricia workload".into());
    }
    for value in [
        &patricia.expected.semantic_root_hash,
        &patricia.expected.reordered_semantic_root_hash,
    ] {
        validate_hex(value)?;
        if value.len() != 64 {
            return Err("Patricia semantic root must be 32 bytes".into());
        }
    }
    for mutant in &patricia.mutants {
        if !matches!(
            mutant.as_str(),
            "fakeSummary" | "corruptNode" | "corruptDeepNode" | "full129Rows"
        ) {
            return Err("unknown Patricia mutant".into());
        }
    }
    Ok(())
}

fn canonical_decimal(value: &str) -> Result<u64, String> {
    if value.is_empty()
        || (value.len() > 1 && value.starts_with('0'))
        || !value.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err("noncanonical decimal".into());
    }
    value.parse().map_err(|_| "decimal overflow".into())
}

fn commit_ts_decimal(value: &str) -> Result<u64, String> {
    let value = canonical_decimal(value)?;
    if value == 0 || value > i64::MAX as u64 {
        return Err("commitTs must fit positive Convex int64".into());
    }
    Ok(value)
}

fn validate_hex(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() % 2 != 0
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(format!("{value} is not canonical nonempty hex"));
    }
    Ok(())
}

fn hex_bytes(value: &str) -> Result<Vec<u8>, String> {
    validate_hex(value)?;
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).map_err(|_| "invalid hex".to_owned())?;
            u8::from_str_radix(text, 16).map_err(|_| "invalid hex".to_owned())
        })
        .collect()
}

#[derive(Clone, Debug)]
struct DecodedGroup {
    bytes: Vec<u8>,
    group_id: String,
    actor: String,
    #[allow(dead_code)]
    counter: u64,
    epoch: u64,
    author_context_root: String,
    containers: Vec<String>,
}

fn decode_group(full_hex: &str) -> Result<DecodedGroup, String> {
    validate_hex(full_hex)?;
    let bytes = (0..full_hex.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&full_hex[index..index + 2], 16).map_err(|error| error.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut cursor = 0;
    fn take<'a>(bytes: &'a [u8], cursor: &mut usize, length: usize) -> Result<&'a [u8], String> {
        if length > bytes.len().saturating_sub(*cursor) {
            return Err("CGRP/v1 truncated".into());
        }
        let value = &bytes[*cursor..*cursor + length];
        *cursor += length;
        Ok(value)
    }
    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
    fn u64_be(bytes: &[u8]) -> u64 {
        bytes
            .iter()
            .fold(0_u64, |value, byte| (value << 8) | u64::from(*byte))
    }
    if take(&bytes, &mut cursor, 4)? != b"CGRP" {
        return Err("CGRP/v1 magic".into());
    }
    if take(&bytes, &mut cursor, 1)? != [1] {
        return Err("CGRP/v1 version".into());
    }
    let declared = u32::from_be_bytes(take(&bytes, &mut cursor, 4)?.try_into().unwrap()) as usize;
    if declared != bytes.len() {
        return Err("CGRP/v1 declared length".into());
    }
    let group_bytes = take(&bytes, &mut cursor, 24)?;
    if group_bytes[..16].iter().all(|byte| *byte == 0) {
        return Err("CGRP/v1 zero actor".into());
    }
    let group_id = hex(group_bytes);
    let actor = hex(&group_bytes[..16]);
    let counter = u64_be(&group_bytes[16..]);
    let epoch = u64_be(take(&bytes, &mut cursor, 8)?);
    let author_context_root = hex(take(&bytes, &mut cursor, 32)?);
    let operation_count = usize::from(u16::from_be_bytes(
        take(&bytes, &mut cursor, 2)?.try_into().unwrap(),
    ));
    if operation_count == 0 {
        return Err("CGRP/v1 empty group".into());
    }
    let mut containers = Vec::new();
    for ordinal in 0..operation_count {
        let tag = take(&bytes, &mut cursor, 1)?[0];
        match tag {
            0 => {
                if take(&bytes, &mut cursor, 1)?[0] > 6 {
                    return Err("CGRP/v1 container kind".into());
                }
                containers.push(format!("{group_id}{ordinal:02x}"));
            }
            1 => {
                let address = take(&bytes, &mut cursor, 1)?[0];
                match address {
                    0 => containers.push("field".into()),
                    1 => containers.push(hex(take(&bytes, &mut cursor, 25)?)),
                    _ => return Err("CGRP/v1 container address".into()),
                }
                if take(&bytes, &mut cursor, 1)?[0] != 0 {
                    return Err("durability fixture register value must be canonical null".into());
                }
            }
            _ => {
                return Err("durability fixture operation tag is outside its strict subset".into());
            }
        }
    }
    if cursor != bytes.len() {
        return Err("CGRP/v1 trailing bytes".into());
    }
    Ok(DecodedGroup {
        bytes,
        group_id,
        actor,
        counter,
        epoch,
        author_context_root,
        containers,
    })
}

fn actor_key(lineage: &str, actor: &str) -> (String, String) {
    (lineage.to_owned(), actor.to_owned())
}

fn group_key(lineage: &str, group: &str) -> (String, String) {
    (lineage.to_owned(), group.to_owned())
}

fn owner(authenticated_as: &str, replay_id: &str) -> (String, String) {
    let token = authenticated_as.as_bytes();
    let identity = Sha256::new()
        .chain_update(b"convex-crdt/authenticated-identity/v1\0")
        .chain_update((token.len() as u32).to_be_bytes())
        .chain_update(token)
        .finalize();
    let replay = replay_id.as_bytes();
    let outer = Sha256::new()
        .chain_update(b"convex-crdt/outer-owner/v1\0")
        .chain_update(identity)
        .chain_update((replay.len() as u32).to_be_bytes())
        .chain_update(replay)
        .finalize();
    (
        outer.iter().map(|byte| format!("{byte:02x}")).collect(),
        String::new(),
    )
}

fn fingerprint(full_hex: &str) -> String {
    let bytes = (0..full_hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&full_hex[index..index + 2], 16).expect("validated hex"))
        .collect::<Vec<_>>();
    let digest = Sha256::new()
        .chain_update(b"convex-crdt/group-fingerprint/v1\0")
        .chain_update((bytes.len() as u32).to_be_bytes())
        .chain_update(&bytes)
        .finalize();
    format!(
        "{}:{}",
        bytes.len(),
        digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    )
}

type ContextState = BTreeMap<String, (u64, u64)>;
type ContextKey = (String, u64, String);

fn field_lineage_key(lineages: &[Lineage], label: &str) -> [u8; 32] {
    let definition = lineages
        .iter()
        .find(|candidate| candidate.label() == label)
        .expect("known fixture lineage");
    let (kind, body) = match definition {
        Lineage::Final {
            table,
            hosted_row_id,
            field,
            ..
        } => {
            let mut body = Vec::new();
            for part in [table, hosted_row_id, field] {
                body.extend_from_slice(&(part.len() as u32).to_be_bytes());
                body.extend_from_slice(part.as_bytes());
            }
            (0, body)
        }
        Lineage::Provisional { digest_hex, .. } => {
            assert_eq!(digest_hex.len(), 64, "fixture provisional lineage digest");
            let body = (0..digest_hex.len())
                .step_by(2)
                .map(|index| {
                    u8::from_str_radix(&digest_hex[index..index + 2], 16).expect("digest hex")
                })
                .collect();
            (1, body)
        }
    };
    Sha256::new()
        .chain_update(b"convex-crdt/field-lineage-key/v1\0")
        .chain_update([kind])
        .chain_update((body.len() as u32).to_be_bytes())
        .chain_update(body)
        .finalize()
        .into()
}

fn context_root(lineages: &[Lineage], lineage: &str, epoch: u64, context: &ContextState) -> String {
    fn digest(parts: &[&[u8]]) -> [u8; 32] {
        let mut hash = Sha256::new();
        for part in parts {
            hash.update(part);
        }
        hash.finalize().into()
    }
    fn actor_bytes(actor: &str) -> [u8; 16] {
        std::array::from_fn(|index| {
            u8::from_str_radix(&actor[index * 2..index * 2 + 2], 16).expect("validated actor")
        })
    }
    fn bit(actor: &[u8; 16], depth: usize) -> u8 {
        (actor[depth / 8] >> (7 - depth % 8)) & 1
    }
    fn trie(entries: &[([u8; 16], u64, u64)], depth: usize) -> ([u8; 32], u64) {
        if entries.is_empty() {
            return (digest(&[&[2, u8::try_from(depth).expect("depth")]]), 0);
        }
        if depth == 128 {
            assert_eq!(entries.len(), 1, "duplicate actor leaf");
            let (actor, counter, height) = entries[0];
            return (
                digest(&[&[0], &actor, &counter.to_be_bytes(), &height.to_be_bytes()]),
                height,
            );
        }
        let split = entries.partition_point(|(actor, _, _)| bit(actor, depth) == 0);
        let (left_hash, left_height) = trie(&entries[..split], depth + 1);
        let (right_hash, right_height) = trie(&entries[split..], depth + 1);
        let maximum_height = left_height.max(right_height);
        (
            digest(&[
                &[1, u8::try_from(depth).expect("branch depth")],
                &left_hash,
                &right_hash,
                &maximum_height.to_be_bytes(),
            ]),
            maximum_height,
        )
    }
    let entries = context
        .iter()
        .map(|(actor, (counter, height))| (actor_bytes(actor), *counter, *height))
        .collect::<Vec<_>>();
    let (clock_hash, maximum_height) = trie(&entries, 0);
    let lineage_key = field_lineage_key(lineages, lineage);
    let hash = digest(&[
        &[3],
        b"convex-crdt-context/v1",
        &lineage_key,
        &epoch.to_be_bytes(),
        &clock_hash,
        &maximum_height.to_be_bytes(),
    ]);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fixture_context(actors: &[ContextActor]) -> ContextState {
    actors
        .iter()
        .map(|actor| (actor.actor.clone(), (actor.counter, actor.height)))
        .collect()
}

fn advance_context(context: &ContextState, group: &DecodedGroup) -> ContextState {
    let mut advanced = context.clone();
    let maximum_height = context
        .values()
        .map(|(_, height)| *height)
        .max()
        .unwrap_or(0);
    advanced.insert(group.actor.clone(), (group.counter, maximum_height + 1));
    advanced
}

fn context_key(lineage: &str, epoch: u64, root: &str) -> ContextKey {
    (lineage.to_owned(), epoch, root.to_owned())
}

fn register_context(
    contexts: &mut BTreeMap<ContextKey, ContextState>,
    lineages: &[Lineage],
    lineage: &str,
    epoch: u64,
    context: ContextState,
) {
    let root = context_root(lineages, lineage, epoch, &context);
    contexts.insert(context_key(lineage, epoch, &root), context);
}

#[derive(Clone)]
pub struct OrderingSubject {
    test_case: OrderingCase,
    lineages: Vec<Lineage>,
    local_contexts: BTreeMap<ContextKey, ContextState>,
    host_contexts: BTreeMap<ContextKey, ContextState>,
    local_counters: BTreeMap<(String, String), u64>,
    host_counters: BTreeMap<(String, String), u64>,
    settlements: BTreeMap<String, (String, String, Option<ContextState>)>,
    installed: BTreeSet<String>,
    submitted: BTreeSet<String>,
    parked: BTreeSet<String>,
    blocked: BTreeSet<String>,
    producer_by_context: BTreeMap<ContextKey, String>,
}

impl OrderingSubject {
    pub fn new(test_case: &OrderingCase, lineages: &[Lineage]) -> Self {
        let counters = test_case
            .initial_actors
            .iter()
            .map(|head| (actor_key(&head.lineage, &head.actor), head.counter))
            .collect::<BTreeMap<_, _>>();
        let mut result = Self {
            test_case: test_case.clone(),
            lineages: lineages.to_vec(),
            local_contexts: BTreeMap::new(),
            host_contexts: BTreeMap::new(),
            local_counters: counters.clone(),
            host_counters: counters,
            settlements: BTreeMap::new(),
            installed: BTreeSet::new(),
            submitted: BTreeSet::new(),
            parked: BTreeSet::new(),
            blocked: BTreeSet::new(),
            producer_by_context: BTreeMap::new(),
        };
        let mut current: BTreeMap<(String, u64), Vec<ContextActor>> = BTreeMap::new();
        for actor in &test_case.initial_actors {
            current
                .entry((actor.lineage.clone(), actor.epoch))
                .or_default()
                .push(ContextActor {
                    actor: actor.actor.clone(),
                    counter: actor.counter,
                    height: actor.height,
                });
        }
        for ((lineage, epoch), actors) in current {
            result.register(&lineage, epoch, fixture_context(&actors), true, true);
        }
        for receipt in &test_case.initial_receipts {
            if receipt.provenance != Provenance::SettlementOnly {
                result.register(
                    &receipt.lineage,
                    receipt.epoch,
                    fixture_context(&receipt.actors),
                    true,
                    true,
                );
            }
        }
        let mut unresolved = test_case
            .envelopes
            .iter()
            .map(|envelope| envelope.id.clone())
            .collect::<BTreeSet<_>>();
        loop {
            let mut progressed = false;
            for id in unresolved.clone() {
                let envelope = result.envelope(&id).clone();
                let group = decode_group(&envelope.full_hex).expect("validated group");
                let Some(context) = result
                    .local_contexts
                    .get(&context_key(
                        &envelope.lineage,
                        group.epoch,
                        &group.author_context_root,
                    ))
                    .cloned()
                else {
                    continue;
                };
                let advanced = advance_context(&context, &group);
                let root = result.register(&envelope.lineage, group.epoch, advanced, true, false);
                let key = context_key(&envelope.lineage, group.epoch, &root);
                if result
                    .producer_by_context
                    .insert(key, id.clone())
                    .is_some_and(|existing| existing != id)
                {
                    panic!("ambiguous local context producer");
                }
                unresolved.remove(&id);
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        result
    }

    fn register(
        &mut self,
        lineage: &str,
        epoch: u64,
        context: ContextState,
        local: bool,
        host: bool,
    ) -> String {
        let root = context_root(&self.lineages, lineage, epoch, &context);
        let key = context_key(lineage, epoch, &root);
        if local {
            self.local_contexts.insert(key.clone(), context.clone());
        }
        if host {
            self.host_contexts.insert(key, context);
        }
        root
    }

    pub fn reopen(&self) -> Self {
        self.clone()
    }

    fn envelope(&self, id: &str) -> &Envelope {
        self.test_case
            .envelopes
            .iter()
            .find(|envelope| envelope.id == id)
            .unwrap_or_else(|| panic!("unknown envelope {id}"))
    }

    pub fn eligible(&self) -> Vec<String> {
        self.test_case
            .envelopes
            .iter()
            .filter(|envelope| {
                let group = decode_group(&envelope.full_hex).expect("validated group");
                let context = self.local_contexts.get(&context_key(
                    &envelope.lineage,
                    group.epoch,
                    &group.author_context_root,
                ));
                let author_through = context
                    .and_then(|context| context.get(&group.actor))
                    .map(|v| v.0);
                let local_through = self
                    .local_counters
                    .get(&actor_key(&envelope.lineage, &group.actor))
                    .copied();
                let producer = self.producer_by_context.get(&context_key(
                    &envelope.lineage,
                    group.epoch,
                    &group.author_context_root,
                ));
                !self.installed.contains(&envelope.id)
                    && !self.submitted.contains(&envelope.id)
                    && !self.parked.contains(&envelope.id)
                    && !self.blocked.contains(&envelope.id)
                    && context.is_some()
                    && producer.map_or(author_through == local_through, |producer| {
                        self.submitted.contains(producer) || self.installed.contains(producer)
                    })
            })
            .map(|envelope| envelope.id.clone())
            .collect()
    }

    pub fn submit(&mut self, id: &str) -> String {
        assert!(
            self.eligible().iter().any(|eligible| eligible == id),
            "envelope {id} is not pipeline-eligible"
        );
        self.submitted.insert(id.to_owned());
        "submitted".into()
    }

    pub fn offer(&mut self, id: &str, lose_response: bool) -> String {
        let envelope = self.envelope(id).clone();
        let group = decode_group(&envelope.full_hex).expect("validated group");
        if let Some((stored_fingerprint, _, _)) = self.settlements.get(id) {
            return if *stored_fingerprint == fingerprint(&envelope.full_hex) {
                "exactRetry"
            } else {
                "rejectedIdentityConflict"
            }
            .into();
        }
        let Some(context) = self
            .host_contexts
            .get(&context_key(
                &envelope.lineage,
                group.epoch,
                &group.author_context_root,
            ))
            .cloned()
        else {
            if self.submitted.remove(id) {
                self.parked.insert(id.to_owned());
            }
            return "privateAbortMissingContext".into();
        };
        let key = actor_key(&envelope.lineage, &group.actor);
        let author_through = context.get(&group.actor).map(|value| value.0);
        let host_through = self.host_counters.get(&key).copied();
        if author_through != host_through {
            if author_through.is_some_and(|author| host_through.is_none_or(|host| author > host)) {
                if self.submitted.remove(id) {
                    self.parked.insert(id.to_owned());
                }
                return "privateAbortMissingContext".into();
            }
            return self.settle(&envelope, "rejectedActorChainFork", None);
        }
        if host_through.is_some_and(|host| group.counter <= host) {
            return self.settle(&envelope, "rejectedActorChainFork", None);
        }
        let result = advance_context(&context, &group);
        self.register(&envelope.lineage, group.epoch, result.clone(), false, true);
        self.host_counters.insert(key, group.counter);
        let outcome = self.settle(&envelope, "applied", Some(result));
        if !lose_response {
            self.release_parked(id);
        }
        outcome
    }

    fn release_parked(&mut self, producer: &str) {
        let released = self
            .parked
            .iter()
            .filter(|id| {
                let envelope = self.envelope(id);
                let group = decode_group(&envelope.full_hex).expect("validated group");
                self.producer_by_context
                    .get(&context_key(
                        &envelope.lineage,
                        group.epoch,
                        &group.author_context_root,
                    ))
                    .is_some_and(|required| required == producer)
            })
            .cloned()
            .collect::<Vec<_>>();
        for id in released {
            self.parked.remove(&id);
        }
    }

    fn settle(
        &mut self,
        envelope: &Envelope,
        outcome: &str,
        result: Option<ContextState>,
    ) -> String {
        self.settlements.insert(
            envelope.id.clone(),
            (fingerprint(&envelope.full_hex), outcome.to_owned(), result),
        );
        outcome.to_owned()
    }

    pub fn install_receipt(&mut self, id: &str) -> String {
        let envelope = self.envelope(id).clone();
        let group = decode_group(&envelope.full_hex).expect("validated group");
        let Some((_, outcome, result)) = self.settlements.get(id).cloned() else {
            panic!("no settlement for {id}");
        };
        assert_eq!(outcome, "applied", "receipt requires applied settlement");
        self.register(
            &envelope.lineage,
            group.epoch,
            result.expect("applied settlement context"),
            true,
            false,
        );
        self.local_counters
            .insert(actor_key(&envelope.lineage, &group.actor), group.counter);
        self.submitted.remove(id);
        self.installed.insert(id.to_owned());
        self.release_parked(id);
        "installed".into()
    }

    pub fn install_refusal(&mut self, id: &str) -> String {
        let envelope = self.envelope(id).clone();
        self.settle(&envelope, "rejectedInvalidGroup", None);
        self.submitted.remove(id);
        self.installed.insert(id.to_owned());
        let blocked = self
            .test_case
            .envelopes
            .iter()
            .filter(|candidate| {
                let group = decode_group(&candidate.full_hex).expect("validated group");
                self.producer_by_context
                    .get(&context_key(
                        &candidate.lineage,
                        group.epoch,
                        &group.author_context_root,
                    ))
                    .is_some_and(|producer| producer == id)
            })
            .map(|candidate| candidate.id.clone())
            .collect::<Vec<_>>();
        for candidate in blocked {
            self.submitted.remove(&candidate);
            self.parked.remove(&candidate);
            self.blocked.insert(candidate);
        }
        "installed".into()
    }

    pub fn scheduler_state(&self) -> SchedulerState {
        SchedulerState {
            submitted: self.submitted.iter().cloned().collect(),
            parked: self.parked.iter().cloned().collect(),
            installed: self.installed.iter().cloned().collect(),
            blocked: self.blocked.iter().cloned().collect(),
        }
    }

    pub fn host_state(&self) -> HostState {
        HostState {
            settlements: self.settlements.len(),
            body_rows: 0,
        }
    }
}

pub fn derive_metrics(bundle: &Bundle, lineages: &[Lineage]) -> Metrics {
    let mut body_bytes = 0;
    let mut containers = BTreeSet::new();
    for member in &bundle.members {
        let group = decode_group(&member.full_hex).expect("validated group");
        body_bytes += group.bytes.len();
        for container in &group.containers {
            containers.insert((
                field_lineage_key(lineages, &bundle.lineage),
                group.epoch,
                container.clone(),
            ));
        }
    }
    Metrics {
        members: bundle.members.len(),
        body_bytes,
        distinct_containers: containers.len(),
    }
}

pub fn execute_transaction(
    test_case: &TransactionCase,
    limits: Limits,
    lineages: &[Lineage],
) -> TransactionResult {
    let bundle = &test_case.bundle;
    let metrics = derive_metrics(bundle, lineages);
    let mut state = State {
        outer_settlements: 0,
        groups: test_case.initial.groups.len(),
        actors: test_case.initial.actors.len(),
        aliases: test_case.initial.aliases.len(),
        tombstones: test_case.initial.tombstones.len(),
        ordinary_writes: 0,
        schedules: 0,
        uploads: 0,
        insert_allocations: 0,
        result_publications: 0,
        body_rows: 0,
    };
    let over_limit = metrics.members > limits.members_per_bundle
        || metrics.body_bytes > limits.body_bytes_per_bundle
        || metrics.distinct_containers > limits.distinct_containers_per_bundle;
    if over_limit {
        state.outer_settlements += 1;
        return result("rejectedLimitExceeded", metrics, state);
    }
    if test_case.initial.tombstones.contains(&bundle.lineage) {
        return result("rejectedStaleEpochNonpersisted", metrics, state);
    }
    if let Some(alias) = &bundle.insert_alias {
        if test_case.initial.aliases.iter().any(|stored| {
            stored.alias == alias.alias && stored.final_lineage != alias.final_lineage
        }) {
            state.outer_settlements += 1;
            return result("rejectedIdentityConflict", metrics, state);
        }
    }
    for member in &bundle.members {
        let decoded = decode_group(&member.full_hex).expect("validated group");
        if test_case.initial.actors.iter().any(|binding| {
            binding.lineage == bundle.lineage
                && binding.actor == decoded.actor
                && binding.authenticated_as != test_case.authenticated_as
        }) {
            state.outer_settlements += 1;
            return result("rejectedIdentityConflict", metrics, state);
        }
        if test_case.initial.groups.iter().any(|stored| {
            let stored_group = decode_group(&stored.full_hex).expect("validated group");
            stored.lineage == bundle.lineage
                && stored_group.group_id == decoded.group_id
                && (stored.full_hex != member.full_hex
                    || owner(&stored.owner_authenticated_as, &stored.owner_replay_id)
                        != owner(&test_case.authenticated_as, &bundle.replay_id))
        }) {
            state.outer_settlements += 1;
            return result("rejectedIdentityConflict", metrics, state);
        }
    }
    match bundle.handler.kind {
        HandlerKind::BareError => return result("nonterminalBareError", metrics, state),
        HandlerKind::PrivateAbortCaught => {
            return result("nonterminalPrivateAbort", metrics, state);
        }
        HandlerKind::ApplicationFailure => {
            state.outer_settlements += 1;
            return result("applicationRefused", metrics, state);
        }
        HandlerKind::Success | HandlerKind::SemanticFailure => {}
    }
    let expected_reached = if bundle.handler.kind == HandlerKind::SemanticFailure {
        (0..=bundle.handler.failing.expect("validated semantic failure")).collect::<Vec<_>>()
    } else {
        (0..bundle.members.len()).collect::<Vec<_>>()
    };
    if bundle.handler.reached != expected_reached {
        state.outer_settlements += 1;
        return result("applicationRefused", metrics, state);
    }
    let decoded_members = bundle
        .members
        .iter()
        .map(|member| decode_group(&member.full_hex).expect("validated group"))
        .collect::<Vec<_>>();
    let mut known_contexts = BTreeMap::<ContextKey, ContextState>::new();
    for group in test_case
        .initial
        .groups
        .iter()
        .map(|row| decode_group(&row.full_hex).expect("validated group"))
        .chain(decoded_members.iter().cloned())
    {
        register_context(
            &mut known_contexts,
            lineages,
            &bundle.lineage,
            group.epoch,
            BTreeMap::new(),
        );
    }
    for row in &test_case.initial.groups {
        if row.lineage != bundle.lineage || row.outcome != ReceiptOutcome::Applied {
            continue;
        }
        let group = decode_group(&row.full_hex).expect("validated group");
        let key = context_key(&row.lineage, group.epoch, &group.author_context_root);
        if let Some(context) = known_contexts.get(&key).cloned() {
            register_context(
                &mut known_contexts,
                lineages,
                &row.lineage,
                group.epoch,
                advance_context(&context, &group),
            );
        }
    }
    for (index, group) in decoded_members.iter().enumerate() {
        let exact_existing = test_case.initial.groups.iter().any(|row| {
            row.lineage == bundle.lineage && row.full_hex == bundle.members[index].full_hex
        });
        if exact_existing {
            continue;
        }
        let key = context_key(&bundle.lineage, group.epoch, &group.author_context_root);
        let Some(context) = known_contexts.get(&key).cloned() else {
            return result("nonterminalPrivateAbort", metrics, state);
        };
        register_context(
            &mut known_contexts,
            lineages,
            &bundle.lineage,
            group.epoch,
            advance_context(&context, group),
        );
    }
    match bundle.handler.race_at_commit {
        Some(RaceAtCommit::Tombstone) => {
            state.tombstones += 1;
            return result("rejectedStaleEpochNonpersisted", metrics, state);
        }
        Some(RaceAtCommit::AliasToOther) => {
            state.aliases += 1;
            state.outer_settlements += 1;
            return result("rejectedIdentityConflict", metrics, state);
        }
        None => {}
    }
    if bundle.handler.kind == HandlerKind::SemanticFailure {
        state.outer_settlements += 1;
        let reached = bundle.handler.reached.iter().collect::<BTreeSet<_>>();
        let admitted = bundle
            .members
            .iter()
            .enumerate()
            .filter(|(index, _)| reached.contains(index))
            .map(|(_, member)| member)
            .collect::<Vec<_>>();
        state.groups += admitted
            .iter()
            .filter(|member| {
                let group = decode_group(&member.full_hex).expect("validated group");
                !test_case.initial.groups.iter().any(|stored| {
                    stored.lineage == bundle.lineage
                        && decode_group(&stored.full_hex)
                            .expect("validated group")
                            .group_id
                            == group.group_id
                })
            })
            .count();
        let mut actors = test_case
            .initial
            .actors
            .iter()
            .map(|actor| actor_key(&actor.lineage, &actor.actor))
            .collect::<BTreeSet<_>>();
        actors.extend(admitted.iter().map(|member| {
            actor_key(
                &bundle.lineage,
                &decode_group(&member.full_hex)
                    .expect("validated group")
                    .actor,
            )
        }));
        state.actors = actors.len();
        return result("rejectedInvalidGroup", metrics, state);
    }
    state.outer_settlements += 1;
    let mut groups = test_case
        .initial
        .groups
        .iter()
        .map(|group| {
            group_key(
                &group.lineage,
                &decode_group(&group.full_hex)
                    .expect("validated group")
                    .group_id,
            )
        })
        .collect::<BTreeSet<_>>();
    let mut actors = test_case
        .initial
        .actors
        .iter()
        .map(|actor| actor_key(&actor.lineage, &actor.actor))
        .collect::<BTreeSet<_>>();
    for member in &bundle.members {
        let decoded = decode_group(&member.full_hex).expect("validated group");
        groups.insert(group_key(&bundle.lineage, &decoded.group_id));
        actors.insert(actor_key(&bundle.lineage, &decoded.actor));
    }
    state.groups = groups.len();
    state.actors = actors.len();
    if let Some(alias) = &bundle.insert_alias {
        if !test_case
            .initial
            .aliases
            .iter()
            .any(|stored| stored.alias == alias.alias)
        {
            state.aliases += 1;
        }
    }
    state.ordinary_writes = bundle.ordinary_writes;
    state.schedules = bundle.schedules;
    state.uploads = bundle.uploads;
    state.insert_allocations = u64::from(bundle.insert_alias.is_some());
    state.result_publications = 1;
    result("applied", metrics, state)
}

fn result(outcome: &str, metrics: Metrics, state: State) -> TransactionResult {
    TransactionResult {
        outcome: outcome.to_owned(),
        metrics,
        state,
    }
}

pub fn execute_local_transition(test_case: &LocalTransitionCase) -> LocalState {
    if test_case.crash_after == CrashAfter::None {
        LocalState {
            envelope: false,
            outcome: true,
            intent: true,
        }
    } else {
        LocalState {
            envelope: true,
            outcome: false,
            intent: false,
        }
    }
}

pub fn execute_feed_fold(
    test_case: &FeedFoldCase,
) -> Result<(Vec<FeedFoldAttemptResult>, FeedFoldFinal), String> {
    let mut feed = test_case
        .initial
        .feed
        .iter()
        .cloned()
        .map(|entry| (entry.id.clone(), entry))
        .collect::<BTreeMap<_, _>>();
    let mut checkpoints = test_case
        .initial
        .checkpoints
        .iter()
        .cloned()
        .map(|base| (base.id.clone(), base))
        .collect::<BTreeMap<_, _>>();
    let roots = test_case
        .initial
        .available_root_hashes
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    let settlements = test_case
        .initial
        .settlement_ids
        .iter()
        .cloned()
        .collect::<BTreeSet<_>>();
    let is_resolved = |base: &FoldBase| {
        base.ahead_members == 0
            && base
                .root_hashes
                .iter()
                .all(|root_hash| roots.contains(root_hash))
    };
    for base_id in &test_case.initial.retained_revision_base_ids {
        if !checkpoints.get(base_id).is_some_and(&is_resolved) {
            return Err("retained revision base is not self-contained".into());
        }
    }
    let mut attempts = Vec::new();
    for attempt in &test_case.attempts {
        if attempt.kind == FeedFoldKind::ExactRetry {
            if checkpoints.get(&attempt.checkpoint.id) != Some(&attempt.checkpoint)
                || feed.contains_key(&attempt.remove_feed_id)
            {
                return Err("feed-fold exact retry does not match committed publication".into());
            }
            attempts.push(FeedFoldAttemptResult {
                outcome: "exactRetry".into(),
                read_feed_ids: Vec::new(),
                removed_record_kinds: Vec::new(),
                documents_written: 0,
                documents_deleted: 0,
            });
            continue;
        }
        let deletion_safe = feed.get(&attempt.remove_feed_id).is_some_and(|entry| {
            is_resolved(&attempt.checkpoint)
                && canonical_decimal(&entry.committed_at).expect("validated commit timestamp")
                    <= canonical_decimal(&attempt.checkpoint.through_commit_ts)
                        .expect("validated checkpoint timestamp")
                && entry
                    .settlement_ids
                    .iter()
                    .all(|settlement_id| settlements.contains(settlement_id))
        });
        if !deletion_safe {
            attempts.push(FeedFoldAttemptResult {
                outcome: "compactionSkipped".into(),
                read_feed_ids: vec![attempt.remove_feed_id.clone()],
                removed_record_kinds: Vec::new(),
                documents_written: 0,
                documents_deleted: 0,
            });
            continue;
        }
        if attempt.fault == FeedFoldFault::BeforePublication {
            attempts.push(FeedFoldAttemptResult {
                outcome: "crashedBeforePublication".into(),
                read_feed_ids: vec![attempt.remove_feed_id.clone()],
                removed_record_kinds: Vec::new(),
                documents_written: 0,
                documents_deleted: 0,
            });
            continue;
        }
        let documents_written = usize::from(!checkpoints.contains_key(&attempt.checkpoint.id));
        checkpoints.insert(attempt.checkpoint.id.clone(), attempt.checkpoint.clone());
        feed.remove(&attempt.remove_feed_id);
        attempts.push(FeedFoldAttemptResult {
            outcome: if attempt.fault == FeedFoldFault::AfterPublicationResponseLost {
                "lostResponse".into()
            } else {
                "committed".into()
            },
            read_feed_ids: vec![attempt.remove_feed_id.clone()],
            removed_record_kinds: vec!["feedEntry".into()],
            documents_written,
            documents_deleted: 1,
        });
    }
    let lagging_install_base_id = checkpoints
        .values()
        .max_by(|left, right| {
            canonical_decimal(&left.through_commit_ts)
                .expect("validated timestamp")
                .cmp(&canonical_decimal(&right.through_commit_ts).expect("validated timestamp"))
                .then_with(|| left.id.as_bytes().cmp(right.id.as_bytes()))
        })
        .filter(|base| is_resolved(base))
        .map(|base| base.id.clone())
        .ok_or("lagging replica has no self-contained base")?;
    if checkpoints.values().any(|base| !is_resolved(base)) {
        return Err("checkpoint root is unresolved".into());
    }
    Ok((
        attempts,
        FeedFoldFinal {
            feed_ids: feed.into_keys().collect(),
            checkpoint_ids: checkpoints.into_keys().collect(),
            settlement_ids: settlements.into_iter().collect(),
            lagging_install_base_id,
            revision_restore_base_ids: test_case.initial.retained_revision_base_ids.clone(),
        },
    ))
}

#[derive(Clone)]
struct VersionRow {
    logical_key: String,
    from_commit_ts: u64,
    through_commit_ts: Option<u64>,
}

#[derive(Clone)]
struct RemovalFrame {
    node_index: usize,
    logical_node_key: String,
    next_child: usize,
}

const MAXIMUM_REMOVAL_CURSOR_FRAMES: usize = 528;

fn advance_removal_cursor(
    children: &[Vec<usize>],
    keys: &[String],
    stack: &mut Vec<RemovalFrame>,
    limit: usize,
    reject_as_preorder: bool,
) -> Result<(Vec<usize>, usize), String> {
    let mut visited = Vec::new();
    let mut maximum_frames = stack.len();
    while !stack.is_empty() && visited.len() < limit {
        let frame = stack.last_mut().expect("nonempty removal stack");
        let node_children = &children[frame.node_index];
        if frame.logical_node_key != keys[frame.node_index]
            || frame.next_child > usize::from(u16::MAX)
            || frame.next_child > node_children.len()
        {
            return Err("malformed canonical postorder cursor".into());
        }
        if reject_as_preorder && frame.next_child == 0 && !node_children.is_empty() {
            return Err("removal traversal deleted parent before children".into());
        }
        if frame.next_child < node_children.len() {
            let child_index = node_children[frame.next_child];
            frame.next_child += 1;
            stack.push(RemovalFrame {
                node_index: child_index,
                logical_node_key: keys[child_index].clone(),
                next_child: 0,
            });
            maximum_frames = maximum_frames.max(stack.len());
            if stack.len() > MAXIMUM_REMOVAL_CURSOR_FRAMES {
                return Err("removal cursor exceeds 528 frames".into());
            }
        } else {
            let frame = stack.pop().expect("nonempty removal stack");
            visited.push(frame.node_index);
        }
    }
    Ok((visited, maximum_frames))
}

fn gc_state_identity(current: &BTreeMap<String, VersionRow>) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"convex-crdt/gc-state-identity/v1\0");
    for (key, row) in current {
        hash.update(hex_bytes(key).expect("derived logical key"));
        hash.update(row.from_commit_ts.to_be_bytes());
    }
    hash.finalize().into()
}

fn retained_version_write(
    versions: &mut BTreeMap<(String, u64), VersionRow>,
    starts: &mut BTreeMap<String, Vec<u64>>,
    row: VersionRow,
) {
    let key = (row.logical_key.clone(), row.from_commit_ts);
    versions.insert(key, row.clone());
    let values = starts.entry(row.logical_key).or_default();
    if !values.contains(&row.from_commit_ts) {
        values.push(row.from_commit_ts);
        values.sort_unstable();
    }
}

fn retained_version_read(
    versions: &BTreeMap<(String, u64), VersionRow>,
    starts: &BTreeMap<String, Vec<u64>>,
    logical_key: &str,
    cut: u64,
) -> Option<VersionRow> {
    let values = starts.get(logical_key)?;
    let index = values.partition_point(|from| *from <= cut).checked_sub(1)?;
    let row = versions.get(&(logical_key.to_owned(), values[index]))?;
    row.through_commit_ts
        .is_some_and(|through| cut < through)
        .then(|| row.clone())
}

fn retained_version_delete(
    versions: &mut BTreeMap<(String, u64), VersionRow>,
    starts: &mut BTreeMap<String, Vec<u64>>,
    row: &VersionRow,
) -> Result<(), String> {
    versions
        .remove(&(row.logical_key.clone(), row.from_commit_ts))
        .ok_or("historical logical-node version disappeared")?;
    let values = starts
        .get_mut(&row.logical_key)
        .ok_or("historical logical-node index disappeared")?;
    let index = values
        .binary_search(&row.from_commit_ts)
        .map_err(|_| "historical logical-node index disappeared")?;
    values.remove(index);
    if values.is_empty() {
        starts.remove(&row.logical_key);
    }
    Ok(())
}

pub fn derive_representation_gc(
    test_case: &RepresentationGcCase,
    mutant: Option<&str>,
) -> Result<RepresentationGcResult, String> {
    let first_push_commit_ts =
        commit_ts_decimal(&test_case.first_push_commit_ts).expect("validated first push commitTs");
    let lineage = hex_bytes(&test_case.lineage_key_hex).expect("validated lineage key");
    let mut keys = vec![bytes_hex(&digest(&[
        b"convex-crdt/logical-node-root/v1\0",
        &[0],
        &lineage,
        &[1],
    ]))];
    for index in 1..test_case.existing_logical_keys {
        let parent_index = if index <= 128 {
            0
        } else {
            1 + (index - 129) / 2
        };
        let mut selector = 4_u16.to_be_bytes().to_vec();
        selector.extend_from_slice(
            &u32::try_from(index)
                .expect("fixture key index fits u32")
                .to_be_bytes(),
        );
        keys.push(bytes_hex(&digest(&[
            b"convex-crdt/logical-node-child/v1\0",
            &hex_bytes(&keys[parent_index]).expect("derived parent key"),
            &[2],
            &u16::try_from(selector.len())
                .expect("selector length fits u16")
                .to_be_bytes(),
            &selector,
        ])));
    }
    let mut current = keys
        .iter()
        .map(|key| {
            (
                key.clone(),
                VersionRow {
                    logical_key: key.clone(),
                    from_commit_ts: 1,
                    through_commit_ts: None,
                },
            )
        })
        .collect::<BTreeMap<_, _>>();
    let mut retained = Vec::<VersionRow>::new();
    let mut deleted_versions = 0;
    let mut maximum_committed_versions = 0;
    let mut maximum_affected_key_reads_per_push = 0;
    let mut maximum_affected_key_deletes_per_push = 0;
    let mut maximum_node_writes_per_push = 0;
    let mut intermediate_member_versions = 0;
    let mut rolled_back_attempts = 0;
    let mut pre_final_state_identity = [0_u8; 32];
    let mut post_final_state_identity = [0_u8; 32];
    let revision_cut = test_case
        .pins
        .iter()
        .find(|pin| pin.kind == RetentionPinKind::Revision)
        .map(|pin| commit_ts_decimal(&pin.cut_commit_ts).expect("validated revision cut"))
        .expect("revision pin");
    let active_origin_cut = test_case
        .pins
        .iter()
        .find(|pin| pin.kind == RetentionPinKind::ActiveOrigin)
        .map(|pin| commit_ts_decimal(&pin.cut_commit_ts).expect("validated origin cut"))
        .expect("active-origin pin");
    if revision_cut
        != first_push_commit_ts + u64::try_from(test_case.pushes - 2).expect("push count fits u64")
        || active_origin_cut
            != first_push_commit_ts
                + u64::try_from(test_case.pushes - 1).expect("push count fits u64")
    {
        return Err("retention pins must name transaction-boundary prefixes".into());
    }
    let pin_protects = |row: &VersionRow,
                        through: u64,
                        include_revision: bool,
                        include_active_origin: bool| {
        mutant != Some("ignorePins")
            && ((include_revision && row.from_commit_ts <= revision_cut && revision_cut < through)
                || (include_active_origin
                    && row.from_commit_ts <= active_origin_cut
                    && active_origin_cut < through))
    };
    let mut pin_race_retries = 0;
    for push in 0..test_case.pushes {
        let committed_at =
            first_push_commit_ts + u64::try_from(push).expect("fixture push index fits u64");
        let offset = push * test_case.logical_keys_per_push;
        let affected = keys
            .get(offset..offset + test_case.logical_keys_per_push)
            .expect("affected-key workload fits existing keys");
        let concurrent_revision = push == test_case.pushes - 1;
        if concurrent_revision {
            pre_final_state_identity = gc_state_identity(&current);
        }
        if concurrent_revision && mutant != Some("missConcurrentPin") {
            pin_race_retries += 1;
        }
        let mut reads = 0;
        let mut deletes = 0;
        let mut writes = 0;
        for key in affected {
            let mut prior = current.remove(key).expect("existing logical key");
            reads += if mutant == Some("unboundedPinScan") {
                1 + test_case.pins.len()
            } else {
                2
            };
            let protect_old = pin_protects(
                &prior,
                committed_at,
                concurrent_revision && mutant != Some("missConcurrentPin"),
                mutant == Some("retainOldForPostStatePin") && committed_at == active_origin_cut,
            );
            if mutant == Some("noReclamation") || protect_old {
                prior.through_commit_ts = Some(committed_at);
                retained.push(prior);
            } else {
                deleted_versions += 1;
                deletes += 1;
            }
            current.insert(
                key.clone(),
                VersionRow {
                    logical_key: key.clone(),
                    from_commit_ts: committed_at,
                    through_commit_ts: None,
                },
            );
            writes += 2;
        }
        if mutant == Some("intermediateMemberVersions") {
            let count = affected.len() * (test_case.members_per_push - 1);
            intermediate_member_versions += count;
            writes += count * 2;
        }
        maximum_affected_key_reads_per_push = maximum_affected_key_reads_per_push.max(reads);
        maximum_affected_key_deletes_per_push = maximum_affected_key_deletes_per_push.max(deletes);
        maximum_node_writes_per_push = maximum_node_writes_per_push.max(writes);
        maximum_committed_versions = maximum_committed_versions.max(current.len() + retained.len());
        if concurrent_revision {
            post_final_state_identity = gc_state_identity(&current);
        }
    }
    let revision_rows = retained
        .iter()
        .filter(|row| {
            row.through_commit_ts
                .is_some_and(|through| row.from_commit_ts <= revision_cut && revision_cut < through)
        })
        .cloned()
        .collect::<Vec<_>>();
    let pin_race_protected = revision_rows.len() == test_case.logical_keys_per_push;
    let mut retained_by_version = BTreeMap::<(String, u64), VersionRow>::new();
    let mut retained_starts = BTreeMap::<String, Vec<u64>>::new();
    for row in retained {
        retained_version_write(&mut retained_by_version, &mut retained_starts, row);
    }
    let mut removal_traversal_batches = 0;
    let mut maximum_removal_node_version_reads = 0;
    let mut maximum_removal_current_version_reads = 0;
    let mut maximum_removal_checkpoint_pin_reads = 0;
    let mut maximum_removal_root_pin_reads = 0;
    let mut maximum_removal_cursor_reads = 0;
    let mut maximum_removal_documents_read = 0;
    let mut maximum_removal_documents_written = 0;
    let mut maximum_removal_deletes = 0;
    let mut removal_reopens = 0;
    let mut removal_owner_present_after_completion = true;
    let mut removal_root_preserved_until_completion = true;
    let mut removal_postorder = true;
    let mut children = vec![Vec::<usize>::new(); keys.len()];
    for index in 1..keys.len() {
        let parent_index = if index <= 128 {
            0
        } else {
            1 + (index - 129) / 2
        };
        children[parent_index].push(index);
    }
    let wide_removal_node_children = children[0].len();
    let deep_node_count = if mutant == Some("cursorDepthOverflow") {
        529
    } else {
        528
    };
    let mut deep_keys = vec![keys[0].clone()];
    let mut deep_children = vec![Vec::<usize>::new(); deep_node_count];
    for index in 1..deep_node_count {
        let mut selector = 4_u16.to_be_bytes().to_vec();
        selector.extend_from_slice(
            &u32::try_from(index)
                .expect("depth index fits u32")
                .to_be_bytes(),
        );
        deep_keys.push(bytes_hex(&digest(&[
            b"convex-crdt/logical-node-child/v1\0",
            &hex_bytes(&deep_keys[index - 1]).expect("derived deep parent key"),
            &[2],
            &u16::try_from(selector.len())
                .expect("selector length fits u16")
                .to_be_bytes(),
            &selector,
        ])));
        deep_children[index - 1].push(index);
    }
    let mut deep_stack = vec![RemovalFrame {
        node_index: 0,
        logical_node_key: deep_keys[0].clone(),
        next_child: 0,
    }];
    let mut maximum_removal_cursor_frames = 0;
    while !deep_stack.is_empty() {
        let (_, maximum_frames) = advance_removal_cursor(
            &deep_children,
            &deep_keys,
            &mut deep_stack,
            test_case.removal_traversal_limit,
            false,
        )?;
        maximum_removal_cursor_frames = maximum_removal_cursor_frames.max(maximum_frames);
    }
    let deep_removal_cursor_accepted = maximum_removal_cursor_frames == 528;
    if mutant != Some("noReclamation") {
        let mut stack = vec![RemovalFrame {
            node_index: 0,
            logical_node_key: keys[0].clone(),
            next_child: 0,
        }];
        let mut crash_injected = false;
        let mut visited_count = 0;
        while !stack.is_empty() {
            let saved_stack = stack.clone();
            let (visited, _) = advance_removal_cursor(
                &children,
                &keys,
                &mut stack,
                test_case.removal_traversal_limit,
                mutant == Some("preorderDeletesParent"),
            )?;
            let mut node_version_reads = 0;
            let mut current_version_reads = 0;
            let checkpoint_pin_reads = 0;
            let mut root_pin_reads = 0;
            let cursor_reads = 1;
            let next_batch = removal_traversal_batches + 1;
            if !crash_injected && next_batch == test_case.crash_before_traversal_batch {
                crash_injected = true;
                rolled_back_attempts += 1;
                removal_reopens += 1;
                stack = saved_stack;
                if mutant == Some("malformedRemovalCursor") {
                    stack.last_mut().expect("saved removal cursor").next_child = 65_536;
                }
                if mutant == Some("partialCrash") {
                    removal_root_preserved_until_completion = false;
                    break;
                }
                continue;
            }
            removal_traversal_batches += 1;
            let mut documents_written = 0;
            let mut deletes = 0;
            for node_index in &visited {
                if *node_index == 0 && visited_count + visited.len() != keys.len() {
                    removal_postorder = false;
                    removal_root_preserved_until_completion = false;
                }
                let logical_node_key = &keys[*node_index];
                node_version_reads += 1;
                let historical = retained_version_read(
                    &retained_by_version,
                    &retained_starts,
                    logical_node_key,
                    revision_cut,
                );
                let row = if let Some(historical) = historical {
                    historical
                } else {
                    current
                        .get(logical_node_key)
                        .filter(|row| row.from_commit_ts <= revision_cut)
                        .cloned()
                        .ok_or("removal cut has no physical logical-node version")?
                };
                current_version_reads += 1;
                let current_row = current
                    .get(logical_node_key)
                    .ok_or("logical key has no current version")?;
                let through = row.through_commit_ts.unwrap_or(1_u64 << 63);
                let has_remaining_root_pin = pin_protects(&row, through, false, true);
                if has_remaining_root_pin {
                    root_pin_reads += 1;
                }
                if row.through_commit_ts.is_some() && !has_remaining_root_pin {
                    retained_version_delete(&mut retained_by_version, &mut retained_starts, &row)?;
                    deleted_versions += 1;
                    deletes += 1;
                    documents_written += 1;
                } else if row.through_commit_ts.is_none()
                    && row.from_commit_ts != current_row.from_commit_ts
                {
                    return Err("current logical-node version mismatch".into());
                }
            }
            documents_written += 1;
            visited_count += visited.len();
            maximum_removal_node_version_reads =
                maximum_removal_node_version_reads.max(node_version_reads);
            maximum_removal_current_version_reads =
                maximum_removal_current_version_reads.max(current_version_reads);
            maximum_removal_checkpoint_pin_reads =
                maximum_removal_checkpoint_pin_reads.max(checkpoint_pin_reads);
            maximum_removal_root_pin_reads = maximum_removal_root_pin_reads.max(root_pin_reads);
            maximum_removal_cursor_reads = maximum_removal_cursor_reads.max(cursor_reads);
            maximum_removal_documents_read = maximum_removal_documents_read.max(
                node_version_reads
                    + current_version_reads
                    + checkpoint_pin_reads
                    + root_pin_reads
                    + cursor_reads,
            );
            maximum_removal_deletes = maximum_removal_deletes.max(deletes);
            maximum_removal_documents_written =
                maximum_removal_documents_written.max(documents_written);
        }
        if stack.is_empty() {
            removal_owner_present_after_completion = false;
        }
    }

    let identical_ref = "ab".repeat(32);
    let mut duplicate_occurrences = BTreeMap::from([
        (keys[0].clone(), identical_ref.clone()),
        (keys[1].clone(), identical_ref.clone()),
    ]);
    if mutant == Some("byRefRemoval") {
        duplicate_occurrences.retain(|_, node_ref| node_ref != &identical_ref);
    } else {
        duplicate_occurrences.remove(&keys[0]);
    }
    let duplicate_node_ref_logical_key_safe = !duplicate_occurrences.contains_key(&keys[0])
        && duplicate_occurrences.contains_key(&keys[1]);

    let same_key_probe = &test_case.same_logical_key_probe;
    let same_key_logical_key = keys
        .get(same_key_probe.logical_key_index)
        .ok_or("same-key probe logical key is out of range")?
        .clone();
    let same_key_versions = same_key_probe
        .versions
        .iter()
        .map(|version| {
            Ok(VersionRow {
                logical_key: same_key_logical_key.clone(),
                from_commit_ts: commit_ts_decimal(&version.from_commit_ts)?,
                through_commit_ts: version
                    .through_commit_ts
                    .as_ref()
                    .map(|through| commit_ts_decimal(through))
                    .transpose()?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    for (index, row) in same_key_versions.iter().enumerate() {
        if index > 0 && same_key_versions[index - 1].through_commit_ts != Some(row.from_commit_ts) {
            return Err("same-key probe versions must be contiguous".into());
        }
        if row
            .through_commit_ts
            .is_some_and(|through| row.from_commit_ts >= through)
        {
            return Err("same-key probe version interval is empty".into());
        }
    }
    if same_key_versions
        .last()
        .and_then(|row| row.through_commit_ts)
        .is_some()
    {
        return Err("same-key probe must end in the current version".into());
    }
    let probe_storage_key = |row: &VersionRow| {
        if mutant == Some("collapseHistoricalByLogicalKey") {
            row.logical_key.clone()
        } else {
            format!("{}:{}", row.logical_key, row.from_commit_ts)
        }
    };
    let mut same_key_store = BTreeMap::<String, VersionRow>::new();
    let mut same_key_starts = Vec::new();
    for row in &same_key_versions {
        same_key_store.insert(probe_storage_key(row), row.clone());
        same_key_starts.push(row.from_commit_ts);
    }
    let mut same_logical_key_version_reads = 0;
    let select_same_key_version =
        |cut: u64, reads: &mut usize, store: &BTreeMap<String, VersionRow>| {
            let index = same_key_starts
                .partition_point(|from| *from <= cut)
                .checked_sub(1)?;
            let expected = &same_key_versions[index];
            let row = store.get(&probe_storage_key(expected));
            if row.is_some() {
                *reads += 1;
            }
            row.filter(|row| {
                row.from_commit_ts <= cut
                    && row.through_commit_ts.is_none_or(|through| cut < through)
            })
            .cloned()
        };
    let remove_cut = commit_ts_decimal(&same_key_probe.remove_cut_commit_ts)?;
    if same_key_probe.retained_cuts.len() != 2
        || same_key_probe.retained_kinds != ["revision", "checkpoint"]
        || remove_cut != commit_ts_decimal(&same_key_probe.retained_cuts[0])?
    {
        return Err("same-key probe must name two retained cuts and remove the first".into());
    }
    let removed_same_key_version = select_same_key_version(
        remove_cut,
        &mut same_logical_key_version_reads,
        &same_key_store,
    );
    if let Some(row) = &removed_same_key_version {
        same_key_store.remove(&probe_storage_key(row));
    }
    let surviving_historical = select_same_key_version(
        commit_ts_decimal(&same_key_probe.retained_cuts[1])?,
        &mut same_logical_key_version_reads,
        &same_key_store,
    );
    let surviving_current = select_same_key_version(
        same_key_versions
            .last()
            .expect("probe current")
            .from_commit_ts,
        &mut same_logical_key_version_reads,
        &same_key_store,
    );
    let same_logical_key_historical_versions = same_key_store
        .values()
        .filter(|row| row.through_commit_ts.is_some())
        .count()
        + usize::from(
            removed_same_key_version
                .as_ref()
                .is_some_and(|row| row.through_commit_ts.is_some()),
        );
    let single_owner_removal_safe = removed_same_key_version
        .as_ref()
        .is_some_and(|row| row.from_commit_ts == same_key_versions[0].from_commit_ts)
        && surviving_historical
            .as_ref()
            .is_some_and(|row| row.from_commit_ts == same_key_versions[1].from_commit_ts)
        && surviving_current.as_ref().is_some_and(|row| {
            row.from_commit_ts
                == same_key_versions
                    .last()
                    .expect("probe current")
                    .from_commit_ts
        })
        && !same_key_store.contains_key(&probe_storage_key(&same_key_versions[0]));
    let checkpoint_version_survives_single_owner_removal = same_key_probe.retained_kinds[1]
        == "checkpoint"
        && surviving_historical
            .as_ref()
            .is_some_and(|row| row.from_commit_ts == same_key_versions[1].from_commit_ts);

    let probe_commit_ts = active_origin_cut + 1;
    let probe_key = &keys[0];
    let mut probe_prior = current.remove(probe_key).expect("probe key exists");
    if pin_protects(&probe_prior, probe_commit_ts, false, true) {
        probe_prior.through_commit_ts = Some(probe_commit_ts);
        retained_version_write(&mut retained_by_version, &mut retained_starts, probe_prior);
    } else {
        deleted_versions += 1;
    }
    current.insert(
        probe_key.clone(),
        VersionRow {
            logical_key: probe_key.clone(),
            from_commit_ts: probe_commit_ts,
            through_commit_ts: None,
        },
    );
    maximum_committed_versions =
        maximum_committed_versions.max(current.len() + retained_by_version.len());
    Ok(RepresentationGcResult {
        committed_pushes: test_case.pushes,
        coalesced_members: test_case.pushes * test_case.members_per_push,
        intermediate_member_versions,
        rolled_back_attempts,
        current_versions: current.len(),
        retained_historical_versions: retained_by_version.len(),
        total_versions: current.len() + retained_by_version.len(),
        deleted_versions,
        maximum_committed_versions,
        maximum_affected_key_reads_per_push,
        maximum_affected_key_deletes_per_push,
        maximum_node_writes_per_push,
        removal_traversal_batches,
        maximum_removal_node_version_reads,
        maximum_removal_current_version_reads,
        maximum_removal_checkpoint_pin_reads,
        maximum_removal_root_pin_reads,
        maximum_removal_cursor_reads,
        maximum_removal_documents_read,
        maximum_removal_documents_written,
        maximum_removal_deletes,
        removal_reopens,
        maximum_removal_cursor_frames,
        wide_removal_node_children,
        deep_removal_cursor_accepted,
        duplicate_node_ref_logical_key_safe,
        same_logical_key_historical_versions,
        same_logical_key_version_reads,
        single_owner_removal_safe,
        checkpoint_version_survives_single_owner_removal,
        removal_root_preserved_until_completion,
        removal_postorder,
        revision_readable_after_removal: false,
        removal_owner_present_after_completion,
        active_origin_version_survives: retained_by_version.values().any(|row| {
            row.through_commit_ts.is_some_and(|through| {
                row.from_commit_ts <= active_origin_cut && active_origin_cut < through
            })
        }),
        pin_race_retries,
        pin_race_protected,
        same_transaction_post_state_pin_uses_replacement: (if mutant
            == Some("retainOldForPostStatePin")
        {
            pre_final_state_identity
        } else {
            post_final_state_identity
        }) == post_final_state_identity,
        unresolved_commit_ts_reads: usize::from(mutant == Some("compareUnresolvedCommitTs")),
        source_body_reads: usize::from(mutant == Some("sourceLookup")) * test_case.pushes,
        shared_head_writes: usize::from(mutant == Some("sharedRefcount")) * test_case.pushes,
    })
}

#[derive(Clone)]
struct PatriciaEntry {
    actor: [u8; 16],
    counter: u64,
    height: u64,
}

struct PatriciaNode {
    node_ref: [u8; 32],
    bytes: Vec<u8>,
    semantic_hash: [u8; 32],
    maximum_height: u64,
    prefix_bits: Option<usize>,
    actor: Option<[u8; 16]>,
    children: Option<(Box<Self>, Box<Self>)>,
}

fn digest(parts: &[&[u8]]) -> [u8; 32] {
    let mut digest = Sha256::new();
    for part in parts {
        digest.update(part);
    }
    digest.finalize().into()
}

fn bytes_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn patricia_bit(actor: &[u8; 16], depth: usize) -> u8 {
    (actor[depth / 8] >> (7 - depth % 8)) & 1
}

fn empty_clock_hashes() -> Vec<[u8; 32]> {
    (0_u8..=128).map(|depth| digest(&[&[2, depth]])).collect()
}

fn singleton_semantic(entry: &PatriciaEntry, start_depth: usize, empty: &[[u8; 32]]) -> [u8; 32] {
    let mut value = digest(&[
        &[0],
        &entry.actor,
        &entry.counter.to_be_bytes(),
        &entry.height.to_be_bytes(),
    ]);
    for depth in (start_depth..128).rev() {
        let maximum_height = entry.height.to_be_bytes();
        value = if patricia_bit(&entry.actor, depth) == 0 {
            digest(&[
                &[1, u8::try_from(depth).expect("depth")],
                &value,
                &empty[depth + 1],
                &maximum_height,
            ])
        } else {
            digest(&[
                &[1, u8::try_from(depth).expect("depth")],
                &empty[depth + 1],
                &value,
                &maximum_height,
            ])
        };
    }
    value
}

fn build_patricia(
    entries: &[PatriciaEntry],
    start_depth: usize,
    empty: &[[u8; 32]],
) -> PatriciaNode {
    assert!(
        !entries.is_empty(),
        "Patricia nodes never encode empty subtrees"
    );
    if entries.len() == 1 {
        let entry = &entries[0];
        let mut bytes = b"convex-crdt/clock-patricia-leaf/v1\0".to_vec();
        bytes.extend_from_slice(&entry.actor);
        bytes.extend_from_slice(&entry.counter.to_be_bytes());
        bytes.extend_from_slice(&entry.height.to_be_bytes());
        let node_ref = digest(&[
            b"convex-crdt/clock-patricia-node-ref/v1\0",
            &u32::try_from(bytes.len())
                .expect("node length")
                .to_be_bytes(),
            &bytes,
        ]);
        return PatriciaNode {
            node_ref,
            bytes,
            semantic_hash: singleton_semantic(entry, start_depth, empty),
            maximum_height: entry.height,
            prefix_bits: None,
            actor: Some(entry.actor),
            children: None,
        };
    }
    let mut divergence = start_depth;
    while divergence < 128
        && entries.iter().all(|entry| {
            patricia_bit(&entry.actor, divergence) == patricia_bit(&entries[0].actor, divergence)
        })
    {
        divergence += 1;
    }
    assert!(divergence < 128, "duplicate Patricia actor");
    let split = entries.partition_point(|entry| patricia_bit(&entry.actor, divergence) == 0);
    let left = build_patricia(&entries[..split], divergence + 1, empty);
    let right = build_patricia(&entries[split..], divergence + 1, empty);
    let prefix_len = divergence.div_ceil(8);
    let mut prefix = entries[0].actor[..prefix_len].to_vec();
    if divergence % 8 != 0 {
        *prefix.last_mut().expect("nonempty prefix") &= 0xff << (8 - divergence % 8);
    }
    let mut bytes = b"convex-crdt/clock-patricia-branch/v1\0".to_vec();
    bytes.push(u8::try_from(divergence).expect("branch depth"));
    bytes.push(u8::try_from(prefix.len()).expect("prefix length"));
    bytes.extend_from_slice(&prefix);
    for child in [&left, &right] {
        bytes.extend_from_slice(&child.node_ref);
        bytes.extend_from_slice(&child.semantic_hash);
        bytes.extend_from_slice(&child.maximum_height.to_be_bytes());
    }
    let node_ref = digest(&[
        b"convex-crdt/clock-patricia-node-ref/v1\0",
        &u32::try_from(bytes.len())
            .expect("node length")
            .to_be_bytes(),
        &bytes,
    ]);
    let maximum_height = left.maximum_height.max(right.maximum_height);
    let maximum_height_bytes = maximum_height.to_be_bytes();
    let mut semantic_hash = digest(&[
        &[1, u8::try_from(divergence).expect("depth")],
        &left.semantic_hash,
        &right.semantic_hash,
        &maximum_height_bytes,
    ]);
    // The physical branch compresses the common prefix, but its committed
    // summary is the exact full-depth sparse-tree hash. Reintroduce every
    // skipped unary level with the normative Empty(depth) ladder.
    for depth in (start_depth..divergence).rev() {
        semantic_hash = if patricia_bit(&entries[0].actor, depth) == 0 {
            digest(&[
                &[1, u8::try_from(depth).expect("depth")],
                &semantic_hash,
                &empty[depth + 1],
                &maximum_height_bytes,
            ])
        } else {
            digest(&[
                &[1, u8::try_from(depth).expect("depth")],
                &empty[depth + 1],
                &semantic_hash,
                &maximum_height_bytes,
            ])
        };
    }
    PatriciaNode {
        node_ref,
        bytes,
        semantic_hash,
        maximum_height,
        prefix_bits: Some(divergence),
        actor: None,
        children: Some((Box::new(left), Box::new(right))),
    }
}

fn first_patricia_actor(node: &PatriciaNode) -> [u8; 16] {
    if let Some(actor) = node.actor {
        actor
    } else {
        first_patricia_actor(&node.children.as_ref().expect("branch children").0)
    }
}

fn read_u64(bytes: &[u8]) -> u64 {
    u64::from_be_bytes(bytes.try_into().expect("u64 bytes"))
}

fn verify_patricia_node(
    node: &PatriciaNode,
    start_depth: usize,
    empty: &[[u8; 32]],
) -> Result<(), String> {
    let expected_ref = digest(&[
        b"convex-crdt/clock-patricia-node-ref/v1\0",
        &u32::try_from(node.bytes.len())
            .expect("node length")
            .to_be_bytes(),
        &node.bytes,
    ]);
    if expected_ref != node.node_ref {
        return Err("Patricia node summary verification failed: ref".into());
    }
    const LEAF: &[u8] = b"convex-crdt/clock-patricia-leaf/v1\0";
    const BRANCH: &[u8] = b"convex-crdt/clock-patricia-branch/v1\0";
    let Some((left, right)) = &node.children else {
        if node.bytes.len() != LEAF.len() + 32 || !node.bytes.starts_with(LEAF) {
            return Err("Patricia node summary verification failed: leaf framing".into());
        }
        let actor: [u8; 16] = node.bytes[LEAF.len()..LEAF.len() + 16]
            .try_into()
            .expect("actor bytes");
        let counter = read_u64(&node.bytes[LEAF.len() + 16..LEAF.len() + 24]);
        let height = read_u64(&node.bytes[LEAF.len() + 24..LEAF.len() + 32]);
        let entry = PatriciaEntry {
            actor,
            counter,
            height,
        };
        if node.actor != Some(actor)
            || node.maximum_height != height
            || node.semantic_hash != singleton_semantic(&entry, start_depth, empty)
        {
            return Err("Patricia node summary verification failed: leaf summary".into());
        }
        return Ok(());
    };
    if !node.bytes.starts_with(BRANCH) || node.bytes.len() < BRANCH.len() + 2 {
        return Err("Patricia node summary verification failed: branch domain".into());
    }
    let divergence = usize::from(node.bytes[BRANCH.len()]);
    let prefix_len = usize::from(node.bytes[BRANCH.len() + 1]);
    let header_len = BRANCH.len() + 2 + prefix_len;
    if divergence < start_depth
        || divergence >= 128
        || prefix_len != divergence.div_ceil(8)
        || node.bytes.len() != header_len + 144
        || node.prefix_bits != Some(divergence)
    {
        return Err("Patricia node summary verification failed: branch framing".into());
    }
    let representative = first_patricia_actor(left);
    let mut prefix = representative[..prefix_len].to_vec();
    if divergence % 8 != 0 {
        *prefix.last_mut().expect("prefix") &= 0xff << (8 - divergence % 8);
    }
    if node.bytes[BRANCH.len() + 2..header_len] != prefix {
        return Err("Patricia node summary verification failed: prefix".into());
    }
    let mut offset = header_len;
    for child in [left.as_ref(), right.as_ref()] {
        if node.bytes[offset..offset + 32] != child.node_ref
            || node.bytes[offset + 32..offset + 64] != child.semantic_hash
            || read_u64(&node.bytes[offset + 64..offset + 72]) != child.maximum_height
        {
            return Err("Patricia node summary verification failed: child summary".into());
        }
        offset += 72;
    }
    let maximum_height = left.maximum_height.max(right.maximum_height);
    let height_bytes = maximum_height.to_be_bytes();
    let mut semantic_hash = digest(&[
        &[1, u8::try_from(divergence).expect("depth")],
        &left.semantic_hash,
        &right.semantic_hash,
        &height_bytes,
    ]);
    for depth in (start_depth..divergence).rev() {
        semantic_hash = if patricia_bit(&representative, depth) == 0 {
            digest(&[
                &[1, u8::try_from(depth).expect("depth")],
                &semantic_hash,
                &empty[depth + 1],
                &height_bytes,
            ])
        } else {
            digest(&[
                &[1, u8::try_from(depth).expect("depth")],
                &empty[depth + 1],
                &semantic_hash,
                &height_bytes,
            ])
        };
    }
    if node.maximum_height != maximum_height || node.semantic_hash != semantic_hash {
        return Err("Patricia node summary verification failed: semantic summary".into());
    }
    Ok(())
}

fn verify_patricia_tree(
    node: &PatriciaNode,
    start_depth: usize,
    empty: &[[u8; 32]],
) -> Result<(), String> {
    verify_patricia_node(node, start_depth, empty)?;
    let Some((left, right)) = &node.children else {
        return Ok(());
    };
    let divergence = node.prefix_bits.expect("branch prefix");
    if patricia_bit(&first_patricia_actor(left), divergence) != 0
        || patricia_bit(&first_patricia_actor(right), divergence) != 1
    {
        return Err("Patricia node summary verification failed: child routing".into());
    }
    verify_patricia_tree(left, divergence + 1, empty)?;
    verify_patricia_tree(right, divergence + 1, empty)
}

fn collect_patricia(node: &PatriciaNode, refs: &mut BTreeSet<[u8; 32]>) {
    refs.insert(node.node_ref);
    if let Some((left, right)) = &node.children {
        collect_patricia(left, refs);
        collect_patricia(right, refs);
    }
}

fn collect_patricia_path(node: &PatriciaNode, actor: &[u8; 16], refs: &mut BTreeSet<[u8; 32]>) {
    refs.insert(node.node_ref);
    if let Some((left, right)) = &node.children {
        let depth = node.prefix_bits.expect("branch prefix");
        collect_patricia_path(
            if patricia_bit(actor, depth) == 0 {
                left
            } else {
                right
            },
            actor,
            refs,
        );
    } else {
        assert_eq!(node.actor.as_ref(), Some(actor), "Patricia leaf actor");
    }
}

fn patricia_path_length(node: &PatriciaNode, actor: &[u8; 16]) -> usize {
    node.children.as_ref().map_or(1, |(left, right)| {
        let depth = node.prefix_bits.expect("branch prefix");
        1 + patricia_path_length(
            if patricia_bit(actor, depth) == 0 {
                left
            } else {
                right
            },
            actor,
        )
    })
}

fn patricia_entries(test_case: &ClockPatriciaCase) -> Vec<PatriciaEntry> {
    let seed = (0..test_case.actor_seed_hex.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&test_case.actor_seed_hex[index..index + 2], 16).unwrap())
        .collect::<Vec<_>>();
    let mut entries = (0..test_case.actor_count)
        .map(|index| {
            let actor_hash = digest(&[
                b"convex-crdt/clock-patricia-fixture-actor/v1\0",
                &seed,
                &u32::try_from(index).expect("actor index").to_be_bytes(),
            ]);
            PatriciaEntry {
                actor: actor_hash[..16].try_into().expect("actor width"),
                counter: u64::try_from(index + 1).expect("counter"),
                height: u64::try_from(index % 257 + 1).expect("height"),
            }
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.actor);
    entries
}

pub fn derive_clock_patricia(
    test_case: &ClockPatriciaCase,
    mutant: Option<&str>,
) -> Result<ClockPatriciaResult, String> {
    let empty = empty_clock_hashes();
    let entries = patricia_entries(test_case);
    let validation_entries = if matches!(mutant, Some("fakeSummary" | "corruptNode")) {
        &entries[..2]
    } else if mutant == Some("corruptDeepNode") {
        &entries[..4]
    } else {
        &entries
    };
    let mut root = build_patricia(validation_entries, 0, &empty);
    if mutant == Some("fakeSummary") {
        let branch_len = b"convex-crdt/clock-patricia-branch/v1\0".len();
        let prefix_len = usize::from(root.bytes[branch_len + 1]);
        root.bytes[branch_len + 2 + prefix_len + 32] ^= 1;
        root.node_ref = digest(&[
            b"convex-crdt/clock-patricia-node-ref/v1\0",
            &u32::try_from(root.bytes.len())
                .expect("node length")
                .to_be_bytes(),
            &root.bytes,
        ]);
    } else if mutant == Some("corruptNode") {
        let last = root.bytes.len() - 1;
        root.bytes[last] ^= 1;
    } else if mutant == Some("corruptDeepNode") {
        let child = &mut root
            .children
            .as_mut()
            .expect("deep corruption requires a branch")
            .0;
        let last = child.bytes.len() - 1;
        child.bytes[last] ^= 1;
    }
    verify_patricia_tree(&root, 0, &empty)?;
    let mut node_refs = BTreeSet::new();
    collect_patricia(&root, &mut node_refs);
    if mutant == Some("full129Rows") {
        let mut read_refs = BTreeSet::new();
        for entry in &entries[..test_case.changed_actors_per_receipt] {
            collect_patricia_path(&root, &entry.actor, &mut read_refs);
        }
        let maximum_physical_path = entries
            .iter()
            .map(|entry| patricia_path_length(&root, &entry.actor))
            .max()
            .expect("actors");
        return Ok(ClockPatriciaResult {
            one_actor_physical_nodes: 129,
            actor_count: entries.len(),
            physical_nodes: entries.len() * 129,
            maximum_physical_path,
            changed_actors: test_case.changed_actors_per_receipt,
            receipt_physical_reads: read_refs.len(),
            receipt_physical_writes: test_case.changed_actors_per_receipt * 129,
            receipt_semantic_hash_work_upper_bound: test_case.changed_actors_per_receipt * 129,
            semantic_root_hash: bytes_hex(&root.semantic_hash),
            reordered_semantic_root_hash: bytes_hex(&root.semantic_hash),
        });
    }
    let changed = &entries[..test_case.changed_actors_per_receipt];
    let mut after_entries = entries.clone();
    let changed_actors = changed
        .iter()
        .map(|entry| entry.actor)
        .collect::<BTreeSet<_>>();
    for entry in &mut after_entries {
        if changed_actors.contains(&entry.actor) {
            entry.counter += 1;
            entry.height += 1;
        }
    }
    let after = build_patricia(&after_entries, 0, &empty);
    let mut after_refs = BTreeSet::new();
    collect_patricia(&after, &mut after_refs);
    let mut read_refs = BTreeSet::new();
    for entry in changed {
        collect_patricia_path(&root, &entry.actor, &mut read_refs);
    }
    let writes = after_refs.difference(&node_refs).count();
    let maximum_physical_path = entries
        .iter()
        .map(|entry| patricia_path_length(&root, &entry.actor))
        .max()
        .expect("actors");
    let one_actor = build_patricia(&entries[..1], 0, &empty);
    let mut one_actor_refs = BTreeSet::new();
    collect_patricia(&one_actor, &mut one_actor_refs);
    Ok(ClockPatriciaResult {
        one_actor_physical_nodes: if mutant == Some("full129Rows") {
            129
        } else {
            one_actor_refs.len()
        },
        actor_count: entries.len(),
        physical_nodes: if mutant == Some("full129Rows") {
            entries.len() * 129
        } else {
            node_refs.len()
        },
        maximum_physical_path,
        changed_actors: changed_actors.len(),
        receipt_physical_reads: read_refs.len(),
        receipt_physical_writes: if mutant == Some("full129Rows") {
            test_case.changed_actors_per_receipt * 129
        } else {
            writes
        },
        receipt_semantic_hash_work_upper_bound: test_case.changed_actors_per_receipt * 129,
        semantic_root_hash: bytes_hex(&root.semantic_hash),
        reordered_semantic_root_hash: {
            let mut reordered = entries.iter().rev().cloned().collect::<Vec<_>>();
            reordered.sort_by_key(|entry| entry.actor);
            bytes_hex(&build_patricia(&reordered, 0, &empty).semantic_hash)
        },
    })
}

fn outer_fingerprint(claim: &OuterClaim) -> Vec<u8> {
    let mut digest = Sha256::new();
    digest.update(b"convex-crdt/durability-fixture-outer/v1\0");
    digest.update(claim.ordinary_writes.to_be_bytes());
    digest.update((claim.members.len() as u32).to_be_bytes());
    for member in &claim.members {
        let bytes = (0..member.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&member[index..index + 2], 16).expect("validated hex"))
            .collect::<Vec<_>>();
        digest.update((bytes.len() as u32).to_be_bytes());
        digest.update(bytes);
    }
    digest.finalize().to_vec()
}

pub fn classify_outer_retry(test_case: &OuterRetryCase) -> OuterRetryResult {
    let outcome = if owner(
        &test_case.stored.authenticated_as,
        &test_case.stored.replay_id,
    ) != owner(
        &test_case.attempt.authenticated_as,
        &test_case.attempt.replay_id,
    ) {
        "ownerConflict"
    } else if outer_fingerprint(&test_case.stored) != outer_fingerprint(&test_case.attempt) {
        "fingerprintConflict"
    } else {
        "exactRetry"
    };
    OuterRetryResult {
        outcome: outcome.into(),
        effect_executions: 0,
    }
}

pub fn execute_acknowledgement(test_case: &AcknowledgementCase) -> AcknowledgementResult {
    if test_case.response == ResponseDisposition::TransportFailure {
        return acknowledgement("transportFailure", test_case.host.is_some(), true);
    }
    let Some(authenticated_as) = &test_case.call_authenticated_as else {
        return acknowledgement("unauthenticated", test_case.host.is_some(), true);
    };
    let Some(host) = &test_case.host else {
        return acknowledgement("absent", false, test_case.retirement_crash);
    };
    let intent_owner = owner(
        &test_case.intent.authenticated_as,
        &test_case.intent.replay_id,
    );
    let call_owner = owner(authenticated_as, &test_case.intent.replay_id);
    let host_owner = owner(&host.authenticated_as, &host.replay_id);
    let (outcome, host_settlement) = if call_owner != intent_owner || host_owner != intent_owner {
        ("ownerConflict", true)
    } else if fingerprint(&host.full_hex) != fingerprint(&test_case.intent.full_hex) {
        ("fingerprintConflict", true)
    } else {
        ("deleted", false)
    };
    if test_case.response == ResponseDisposition::Malformed {
        return acknowledgement("malformedResponse", host_settlement, true);
    }
    let may_retire = outcome == "deleted" || outcome == "absent";
    acknowledgement(
        outcome,
        host_settlement,
        !may_retire || test_case.retirement_crash,
    )
}

fn acknowledgement(
    outcome: &str,
    host_settlement: bool,
    local_intent: bool,
) -> AcknowledgementResult {
    AcknowledgementResult {
        outcome: outcome.to_owned(),
        host_settlement,
        local_intent,
    }
}

pub fn execute_batch(batch: &BatchCase) -> Vec<String> {
    let mut remaining = batch.intents.iter().cloned().collect::<BTreeSet<_>>();
    for response in &batch.responses {
        if response.outcome == "deleted" || response.outcome == "absent" {
            remaining.remove(&response.intent);
        }
    }
    batch
        .intents
        .iter()
        .filter(|intent| remaining.contains(*intent))
        .cloned()
        .collect()
}
