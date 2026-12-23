//! docs/spec/sync/push.yaml, Batch

use storage::push::Image;
use storage::{Epoch, QueuedPush};
use value::Hex;

use crate::{
    RemoteError, RemoteResult,
    codec::{Number, Object},
    driver::outcome::{Answer, Verdict},
    fields::Spans,
    json::Json,
    sync::{Returned, SerializedArgs, Timestamp, Value},
};

/// docs/spec/sync/push.yaml, Sent
pub(crate) const SENT_FUNCTION: &str = "n";
pub(crate) const SENT_SEED: &str = "s";

/// docs/spec/sync/push.yaml, Sent
#[derive(Clone, PartialEq, Eq)]
pub struct ReplicaId {
    replica: storage::Replica,
    name: storage::ReplicaName,
}

impl ReplicaId {
    /// docs/spec/sync/push.yaml, Sent
    #[must_use]
    pub fn decode(replica: storage::Replica) -> Option<Self> {
        replica.id.iter().any(|byte| *byte != 0).then(|| Self {
            name: replica.name(),
            replica,
        })
    }

    /// docs/spec/sync/push.yaml, Sent
    #[must_use]
    pub fn bare(id: [u8; 16]) -> Option<Self> {
        Self::decode(storage::Replica { id, key: None })
    }

    /// docs/spec/sync/push.yaml, Sent
    pub(crate) fn held(replica: storage::Replica) -> RemoteResult<Self> {
        Self::decode(replica)
            .ok_or_else(|| RemoteError::protocol("the store has no replica identity"))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        self.name.as_str()
    }

    /// docs/spec/fields/ids.yaml, Owner
    #[must_use]
    pub fn writer(&self) -> sequence::Writer {
        self.replica.writer()
    }

    #[must_use]
    pub const fn replica(&self) -> storage::Replica {
        self.replica
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeWireIdentity {
    pub schema_hash: String,
    pub module_graph_hash: String,
    pub contract_id: String,
}

/// docs/spec/mutations/admission.yaml, Claim
#[derive(Debug, Clone, PartialEq)]
pub struct PushEnvelope {
    pub mutation_id: String,
    /// docs/spec/sync/push.yaml, Sent
    pub logical_fingerprint: [u8; 8],
    pub commit_seq: i64,
    pub runtime: RuntimeWireIdentity,
    pub function: String,
    pub args: Value,
    pub id_paths: Vec<String>,
    pub mutation_time_hlc: f64,
    /// docs/spec/sync/push.yaml, Sent
    pub id_allocations: Vec<String>,
    pub local_schedule_ids: Vec<String>,
    pub inserts: Vec<InsertRef>,
    /// docs/spec/fields/log.yaml, Dot
    pub counter: u64,
    pub clock: u64,
    pub minted: u64,
    /// docs/spec/fields/log.yaml, Faithful
    pub fields: Vec<FieldRow>,
    /// docs/spec/fields/log.yaml, Hold, Faithful
    pub held: Vec<HeldEntry>,
    pub uploads: usize,
    /// docs/spec/files/upload.yaml, Bind
    pub files: Vec<storage::push::File>,
    /// docs/spec/sync/push.yaml, Answered
    pub written: Vec<(String, String)>,
    /// docs/spec/sync/push.yaml, Answered
    pub local_images: Vec<(String, String)>,
    /// docs/spec/sync/push.yaml, Answered
    pub rows: Vec<Wrote>,
    pub revision_checkpoints: Vec<RevisionCheckpoint>,
    /// docs/spec/fields/log.yaml, Reads
    pub reads: Vec<(String, String)>,
    /// docs/spec/fields/log.yaml, Prepared
    pub unfolded: Vec<(String, String, String)>,
    /// docs/spec/sync/peers.yaml, Ranked
    pub frames: Vec<storage::room::Pushed>,
    /// docs/spec/fields/sealed.yaml, Image
    pub sealed: Vec<storage::SealedImage>,
    /// docs/spec/sync/keys.yaml, Borne
    pub roots: Vec<(u64, value::Object)>,
}

/// docs/spec/fields/log.yaml, Prepared
fn unnamed(
    unfolded: Vec<(String, String, String)>,
    held: &[HeldEntry],
) -> Vec<(String, String, String)> {
    unfolded
        .into_iter()
        .filter(|(table, row_id, name)| {
            !held.iter().any(|entry| {
                entry.table == *table && entry.row_id == *row_id && entry.name == *name
            })
        })
        .collect()
}

impl PushEnvelope {
    pub fn decode(fields: &storage::Fields<'_>, queued: QueuedPush) -> RemoteResult<Self> {
        let push = queued.push;
        let rows = push
            .fields
            .into_iter()
            .map(|row| {
                Ok(FieldRow {
                    grant: fields.grant(&row.table, &row.row_id, &row.field)?,
                    seed: fields.born(&row.table, &row.row_id, &row.field)?,
                    table: row.table,
                    row_id: row.row_id,
                    field: row.field,
                    row: row.row,
                    argument: row.argument,
                    expected: row.expected,
                })
            })
            .collect::<RemoteResult<Vec<_>>>()?;
        let held = push
            .held
            .into_iter()
            .map(|entry| HeldEntry {
                table: entry.table,
                row_id: entry.row_id,
                name: entry.name,
                held: entry.field,
                counter: entry.counter,
                argument: entry.argument,
                minted: None,
                emptied: false,
            })
            .collect::<Vec<_>>();
        let unfolded = unnamed(queued.unfolded, &held);
        let logical_fingerprint = push
            .logical_fingerprint
            .get(..16)
            .and_then(|digits| u64::from_str_radix(digits, 16).ok())
            .ok_or_else(|| RemoteError::protocol("push envelope names no logical fingerprint"))?
            .to_be_bytes();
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
            counter: push.counter,
            clock: u64::try_from(push.clock).unwrap_or(0),
            minted: u64::try_from(push.minted).unwrap_or(0),
            fields: rows,
            held,
            written: push
                .after_images
                .iter()
                .map(
                    |(Image::Value { table, row_id, .. } | Image::Deleted { table, row_id })| {
                        (table.clone(), row_id.clone())
                    },
                )
                .collect(),
            local_images: Vec::new(),
            rows: push.after_images.into_iter().map(Wrote::new).collect(),
            revision_checkpoints: push
                .revision_checkpoints
                .into_iter()
                .enumerate()
                .map(RevisionCheckpoint::decode)
                .collect(),
            reads: queued.reads,
            unfolded,
            frames: queued.frames,
            sealed: queued.sealed,
            roots: Vec::new(),
            mutation_id: push.mutation_id,
            logical_fingerprint,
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

    /// docs/spec/sync/push.yaml, Sent, Answered
    pub(crate) fn pushed(&self) -> Json<'_> {
        let mut entry = vec![("a", Json::Value(&self.args))];
        paged(
            &mut entry,
            "b",
            self.unfolded
                .iter()
                .map(|(table, row_id, name)| {
                    Json::Object(vec![
                        (
                            "field",
                            Json::Owned(Value::String(storage::reference(table, row_id, name))),
                        ),
                        ("name", Json::Text(name)),
                        ("rowId", Json::Text(row_id)),
                        ("table", Json::Text(table)),
                    ])
                })
                .collect(),
        );
        entry.push(("c", Json::Owned(count(self.counter))));
        listed(
            &mut entry,
            "d",
            self.id_paths.iter().map(|path| Json::Text(path)).collect(),
        );
        counted(&mut entry, "e", self.local_schedule_ids.len());
        listed(
            &mut entry,
            "f",
            self.files
                .iter()
                .map(|file| {
                    Json::Object(vec![
                        ("frame", framed(&file.frame)),
                        ("ordinal", Json::Owned(count(u64::from(file.ordinal)))),
                        ("storageId", Json::Text(&file.storage_id)),
                    ])
                })
                .collect(),
        );
        paged(
            &mut entry,
            "h",
            self.held.iter().map(HeldEntry::json).collect(),
        );
        if let Some(inserts) = self.inserted() {
            entry.push(("i", inserts));
        }
        listed(
            &mut entry,
            "g",
            self.roots
                .iter()
                .map(|(_, call)| Json::Owned(Value::Object(call.clone())))
                .collect(),
        );
        self.sealed(&mut entry);
        self.named(&mut entry, true);
        if let Some(read) = self.read() {
            entry.push(("q", read));
        }
        listed(
            &mut entry,
            "r",
            self.revision_checkpoints
                .iter()
                .map(RevisionCheckpoint::json)
                .collect(),
        );
        entry.push((SENT_SEED, Json::Text(&self.mutation_id)));
        entry.push(("t", Json::Owned(Value::Float64(self.mutation_time_hlc))));
        counted(&mut entry, "u", self.uploads);
        paged(
            &mut entry,
            "w",
            self.fields.iter().map(FieldRow::json).collect(),
        );
        self.rooms(&mut entry);
        Json::Object(entry)
    }

    /// docs/spec/fields/sealed.yaml, Image
    fn sealed<'a>(&'a self, entry: &mut Vec<(&'static str, Json<'a>)>) {
        listed(
            entry,
            "j",
            self.sealed
                .iter()
                .map(|image| {
                    Json::Object(vec![
                        (
                            "envelope",
                            Json::Owned(Value::Bytes(image.envelope.clone())),
                        ),
                        ("field", Json::Text(&image.field)),
                        (
                            "reads",
                            Json::Owned(Value::Array(
                                image
                                    .reads
                                    .iter()
                                    .map(|read| Value::Bytes(read.to_vec()))
                                    .collect(),
                            )),
                        ),
                        ("rowId", Json::Text(&image.row)),
                        ("table", Json::Text(&image.table)),
                    ])
                })
                .collect(),
        );
    }

    /// docs/spec/sync/peers.yaml, Ranked, Superseded, Departed
    fn rooms<'a>(&'a self, entry: &mut Vec<(&'static str, Json<'a>)>) {
        let framed =
            |room: &str, header: &[u8], signature: &[u8; 64], arrivals: &[(String, String)]| {
                let mut fields = Vec::with_capacity(4);
                if !arrivals.is_empty() {
                    let arrivals = arrivals
                        .iter()
                        .map(|(table, row)| {
                            let mut arrival = value::Object::with_capacity(2);
                            arrival.insert("rowId", Value::String(row.clone()));
                            arrival.insert("table", Value::String(table.clone()));
                            Value::Object(arrival)
                        })
                        .collect();
                    fields.push(("arrivals", Json::Owned(Value::Array(arrivals))));
                }
                fields.push(("header", Json::Owned(Value::Bytes(header.to_vec()))));
                fields.push(("room", Json::Owned(Value::String(room.to_owned()))));
                fields.push(("signature", Json::Owned(Value::Bytes(signature.to_vec()))));
                Json::Object(fields)
            };
        listed(
            entry,
            "y",
            self.frames
                .iter()
                .map(|frame| {
                    framed(
                        &frame.room,
                        &frame.header,
                        &frame.signature,
                        &frame.arrivals,
                    )
                })
                .collect(),
        );
        listed(
            entry,
            "z",
            self.frames
                .iter()
                .flat_map(|frame| {
                    frame.claims.iter().map(|claim| {
                        Json::Object(vec![
                            (
                                "cells",
                                Json::Owned(Value::Array(
                                    claim
                                        .cells
                                        .iter()
                                        .map(|(table, row, field)| {
                                            let mut cell = value::Object::with_capacity(3);
                                            cell.insert("cell", Value::String(field.clone()));
                                            cell.insert("rowId", Value::String(row.clone()));
                                            cell.insert("table", Value::String(table.clone()));
                                            Value::Object(cell)
                                        })
                                        .collect(),
                                )),
                            ),
                            ("counter", Json::Owned(count(claim.counter))),
                            (
                                "frame",
                                framed(&frame.room, &claim.header, &claim.signature, &[]),
                            ),
                            (
                                "writer",
                                Json::Owned(Value::String(Hex::encode(&claim.writer))),
                            ),
                        ])
                    })
                })
                .collect(),
        );
    }

    /// docs/spec/sync/push.yaml, Sent
    fn inserted(&self) -> Option<Json<'_>> {
        let (first, rest) = self.inserts.split_first()?;
        let mut text = String::with_capacity(
            self.inserts
                .iter()
                .map(|insert| insert.local_id.len() + 1)
                .sum(),
        );
        text.push_str(&first.local_id);
        for insert in rest {
            text.push(',');
            text.push_str(&insert.local_id);
        }
        Some(Json::Owned(Value::String(text)))
    }

    /// docs/spec/fields/log.yaml, Reads; docs/spec/sync/push.yaml, Sent
    fn read(&self) -> Option<Json<'_>> {
        let mut table = self.reads.first()?.0.as_str();
        let mut text = String::with_capacity(
            self.reads
                .iter()
                .map(|(table, id)| table.len() + id.len() + 2)
                .sum(),
        );
        text.push_str(table);
        for (held, id) in &self.reads {
            if held != table {
                text.push(';');
                text.push_str(held);
                table = held;
            }
            text.push(',');
            text.push_str(id);
        }
        Some(Json::Owned(Value::String(text)))
    }

    /// docs/spec/sync/push.yaml, Sent
    fn named<'a>(&'a self, entry: &mut Vec<(&'static str, Json<'a>)>, rows: bool) {
        entry.push(("k", Json::Owned(count(self.clock))));
        if self.minted > 0 {
            entry.push(("m", Json::Owned(count(self.minted))));
        }
        entry.push((SENT_FUNCTION, Json::Text(&self.function)));
        let mut prints = Vec::with_capacity(8 * (1 + if rows { self.rows.len() } else { 0 }));
        prints.extend(self.logical_fingerprint);
        if rows {
            prints.extend(self.rows.iter().flat_map(|row| row.print));
        }
        entry.push(("p", Json::Owned(Value::Bytes(prints))));
    }

    /// docs/spec/mutations/admission.yaml, Asked
    pub(crate) fn asked(&self) -> Json<'_> {
        Json::Object(vec![
            ("counter", Json::Owned(count(self.counter))),
            ("seed", Json::Text(&self.mutation_id)),
        ])
    }

    /// docs/spec/sync/push.yaml, Refused
    pub(crate) fn oversize(&self, bytes: usize) -> Json<'_> {
        self.stub((
            "o",
            Json::Owned(count(u64::try_from(bytes).unwrap_or(u64::MAX))),
        ))
    }

    /// docs/spec/fields/log.yaml, Hold; docs/spec/sync/push.yaml, Resent
    pub(crate) fn prepared(&self) -> Json<'_> {
        let Json::Object(mut entry) = self.pushed() else {
            return self.pushed();
        };
        let at = entry
            .iter()
            .position(|(key, _)| *key > "v")
            .unwrap_or(entry.len());
        entry.insert(at, ("v", Json::Owned(Value::Boolean(true))));
        Json::Object(entry)
    }

    /// docs/spec/sync/push.yaml, Untyped, Refused
    pub(crate) fn failed<'a>(&'a self, failed: Json<'a>) -> Json<'a> {
        self.stub(("x", failed))
    }

    /// docs/spec/sync/push.yaml, Refused
    fn stub<'a>(&'a self, why: (&'static str, Json<'a>)) -> Json<'a> {
        let mut entry = vec![
            ("a", Json::Owned(Value::Object(value::Object::default()))),
            ("c", Json::Owned(count(self.counter))),
        ];
        self.named(&mut entry, false);
        entry.extend([
            why,
            (SENT_SEED, Json::Text(&self.mutation_id)),
            ("t", Json::Owned(Value::Float64(self.mutation_time_hlc))),
        ]);
        Json::Object(entry)
    }
}

/// docs/spec/sync/push.yaml, Sent
fn listed<'a>(entry: &mut Vec<(&'static str, Json<'a>)>, key: &'static str, items: Vec<Json<'a>>) {
    if !items.is_empty() {
        entry.push((key, Json::List(items)));
    }
}

/// docs/spec/sync/push.yaml, Sent
fn paged<'a>(entry: &mut Vec<(&'static str, Json<'a>)>, key: &'static str, items: Vec<Json<'a>>) {
    if !items.is_empty() {
        entry.push((key, pages(items)));
    }
}

/// docs/spec/sync/push.yaml, Sent
fn pages(items: Vec<Json<'_>>) -> Json<'_> {
    let mut pages = Vec::with_capacity(items.len().div_ceil(value::Limits::ARRAY_ITEMS));
    let mut page = Vec::new();
    for item in items {
        if page.len() == value::Limits::ARRAY_ITEMS {
            pages.push(Json::List(std::mem::take(&mut page)));
        }
        page.push(item);
    }
    if !page.is_empty() {
        pages.push(Json::List(page));
    }
    Json::List(pages)
}

/// docs/spec/sync/push.yaml, Sent
fn counted(entry: &mut Vec<(&'static str, Json<'_>)>, key: &'static str, count: usize) {
    if count > 0 {
        entry.push((key, Json::Owned(ordinal(count))));
    }
}

/// docs/spec/fields/log.yaml, Faithful, Prepared, Lowered
#[derive(Debug, Clone, PartialEq)]
pub struct FieldRow {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub row: Vec<u8>,
    pub grant: Option<(String, i64)>,
    pub argument: Option<String>,
    pub expected: Option<Value>,
    /// docs/spec/fields/log.yaml, Born
    pub seed: Option<String>,
}

impl FieldRow {
    fn json(&self) -> Json<'_> {
        let mut entry = Vec::with_capacity(8);
        if let Some(argument) = &self.argument {
            entry.push(("argument", Json::Text(argument)));
        }
        if let Some((cap, _)) = &self.grant {
            entry.push(("cap", Json::Text(cap)));
        }
        if let Some(expected) = &self.expected {
            entry.push(("expected", Json::Value(expected)));
        }
        entry.push(("field", Json::Text(&self.field)));
        entry.push(("row", Json::Owned(Value::Bytes(self.row.clone()))));
        entry.push(("rowId", Json::Text(&self.row_id)));
        if let Some(seed) = &self.seed {
            entry.push(("seed", Json::Text(seed)));
        }
        entry.push(("table", Json::Text(&self.table)));
        // docs/spec/mutations/admission.yaml, Based
        if let Some((_, up_to)) = &self.grant {
            entry.push(("upTo", Json::Owned(Value::Int64(*up_to))));
        }
        Json::Object(entry)
    }
}

/// docs/spec/fields/log.yaml, Hold, Faithful
#[derive(Debug, Clone, PartialEq)]
pub struct HeldEntry {
    pub table: String,
    pub row_id: String,
    pub name: String,
    pub held: String,
    pub counter: i64,
    pub argument: Option<String>,
    pub minted: Option<(Vec<Addressed>, crate::held::Pair)>,
    /// docs/spec/fields/log.yaml, Removed
    pub emptied: bool,
}

/// docs/spec/sync/push.yaml, Sent
pub type Addressed = (Vec<String>, Vec<u8>);

impl HeldEntry {
    fn json(&self) -> Json<'_> {
        let mut entry = Vec::with_capacity(12);
        if let Some(argument) = &self.argument {
            entry.push(("argument", Json::Text(argument)));
        }
        entry.push((
            "counter",
            Json::Owned(Value::Float64(Number::encode(self.counter))),
        ));
        entry.push((
            "field",
            Json::Owned(Value::String(storage::reference(
                &self.table,
                &self.row_id,
                &self.name,
            ))),
        ));
        entry.push(("name", Json::Text(&self.name)));
        let (rows, pair) = match &self.minted {
            Some((rows, pair)) => (rows.as_slice(), *pair),
            None => (&[][..], crate::held::Pair::default()),
        };
        let mut keyed = Vec::with_capacity(3);
        if let Some(control) = pair.control {
            keyed.push(("control", Json::Owned(version(control))));
        }
        if let Some(row) = pair.row {
            keyed.push(("row", Json::Owned(version(row))));
        }
        if let Some(seed) = pair.seed {
            keyed.push(("seed", Json::Owned(Value::String(format!("{seed:032x}")))));
        }
        entry.push(("pair", Json::Object(keyed)));
        if self.emptied {
            entry.push(("emptied", Json::Owned(Value::Boolean(true))));
        }
        entry.push(("rowId", Json::Text(&self.row_id)));
        // docs/spec/sync/push.yaml, Sent
        entry.push((
            "rows",
            pages(
                rows.iter()
                    .map(|(address, row)| {
                        Json::Object(vec![
                            (
                                "address",
                                Json::List(address.iter().map(|key| Json::Text(key)).collect()),
                            ),
                            ("row", Json::Owned(Value::Bytes(row.clone()))),
                        ])
                    })
                    .collect(),
            ),
        ));
        entry.push(("table", Json::Text(&self.table)));
        Json::Object(entry)
    }
}

/// docs/spec/fields/log.yaml, Hold
pub(crate) fn version(version: crate::held::Version) -> Value {
    Object::default()
        .number(
            "counter",
            i64::try_from(version.counter).unwrap_or(i64::MAX),
        )
        .text("nonce", &format!("{:016x}", version.nonce))
        .finish()
}

/// docs/spec/sync/peers.yaml, Indexed, Released; docs/spec/fields/log.yaml, Hold
pub(crate) struct HeldCall {
    pub writer: String,
    pub forget: Vec<String>,
    pub whole: bool,
    pub after: Option<i64>,
    pub members: Vec<String>,
}

impl HeldCall {
    pub(crate) const fn new(
        writer: String,
        forget: Vec<String>,
        whole: bool,
        members: Vec<String>,
    ) -> Self {
        Self {
            writer,
            forget,
            whole,
            after: None,
            members,
        }
    }

    fn json(&self) -> Json<'_> {
        let mut members = vec![
            (
                "forget",
                Json::List(self.forget.iter().map(|id| Json::Text(id)).collect()),
            ),
            (
                "members",
                Json::List(self.members.iter().map(|id| Json::Text(id)).collect()),
            ),
            ("whole", Json::Owned(Value::Boolean(self.whole))),
            ("writer", Json::Text(&self.writer)),
        ];
        if let Some(after) = self.after {
            members.insert(0, ("after", Json::Owned(Value::Int64(after))));
        }
        Json::Object(members)
    }
}

/// docs/spec/fields/log.yaml, Prepared
pub(crate) const CAPABILITY_REFUSALS: [&str; 2] = ["capabilityMissing", "capabilityForeign"];

/// docs/spec/sync/push.yaml, Forward
pub(crate) struct Forward<'a> {
    /// docs/spec/sync/auth/switch.yaml, `PartitionedLane`
    pub partition: &'a str,
    pub replica: &'a ReplicaId,
    pub root: &'a ReplicaId,
    pub runtime: &'a RuntimeWireIdentity,
    pub mutation: &'a str,
    pub function: &'a str,
    pub args: crate::ConvexArgs,
}

impl Forward<'_> {
    pub(crate) fn args(self) -> crate::ConvexArgs {
        let forward = Object::default()
            .text("kind", "forward")
            .text("replicaId", self.replica.as_str())
            .text("contract", &self.runtime.contract_id)
            .text("mutationId", self.mutation)
            .text("partition", self.partition)
            .text("functionName", self.function)
            .value("args", Value::Object(self.args));
        if self.root == self.replica {
            forward
        } else {
            forward.text("replicaRoot", self.root.as_str())
        }
        .request()
    }
}

/// docs/spec/sync/reset.md, Pushed
pub(crate) fn epoch(epoch: &Epoch) -> Value {
    match epoch {
        Epoch::Before => Value::Null,
        Epoch::Named(id) => Value::String(id.clone()),
    }
}

/// docs/spec/sync/push.yaml, Sent; docs/spec/sync/reset.md, Pushed; docs/spec/mutations/admission.yaml, Partitioned, Carried
pub(crate) struct PushCall<'a> {
    pub carried: bool,
    pub epoch: &'a Epoch,
    pub partition: Option<&'a str>,
    pub replica: &'a ReplicaId,
    pub root: &'a ReplicaId,
    pub runtime: &'a RuntimeWireIdentity,
    pub acked: Option<u64>,
    /// docs/spec/sync/reclaim.yaml, Sealed
    pub retired: &'a [storage::Replica],
    /// docs/spec/sync/peers.yaml, Moved
    pub moved: Option<storage::Move>,
    pub held: Option<&'a HeldCall>,
    /// docs/spec/mutations/admission.yaml, Asked
    pub asked: Option<Vec<Json<'a>>>,
    /// docs/spec/sync/push.yaml, Batch
    pub record: Option<Json<'a>>,
    /// docs/spec/mutations/admission.yaml, Resend; docs/spec/sync/reclaim.yaml, Fresh
    pub replayed: bool,
    /// docs/spec/fields/log.yaml, Hold
    pub waited: Option<(u64, u64)>,
    /// docs/spec/sync/pages.yaml, Unreturned
    pub asks: Option<&'a crate::driver::asks::Carry>,
}

impl<'a> PushCall<'a> {
    fn request(self) -> Json<'a> {
        let mut request = Vec::with_capacity(15);
        if let Some(acked) = self.acked {
            request.push(("acked", Json::Owned(count(acked))));
        }
        if let Some(asked) = self.asked {
            request.push(("asked", Json::List(asked)));
        }
        if self.carried {
            request.push(("carried", Json::Owned(Value::Boolean(true))));
        }
        request.push(("contract", Json::Text(&self.runtime.contract_id)));
        if let Epoch::Named(id) = self.epoch {
            request.push(("epoch", Json::Text(id)));
        }
        if let Some(moved) = self.moved {
            request.push(("from", Json::Owned(count(moved.from))));
        }
        if let Some(held) = self.held {
            request.push(("held", held.json()));
        }
        request.push(("kind", Json::Text("push")));
        if let Some(partition) = self.partition {
            request.push(("partition", Json::Text(partition)));
        }
        if let Some(record) = self.record {
            request.push(("record", record));
            if self.replayed {
                request.push(("replayed", Json::Owned(Value::Boolean(true))));
            }
        }
        request.push(("replicaId", Json::Text(self.replica.as_str())));
        if self.root != self.replica {
            request.push(("replicaRoot", Json::Text(self.root.as_str())));
        }
        if !self.retired.is_empty() {
            request.push((
                "retired",
                Json::List(
                    self.retired
                        .iter()
                        .map(|retired| {
                            Json::Owned(Value::String(retired.name().as_str().to_owned()))
                        })
                        .collect(),
                ),
            ));
        }
        if let Some(moved) = self.moved {
            request.push((
                "succeeds",
                Json::Owned(Value::String(value::Hex::encode(&moved.succeeds.0))),
            ));
        }
        if let Some((counter, rows)) = self.waited {
            request.push((
                "waited",
                Json::Owned(
                    crate::codec::Object::default()
                        .value("counter", count(counter))
                        .value("rows", count(rows))
                        .finish(),
                ),
            ));
        }
        if let Some(asks) = self.asks {
            request.push(("asks", asks.json()));
        }
        Json::Object(vec![("request", Json::Object(request))])
    }

    /// docs/spec/sync/push.yaml, Sent
    pub(crate) fn measure(self) -> usize {
        2 + self.request().measure()
    }

    pub(crate) fn args(self) -> SerializedArgs {
        // docs/spec/sync/link.yaml, Written
        let json = self.request();
        let mut out = String::with_capacity(json.size() + 2);
        out.push('[');
        json.write(&mut out);
        out.push(']');
        SerializedArgs::new(out)
    }
}

/// docs/spec/sync/link.yaml, Written
fn ordinal(ordinal: usize) -> Value {
    Value::Float64(Number::encode(i64::try_from(ordinal).unwrap_or(i64::MAX)))
}

/// docs/spec/sync/link.yaml, Written
pub(crate) fn count(count: u64) -> Value {
    Value::Float64(Number::encode(i64::try_from(count).unwrap_or(i64::MAX)))
}

/// docs/spec/sync/push.yaml, Answered
#[derive(Debug, Clone, PartialEq)]
pub struct Wrote {
    pub table: String,
    pub row_id: String,
    pub value: Option<Value>,
    pub creation_time: f64,
    pub key: String,
    pub plain: String,
    pub print: [u8; 8],
}

impl Wrote {
    #[must_use]
    pub fn new(image: Image) -> Self {
        let (table, row_id, value, creation_time) = match image {
            Image::Value {
                table,
                row_id,
                value,
                creation_time,
                ..
            } => (table, row_id, Some(value), creation_time),
            Image::Deleted { table, row_id } => (table, row_id, None, 0.0),
        };
        Self {
            key: row_id.clone(),
            table,
            row_id,
            value,
            creation_time,
            plain: String::new(),
            print: [0; 8],
        }
    }

    fn row(&self) -> Option<&value::Object> {
        match &self.value {
            Some(Value::Object(row)) => Some(row),
            _ => None,
        }
    }

    /// docs/spec/sync/push.yaml, Answered
    pub fn print(&mut self, key: String, place: Option<usize>, sip: &value::Sip) {
        self.print = storage::Fingerprint::wrote(sip, &key, place, self.row()).print;
        self.key = key;
    }

    /// docs/spec/sync/push.yaml, Answered
    pub fn plain(&mut self) {
        self.plain = storage::AuthoritativeRow::plain(self.row(), &[]);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertRef {
    pub table: String,
    /// docs/spec/sync/push.yaml, Answered
    pub local_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RevisionCheckpoint {
    pub ordinal: usize,
    /// docs/spec/mutations/nested.yaml, Framed
    pub frame: Vec<storage::push::Call>,
    /// docs/spec/mutations/revisions.yaml, Archive, Restore
    pub operation: String,
    pub table: String,
    pub row_id: String,
    /// docs/spec/mutations/revisions.yaml, Archive, Restore
    pub rev_id: Option<String>,
    /// docs/spec/mutations/revisions.yaml, Archive, Restore
    pub revision: Option<Value>,
    /// docs/spec/mutations/revisions.yaml, Inserted
    pub insert: Option<usize>,
}

impl RevisionCheckpoint {
    fn json(&self) -> Json<'_> {
        let mut fields = Vec::with_capacity(7);
        fields.push(("frame", framed(&self.frame)));
        if let Some(insert) = self.insert {
            fields.push(("insert", Json::Owned(ordinal(insert))));
        }
        fields.push(("operation", Json::Text(&self.operation)));
        fields.push(("ordinal", Json::Owned(ordinal(self.ordinal))));
        if let Some(revision) = &self.revision {
            fields.push(("revision", Json::Value(revision)));
        }
        fields.push(("rowId", Json::Text(&self.row_id)));
        fields.push(("table", Json::Text(&self.table)));
        Json::Object(fields)
    }

    /// docs/spec/mutations/revisions.yaml, Archive, Restore
    fn decode((ordinal, checkpoint): (usize, storage::push::Checkpoint)) -> Self {
        Self {
            ordinal,
            frame: checkpoint.frame,
            operation: checkpoint.operation,
            table: checkpoint.table,
            row_id: checkpoint.row_id,
            rev_id: checkpoint.rev_id,
            revision: checkpoint.revision,
            insert: None,
        }
    }
}

/// docs/spec/mutations/nested.yaml, Framed
fn framed(frame: &[storage::push::Call]) -> Json<'_> {
    Json::List(
        frame
            .iter()
            .map(|call| {
                Json::Object(vec![
                    ("function", Json::Text(&call.function)),
                    ("index", Json::Owned(count(u64::from(call.index)))),
                ])
            })
            .collect(),
    )
}

/// docs/spec/sync/push.yaml, Refused; docs/spec/sync/link.yaml, Failed
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectionCode {
    Rejected,
    Inadmissible(storage::Refusal),
    /// docs/spec/sync/reclaim.yaml, Refused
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

    /// docs/spec/sync/push.yaml, Refused; docs/spec/sync/link.yaml, Failed
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Rejected => value::Codes::embedded_rejected(),
            Self::Inadmissible(_) => value::Codes::embedded_inadmissible(),
            Self::Reclaimed => value::Codes::embedded_replay_reclaimed(),
        }
    }

    /// docs/spec/sync/push.yaml, Refused; docs/spec/sync/link.yaml, Failed
    #[must_use]
    pub const fn rejection(self) -> storage::Rejection {
        match self {
            Self::Rejected => storage::Rejection::Rejected,
            Self::Inadmissible(refusal) => storage::Rejection::Inadmissible(refusal),
            Self::Reclaimed => storage::Rejection::Reclaimed,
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

/// docs/spec/sync/push.yaml, Answered
#[derive(Debug, Clone, PartialEq)]
pub enum AuthoritativeChange {
    /// docs/spec/sync/push.yaml, Answered
    Whole {
        table: String,
        row_id: String,
        fields: Option<value::Shared>,
        /// docs/spec/fields/lineage.yaml, Inline
        named: storage::Named,
    },
    /// docs/spec/sync/push.yaml, Answered
    Same {
        at: usize,
        fields: Option<value::Shared>,
    },
}

/// docs/spec/sync/link.yaml, Failed
pub(crate) const PUSH_REASON_MAX: usize = storage::WIRE_REASON_CHARS;

/// docs/spec/sync/push.yaml, Answered, Batch
pub(crate) type RowGrant = (String, String, Vec<(String, String, i64)>);

/// docs/spec/sync/push.yaml, Batch; docs/spec/mutations/admission.yaml, Asked
pub(crate) struct PushAnswer {
    pub(crate) answers: Vec<RecordAnswer>,
    pub(crate) landed: Vec<(String, value::Shared)>,
    pub(crate) grants: Vec<RowGrant>,
    /// docs/spec/mutations/admission.yaml, Unbound
    pub(crate) unbound: bool,
    /// docs/spec/sync/pages.yaml, Unreturned
    pub(crate) asks: Option<crate::driver::asks::Paid>,
    pub(crate) trace: Hosted,
}

/// docs/spec/sync/status.yaml, Hosted
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hosted {
    /// docs/spec/sync/status.yaml, Hosted
    pub segments: Vec<(String, f64)>,
    pub read: u64,
    pub written: u64,
    pub contexts: u64,
}

impl Hosted {
    pub(crate) fn decode(bytes: &[u8]) -> RemoteResult<Self> {
        let wire = Spans::exact(
            bytes,
            "push trace",
            &["segments", "read", "written", "contexts"],
        )?;
        let mut segments = Vec::new();
        for segment in wire.array("segments")? {
            let segment = Spans::exact(segment, "push trace segment", &["name", "ms"])?;
            let Some(Value::Float64(ms)) = segment.value("ms")? else {
                return Err(segment.invalid("ms", "a number"));
            };
            segments.push((segment.string("name")?, ms));
        }
        Ok(Self {
            segments,
            read: wire.count("read")?,
            written: wire.count("written")?,
            contexts: wire.count("contexts")?,
        })
    }
}

/// docs/spec/sync/push.yaml, Answered
#[derive(Debug, Clone, PartialEq)]
pub struct RecordAnswer {
    pub outcome: Answer,
    pub ready_through: i64,
    /// docs/spec/sync/push.yaml, Lost
    pub at: Option<Timestamp>,
    pub clock: Option<u64>,
    /// docs/spec/sync/link.yaml, Failed
    pub reason: Option<String>,
    /// docs/spec/errors/redaction.yaml, Settlement
    pub data: Option<std::sync::Arc<Value>>,
    pub inserts: Vec<SettledInsert>,
    pub schedules: Vec<SettledSchedule>,
    pub uploads: Vec<SettledUpload>,
    pub revisions: std::sync::Arc<[storage::RemoteRevisionMap]>,
    /// docs/spec/sync/push.yaml, Answered
    pub authoritative: Vec<AuthoritativeChange>,
    /// docs/spec/sync/push.yaml, Answered
    pub same: Vec<std::ops::Range<usize>>,
    /// docs/spec/fields/log.yaml, Stamped
    pub stamp: Option<u64>,
    /// docs/spec/fields/log.yaml, Prepared
    pub refused: Vec<String>,
    /// docs/spec/fields/log.yaml, Hold
    pub held: Vec<crate::held::Verdict>,
    /// docs/spec/fields/log.yaml, Hold
    pub wait: Option<Wait>,
}

/// docs/spec/fields/log.yaml, Hold, Owed
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub table: String,
    pub row_id: String,
    pub ts: i64,
    pub seq: i64,
    pub backlog: u64,
}

impl Wait {
    fn decode(bytes: &[u8]) -> RemoteResult<Self> {
        let wait = Spans::exact(
            bytes,
            "held wait",
            &["table", "rowId", "ts", "seq", "backlog"],
        )?;
        Ok(Self {
            table: wait.string("table")?,
            row_id: wait.string("rowId")?,
            ts: wait.integer("ts")?,
            seq: wait.integer("seq")?,
            backlog: wait.count("backlog")?,
        })
    }
}

/// docs/spec/sync/push.yaml, Refused
struct Failure {
    code: String,
    reason: Option<String>,
    refusal: Option<String>,
    data: Option<Value>,
}

impl RecordAnswer {
    /// docs/spec/sync/push.yaml, Batch; docs/spec/mutations/admission.yaml, Asked; docs/spec/fields/log.yaml, Hold
    pub(crate) fn decode_push<'a>(
        answer: &Returned,
        sent: impl Iterator<Item = &'a PushEnvelope>,
    ) -> RemoteResult<PushAnswer> {
        let shared = answer.shared();
        let push = Spans::exact(
            shared.bytes(),
            "push answer",
            &["answers", "chunks", "grants", "unbound", "asks", "trace"],
        )?;
        let unbound = push
            .optional_boolean("unbound")?
            .is_some_and(|unbound| unbound);
        let trace = Hosted::decode(push.required("trace")?)?;
        let asks = push
            .present("asks")
            .map(|bytes| {
                let paid = Spans::exact(
                    bytes,
                    "push asks",
                    &["written", "released", "swept", "past"],
                )?;
                let past = paid
                    .optional_string("past")?
                    .map(|past| {
                        value::Hex::array::<16>(&past).ok_or_else(|| {
                            RemoteError::protocol("a push's asks name no slot as past")
                        })
                    })
                    .transpose()?;
                Ok::<_, RemoteError>(crate::driver::asks::Paid {
                    written: usize::try_from(paid.count("written")?).unwrap_or(usize::MAX),
                    released: usize::try_from(paid.count("released")?).unwrap_or(usize::MAX),
                    swept: if paid.boolean("swept")? {
                        crate::driver::asks::Sweep::Swept
                    } else {
                        crate::driver::asks::Sweep::Owed { past }
                    },
                })
            })
            .transpose()?;
        let mut answered = push.array("answers")?;
        let answers = sent
            .zip(answered.by_ref())
            .map(|(record, answer)| Self::decode(shared, answer, record))
            .collect::<RemoteResult<_>>()?;
        if answered.next().is_some() {
            return Err(RemoteError::protocol(
                "embedded:push answered more counters than its call carried",
            ));
        }
        let mut landed = Vec::new();
        for each in push.paged("chunks")? {
            let each = Spans::exact(each, "landed chunks", &["field", "chunks"])?;
            landed.push((
                each.string("field")?,
                part(shared, each.required("chunks")?)?,
            ));
        }
        let mut grants = Vec::new();
        for each in push.paged("grants")? {
            let each = Spans::exact(each, "birth grant", &["table", "rowId", "caps"])?;
            let caps = each
                .array("caps")?
                .map(crate::pull::decode_grant)
                .collect::<RemoteResult<Vec<_>>>()?;
            grants.push((each.string("table")?, each.string("rowId")?, caps));
        }
        Ok(PushAnswer {
            answers,
            landed,
            grants,
            unbound,
            asks,
            trace,
        })
    }

    /// docs/spec/sync/push.yaml, Answered
    fn decode(shared: &value::Shared, bytes: &[u8], record: &PushEnvelope) -> RemoteResult<Self> {
        let wire = Spans::exact(
            bytes,
            "record answer",
            &[
                "outcome",
                "readyThrough",
                "at",
                "clock",
                "stamp",
                "effects",
                "error",
                "fields",
                "held",
                "rows",
                "same",
                "wait",
            ],
        )?;
        let outcome = wire.word("outcome")?;
        let ready_through = match wire.present("readyThrough") {
            None => i64::try_from(record.counter).unwrap_or(i64::MAX),
            Some(_) => wire.integer("readyThrough")?,
        };
        // docs/spec/sync/reset.md, Forgotten
        if ready_through < -1 {
            return Err(RemoteError::protocol(
                "embedded:push admits counters through one below -1",
            ));
        }
        let clock = wire.optional_count("clock")?;
        let error = wire.present("error").map(Self::error).transpose()?;
        let authoritative = each(wire.paged("rows")?, |row| {
            AuthoritativeChange::decode(shared, row)
        })?;
        let same = same(&wire.paged("same")?, record.rows.len())?;
        once(&authoritative, &same)?;
        let stamp = wire.optional_count("stamp")?;
        let refused = Self::refused_fields(wire.paged("fields")?)?;
        let held = each(wire.paged("held")?, held_verdict)?;
        let mut answer = Self {
            outcome: Answer::Applied(Verdict::None),
            ready_through,
            at: wire.optional_timestamp("at")?,
            clock,
            reason: None,
            data: None,
            inserts: Vec::new(),
            schedules: Vec::new(),
            uploads: Vec::new(),
            revisions: std::sync::Arc::default(),
            authoritative,
            same,
            stamp,
            refused,
            held,
            wait: wire.present("wait").map(Wait::decode).transpose()?,
        };
        if let Some(effects) = wire.present("effects") {
            answer.effects(effects, record)?;
        }
        answer.outcome = match (outcome, error) {
            ("merge", None) => Answer::Applied(Verdict::Merge),
            ("head", None) => Answer::Applied(Verdict::Head),
            ("none", None) => Answer::Applied(Verdict::None),
            ("acked", None) => Answer::Acked,
            ("out-of-order", None) => Answer::OutOfOrder,
            ("unbound", None) => Answer::Unbound,
            ("clock", None) if answer.clock.is_some() => Answer::Clock,
            ("reclaimed", None) => Answer::Refused(RejectionCode::Reclaimed),
            ("taken", None) => Answer::Taken,
            ("held", None) if answer.wait.is_some() => Answer::Held,
            ("stale", None) => Answer::Stale,
            (
                outcome @ ("rejected" | "limitExceeded"),
                Some(Failure {
                    code,
                    reason,
                    refusal,
                    data,
                }),
            ) => {
                answer.reason = reason.map(|reason| reason.chars().take(PUSH_REASON_MAX).collect());
                answer.refused(outcome, &code, refusal.as_deref(), data)?
            }
            _ => {
                return Err(RemoteError::protocol(
                    "embedded:push record answer carries the wrong payload for its outcome",
                ));
            }
        };
        Ok(answer)
    }

    /// docs/spec/fields/merge.yaml, Answered
    fn refused_fields(items: Vec<&[u8]>) -> RemoteResult<Vec<String>> {
        each(items, |answered| {
            Spans::exact(answered, "answered field", &["field"])?.string("field")
        })
    }

    /// docs/spec/errors/redaction.yaml, Settlement; docs/spec/errors/codes.yaml, Inadmissible
    /// docs/spec/sync/push.yaml, Refused
    fn error(error: &[u8]) -> RemoteResult<Failure> {
        let error = Spans::exact(
            error,
            "record refusal",
            &["code", "reason", "refusal", "data"],
        )?;
        let data = error
            .present("data")
            .map(|data| Value::decode(data).map_err(|_| error.invalid("data", "a value")))
            .transpose()?;
        Ok(Failure {
            code: error.string("code")?,
            reason: error.present_string("reason")?,
            refusal: error.present_string("refusal")?,
            data,
        })
    }

    fn refused(
        &mut self,
        outcome: &str,
        code: &str,
        refusal: Option<&str>,
        data: Option<Value>,
    ) -> RemoteResult<Answer> {
        Ok(match (outcome, code, refusal) {
            ("rejected", "EMBEDDED_REJECTED", None) => {
                if let Some(refused) = data.as_ref().and_then(storage::Rejection::refused) {
                    // docs/spec/errors/redaction.yaml, Settlement
                    self.reason = Some(refused);
                    Answer::Refused(RejectionCode::Inadmissible(storage::Refusal::LimitExceeded))
                } else {
                    self.data = data.map(std::sync::Arc::new);
                    Answer::Refused(RejectionCode::Rejected)
                }
            }
            ("limitExceeded", "EMBEDDED_INADMISSIBLE", Some("limitExceeded")) if data.is_none() => {
                Answer::Refused(RejectionCode::Inadmissible(storage::Refusal::LimitExceeded))
            }
            _ => {
                return Err(RemoteError::protocol(
                    "embedded:push record refusal does not match its outcome",
                ));
            }
        })
    }

    /// docs/spec/sync/push.yaml, Answered
    fn effects(&mut self, effects: &[u8], record: &PushEnvelope) -> RemoteResult<()> {
        let effects = Spans::exact(
            effects,
            "record effects",
            &["inserts", "schedules", "uploads", "revisions"],
        )?;
        let inserts = effects.paged("inserts")?;
        if inserts.len() > record.inserts.len() {
            return Err(RemoteError::protocol(
                "applied push inserts name more rows than the record inserted",
            ));
        }
        self.inserts = Vec::with_capacity(inserts.len());
        for (ordinal, (id, declared)) in inserts.into_iter().zip(&record.inserts).enumerate() {
            match Value::decode(id) {
                Ok(Value::Null) => {}
                Ok(Value::String(id)) => self.inserts.push(SettledInsert {
                    ordinal,
                    table: declared.table.clone(),
                    id,
                }),
                _ => {
                    return Err(RemoteError::protocol(
                        "an applied push insert is neither a hosted id nor null",
                    ));
                }
            }
        }
        if let Some(schedules) = effects.listed("schedules")? {
            self.schedules = each(schedules, |value| {
                let fields = Spans::exact(value, "settled schedule", &["ordinal", "id"])?;
                Ok(SettledSchedule {
                    ordinal: fields.index("ordinal")?,
                    id: fields.string("id")?,
                })
            })?;
        }
        if let Some(uploads) = effects.listed("uploads")? {
            self.uploads = each(uploads, |value| {
                let fields = Spans::exact(value, "settled upload", &["ordinal", "url"])?;
                Ok(SettledUpload {
                    ordinal: fields.index("ordinal")?,
                    url: fields.string("url")?,
                })
            })?;
        }
        if let Some(revisions) = effects.listed("revisions")?
            && revisions.len() > 0
        {
            self.revisions = each(revisions, |value| {
                let fields = Spans::exact(value, "settled revision", &["ordinal", "revId"])?;
                Ok(storage::RemoteRevisionMap {
                    ordinal: fields.index("ordinal")?,
                    rev_id: fields.string("revId")?,
                })
            })?
            .into();
        }
        Ok(())
    }
}

impl RecordAnswer {
    /// docs/spec/sync/push.yaml, Sent
    #[must_use]
    pub fn rows(&self) -> usize {
        self.authoritative.len() + self.same.iter().map(ExactSizeIterator::len).sum::<usize>()
    }
}

/// docs/spec/sync/push.yaml, Answered
fn same(runs: &[&[u8]], rows: usize) -> RemoteResult<Vec<std::ops::Range<usize>>> {
    if runs.len() % 2 != 0 {
        return Err(RemoteError::protocol(
            "an answer's same runs do not pair passes with takes",
        ));
    }
    let count = |run: &[u8]| {
        match Value::decode(run) {
            Ok(Value::Float64(number)) => Number::decode(number),
            Ok(Value::Int64(integer)) => Some(integer),
            _ => None,
        }
        .and_then(|count| usize::try_from(count).ok())
    };
    let mut ranges = Vec::with_capacity(runs.len() / 2);
    let mut next = 0_usize;
    for [pass, take] in runs.as_chunks::<2>().0 {
        let (Some(pass), Some(take)) = (count(pass), count(take)) else {
            return Err(RemoteError::protocol(
                "an answer's same run is not a nonnegative integer",
            ));
        };
        let start = next.saturating_add(pass);
        let end = start.saturating_add(take);
        if take == 0 || end > rows {
            return Err(RemoteError::protocol(
                "an answer's same runs name a row its record did not write",
            ));
        }
        ranges.push(start..end);
        next = end;
    }
    Ok(ranges)
}

/// docs/spec/sync/push.yaml, Answered
fn once(
    authoritative: &[AuthoritativeChange],
    same: &[std::ops::Range<usize>],
) -> RemoteResult<()> {
    let mut places = std::collections::BTreeSet::new();
    for change in authoritative {
        let AuthoritativeChange::Same { at, .. } = change else {
            continue;
        };
        let after = same.partition_point(|range| range.end <= *at);
        if !places.insert(*at) || same.get(after).is_some_and(|range| range.start <= *at) {
            return Err(RemoteError::protocol(
                "an answer names one of its record's rows twice",
            ));
        }
    }
    Ok(())
}

impl AuthoritativeChange {
    fn decode(shared: &value::Shared, bytes: &[u8]) -> RemoteResult<Self> {
        let row = Spans::open(bytes, "authoritative change")?;
        if row.present("at").is_some() {
            row.only(&["at", "fields"])?;
            return Ok(Self::Same {
                at: row.index("at")?,
                fields: Some(part(shared, row.required("fields")?)?),
            });
        }
        let fields = row
            .present("fields")
            .map(|fields| part(shared, fields))
            .transpose()?;
        row.only(&["table", "rowId", "fields", "refs"])?;
        // docs/spec/fields/lineage.yaml, Inline
        let (fields, named) = match (fields, row.optional("refs")) {
            (fields, None) => (fields, Box::default()),
            (Some(fields), Some(refs)) if refs.first() == Some(&::value::Tag::OBJECT) => {
                let (fields, named) = crate::pull::referenced(&fields, refs).ok_or_else(|| {
                    RemoteError::protocol("an answered row's lineages name no reference it holds")
                })?;
                (Some(fields), named)
            }
            _ => {
                return Err(RemoteError::protocol(
                    "an answered row's refs are not an object",
                ));
            }
        };
        Ok(Self::Whole {
            table: row.string("table")?,
            row_id: row.string("rowId")?,
            fields,
            named,
        })
    }
}

/// docs/spec/sync/link.yaml, Decoded
fn part(shared: &value::Shared, bytes: &[u8]) -> RemoteResult<value::Shared> {
    shared
        .part(bytes)
        .ok_or_else(|| RemoteError::protocol("an answer's part lies outside it"))
}

/// docs/spec/sync/link.yaml, Decoded
fn each<'a, T>(
    items: impl IntoIterator<Item = &'a [u8]>,
    decode: impl FnMut(&'a [u8]) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.into_iter().map(decode).collect()
}

/// docs/spec/fields/log.yaml, Prepared
fn held_verdict(bytes: &[u8]) -> RemoteResult<crate::held::Verdict> {
    let entry = Spans::exact(
        bytes,
        "held verdict",
        &["verdict", "correction", "code", "rows"],
    )?;
    Ok(match entry.word("verdict")? {
        "applied" => crate::held::Verdict::Applied,
        // docs/spec/mutations/admission.yaml, Reminted
        "reminted" => crate::held::Verdict::Reminted(each(entry.paged("rows")?, |row| {
            let row = Spans::exact(row, "reminted row", &["address", "row"])?;
            let address = row
                .array("address")?
                .map(|key| match Value::decode(key) {
                    Ok(Value::String(key)) => Ok(key),
                    _ => Err(RemoteError::protocol(
                        "embedded:push reminted address holds a key that is no string",
                    )),
                })
                .collect::<RemoteResult<Vec<String>>>()?;
            Ok((address, row.bytes("row")?))
        })?),
        "replaced" if entry.present("correction").is_none() => crate::held::Verdict::Retracted,
        "replaced" => {
            let bytes = entry.bytes("correction")?;
            // docs/spec/fields/log.yaml, Hold
            sequence::chunk::op::Addressed::decode(&bytes, 0).map_err(|_| {
                RemoteError::protocol("embedded:push held correction is unaddressed")
            })?;
            crate::held::Verdict::Replaced
        }
        "refused" => crate::held::Verdict::Refused(
            entry
                .present_string("code")?
                .as_deref()
                .and_then(crate::held::Code::decode)
                .unwrap_or(crate::held::Code::Rejected),
        ),
        _ => {
            return Err(RemoteError::protocol(
                "embedded:push held verdict is none of applied, reminted, replaced, refused",
            ));
        }
    })
}
