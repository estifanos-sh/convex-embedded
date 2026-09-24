use convex::Value;
use convex_sync_types::UdfPath;
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use storage::{MergeFieldKind, MergeMaterialization, Order};

use crate::{
    codec::{self, ActorId, Bytes, CommitTs, Index, Present, Seq, Sha256Hex},
    ConvexArgs, RemoteError, RemoteResult,
};

/// A replica's delivery identity as the wire carries it: 32 lowercase hex digits, nonzero.
pub struct ReplicaId(String);

impl ReplicaId {
    /// The store's 16-byte identity; `None` for the zero identity no replica owns.
    #[must_use]
    pub fn decode(bytes: [u8; 16]) -> Option<Self> {
        bytes
            .iter()
            .any(|byte| *byte != 0)
            .then(|| Self(codec::hex(&bytes)))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A standalone consumed-progress report, sent when no push carries the sequence.
    pub(crate) fn progress(
        &self,
        consumed_seq: i64,
        runtime: &RuntimeWireIdentity,
    ) -> RemoteResult<ConvexArgs> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Progress<'a> {
            kind: &'static str,
            replica_id: &'a str,
            consumed_seq: Seq,
            runtime: &'a RuntimeWireIdentity,
        }
        if consumed_seq < 0 {
            return Err(RemoteError::Protocol(
                "replica consumed sequence must be non-negative".to_owned(),
            ));
        }
        codec::args(&Request {
            request: Progress {
                kind: "progress",
                replica_id: &self.0,
                consumed_seq: Seq(consumed_seq),
                runtime,
            },
        })
    }
}

#[derive(Serialize)]
struct Request<T> {
    request: T,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimeWireIdentity {
    pub schema_hash: String,
    pub module_graph_hash: String,
    pub contract_id: String,
}

/// One durable local mutation and its deterministic replay envelope, as the store queues it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushEnvelope {
    pub mutation_id: String,
    /// Durable idempotency key for this prepared replay attempt. The logical mutation id remains
    /// stable across a safe retry after the server rejects a stale prepared form.
    #[serde(default)]
    pub replay_id: String,
    /// Hash of the durable, unprepared mutation envelope. Unlike the hosted replay fingerprint,
    /// this does not change when merge bases and projections are prepared again.
    #[serde(default)]
    pub logical_fingerprint: String,
    pub commit_seq: i64,
    #[serde(rename = "clientRuntime")]
    pub runtime: RuntimeWireIdentity,
    #[serde(rename = "functionName")]
    pub function: String,
    #[serde(default)]
    pub args: JsonValue,
    pub result_hash: String,
    pub id_paths: Vec<String>,
    #[serde(rename = "mutationTime")]
    pub mutation_time_hlc: f64,
    #[serde(rename = "randomSeed")]
    pub rng_seed: String,
    #[serde(rename = "localInserts")]
    pub id_allocations: Vec<String>,
    #[serde(rename = "localSchedules")]
    pub local_schedule_ids: Vec<String>,
    pub inserts: Vec<InsertRef>,
    #[serde(rename = "reads")]
    pub read_set: Vec<BaseVersion>,
    pub schedules: Vec<ScheduleRef>,
    pub uploads: Vec<UploadRef>,
    pub after_images: Vec<RevisionCandidate>,
    pub merge: Vec<MergeEffect>,
    pub revision_checkpoints: Vec<RevisionCheckpoint>,
}

/// The reserved argument a replicated mutation reads its replay from.
const REPLAY_FIELD: &str = "embeddedReplay";

/// The replay as the push endpoint takes it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Wire<'a> {
    kind: &'static str,
    replica_id: &'a str,
    commit_seq: Seq,
    consumed_seq: Seq,
    function_name: &'a str,
    args: &'a JsonValue,
    mutation_id: &'a str,
    replay_id: &'a str,
    logical_fingerprint: &'a str,
    runtime: &'a RuntimeWireIdentity,
    result_hash: &'a str,
    mutation_time: f64,
    random_seed: &'a str,
    inserts: &'a [InsertRef],
    reads: &'a [BaseVersion],
    schedules: &'a [ScheduleRef],
    uploads: &'a [UploadRef],
    merge: &'a [MergeEffect],
    revision_checkpoints: &'a [RevisionCheckpoint],
    after_images: &'a [RevisionCandidate],
}

impl PushEnvelope {
    /// The queued envelope as the store holds it. A stored envelope from before replay ids and
    /// logical fingerprints carries neither; its replay id is its mutation id and its fingerprint
    /// is the hash of the envelope itself.
    pub fn decode(json: &str) -> RemoteResult<Self> {
        let mut envelope: Self = serde_json::from_str(json)
            .map_err(|error| RemoteError::Protocol(format!("push envelope: {error}")))?;
        if envelope.replay_id.is_empty() {
            envelope.replay_id.clone_from(&envelope.mutation_id);
        }
        if envelope.logical_fingerprint.is_empty() {
            let mut logical: JsonValue = serde_json::from_str(json)
                .map_err(|error| RemoteError::Protocol(format!("push envelope: {error}")))?;
            if let Some(fields) = logical.as_object_mut() {
                fields.remove("replayId");
                fields.remove("logicalFingerprint");
            }
            envelope.logical_fingerprint = codec::sha256_hex(&serde_json::to_vec(&logical)?);
        }
        if envelope
            .merge
            .iter()
            .any(|effect| codec::sha256_hex(&effect.payload) != effect.hash)
        {
            return Err(RemoteError::Protocol(
                "merge effect payload hash does not match its causal bytes".to_owned(),
            ));
        }
        Ok(envelope)
    }

    fn request(&self, replica: &ReplicaId, consumed_seq: i64) -> RemoteResult<JsonValue> {
        if self.commit_seq <= 0 || consumed_seq < 0 || consumed_seq >= self.commit_seq {
            return Err(RemoteError::Protocol(
                "replica progress does not precede the mutation commit sequence".to_owned(),
            ));
        }
        if !self.args.is_object() {
            return Err(RemoteError::Protocol(
                "Embedded mutation arguments must be an object".to_owned(),
            ));
        }
        Ok(serde_json::to_value(Wire {
            kind: "mutation",
            replica_id: &replica.0,
            commit_seq: Seq(self.commit_seq),
            consumed_seq: Seq(consumed_seq),
            function_name: &self.function,
            args: &self.args,
            mutation_id: &self.mutation_id,
            replay_id: &self.replay_id,
            logical_fingerprint: &self.logical_fingerprint,
            runtime: &self.runtime,
            result_hash: &self.result_hash,
            mutation_time: self.mutation_time_hlc,
            random_seed: &self.rng_seed,
            inserts: &self.inserts,
            reads: &self.read_set,
            schedules: &self.schedules,
            uploads: &self.uploads,
            merge: &self.merge,
            revision_checkpoints: &self.revision_checkpoints,
            after_images: &self.after_images,
        })?)
    }

    /// The replay as the push endpoint takes it.
    pub fn args(&self, replica: &ReplicaId, consumed_seq: i64) -> RemoteResult<ConvexArgs> {
        codec::object(serde_json::json!({ "request": self.request(replica, consumed_seq)? }))
    }

    /// The replay as the replicated mutation itself takes it: the mutation's own arguments with
    /// the replay request under the reserved argument, addressed to the mutation, not the push.
    pub fn direct_args(
        &self,
        replica: &ReplicaId,
        consumed_seq: i64,
    ) -> RemoteResult<(UdfPath, ConvexArgs)> {
        let JsonValue::Object(mut request) = self.request(replica, consumed_seq)? else {
            unreachable!("a request serializes as an object")
        };
        request.remove("kind");
        request.remove("functionName");
        let Some(JsonValue::Object(mut authored)) = request.remove("args") else {
            unreachable!("request checked the arguments are an object")
        };
        if authored.contains_key(REPLAY_FIELD) {
            return Err(RemoteError::Protocol(format!(
                "Embedded mutation argument {REPLAY_FIELD} is reserved"
            )));
        }
        authored.insert(REPLAY_FIELD.to_owned(), JsonValue::Object(request));
        let path = crate::config::RemoteFunction::parse(&self.function)?.into_udf_path();
        Ok((path, codec::object(JsonValue::Object(authored))?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InsertRef {
    pub mutation_id: String,
    pub ordinal: usize,
    pub table: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleRef {
    pub mutation_id: String,
    pub ordinal: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UploadRef {
    pub mutation_id: String,
    pub ordinal: usize,
}

/// One member of a mutation's read-set: the row or index range the optimistic run read. The
/// hosted replay raises a conflict when any member changed before it committed.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum BaseVersion {
    #[serde(rename_all = "camelCase")]
    Point {
        table: String,
        #[serde(rename = "rowId")]
        id: String,
        /// The row's `logicalClock` at dispatch; a durable version identity the driver compares
        /// bit for bit, never sent.
        #[serde(skip)]
        version: f64,
        #[serde(rename = "plainHash")]
        content_hash: String,
        /// One entry per declared merge field of the row, empty when the row declares none. The
        /// hosted replay raises `EMBEDDED_REBASE` when a foreign effect sits past this witness.
        /// The durable value is what the optimistic run read; the remote driver re-reads it from
        /// the local manifest at dispatch so a retry after the releasing pull carries what that
        /// pull integrated.
        merge: Vec<MergeReadWitness>,
    },
    Range(Box<RangeVersion>),
}

/// What one declared merge field of a point-read row looked like to the optimistic run: the field
/// epoch it observed and the settled cursor the device had accepted at that moment. `cursor` is
/// `None` until the device accepts its first settled effect for the field; the wire object omits
/// the key entirely in that case.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MergeReadWitness {
    pub field: String,
    pub epoch: i64,
    #[serde(
        default,
        deserialize_with = "Present::decode",
        skip_serializing_if = "Option::is_none"
    )]
    pub cursor: Option<String>,
}

/// An index-range read. `members` and `member_hashes` are what the range held; the hosted replay
/// sees only their digest.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RangeVersion {
    pub table: String,
    pub index: String,
    pub equality: Vec<ReadEquality>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower: Option<ReadBound>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper: Option<ReadBound>,
    pub order: Order,
    pub members_hash: String,
    #[serde(skip_serializing)]
    pub members: Vec<String>,
    #[serde(skip_serializing)]
    pub member_hashes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadEquality {
    pub field: String,
    pub value: JsonValue,
    /// Distinguishes the logical timestamp marker from a literal maximum `i64`.
    #[serde(
        default,
        deserialize_with = "CommitTs::decode",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub commit_ts: bool,
}

/// A read-set bound: a Convex value plus its inclusivity.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReadBound {
    pub field: String,
    pub value: JsonValue,
    pub inclusive: bool,
    /// Rebind the physical value to hosted `db.vars.commitTs` before executing the range.
    #[serde(
        default,
        deserialize_with = "CommitTs::decode",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub commit_ts: bool,
}

/// One immutable merge effect. Its payload is opaque causal bytes; no materialized value,
/// sequence-derived base, or projection hash crosses this boundary.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeEffect {
    pub effect_id: String,
    #[serde(deserialize_with = "ActorId::decode")]
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    #[serde(deserialize_with = "Bytes::decode", serialize_with = "Bytes::encode")]
    pub payload: Vec<u8>,
    #[serde(deserialize_with = "Sha256Hex::decode")]
    pub hash: String,
    pub intent: JsonValue,
}

/// A local after-image offered with the replay. Device runtime records the local creation time
/// in its durable after-image; it is provenance, not a hosted document field, so it is checked
/// and never sent.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(
    tag = "content",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum RevisionCandidateWire {
    Value {
        table: String,
        row_id: String,
        value: JsonValue,
        #[serde(skip_serializing, deserialize_with = "creation_time")]
        creation_time: f64,
    },
    Deleted {
        table: String,
        row_id: String,
    },
}

fn creation_time<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
    let value = f64::deserialize(deserializer)?;
    if value.is_finite() && value >= 0.0 {
        Ok(value)
    } else {
        Err(serde::de::Error::custom(
            "creationTime must be a finite nonnegative number",
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(from = "RevisionCandidateWire", into = "RevisionCandidateWire")]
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

impl From<RevisionCandidateWire> for RevisionCandidate {
    fn from(wire: RevisionCandidateWire) -> Self {
        match wire {
            RevisionCandidateWire::Value {
                table,
                row_id,
                value,
                creation_time: _,
            } => Self {
                table,
                row_id,
                content: RevisionContent::Value(value),
            },
            RevisionCandidateWire::Deleted { table, row_id } => Self {
                table,
                row_id,
                content: RevisionContent::Deleted,
            },
        }
    }
}

impl From<RevisionCandidate> for RevisionCandidateWire {
    fn from(candidate: RevisionCandidate) -> Self {
        match candidate.content {
            RevisionContent::Value(value) => Self::Value {
                table: candidate.table,
                row_id: candidate.row_id,
                value,
                creation_time: 0.0,
            },
            RevisionContent::Deleted => Self::Deleted {
                table: candidate.table,
                row_id: candidate.row_id,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RevisionCheckpoint {
    pub ordinal: usize,
    pub operation: RevisionCheckpointOperation,
    pub table: String,
    pub row_id: String,
    pub snapshots: Vec<RevisionSnapshot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RevisionCheckpointOperation {
    Create,
    Retain,
}

/// One causal field's export carried with a revision checkpoint.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RevisionSnapshot {
    pub field: String,
    pub kind: MergeFieldKind,
    #[serde(deserialize_with = "Bytes::decode", serialize_with = "Bytes::encode")]
    pub bytes: Vec<u8>,
    pub hash: String,
}

impl From<MergeMaterialization> for RevisionSnapshot {
    fn from(snapshot: MergeMaterialization) -> Self {
        Self {
            field: snapshot.field,
            kind: snapshot.kind,
            bytes: snapshot.bytes,
            hash: snapshot.hash,
        }
    }
}

/// The server re-run verdict for one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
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
}

/// The only public codes a terminal rejected replay may carry.
///
/// Server-provided reasons are deliberately neither accepted nor retained: they are arbitrary
/// application text and must not cross the durable remote boundary. An inadmissible group carries
/// the admission law it broke instead, which is a closed code every admitting path shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectionCode {
    Rejected,
    Divergence,
    Inadmissible(storage::Refusal),
    /// Not a hosted verdict: the deployment refused a replay it had already settled and
    /// reclaimed, and the replica settles it without knowing the outcome.
    Reclaimed,
}

impl RejectionCode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rejected => "EMBEDDED_REJECTED",
            Self::Divergence => "EMBEDDED_DIVERGENCE",
            Self::Inadmissible(_) => "EMBEDDED_INADMISSIBLE",
            Self::Reclaimed => "EMBEDDED_REPLAY_RECLAIMED",
        }
    }

    /// The closed rejection storage keeps on the settled mutation.
    #[must_use]
    pub const fn rejection(self) -> storage::Rejection {
        match self {
            Self::Rejected => storage::Rejection::Rejected,
            Self::Divergence => storage::Rejection::Divergence,
            Self::Inadmissible(_) => storage::Rejection::Inadmissible,
            Self::Reclaimed => storage::Rejection::Reclaimed,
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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettledInsert {
    #[serde(deserialize_with = "Index::decode")]
    pub ordinal: usize,
    pub table: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettledSchedule {
    #[serde(deserialize_with = "Index::decode")]
    pub ordinal: usize,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettledUpload {
    #[serde(deserialize_with = "Index::decode")]
    pub ordinal: usize,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettledRevision {
    pub table: String,
    pub row_id: String,
    pub rev_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettledMerge {
    pub effect_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", rename_all_fields = "camelCase")]
pub enum AuthoritativeChange {
    Put {
        table: String,
        row_id: String,
        fields: JsonValue,
        plain_hash: String,
    },
    #[serde(rename = "del")]
    Delete {
        table: String,
        row_id: String,
        plain_hash: String,
    },
}

/// Longest rejection reason accepted from the deployment; the rest is dropped on decode.
const PUSH_REASON_MAX: usize = 512;

/// The closed replay failure shape: `code` and, for a rejection or conflict, a bounded `reason`,
/// so arbitrary application text enters the native transport only as that one truncated
/// diagnostic and never as part of the durable disposition.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PushFailure {
    code: String,
    #[serde(default, deserialize_with = "Present::decode")]
    reason: Option<String>,
    #[serde(default, deserialize_with = "Present::decode")]
    refusal: Option<String>,
}

/// The hosted verdict on one push, as the push endpoint and the replicated mutation return it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PushResponseWire {
    mutation_id: String,
    outcome: PushOutcome,
    #[serde(default, deserialize_with = "Present::decode")]
    result: Option<JsonValue>,
    #[serde(default, deserialize_with = "Present::decode")]
    error: Option<PushFailure>,
    inserts: Vec<SettledInsert>,
    schedules: Vec<SettledSchedule>,
    uploads: Vec<SettledUpload>,
    revisions: Vec<SettledRevision>,
    merge: Vec<SettledMerge>,
    authoritative: Vec<AuthoritativeChange>,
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
    pub fn decode(value: &Value) -> RemoteResult<Self> {
        let wire: PushResponseWire = codec::decode(value.clone())?;
        let (verdict, reason) = match (wire.outcome, wire.result, wire.error) {
            (PushOutcome::Applied, Some(_), None) => (PushVerdict::Applied, None),
            (outcome, None, Some(failure)) => Self::failure(outcome, failure)?,
            _ => {
                return Err(RemoteError::Protocol(
                    "embedded:push settlement carries the wrong payload for its outcome".to_owned(),
                ))
            }
        };
        Ok(Self {
            mutation_id: wire.mutation_id,
            verdict,
            reason,
            inserts: wire.inserts,
            schedules: wire.schedules,
            uploads: wire.uploads,
            revisions: wire.revisions,
            merge: wire.merge,
            authoritative: wire.authoritative,
        })
    }

    fn failure(
        outcome: PushOutcome,
        failure: PushFailure,
    ) -> RemoteResult<(PushVerdict, Option<String>)> {
        let reason = failure
            .reason
            .map(|reason| reason.chars().take(PUSH_REASON_MAX).collect::<String>());
        let refusal = failure
            .refusal
            .as_deref()
            .map(|code| {
                storage::Refusal::decode(code).ok_or_else(|| {
                    RemoteError::Protocol(
                        "embedded:push settlement names an unknown admission law".to_owned(),
                    )
                })
            })
            .transpose()?;
        let verdict = match (outcome, failure.code.as_str(), &reason, refusal) {
            (PushOutcome::Conflict, "EMBEDDED_CONFLICT", _, None) => PushVerdict::Conflict,
            (PushOutcome::Rejected, "EMBEDDED_REJECTED", _, None) => {
                PushVerdict::Rejected(RejectionCode::Rejected)
            }
            (PushOutcome::Rejected, "EMBEDDED_DIVERGENCE", _, None) => {
                PushVerdict::Rejected(RejectionCode::Divergence)
            }
            (PushOutcome::Rejected, "EMBEDDED_INADMISSIBLE", _, Some(refusal)) => {
                PushVerdict::Rejected(RejectionCode::Inadmissible(refusal))
            }
            (PushOutcome::Rebase, "EMBEDDED_REBASE", None, None) => PushVerdict::Rebase,
            _ => {
                return Err(RemoteError::Protocol(
                    "embedded:push settlement error does not match its outcome".to_owned(),
                ))
            }
        };
        Ok((verdict, reason))
    }

    #[must_use]
    pub fn outcome(&self) -> PushOutcome {
        self.verdict.outcome()
    }
}

#[cfg(test)]
mod tests {
    use convex::Value;
    use serde_json::json;

    use super::{
        BaseVersion, MergeReadWitness, PushEnvelope, PushResponse, PushVerdict, RejectionCode,
        RemoteError, ReplicaId, RuntimeWireIdentity,
    };

    fn replica() -> ReplicaId {
        ReplicaId::decode([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]).unwrap()
    }

    fn stored(patch: impl FnOnce(&mut serde_json::Value)) -> String {
        let mut value = json!({
            "mutationId": "m1",
            "commitSeq": 1,
            "clientRuntime": {
                "schemaHash": "local",
                "moduleGraphHash": "local",
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            },
            "functionName": "documents:write",
            "args": {},
            "resultHash": "result",
            "idPaths": [],
            "mutationTime": 1,
            "randomSeed": "seed",
            "localInserts": [],
            "localSchedules": [],
            "inserts": [],
            "reads": [],
            "schedules": [],
            "uploads": [],
            "afterImages": [],
            "merge": [],
            "revisionCheckpoints": [],
        });
        patch(&mut value);
        value.to_string()
    }

    fn envelope_with_merge(actor_id: &str) -> String {
        // Empty payload bytes, so the hash is the SHA-256 of nothing and the fixture needs no
        // crypto of its own; the actor id is the only thing under test here.
        stored(|value| {
            value["merge"] = json!([{
                "effectId": "e1",
                "actorId": actor_id,
                "table": "documents",
                "rowId": "documents|1",
                "field": "body",
                "kind": "text",
                "hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                "payload": { "$bytes": "" },
                "intent": { "type": "operation" },
            }]);
        })
    }

    fn request(json: &str) -> serde_json::Value {
        let envelope = PushEnvelope::decode(json).unwrap();
        serde_json::Value::from(Value::Object(envelope.args(&replica(), 0).unwrap()))["request"]
            .clone()
    }

    #[test]
    fn actor_ids_are_nonzero_lowercase_hex() {
        assert!(PushEnvelope::decode(&envelope_with_merge(storage::SEED_ACTOR_ID)).is_ok());
        for actor in [
            "7",
            "AABBCCDDEEFF00112233445566778899",
            "0".repeat(32).as_str(),
        ] {
            assert!(PushEnvelope::decode(&envelope_with_merge(actor)).is_err());
        }
    }

    #[test]
    fn a_payload_that_does_not_hash_to_its_reference_is_rejected() {
        let json = envelope_with_merge("00000000000000000000000000000001")
            .replace(r#""$bytes":"""#, r#""$bytes":"AQ==""#);
        assert!(PushEnvelope::decode(&json).is_err());
        let json = envelope_with_merge("00000000000000000000000000000001")
            .replace(r#""$bytes":"""#, r#""$bytes":"not base64!""#);
        assert!(PushEnvelope::decode(&json).is_err());
    }

    #[test]
    fn unknown_missing_and_duplicated_fields_are_rejected() {
        let cases = [
            stored(|value| value["argRefs"] = json!([])),
            stored(|value| {
                value.as_object_mut().unwrap().remove("afterImages");
            }),
            stored(|value| value["afterImages"] = json!(7)),
            stored(|value| value["commitSeq"] = json!(1.5)),
            stored(|value| {
                value["reads"] = json!([{
                    "kind": "point", "table": "documents", "rowId": "documents|1",
                    "plainHash": "plain", "merge": [{ "field": "body", "epoch": 1, "cursor": null }],
                }]);
            }),
            stored(|value| value["merge"] = json!([])).replacen(
                r#""mutationId":"m1""#,
                r#""mutationId":"m1","mutationId":"m2""#,
                1,
            ),
        ];
        for json in cases {
            assert!(
                matches!(PushEnvelope::decode(&json), Err(RemoteError::Protocol(_))),
                "{json}"
            );
        }
    }

    #[test]
    fn a_legacy_envelope_derives_its_replay_id_and_fingerprint() {
        let envelope = PushEnvelope::decode(&stored(|_| {})).unwrap();
        assert_eq!(envelope.replay_id, "m1");
        assert_eq!(envelope.logical_fingerprint.len(), 64);
        let explicit = PushEnvelope::decode(&stored(|value| {
            value["replayId"] = json!("replay:1");
            value["logicalFingerprint"] = json!("logical:1");
        }))
        .unwrap();
        assert_eq!(explicit.replay_id, "replay:1");
        assert_eq!(explicit.logical_fingerprint, "logical:1");
    }

    #[test]
    fn an_after_image_is_validated_then_sent_without_its_creation_time() {
        let json = stored(|value| {
            value["afterImages"] = json!([{
                "content": "value", "table": "documents", "rowId": "local",
                "value": { "title": "draft" }, "creationTime": 1,
            }]);
        });
        assert_eq!(
            request(&json)["afterImages"],
            json!([{ "content": "value", "table": "documents", "rowId": "local", "value": { "title": "draft" } }])
        );
        for creation_time in [json!(-1), json!("1")] {
            let json = stored(|value| {
                value["afterImages"] = json!([{
                    "content": "value", "table": "documents", "rowId": "local",
                    "value": {}, "creationTime": creation_time,
                }]);
            });
            assert!(PushEnvelope::decode(&json).is_err());
        }
    }

    #[test]
    fn the_request_carries_replica_progress_as_int64_and_nothing_else() {
        let request = request(&stored(|_| {}));
        assert_eq!(request["replicaId"], "00000000000000000000000000000001");
        assert_eq!(
            request["commitSeq"],
            serde_json::Value::from(Value::Int64(1))
        );
        assert_eq!(
            request["consumedSeq"],
            serde_json::Value::from(Value::Int64(0))
        );
        assert_eq!(request["mutationTime"], json!(1.0));
        assert!(request.get("clientId").is_none());

        let envelope = PushEnvelope::decode(&stored(|_| {})).unwrap();
        assert!(ReplicaId::decode([0; 16]).is_none());
        assert!(envelope.args(&replica(), -1).is_err());
        assert!(envelope.args(&replica(), envelope.commit_seq).is_err());
    }

    #[test]
    fn a_direct_replay_rides_under_the_reserved_argument() {
        let envelope = PushEnvelope::decode(&stored(|value| {
            value["args"] = json!({ "title": "hello" });
        }))
        .unwrap();
        let (path, args) = envelope.direct_args(&replica(), 0).unwrap();
        assert_eq!(path.to_string(), "documents:write");
        let args = serde_json::Value::from(Value::Object(args));
        assert_eq!(args["title"], "hello");
        assert_eq!(args["embeddedReplay"]["mutationId"], "m1");
        assert!(args["embeddedReplay"].get("kind").is_none());
        assert!(args["embeddedReplay"].get("args").is_none());

        let reserved = PushEnvelope::decode(&stored(|value| {
            value["args"] = json!({ "embeddedReplay": {} });
        }))
        .unwrap();
        assert!(reserved.direct_args(&replica(), 0).is_err());
    }

    #[test]
    fn progress_request_carries_the_current_runtime_contract() {
        let runtime = RuntimeWireIdentity {
            schema_hash: "local".to_owned(),
            module_graph_hash: "local".to_owned(),
            contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
        };
        let args = replica().progress(7, &runtime).unwrap();
        let request = serde_json::Value::from(Value::Object(args))["request"].clone();
        assert_eq!(
            request,
            json!({
                "kind": "progress",
                "replicaId": "00000000000000000000000000000001",
                "consumedSeq": serde_json::Value::from(Value::Int64(7)),
                "runtime": {
                    "schemaHash": "local",
                    "moduleGraphHash": "local",
                    "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
                },
            })
        );
    }

    #[test]
    fn commit_timestamp_witness_flags_round_trip_and_members_stay_local() {
        let json = stored(|value| {
            value["reads"] = json!([{
                "kind": "range",
                "table": "issues",
                "index": "by_stamp",
                "equality": [{ "field": "stamp", "value": { "$integer": "/////////38=" }, "commitTs": true }],
                "lower": { "field": "stamp", "value": 1, "inclusive": true, "commitTs": true },
                "order": "asc",
                "membersHash": "members",
                "members": ["issues|1"],
                "memberHashes": ["h"],
            }]);
        });
        let envelope = PushEnvelope::decode(&json).unwrap();
        let BaseVersion::Range(range) = &envelope.read_set[0] else {
            panic!("expected range witness");
        };
        assert!(range.equality[0].commit_ts);
        assert!(range.lower.as_ref().unwrap().commit_ts);

        let range = &request(&json)["reads"][0];
        assert_eq!(range["equality"][0]["commitTs"], json!(true));
        assert_eq!(
            range["equality"][0]["value"],
            serde_json::Value::from(Value::Int64(i64::MAX))
        );
        assert!(range.get("members").is_none());
        assert!(range.get("memberHashes").is_none());
        assert!(range.get("upper").is_none());

        let false_flag = stored(|value| {
            value["reads"] = json!([{
                "kind": "range", "table": "issues", "index": "by_stamp",
                "equality": [{ "field": "stamp", "value": 1, "commitTs": false }],
                "order": "asc", "membersHash": "m", "members": [], "memberHashes": [],
            }]);
        });
        assert!(PushEnvelope::decode(&false_flag).is_err());
    }

    #[test]
    fn point_witness_carries_declared_merge_fields_and_omits_an_unknown_cursor() {
        let json = stored(|value| {
            value["reads"] = json!([{
                "kind": "point",
                "table": "documents",
                "rowId": "documents|1",
                "plainHash": "plain:documents",
                "merge": [
                    { "field": "body", "epoch": 3, "cursor": "cursor:9" },
                    { "field": "votes", "epoch": 0 },
                ],
            }]);
        });
        let envelope = PushEnvelope::decode(&json).unwrap();
        let BaseVersion::Point { merge, version, .. } = &envelope.read_set[0] else {
            panic!("expected point witness");
        };
        assert_eq!(version.to_bits(), 0);
        assert_eq!(
            merge,
            &[
                MergeReadWitness {
                    field: "body".to_owned(),
                    epoch: 3,
                    cursor: Some("cursor:9".to_owned()),
                },
                MergeReadWitness {
                    field: "votes".to_owned(),
                    epoch: 0,
                    cursor: None,
                },
            ]
        );
        assert_eq!(
            request(&json)["reads"][0]["merge"],
            json!([
                { "field": "body", "epoch": 3.0, "cursor": "cursor:9" },
                { "field": "votes", "epoch": 0.0 },
            ])
        );
    }

    fn failure_response(outcome: &str, error: &serde_json::Value) -> Value {
        Value::try_from(json!({
            "mutationId": "m1",
            "outcome": outcome,
            "error": error,
            "inserts": [],
            "schedules": [],
            "uploads": [],
            "revisions": [],
            "merge": [],
            "authoritative": [],
        }))
        .expect("test response is a Convex value")
    }

    #[test]
    fn an_inadmissible_rejection_decodes_with_its_typed_refusal() {
        let decoded = PushResponse::decode(&failure_response(
            "rejected",
            &json!({ "code": "EMBEDDED_INADMISSIBLE", "refusal": "ownerNotUnique", "reason": "x" }),
        ))
        .expect("an inadmissible rejection decodes");
        assert_eq!(
            decoded.verdict,
            PushVerdict::Rejected(RejectionCode::Inadmissible(
                storage::Refusal::OwnerNotUnique
            ))
        );
        assert_eq!(
            RejectionCode::Inadmissible(storage::Refusal::OwnerNotUnique).as_str(),
            "EMBEDDED_INADMISSIBLE"
        );
        for error in [
            json!({ "code": "EMBEDDED_INADMISSIBLE" }),
            json!({ "code": "EMBEDDED_INADMISSIBLE", "refusal": "notALaw" }),
            json!({ "code": "EMBEDDED_REJECTED", "refusal": "ownerNotUnique" }),
        ] {
            assert!(
                PushResponse::decode(&failure_response("rejected", &error)).is_err(),
                "{error}"
            );
        }
    }

    #[test]
    fn structured_push_failure_codes_decode_to_closed_verdicts() {
        let cases = [
            ("conflict", "EMBEDDED_CONFLICT", PushVerdict::Conflict),
            (
                "rejected",
                "EMBEDDED_REJECTED",
                PushVerdict::Rejected(RejectionCode::Rejected),
            ),
            (
                "rejected",
                "EMBEDDED_DIVERGENCE",
                PushVerdict::Rejected(RejectionCode::Divergence),
            ),
            ("rebase", "EMBEDDED_REBASE", PushVerdict::Rebase),
        ];
        for (outcome, code, expected) in cases {
            let decoded =
                PushResponse::decode(&failure_response(outcome, &json!({ "code": code })))
                    .expect("closed error code should decode");
            assert_eq!(decoded.verdict, expected);
        }
    }

    #[test]
    fn a_rejection_reason_is_carried_bounded_and_only_for_rejections() {
        let long = "x".repeat(2_000);
        let decoded = PushResponse::decode(&failure_response(
            "rejected",
            &json!({ "code": "EMBEDDED_REJECTED", "reason": long }),
        ))
        .expect("a rejection reason decodes");
        assert_eq!(
            decoded.reason.as_deref().map(str::len),
            Some(super::PUSH_REASON_MAX)
        );
        let decoded = PushResponse::decode(&failure_response(
            "rejected",
            &json!({ "code": "EMBEDDED_DIVERGENCE" }),
        ))
        .expect("a reason is optional");
        assert_eq!(decoded.reason, None);
    }

    #[test]
    fn malformed_or_unknown_push_failure_codes_are_rejected() {
        let cases = [
            ("conflict", json!("not an object")),
            ("conflict", json!({})),
            ("conflict", json!({ "code": 7 })),
            ("conflict", json!({ "code": "EMBEDDED_REJECTED" })),
            ("rejected", json!({ "code": "EMBEDDED_CONFLICT" })),
            ("rebase", json!({ "code": "EMBEDDED_CONFLICT" })),
            ("rejected", json!({ "code": "CUT4_SEED" })),
            (
                "rejected",
                json!({ "code": "EMBEDDED_REJECTED", "reason": 7 }),
            ),
            (
                "conflict",
                json!({ "code": "EMBEDDED_CONFLICT", "reason": 7 }),
            ),
            (
                "rebase",
                json!({ "code": "EMBEDDED_REBASE", "reason": "not for rebases" }),
            ),
            (
                "rejected",
                json!({ "code": "EMBEDDED_REJECTED", "detail": "nope" }),
            ),
        ];
        for (outcome, error) in cases {
            assert!(
                matches!(
                    PushResponse::decode(&failure_response(outcome, &error)),
                    Err(RemoteError::Protocol(_))
                ),
                "{outcome} failure must fail closed"
            );
        }
        let applied_with_error = Value::try_from(json!({
            "mutationId": "m1", "outcome": "applied", "result": null,
            "error": { "code": "EMBEDDED_CONFLICT" },
            "inserts": [], "schedules": [], "uploads": [], "revisions": [], "merge": [], "authoritative": [],
        }))
        .unwrap();
        assert!(PushResponse::decode(&applied_with_error).is_err());
    }
}
