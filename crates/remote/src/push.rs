//! A device's batch push (docs/spec/sync/push.yaml, Batch): the records it sends in one
//! `embedded:push` call, each beside the mutation that authored it, and the deployment's answer for
//! each.

use storage::push::Image;
use storage::{Epoch, QueuedPush};
use value::Hex;

use crate::{
    RemoteError, RemoteResult,
    codec::{Number, Object},
    driver::outcome::{Answer, Verdict},
    fields::Spans,
    json::Json,
    sync::{Returned, SerializedArgs, Value},
};

/// The keys a sent record names its mutation's function and seed under
/// (docs/spec/sync/push.yaml, Sent), which the answer's log lines are named by.
pub(crate) const SENT_FUNCTION: &str = "n";
pub(crate) const SENT_SEED: &str = "s";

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

/// One queued local mutation: what its record travels with, everything its claim names
/// (docs/spec/mutations/admission.yaml, Claim),
/// and what the deployment's run of it must match or answer.
#[derive(Debug, Clone, PartialEq)]
pub struct PushEnvelope {
    pub mutation_id: String,
    /// The first eight bytes of the push's logical fingerprint, which its claim names
    /// (docs/spec/sync/push.yaml, Sent).
    pub logical_fingerprint: [u8; 8],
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
    /// docs/spec/fields/log.yaml, Dot: the record's counter, the clock its ids start at and how
    /// many it minted.
    pub counter: u64,
    pub clock: u64,
    pub minted: u64,
    /// docs/spec/fields/log.yaml, Written: the row each field it wrote logs.
    pub fields: Vec<FieldRow>,
    /// Each held field it wrote, by its record counter in the held store
    /// (`arch/writers/wcutover-wire.md`, Push): its row is minted at send.
    pub held: Vec<HeldEntry>,
    pub uploads: usize,
    /// Each file its run stored and kept, by ordinal, with the call that stored it: the id the
    /// device minted, which binding to the hosted id its upload answered rewrites.
    pub files: Vec<storage::push::File>,
    /// Each row the mutation wrote, by table and row id: the call names it by its hosted id.
    pub written: Vec<(String, String)>,
    /// The table and local row id of each row it wrote as the queue holds it, which binding to
    /// hosted ids rewrites in `written`; the settlement addresses the device's rows by them.
    pub local_images: Vec<(String, String)>,
    /// Each row it wrote as the device holds it, in its images' order (docs/spec/sync/push.yaml,
    /// Answered), bound to hosted ids as the call sends it.
    pub rows: Vec<Wrote>,
    pub revision_checkpoints: Vec<RevisionCheckpoint>,
    /// docs/spec/sync/peers.yaml, Signed: the author's session chain through the record's frame,
    /// where the pushing end holds it, which the author's admission keeps.
    pub chain: Option<storage::Chain>,
    /// docs/spec/fields/log.yaml, Reads: the rows of tables holding held fields its run read, by
    /// table, each by its hosted id once the store maps it, which binding rewrites.
    pub reads: Vec<(String, String)>,
    /// docs/spec/fields/log.yaml, Prepared: each held field of those rows, as (table, row, name),
    /// that holds a record of this device no fold folded, its row by its hosted id once the store
    /// maps it, which binding rewrites.
    pub unfolded: Vec<(String, String, String)>,
    /// docs/spec/sync/peers.yaml, Ranked: the room frames its commit built, one a room it wrote
    /// rows of, each its keyring root, signed header and signature.
    pub frames: Vec<storage::room::Pushed>,
    /// docs/spec/sync/peers.yaml, Departed: the sealed fields its run sealed again to a moved row's
    /// new audience, each row by its hosted id once the store maps it, which binding rewrites.
    pub swaps: Vec<storage::Swap>,
}

/// docs/spec/fields/log.yaml, Prepared: `unfolded` past the fields the record's own held writes
/// name, which the deployment reads as `S` already.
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
                stamp: 0,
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
            chain: None,
            reads: queued.reads,
            unfolded,
            frames: queued.frames,
            swaps: queued.swaps,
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

    /// The record's entry in a batch: the mutation its device ran, its dot and the row each field
    /// it wrote logs, and what its claim names, each list it holds nothing in absent
    /// (docs/spec/sync/push.yaml, Sent), and the digest of each row it wrote, which the answer
    /// names a row it left as the device holds it by (docs/spec/sync/push.yaml, Answered).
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
        self.signed(&mut entry);
        paged(
            &mut entry,
            "h",
            self.held.iter().map(HeldEntry::json).collect(),
        );
        if let Some(inserts) = self.inserted() {
            entry.push(("i", inserts));
        }
        self.swapped(&mut entry);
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

    /// docs/spec/sync/peers.yaml, Departed: the envelopes its run sealed again (`j`), each the row,
    /// the field, the digest of the envelope it replaces and the envelope.
    fn swapped<'a>(&'a self, entry: &mut Vec<(&'static str, Json<'a>)>) {
        listed(
            entry,
            "j",
            self.swaps
                .iter()
                .map(|swap| {
                    Json::Object(vec![
                        ("digest", Json::Owned(Value::Bytes(swap.digest.to_vec()))),
                        ("envelope", Json::Owned(Value::Bytes(swap.envelope.clone()))),
                        ("field", Json::Text(&swap.field)),
                        ("rowId", Json::Text(&swap.row)),
                        ("table", Json::Text(&swap.table)),
                    ])
                })
                .collect(),
        );
    }

    /// docs/spec/sync/peers.yaml, Ranked, Superseded, Departed: the room frames its commit built
    /// (`y`), each its room's id, signed header and signature and the rows it arrives, and the
    /// claims its record makes (`z`), each the claimed writer and counter, the claimed frame and
    /// the cells it overwrote in plain.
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

    /// The id it minted for each row it inserted, in order, joined by `,` (docs/spec/sync/push.yaml,
    /// Sent): a minted id holds no `,`, and one string bounds no count of inserts by Convex's
    /// 8,192 items an array.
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

    /// docs/spec/fields/log.yaml, Reads: the rows its run read as one string, each table's run of
    /// rows its name and then each row's id, joined by `,`, the runs joined by `;`
    /// (docs/spec/sync/push.yaml, Sent). One string bounds no count of rows by Convex's 8,192
    /// items an array; neither separator is in a table's name or an id.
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

    /// docs/spec/sync/peers.yaml, Signed: the author's session chain, where the record has one.
    fn signed<'a>(&'a self, entry: &mut Vec<(&'static str, Json<'a>)>) {
        if let Some(chain) = self.chain {
            entry.push(("g", Json::Owned(Value::Bytes(chain.to_vec()))));
        }
    }

    /// The clock, ids minted, mutation and prints an entry names between its inserts and its
    /// checkpoints: the logical fingerprint's eight bytes, then, where `rows`, each row's print
    /// (docs/spec/sync/push.yaml, Sent).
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

    /// docs/spec/mutations/admission.yaml, Asked: the record by its counter and seed, whose
    /// answer a carrier's push left on its receipt.
    pub(crate) fn asked(&self) -> Json<'_> {
        Json::Object(vec![
            ("counter", Json::Owned(count(self.counter))),
            ("seed", Json::Text(&self.mutation_id)),
        ])
    }

    /// The entry of a record no call can carry: a call carrying it alone measures `bytes`, past
    /// Convex's argument bound. The deployment answers it `limitExceeded` in Convex's words.
    pub(crate) fn oversize(&self, bytes: usize) -> Json<'_> {
        self.stub((
            "o",
            Json::Owned(count(u64::try_from(bytes).unwrap_or(u64::MAX))),
        ))
    }

    /// The entry of a record a call carrying it alone the deployment failed untyped with `reason`:
    /// the deployment answers it `EMBEDDED_REJECTED` with that reason, as Convex's client rejects
    /// a mutation its deployment failed rather than send it again.
    pub(crate) fn failed<'a>(&'a self, reason: &'a str) -> Json<'a> {
        self.stub(("x", Json::Text(reason)))
    }

    /// A stub of the record: its dot and the mutation, with no edits, arguments or effects, and
    /// `why` it travels so, which the deployment refuses without running it, spending the counter,
    /// so the device archives the record as it archives any refusal.
    fn stub<'a>(&'a self, why: (&'static str, Json<'a>)) -> Json<'a> {
        let mut entry = vec![
            ("a", Json::Owned(Value::Object(value::Object::default()))),
            ("c", Json::Owned(count(self.counter))),
        ];
        self.signed(&mut entry);
        self.named(&mut entry, false);
        entry.extend([
            why,
            (SENT_SEED, Json::Text(&self.mutation_id)),
            ("t", Json::Owned(Value::Float64(self.mutation_time_hlc))),
        ]);
        Json::Object(entry)
    }
}

/// `items` as the entry's `key`, absent when it holds none (docs/spec/sync/push.yaml, Sent).
fn listed<'a>(entry: &mut Vec<(&'static str, Json<'a>)>, key: &'static str, items: Vec<Json<'a>>) {
    if !items.is_empty() {
        entry.push((key, Json::List(items)));
    }
}

/// `items` as the entry's `key` in pages of at most Convex's 8,192 items an array, absent when it
/// holds none (docs/spec/sync/push.yaml, Sent).
fn paged<'a>(entry: &mut Vec<(&'static str, Json<'a>)>, key: &'static str, items: Vec<Json<'a>>) {
    if !items.is_empty() {
        entry.push((key, pages(items)));
    }
}

/// `items` in pages of at most Convex's 8,192 items an array.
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

/// `count` as the entry's `key`, absent when it is none (docs/spec/sync/push.yaml, Sent).
fn counted(entry: &mut Vec<(&'static str, Json<'_>)>, key: &'static str, count: usize) {
    if count > 0 {
        entry.push((key, Json::Owned(ordinal(count))));
    }
}

/// docs/spec/fields/log.yaml, Written: one field's row a record logs, by its table and hosted row,
/// with the capability the device holds of it (docs/spec/fields/log.yaml, Refused), and the
/// argument its write took as the field's whole value with what its lowered frontier renders of it
/// (docs/spec/fields/log.yaml, Lowered).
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
        if let Some((_, up_to)) = &self.grant {
            entry.push(("upTo", Json::Owned(Value::Int64(*up_to))));
        }
        Json::Object(entry)
    }
}

/// One held field a record wrote (`arch/writers/wcutover-wire.md`, Push): its table, row and
/// name, the field's name in the store's held fields, its record counter there, the declared
/// argument the write took as its whole value, the capability the device holds of it, and,
/// once the call that carries it mints it, its row, the pair the row keyed against and the stamp
/// its frame went with, 0 for a record no session framed (docs/spec/sync/peers.yaml, Stamp).
#[derive(Debug, Clone, PartialEq)]
pub struct HeldEntry {
    pub table: String,
    pub row_id: String,
    pub name: String,
    pub held: String,
    pub counter: i64,
    pub argument: Option<String>,
    pub minted: Option<(Vec<Addressed>, crate::held::Pair)>,
    pub stamp: u64,
    /// Whether the record wrote the kind's empty value, a removal among them, which its replay's
    /// removal or write of that value applies as authored (docs/spec/fields/log.yaml, Removed).
    pub emptied: bool,
}

/// One container's row of a minted record: the container's address and its row's bytes.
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
        // docs/spec/sync/push.yaml, Sent: one row a container the record wrote, which a field of
        // more than 8,192 containers passes.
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
        // docs/spec/sync/peers.yaml, Stamp: a record whose frame never took its stamp, its
        // session closed while it waited, goes unframed.
        if (1..sequence::SAFE).contains(&self.stamp) {
            entry.push((
                "stamp",
                Json::Owned(Value::Float64(Number::encode(
                    i64::try_from(self.stamp).unwrap_or(i64::MAX),
                ))),
            ));
        }
        entry.push(("table", Json::Text(&self.table)));
        Json::Object(entry)
    }
}

/// A version as the deployment writes it: its counter, and its nonce as the 16 hex digits of
/// the deployment's 8 random bytes (`component/chunked/store.ts`).
pub(crate) fn version(version: crate::held::Version) -> Value {
    Object::default()
        .number(
            "counter",
            i64::try_from(version.counter).unwrap_or(i64::MAX),
        )
        .text("nonce", &format!("{:016x}", version.nonce))
        .finish()
}

/// The call's held member (`arch/writers/wcutover-wire.md`, Push): its writer, the markers its
/// fence made durable, the writers of the placed records the device holds unfolded, whose status
/// its chunks answer (docs/spec/sync/peers.yaml, Indexed, Released), whether its check reads every
/// chunk, and the commit timestamp of the writer's last answered call, which the deployment
/// trusts a stale view at or past (docs/spec/fields/log.yaml, Behind).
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

/// Why the deployment refused a capability (`CAPABILITY_CODES`), each `EMBEDDED_INVALID_ARGUMENT`.
pub(crate) const CAPABILITY_REFUSALS: [&str; 2] = ["capabilityMissing", "capabilityForeign"];

/// docs/spec/sync/push.yaml, Forward
pub(crate) struct Forward<'a> {
    pub replica: &'a ReplicaId,
    pub root: &'a ReplicaId,
    pub runtime: &'a RuntimeWireIdentity,
    pub function: &'a str,
    pub args: crate::ConvexArgs,
}

impl Forward<'_> {
    pub(crate) fn args(self) -> crate::ConvexArgs {
        let forward = Object::default()
            .text("kind", "forward")
            .text("replicaId", self.replica.as_str())
            .text("contract", &self.runtime.contract_id)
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

/// The epoch of the deployment's state a store replicated, as every push that writes names it:
/// `null` before any reset (docs/spec/sync/reset.md, Pushed).
pub(crate) fn epoch(epoch: &Epoch) -> Value {
    match epoch {
        Epoch::Before => Value::Null,
        Epoch::Named(id) => Value::String(id.clone()),
    }
}

/// A batch call's arguments (docs/spec/sync/push.yaml, Envelope): `embedded:push`'s
/// `{ request }`, the replica and, where it is another, the root it was first minted as, which the
/// id prefixes it inserts under belong to, the replica's records in counter order, `acked`, the
/// newest counter whose answer the device holds, through which the deployment retires its
/// receipts, `epoch`, the epoch of the deployment's state the store replicated
/// (docs/spec/sync/reset.md, Pushed), and `partition`, the one the store stands in until an
/// answer of the replica is held (docs/spec/mutations/admission.yaml, Partitioned). A `carried`
/// batch pushes another replica's records (docs/spec/mutations/admission.yaml, Carried).
pub(crate) struct Batch<'a> {
    pub carried: bool,
    pub epoch: &'a Epoch,
    pub partition: Option<&'a str>,
    pub replica: &'a ReplicaId,
    pub root: &'a ReplicaId,
    pub runtime: &'a RuntimeWireIdentity,
    pub acked: Option<u64>,
    /// docs/spec/fields/conflicts.yaml, Front: one less than the least stamp among the device's
    /// frames not yet admitted, its clock when none is; none for a store with no session, a
    /// carried batch, or a cut one that frames nothing.
    pub low: Option<u64>,
    /// docs/spec/sync/peers.yaml, Moved: the retired writer's counter the replica's push 0 is,
    /// stated by a batch carrying push 0 of a writer its rotation moved records to.
    pub from: Option<u64>,
    /// docs/spec/sync/reclaim.yaml, Sealed: the writers the replica retired none of whose records
    /// it holds queued, which the deployment admits nothing more of.
    pub retired: &'a [[u8; 16]],
    pub held: Option<&'a HeldCall>,
    /// docs/spec/mutations/admission.yaml, Asked: the counters it asks the answers of, if any;
    /// an empty list measures what a call that asks will carry.
    pub asked: Option<Vec<Json<'a>>>,
    pub records: Vec<Json<'a>>,
    /// docs/spec/fields/log.yaml, Hold: the counter of the record its call goes first and the
    /// backlog its last `held` answer named, which its resend's backlog must fall below.
    pub waited: Option<(u64, u64)>,
}

impl<'a> Batch<'a> {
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
        if let Some(from) = self.from {
            request.push(("from", Json::Owned(count(from))));
        }
        if let Some(held) = self.held {
            request.push(("held", held.json()));
        }
        request.push(("kind", Json::Text("batch")));
        if let Some(low) = self.low {
            request.push(("low", Json::Owned(count(low))));
        }
        if let Some(partition) = self.partition {
            request.push(("partition", Json::Text(partition)));
        }
        request.extend([
            ("records", Json::List(self.records)),
            ("replicaId", Json::Text(self.replica.as_str())),
        ]);
        if self.root != self.replica {
            request.push(("replicaRoot", Json::Text(self.root.as_str())));
        }
        if !self.retired.is_empty() {
            request.push((
                "retired",
                Json::List(
                    self.retired
                        .iter()
                        .map(|retired| Json::Owned(Value::String(value::Hex::encode(retired))))
                        .collect(),
                ),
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

/// docs/spec/sync/push.yaml, Answered: one row a record wrote as its device holds it, `None` for
/// a deletion, with the id the deployment names it by, the store's plain hash of it and its
/// digest, the row's fingerprint by that id and hash.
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

    /// Names the row by `key`, the id the call names it by, once its values are bound, its print
    /// under `sip`, its record's key, by `place`, its place among the record's inserts where the
    /// record inserted it.
    pub fn bind(&mut self, key: String, place: Option<usize>, sip: &value::Sip) {
        let row = match &self.value {
            Some(Value::Object(row)) => Some(row),
            _ => None,
        };
        self.plain = storage::AuthoritativeRow::plain(row, &[]);
        self.print = storage::Fingerprint::wrote(sip, &key, place, row).print;
        self.key = key;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertRef {
    pub table: String,
    /// The id the device minted for the row: its lineage id, which an id inside a collaborative
    /// value names it by until and after the deployment inserts it.
    pub local_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RevisionCheckpoint {
    pub ordinal: usize,
    /// docs/spec/mutations/nested.yaml, Framed
    pub frame: Vec<storage::push::Call>,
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

    /// The `ordinal`th checkpoint the store queued, its revision as Convex JSON.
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

/// docs/spec/mutations/nested.yaml, Framed: each call of the path, outermost first.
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

    /// The code's text (`packages/embedded/src/contract/codes.ts`), a refusal's cause where the
    /// deployment's answer carries no reason of its own, as a bare `reclaimed` answer does.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Rejected => value::Codes::EMBEDDED_REJECTED,
            Self::Inadmissible(_) => value::Codes::EMBEDDED_INADMISSIBLE,
            Self::Reclaimed => value::Codes::EMBEDDED_REPLAY_RECLAIMED,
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

/// docs/spec/sync/push.yaml, Answered: one row a record's run wrote, as its answer names it.
#[derive(Debug, Clone, PartialEq)]
pub enum AuthoritativeChange {
    /// The row as the deployment holds it, `None` for a deletion.
    Whole {
        table: String,
        row_id: String,
        fields: Option<value::Shared>,
    },
    /// The record's row `at` as its device holds it, with the values the row holds of its
    /// collaborative fields.
    Same {
        at: usize,
        fields: Option<value::Shared>,
    },
}

/// Longest rejection reason accepted from the deployment; the rest is dropped on decode.
pub(crate) const PUSH_REASON_MAX: usize = storage::WIRE_REASON_CHARS;

/// A batch call's answer, decoded: its records' answers, its room, and the chunks of each held
/// field it folded in its write, by wire reference, undecoded until the held driver names them.
pub(crate) struct Batched {
    pub(crate) answers: Vec<RecordAnswer>,
    pub(crate) room: usize,
    pub(crate) landed: Vec<(String, value::Shared)>,
    pub(crate) trace: Hosted,
}

/// docs/spec/sync/status.yaml, Hosted: what a push call's transaction spent, as the deployment
/// measured it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hosted {
    /// Each segment of the call and the milliseconds it took on the deployment's timer.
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

/// One record's answer, decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordAnswer {
    pub outcome: Answer,
    pub ready_through: i64,
    pub clock: Option<u64>,
    /// The deployment's bounded explanation of a refusal. Diagnostic only: it is reported on the
    /// tick and never persisted, and the durable disposition stays the closed code.
    pub reason: Option<String>,
    /// A rejection's `ConvexError` data, kept on the mutation's receipt as its error's `data`.
    pub data: Option<std::sync::Arc<Value>>,
    pub inserts: Vec<SettledInsert>,
    pub schedules: Vec<SettledSchedule>,
    pub uploads: Vec<SettledUpload>,
    pub revisions: std::sync::Arc<[storage::RemoteRevisionMap]>,
    /// The rows the deployment's run of the record wrote, as it left them, but those `same` names.
    pub authoritative: Vec<AuthoritativeChange>,
    /// docs/spec/sync/push.yaml, Answered: the places of the rows the run left as their digests
    /// name them, holding no collaborative value, as ascending ranges of the record's rows.
    pub same: Vec<std::ops::Range<usize>>,
    /// docs/spec/fields/log.yaml, Stamped
    pub stamp: Option<u64>,
    /// docs/spec/fields/log.yaml, Answered: the fields whose rows the record's push refused.
    pub refused: Vec<String>,
    /// The verdict of each held field the record wrote, in the record's order
    /// (`arch/writers/wcutover-wire.md`, Push, the answer).
    pub held: Vec<crate::held::Verdict>,
    /// docs/spec/fields/log.yaml, Hold: a `held` record's row and bound.
    pub wait: Option<Wait>,
}

/// docs/spec/fields/log.yaml, Hold, Owed: the row a `held` record waits on, the key `(ts, seq)`
/// of its log's last row on the call's snapshot, and the backlog the call counted.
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

impl RecordAnswer {
    /// A batch call's answers, one per record of `sent` it ran, in order, the room its transaction
    /// held past them (docs/spec/sync/push.yaml, Carried), and the chunks of each held field it
    /// folded in its write, by the field's wire reference (docs/spec/fields/log.yaml, Hold).
    /// Each is read off the answer's encoding, and what a record keeps of it names its part.
    pub(crate) fn decode_batch<'a>(
        answer: &Returned,
        sent: impl ExactSizeIterator<Item = &'a PushEnvelope>,
    ) -> RemoteResult<Batched> {
        let shared = answer.shared();
        let batch = Spans::exact(
            shared.bytes(),
            "batch answer",
            &["answers", "room", "chunks", "trace"],
        )?;
        let room = batch.index("room")?;
        let trace = Hosted::decode(batch.required("trace")?)?;
        let answers = batch.array("answers")?;
        if answers.len() > sent.len() {
            return Err(RemoteError::protocol(
                "embedded:push answered more records than its batch carried",
            ));
        }
        let answers = answers
            .zip(sent)
            .map(|(answer, record)| Self::decode(shared, answer, record))
            .collect::<RemoteResult<_>>()?;
        let mut landed = Vec::new();
        for each in batch.paged("chunks")? {
            let each = Spans::exact(each, "landed chunks", &["field", "chunks"])?;
            landed.push((
                each.string("field")?,
                part(shared, each.required("chunks")?)?,
            ));
        }
        Ok(Batched {
            answers,
            room,
            landed,
            trace,
        })
    }

    /// `record`'s answer (docs/spec/sync/push.yaml, Answered), `bytes` a part of `shared`: a
    /// `readyThrough` it leaves absent is the record's own counter, and each insert it names, by
    /// its place, the table of `record`'s insert there.
    fn decode(shared: &value::Shared, bytes: &[u8], record: &PushEnvelope) -> RemoteResult<Self> {
        let wire = Spans::exact(
            bytes,
            "record answer",
            &[
                "outcome",
                "readyThrough",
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
        let error = wire
            .present("error")
            .map(|error| {
                let error = Spans::exact(
                    error,
                    "record refusal",
                    &["code", "reason", "refusal", "data"],
                )?;
                let data = error
                    .present("data")
                    .map(|data| Value::decode(data).map_err(|_| error.invalid("data", "a value")))
                    .transpose()?;
                Ok::<_, RemoteError>((
                    error.string("code")?,
                    error.present_string("reason")?,
                    error.present_string("refusal")?,
                    data,
                ))
            })
            .transpose()?;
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
            (outcome @ ("rejected" | "limitExceeded"), Some((code, reason, refusal, data))) => {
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

    /// docs/spec/fields/merge.yaml, Answered: an answer names a field only to refuse its row.
    fn refused_fields(items: Vec<&[u8]>) -> RemoteResult<Vec<String>> {
        each(items, |answered| {
            Spans::exact(answered, "answered field", &["field"])?.string("field")
        })
    }

    /// A refused record's code: a handler's rejection keeps the `ConvexError` data it threw,
    /// unless the receipt could not hold it, and a run past a Convex limit is inadmissible.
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
                    // A receipt holds what the deployment's ledger holds; data past that bound is
                    // refused as the deployment refuses it, keeping no data.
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

    /// docs/spec/sync/push.yaml, Answered: each list the run made nothing in is absent, and the
    /// inserts name the hosted id each of `record`'s inserts took by its place, `null` for one the
    /// run made no row for.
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
    /// The rows the answer names: those it carries and those its `same` ranges name.
    #[must_use]
    pub fn rows(&self) -> usize {
        self.authoritative.len() + self.same.iter().map(ExactSizeIterator::len).sum::<usize>()
    }
}

/// docs/spec/sync/push.yaml, Answered: `runs`, how many of the record's `rows` places to pass and
/// then how many to take, alternately, as the ascending ranges they take, each taking one or more
/// and none past the record's rows.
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

/// docs/spec/sync/push.yaml, Answered: a place names one row of an answer, so no entry names one
/// another entry or a `same` range names too.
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
        row.only(&["table", "rowId", "fields"])?;
        Ok(Self::Whole {
            table: row.string("table")?,
            row_id: row.string("rowId")?,
            fields,
        })
    }
}

/// The part `bytes` of the answer `shared` holds, sharing its buffer.
fn part(shared: &value::Shared, bytes: &[u8]) -> RemoteResult<value::Shared> {
    shared
        .part(bytes)
        .ok_or_else(|| RemoteError::protocol("an answer's part lies outside it"))
}

/// Every item of a wire array, each decoded by `decode`.
fn each<'a, T>(
    items: impl IntoIterator<Item = &'a [u8]>,
    decode: impl FnMut(&'a [u8]) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.into_iter().map(decode).collect()
}

/// One held field's verdict, at its field's place in the record's held fields:
/// `{ verdict, correction?, code? }`; `replaced` with no correction is a record retracted
/// (docs/spec/fields/log.yaml, Prepared).
fn held_verdict(bytes: &[u8]) -> RemoteResult<crate::held::Verdict> {
    let entry = Spans::exact(bytes, "held verdict", &["verdict", "correction", "code"])?;
    Ok(match entry.word("verdict")? {
        "applied" => crate::held::Verdict::Applied,
        "replaced" if entry.present("correction").is_none() => crate::held::Verdict::Retracted,
        "replaced" => {
            let bytes = entry.bytes("correction")?;
            // Checked, not kept: the chunks the answer carries hold the correction, and the tie a
            // row derives for its own places reads no byte of it.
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
                "embedded:push held verdict is none of applied, replaced, refused",
            ));
        }
    })
}
