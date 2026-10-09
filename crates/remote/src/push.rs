use serde::Serialize;
use serde_json::Value as JsonValue;
use storage::push::Image;
use storage::{MergeEffectRecord, MergeFieldKind, QueuedPush};

use crate::{
    codec::{self, Bytes, Seq},
    fields::Fields,
    sync::Value,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeWireIdentity {
    pub schema_hash: String,
    pub module_graph_hash: String,
    pub contract_id: String,
}

/// One durable local mutation and its deterministic replay envelope, as the store queues it.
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
    pub id_paths: Vec<String>,
    pub mutation_time_hlc: f64,
    pub rng_seed: String,
    pub id_allocations: Vec<String>,
    pub local_schedule_ids: Vec<String>,
    pub inserts: Vec<InsertRef>,
    pub read_set: Vec<MergeRead>,
    pub schedules: Vec<ScheduleRef>,
    pub uploads: Vec<UploadRef>,
    pub after_images: Vec<RevisionCandidate>,
    pub merge: Vec<MergeEffect>,
    pub revision_checkpoints: Vec<RevisionCheckpoint>,
}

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
    mutation_time: f64,
    random_seed: &'a str,
    inserts: &'a [InsertRef],
    reads: &'a [MergeRead],
    schedules: &'a [ScheduleRef],
    uploads: &'a [UploadRef],
    merge: &'a [MergeEffect],
    revision_checkpoints: &'a [RevisionCheckpoint],
    after_images: &'a [RevisionCandidate],
}

impl PushEnvelope {
    /// The replay a queued push sends: the record as the store queued it, with the bytes of each
    /// merge effect it references. Its values become the push endpoint's Convex JSON here.
    pub fn decode(queued: QueuedPush) -> RemoteResult<Self> {
        let QueuedPush { push, effects } = queued;
        if push.replay_id.is_empty() || push.logical_fingerprint.is_empty() {
            return Err(RemoteError::protocol(
                "push envelope names no replay id or logical fingerprint",
            ));
        }
        if push.merge.len() != effects.len()
            || push.merge.iter().zip(&effects).any(|(reference, effect)| {
                reference.effect_id != effect.effect_id
                    || codec::sha256_hex(&effect.payload) != effect.hash
            })
        {
            return Err(RemoteError::protocol(
                "merge effect payload hash does not match its causal bytes",
            ));
        }
        let mutation_id = push.mutation_id;
        let uploads = usize::try_from(push.uploads)
            .map_err(|_| RemoteError::protocol("push names more uploads than it can hold"))?;
        Ok(Self {
            schedules: (0..push.local_schedules.len())
                .map(|ordinal| ScheduleRef {
                    mutation_id: mutation_id.clone(),
                    ordinal,
                })
                .collect(),
            uploads: (0..uploads)
                .map(|ordinal| UploadRef {
                    mutation_id: mutation_id.clone(),
                    ordinal,
                })
                .collect(),
            id_allocations: push
                .inserts
                .iter()
                .map(|insert| insert.local_id.clone())
                .collect(),
            inserts: push
                .inserts
                .into_iter()
                .enumerate()
                .map(|(ordinal, insert)| InsertRef {
                    mutation_id: mutation_id.clone(),
                    ordinal,
                    table: insert.table,
                    local_id: Some(insert.local_id),
                })
                .collect(),
            read_set: push.reads.into_iter().map(MergeRead::decode).collect(),
            after_images: push
                .after_images
                .into_iter()
                .map(RevisionCandidate::decode)
                .collect::<RemoteResult<_>>()?,
            merge: effects
                .into_iter()
                .map(MergeEffect::decode)
                .collect::<RemoteResult<_>>()?,
            revision_checkpoints: push
                .revision_checkpoints
                .into_iter()
                .enumerate()
                .map(RevisionCheckpoint::decode)
                .collect(),
            mutation_id,
            replay_id: push.replay_id,
            logical_fingerprint: push.logical_fingerprint,
            commit_seq: push.commit_seq,
            runtime: RuntimeWireIdentity {
                schema_hash: push.runtime.schema_hash,
                module_graph_hash: push.runtime.module_graph_hash,
                contract_id: push.runtime.contract_id,
            },
            function: push.function_name,
            args: storage::json::encode(&push.args),
            id_paths: push.id_paths,
            mutation_time_hlc: push.mutation_time,
            rng_seed: push.random_seed,
            local_schedule_ids: push.local_schedules,
        })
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
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InsertRef {
    pub mutation_id: String,
    pub ordinal: usize,
    pub table: String,
    /// The id the device minted for the row: its lineage id, which an id inside a collaborative
    /// value names it by until and after the deployment inserts it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRef {
    pub mutation_id: String,
    pub ordinal: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadRef {
    pub mutation_id: String,
    pub ordinal: usize,
}

/// A row whose collaborative fields the optimistic run read without writing them. The hosted
/// replay raises `EMBEDDED_REBASE` when a foreign effect sits past one of these witnesses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeRead {
    pub table: String,
    #[serde(rename = "rowId")]
    pub id: String,
    /// What the optimistic run read; the remote driver re-reads it from the local manifest at
    /// dispatch so a retry after the releasing pull carries what that pull integrated.
    pub merge: Vec<MergeReadWitness>,
}

impl MergeRead {
    /// A read the store queued, as its replay witnesses it.
    fn decode(read: storage::push::Read) -> Self {
        Self {
            table: read.table,
            id: read.row_id,
            merge: read
                .merge
                .into_iter()
                .map(|witness| MergeReadWitness {
                    field: witness.field,
                    cursor: witness.cursor,
                })
                .collect(),
        }
    }
}

/// What one declared merge field of a point-read row looked like to the optimistic run: the
/// settled cursor the device had accepted at that moment. `cursor` is
/// `None` until the device accepts its first settled effect for the field; the wire object omits
/// the key entirely in that case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MergeReadWitness {
    pub field: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// One immutable merge effect. Its payload is opaque causal bytes; no materialized value,
/// sequence-derived base, or projection hash crosses this boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeEffect {
    pub effect_id: String,
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    #[serde(serialize_with = "Bytes::encode")]
    pub payload: Vec<u8>,
    pub hash: String,
    pub intent: JsonValue,
}

impl MergeEffect {
    /// A merge effect the store authored, as its push carries it.
    fn decode(effect: MergeEffectRecord) -> RemoteResult<Self> {
        let (Some(actor_id), Some(intent)) = (effect.actor_id, effect.intent) else {
            return Err(RemoteError::protocol(
                "a queued merge effect names no author or intent",
            ));
        };
        Ok(Self {
            effect_id: effect.effect_id,
            actor_id,
            table: effect.table,
            row_id: effect.row_id,
            field: effect.field,
            kind: effect.kind,
            payload: effect.payload,
            hash: effect.hash,
            intent,
        })
    }
}

/// A local after-image offered with the replay. Device runtime records the local creation time
/// in its durable after-image; it is provenance, not a hosted document field, so it is checked
/// and never sent.
#[derive(Serialize)]
#[serde(
    tag = "content",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
enum RevisionCandidateWire {
    Value {
        table: String,
        row_id: String,
        value: JsonValue,
        #[serde(skip_serializing_if = "Option::is_none")]
        collaborative: Option<JsonValue>,
    },
    Deleted {
        table: String,
        row_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(into = "RevisionCandidateWire")]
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

impl RevisionCandidate {
    /// The after-image as the store queues it; the creation time it records is checked and
    /// never sent.
    fn decode(image: Image) -> RemoteResult<Self> {
        Ok(match image {
            Image::Deleted { table, row_id } => Self {
                table,
                row_id,
                content: RevisionContent::Deleted,
                collaborative: None,
            },
            Image::Value {
                table,
                row_id,
                value,
                collaborative,
                creation_time,
            } => {
                if !(creation_time.is_finite() && creation_time >= 0.0) {
                    return Err(RemoteError::protocol(
                        "creationTime must be a finite nonnegative number",
                    ));
                }
                Self {
                    table,
                    row_id,
                    content: RevisionContent::Value(storage::json::encode(&value)),
                    collaborative: collaborative.as_ref().map(storage::json::encode),
                }
            }
        })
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
            },
            RevisionContent::Deleted => Self::Deleted {
                table: candidate.table,
                row_id: candidate.row_id,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionCheckpoint {
    pub ordinal: usize,
    /// `create`, `retain` or `restore`: the deployment judges it, and dispatch only tells a
    /// restore by the revision it carries.
    pub operation: String,
    pub table: String,
    pub row_id: String,
    /// The revision a restore of a refused write carries: the deployment never held one it denied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<JsonValue>,
    /// Where `revision` names a local id; dispatch maps each to its hosted id.
    #[serde(skip_serializing)]
    pub id_paths: Vec<String>,
}

impl RevisionCheckpoint {
    /// The `ordinal`th checkpoint the store queued, its revision as Convex JSON.
    fn decode((ordinal, checkpoint): (usize, storage::push::Checkpoint)) -> Self {
        Self {
            ordinal,
            operation: checkpoint.operation,
            table: checkpoint.table,
            row_id: checkpoint.row_id,
            revision: checkpoint.revision.as_ref().map(storage::json::encode),
            id_paths: checkpoint.id_paths,
        }
    }
}

/// The server re-run verdict for one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushOutcome {
    Applied,
    Rejected,
    Rebase,
}

impl PushOutcome {
    #[must_use]
    pub fn decode(name: &str) -> Option<Self> {
        Some(match name {
            "applied" => Self::Applied,
            "rejected" => Self::Rejected,
            "rebase" => Self::Rebase,
            _ => return None,
        })
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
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
            Self::Inadmissible(_) => "EMBEDDED_INADMISSIBLE",
            Self::Reclaimed => "EMBEDDED_REPLAY_RECLAIMED",
        }
    }

    /// The closed rejection storage keeps on the settled mutation.
    #[must_use]
    pub const fn rejection(self) -> storage::Rejection {
        match self {
            Self::Rejected => storage::Rejection::Rejected,
            Self::Inadmissible(refusal) => storage::Rejection::Inadmissible(refusal),
            Self::Reclaimed => storage::Rejection::Reclaimed,
        }
    }
}

/// Validated server verdict for one replay.
///
/// This is deliberately more specific than [`PushOutcome`]: a caller cannot pair `applied` with
/// an error code, and cannot attach a rebase code to a terminal settlement. It is created only by strict push-response decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushVerdict {
    Applied,
    Rejected(RejectionCode),
    Rebase,
}

impl PushVerdict {
    #[must_use]
    pub fn outcome(self) -> PushOutcome {
        match self {
            Self::Applied => PushOutcome::Applied,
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

/// Longest rejection reason accepted from the deployment; the rest is dropped on decode.
pub(crate) const PUSH_REASON_MAX: usize = storage::WIRE_REASON_CHARS;

/// The closed replay failure shape: `code` and, for a rejection, a bounded `reason`,
/// so arbitrary application text enters the native transport only as that one truncated
/// diagnostic and never as part of the durable disposition.
struct PushFailure {
    code: String,
    reason: Option<String>,
    refusal: Option<String>,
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
    pub merge: Vec<SettledMerge>,
    pub authoritative: Vec<AuthoritativeChange>,
}

impl PushResponse {
    pub fn decode(value: &Value) -> RemoteResult<Self> {
        let mut wire = Fields::exact(
            JsonValue::from(value.clone()),
            "push settlement",
            &[
                "mutationId",
                "outcome",
                "result",
                "error",
                "inserts",
                "schedules",
                "uploads",
                "merge",
                "authoritative",
            ],
        )?;
        let mutation_id = wire.string("mutationId")?;
        let outcome = PushOutcome::decode(&wire.string("outcome")?)
            .ok_or_else(|| RemoteError::protocol("push settlement names an unknown outcome"))?;
        let result = wire.present("result");
        let error = wire
            .present("error")
            .map(|error| {
                let mut error =
                    Fields::exact(error, "push failure", &["code", "reason", "refusal"])?;
                Ok::<_, RemoteError>(PushFailure {
                    code: error.string("code")?,
                    reason: error.present_string("reason")?,
                    refusal: error.present_string("refusal")?,
                })
            })
            .transpose()?;
        let inserts = each(wire.array("inserts")?, |value| {
            let mut fields = Fields::open(value, "settled insert")?;
            Ok(SettledInsert {
                ordinal: fields.index("ordinal")?,
                table: fields.string("table")?,
                id: fields.string("id")?,
            })
        })?;
        let schedules = each(wire.array("schedules")?, |value| {
            let mut fields = Fields::open(value, "settled schedule")?;
            Ok(SettledSchedule {
                ordinal: fields.index("ordinal")?,
                id: fields.string("id")?,
            })
        })?;
        let uploads = each(wire.array("uploads")?, |value| {
            let mut fields = Fields::open(value, "settled upload")?;
            Ok(SettledUpload {
                ordinal: fields.index("ordinal")?,
                url: fields.string("url")?,
            })
        })?;
        let merge = each(wire.array("merge")?, |value| {
            let mut fields = Fields::open(value, "settled merge")?;
            Ok(SettledMerge {
                effect_id: fields.string("effectId")?,
                table: fields.string("table")?,
                row_id: fields.string("rowId")?,
                field: fields.string("field")?,
                kind: fields.kind("kind")?,
                hash: fields.string("hash")?,
            })
        })?;
        let authoritative = each(wire.array("authoritative")?, AuthoritativeChange::decode)?;
        let (verdict, reason) = match (outcome, result, error) {
            (PushOutcome::Applied, Some(_), None) => (PushVerdict::Applied, None),
            (outcome, None, Some(failure)) => Self::failure(outcome, failure)?,
            _ => {
                return Err(RemoteError::protocol(
                    "embedded:push settlement carries the wrong payload for its outcome",
                ))
            }
        };
        Ok(Self {
            mutation_id,
            verdict,
            reason,
            inserts,
            schedules,
            uploads,
            merge,
            authoritative,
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
            (PushOutcome::Rejected, "EMBEDDED_REJECTED", _, None) => {
                PushVerdict::Rejected(RejectionCode::Rejected)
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

impl AuthoritativeChange {
    fn decode(value: JsonValue) -> RemoteResult<Self> {
        let mut fields = Fields::open(value, "authoritative change")?;
        let op = fields.string("op")?;
        Ok(match op.as_str() {
            "put" => Self::Put {
                table: fields.string("table")?,
                row_id: fields.string("rowId")?,
                fields: fields.required("fields")?,
                plain_hash: fields.string("plainHash")?,
            },
            "del" => Self::Delete {
                table: fields.string("table")?,
                row_id: fields.string("rowId")?,
                plain_hash: fields.string("plainHash")?,
            },
            _ => {
                return Err(RemoteError::protocol(
                    "authoritative change names an unknown op",
                ))
            }
        })
    }
}

/// Every item of a wire array, each decoded by `decode`.
fn each<T>(
    items: Vec<JsonValue>,
    decode: impl FnMut(JsonValue) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.into_iter().map(decode).collect()
}
