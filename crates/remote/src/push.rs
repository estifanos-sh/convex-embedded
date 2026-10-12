use storage::push::Image;
use storage::{MergeEffectRecord, MergeFieldKind, QueuedPush};

use crate::{
    codec::{Number, Object},
    fields::Fields,
    json::Json,
    sync::{SerializedArgs, Value},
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
            .then(|| Self(value::Hex::encode(&bytes)))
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
        if consumed_seq < 0 {
            return Err(RemoteError::protocol(
                "replica consumed sequence must be non-negative",
            ));
        }
        Ok(Object::default()
            .text("kind", "progress")
            .text("replicaId", &self.0)
            .value("consumedSeq", Value::Int64(consumed_seq))
            .value("runtime", runtime.value())
            .request())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeWireIdentity {
    pub schema_hash: String,
    pub module_graph_hash: String,
    pub contract_id: String,
}

impl RuntimeWireIdentity {
    /// The runtime as a request names it.
    pub(crate) fn value(&self) -> Value {
        crate::codec::Object::default()
            .text("schemaHash", &self.schema_hash)
            .text("moduleGraphHash", &self.module_graph_hash)
            .text("contractId", &self.contract_id)
            .finish()
    }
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
    pub args: Value,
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
                    || value::Domain::PAYLOAD.hash(&effect.payload) != effect.hash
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
            args: push.args,
            id_paths: push.id_paths,
            mutation_time_hlc: push.mutation_time,
            rng_seed: push.random_seed,
            local_schedule_ids: push.local_schedules,
        })
    }

    /// The replay as the push endpoint takes it, under the replica's id and the root it keeps
    /// across a reclaim.
    /// The settle path's arguments: `embedded:push`'s `{ request }`, naming the function.
    pub fn args<'a>(
        &'a self,
        replica: &'a ReplicaId,
        root: &'a ReplicaId,
        consumed_seq: i64,
    ) -> RemoteResult<SerializedArgs> {
        let mut fields = self.replay(replica, root, consumed_seq, None)?;
        fields.push(("kind", Json::Text("mutation")));
        fields.push(("functionName", Json::Text(&self.function)));
        fields.push(("args", Json::Value(&self.args)));
        // The wire carries a function's arguments `{ request }` as a one-element array.
        let json = Json::Object(vec![("request", Json::Object(fields))]);
        let mut out = String::with_capacity(json.size() + 2);
        out.push('[');
        json.write(&mut out);
        out.push(']');
        Ok(SerializedArgs::new(out))
    }

    /// The direct path's arguments: the mutation's own, with the replay under its reserved
    /// argument, naming the replay it is sent behind when that one is unanswered.
    pub fn direct_args<'a>(
        &'a self,
        replica: &'a ReplicaId,
        root: &'a ReplicaId,
        consumed_seq: i64,
        after: Option<&'a str>,
    ) -> RemoteResult<SerializedArgs> {
        let replay = Json::Object(self.replay(replica, root, consumed_seq, after)?);
        let mut args = String::new();
        storage::json::write(&self.args, &mut args);
        // `replay` checked the arguments are an object: they are written as one, `{…}`.
        args.pop();
        let mut out = String::with_capacity(args.len() + replay.size() + 24);
        out.push('[');
        out.push_str(&args);
        if args.len() > 1 {
            out.push(',');
        }
        storage::json::write_text(REPLAY_FIELD, &mut out);
        out.push(':');
        replay.write(&mut out);
        out.push_str("}]");
        Ok(SerializedArgs::new(out))
    }

    /// The replay a push carries beside the mutation's name and arguments.
    fn replay<'a>(
        &'a self,
        replica: &'a ReplicaId,
        root: &'a ReplicaId,
        consumed_seq: i64,
        after: Option<&'a str>,
    ) -> RemoteResult<Vec<(&'static str, Json<'a>)>> {
        if self.commit_seq <= 0 || consumed_seq < 0 || consumed_seq >= self.commit_seq {
            return Err(RemoteError::protocol(
                "replica progress does not precede the mutation commit sequence",
            ));
        }
        if !matches!(self.args, Value::Object(_)) {
            return Err(RemoteError::protocol(
                "Embedded mutation arguments must be an object",
            ));
        }
        let list = |items: Vec<Json<'a>>| Json::List(items);
        let mut fields = vec![
            ("replicaId", Json::Text(&replica.0)),
            ("replicaRoot", Json::Text(&root.0)),
            ("commitSeq", Json::Owned(Value::Int64(self.commit_seq))),
            ("consumedSeq", Json::Owned(Value::Int64(consumed_seq))),
            ("mutationId", Json::Text(&self.mutation_id)),
            ("replayId", Json::Text(&self.replay_id)),
            ("logicalFingerprint", Json::Text(&self.logical_fingerprint)),
            ("runtime", Json::Owned(self.runtime.value())),
            (
                "mutationTime",
                Json::Owned(Value::Float64(self.mutation_time_hlc)),
            ),
            ("randomSeed", Json::Text(&self.rng_seed)),
            (
                "inserts",
                list(
                    self.inserts
                        .iter()
                        .map(|insert| Json::Owned(insert.value()))
                        .collect(),
                ),
            ),
            (
                "reads",
                list(
                    self.read_set
                        .iter()
                        .map(|read| Json::Owned(read.value()))
                        .collect(),
                ),
            ),
            (
                "schedules",
                list(
                    self.schedules
                        .iter()
                        .map(|schedule| {
                            Json::Owned(reference(&schedule.mutation_id, schedule.ordinal))
                        })
                        .collect(),
                ),
            ),
            (
                "uploads",
                list(
                    self.uploads
                        .iter()
                        .map(|upload| Json::Owned(reference(&upload.mutation_id, upload.ordinal)))
                        .collect(),
                ),
            ),
            (
                "merge",
                list(self.merge.iter().map(MergeEffect::json).collect()),
            ),
            (
                "revisionCheckpoints",
                list(
                    self.revision_checkpoints
                        .iter()
                        .map(RevisionCheckpoint::json)
                        .collect(),
                ),
            ),
            (
                "afterImages",
                list(
                    self.after_images
                        .iter()
                        .map(RevisionCandidate::json)
                        .collect(),
                ),
            ),
        ];
        if let Some(after) = after {
            fields.push(("after", Json::Text(after)));
        }
        Ok(fields)
    }
}

/// The argument a replicated mutation's replay travels under on the direct path.
const REPLAY_FIELD: &str = "embeddedReplay";

/// An ordinal as the double JavaScript reads it.
fn ordinal(ordinal: usize) -> Value {
    Value::Float64(Number::encode(i64::try_from(ordinal).unwrap_or(i64::MAX)))
}

/// The `at`th schedule or upload `mutation_id` made.
fn reference(mutation_id: &str, at: usize) -> Value {
    Object::default()
        .text("mutationId", mutation_id)
        .value("ordinal", ordinal(at))
        .finish()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertRef {
    pub mutation_id: String,
    pub ordinal: usize,
    pub table: String,
    /// The id the device minted for the row: its lineage id, which an id inside a collaborative
    /// value names it by until and after the deployment inserts it.
    pub local_id: Option<String>,
}

impl InsertRef {
    fn value(&self) -> Value {
        let object = Object::default()
            .text("mutationId", &self.mutation_id)
            .value("ordinal", ordinal(self.ordinal))
            .text("table", &self.table);
        match &self.local_id {
            Some(local_id) => object.text("localId", local_id),
            None => object,
        }
        .finish()
    }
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

/// A row whose collaborative fields the optimistic run read without writing them. The hosted
/// replay raises `EMBEDDED_REBASE` when a foreign effect sits past one of these witnesses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRead {
    pub table: String,
    pub id: String,
    /// What the optimistic run read; the remote driver re-reads it from the local manifest at
    /// dispatch so a retry after the releasing pull carries what that pull integrated.
    pub merge: Vec<MergeReadWitness>,
}

impl MergeRead {
    fn value(&self) -> Value {
        let witnesses = self
            .merge
            .iter()
            .map(|witness| {
                let object = Object::default().text("field", &witness.field);
                match witness.cursor {
                    Some(cursor) => object.value("cursor", Value::Int64(cursor)),
                    None => object,
                }
                .finish()
            })
            .collect();
        Object::default()
            .text("table", &self.table)
            .text("rowId", &self.id)
            .value("merge", Value::Array(witnesses))
            .finish()
    }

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeReadWitness {
    pub field: String,
    pub cursor: Option<i64>,
}

/// One immutable merge effect. Its payload is opaque causal bytes; no materialized value,
/// sequence-derived base, or projection hash crosses this boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct MergeEffect {
    pub effect_id: storage::EffectId,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub payload: Vec<u8>,
    pub hash: storage::Digest,
    pub intent: Value,
}

impl MergeEffect {
    fn json(&self) -> Json<'_> {
        Json::Object(vec![
            ("effectId", Json::Bytes(&self.effect_id)),
            ("table", Json::Text(&self.table)),
            ("rowId", Json::Text(&self.row_id)),
            ("field", Json::Text(&self.field)),
            ("kind", Json::Text(self.kind.as_wire())),
            ("payload", Json::Bytes(&self.payload)),
            ("hash", Json::Bytes(&self.hash)),
            ("intent", Json::Value(&self.intent)),
        ])
    }

    /// A merge effect the store authored, as its push carries it.
    fn decode(effect: MergeEffectRecord) -> RemoteResult<Self> {
        let Some(intent) = effect.intent else {
            return Err(RemoteError::protocol(
                "a queued merge effect names no intent",
            ));
        };
        Ok(Self {
            effect_id: effect.effect_id,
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
#[derive(Debug, Clone, PartialEq)]
pub struct RevisionCandidate {
    pub table: String,
    pub row_id: String,
    pub content: RevisionContent,
    /// The collaborative values the write left, beside its plain value; a refused write's
    /// revision restores them.
    pub collaborative: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RevisionContent {
    Value(Value),
    Deleted,
}

impl RevisionCandidate {
    fn json(&self) -> Json<'_> {
        let mut fields = vec![
            ("table", Json::Text(&self.table)),
            ("rowId", Json::Text(&self.row_id)),
        ];
        match &self.content {
            RevisionContent::Deleted => fields.push(("content", Json::Text("deleted"))),
            RevisionContent::Value(value) => {
                fields.push(("content", Json::Text("value")));
                fields.push(("value", Json::Value(value)));
                if let Some(collaborative) = &self.collaborative {
                    fields.push(("collaborative", Json::Value(collaborative)));
                }
            }
        }
        Json::Object(fields)
    }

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
                    content: RevisionContent::Value(value),
                    collaborative,
                }
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RevisionCheckpoint {
    pub ordinal: usize,
    /// `create`, `retain` or `restore`: the deployment judges it, and dispatch only tells a
    /// restore by the revision it carries.
    pub operation: String,
    pub table: String,
    pub row_id: String,
    /// The content address this device named its revision by for a `create` or `retain`, which
    /// the settlement's revisions confirm or drop; the deployment derives its own.
    pub rev_id: Option<String>,
    /// The revision a restore of a refused write carries: the deployment never held one it denied.
    pub revision: Option<Value>,
    /// Where `revision` names a local id; dispatch maps each to its hosted id.
    pub id_paths: Vec<String>,
}

impl RevisionCheckpoint {
    fn json(&self) -> Json<'_> {
        let mut fields = vec![
            ("ordinal", Json::Owned(ordinal(self.ordinal))),
            ("operation", Json::Text(&self.operation)),
            ("table", Json::Text(&self.table)),
            ("rowId", Json::Text(&self.row_id)),
        ];
        if let Some(revision) = &self.revision {
            fields.push(("revision", Json::Value(revision)));
        }
        Json::Object(fields)
    }

    /// The `ordinal`th checkpoint the store queued, its revision as Convex JSON.
    fn decode((ordinal, checkpoint): (usize, storage::push::Checkpoint)) -> Self {
        Self {
            ordinal,
            operation: checkpoint.operation,
            table: checkpoint.table,
            row_id: checkpoint.row_id,
            rev_id: checkpoint.rev_id,
            revision: checkpoint.revision,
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
    pub effect_id: storage::EffectId,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
    pub hash: storage::Digest,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AuthoritativeChange {
    Put {
        table: String,
        row_id: String,
        fields: Value,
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

/// The closed replay failure shape: `code`, a bounded diagnostic `reason`, an inadmissible
/// append's `refusal`, and a rejection's `ConvexError` `data`, which the deployment discloses as
/// Convex discloses an application error's data to its client.
struct PushFailure {
    code: String,
    reason: Option<String>,
    refusal: Option<String>,
    data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PushResponse {
    pub mutation_id: String,
    pub verdict: PushVerdict,
    /// The deployment's bounded explanation of a rejection. Diagnostic only: it is reported on the
    /// tick and never persisted, and the durable disposition stays the closed code.
    pub reason: Option<String>,
    /// A rejection's `ConvexError` data, kept on the mutation's receipt as its error's `data`.
    pub data: Option<Value>,
    pub inserts: Vec<SettledInsert>,
    pub schedules: Vec<SettledSchedule>,
    pub uploads: Vec<SettledUpload>,
    pub revisions: std::sync::Arc<[storage::RemoteRevisionMapping]>,
    pub merge: Vec<SettledMerge>,
    pub authoritative: Vec<AuthoritativeChange>,
}

impl PushResponse {
    pub fn decode(value: Value) -> RemoteResult<Self> {
        let mut wire = Fields::exact(
            value,
            "push settlement",
            &[
                "mutationId",
                "outcome",
                "result",
                "error",
                "inserts",
                "schedules",
                "uploads",
                "revisions",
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
                let mut error = Fields::exact(
                    error,
                    "push failure",
                    &["code", "reason", "refusal", "data"],
                )?;
                Ok::<_, RemoteError>(PushFailure {
                    code: error.string("code")?,
                    reason: error.present_string("reason")?,
                    refusal: error.present_string("refusal")?,
                    data: error.present("data"),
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
        let revisions = each(wire.array("revisions")?, |value| {
            let mut fields = Fields::open(value, "settled revision")?;
            Ok(storage::RemoteRevisionMapping {
                ordinal: fields.index("ordinal")?,
                rev_id: fields.string("revId")?,
            })
        })?
        .into();
        let merge = each(wire.array("merge")?, |value| {
            let mut fields = Fields::open(value, "settled merge")?;
            Ok(SettledMerge {
                effect_id: fields.digest("effectId")?,
                table: fields.string("table")?,
                row_id: fields.string("rowId")?,
                field: fields.string("field")?,
                kind: fields.kind("kind")?,
                hash: fields.digest("hash")?,
            })
        })?;
        let authoritative = each(wire.array("authoritative")?, AuthoritativeChange::decode)?;
        let (verdict, reason, data) = match (outcome, result, error) {
            (PushOutcome::Applied, Some(_), None) => (PushVerdict::Applied, None, None),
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
            data,
            inserts,
            schedules,
            uploads,
            revisions,
            merge,
            authoritative,
        })
    }

    fn failure(
        outcome: PushOutcome,
        failure: PushFailure,
    ) -> RemoteResult<(PushVerdict, Option<String>, Option<Value>)> {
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
        let data = failure.data;
        let verdict = match (outcome, failure.code.as_str(), &reason, refusal, &data) {
            (PushOutcome::Rejected, "EMBEDDED_REJECTED", _, None, Some(data)) => {
                // A receipt holds what the deployment's ledger holds; data past that bound is
                // refused as the deployment refuses it, keeping no data.
                if let Some(refused) = storage::Rejection::refused(data) {
                    return Ok((
                        PushVerdict::Rejected(RejectionCode::Inadmissible(
                            storage::Refusal::LimitExceeded,
                        )),
                        Some(refused),
                        None,
                    ));
                }
                PushVerdict::Rejected(RejectionCode::Rejected)
            }
            (PushOutcome::Rejected, "EMBEDDED_REJECTED", _, None, None) => {
                PushVerdict::Rejected(RejectionCode::Rejected)
            }
            (PushOutcome::Rejected, "EMBEDDED_INADMISSIBLE", _, Some(refusal), None) => {
                PushVerdict::Rejected(RejectionCode::Inadmissible(refusal))
            }
            (PushOutcome::Rebase, "EMBEDDED_REBASE", None, None, None) => PushVerdict::Rebase,
            _ => {
                return Err(RemoteError::protocol(
                    "embedded:push settlement error does not match its outcome",
                ))
            }
        };
        Ok((verdict, reason, data))
    }

    #[must_use]
    pub fn outcome(&self) -> PushOutcome {
        self.verdict.outcome()
    }
}

impl AuthoritativeChange {
    fn decode(value: Value) -> RemoteResult<Self> {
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
    items: Vec<Value>,
    decode: impl FnMut(Value) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.into_iter().map(decode).collect()
}
