use sha2::{Digest as _, Sha256};

use super::doc::{MergeFieldKind, MergeOperation, RowChange};
use crate::store::FieldAt;
use crate::StorageError;

/// One immutable merge effect. Its payload is opaque Doc causal bytes; no materialized value,
/// sequence-derived base, or projection hash crosses this boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeWireOp {
    pub effect_id: EffectId,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub payload: Vec<u8>,
    pub hash: Digest,
    pub intent: value::Value,
}

/// A queued push, and the record of each merge effect it references, in its order.
#[derive(Debug, Clone, PartialEq)]
pub struct QueuedPush {
    pub push: super::push::Push,
    pub effects: Vec<MergeEffectRecord>,
}

/// Immutable local causal-log entry. Its `payload` is owned only by the effect repository; field
/// manifests, origins, and queued envelopes retain this entry's identity and metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeEffectRecord {
    pub effect_id: EffectId,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub payload: Vec<u8>,
    pub hash: Digest,
    /// Local outbound metadata. It is not invented for an effect pulled from the server.
    pub intent: Option<value::Value>,
    pub status: MergeEffectStatus,
    pub append_cursor: Option<i64>,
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
    pub hash: Digest,
    pub through_cursor: Option<i64>,
}

/// Durable metadata for one hydrated merge field. Causal payload bytes live only in the checkpoint
/// and effect repositories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeFieldManifest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub version: i64,
    pub accepted_cursor: Option<i64>,
    pub checkpoint: Option<MergeCheckpointRef>,
    /// Whether this replica holds the field's history — its own groups, or the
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

/// One immutable checkpoint payload of a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeCheckpoint {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub hash: Digest,
    pub through_cursor: Option<i64>,
    pub bytes: Vec<u8>,
    pub created_time: i64,
}

impl MergeCheckpoint {
    #[must_use]
    pub(crate) fn at(&self) -> FieldAt<'_> {
        FieldAt::new(&self.table, &self.row_id, &self.field)
    }
}

/// One canonical write request for the immutable merge repository.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeRepositoryIntent {
    pub effect_id: EffectId,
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
        value: value::Value,
        /// A document's seed: the plan the one shape-aware writer authors over the empty
        /// document. A value of any other kind seeds from itself.
        plan: Option<Vec<u8>>,
    },
    Operation(MergeOperation),
    SeededOperation {
        operation: MergeOperation,
        seed: value::Value,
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMergeEffect {
    pub effect_id: EffectId,
    pub cursor: i64,
    pub payload: Vec<u8>,
    pub hash: Digest,
    /// What a replica standing on a state image needs to resolve the payload's witnesses: the
    /// facts and contexts of the groups they name below the image's cut (`merge::image::Learned`).
    pub learned: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMergeCheckpoint {
    /// The staging its verified chunks were written to as they arrived
    /// (`store.remote().image()`), which the page write that installs it moves into the field.
    pub staged: [u8; 16],
    /// The bytes the image declares, which its staged chunks hold exactly.
    pub size: usize,
    pub hash: Digest,
    pub through_cursor: Option<i64>,
}

/// One pulled causal field. `document_id` is the server document id; storage maps it to the local
/// id before installing its immutable checkpoint and applied tail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMergeChange {
    pub table: String,
    pub document_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    /// The field's canonical lineage key: the one the deployment recorded first. The replica
    /// adopts it as the scope of every identity it names in this field.
    pub lineage: [u8; 32],
    pub checkpoint: Option<RemoteMergeCheckpoint>,
    pub effects: Vec<RemoteMergeEffect>,
    pub accepted_cursor: Option<i64>,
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
    pub effect_id: EffectId,
    pub payload: Vec<u8>,
    pub hash: Digest,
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

#[derive(Debug, Clone, PartialEq)]
pub struct CommitPush {
    pub(crate) mutation_id: String,
    pub(crate) record: super::push::Push,
    pub(crate) now_ms: i64,
    /// Resolve markers only in each after-image's value, preserving the logical replay record.
    pub after_images_commit_ts: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CommitMutation {
    None,
    Terminal {
        call: MutationCall,
        result: value::Value,
    },
}

/// Exact private metadata attached to a commit.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitOptions {
    pub(crate) source: CommitSource,
    pub(crate) mutation: CommitMutation,
    pub push: Option<CommitPush>,
    pub(crate) changes: CommitChanges,
    /// Request transaction-local allocation and substitution of `db.vars.commitTs`.
    /// The floor is store-global rather than identity or generation scoped.
    pub commit_ts: bool,
    /// Resolve the terminal or existing result's pending commit timestamps.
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
        mutation_args: Option<value::Value>,
        mutation_result: Option<value::Value>,
        push: Option<Vec<u8>>,
        push_now_ms: Option<i64>,
        include_changes: bool,
    ) -> Option<Self> {
        let source = match source.unwrap_or("local") {
            "local" => CommitSource::Local,
            "remote" => CommitSource::Remote,
            "device" => CommitSource::Device,
            _ => return None,
        };
        let push = match (push, push_now_ms, mutation_id.as_ref()) {
            (None, None, _) => None,
            (Some(bytes), Some(now_ms), Some(mutation_id)) => {
                let mut input = value::Reader::new(&bytes);
                let record = super::push::Push::decode(&mut input).ok()?;
                input.finish().ok()?;
                Some(CommitPush {
                    mutation_id: mutation_id.clone(),
                    record,
                    now_ms,
                    after_images_commit_ts: false,
                })
            }
            _ => return None,
        };
        let mutation = match (
            mutation_id,
            mutation_name,
            mutation_args,
            mutation_result,
            push.is_some(),
        ) {
            (None, None, None, None, false) | (Some(_), None, None, None, true) => {
                CommitMutation::None
            }
            (Some(mutation_id), Some(name), Some(args), Some(result), _) => {
                CommitMutation::Terminal {
                    call: MutationCall {
                        args,
                        mutation_id,
                        name,
                    },
                    result,
                }
            }
            _ => return None,
        };
        // A device-placement mutation never pushes, and keeps a receipt like any other call a
        // worker may replay; a remote commit is no mutation of this device's.
        let mutates = mutation != CommitMutation::None;
        if (push.is_some() && source != CommitSource::Local)
            || (mutates && source == CommitSource::Remote)
        {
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
            CommitMutation::Terminal { call, .. } => Some(&call.mutation_id),
        }
    }

    #[must_use]
    pub(crate) fn mutation_result(&self) -> Option<&value::Value> {
        match &self.mutation {
            CommitMutation::None => None,
            CommitMutation::Terminal { result, .. } => Some(result),
        }
    }

    #[must_use]
    pub(crate) fn terminal_call(&self) -> Option<&MutationCall> {
        match &self.mutation {
            CommitMutation::Terminal { call, .. } => Some(call),
            CommitMutation::None => None,
        }
    }

    #[must_use]
    pub(crate) fn push(&self) -> Option<&CommitPush> {
        self.push.as_ref()
    }
}

/// Metadata returned after a batch commits.
#[derive(Debug, Clone, PartialEq)]
pub struct CommitResult {
    pub commit_seq: i64,
    /// Allocated only for a transaction which requested `commit_ts`.
    pub commit_ts: Option<i64>,
    pub changed_tables: Vec<String>,
    /// Every row the batch wrote or deleted.
    pub rows: Vec<super::doc::RowKey>,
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
#[derive(Debug, Clone, PartialEq)]
pub struct MutationCall {
    pub args: value::Value,
    pub mutation_id: String,
    pub name: String,
}

/// A mutation's answer: accepted in memory, or the receipt a replay of its id reads.
#[derive(Debug, Clone, PartialEq)]
pub struct MutationRecord {
    /// A rejected mutation's `ConvexError` data, as its settlement carried it.
    pub data: Option<value::Value>,
    pub error: Option<String>,
    pub mutation_id: String,
    pub result: Option<value::Value>,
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
///   call ──accept──▶ (memory only) ──commit──▶ Queued ──apply──▶ Committed ──ack──▶ Absent
///                         │                    │ (replayed under replay_id)
///                         └──fail──▶ Failed    └──reject──▶ Rejected ──ack──▶ Absent
///   local-only commit, no push envelope ──────────────────────▶ Committed
/// ```
///
/// Acceptance is not durable: a crash before commit leaves `Absent`, and the caller was never
/// acknowledged. Commit writes rows, the receipt, field groups, and the push envelope in one
/// transaction, so no crash leaves a partial `Queued`. A receipt (status, result or error, and its
/// owner) is kept only for a call a worker may replay under its id, and answers that replay until
/// the worker acknowledges the answer or ends (`ack`, from any state); a call no worker replays
/// keeps none, and reads `Absent` once its envelope settles. A rejecting settlement rewrites the
/// receipt as its closed code in the same transaction that re-roots its rows and marks its field
/// groups `Rejected`.
#[derive(Debug, Clone, PartialEq)]
pub enum Disposition {
    /// No durable trace: never acknowledged here, settled with no receipt kept, or acknowledged by
    /// the worker that could replay it.
    Absent,
    /// The handler failed locally; nothing it wrote committed.
    Failed { error: String },
    /// Committed locally with its push envelope queued. The deployment has not settled it; after
    /// a restart the driver replays the same bytes under `replay_id`.
    Queued { commit_seq: i64, replay_id: String },
    /// Committed locally and no longer queued, with its receipt kept: applied by the deployment, or
    /// never replicated, as a device-placement mutation never is.
    Committed {
        commit_seq: i64,
        result: Option<value::Value>,
    },
    /// Committed locally, then settled without being applied. `error` is the closed
    /// [`crate::Rejection`] as [`crate::Rejection::record`] spells it, an inadmissible append's
    /// refusal included, and `data` the `ConvexError` data its settlement carried; a replay of
    /// the id answers both instead of the local result.
    Rejected {
        commit_seq: i64,
        error: String,
        data: Option<value::Value>,
    },
}

/// A SHA-256 digest: of a merge payload or checkpoint, as its record names it.
pub type Digest = [u8; 32];

/// A merge effect's identity: the digest a device derives from its commit, or the deployment
/// from the group a hosted writer authored.
pub type EffectId = [u8; 32];

/// The SHA-256 of a merge payload or checkpoint.
pub(crate) fn payload_digest(bytes: &[u8]) -> Digest {
    Sha256::digest(bytes).into()
}

impl MergeFieldManifest {
    /// Refuses a manifest whose key, version, accepted cursor, or checkpoint reference is
    /// malformed.
    pub(crate) fn decode(manifest: &Self) -> Result<&Self, StorageError> {
        FieldAt::decode(&manifest.at())?;
        if manifest.version < 1 {
            return Err(StorageError::Unsatisfiable(
                "merge manifest version must be positive".to_owned(),
            ));
        }
        if manifest.accepted_cursor.is_some_and(|cursor| cursor <= 0)
            || manifest
                .checkpoint
                .as_ref()
                .is_some_and(|reference| reference.through_cursor.is_some_and(|cursor| cursor <= 0))
        {
            return Err(StorageError::Unsatisfiable(
                "merge manifest has an invalid checkpoint or accepted cursor".to_owned(),
            ));
        }
        Ok(manifest)
    }
}

impl MergeRepositoryIntent {
    /// Refuses an intent whose key or creation time is malformed.
    pub(crate) fn decode(request: &Self) -> Result<&Self, StorageError> {
        FieldAt::decode(&request.at())?;
        if request.created_time < 0 {
            return Err(StorageError::Unsatisfiable(
                "merge repository creation time is invalid".to_owned(),
            ));
        }
        Ok(request)
    }
}

impl MergeCheckpoint {
    /// Refuses a checkpoint whose key, creation time, or cursor is malformed. Whether the hash
    /// names the bytes is checked once, where they enter the store: a pull checks every hash it
    /// carries before anything is written.
    pub(crate) fn decode(checkpoint: &Self) -> Result<&Self, StorageError> {
        Self::valid(
            &checkpoint.at(),
            checkpoint.created_time,
            checkpoint.through_cursor,
        )?;
        Ok(checkpoint)
    }

    /// Refuses a checkpoint head to be written at `at` whose key, creation time, or cursor is
    /// malformed.
    pub(crate) fn decode_head(
        at: &FieldAt<'_>,
        head: &crate::keyspace::merge::CheckpointHead,
    ) -> Result<(), StorageError> {
        Self::valid(at, head.created_time, head.through_cursor)
    }

    fn valid(
        at: &FieldAt<'_>,
        created_time: i64,
        through_cursor: Option<i64>,
    ) -> Result<(), StorageError> {
        FieldAt::decode(at)?;
        if created_time < 0 || through_cursor.is_some_and(|cursor| cursor <= 0) {
            return Err(StorageError::Unsatisfiable(
                "merge checkpoint creation time or cursor is invalid".to_owned(),
            ));
        }
        Ok(())
    }
}

impl MergeEffectRecord {
    /// Refuses an effect whose key, payload, cursor, or metadata does not fit its status. Whether
    /// the hash names the payload is checked once, where the bytes enter the store: a pull checks
    /// every hash it carries, and an author names the digest of the group it wrote.
    pub(crate) fn decode(effect: &Self) -> Result<&Self, StorageError> {
        FieldAt::decode(&effect.at())?;
        if effect.created_time < 0
            || effect.payload.is_empty()
            || effect.append_cursor.is_some_and(|cursor| cursor <= 0)
            || matches!(effect.status, MergeEffectStatus::Applied) != effect.append_cursor.is_some()
        {
            return Err(StorageError::Unsatisfiable(
                "merge effect cursor or causal payload is invalid".to_owned(),
            ));
        }
        let valid_metadata = match effect.status {
            MergeEffectStatus::Pending
            | MergeEffectStatus::Accepted
            | MergeEffectStatus::Rejected => effect.intent.is_some(),
            MergeEffectStatus::Applied => true,
        };
        if !valid_metadata {
            return Err(StorageError::Unsatisfiable(
                "merge effect metadata does not match its status".to_owned(),
            ));
        }
        Ok(effect)
    }
}
