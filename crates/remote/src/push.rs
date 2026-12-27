//! docs/spec/mutations/admission.yaml, Carried, Asked

use storage::push::Image;
use storage::{Epoch, Facts, Failure, Receipt, Rejection, Reminted, SealedImage};
use value::Hex;

use crate::{
    RemoteError, RemoteResult,
    codec::{Number, Object},
    config::RemoteFunction,
    envelope::{Barred, PushRequest},
    fields::Spans,
    json::Json,
    protocol::write_function,
    sync::{Returned, SerializedArgs, Timestamp, Value},
};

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
    /// docs/spec/fields/ids.yaml, Counter
    pub counter: u64,
    pub clock: u64,
    pub minted: u64,
    /// docs/spec/fields/log.yaml, Hold, Faithful
    pub held: Vec<HeldEntry>,
    pub uploads: usize,
    /// docs/spec/files/upload.yaml, Bind
    pub files: Vec<storage::push::File>,
    /// docs/spec/sync/push.yaml, Answered
    pub written: Vec<(String, String)>,
    pub revision_checkpoints: Vec<RevisionCheckpoint>,
    /// docs/spec/fields/log.yaml, Reads
    pub reads: Vec<(String, String)>,
    /// docs/spec/sync/peers.yaml, Headed
    pub frames: Vec<storage::room::Pushed>,
    /// docs/spec/fields/sealed.yaml, Image
    pub sealed: Vec<storage::SealedImage>,
    /// docs/spec/sync/keys.yaml, Borne
    pub roots: Vec<(u64, value::Object)>,
    /// docs/spec/fields/base.yaml, Restart
    pub crossed: bool,
    /// docs/spec/sync/keys.yaml, Told
    pub declined: bool,
}

impl PushEnvelope {
    pub fn decode(
        push: storage::push::Push,
        sealed: Vec<SealedImage>,
        facts: Facts,
    ) -> RemoteResult<Self> {
        let held = push
            .held
            .into_iter()
            .map(|entry| {
                Ok(HeldEntry {
                    table: entry.table,
                    row_id: entry.row_id,
                    name: entry.name,
                    held: entry.field,
                    counter: entry.counter,
                    argument: entry.argument,
                    minted: None,
                    emptied: false,
                    #[cfg(feature = "counters")]
                    astray: false,
                })
            })
            .collect::<RemoteResult<Vec<_>>>()?;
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
            revision_checkpoints: push
                .revision_checkpoints
                .into_iter()
                .enumerate()
                .map(RevisionCheckpoint::decode)
                .collect(),
            reads: facts.reads,
            frames: facts.frames,
            sealed,
            roots: Vec::new(),
            crossed: false,
            declined: false,
            mutation_id: push.mutation_id,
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

    /// docs/spec/mutations/admission.yaml, Carried
    fn record<'a>(&'a self, resealed: &'a [Reseal], own: bool) -> Json<'a> {
        let mut entry = vec![
            ("seed", Json::Text(&self.mutation_id)),
            ("counter", Json::Owned(count(self.counter))),
            ("clock", Json::Owned(count(self.clock))),
            ("time", Json::Owned(Value::Float64(self.mutation_time_hlc))),
        ];
        if self.minted > 0 {
            entry.push(("minted", Json::Owned(count(self.minted))));
        }
        listed(
            &mut entry,
            "idPaths",
            self.id_paths.iter().map(|path| Json::Text(path)).collect(),
        );
        if let Some(inserts) = self.inserted() {
            entry.push(("inserts", inserts));
        }
        counted(&mut entry, "schedules", self.local_schedule_ids.len());
        listed(
            &mut entry,
            "checkpoints",
            self.revision_checkpoints
                .iter()
                .map(RevisionCheckpoint::json)
                .collect(),
        );
        if let Some(read) = self.read() {
            entry.push(("reads", read));
        }
        listed(
            &mut entry,
            "frames",
            self.frames
                .iter()
                .map(|frame| header(&frame.room, &frame.header, &frame.signature))
                .collect(),
        );
        listed(&mut entry, "claims", self.claims());
        self.sealed(&mut entry);
        listed(&mut entry, "roots", appended(&self.roots));
        if self.crossed {
            entry.push(("crossed", Json::Owned(Value::Boolean(true))));
        }
        if self.declined {
            entry.push(("declined", Json::Owned(Value::Boolean(true))));
        }
        listed(
            &mut entry,
            "resealed",
            resealed
                .iter()
                .map(|reseal| Json::Owned(Value::Bytes(reseal.handle.to_vec())))
                .collect(),
        );
        if own {
            counted(&mut entry, "uploads", self.uploads);
            listed(
                &mut entry,
                "files",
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
                "held",
                self.held.iter().map(HeldEntry::json).collect(),
            );
        }
        Json::Object(entry)
    }

    /// docs/spec/fields/sealed.yaml, Image
    fn sealed<'a>(&'a self, entry: &mut Vec<(&'static str, Json<'a>)>) {
        listed(
            entry,
            "sealed",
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

    /// docs/spec/sync/peers.yaml, Superseded
    fn claims(&self) -> Vec<Json<'_>> {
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
                            header(&frame.room, &claim.header, &claim.signature),
                        ),
                        (
                            "writer",
                            Json::Owned(Value::String(Hex::encode(&claim.writer))),
                        ),
                    ])
                })
            })
            .collect()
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

    /// docs/spec/mutations/admission.yaml, Asked
    fn asked(&self) -> Json<'_> {
        Json::Object(vec![
            ("counter", Json::Owned(count(self.counter))),
            ("seed", Json::Text(&self.mutation_id)),
        ])
    }

    /// docs/spec/mutations/admission.yaml, Asked
    fn unspent<'a>(&'a self, failure: &'a Failure) -> Json<'a> {
        let mut entry = vec![
            ("counter", Json::Owned(count(self.counter))),
            ("seed", Json::Text(&self.mutation_id)),
            ("error", refusal_json(failure)),
        ];
        listed(&mut entry, "claims", self.claims());
        Json::Object(entry)
    }
}

/// docs/spec/sync/push.yaml, Refused
fn refusal_json(failure: &Failure) -> Json<'_> {
    let mut entry = vec![(
        "code",
        Json::Text(match failure.rejection {
            Rejection::Inadmissible(_) => "EMBEDDED_INADMISSIBLE",
            Rejection::Rejected | Rejection::Reclaimed => "EMBEDDED_REJECTED",
        }),
    )];
    if let Rejection::Inadmissible(refusal) = failure.rejection {
        entry.push(("refusal", Json::Text(refusal.code())));
    }
    if let Some(reason) = &failure.reason {
        entry.push(("reason", Json::Text(reason)));
    }
    if let Some(data) = &failure.data {
        entry.push(("data", Json::Value(data)));
    }
    Json::Object(entry)
}

/// docs/spec/sync/keys.yaml, Borne
fn appended(roots: &[(u64, value::Object)]) -> Vec<Json<'_>> {
    roots
        .iter()
        .map(|(_, call)| Json::Owned(Value::Object(call.clone())))
        .collect()
}

/// docs/spec/sync/peers.yaml, Headed
fn header<'a>(room: &str, header: &[u8], signature: &[u8; 64]) -> Json<'a> {
    Json::Object(vec![
        ("header", Json::Owned(Value::Bytes(header.to_vec()))),
        ("room", Json::Owned(Value::String(room.to_owned()))),
        ("signature", Json::Owned(Value::Bytes(signature.to_vec()))),
    ])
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
    /// docs/spec/runtime/dispatch.yaml, Harness
    #[cfg(feature = "counters")]
    pub astray: bool,
}

/// docs/spec/sync/push.yaml, Sent
pub type Addressed = (Vec<String>, Vec<u8>);

impl HeldEntry {
    fn json(&self) -> Json<'_> {
        let mut entry = Vec::with_capacity(14);
        if let Some(argument) = self.argument.as_deref() {
            entry.push(("argument", Json::Text(argument)));
        }
        entry.push((
            "counter",
            Json::Owned(Value::Float64(Number::encode(self.counter))),
        ));
        #[cfg(feature = "counters")]
        let named = if self.astray { "" } else { self.name.as_str() };
        #[cfg(not(feature = "counters"))]
        let named = self.name.as_str();
        entry.push((
            "field",
            Json::Owned(Value::String(storage::reference(
                &self.table,
                &self.row_id,
                named,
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

/// docs/spec/sync/peers.yaml, Indexed, Status; docs/spec/fields/log.yaml, Hold
pub(crate) struct HeldCall {
    pub writer: String,
    pub whole: bool,
    pub after: Option<i64>,
    pub members: Vec<String>,
}

impl HeldCall {
    pub(crate) const fn new(writer: String, whole: bool, members: Vec<String>) -> Self {
        Self {
            writer,
            whole,
            after: None,
            members,
        }
    }

    fn json(&self) -> Json<'_> {
        let mut members = vec![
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

/// docs/spec/sync/push.yaml, Forward
pub(crate) struct Forward<'a> {
    /// docs/spec/sync/auth/switch.yaml, `PartitionedLane`
    pub partition: &'a str,
    pub replica: &'a ReplicaId,
    pub root: &'a ReplicaId,
    pub runtime: &'a RuntimeWireIdentity,
    pub mutation: &'a str,
    /// docs/spec/storage/outbox.md, Late
    pub next: Option<u64>,
    pub sends: Sent<'a>,
}

/// docs/spec/mutations/online.yaml, Barrier
pub(crate) enum Sent<'a> {
    Call {
        /// docs/spec/fields/base.yaml, Restart
        crossed: bool,
        /// docs/spec/sync/reset.md, Pushed
        epoch: &'a Epoch,
        function: &'a str,
        args: crate::ConvexArgs,
    },
    Refusal(crate::Refusal),
}

impl Forward<'_> {
    pub(crate) fn args(self) -> crate::ConvexArgs {
        let (replica_id, mutation_id, next) = (self.replica.as_str(), self.mutation, self.next);
        let (partition, contract) = (self.partition, self.runtime.contract_id.as_str());
        let replica_root = (self.root != self.replica).then(|| self.root.as_str());
        match self.sends {
            Sent::Call {
                crossed,
                epoch: named,
                function,
                args,
            } => PushRequest::Forward {
                replica_id,
                mutation_id,
                next,
                partition,
                replica_root,
                contract,
                crossed,
                epoch: epoch(named),
                function_name: function,
                args: Value::Object(args),
            },
            Sent::Refusal(refusal) => PushRequest::Refuse {
                replica_id,
                mutation_id,
                next,
                partition,
                replica_root,
                contract,
                refusal: match refusal {
                    crate::Refusal::Sealed => Barred::Sealed,
                    crate::Refusal::Unheld => Barred::Unheld,
                    crate::Refusal::Limit => Barred::Limit,
                },
            },
        }
        .args()
    }
}

/// docs/spec/sync/reset.md, Pushed
pub(crate) fn epoch(epoch: &Epoch) -> Option<&str> {
    match epoch {
        Epoch::Before => None,
        Epoch::Named(id) => Some(id),
    }
}

/// docs/spec/mutations/admission.yaml, Partitioned
pub(crate) enum Stance<'a> {
    Partition {
        partition: &'a str,
        replica: &'a ReplicaId,
        root: &'a ReplicaId,
    },
    /// docs/spec/files/storage.yaml, Replayed
    Seat {
        seat: &'a str,
        acked: u64,
        replica: &'a ReplicaId,
    },
}

impl<'a> Stance<'a> {
    fn json(&self) -> Json<'a> {
        match *self {
            Self::Partition {
                partition,
                replica,
                root,
            } => {
                let mut entry = vec![("kind", Json::Text("partition"))];
                partitioned(&mut entry, partition, replica, root);
                Json::Object(entry)
            }
            Self::Seat {
                seat,
                acked,
                replica,
            } => Json::Object(vec![
                ("kind", Json::Text("seat")),
                ("seat", Json::Text(seat)),
                ("acked", Json::Owned(count(acked))),
                ("replica", Json::Text(replica.as_str())),
            ]),
        }
    }
}

/// docs/spec/mutations/admission.yaml, Partitioned
fn partitioned<'a>(
    entry: &mut Vec<(&'static str, Json<'a>)>,
    partition: &'a str,
    replica: &'a ReplicaId,
    root: &'a ReplicaId,
) {
    entry.push(("partition", Json::Text(partition)));
    entry.push(("replica", Json::Text(replica.as_str())));
    if root != replica {
        entry.push(("root", Json::Text(root.as_str())));
    }
}

/// docs/spec/sync/reclaim.yaml, Sealed
fn retiring(entry: &mut Vec<(&'static str, Json<'_>)>, retired: &[storage::Replica]) {
    listed(
        entry,
        "retired",
        retired
            .iter()
            .map(|retired| Json::Owned(Value::String(retired.name().as_str().to_owned())))
            .collect(),
    );
}

/// docs/spec/mutations/admission.yaml, Carried
pub(crate) enum Authored<'a> {
    Own {
        standing: Stance<'a>,
        /// docs/spec/sync/peers.yaml, Moved
        moved: Option<storage::Move>,
        /// docs/spec/sync/reclaim.yaml, Sealed
        retired: &'a [storage::Replica],
        held: Option<&'a HeldCall>,
        /// docs/spec/mutations/admission.yaml, Resend; docs/spec/sync/reclaim.yaml, Fresh
        replayed: bool,
    },
    Carried {
        partition: &'a str,
        replica: &'a ReplicaId,
        root: &'a ReplicaId,
    },
}

/// docs/spec/mutations/replay.yaml, Transport; docs/spec/sync/reset.md, Pushed
pub(crate) struct Write<'a> {
    pub epoch: &'a Epoch,
    pub push: Authored<'a>,
    pub record: &'a PushEnvelope,
    /// docs/spec/sync/keys.yaml, Resealed
    pub resealed: &'a [Reseal],
}

impl<'a> Write<'a> {
    pub(crate) fn function(&self) -> RemoteResult<RemoteFunction> {
        write_function(&self.record.function)
    }

    fn pushed(&self) -> Json<'a> {
        let mut entry = Vec::with_capacity(8);
        match self.push {
            Authored::Own {
                ref standing,
                moved,
                retired,
                held,
                replayed,
            } => {
                entry.push(("kind", Json::Text("own")));
                entry.push(("standing", standing.json()));
                if let Some(moved) = moved {
                    entry.push((
                        "moved",
                        Json::Object(vec![
                            ("from", Json::Owned(count(moved.from))),
                            (
                                "succeeds",
                                Json::Owned(Value::String(Hex::encode(&moved.succeeds.0))),
                            ),
                        ]),
                    ));
                }
                retiring(&mut entry, retired);
                if let Some(held) = held {
                    entry.push(("held", held.json()));
                }
                if replayed {
                    entry.push(("replayed", Json::Owned(Value::Boolean(true))));
                }
                entry.push(("record", self.record.record(self.resealed, true)));
            }
            Authored::Carried {
                partition,
                replica,
                root,
            } => {
                entry.push(("kind", Json::Text("carried")));
                partitioned(&mut entry, partition, replica, root);
                entry.push(("record", self.record.record(self.resealed, false)));
            }
        }
        Json::Object(entry)
    }

    pub(crate) fn args(&self) -> SerializedArgs {
        let mut write = vec![("contract", Json::Text(&self.record.runtime.contract_id))];
        if let Some(epoch) = epoch(self.epoch) {
            write.push(("epoch", Json::Text(epoch)));
        }
        write.push(("push", self.pushed()));
        serialized(&Json::Object(vec![
            ("args", Json::Value(&self.record.args)),
            ("embeddedWrite", Json::Object(write)),
        ]))
    }
}

/// docs/spec/mutations/admission.yaml, Asked
pub(crate) struct Ask<'a> {
    pub contract: &'a str,
    pub epoch: &'a Epoch,
    pub standing: Stance<'a>,
    pub asked: &'a [&'a PushEnvelope],
    /// docs/spec/sync/reclaim.yaml, Sealed
    pub retired: &'a [storage::Replica],
    pub held: Option<&'a HeldCall>,
    pub refused: &'a [(&'a PushEnvelope, &'a Failure)],
    /// docs/spec/mutations/admission.yaml, Resend, Gap
    pub replayed: bool,
    /// docs/spec/sync/keys.yaml, Borne
    pub roots: &'a [(u64, value::Object)],
}

impl Ask<'_> {
    pub(crate) fn args(&self) -> SerializedArgs {
        let mut entry = vec![("contract", Json::Text(self.contract))];
        if let Some(epoch) = epoch(self.epoch) {
            entry.push(("epoch", Json::Text(epoch)));
        }
        entry.push(("standing", self.standing.json()));
        entry.push((
            "asked",
            Json::List(self.asked.iter().map(|record| record.asked()).collect()),
        ));
        retiring(&mut entry, self.retired);
        if let Some(held) = self.held {
            entry.push(("held", held.json()));
        }
        listed(
            &mut entry,
            "refused",
            self.refused
                .iter()
                .map(|(record, failure)| record.unspent(failure))
                .collect(),
        );
        listed(&mut entry, "roots", appended(self.roots));
        if self.replayed {
            entry.push(("replayed", Json::Owned(Value::Boolean(true))));
        }
        serialized(&Json::Object(entry))
    }
}

/// docs/spec/sync/link.yaml, Written
fn serialized(args: &Json<'_>) -> SerializedArgs {
    let mut out = String::with_capacity(args.size() + 2);
    out.push('[');
    args.write(&mut out);
    out.push(']');
    SerializedArgs::new(out)
}

/// docs/spec/sync/link.yaml, Written
fn ordinal(ordinal: usize) -> Value {
    Value::Float64(Number::encode(i64::try_from(ordinal).unwrap_or(i64::MAX)))
}

/// docs/spec/sync/link.yaml, Written
pub(crate) fn count(count: u64) -> Value {
    Value::Float64(Number::encode(i64::try_from(count).unwrap_or(i64::MAX)))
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
    /// docs/spec/sync/reclaim.yaml, Refused; docs/spec/mutations/admission.yaml, Clone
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

/// docs/spec/sync/status.yaml, Hosted
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hosted {
    /// docs/spec/sync/status.yaml, Hosted
    pub segments: Vec<(String, f64)>,
    pub read: u64,
    pub written: u64,
    pub contexts: u64,
}

/// docs/spec/sync/keys.yaml, Resealed
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reseal {
    pub handle: [u8; seal::HANDLE],
    pub generation: u32,
    /// docs/spec/sync/keys.yaml, Rooted
    pub row: String,
}

/// docs/spec/sync/keys.yaml, Told
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub members: String,
    pub member: String,
    pub row: String,
    pub user: String,
}

impl Removal {
    fn decode(bytes: &[u8]) -> RemoteResult<Self> {
        let named = Spans::exact(bytes, "removal", &["members", "member", "row", "user"])?;
        Ok(Self {
            members: named.string("members")?,
            member: named.string("member")?,
            row: named.string("row")?,
            user: named.string("user")?,
        })
    }
}

impl Reseal {
    fn decode(bytes: &[u8]) -> RemoteResult<Self> {
        let named = Spans::exact(
            bytes,
            "resealed generation",
            &["handle", "generation", "row"],
        )?;
        let handle = named.bytes("handle")?;
        Ok(Self {
            handle: handle
                .try_into()
                .map_err(|_| named.invalid("handle", "a sender handle"))?,
            generation: u32::try_from(named.count("generation")?)
                .map_err(|_| named.invalid("generation", "a generation"))?,
            row: named.string("row")?,
        })
    }
}

/// docs/spec/sync/link.yaml, Failed
pub(crate) const PUSH_REASON_MAX: usize = storage::WIRE_REASON_CHARS;

/// docs/spec/sync/push.yaml, Answered
const RECEIPT: [&str; 7] = [
    "ids",
    "schedules",
    "uploads",
    "revisions",
    "stamp",
    "reminted",
    "gone",
];

/// docs/spec/mutations/admission.yaml, Resend
fn receipt(wire: &Spans<'_>) -> RemoteResult<Receipt> {
    let ids = wire
        .paged("ids")?
        .into_iter()
        .map(|id| match Value::decode(id) {
            Ok(Value::Null) => Ok(None),
            Ok(Value::String(id)) => Ok(Some(id)),
            _ => Err(wire.invalid("ids", "a hosted id or null")),
        })
        .collect::<RemoteResult<_>>()?;
    Ok(Receipt {
        ids,
        schedules: numbered(wire, "schedules", "id")?,
        uploads: numbered(wire, "uploads", "url")?,
        revisions: numbered(wire, "revisions", "revId")?,
        stamp: wire.optional_count("stamp")?,
        reminted: match wire.listed("reminted")? {
            None => Vec::new(),
            Some(fields) => each(fields, reminted)?,
        },
        gone: match wire.listed("gone")? {
            None => Vec::new(),
            Some(rows) => each(rows, |row| {
                let row = Spans::exact(row, "gone row", &["table", "rowId"])?;
                Ok((row.string("table")?, row.string("rowId")?))
            })?,
        },
    })
}

/// docs/spec/mutations/admission.yaml, Resend
fn numbered(wire: &Spans<'_>, list: &str, name: &'static str) -> RemoteResult<Vec<(u32, String)>> {
    let Some(items) = wire.listed(list)? else {
        return Ok(Vec::new());
    };
    each(items, |item| {
        let item = Spans::exact(item, "receipt entry", &["ordinal", name])?;
        let ordinal = u32::try_from(item.count("ordinal")?)
            .map_err(|_| item.invalid("ordinal", "an ordinal"))?;
        Ok((ordinal, item.string(name)?))
    })
}

/// docs/spec/mutations/admission.yaml, Reminted
fn reminted(bytes: &[u8]) -> RemoteResult<Reminted> {
    let field = Spans::exact(bytes, "reminted field", &["field", "rows"])?;
    Ok(Reminted {
        field: field.string("field")?,
        rows: each(field.pages("rows")?, |row| {
            let row = Spans::exact(row, "reminted row", &["address", "row"])?;
            Ok((strings(&row, "address")?, row.bytes("row")?))
        })?,
    })
}

/// docs/spec/sync/link.yaml, Decoded
fn strings(wire: &Spans<'_>, name: &str) -> RemoteResult<Vec<String>> {
    wire.array(name)?
        .map(|item| match Value::decode(item) {
            Ok(Value::String(text)) => Ok(text),
            _ => Err(wire.invalid(name, "strings")),
        })
        .collect()
}

/// docs/spec/sync/push.yaml, Refused; docs/spec/errors/redaction.yaml, Settlement
fn failure(bytes: &[u8]) -> RemoteResult<Failure> {
    let wire = Spans::exact(bytes, "refusal", &["code", "refusal", "reason", "data"])?;
    let mut data = wire
        .present("data")
        .map(|data| Value::decode(data).map_err(|_| wire.invalid("data", "a value")))
        .transpose()?;
    let mut reason = wire
        .present_string("reason")?
        .map(|reason| reason.chars().take(PUSH_REASON_MAX).collect());
    let limit = Rejection::Inadmissible(storage::Refusal::LimitExceeded);
    let rejection = match (
        wire.word("code")?,
        wire.present_string("refusal")?.as_deref(),
    ) {
        ("EMBEDDED_REJECTED", None) => match data.as_ref().and_then(Rejection::refused) {
            Some(refused) => {
                reason = Some(refused);
                data = None;
                limit
            }
            None => Rejection::Rejected,
        },
        ("EMBEDDED_INADMISSIBLE", Some("limitExceeded")) if data.is_none() => limit,
        _ => return Err(wire.invalid("code", "a refusal's code")),
    };
    Ok(Failure {
        rejection,
        reason,
        data,
    })
}

/// docs/spec/sync/push.yaml, Answered
fn landed(wire: &Spans<'_>, shared: &value::Shared) -> RemoteResult<Vec<(String, value::Shared)>> {
    each(wire.paged("chunks")?, |landed| {
        let landed = Spans::exact(landed, "landed chunks", &["field", "chunks"])?;
        Ok((
            landed.string("field")?,
            part(shared, landed.required("chunks")?)?,
        ))
    })
}

/// docs/spec/sync/push.yaml, Answered
pub(crate) struct Wrote {
    pub receipt: Receipt,
    /// docs/spec/mutations/admission.yaml, Carried
    pub ready_through: Option<i64>,
    pub seat: Option<String>,
    pub landed: Vec<(String, value::Shared)>,
}

impl Wrote {
    pub(crate) fn decode(answer: &Returned) -> RemoteResult<Self> {
        let shared = answer.shared();
        let wire = Spans::open(shared.bytes(), "write answer")?;
        let mut allowed = RECEIPT.to_vec();
        allowed.extend(["readyThrough", "seat", "chunks"]);
        wire.only(&allowed)?;
        Ok(Self {
            receipt: receipt(&wire)?,
            ready_through: wire
                .present("readyThrough")
                .map(|_| ready_through(&wire))
                .transpose()?,
            seat: wire.present_string("seat")?,
            landed: landed(&wire, shared)?,
        })
    }
}

/// docs/spec/sync/reset.md, Forgotten
fn ready_through(wire: &Spans<'_>) -> RemoteResult<i64> {
    let through = wire.integer("readyThrough")?;
    if through < -1 {
        return Err(wire.invalid("readyThrough", "a counter"));
    }
    Ok(through)
}

/// docs/spec/mutations/admission.yaml, Resend
pub(crate) enum Filed {
    Applied(Box<Receipt>),
    Refused(Failure),
}

impl Filed {
    fn decode(bytes: &[u8]) -> RemoteResult<Self> {
        let wire = Spans::open(bytes, "filed receipt")?;
        match wire.word("kind")? {
            "applied" => {
                wire.only(&["kind", "receipt"])?;
                let applied = Spans::exact(wire.required("receipt")?, "receipt", &RECEIPT)?;
                Ok(Self::Applied(Box::new(receipt(&applied)?)))
            }
            "refused" => {
                wire.only(&["kind", "error"])?;
                Ok(Self::Refused(failure(wire.required("error")?)?))
            }
            _ => Err(wire.invalid("kind", "applied or refused")),
        }
    }
}

/// docs/spec/mutations/admission.yaml, Asked
pub(crate) enum Spent {
    Resent { at: Timestamp, filed: Filed },
    Acked,
    Behind,
    Taken,
    Reclaimed,
}

impl Spent {
    fn decode(wire: &Spans<'_>) -> RemoteResult<Self> {
        let answer = match wire.word("kind")? {
            "resent" => {
                wire.only(&["kind", "at", "receipt", "readyThrough"])?;
                return Ok(Self::Resent {
                    at: Timestamp::decode(wire.count("at")?)?,
                    filed: Filed::decode(wire.required("receipt")?)?,
                });
            }
            "acked" => Self::Acked,
            "behind" => Self::Behind,
            "taken" => Self::Taken,
            "reclaimed" => Self::Reclaimed,
            _ => return Err(wire.invalid("kind", "an answer to a spent counter")),
        };
        wire.only(&["kind", "readyThrough"])?;
        Ok(answer)
    }
}

/// docs/spec/sync/push.yaml, Refused
pub(crate) enum Thrown {
    Spent {
        answer: Spent,
        ready_through: i64,
    },
    Refused {
        failure: Failure,
    },
    Filed,
    Clock {
        clock: u64,
    },
    /// docs/spec/sync/keys.yaml, Resealed
    Reseal {
        reseal: Vec<Reseal>,
    },
    /// docs/spec/sync/keys.yaml, Told
    Rekey {
        removals: Vec<Removal>,
    },
    Moved,
    Unbound,
}

impl Thrown {
    pub(crate) fn decode(data: &Value) -> RemoteResult<Self> {
        let encoded = Returned::written(data);
        let wire = Spans::open(encoded.bytes(), "thrown write")?;
        Ok(match wire.word("kind")? {
            "refused" => {
                wire.only(&["kind", "error", "readyThrough"])?;
                ready_through(&wire)?;
                Self::Refused {
                    failure: failure(wire.required("error")?)?,
                }
            }
            "filed" => {
                wire.only(&["kind", "readyThrough"])?;
                ready_through(&wire)?;
                Self::Filed
            }
            "clock" => {
                wire.only(&["kind", "clock", "readyThrough"])?;
                ready_through(&wire)?;
                Self::Clock {
                    clock: wire.count("clock")?,
                }
            }
            "reseal" => {
                wire.only(&["kind", "reseal", "readyThrough"])?;
                ready_through(&wire)?;
                Self::Reseal {
                    reseal: each(wire.pages("reseal")?, Reseal::decode)?,
                }
            }
            "rekey" => {
                wire.only(&["kind", "removals"])?;
                let removals = match wire.listed("removals")? {
                    Some(removals) => each(removals, Removal::decode)?,
                    None => Vec::new(),
                };
                Self::Rekey { removals }
            }
            "moved" => {
                wire.only(&["kind"])?;
                Self::Moved
            }
            "unbound" => {
                wire.only(&["kind"])?;
                Self::Unbound
            }
            _ => Self::Spent {
                answer: Spent::decode(&wire)?,
                ready_through: ready_through(&wire)?,
            },
        })
    }
}

/// docs/spec/mutations/admission.yaml, Asked
pub(crate) struct Asked {
    pub answers: Vec<(Spent, i64)>,
    pub seat: Option<String>,
    /// docs/spec/mutations/admission.yaml, Unbound
    pub unbound: bool,
    pub landed: Vec<(String, value::Shared)>,
}

impl Asked {
    pub(crate) fn decode(answer: &Returned) -> RemoteResult<Self> {
        let shared = answer.shared();
        let wire = Spans::exact(
            shared.bytes(),
            "ask answer",
            &["answers", "sealed", "seat", "unbound", "chunks"],
        )?;
        Ok(Self {
            answers: each(wire.array("answers")?, |answer| {
                let answer = Spans::open(answer, "asked answer")?;
                Ok((Spent::decode(&answer)?, ready_through(&answer)?))
            })?,
            seat: wire.present_string("seat")?,
            unbound: wire.optional_boolean("unbound")? == Some(true),
            landed: landed(&wire, shared)?,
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
