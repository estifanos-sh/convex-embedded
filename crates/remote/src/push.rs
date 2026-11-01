//! A device's batch push (docs/spec/sync/push.yaml, Batch): the records it sends in one
//! `embedded:push` call, each beside the mutation that authored it, and the deployment's answer for
//! each.

use sequence::Record;
use storage::push::Image;
use storage::{Epoch, QueuedPush};

use crate::{
    codec::{Number, Object},
    fields::Fields,
    json::Json,
    pull::Capability,
    sync::{SerializedArgs, Value},
    RemoteError, RemoteResult,
};

/// A replica's delivery identity as the wire carries it: 32 lowercase hex digits, nonzero.
#[derive(Clone, PartialEq, Eq)]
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
        Object::default()
            .text("schemaHash", &self.schema_hash)
            .text("moduleGraphHash", &self.module_graph_hash)
            .text("contractId", &self.contract_id)
            .finish()
    }
}

/// One queued local mutation: what its record travels with, everything its claim names
/// (docs/spec/mutations/admission.yaml, Claim),
/// and what the deployment's run of it must match or answer.
#[derive(Debug, Clone, PartialEq)]
pub struct PushEnvelope {
    pub mutation_id: String,
    pub logical_fingerprint: String,
    pub commit_seq: i64,
    pub runtime: RuntimeWireIdentity,
    pub function: String,
    pub args: Value,
    pub id_paths: Vec<String>,
    pub mutation_time_hlc: f64,
    /// The id the device minted for each row it inserted, by ordinal.
    pub id_allocations: Vec<String>,
    pub local_schedule_ids: Vec<String>,
    pub inserts: Vec<InsertRef>,
    /// Each row whose collaborative fields its run read without writing.
    pub reads: Vec<(String, String)>,
    /// The seq each collaborative field of a row its run read, and each field it wrote, stood
    /// on, by `fieldRef`, as its commit found them.
    pub bases: Vec<(String, u64, Option<Capability>)>,
    pub uploads: usize,
    /// Each file its run stored, by ordinal: the id the device minted, which binding to the
    /// hosted id its upload answered rewrites.
    pub files: Vec<String>,
    /// Each row the mutation wrote, by table and row id: the call names it by its hosted id.
    pub written: Vec<(String, String)>,
    /// The table and local row id of each row it wrote as the queue holds it, which binding to
    /// hosted ids rewrites in `written`; the settlement addresses the device's rows by them.
    pub local_images: Vec<(String, String)>,
    pub revision_checkpoints: Vec<RevisionCheckpoint>,
}

impl PushEnvelope {
    pub fn decode(fields: &storage::Fields<'_>, queued: QueuedPush) -> RemoteResult<Self> {
        let push = queued.push;
        let caps = fields.based(&push.mutation_id, &push.bases)?;
        if push.logical_fingerprint.is_empty() {
            return Err(RemoteError::protocol(
                "push envelope names no logical fingerprint",
            ));
        }
        let uploads = usize::try_from(push.uploads)
            .map_err(|_| RemoteError::protocol("push names more uploads than it can hold"))?;
        Ok(Self {
            id_allocations: push
                .inserts
                .iter()
                .map(|insert| insert.local_id.clone())
                .collect(),
            inserts: push
                .inserts
                .into_iter()
                .map(|insert| InsertRef {
                    table: insert.table,
                    local_id: insert.local_id,
                })
                .collect(),
            bases: push
                .bases
                .into_iter()
                .zip(caps)
                .map(|(base, cap)| {
                    (
                        base.r#ref,
                        u64::try_from(base.seq).unwrap_or(0),
                        cap.map(|cap| Capability {
                            seq: cap.seq,
                            cap: value::Hex::encode(&cap.seal),
                        }),
                    )
                })
                .collect(),
            reads: push
                .reads
                .into_iter()
                .map(|read| (read.table, read.row_id))
                .collect(),
            written: push
                .after_images
                .into_iter()
                .map(
                    |(Image::Value { table, row_id, .. } | Image::Deleted { table, row_id })| {
                        (table, row_id)
                    },
                )
                .collect(),
            local_images: Vec::new(),
            revision_checkpoints: push
                .revision_checkpoints
                .into_iter()
                .enumerate()
                .map(RevisionCheckpoint::decode)
                .collect(),
            mutation_id: push.mutation_id,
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
            local_schedule_ids: push.local_schedules,
            uploads,
            files: push.files,
        })
    }

    /// The record's entry in a batch: the mutation its device ran, its record's bytes, what its
    /// claim names, the rows its run read and wrote, by hosted id, and the seq each field it wrote
    /// stood on. The answer carries only the rows the deployment's run wrote, so the entry names
    /// none.
    pub(crate) fn pushed<'a>(&'a self, record: &Record) -> Json<'a> {
        let read = self
            .reads
            .iter()
            .map(|(table, row_id)| (table.as_str(), row_id.as_str()))
            .chain(
                self.written
                    .iter()
                    .map(|(table, row_id)| (table.as_str(), row_id.as_str())),
            )
            .collect::<Vec<_>>();
        let mut named: std::collections::BTreeMap<&str, (u64, Option<&Capability>)> = self
            .bases
            .iter()
            .map(|(reference, base, cap)| (reference.as_str(), (*base, cap.as_ref())))
            .collect();
        let written = record
            .fields
            .iter()
            .map(|write| (String::from_utf8_lossy(&write.field), write.base))
            .collect::<Vec<_>>();
        for (field, base) in &written {
            named.insert(field, (*base, None));
        }
        let bases = named
            .into_iter()
            .map(|(reference, (base, cap))| {
                let mut entry = vec![("base", Json::Owned(count(base)))];
                if let Some(cap) = cap {
                    entry.push((
                        "cap",
                        Json::Object(vec![
                            ("cap", Json::Text(&cap.cap)),
                            ("seq", Json::Owned(count(cap.seq))),
                        ]),
                    ));
                }
                entry.push(("ref", Json::Owned(Value::String(reference.to_owned()))));
                Json::Object(entry)
            })
            .collect();
        Json::Object(vec![
            ("args", Json::Value(&self.args)),
            ("bases", Json::List(bases)),
            (
                "files",
                Json::List(
                    self.files
                        .iter()
                        .enumerate()
                        .map(|(at, storage_id)| {
                            Json::Object(vec![
                                ("ordinal", Json::Owned(ordinal(at))),
                                ("storageId", Json::Text(storage_id)),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("functionName", Json::Text(&self.function)),
            (
                "idPaths",
                Json::List(self.id_paths.iter().map(|path| Json::Text(path)).collect()),
            ),
            (
                "inserts",
                Json::List(
                    self.inserts
                        .iter()
                        .enumerate()
                        .map(|(at, insert)| insert.json(at))
                        .collect(),
                ),
            ),
            ("logicalFingerprint", Json::Text(&self.logical_fingerprint)),
            (
                "mutationTime",
                Json::Owned(Value::Float64(self.mutation_time_hlc)),
            ),
            ("randomSeed", Json::Text(&self.mutation_id)),
            ("reads", rows(read)),
            ("record", Json::Owned(Value::Bytes(record.encode()))),
            (
                "revisionCheckpoints",
                Json::List(
                    self.revision_checkpoints
                        .iter()
                        .map(RevisionCheckpoint::json)
                        .collect(),
                ),
            ),
            ("schedules", ordinals(self.local_schedule_ids.len())),
            ("uploads", ordinals(self.uploads)),
        ])
    }

    /// The entry of a record no call can carry: a call carrying it alone measures `bytes`, past
    /// Convex's argument bound. The deployment answers it `limitExceeded` in Convex's words.
    pub(crate) fn oversize<'a>(&'a self, record: &Record, bytes: usize) -> Json<'a> {
        self.stub(
            record,
            (
                "oversize",
                Json::Owned(count(u64::try_from(bytes).unwrap_or(u64::MAX))),
            ),
        )
    }

    /// The entry of a record a call carrying it alone the deployment failed untyped with `reason`:
    /// the deployment answers it `EMBEDDED_REJECTED` with that reason, as Convex's client rejects
    /// a mutation its deployment failed rather than send it again.
    pub(crate) fn failed<'a>(&'a self, record: &Record, reason: &'a str) -> Json<'a> {
        self.stub(record, ("failed", Json::Text(reason)))
    }

    /// A stub of the record: its counter and first clock and the mutation, with no edits,
    /// arguments or effects, and `why` it travels so, which the deployment refuses without running
    /// it, spending the counter, so the device archives the record as it archives any refusal.
    fn stub<'a>(&'a self, record: &Record, why: (&'static str, Json<'a>)) -> Json<'a> {
        let header = Record {
            counter: record.counter,
            clock: record.clock,
            since: record.since,
            fields: Vec::new(),
        };
        let mut entry = vec![
            ("args", Json::Owned(Value::Object(value::Object::default()))),
            ("bases", Json::List(Vec::new())),
            ("files", Json::List(Vec::new())),
            ("functionName", Json::Text(&self.function)),
            ("idPaths", Json::List(Vec::new())),
            ("inserts", Json::List(Vec::new())),
            ("logicalFingerprint", Json::Text(&self.logical_fingerprint)),
            (
                "mutationTime",
                Json::Owned(Value::Float64(self.mutation_time_hlc)),
            ),
            ("randomSeed", Json::Text(&self.mutation_id)),
            ("reads", Json::List(Vec::new())),
            ("record", Json::Owned(Value::Bytes(header.encode()))),
            ("revisionCheckpoints", Json::List(Vec::new())),
            ("schedules", Json::List(Vec::new())),
            ("uploads", Json::List(Vec::new())),
        ];
        entry.push(why);
        Json::Object(entry)
    }
}

/// Rows as an entry names them, by table and hosted id.
fn rows<'a>(rows: Vec<(&'a str, &'a str)>) -> Json<'a> {
    Json::List(
        rows.into_iter()
            .map(|(table, row_id)| {
                Json::Object(vec![
                    ("rowId", Json::Text(row_id)),
                    ("table", Json::Text(table)),
                ])
            })
            .collect(),
    )
}

/// One ordinal a scheduled function or upload URL its run made.
fn ordinals<'a>(count: usize) -> Json<'a> {
    Json::List(
        (0..count)
            .map(|at| Json::Object(vec![("ordinal", Json::Owned(ordinal(at)))]))
            .collect(),
    )
}

/// One field's pin a call carries (`server/batch.ts` `pins`): the seq every record the device may
/// still push of the field stands at or above, and the capability that shows a page disclosed it
/// to the device, which a first pin needs; no seq releases it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pin {
    pub field: String,
    pub seq: Option<u64>,
    pub capability: Option<Capability>,
}

impl Pin {
    pub(crate) fn value(&self) -> Value {
        let mut pin = Object::default().text("field", &self.field);
        if let Some(capability) = &self.capability {
            let shown = Object::default()
                .text("cap", &capability.cap)
                .value("seq", count(capability.seq));
            pin = pin.value("capability", shown.finish());
        }
        if let Some(seq) = self.seq {
            pin = pin.value("seq", count(seq));
        }
        pin.finish()
    }

    fn json(&self) -> Json<'_> {
        let mut out = Vec::new();
        if let Some(capability) = &self.capability {
            out.push((
                "capability",
                Json::Object(vec![
                    ("cap", Json::Text(&capability.cap)),
                    ("seq", Json::Owned(count(capability.seq))),
                ]),
            ));
        }
        out.push(("field", Json::Text(&self.field)));
        if let Some(seq) = self.seq {
            out.push(("seq", Json::Owned(count(seq))));
        }
        Json::Object(out)
    }
}

/// Why the deployment refused a capability (`CAPABILITY_CODES`), each `EMBEDDED_INVALID_ARGUMENT`.
pub(crate) const CAPABILITY_REFUSALS: [&str; 3] =
    ["capabilityMissing", "capabilityForeign", "capabilityStale"];

/// What the deployment did with one pin a call carried (`component/sequenced/pins.ts`
/// `pinAnswerValidator`): took it, or refused a first pin whose capability is not its own for the
/// caller and field, naming the refusal; a refused pin pins nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pinned {
    Taken,
    Refused(&'static str),
}

impl Pinned {
    pub(crate) fn decode(value: Value) -> RemoteResult<Self> {
        if matches!(value, Value::Null) {
            return Ok(Self::Taken);
        }
        let mut refused = Fields::exact(value, "pin refusal", &["code", "refusal"])?;
        if refused.string("code")? != "EMBEDDED_INVALID_ARGUMENT" {
            return Err(refused.invalid("code", "EMBEDDED_INVALID_ARGUMENT"));
        }
        let refusal = refused.string("refusal")?;
        CAPABILITY_REFUSALS
            .iter()
            .find(|known| **known == refusal)
            .map(|known| Self::Refused(known))
            .ok_or_else(|| refused.invalid("refusal", "a capability refusal"))
    }
}

/// docs/spec/sync/push.yaml, Forward
pub(crate) struct Forward<'a> {
    pub replica: &'a ReplicaId,
    pub root: &'a ReplicaId,
    pub runtime: &'a RuntimeWireIdentity,
    pub function: &'a str,
    pub args: crate::ConvexArgs,
    pub shown: Vec<storage::Shown>,
}

impl Forward<'_> {
    pub(crate) fn args(self) -> crate::ConvexArgs {
        Object::default()
            .text("kind", "forward")
            .text("replicaId", self.replica.as_str())
            .text("replicaRoot", self.root.as_str())
            .value("runtime", self.runtime.value())
            .text("functionName", self.function)
            .value("args", Value::Object(self.args))
            .value(
                "shown",
                Value::Array(
                    self.shown
                        .into_iter()
                        .map(|shown| Value::String(shown.name))
                        .collect(),
                ),
            )
            .request()
    }
}

/// The epoch of the deployment's state a store replicated, as every push that writes names it:
/// `null` before any reset (docs/spec/sync/reset.md, Pushed).
pub(crate) fn epoch(epoch: &Epoch) -> Value {
    match epoch {
        Epoch::Before => Value::Null,
        Epoch::Named(id) => Value::String(id.clone()),
    }
}

/// A batch call's arguments: `embedded:push`'s `{ request }`, the replica and the root it was
/// first minted as, which the id prefixes it inserts under belong to, the replica's records in
/// counter order, `acked`, the newest counter whose answer the device holds, through which the
/// deployment retires its receipts, `pending`, the replica's merged records still pending
/// before the batch, which each field's `B` folds on with the batch's records before each one,
/// `pins`, the replica's pins the deployment holds otherwise, `epoch`, the epoch of the
/// deployment's state the store replicated (docs/spec/sync/reset.md, Pushed), and `partition`, the
/// one the store stands in until an answer of the replica is held
/// (docs/spec/mutations/admission.yaml, Partitioned).
pub(crate) struct Batch<'a> {
    pub deployment: &'a str,
    pub epoch: &'a Epoch,
    pub partition: Option<&'a str>,
    pub replica: &'a ReplicaId,
    pub root: &'a ReplicaId,
    pub runtime: &'a RuntimeWireIdentity,
    pub acked: Option<u64>,
    pub pending: &'a [u64],
    pub pins: &'a [Pin],
    pub records: Vec<Json<'a>>,
}

impl<'a> Batch<'a> {
    fn request(self) -> Json<'a> {
        let acked = self.acked.map_or_else(|| Value::Float64(-1.0), count);
        let mut request = vec![
            ("acked", Json::Owned(acked)),
            ("deployment", Json::Text(self.deployment)),
        ];
        request.push(("epoch", Json::Owned(epoch(self.epoch))));
        request.push(("kind", Json::Text("batch")));
        if let Some(partition) = self.partition {
            request.push(("partition", Json::Text(partition)));
        }
        request.extend([
            (
                "pending",
                Json::List(
                    self.pending
                        .iter()
                        .map(|counter| Json::Owned(count(*counter)))
                        .collect(),
                ),
            ),
            (
                "pins",
                Json::List(self.pins.iter().map(Pin::json).collect()),
            ),
            ("records", Json::List(self.records)),
            ("replicaId", Json::Text(self.replica.as_str())),
            ("replicaRoot", Json::Text(self.root.as_str())),
            ("runtime", Json::Owned(self.runtime.value())),
        ]);
        Json::Object(vec![("request", Json::Object(request))])
    }

    /// The call's arguments as Convex measures them against its bound: the arguments array and
    /// the request in it. Each record adds its entry's [`Json::measure`] to it.
    pub(crate) fn measure(self) -> usize {
        2 + self.request().measure()
    }

    pub(crate) fn args(self) -> SerializedArgs {
        // The wire carries a function's arguments `{ request }` as a one-element array.
        let json = self.request();
        let mut out = String::with_capacity(json.size() + 2);
        out.push('[');
        json.write(&mut out);
        out.push(']');
        SerializedArgs::new(out)
    }
}

/// An ordinal as the double JavaScript reads it.
fn ordinal(ordinal: usize) -> Value {
    Value::Float64(Number::encode(i64::try_from(ordinal).unwrap_or(i64::MAX)))
}

/// A counter, clock or seq as the double JavaScript reads it: every one is a safe integer
/// (`sequence::id`), so the double holds it exactly.
pub(crate) fn count(count: u64) -> Value {
    Value::Float64(Number::encode(i64::try_from(count).unwrap_or(i64::MAX)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertRef {
    pub table: String,
    /// The id the device minted for the row: its lineage id, which an id inside a collaborative
    /// value names it by until and after the deployment inserts it.
    pub local_id: String,
}

impl InsertRef {
    fn json(&self, at: usize) -> Json<'_> {
        Json::Object(vec![
            ("localId", Json::Text(&self.local_id)),
            ("ordinal", Json::Owned(ordinal(at))),
            ("table", Json::Text(&self.table)),
        ])
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RevisionCheckpoint {
    pub ordinal: usize,
    /// `create`, `retain` or `restore`: the deployment judges it, and the push only tells a
    /// restore by the revision it carries.
    pub operation: String,
    pub table: String,
    pub row_id: String,
    /// The content address this device named its revision by for a `create` or `retain`, which
    /// the settlement's revisions confirm or drop; the deployment derives its own.
    pub rev_id: Option<String>,
    /// The revision a restore of a refused write carries: the deployment never held one it denied.
    pub revision: Option<Value>,
}

impl RevisionCheckpoint {
    fn json(&self) -> Json<'_> {
        let mut fields = vec![
            ("operation", Json::Text(&self.operation)),
            ("ordinal", Json::Owned(ordinal(self.ordinal))),
        ];
        if let Some(revision) = &self.revision {
            fields.push(("revision", Json::Value(revision)));
        }
        fields.push(("rowId", Json::Text(&self.row_id)));
        fields.push(("table", Json::Text(&self.table)));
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
        }
    }
}

/// The only public codes a refused record may carry.
///
/// Server-provided reasons are deliberately neither accepted nor retained: they are arbitrary
/// application text and must not cross the durable remote boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectionCode {
    Rejected,
    Inadmissible(storage::Refusal),
    /// The deployment holds another claim under the record's counter, or settled and retired it
    /// before the device held its answer: its outcome is not known here, and the rows the next
    /// pull carries are the deployment's.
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

/// How the deployment answered one record (docs/spec/mutations/admission.yaml, Verdict). `Merge`,
/// `Head` and `None` apply the mutation: merged as authored, its run's write sequenced under the
/// deployment's writer, or its run writing no collaborative field. The rest settle nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Merge,
    Head,
    None,
    Rejected(RejectionCode),
    /// A counter the device acknowledged, whose receipt the deployment has retired.
    Acked,
    /// A counter past the next the deployment admits: the device sends again from
    /// `ready_through + 1`.
    OutOfOrder,
    /// A record minting below its replica's clock: authored again from `clock`.
    Clock,
    /// docs/spec/mutations/admission.yaml, Unbound
    Unbound,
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

/// One record's answer, decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordAnswer {
    pub outcome: Outcome,
    pub ready_through: i64,
    pub clock: Option<u64>,
    /// The deployment's bounded explanation of a refusal. Diagnostic only: it is reported on the
    /// tick and never persisted, and the durable disposition stays the closed code.
    pub reason: Option<String>,
    /// A rejection's `ConvexError` data, kept on the mutation's receipt as its error's `data`.
    pub data: Option<Value>,
    pub inserts: Vec<SettledInsert>,
    pub schedules: Vec<SettledSchedule>,
    pub uploads: Vec<SettledUpload>,
    pub revisions: std::sync::Arc<[storage::RemoteRevisionMapping]>,
    /// The rows the deployment's run of the record wrote, as it left them.
    pub authoritative: Vec<AuthoritativeChange>,
    /// For a merged or Head'ed record, each field it writes, by `fieldRef`, with the capability
    /// its replica follows the field under until the record resolves.
    pub follow: Vec<(String, Capability)>,
    /// For a Head'ed record, each field its run queued a Head entry in that the record does not
    /// write and its push did not start, by `fieldRef`, with the seq the deployment pinned it at
    /// (docs/spec/fields/disclosure.yaml, Follow).
    pub heads: Vec<(String, u64)>,
}

impl RecordAnswer {
    /// The fields a merged or Head'ed record writes, each with the capability its replica follows
    /// it under until the record resolves and the record's `counter`; none for any other outcome.
    pub(crate) fn owned(
        &self,
        counter: u64,
    ) -> impl Iterator<Item = (String, Capability, u64)> + '_ {
        self.follow
            .iter()
            .filter(|_| matches!(self.outcome, Outcome::Merge | Outcome::Head))
            .map(move |(reference, capability)| (reference.clone(), capability.clone(), counter))
    }

    /// The pins a merged or Head'ed record's answer starts: each field it follows, at the seq its
    /// write stands on, and each it Head'ed, at the seq its entry stands on, which the deployment
    /// pinned for the replica where it held none.
    pub(crate) fn pins(&self) -> impl Iterator<Item = (&str, u64)> + '_ {
        self.follow
            .iter()
            .filter(|_| matches!(self.outcome, Outcome::Merge | Outcome::Head))
            .map(|(reference, capability)| (reference.as_str(), capability.seq))
            .chain(
                self.heads
                    .iter()
                    .map(|(reference, seq)| (reference.as_str(), *seq)),
            )
    }

    /// A batch call's answers, one per record it ran, in order, and the deployment's answer to
    /// each of its pins it took up, in order; the pins past those it did not reach.
    pub(crate) fn decode_batch(value: Value) -> RemoteResult<(Vec<Self>, Vec<Pinned>)> {
        let mut batch = Fields::exact(value, "batch answer", &["answers", "pinned"])?;
        let answers = batch
            .array("answers")?
            .into_iter()
            .map(Self::decode)
            .collect::<RemoteResult<_>>()?;
        let pinned = batch
            .array("pinned")?
            .into_iter()
            .map(Pinned::decode)
            .collect::<RemoteResult<_>>()?;
        Ok((answers, pinned))
    }

    pub fn decode(value: Value) -> RemoteResult<Self> {
        let mut wire = Fields::exact(
            value,
            "record answer",
            &[
                "outcome",
                "seq",
                "readyThrough",
                "handle",
                "clock",
                "effects",
                "error",
                "rows",
                "follow",
                "heads",
            ],
        )?;
        let outcome = wire.string("outcome")?;
        let ready_through = wire.integer("readyThrough")?;
        // docs/spec/sync/reset.md, Forgotten
        if ready_through < -1 {
            return Err(RemoteError::protocol(
                "embedded:push admits counters through one below -1",
            ));
        }
        let clock = wire.optional_count("clock")?;
        let error = wire
            .present("error")
            .map(|error| {
                let mut error = Fields::exact(
                    error,
                    "record refusal",
                    &["code", "reason", "refusal", "data"],
                )?;
                Ok::<_, RemoteError>((
                    error.string("code")?,
                    error.present_string("reason")?,
                    error.present_string("refusal")?,
                    error.present("data"),
                ))
            })
            .transpose()?;
        let effects = wire.present("effects");
        let authoritative = each(wire.array("rows")?, AuthoritativeChange::decode)?;
        let follow = Self::follow(wire.present("follow"))?;
        let heads = Self::heads(wire.present("heads"))?;
        let mut answer = Self {
            outcome: Outcome::None,
            ready_through,
            clock,
            reason: None,
            data: None,
            inserts: Vec::new(),
            schedules: Vec::new(),
            uploads: Vec::new(),
            revisions: std::sync::Arc::new([]),
            authoritative,
            follow,
            heads,
        };
        if let Some(effects) = effects {
            answer.effects(effects)?;
        }
        if !answer.heads.is_empty() && outcome != "head" {
            return Err(RemoteError::protocol(
                "embedded:push record answer names heads for a record not Head'ed",
            ));
        }
        answer.outcome = match (outcome.as_str(), error) {
            ("merge", None) => Outcome::Merge,
            ("head", None) => Outcome::Head,
            ("none", None) => Outcome::None,
            ("acked", None) => Outcome::Acked,
            ("out-of-order", None) => Outcome::OutOfOrder,
            ("unbound", None) => Outcome::Unbound,
            ("clock", None) if answer.clock.is_some() => Outcome::Clock,
            ("reclaimed", None) => Outcome::Rejected(RejectionCode::Reclaimed),
            (outcome @ ("rejected" | "limitExceeded"), Some((code, reason, refusal, data))) => {
                answer.reason = reason.map(|reason| reason.chars().take(PUSH_REASON_MAX).collect());
                answer.refused(outcome, &code, refusal.as_deref(), data)?
            }
            _ => {
                return Err(RemoteError::protocol(
                    "embedded:push record answer carries the wrong payload for its outcome",
                ))
            }
        };
        Ok(answer)
    }

    /// The fields a merged or Head'ed record writes, each with the capability its replica follows
    /// it under.
    fn follow(wire: Option<Value>) -> RemoteResult<Vec<(String, Capability)>> {
        match wire {
            None => Ok(Vec::new()),
            Some(Value::Array(items)) => each(items, |field| {
                let mut field = Fields::exact(field, "followed field", &["field", "seq", "cap"])?;
                Ok((
                    field.string("field")?,
                    Capability {
                        seq: field.count("seq")?,
                        cap: field.string("cap")?,
                    },
                ))
            }),
            Some(_) => Err(RemoteError::protocol(
                "embedded:push record answer's follow is not an array",
            )),
        }
    }

    /// The fields a Head'ed record's run queued a Head entry in beyond those it writes, each with
    /// the seq its entry stands on.
    fn heads(wire: Option<Value>) -> RemoteResult<Vec<(String, u64)>> {
        match wire {
            None => Ok(Vec::new()),
            Some(Value::Array(items)) => each(items, |field| {
                let mut field = Fields::exact(field, "Head'ed field", &["field", "seq"])?;
                Ok((field.string("field")?, field.count("seq")?))
            }),
            Some(_) => Err(RemoteError::protocol(
                "embedded:push record answer's heads is not an array",
            )),
        }
    }

    /// A refused record's code: a handler's rejection keeps the `ConvexError` data it threw,
    /// unless the receipt could not hold it, and a run past a Convex limit is inadmissible.
    fn refused(
        &mut self,
        outcome: &str,
        code: &str,
        refusal: Option<&str>,
        data: Option<Value>,
    ) -> RemoteResult<Outcome> {
        Ok(match (outcome, code, refusal) {
            ("rejected", "EMBEDDED_REJECTED", None) => {
                if let Some(refused) = data.as_ref().and_then(storage::Rejection::refused) {
                    // A receipt holds what the deployment's ledger holds; data past that bound is
                    // refused as the deployment refuses it, keeping no data.
                    self.reason = Some(refused);
                    Outcome::Rejected(RejectionCode::Inadmissible(storage::Refusal::LimitExceeded))
                } else {
                    self.data = data;
                    Outcome::Rejected(RejectionCode::Rejected)
                }
            }
            ("limitExceeded", "EMBEDDED_INADMISSIBLE", Some("limitExceeded")) if data.is_none() => {
                Outcome::Rejected(RejectionCode::Inadmissible(storage::Refusal::LimitExceeded))
            }
            _ => {
                return Err(RemoteError::protocol(
                    "embedded:push record refusal does not match its outcome",
                ))
            }
        })
    }

    fn effects(&mut self, effects: Value) -> RemoteResult<()> {
        let mut effects = Fields::exact(
            effects,
            "record effects",
            &["inserts", "schedules", "uploads", "revisions"],
        )?;
        self.inserts = each(effects.array("inserts")?, |value| {
            let mut fields = Fields::exact(value, "settled insert", &["ordinal", "table", "id"])?;
            Ok(SettledInsert {
                ordinal: fields.index("ordinal")?,
                table: fields.string("table")?,
                id: fields.string("id")?,
            })
        })?;
        self.schedules = each(effects.array("schedules")?, |value| {
            let mut fields = Fields::exact(value, "settled schedule", &["ordinal", "id"])?;
            Ok(SettledSchedule {
                ordinal: fields.index("ordinal")?,
                id: fields.string("id")?,
            })
        })?;
        self.uploads = each(effects.array("uploads")?, |value| {
            let mut fields = Fields::exact(value, "settled upload", &["ordinal", "url"])?;
            Ok(SettledUpload {
                ordinal: fields.index("ordinal")?,
                url: fields.string("url")?,
            })
        })?;
        self.revisions = each(effects.array("revisions")?, |value| {
            let mut fields = Fields::exact(value, "settled revision", &["ordinal", "revId"])?;
            Ok(storage::RemoteRevisionMapping {
                ordinal: fields.index("ordinal")?,
                rev_id: fields.string("revId")?,
            })
        })?
        .into();
        Ok(())
    }

    /// Whether the record's mutation applied, its plain writes with it.
    #[must_use]
    pub fn applied(&self) -> bool {
        matches!(self.outcome, Outcome::Merge | Outcome::Head | Outcome::None)
    }

    /// The answer the device's field store takes for the record of `counter`.
    #[must_use]
    pub fn record(&self, counter: u64) -> sequence::Answer {
        match self.outcome {
            Outcome::Merge => sequence::Answer::Merge { counter },
            Outcome::Head => sequence::Answer::Head { counter },
            Outcome::None => sequence::Answer::None { counter },
            Outcome::Acked => sequence::Answer::Acked { counter },
            Outcome::OutOfOrder | Outcome::Unbound => sequence::Answer::OutOfOrder {
                counter,
                ready_through: u64::try_from(self.ready_through).unwrap_or(0),
            },
            Outcome::Clock => sequence::Answer::Clock {
                counter,
                clock: self.clock.unwrap_or(0),
            },
            Outcome::Rejected(_) => sequence::Answer::Rejected {
                counter,
                data: self.data.clone(),
            },
        }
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
