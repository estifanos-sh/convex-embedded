use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use storage::{MergeFieldKind, MergeMaterialization, Order};

use crate::{
    codec::{self, ActorId, Bytes, CommitTs, Index, Present, Seq, Sha256Hex},
    sync::{UdfPath, Value},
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
            return Err(RemoteError::protocol(
                "replica consumed sequence must be non-negative",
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
            return Err(RemoteError::protocol(
                "merge effect payload hash does not match its causal bytes",
            ));
        }
        Ok(envelope)
    }

    fn request(&self, replica: &ReplicaId, consumed_seq: i64) -> RemoteResult<JsonValue> {
        if self.commit_seq <= 0 || consumed_seq < 0 || consumed_seq >= self.commit_seq {
            return Err(RemoteError::protocol(
                "replica progress does not precede the mutation commit sequence",
            ));
        }
        if !self.args.is_object() {
            return Err(RemoteError::protocol(
                "Embedded mutation arguments must be an object",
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
    /// The id the device minted for the row: its lineage id, which an id inside a collaborative
    /// value names it by until and after the deployment inserts it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_id: Option<String>,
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
/// hosted replay raises a conflict when a field of it the run read or wrote changed before it
/// committed.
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
        /// The hash of the fields the optimistic run read or wrote, as the replay compares it.
        #[serde(rename = "plainHash")]
        content_hash: String,
        /// The top-level fields `content_hash` covers, or `None` when the run read the whole row.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fields: Option<Vec<String>>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        collaborative: Option<JsonValue>,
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
    /// The collaborative values the write left, beside its plain value; a refused write's
    /// revision restores them.
    pub collaborative: Option<JsonValue>,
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
                collaborative,
                creation_time: _,
            } => Self {
                table,
                row_id,
                content: RevisionContent::Value(value),
                collaborative,
            },
            RevisionCandidateWire::Deleted { table, row_id } => Self {
                table,
                row_id,
                content: RevisionContent::Deleted,
                collaborative: None,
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
                collaborative: candidate.collaborative,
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
    /// `create`, `retain` or `restore`: the deployment judges it, and dispatch only tells a
    /// restore by the revision it carries.
    pub operation: String,
    pub table: String,
    pub row_id: String,
    pub snapshots: Vec<RevisionSnapshot>,
    /// The revision a restore of a refused write carries: the deployment never held one it denied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<JsonValue>,
    /// Where `revision` names a local id; dispatch maps each to its hosted id.
    #[serde(default, skip_serializing)]
    pub id_paths: Vec<String>,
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
            Self::Inadmissible(refusal) => storage::Rejection::Inadmissible(refusal),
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
pub(crate) const PUSH_REASON_MAX: usize = 512;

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
                return Err(RemoteError::protocol(
                    "embedded:push settlement carries the wrong payload for its outcome",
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
                    RemoteError::protocol("embedded:push settlement names an unknown admission law")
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
                return Err(RemoteError::protocol(
                    "embedded:push settlement error does not match its outcome",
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
