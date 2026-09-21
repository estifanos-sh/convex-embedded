use crate::row::Row;
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};

use super::doc::{MergeFieldKind, MergeOperation, Order, RowChange};
use crate::store::FieldAt;
use crate::StorageError;

/// A read-set bound: a Convex value plus its inclusivity. Mirrors the wire `Bound`
/// (`{ value, inclusive }`) shared by the push read-set and pull read-range scope.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadBound {
    pub field: String,
    pub value: JsonValue,
    pub inclusive: bool,
    /// Rebind the physical value to hosted `db.vars.commitTs` before executing the range.
    pub commit_ts: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReadEquality {
    pub field: String,
    pub value: JsonValue,
    /// Distinguishes the logical timestamp marker from a literal maximum `i64`.
    pub commit_ts: bool,
}

/// An ephemeral export of a causal field. It is produced from the repository for a retained
/// revision or local Doc binding and is never persisted as an active document projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeMaterialization {
    pub field: String,
    pub kind: MergeFieldKind,
    pub bytes: Vec<u8>,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionCheckpoint {
    pub ordinal: usize,
    pub operation: RevisionCheckpointOperation,
    pub row_id: String,
    pub table: String,
    pub snapshots: Vec<MergeMaterialization>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionCheckpointOperation {
    Create,
    Retain,
}

/// What one declared merge field of a point-read row looked like to the optimistic run: the field
/// epoch it observed and the settled cursor the device had accepted at that moment. `cursor` is
/// `None` until the device accepts its first settled effect for the field; the wire object omits
/// the key entirely in that case (`{ field, epoch, cursor? }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReadWitness {
    pub field: String,
    pub epoch: i64,
    pub cursor: Option<String>,
}

/// One member of a mutation's read-set: the row or index range the optimistic run read, tagged
/// with the version (pull `seq` / adoption `logicalClock`) it observed. The server re-run raises a
/// conflict when any member advanced past `version` before it committed.
#[derive(Debug, Clone, PartialEq)]
pub enum BaseVersion {
    /// A point read; `version` is the row's `logicalClock`/seq.
    Point {
        table: String,
        id: String,
        version: f64,
        content_hash: String,
        /// One entry per declared merge field of the row, empty when the row declares none. The
        /// hosted replay raises `EMBEDDED_REBASE` when a foreign effect sits past this witness. The
        /// durable value is what the optimistic run read; the remote driver re-reads it from the
        /// local manifest at dispatch so a retry after the releasing pull carries what that pull
        /// integrated.
        merge: Vec<MergeReadWitness>,
    },
    /// An index-range read; `members` are the ids the range held at `version`.
    Range(Box<RangeVersion>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct RangeVersion {
    pub table: String,
    pub index: String,
    pub equality: Vec<ReadEquality>,
    pub limit: Option<usize>,
    pub lower: Option<ReadBound>,
    pub upper: Option<ReadBound>,
    pub order: Order,
    pub members_hash: String,
    pub members: Vec<String>,
    pub member_hashes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertRef {
    pub mutation_id: String,
    pub ordinal: usize,
    pub table: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RevisionCandidate {
    pub table: String,
    pub row_id: String,
    pub content: RevisionContent,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RevisionContent {
    Value(JsonValue),
    Deleted,
}

/// One immutable merge effect. Its payload is opaque Doc causal bytes; no materialized value,
/// sequence-derived base, or projection hash crosses this boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeWireOp {
    pub effect_id: String,
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub payload: Vec<u8>,
    pub hash: String,
    pub intent: JsonValue,
}

/// Immutable local causal-log entry. Its `payload` is owned only by the effect repository; field
/// manifests, origins, and queued envelopes retain this entry's identity and metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeEffectRecord {
    pub effect_id: String,
    /// Present only for effects originated locally. Remote applied effects are opaque causal
    /// bytes and do not disclose their author.
    pub actor_id: Option<String>,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub epoch: i64,
    pub payload: Vec<u8>,
    pub hash: String,
    /// Local outbound metadata. It is not invented for an effect pulled from the server.
    pub intent: Option<JsonValue>,
    pub status: MergeEffectStatus,
    pub append_cursor: Option<String>,
    pub created_time: i64,
}

impl MergeEffectRecord {
    #[must_use]
    pub fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
}

/// A byte-free reference from a field manifest to its immutable checkpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeCheckpointRef {
    pub hash: String,
    pub through_cursor: Option<String>,
}

/// Durable metadata for one hydrated merge field. Causal payload bytes live only in the checkpoint
/// and effect repositories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeFieldManifest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub epoch: i64,
    pub version: i64,
    pub frontier: Vec<u8>,
    pub accepted_frontier: Vec<u8>,
    pub accepted_cursor: Option<String>,
    pub checkpoint: Option<MergeCheckpointRef>,
    /// Whether this replica holds the field's history at this epoch — its own groups, or the
    /// hosted checkpoint and tail — rather than a manifest a pull disclosed without it. A field
    /// not held cannot be authored into: its groups would stand on a lineage the replica has
    /// never seen.
    pub held: bool,
}

impl MergeFieldManifest {
    #[must_use]
    pub fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }

    /// Moves the manifest to its next version; a version that cannot grow refuses the write.
    pub fn advance(&mut self) -> Result<(), StorageError> {
        self.version = self.version.checked_add(1).ok_or_else(|| {
            StorageError::Unsatisfiable("merge manifest version overflow".to_owned())
        })?;
        Ok(())
    }
}

pub struct MergeObservation {
    pub kind: MergeFieldKind,
    pub epoch: i64,
    pub version: i64,
    pub observation: JsonValue,
}

impl std::fmt::Debug for MergeObservation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MergeObservation")
            .field("kind", &self.kind)
            .field("epoch", &self.epoch)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl PartialEq for MergeObservation {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.epoch == other.epoch
            && self.version == other.version
            && crate::field::json_equal_iteratively(&self.observation, &other.observation)
    }
}

impl MergeObservation {
    #[must_use]
    pub fn into_json(mut self) -> String {
        let mut envelope = serde_json::Map::new();
        envelope.insert(
            "kind".to_owned(),
            JsonValue::String(self.kind.as_wire().to_owned()),
        );
        envelope.insert("epoch".to_owned(), JsonValue::from(self.epoch));
        envelope.insert("version".to_owned(), JsonValue::from(self.version));
        envelope.insert(
            "observation".to_owned(),
            std::mem::take(&mut self.observation),
        );
        crate::field::encode_json_iteratively(JsonValue::Object(envelope))
    }
}

impl Drop for MergeObservation {
    fn drop(&mut self) {
        crate::field::drop_json_iteratively(std::mem::take(&mut self.observation));
    }
}

pub struct MergeProjectedValue {
    value: JsonValue,
}

impl std::fmt::Debug for MergeProjectedValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_tuple("MergeProjectedValue").finish()
    }
}

impl MergeProjectedValue {
    #[must_use]
    pub fn decode(value: JsonValue) -> Self {
        Self { value }
    }

    #[must_use]
    pub fn as_json(&self) -> &JsonValue {
        &self.value
    }

    #[must_use]
    pub fn into_json(mut self) -> String {
        crate::field::encode_json_iteratively(std::mem::take(&mut self.value))
    }
}

impl PartialEq for MergeProjectedValue {
    fn eq(&self, other: &Self) -> bool {
        crate::field::json_equal_iteratively(&self.value, &other.value)
    }
}

impl PartialEq<JsonValue> for MergeProjectedValue {
    fn eq(&self, other: &JsonValue) -> bool {
        crate::field::json_equal_iteratively(&self.value, other)
    }
}

impl Drop for MergeProjectedValue {
    fn drop(&mut self) {
        crate::field::drop_json_iteratively(std::mem::take(&mut self.value));
    }
}

/// One immutable checkpoint payload belonging to a manifest epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeCheckpoint {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub epoch: i64,
    pub hash: String,
    pub through_cursor: Option<String>,
    pub bytes: Vec<u8>,
    pub created_time: i64,
}

impl MergeCheckpoint {
    #[must_use]
    pub fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
}

/// One bounded page of causal entries after a stable append-order cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeEffectPage {
    pub entries: Vec<MergeEffectRecord>,
    pub cursor: Option<MergeEffectCursor>,
    pub is_done: bool,
}

/// Resumption position for [`MergeEffectPage`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeEffectCursor {
    pub created_time: i64,
    pub effect_id: String,
    pub cursor: String,
}

/// One canonical write request for the immutable merge repository.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeRepositoryIntent {
    pub effect_id: String,
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub intent: MergeRepositoryIntentKind,
    pub created_time: i64,
}

impl MergeRepositoryIntent {
    #[must_use]
    pub fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
}

/// The semantic operations the repository may encode.
#[derive(Debug, Clone, PartialEq)]
pub enum MergeRepositoryIntentKind {
    Initializer {
        value: JsonValue,
    },
    Operation(MergeOperation),
    SeededOperation {
        operation: MergeOperation,
        seed: JsonValue,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeEffectStatus {
    /// Authored here; the deployment has not answered its push.
    Pending,
    /// The deployment applied it; where it sits in the field's log is learned from a pull, so
    /// it carries no cursor yet and hydrates after the applied prefix like a pending effect.
    Accepted,
    /// Held at a server cursor.
    Applied,
    Rejected,
}

impl MergeEffectStatus {
    #[must_use]
    pub const fn as_wire(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Accepted => "accepted",
            Self::Applied => "applied",
            Self::Rejected => "rejected",
        }
    }

    #[must_use]
    pub fn decode(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "accepted" => Some(Self::Accepted),
            "applied" => Some(Self::Applied),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MergeEffect {
    pub effect_id: String,
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub payload: Vec<u8>,
    pub hash: String,
    pub intent: JsonValue,
    /// Ephemeral transport preparation state. It is never serialized into a durable envelope or
    /// sent on the effect wire; causal payload bytes remain the only durable merge value.
    pub base_seq: i64,
    pub projection: JsonValue,
    pub projection_hash: String,
}

/// One immutable effect received from the authenticated causal pull endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMergeEffect {
    pub effect_id: String,
    pub cursor: String,
    pub payload: Vec<u8>,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMergeCheckpoint {
    pub bytes: Vec<u8>,
    pub hash: String,
    pub through_cursor: Option<String>,
}

/// One pulled causal field. `document_id` is the server document id; storage maps it to the local
/// id before installing its immutable checkpoint and applied tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMergeChange {
    pub table: String,
    pub document_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub epoch: i64,
    pub checkpoint: Option<RemoteMergeCheckpoint>,
    pub effects: Vec<RemoteMergeEffect>,
    pub accepted_cursor: Option<String>,
    /// A manifest disclosed without the field's history: the field exists, and this replica
    /// holds none of it until a subscription that discloses the field delivers it.
    pub lazy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRemoteWrite {
    pub table: String,
    pub id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub effect_id: String,
    pub payload: Vec<u8>,
    pub hash: String,
}

impl MergeFieldKind {
    /// The container kind at the root of a field of this kind.
    pub(crate) fn root(self) -> merge::protocol::ContainerKind {
        match self {
            Self::Count => merge::protocol::ContainerKind::Count,
            Self::Set => merge::protocol::ContainerKind::Set,
            Self::Doc => merge::protocol::ContainerKind::Map,
            Self::Text => merge::protocol::ContainerKind::Text,
        }
    }

    /// The `merge` `RowChange` / `mergeOps` wire spelling.
    #[must_use]
    pub fn as_wire(self) -> &'static str {
        match self {
            MergeFieldKind::Text => "text",
            MergeFieldKind::Count => "count",
            MergeFieldKind::Doc => "doc",
            MergeFieldKind::Set => "set",
        }
    }

    #[must_use]
    pub fn decode(value: &str) -> Option<MergeFieldKind> {
        match value {
            "text" => Some(MergeFieldKind::Text),
            "count" => Some(MergeFieldKind::Count),
            "doc" => Some(MergeFieldKind::Doc),
            "set" => Some(MergeFieldKind::Set),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeWireIdentity {
    pub schema_hash: String,
    pub module_graph_hash: String,
    pub contract_id: String,
}

/// One durable local mutation and its deterministic replay envelope.
#[derive(Debug, Clone, PartialEq)]
pub struct PushEnvelope {
    pub mutation_id: String,
    /// Durable idempotency key for this prepared replay attempt. The logical mutation id remains
    /// stable across a safe retry after the server rejects a stale prepared form.
    pub replay_id: String,
    /// Hash of the durable, unprepared mutation envelope. Unlike the hosted replay fingerprint,
    /// this does not change when merge bases and projections are prepared again.
    pub logical_fingerprint: String,
    pub commit_seq: i64,
    pub runtime: RuntimeWireIdentity,
    pub function: String,
    pub args: JsonValue,
    pub result_hash: String,
    pub id_paths: Vec<String>,
    pub mutation_time_hlc: f64,
    pub rng_seed: String,
    pub id_allocations: Vec<String>,
    pub local_schedule_ids: Vec<String>,
    pub inserts: Vec<InsertRef>,
    pub read_set: Vec<BaseVersion>,
    pub schedules: Vec<ScheduleRef>,
    pub uploads: Vec<UploadRef>,
    pub after_images: Vec<RevisionCandidate>,
    pub merge: Vec<MergeEffect>,
    pub revision_checkpoints: Vec<RevisionCheckpoint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleRef {
    pub mutation_id: String,
    pub ordinal: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadRef {
    pub mutation_id: String,
    pub ordinal: usize,
}

/// The server re-run verdict for one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Applied,
    Conflict,
    Rejected,
    Rebase,
}

impl PushOutcome {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Conflict => "conflict",
            Self::Rejected => "rejected",
            Self::Rebase => "rebase",
        }
    }

    #[must_use]
    pub fn decode(value: &str) -> Option<Self> {
        match value {
            "applied" => Some(Self::Applied),
            "conflict" => Some(Self::Conflict),
            "rejected" => Some(Self::Rejected),
            "rebase" => Some(Self::Rebase),
            _ => None,
        }
    }
}

/// The only public code a terminal rejected replay may carry.
///
/// Server-provided reasons are deliberately neither accepted nor retained: they are arbitrary
/// application text and must not cross the durable remote boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectionCode {
    Rejected,
    Divergence,
}

impl RejectionCode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rejected => "EMBEDDED_REJECTED",
            Self::Divergence => "EMBEDDED_DIVERGENCE",
        }
    }

    #[must_use]
    pub fn decode(value: &str) -> Option<Self> {
        match value {
            "EMBEDDED_REJECTED" => Some(Self::Rejected),
            "EMBEDDED_DIVERGENCE" => Some(Self::Divergence),
            _ => None,
        }
    }
}

/// Validated server verdict for one replay.
///
/// This is deliberately more specific than [`PushOutcome`]: a caller cannot pair `applied` with
/// an error code, cannot use an arbitrary conflict code, and cannot attach a rebase code to a
/// terminal settlement. It is created only by strict push-response decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushVerdict {
    Applied,
    Conflict,
    Rejected(RejectionCode),
    Rebase,
}

impl PushVerdict {
    #[must_use]
    pub fn outcome(self) -> PushOutcome {
        match self {
            Self::Applied => PushOutcome::Applied,
            Self::Conflict => PushOutcome::Conflict,
            Self::Rejected(_) => PushOutcome::Rejected,
            Self::Rebase => PushOutcome::Rebase,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettledInsert {
    pub ordinal: usize,
    pub table: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettledSchedule {
    pub ordinal: usize,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettledUpload {
    pub ordinal: usize,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettledRevision {
    pub table: String,
    pub row_id: String,
    pub rev_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettledMerge {
    pub effect_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AuthoritativeChange {
    Put {
        table: String,
        row_id: String,
        fields: JsonValue,
        plain_hash: String,
    },
    Delete {
        table: String,
        row_id: String,
        plain_hash: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct PushResponse {
    pub mutation_id: String,
    pub verdict: PushVerdict,
    /// The deployment's bounded explanation of a rejection. Diagnostic only: it is reported on the
    /// tick and never persisted, and the durable disposition stays the closed code.
    pub reason: Option<String>,
    pub inserts: Vec<SettledInsert>,
    pub schedules: Vec<SettledSchedule>,
    pub uploads: Vec<SettledUpload>,
    pub revisions: Vec<SettledRevision>,
    pub merge: Vec<SettledMerge>,
    pub authoritative: Vec<AuthoritativeChange>,
}

impl PushResponse {
    #[must_use]
    pub fn outcome(&self) -> PushOutcome {
        self.verdict.outcome()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitSource {
    Local,
    Remote,
    Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitChanges {
    Include,
    Omit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitPush {
    pub mutation_id: String,
    pub json: String,
    pub now_ms: i64,
    /// Resolve markers only under `afterImages[].value`, preserving the logical replay envelope.
    pub after_images_commit_ts: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitMutation {
    None,
    Existing {
        mutation_id: String,
        result: Option<String>,
    },
    Terminal {
        call: MutationCall,
        result: String,
        fresh: bool,
    },
}

/// Exact private metadata attached to a commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitOptions {
    pub source: CommitSource,
    pub mutation: CommitMutation,
    pub push: Option<CommitPush>,
    pub changes: CommitChanges,
    /// Request transaction-local allocation and substitution of `db.vars.commitTs`.
    /// The floor is store-global rather than identity or generation scoped.
    pub commit_ts: bool,
    /// Resolve the encoded terminal/existing result; omitted results pay no JSON parse.
    pub mutation_result_commit_ts: bool,
}

impl Default for CommitOptions {
    fn default() -> Self {
        Self {
            source: CommitSource::Local,
            mutation: CommitMutation::None,
            push: None,
            changes: CommitChanges::Include,
            commit_ts: false,
            mutation_result_commit_ts: false,
        }
    }
}

impl CommitOptions {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn decode(
        source: Option<&str>,
        mutation_id: Option<String>,
        mutation_name: Option<String>,
        mutation_args: Option<String>,
        mutation_result: Option<String>,
        push_json: Option<String>,
        push_now_ms: Option<i64>,
        mutation_is_fresh: bool,
        include_changes: bool,
    ) -> Option<Self> {
        let source = match source.unwrap_or("local") {
            "local" => CommitSource::Local,
            "remote" => CommitSource::Remote,
            "device" => CommitSource::Device,
            _ => return None,
        };
        let push = match (push_json, push_now_ms, mutation_id.as_ref()) {
            (None, None, _) => None,
            (Some(json), Some(now_ms), Some(mutation_id)) => Some(CommitPush {
                mutation_id: mutation_id.clone(),
                json,
                now_ms,
                after_images_commit_ts: false,
            }),
            _ => return None,
        };
        let mutation = match (
            mutation_id,
            mutation_name,
            mutation_args,
            mutation_result,
            mutation_is_fresh,
            push.is_some(),
        ) {
            (None, None, None, None, false, false) | (Some(_), None, None, None, false, true) => {
                CommitMutation::None
            }
            (Some(mutation_id), None, None, result, false, false) => CommitMutation::Existing {
                mutation_id,
                result,
            },
            (Some(mutation_id), Some(name), Some(args), Some(result), fresh, _) => {
                CommitMutation::Terminal {
                    call: MutationCall {
                        args,
                        mutation_id,
                        name,
                    },
                    result,
                    fresh,
                }
            }
            _ => return None,
        };
        if source != CommitSource::Local && (mutation != CommitMutation::None || push.is_some()) {
            return None;
        }
        Some(Self {
            source,
            mutation,
            push,
            changes: if include_changes {
                CommitChanges::Include
            } else {
                CommitChanges::Omit
            },
            commit_ts: false,
            mutation_result_commit_ts: false,
        })
    }

    #[must_use]
    pub fn remote() -> Self {
        Self {
            source: CommitSource::Remote,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn existing(mutation_id: impl Into<String>, result: Option<String>) -> Self {
        Self {
            mutation: CommitMutation::Existing {
                mutation_id: mutation_id.into(),
                result,
            },
            ..Self::default()
        }
    }

    #[must_use]
    pub fn terminal(
        call: MutationCall,
        result: impl Into<String>,
        fresh: bool,
        push: Option<CommitPush>,
    ) -> Self {
        Self {
            mutation: CommitMutation::Terminal {
                call,
                result: result.into(),
                fresh,
            },
            push,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn omit_changes(mut self) -> Self {
        self.changes = CommitChanges::Omit;
        self
    }

    #[must_use]
    pub fn is_local(&self) -> bool {
        self.source == CommitSource::Local
    }

    #[must_use]
    pub fn is_device(&self) -> bool {
        self.source == CommitSource::Device
    }

    #[must_use]
    pub fn includes_changes(&self) -> bool {
        self.changes == CommitChanges::Include
    }

    #[must_use]
    pub fn mutation_id(&self) -> Option<&str> {
        match &self.mutation {
            CommitMutation::None => None,
            CommitMutation::Existing { mutation_id, .. } => Some(mutation_id),
            CommitMutation::Terminal { call, .. } => Some(&call.mutation_id),
        }
    }

    #[must_use]
    pub fn mutation_result(&self) -> Option<&str> {
        match &self.mutation {
            CommitMutation::None => None,
            CommitMutation::Existing { result, .. } => result.as_deref(),
            CommitMutation::Terminal { result, .. } => Some(result),
        }
    }

    #[must_use]
    pub fn mutation_is_fresh(&self) -> bool {
        matches!(self.mutation, CommitMutation::Terminal { fresh: true, .. })
    }

    #[must_use]
    pub fn terminal_call(&self) -> Option<&MutationCall> {
        match &self.mutation {
            CommitMutation::Terminal { call, .. } => Some(call),
            _ => None,
        }
    }

    pub(crate) fn terminal_call_required(
        &self,
        mutation_id: &str,
    ) -> Result<(String, String), StorageError> {
        let call = self.terminal_call().ok_or_else(|| {
            StorageError::Unsatisfiable(format!(
                "mutation id {mutation_id} was committed before mutation_write"
            ))
        })?;
        Ok((call.name.clone(), call.args.clone()))
    }

    #[must_use]
    pub fn push(&self) -> Option<&CommitPush> {
        self.push.as_ref()
    }
}

/// Metadata returned after a batch commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitResult {
    pub commit_seq: i64,
    /// Allocated only for a transaction which requested `commit_ts`.
    pub commit_ts: Option<i64>,
    pub changed_tables: Vec<String>,
    pub changes: Vec<RowChange>,
    /// merge-field edits this local commit produced, each carrying the Doc update delta the driver
    /// carries verbatim on the one push (`PushCall.merge_ops`). Empty for remote-sourced
    /// commits and for commits with no collaborative-field edits.
    pub merge_ops: Vec<MergeWireOp>,
    /// The WAL has grown past [`crate::WAL_CHECKPOINT_FRAMES`] and the host should run
    /// [`crate::EmbeddedStore::wal_write`] as its next store job. The store never checkpoints on
    /// the commit path itself, so bounding the WAL under sustained writes is the host's turn to
    /// take, and this is the only signal it needs.
    pub wal_checkpoint_due: bool,
}

/// Durable mutation call metadata.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MutationCall {
    pub args: String,
    pub mutation_id: String,
    pub name: String,
}

/// Durable mutation state used to make local retries idempotent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutationRecord {
    pub commit_seq: Option<i64>,
    pub error: Option<String>,
    pub mutation_id: String,
    pub result: Option<String>,
    pub status: MutationStatus,
}

impl MutationRecord {
    pub(crate) fn decode(row: Row<'_>) -> Result<Self, StorageError> {
        let status_text = row.text(1)?;
        let status = MutationStatus::decode(&status_text).ok_or(StorageError::Decode {
            expected: "mutation status",
            index: 1,
            got: status_text,
        })?;
        Ok(Self {
            mutation_id: row.text(0)?,
            status,
            result: row.optional_text(2)?,
            error: row.optional_text(3)?,
            commit_seq: row.optional_int(4)?,
        })
    }
}

/// Durable mutation lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationStatus {
    Accepted,
    Committed,
    Failed,
}

impl MutationStatus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Committed => "committed",
            Self::Failed => "failed",
        }
    }

    #[must_use]
    pub fn decode(value: &str) -> Option<Self> {
        match value {
            "accepted" => Some(Self::Accepted),
            "committed" => Some(Self::Committed),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// Rows removed by `ledger_delete`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DeleteResult {
    pub commits_deleted: i64,
    pub mutations_deleted: i64,
}

/// A lowercase hex SHA-256 digest as the wire carries it.
#[derive(Clone, Copy)]
pub(crate) struct Sha256Hex<'a>(&'a str);

impl std::ops::Deref for Sha256Hex<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl<'a> Sha256Hex<'a> {
    pub(crate) fn decode(value: &'a str) -> Option<Self> {
        (value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')))
        .then_some(Self(value))
    }
}

impl MergeFieldManifest {
    /// Refuses a manifest whose key, epoch, version, accepted cursor, or checkpoint reference is
    /// malformed.
    pub(crate) fn decode(manifest: &Self) -> Result<&Self, StorageError> {
        FieldAt::decode(&manifest.at())?;
        if manifest.epoch < 0 || manifest.version < 1 {
            return Err(StorageError::Unsatisfiable(
                "merge manifest epoch must be nonnegative and version must be positive".to_owned(),
            ));
        }
        if manifest
            .accepted_cursor
            .as_deref()
            .is_some_and(str::is_empty)
            || manifest.checkpoint.as_ref().is_some_and(|reference| {
                Sha256Hex::decode(&reference.hash).is_none()
                    || reference
                        .through_cursor
                        .as_deref()
                        .is_some_and(str::is_empty)
            })
        {
            return Err(StorageError::Unsatisfiable(
                "merge manifest has an invalid checkpoint or accepted cursor".to_owned(),
            ));
        }
        Ok(manifest)
    }
}

impl MergeRepositoryIntent {
    /// Refuses an intent whose key, effect id, creation time, or actor does not fit its kind: an
    /// initializer is authored by the seed actor and nothing else is.
    pub(crate) fn decode(request: &Self) -> Result<&Self, StorageError> {
        FieldAt::decode(&request.at())?;
        if request.effect_id.is_empty() || request.created_time < 0 {
            return Err(StorageError::Unsatisfiable(
                "merge repository effect id and creation time are invalid".to_owned(),
            ));
        }
        let actor_id = request.actor_id.as_str();
        if crate::field::actor_id_bytes(actor_id).is_none() {
            return Err(StorageError::Unsatisfiable(
                "merge actor ID must be a nonzero lowercase 32-hex string".to_owned(),
            ));
        }
        match &request.intent {
            MergeRepositoryIntentKind::Initializer { .. }
                if actor_id != crate::field::SEED_ACTOR_ID =>
            {
                Err(StorageError::Unsatisfiable(
                    "merge initializer must use the reserved seed actor".to_owned(),
                ))
            }
            MergeRepositoryIntentKind::Operation(_)
            | MergeRepositoryIntentKind::SeededOperation { .. }
                if actor_id == crate::field::SEED_ACTOR_ID =>
            {
                Err(StorageError::Unsatisfiable(
                    "merge operation cannot use the reserved seed actor".to_owned(),
                ))
            }
            _ => Ok(request),
        }
    }
}

impl MergeCheckpoint {
    /// Refuses a checkpoint whose key, epoch, cursor, or content hash is invalid.
    pub(crate) fn decode(checkpoint: &Self) -> Result<&Self, StorageError> {
        FieldAt::decode(&checkpoint.at())?;
        if checkpoint.epoch < 0
            || checkpoint.created_time < 0
            || Sha256Hex::decode(&checkpoint.hash).is_none()
            || checkpoint
                .through_cursor
                .as_deref()
                .is_some_and(str::is_empty)
            || merge::bytes::hex(&Sha256::digest(&checkpoint.bytes)) != checkpoint.hash
        {
            return Err(StorageError::Unsatisfiable(
                "merge checkpoint identity, hash, or cursor is invalid".to_owned(),
            ));
        }
        Ok(checkpoint)
    }

    /// Whether two checkpoints of one epoch carry the same fold.
    pub(crate) fn matches(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.through_cursor == other.through_cursor
            && self.hash == other.hash
            && self.bytes == other.bytes
    }
}

impl MergeEffectRecord {
    /// Refuses an effect whose key, payload hash, cursor, or metadata does not fit its status.
    pub(crate) fn decode(effect: &Self) -> Result<&Self, StorageError> {
        FieldAt::decode(&effect.at())?;
        if effect.epoch < 0
            || effect.effect_id.is_empty()
            || effect.created_time < 0
            || effect.payload.is_empty()
            || Sha256Hex::decode(&effect.hash).is_none()
            || effect.append_cursor.as_deref().is_some_and(str::is_empty)
            || merge::bytes::hex(&Sha256::digest(&effect.payload)) != effect.hash
            || matches!(effect.status, MergeEffectStatus::Applied) != effect.append_cursor.is_some()
        {
            return Err(StorageError::Unsatisfiable(
                "merge effect identity or causal payload hash is invalid".to_owned(),
            ));
        }
        let local_metadata = effect
            .actor_id
            .as_deref()
            .is_some_and(|actor_id| crate::field::actor_id_bytes(actor_id).is_some())
            && effect.intent.is_some();
        let missing_metadata = effect.actor_id.is_none() && effect.intent.is_none();
        let valid_metadata = match effect.status {
            MergeEffectStatus::Pending
            | MergeEffectStatus::Accepted
            | MergeEffectStatus::Rejected => local_metadata,
            MergeEffectStatus::Applied => local_metadata || missing_metadata,
        };
        if !valid_metadata {
            return Err(StorageError::Unsatisfiable(
                "merge effect metadata does not match its status".to_owned(),
            ));
        }
        Ok(effect)
    }
}
