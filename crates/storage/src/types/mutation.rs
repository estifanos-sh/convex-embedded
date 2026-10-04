use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};

use super::doc::{MergeFieldKind, MergeOperation, RowChange};
use crate::store::FieldAt;
use crate::StorageError;

/// An ephemeral export of a causal field. It is produced from the repository for a retained
/// revision or local Doc binding and is never persisted as an active document projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeMaterialization {
    pub field: String,
    pub kind: MergeFieldKind,
    pub bytes: Vec<u8>,
    pub hash: String,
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
    pub(crate) fn at(&self) -> FieldAt<'_> {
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
    pub(crate) fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }

    /// Moves the manifest to its next version; a version that cannot grow refuses the write.
    pub(crate) fn advance(&mut self) -> Result<(), StorageError> {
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
    /// What this replica learned beside a state image since installing it (`merge::image::Learned`):
    /// the facts and contexts a held frame's witness names below the cut. Empty for a checkpoint of
    /// frames, and outside `hash`, which digests the deployment's bytes alone.
    pub learned: Vec<u8>,
    pub created_time: i64,
}

impl MergeCheckpoint {
    #[must_use]
    pub(crate) fn at(&self) -> FieldAt<'_> {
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
    pub(crate) fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
}

/// The semantic operations the repository may encode.
#[derive(Debug, Clone, PartialEq)]
pub enum MergeRepositoryIntentKind {
    Initializer {
        value: JsonValue,
        /// A document's seed: the plan the one shape-aware writer authors over the empty
        /// document. A value of any other kind seeds from itself.
        plan: Option<String>,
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
    pub(crate) fn decode(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "accepted" => Some(Self::Accepted),
            "applied" => Some(Self::Applied),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// One immutable effect received from the authenticated causal pull endpoint.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RemoteMergeEffect {
    pub effect_id: String,
    pub cursor: String,
    pub payload: Vec<u8>,
    pub hash: String,
    /// What a replica standing on a state image needs to resolve the payload's witnesses: the
    /// facts and contexts of the groups they name below the image's cut (`merge::image::Learned`).
    pub learned: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RemoteMergeCheckpoint {
    pub bytes: Vec<u8>,
    pub hash: String,
    pub through_cursor: Option<String>,
}

/// One pulled causal field. `document_id` is the server document id; storage maps it to the local
/// id before installing its immutable checkpoint and applied tail.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RemoteMergeChange {
    pub table: String,
    pub document_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub epoch: i64,
    /// The field's canonical lineage key: the one the deployment recorded first. The replica
    /// adopts it as the scope of every identity it names in this field.
    pub lineage: [u8; 32],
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitSource {
    Local,
    Remote,
    Device,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommitChanges {
    Include,
    Omit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitPush {
    pub(crate) mutation_id: String,
    pub(crate) json: String,
    pub(crate) now_ms: i64,
    /// Resolve markers only under `afterImages[].value`, preserving the logical replay envelope.
    pub after_images_commit_ts: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CommitMutation {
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
    pub(crate) source: CommitSource,
    pub(crate) mutation: CommitMutation,
    pub push: Option<CommitPush>,
    pub(crate) changes: CommitChanges,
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
    #[expect(
        clippy::too_many_arguments,
        reason = "one argument per field of the flat commit options the binding passes"
    )]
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
    pub(crate) fn is_local(&self) -> bool {
        self.source == CommitSource::Local
    }

    #[must_use]
    pub(crate) fn is_device(&self) -> bool {
        self.source == CommitSource::Device
    }

    #[must_use]
    pub(crate) fn includes_changes(&self) -> bool {
        self.changes == CommitChanges::Include
    }

    #[must_use]
    pub(crate) fn mutation_id(&self) -> Option<&str> {
        match &self.mutation {
            CommitMutation::None => None,
            CommitMutation::Existing { mutation_id, .. } => Some(mutation_id),
            CommitMutation::Terminal { call, .. } => Some(&call.mutation_id),
        }
    }

    #[must_use]
    pub(crate) fn mutation_result(&self) -> Option<&str> {
        match &self.mutation {
            CommitMutation::None => None,
            CommitMutation::Existing { result, .. } => result.as_deref(),
            CommitMutation::Terminal { result, .. } => Some(result),
        }
    }

    #[must_use]
    pub(crate) fn mutation_is_fresh(&self) -> bool {
        matches!(self.mutation, CommitMutation::Terminal { fresh: true, .. })
    }

    #[must_use]
    pub(crate) fn terminal_call(&self) -> Option<&MutationCall> {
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
    pub(crate) fn push(&self) -> Option<&CommitPush> {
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
    /// The engine's maintenance machine's answer to this commit: the budget in frames of one
    /// step the host queues behind the jobs already queued, or 0 for none. The commit already paid
    /// its own share of fold and merge work.
    pub maintenance: u64,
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

/// Durable mutation lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MutationStatus {
    Accepted,
    Committed,
    Failed,
    /// Committed locally, then settled by the deployment without being applied.
    Rejected,
}

impl MutationStatus {
    #[must_use]
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Committed => "committed",
            Self::Failed => "failed",
            Self::Rejected => "rejected",
        }
    }

    #[must_use]
    pub(crate) fn decode(value: &str) -> Option<Self> {
        match value {
            "accepted" => Some(Self::Accepted),
            "committed" => Some(Self::Committed),
            "failed" => Some(Self::Failed),
            "rejected" => Some(Self::Rejected),
            _ => None,
        }
    }
}

/// The zero-loss lifecycle of one acknowledged local write — a mutation and the field groups its
/// push envelope carries — decoded from the durable facts that survive a crash. It is the
/// fault-class contract of `docs/content/features/guarantees/+page.md`:
///
/// ```text
///   call ──accept──▶ (memory only) ──commit──▶ Queued ──apply──▶ Committed ──reclaim──▶ Absent
///                         │                    │ (replayed under replay_id)
///                         └──fail──▶ Failed    └──reject──▶ Rejected ──reclaim──▶ Absent
///   local-only commit, no push envelope ──────────────────────▶ Committed
/// ```
///
/// Acceptance is not durable: a crash before commit leaves `Absent`, and the caller was never
/// acknowledged. Commit writes rows, the mutation record, field groups, and the push envelope in
/// one transaction, so no crash leaves a partial `Queued`. A rejecting settlement records its
/// closed code on the mutation in the same transaction that re-roots its rows and marks its
/// field groups `Rejected`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disposition {
    /// No durable trace: never acknowledged here, or reclaimed after the deployment reported
    /// progress past it.
    Absent,
    /// The handler failed locally; nothing it wrote committed.
    Failed { error: String },
    /// Committed locally with its push envelope queued. The deployment has not settled it; after
    /// a restart the driver replays the same bytes under `replay_id`.
    Queued { commit_seq: i64, replay_id: String },
    /// Committed locally and no longer queued: applied by the deployment, or never replicated.
    Committed {
        commit_seq: i64,
        result: Option<String>,
    },
    /// Committed locally, then settled without being applied. `error` is the closed
    /// [`crate::Rejection`] as [`crate::Rejection::record`] spells it, an inadmissible append's
    /// refusal included; a same-id retry answers it instead of the local result.
    Rejected { commit_seq: i64, error: String },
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
