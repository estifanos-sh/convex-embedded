//! `fold [dir]`: the device's field log against a deployment played in process
//! (docs/spec/fields/log.yaml, Flipped; docs/spec/fields/merge.yaml, Pending, Ready, Carried).
//!
//! - `flipped`: `n` writes answered merged that the log later refuses: each keeps a revision.
//! - `refused`: `n` writes the push's answer refuses: each keeps a revision.
//! - `written`: a record's run writes at head a field the record carried no row of, below a row
//!   the device has written since, arriving by the answer, the feed, or across a reopen.
//! - `offline`: `k` records written offline to one field past 8,192, every one settled.
//! - `beside`: another writer's rows fed while the device holds `k` records written offline.
//! - `killed`: a store closed between the answer and the log's: the wait outlives it.
//! - `ordered`: an own row answered merged or at head and another writer's row on it, the log's
//!   copies after the answer, before it, or before it across a reopen.
//! - `known`: own rows run at head on a row the device has not seen, a carried row on the first,
//!   the log whole or split around the second answer.
//! - `unheld`: a refused own row another writer's row names.
//! - `wedged`: a refused row's dependents held out across a reopen.
//! - `behind`: an own row held behind a later own row refused, and one typed on it, across a reopen.
//! - `replayed`: an own row answered at head in place, naming another writer's row filed after it,
//!   below an own row typed on it or beside it: a reopened fold renders what the device showed.
//! - `unlanded`: a row's field typed into before its log lands, before and after the landing, on
//!   the log as the grant reaches it, on a seed a later bound reads past, and on no log that holds
//!   the value (docs/spec/fields/log.yaml, Unlanded).

#![expect(
    clippy::use_debug,
    clippy::too_many_lines,
    reason = "a harness: its failures name what they saw, its gates read in order"
)]
use std::path::Path;
use std::process::ExitCode;

use sequence::fold::{Fold, Frontier, Row};
use sequence::{Kind, Writer};
use storage::{
    AuthoritativeRow, ColumnDef, Cursor, EmbeddedStore, FieldAnswer, IndexDef, Membership,
    MergeFieldDef, MergeFieldKind, Refusal, Rejection, RemoteIdMapping, RemoteMember,
    RemotePageWrite, RemoteRowTarget, RemoteSettlementOutcome, RemoteSettlementWrite,
    RetainedRevision, RunEffects, RunFinish, RunPush, RunRoom, RunStart, RunWrite, SettledRows,
    StorageError, StoreSchema, TableDef, TablePlacement, Tail, TailRow, Value,
};
use value::Object;

use super::store::convex_id;
use crate::HEAP;
use crate::fixture::fresh;

pub(super) const NOTES: &str = "notes";
pub(super) const BODY: &str = "body";
pub(super) const KINDS: &str = "kinds";
const OUTLINES: &str = "outlines";
const OUTLINE: &str = "outline";
const NOTE: &str = "note";
pub(super) const PAGES: &str = "pages";
pub(super) const DOC: &str = "doc";
const CARDS: &str = "cards";
const SUMMARY: &str = "summary";
const TITLE: &str = "title";
const REVISIONS: &str = "__e_revisions";

const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
};

type Failed = StorageError;

fn invariant(said: String) -> Failed {
    StorageError::Unsatisfiable(said)
}

pub(super) fn schema() -> StoreSchema {
    let table = |name: &str, merge_fields| {
        std::sync::Arc::new(TableDef {
            name: name.to_owned(),
            placement: TablePlacement::Replicated,
            columns: Vec::new(),
            merge_fields,
            document: None,
            indexes: Vec::new(),
            search_indexes: Vec::new(),
        })
    };
    let text = |field: &str, optional| MergeFieldDef {
        field: field.to_owned(),
        kind: MergeFieldKind::Text,
        optional,
        validator: None,
        shape: None,
        member: None,
    };
    let typed = |kind: &str, optional| {
        Value::Object(Object::from([
            (
                "fieldType".to_owned(),
                Value::Object(Object::from([(
                    "type".to_owned(),
                    Value::String(kind.to_owned()),
                )])),
            ),
            ("optional".to_owned(), Value::Boolean(optional)),
        ]))
    };
    let card = Value::Object(Object::from([
        ("type".to_owned(), Value::String("object".to_owned())),
        (
            "value".to_owned(),
            Value::Object(Object::from([
                ("n".to_owned(), typed("number", false)),
                (TITLE.to_owned(), typed("string", false)),
                (SUMMARY.to_owned(), typed("string", true)),
            ])),
        ),
    ]));
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            std::sync::Arc::new(TableDef {
                name: CARDS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: vec![text(TITLE, false), text(SUMMARY, true)],
                document: Some(storage::json::text(&card)),
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
            table(
                NOTES,
                vec![MergeFieldDef {
                    field: BODY.to_owned(),
                    kind: MergeFieldKind::Text,
                    optional: true,
                    validator: None,
                    shape: None,
                    member: None,
                }],
            ),
            table(PAGES, vec![text(DOC, false)]),
            table(KINDS, super::fielded::kinds()),
            table(
                OUTLINES,
                vec![
                    text(NOTE, true),
                    MergeFieldDef {
                        field: OUTLINE.to_owned(),
                        kind: MergeFieldKind::Tree,
                        optional: true,
                        validator: None,
                        shape: Some(value::Encoded::from(&Value::Object(Object::from([
                            ("kind".to_owned(), Value::String("tree".to_owned())),
                            (
                                "item".to_owned(),
                                Value::Object(Object::from([(
                                    "kind".to_owned(),
                                    Value::String("map".to_owned()),
                                )])),
                            ),
                        ])))),
                        member: None,
                    },
                ],
            ),
            std::sync::Arc::new(TableDef {
                name: REVISIONS.to_owned(),
                placement: TablePlacement::Replicated,
                columns: vec![ColumnDef {
                    name: "revId".to_owned(),
                    field: Some("revId".to_owned()),
                }],
                merge_fields: Vec::new(),
                document: None,
                indexes: vec![IndexDef {
                    name: "by_revid".to_owned(),
                    fields: vec!["revId".to_owned()],
                    columns: None,
                }],
                search_indexes: Vec::new(),
            }),
        ],
    }
}

/// One queued record as the deployment read it.
pub(super) struct Sent {
    mutation: String,
    seq: i64,
    pub(super) row: Option<Row>,
}

pub(super) struct Device {
    pub(super) store: EmbeddedStore,
    pub(super) path: String,
    table: &'static str,
    field: &'static str,
    id: String,
    cursor: i64,
    made: usize,
    previous: Option<(i64, String)>,
}

impl Device {
    pub(super) fn open(dir: &Path, label: &str) -> Result<Self, Failed> {
        Self::open_on(dir, label, NOTES, BODY)
    }

    pub(super) fn open_on(
        dir: &Path,
        label: &str,
        table: &'static str,
        field: &'static str,
    ) -> Result<Self, Failed> {
        let path = fresh(dir, label);
        let store = Self::store(&path)?;
        store.migration().prepare(&schema())?;
        let id = convex_id(1);
        Self::held(&store, table, &id, "s")?;
        Ok(Self {
            store,
            path,
            table,
            field,
            id,
            cursor: 0,
            made: 0,
            previous: None,
        })
    }

    fn held(
        store: &EmbeddedStore,
        table: &str,
        id: &str,
        subscription: &str,
    ) -> Result<(), Failed> {
        let mut row = Object::new();
        row.insert("_id", Value::String(id.to_owned()));
        row.insert("_creationTime", Value::Float64(1.0));
        row.insert(TITLE, Value::Float64(0.0));
        store.remote().page().write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: subscription.to_owned(),
            members: Membership::Whole(vec![RemoteMember {
                table: table.to_owned(),
                server_document_id: id.to_owned(),
            }]),
            projections: vec![AuthoritativeRow {
                table: table.to_owned(),
                local_document_id: None,
                server_document_id: id.to_owned(),
                plain_hash: "0".repeat(64),
                row: Some(Value::Object(row)),
                logical_clock: Some(1),
                received_time: 1,
            }],
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
        })?;
        Ok(())
    }

    pub(super) fn beside(&mut self, nth: usize) -> Result<(), Failed> {
        let id = convex_id(nth + 1);
        Self::held(&self.store, self.table, &id, &format!("s{nth}"))?;
        self.id = id;
        Ok(())
    }

    fn store(path: &str) -> Result<EmbeddedStore, Failed> {
        let inputs = crate::fixture::inputs::Inputs::open(path)?;
        EmbeddedStore::open(path, "selector", "identity", inputs.entropy, inputs.now)
    }

    pub(super) fn reopen(self) -> Result<Self, Failed> {
        let Self {
            store,
            path,
            table,
            field,
            id,
            cursor,
            made,
            previous,
        } = self;
        drop(store);
        let store = Self::store(&path)?;
        store.migration().prepare(&schema())?;
        Ok(Self {
            store,
            path,
            table,
            field,
            id,
            cursor,
            made,
            previous,
        })
    }

    pub(super) fn id(&self) -> &str {
        &self.id
    }

    pub(super) fn select(&mut self, id: &str) {
        id.clone_into(&mut self.id);
    }

    pub(super) fn place(&self) -> (String, String, String) {
        (
            self.table.to_owned(),
            self.id.clone(),
            self.field.to_owned(),
        )
    }

    /// One queued mutation that writes `body`, or the title beside it.
    pub(super) fn write(&mut self, body: Option<&str>) -> Result<Sent, Failed> {
        let mut patch = Object::new();
        match body {
            Some(body) => patch.insert(BODY, Value::String(body.to_owned())),
            None => patch.insert(TITLE, Value::Float64(1.0)),
        };
        self.put(patch)
    }

    pub(super) fn put(&mut self, patch: Object) -> Result<Sent, Failed> {
        let write = RunWrite::Patch {
            table: self.table.to_owned(),
            id: self.id.clone(),
            unset: Vec::new(),
            time: None,
            root: true,
        };
        self.run(&write, patch, None)
    }

    /// A patch whose call names it as its argument and the landing its client was handed
    /// (docs/spec/fields/base.yaml, Device).
    pub(super) fn handed(&mut self, patch: Object, handed: u64) -> Result<Sent, Failed> {
        let write = RunWrite::Patch {
            table: self.table.to_owned(),
            id: self.id.clone(),
            unset: Vec::new(),
            time: None,
            root: true,
        };
        self.run(&write, patch, Some(handed))
    }

    /// Inserts a row under the minted id `id`, which the device's writes then name.
    pub(super) fn insert(&mut self, id: String, row: Object) -> Result<Sent, Failed> {
        let write = RunWrite::Insert {
            table: self.table.to_owned(),
            id: id.clone(),
            root: true,
        };
        self.id = id;
        self.run(&write, row, None)
    }

    fn run(
        &mut self,
        write: &RunWrite,
        patch: Object,
        handed: Option<u64>,
    ) -> Result<Sent, Failed> {
        self.made += 1;
        let mutation = format!("m{}", self.made);
        let args = handed.map_or_else(Object::new, |_| patch.clone());
        self.store.run().start(RunStart {
            device: false,
            args: Some(Value::Object(args)),
            call: None,
            push: Some(RunPush {
                mutation_id: mutation.clone(),
                function: "notes:put".to_owned(),
                id_paths: Vec::new(),
                schema_hash: "0".repeat(64),
                module_graph_hash: "0".repeat(64),
                handed,
                declared: Vec::new(),
            }),
        })?;
        self.store
            .run()
            .write(write, ROOM, &Value::Object(patch).encode())?;
        self.store.run().finish(RunFinish::Returned {
            result: None,
            commit_ts: false,
            effects: RunEffects::default(),
            changes: false,
        })?;
        let previous = self
            .previous
            .as_ref()
            .map(|(seq, mutation)| (*seq, mutation.as_str()));
        let Some(queued) = self.store.remote().envelope().after(previous)? else {
            return Err(invariant(format!("{mutation} is not queued")));
        };
        let push = queued.push;
        self.previous = Some((push.commit_seq, push.mutation_id.clone()));
        let row = push
            .fields
            .iter()
            .find(|field| field.field == self.field)
            .map(|field| Row::decode(&field.row))
            .transpose()
            .map_err(|_| invariant(format!("{mutation}'s row does not decode")))?;
        Ok(Sent {
            mutation,
            seq: push.commit_seq,
            row,
        })
    }

    fn answer(&self, sent: &Sent, rows: SettledRows) -> Result<(), Failed> {
        self.store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: sent.mutation.clone(),
                expected_commit_seq: sent.seq,
                now_ms: 1,
                outcome: RemoteSettlementOutcome::Applied {
                    ids: Vec::new(),
                    dropped: Vec::new(),
                    schedules: Vec::new(),
                    projections: Vec::new(),
                    revisions: std::sync::Arc::from(Vec::new()),
                    committed_at: Some(1),
                },
                rows: Some(rows),
                observed: None,
            })?;
        Ok(())
    }

    /// Answers the insert `sent` merged, naming the hosted id `hosted` its row is filed under next,
    /// with the revisions it kept.
    fn hosted(
        &mut self,
        sent: &Sent,
        hosted: String,
        archives: bool,
    ) -> Result<Vec<RetainedRevision>, Failed> {
        let settled = self
            .store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: sent.mutation.clone(),
                expected_commit_seq: sent.seq,
                now_ms: 1,
                outcome: RemoteSettlementOutcome::Applied {
                    ids: vec![RemoteIdMapping {
                        table: self.table.to_owned(),
                        server_document_id: hosted.clone(),
                        local_document_id: self.id.clone(),
                    }],
                    dropped: Vec::new(),
                    schedules: Vec::new(),
                    projections: Vec::new(),
                    revisions: std::sync::Arc::from(Vec::new()),
                    committed_at: Some(1),
                },
                rows: Some(SettledRows::Stamped {
                    stamp: 1,
                    named: Vec::new(),
                    archives,
                }),
                observed: None,
            })?;
        self.id = hosted;
        Ok(settled.projection.reroots)
    }

    pub(super) fn merged(&self, sent: &Sent) -> Result<(), Failed> {
        self.answer(
            sent,
            SettledRows::Stamped {
                stamp: 1,
                named: Vec::new(),
                archives: false,
            },
        )
    }

    fn reference(&self) -> String {
        storage::reference(self.table, &self.id, self.field)
    }

    /// docs/spec/mutations/revisions.yaml, Origin
    pub(super) fn rejected(&self, sent: &Sent) -> Result<(), Failed> {
        self.refused(sent, false)
    }

    /// docs/spec/sync/reclaim.yaml, Reclaimed
    pub(super) fn reclaimed(&self, sent: &Sent) -> Result<(), Failed> {
        self.refused(sent, true)
    }

    fn refused(&self, sent: &Sent, reclaimed: bool) -> Result<(), Failed> {
        self.store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: sent.mutation.clone(),
                expected_commit_seq: sent.seq,
                now_ms: 1,
                outcome: RemoteSettlementOutcome::Rejected {
                    rejection: Rejection::Inadmissible(Refusal::LimitExceeded),
                    schedules: Vec::new(),
                    targets: vec![RemoteRowTarget {
                        table: self.table.to_owned(),
                        local_document_id: self.id.clone(),
                        retain: true,
                    }],
                    projections: Vec::new(),
                },
                rows: Some(SettledRows::Refused {
                    data: None,
                    reclaimed,
                }),
                observed: None,
            })?;
        Ok(())
    }

    /// Answers `sent` naming the field: refusing the row, or with the row its run wrote at head.
    fn named(&self, sent: &Sent, row: Option<&Row>) -> Result<(), Failed> {
        self.answer(
            sent,
            SettledRows::Stamped {
                stamp: 1,
                named: vec![FieldAnswer {
                    field: self.reference(),
                    row: row.map(Row::encode),
                    carried: Vec::new(),
                    spent: Vec::new(),
                }],
                archives: row.is_none(),
            },
        )
    }

    fn carried(&self, sent: &Sent, row: &Row, carried: &[&Row]) -> Result<(), Failed> {
        self.answer(
            sent,
            SettledRows::Stamped {
                stamp: 1,
                named: vec![FieldAnswer {
                    field: self.reference(),
                    row: Some(row.encode()),
                    carried: carried.iter().map(|row| row.encode()).collect(),
                    spent: Vec::new(),
                }],
                archives: false,
            },
        )
    }

    pub(super) fn feed(&mut self, rows: Vec<(&Row, bool)>) -> Result<usize, Failed> {
        Ok(self.page(rows, false)?.len())
    }

    pub(super) fn page(
        &mut self,
        rows: Vec<(&Row, bool)>,
        more: bool,
    ) -> Result<Vec<RetainedRevision>, Failed> {
        self.cursor += 1;
        let tail = Tail {
            rows: rows
                .into_iter()
                .map(|(row, refused)| TailRow {
                    row: row.encode(),
                    refused,
                })
                .collect(),
            cursor: Some(Cursor {
                ts: self.cursor,
                seq: 0,
            }),
            more,
        };
        let (_, _, flipped) = self.store.fields().feed(&self.place(), &tail, None)?;
        Ok(flipped)
    }

    fn revision(&self, rev_id: &str) -> Result<Option<Object>, Failed> {
        let hash = value::Domain::REVISION_ROW.hash(rev_id.as_bytes());
        let mut bits = [0; 16];
        bits.copy_from_slice(&hash[..16]);
        let id = value::Minted {
            table: REVISIONS,
            bits,
        }
        .text();
        let Some(Value::Object(mut row)) = self.store.doc().image(REVISIONS, &id)? else {
            return Ok(None);
        };
        if let Some(Value::Bytes(bytes)) = row.get("value") {
            let value = Value::decode(bytes).map_err(|refusal| invariant(refusal.to_string()))?;
            row.insert("value".to_owned(), value);
        }
        Ok(Some(row))
    }

    pub(super) fn value(&self) -> Result<Option<Value>, Failed> {
        let Some(Value::Object(row)) = self.store.doc().image(self.table, &self.id)? else {
            return Err(invariant("the row is gone".to_owned()));
        };
        Ok(row.get(self.field).cloned())
    }

    pub(super) fn body(&self) -> Result<Option<String>, Failed> {
        let Some(Value::Object(row)) = self.store.doc().image(self.table, &self.id)? else {
            return Err(invariant("the note is gone".to_owned()));
        };
        Ok(match row.get(self.field) {
            Some(Value::String(body)) => Some(body.clone()),
            _ => None,
        })
    }

    fn revisions(&self) -> Result<u64, Failed> {
        Ok(self
            .store
            .doc()
            .count()
            .read(REVISIONS)?
            .try_into()
            .unwrap_or(0))
    }
}

pub(super) fn stamped(row: &Row, stamp: u64) -> Row {
    Row {
        writer: row.writer,
        counter: row.counter,
        stamp,
        frontier: row.frontier.clone(),
        ops: row.ops.clone(),
    }
}

fn typed(at: usize) -> String {
    "x".repeat(at + 1)
}

/// docs/spec/fields/log.yaml, Flipped: what `n` writes the log refuses after their answers said
/// merged leave, and what each costs: the writes that vanish, the revisions no tick shows, and the
/// allocations a flip takes.
fn flipped(dir: &Path, n: usize) -> Result<(u64, u64, u64), Failed> {
    let mut device = Device::open(dir, &format!("fold-flipped-{n}"))?;
    let mut sent = Vec::with_capacity(n);
    for at in 0..n {
        sent.push(device.write(Some(&typed(at)))?);
    }
    for record in &sent {
        device.merged(record)?;
    }
    let rows: Vec<Row> = sent
        .iter()
        .filter_map(|record| record.row.clone())
        .collect();
    let (usage, fed) = HEAP.measure(|| {
        let mut shown = 0;
        for row in &rows {
            shown += device.feed(vec![(row, true)])?;
        }
        Ok::<_, Failed>(shown)
    });
    let shown = fed?;
    let flips = device.store.fields().flipped();
    let kept = device.revisions()?;
    let body = device.body()?;
    if !matches!(body.as_deref(), None | Some("")) {
        return Err(invariant(format!(
            "after every row was refused the body holds {} bytes",
            body.map_or_default(|body| body.len())
        )));
    }
    let device = device.reopen()?;
    let reopened = device.body()?;
    if !matches!(reopened.as_deref(), None | Some("")) {
        return Err(invariant("a reopen brought a refused row back".to_owned()));
    }
    println!("flipped {n}: {flips} flips, {kept} revisions, {shown} handed the tick");
    let count = u64::try_from(n).unwrap_or(u64::MAX);
    let hidden = count.saturating_sub(u64::try_from(shown).unwrap_or(0));
    Ok((
        count.saturating_sub(kept),
        hidden,
        usage.blocks / count.max(1),
    ))
}

/// A write its answer refuses: what vanishes.
fn refused(dir: &Path, n: usize) -> Result<u64, Failed> {
    let mut device = Device::open(dir, &format!("fold-refused-{n}"))?;
    let mut sent = Vec::with_capacity(n);
    for at in 0..n {
        sent.push(device.write(Some(&typed(at)))?);
    }
    for record in &sent {
        device.named(record, None)?;
    }
    let body = device.body()?;
    if !matches!(body.as_deref(), None | Some("")) {
        return Err(invariant("a refused row still renders".to_owned()));
    }
    let kept = device.revisions()?;
    println!("refused {n}: {kept} revisions");
    Ok(u64::try_from(n).unwrap_or(u64::MAX).saturating_sub(kept))
}

/// docs/spec/fields/merge.yaml, Replaced
fn wedged(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open(dir, "fold-wedged")?;
    let first = device.write(Some("a"))?;
    let second = device.write(Some("ab"))?;
    let third = device.write(Some("abc"))?;
    device.named(&first, None)?;
    let held = device.body()?;
    device = device.reopen()?;
    let next = match device.write(Some("z")) {
        Ok(next) => next,
        Err(error) => {
            println!("wedged: held {held:?}, then the next keystroke failed: {error}");
            return Ok(false);
        }
    };
    let typed = device.body()?;
    device.named(&second, None)?;
    device.named(&third, None)?;
    device.merged(&next)?;
    let (body, kept) = (device.body()?, device.revisions()?);
    let pass = typed.as_deref() == Some("z") && body.as_deref() == Some("z") && kept == 3;
    println!("wedged: held {held:?}, typed {typed:?}, then {body:?}, {kept} revisions: {pass}");
    Ok(pass)
}

impl Device {}

/// docs/spec/fields/merge.yaml, Replaced, Ready: a reopened fold holds the rows the device held,
/// as it held them, though a head row names a row filed after it.
fn seated(dir: &Path, dependent: bool, seat: Seat) -> Result<(String, String), Failed> {
    let mut device = Device::open(dir, &format!("fold-replayed-{dependent}-{seat:?}"))?;
    let first = device.write(Some("a"))?;
    let Some(own) = first.row.clone() else {
        return Err(invariant("the write carried no row".to_owned()));
    };
    let (other, third) = (Writer([7; sequence::WRITER]), Writer([9; sequence::WRITER]));
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    let theirs = committed(&mut model, (&other, 1), 1, "Q", 1)?;
    device.feed(vec![(&theirs, false)])?;
    let shown = device.body()?.unwrap_or_default();
    let typed = if dependent {
        shown.replacen('a', "ab", 1)
    } else {
        format!("X{shown}")
    };
    device.write(Some(&typed))?;
    let head = if dependent {
        Row {
            writer: own.writer,
            counter: own.counter,
            stamp: 2,
            frontier: Frontier::new(vec![(other, 1)]),
            ops: own.ops,
        }
    } else {
        let mut head = Fold::new(Kind::Text, Fold::TOP);
        head.apply(&theirs).map_err(sequence_error)?;
        committed(&mut head, (&own.writer, own.counter), 1 << 40, "Qh", 2)?
    };
    device.named(&first, Some(&head))?;
    let live = device.body()?.unwrap_or_default();
    match seat {
        Seat::Resident => {}
        Seat::Forgotten => device.store.fields().forget(),
        Seat::Reopened => device = device.reopen()?,
    }
    let later = committed(&mut model, (&third, 1), 1, "ZQ", 3)?;
    device.feed(vec![(&later, false)])?;
    Ok((live, device.body()?.unwrap_or_default()))
}

fn rebuilt(dir: &Path, dependent: bool) -> Result<bool, Failed> {
    let (_, resident) = seated(dir, dependent, Seat::Resident)?;
    let (_, forgotten) = seated(dir, dependent, Seat::Forgotten)?;
    let pass = resident == forgotten;
    println!("rebuilt dependent={dependent}: resident {resident:?}, rebuilt {forgotten:?}: {pass}");
    Ok(pass)
}

fn replayed(dir: &Path, dependent: bool) -> bool {
    let (live, after) = match seated(dir, dependent, Seat::Reopened) {
        Ok(seen) => seen,
        Err(error) => {
            println!("replayed dependent={dependent}: reopened: {error}");
            return false;
        }
    };
    let pass = after.len() == live.len() + 1 && after.replacen('Z', "", 1) == live;
    println!(
        "replayed dependent={dependent}: showed {live:?}, reopened with another row {after:?}: {pass}"
    );
    pass
}

#[derive(Clone, Copy, Debug)]
enum Seat {
    Resident,
    Forgotten,
    Reopened,
}

/// How the deployment's row for a record that carried none reaches the device.
#[derive(Clone, Copy)]
enum Arrives {
    Answer,
    Feed,
    Reopened,
}

/// docs/spec/fields/merge.yaml, Pending, Ready: an own row answered merged or at head, and another
/// writer's row on it, render the deployment's value whichever of answer and log arrives first.
fn ordered(dir: &Path, how: Arrives, head: bool) -> Result<bool, Failed> {
    let label = match how {
        Arrives::Answer => "answer",
        Arrives::Feed => "feed",
        Arrives::Reopened => "reopened",
    };
    let mut device = Device::open(dir, &format!("fold-ordered-{label}-{head}"))?;
    let sent = device.write(Some("a"))?;
    let Some(own) = sent.row.clone() else {
        return Err(invariant("the write carried no row".to_owned()));
    };
    let committed = if head {
        let mut model = Fold::new(Kind::Text, Fold::TOP);
        let ops = model
            .write(
                None,
                (&own.writer, own.counter),
                (&own.writer, 1 << 40),
                &Value::String("Za".to_owned()),
            )
            .map_err(|_| invariant("head".to_owned()))?;
        Row {
            writer: own.writer,
            counter: own.counter,
            stamp: 1,
            frontier: Frontier::new(Vec::new()),
            ops,
        }
    } else {
        stamped(&own, 1)
    };
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    model
        .apply(&committed)
        .map_err(|_| invariant("model own".to_owned()))?;
    let other = Writer([7; sequence::WRITER]);
    let frontier = model.frontier();
    let written = if head { "ZaQ" } else { "aQ" };
    let ops = model
        .write(
            None,
            (&other, 1),
            (&other, 1),
            &Value::String(written.to_owned()),
        )
        .map_err(|_| invariant("the other row".to_owned()))?;
    let theirs = Row {
        writer: other,
        counter: 1,
        stamp: 2,
        frontier,
        ops,
    };
    let answer = |device: &Device| {
        if head {
            device.named(&sent, Some(&committed))
        } else {
            device.merged(&sent)
        }
    };
    let log = vec![(&committed, false), (&theirs, false)];
    let early = match how {
        Arrives::Answer => {
            answer(&device)?;
            None
        }
        Arrives::Feed => {
            device.feed(log.clone())?;
            let early = device.body()?;
            answer(&device)?;
            Some(early)
        }
        Arrives::Reopened => {
            device.feed(log.clone())?;
            let early = device.body()?;
            device = device.reopen()?;
            answer(&device)?;
            Some(early)
        }
    };
    device.feed(log)?;
    let settled = device.body()?;
    let device = device.reopen()?;
    let reopened = device.body()?;
    let want = Some(written);
    let pass = settled.as_deref() == want
        && reopened.as_deref() == want
        && early
            .as_ref()
            .is_none_or(|early| early.as_deref() == Some("a"));
    println!(
        "ordered {label} head={head}: before the answer {early:?}, settled {settled:?}, reopened {reopened:?}, want {written:?}: {pass}"
    );
    Ok(pass)
}

/// A row `model` commits at `stamp`: `writer`'s `counter`, minting from `mint`.
fn committed(
    model: &mut Fold,
    (writer, counter): (&Writer, u64),
    mint: u64,
    text: &str,
    stamp: u64,
) -> Result<Row, Failed> {
    let frontier = model.frontier();
    let ops = model
        .write(
            None,
            (writer, counter),
            (writer, mint),
            &Value::String(text.to_owned()),
        )
        .map_err(sequence_error)?;
    model
        .settle(writer, counter, stamp)
        .map_err(sequence_error)?;
    Ok(Row {
        writer: *writer,
        counter,
        stamp,
        frontier,
        ops,
    })
}

/// docs/spec/fields/merge.yaml, Head, Carried, Replaced: renders what the deployment's fold of the
/// same rows renders.
fn known(dir: &Path, split: bool) -> Result<bool, Failed> {
    let mut device = Device::open(dir, &format!("fold-known-{split}"))?;
    let first = device.write(Some("a"))?;
    let second = device.write(Some("ab"))?;
    let (Some(one), Some(two)) = (first.row.clone(), second.row.clone()) else {
        return Err(invariant("a write carried no row".to_owned()));
    };
    let (other, third) = (Writer([7; sequence::WRITER]), Writer([9; sequence::WRITER]));
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    let theirs = committed(&mut model, (&other, 1), 1, "Q", 1)?;
    let head = committed(&mut model, (&one.writer, one.counter), 1 << 40, "Qa", 2)?;
    let on = committed(&mut model, (&third, 1), 1, "QaR", 3)?;
    let next = committed(
        &mut model,
        (&two.writer, two.counter),
        (1 << 40) + 64,
        "QabR",
        4,
    )?;
    let Value::String(want) = model.value(None).map_err(sequence_error)? else {
        return Err(invariant("the model renders no text".to_owned()));
    };
    let early = device.body()?;
    device.carried(&first, &head, &[])?;
    if split {
        device.feed(vec![(&theirs, false)])?;
        device.carried(&second, &next, &[&on])?;
        device.feed(vec![(&head, false), (&on, false), (&next, false)])?;
    } else {
        device.carried(&second, &next, &[&on])?;
        device.feed(vec![
            (&theirs, false),
            (&head, false),
            (&on, false),
            (&next, false),
        ])?;
    }
    let settled = device.body()?;
    let device = device.reopen()?;
    let reopened = device.body()?;
    let want = Some(want.as_str());
    let pass =
        early.as_deref() == Some("ab") && settled.as_deref() == want && reopened.as_deref() == want;
    println!(
        "known split={split}: before the answers {early:?}, settled {settled:?}, reopened {reopened:?}, want {want:?}: {pass}"
    );
    Ok(pass)
}

/// docs/spec/fields/merge.yaml, Unheld: renders what the deployment's fold of the same rows renders.
fn unheld(dir: &Path, written: &str) -> Result<bool, Failed> {
    let mut device = Device::open(dir, &format!("fold-unheld-{written}"))?;
    let sent = device.write(Some("a"))?;
    let Some(own) = sent.row.clone() else {
        return Err(invariant("the write carried no row".to_owned()));
    };
    let other = Writer([7; sequence::WRITER]);
    let mut seen = Fold::new(Kind::Text, Fold::TOP);
    seen.hold(&own).map_err(sequence_error)?;
    let theirs = committed(&mut seen, (&other, 1), 1, written, 1)?;
    let mut deployment = Fold::new(Kind::Text, Fold::TOP);
    deployment
        .spend(&own.writer, own.counter)
        .map_err(sequence_error)?;
    let refused = deployment.apply(&theirs).is_err();
    if refused {
        deployment.spend(&other, 1).map_err(sequence_error)?;
    }
    let Value::String(want) = deployment.value(None).map_err(sequence_error)? else {
        return Err(invariant("the model renders no text".to_owned()));
    };
    device.named(&sent, None)?;
    device.feed(vec![(&own, true), (&theirs, refused)])?;
    let settled = device.body()?;
    let kept = device.revisions()?;
    let device = device.reopen()?;
    let reopened = device.body()?;
    let shows = |body: &Option<String>| body.as_deref().unwrap_or("") == want;
    let pass = shows(&settled) && shows(&reopened) && kept == 1;
    println!(
        "unheld {written:?}: the other row refused {refused}, settled {settled:?}, reopened {reopened:?}, want {want:?}, {kept} revisions: {pass}"
    );
    Ok(pass)
}

/// docs/spec/fields/log.yaml, Written: the head row files below the device's later row, and the
/// device renders what the deployment's fold of both renders, before and after the log's answer.
fn written(dir: &Path, how: Arrives, later: usize) -> Result<bool, Failed> {
    let label = match how {
        Arrives::Answer => "answer",
        Arrives::Feed => "feed",
        Arrives::Reopened => "reopened",
    };
    let mut device = Device::open(dir, &format!("fold-written-{label}-{later}"))?;
    let first = device.write(Some("a"))?;
    device.merged(&first)?;
    let Some(base) = first.row else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    let base = stamped(&base, 1);
    device.feed(vec![(&base, false)])?;
    let writer: Writer = base.writer;
    let plain = device.write(None)?;
    let dot = base.counter + 1;
    let mut text = "a".to_owned();
    let mut rows = Vec::new();
    let mut sent = Vec::new();
    for at in 0..later {
        text.push(char::from(b'b' + u8::try_from(at % 20).unwrap_or(0)));
        let record = device.write(Some(&text))?;
        let Some(row) = record.row.clone() else {
            return Err(invariant("a later write carried no row".to_owned()));
        };
        rows.push(row);
        sent.push(record);
    }
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    model
        .apply(&base)
        .map_err(|_| invariant("base".to_owned()))?;
    let ops = model
        .write(
            None,
            (&writer, dot),
            (&writer, 1 << 40),
            &Value::String("Za".to_owned()),
        )
        .map_err(|_| invariant("head".to_owned()))?;
    let head = Row {
        writer,
        counter: dot,
        stamp: 2,
        frontier: Frontier::new(vec![(writer, base.counter)]),
        ops,
    };
    model
        .settle(&writer, dot, 2)
        .map_err(|_| invariant("model head".to_owned()))?;
    let mut settled = Vec::with_capacity(rows.len());
    for (at, row) in rows.iter().enumerate() {
        let row = stamped(row, 3 + u64::try_from(at).unwrap_or(0));
        model
            .apply(&row)
            .map_err(|_| invariant("model row".to_owned()))?;
        settled.push(row);
    }
    let Ok(Value::String(expected)) = model.value(None) else {
        return Err(invariant("the model renders no text".to_owned()));
    };
    match how {
        Arrives::Answer => device.named(&plain, Some(&head))?,
        Arrives::Feed => {
            device.feed(vec![(&head, false)])?;
            device.named(&plain, Some(&head))?;
        }
        Arrives::Reopened => {
            device.named(&plain, Some(&head))?;
            device = device.reopen()?;
        }
    }
    let answered = device.body()?;
    for record in &sent {
        device.merged(record)?;
    }
    let mut fed: Vec<(&Row, bool)> = vec![(&head, false)];
    fed.extend(settled.iter().map(|row| (row, false)));
    device.feed(fed)?;
    let settledly = device.body()?;
    let device = device.reopen()?;
    let reopened = device.body()?;
    let want = Some(expected.as_str());
    let pass =
        answered.as_deref() == want && settledly.as_deref() == want && reopened.as_deref() == want;
    println!(
        "written {label} {later}: expected {expected:?}, answered {answered:?}, settled {settledly:?}, reopened {reopened:?}: {pass}"
    );
    Ok(pass)
}

/// docs/spec/fields/log.yaml, Dot: `k` records written offline, all settled by answer and log.
fn offline(dir: &Path, k: usize) -> Result<(u64, u64), Failed> {
    let mut device = Device::open(dir, &format!("fold-offline-{k}"))?;
    let mut sent = Vec::with_capacity(k);
    let mut text = String::with_capacity(k);
    let (written, wrote) = HEAP.measure(|| {
        for _ in 0..k {
            text.push('x');
            match device.write(Some(&text)) {
                Ok(record) => sent.push(record),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    });
    wrote?;
    let (settled, went) = HEAP.measure(|| {
        for (at, record) in sent.iter().enumerate() {
            device.merged(record)?;
            if let Some(row) = &record.row {
                let row = stamped(row, u64::try_from(at).unwrap_or(0) + 1);
                device.feed(vec![(&row, false)])?;
            }
        }
        Ok::<_, Failed>(())
    });
    went?;
    let body = device.body()?;
    if body.as_ref().map(String::len) != Some(k) {
        return Err(invariant(format!(
            "{k} records landed {} bytes",
            body.map_or_default(|body| body.len())
        )));
    }
    let count = u64::try_from(k).unwrap_or(u64::MAX).max(1);
    Ok((written.blocks / count, settled.blocks / count))
}

/// docs/spec/storage/fields/cost.md, Resident: another writer's rows fed in answers of 64 while the
/// device holds `k` records written offline to the field. Answers a fed row's allocations.
fn beside(dir: &Path, k: usize) -> Result<u64, Failed> {
    const FED: usize = 640;
    let mut device = Device::open(dir, &format!("fold-beside-{k}"))?;
    let first = device.write(Some("a"))?;
    device.merged(&first)?;
    let Some(base) = first.row else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    let base = stamped(&base, 1);
    device.feed(vec![(&base, false)])?;
    let mut text = String::from("a");
    for _ in 0..k {
        text.push('x');
        device.write(Some(&text))?;
    }
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    model.apply(&base).map_err(sequence_error)?;
    let mut theirs = String::from("a");
    let mut rows = Vec::with_capacity(FED);
    for at in 0..FED {
        theirs.insert(0, 'y');
        let counter = u64::try_from(at).unwrap_or(0) + 1;
        rows.push(committed(
            &mut model,
            (&other, counter),
            counter - 1,
            &theirs,
            counter + 1,
        )?);
    }
    let (fed, went) = HEAP.measure(|| {
        for answer in rows.chunks(64) {
            device.feed(answer.iter().map(|row| (row, false)).collect())?;
        }
        Ok::<_, Failed>(())
    });
    went?;
    Ok(fed.blocks / u64::try_from(FED).unwrap_or(u64::MAX))
}

/// The store closes between the answer and the log, and between the write and its answer: the
/// flip still keeps a revision, and a settled row still lands.
/// A device holding `body` under a grant, with no log.
pub(super) fn unlanded_device(dir: &Path, label: &str, body: &str) -> Result<Device, Failed> {
    let device = Device::open(dir, label)?;
    let mut row = Object::new();
    row.insert("_id", Value::String(device.id.clone()));
    row.insert("_creationTime", Value::Float64(1.0));
    row.insert(TITLE, Value::Float64(0.0));
    row.insert(BODY, Value::String(body.to_owned()));
    device.store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "s".to_owned(),
        members: Membership::Whole(vec![RemoteMember {
            table: NOTES.to_owned(),
            server_document_id: device.id.clone(),
        }]),
        projections: vec![AuthoritativeRow {
            table: NOTES.to_owned(),
            local_document_id: None,
            server_document_id: device.id.clone(),
            plain_hash: "1".repeat(64),
            row: Some(Value::Object(row)),
            logical_clock: Some(2),
            received_time: 2,
        }],
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 2,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
    })?;
    device.store.fields().grant_all(&[(
        NOTES.to_owned(),
        device.id.clone(),
        BODY.to_owned(),
        "cap".to_owned(),
        5,
    )])?;
    Ok(device)
}

/// The rows the log holds: the seed taking the empty value to `body`, and a row another writer
/// prepends to it.
fn unlanded_log(body: &str) -> Result<(Fold, Row, Row), Failed> {
    let deployment = Writer::deployment();
    let other = Writer::replica(&"b".repeat(32));
    let mut log = Fold::new(Kind::Text, Fold::TOP);
    let empty = log.frontier();
    let ops = log
        .write(
            None,
            (&deployment, 1),
            (&deployment, 1),
            &Value::String(body.to_owned()),
        )
        .map_err(sequence_error)?;
    let seed = Row {
        writer: deployment,
        counter: 1,
        stamp: 1,
        frontier: empty,
        ops,
    };
    log.settle(&deployment, 1, 1).map_err(sequence_error)?;
    let frontier = log.frontier();
    let ops = log
        .write(
            None,
            (&other, 1),
            (&other, 1),
            &Value::String(format!("ZZ{body}")),
        )
        .map_err(sequence_error)?;
    log.settle(&other, 1, 1).map_err(sequence_error)?;
    let prepend = Row {
        writer: other,
        counter: 1,
        stamp: 1,
        frontier,
        ops,
    };
    Ok((log, seed, prepend))
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "taken by `map_err`, which hands the error over"
)]
fn sequence_error(error: sequence::Error) -> Failed {
    invariant(error.to_string())
}

impl Device {
    pub(super) fn fed_under(
        &mut self,
        rows: Vec<&Row>,
        up_to: i64,
    ) -> Result<storage::Fed, Failed> {
        self.cursor += 1;
        let tail = Tail {
            rows: rows
                .into_iter()
                .map(|row| TailRow {
                    row: row.encode(),
                    refused: false,
                })
                .collect(),
            cursor: Some(Cursor {
                ts: self.cursor,
                seq: 0,
            }),
            more: false,
        };
        Ok(self
            .store
            .fields()
            .feed(&self.place(), &tail, Some(up_to))?
            .0)
    }

    /// Every queued record's rows, in order.
    pub(super) fn queued_rows(&self) -> Result<(Vec<Row>, usize), Failed> {
        let mut after = None;
        let mut rows = Vec::new();
        let mut records = 0;
        while let Some(queued) = self.store.remote().envelope().after(
            after
                .as_ref()
                .map(|(seq, mutation): &(i64, String)| (*seq, mutation.as_str())),
        )? {
            records += 1;
            for field in &queued.push.fields {
                rows.push(
                    Row::decode(&field.row).map_err(|_| invariant("a queued row".to_owned()))?,
                );
            }
            after = Some((queued.push.commit_seq, queued.push.mutation_id));
        }
        Ok((rows, records))
    }
}

/// `k` keystrokes before the landing and `after` past it, against a log another writer moved.
/// Answers the allocations of a keystroke and of the landing per keystroke.
fn unlanded(
    dir: &Path,
    k: usize,
    after: usize,
    seeded: bool,
    reopened: bool,
) -> Result<(u64, u64), Failed> {
    let mut device = unlanded_device(
        dir,
        &format!("fold-unlanded-{k}-{seeded}-{reopened}"),
        "base",
    )?;
    let (mut log, seed, prepend) = unlanded_log("base")?;
    let mut shown = "base".to_owned();
    let (typing, typed) = HEAP.measure(|| {
        for _ in 0..k {
            shown.push('x');
            if device.write(Some(&shown))?.row.is_some() {
                return Err(invariant("an unlanded write authored a row".to_owned()));
            }
        }
        Ok::<_, Failed>(())
    });
    typed?;
    if device.body()?.as_deref() != Some(shown.as_str()) {
        return Err(invariant("the keystrokes do not show".to_owned()));
    }
    let count = u64::try_from(k).unwrap_or(u64::MAX).max(1);
    let per = typing.blocks / count;
    if reopened {
        device = device.reopen()?;
    }
    let queued = device
        .store
        .remote()
        .envelope()
        .after(None)?
        .ok_or_else(|| invariant("no record is queued".to_owned()))?;
    if !device.store.fields().landing(&queued.push)? {
        return Err(invariant(
            "a record went before its field landed".to_owned(),
        ));
    }
    let (landed, went) = HEAP.measure(|| {
        if seeded {
            let fed = device.fed_under(Vec::new(), 5)?;
            if !matches!(fed, storage::Fed::Unseeded) {
                return Err(invariant(
                    "a field no log started did not ask a seed".to_owned(),
                ));
            }
            device.store.fields().grant_all(&[(
                NOTES.to_owned(),
                device.id.clone(),
                BODY.to_owned(),
                "fresh".to_owned(),
                9,
            )])?;
            device.fed_under(vec![&seed, &prepend], 9)?;
        } else {
            device.fed_under(vec![&seed], 5)?;
        }
        Ok::<_, Failed>(())
    });
    went?;
    let landing = landed.blocks / count;
    let queued = device
        .store
        .remote()
        .envelope()
        .after(None)?
        .ok_or_else(|| invariant("no record is queued".to_owned()))?;
    if device.store.fields().landing(&queued.push)? {
        return Err(invariant("a landed field's record still waits".to_owned()));
    }
    if seeded {
        shown.insert_str(0, "ZZ");
        if device.body()?.as_deref() != Some(shown.as_str()) {
            return Err(invariant(
                "the landing did not show the log's row".to_owned(),
            ));
        }
    }
    for _ in 0..after {
        shown.push('y');
        if device.write(Some(&shown))?.row.is_none() {
            return Err(invariant("a landed write authored no row".to_owned()));
        }
    }
    let (rows, records) = device.queued_rows()?;
    if rows.len() != k + after || records != k + after {
        return Err(invariant(format!(
            "{records} records hold {} rows of {} writes",
            rows.len(),
            k + after
        )));
    }
    if !seeded {
        device.fed_under(vec![&prepend], 5)?;
    }
    for row in &rows {
        log.apply(row).map_err(sequence_error)?;
    }
    let rendered = match log.value(None).map_err(sequence_error)? {
        Value::String(text) => text,
        other => return Err(invariant(format!("the log renders {}", other.size()))),
    };
    let expected = if seeded {
        shown.clone()
    } else {
        format!("ZZ{shown}")
    };
    let body = device.body()?;
    if rendered != expected || body.as_deref() != Some(expected.as_str()) {
        return Err(invariant(format!(
            "typed {} characters: the log renders {} and the device {}",
            shown.len(),
            rendered,
            body.unwrap_or_default(),
        )));
    }
    Ok((per, landing))
}

/// No log holds the value the writes were made on: they run at head, each kept as a revision,
/// and the device follows no field until it writes again.
fn unreachable_base(dir: &Path, k: usize) -> Result<(u64, u64, u64), Failed> {
    let mut device = unlanded_device(dir, &format!("fold-unreachable-{k}"), "base")?;
    let (_, seed, prepend) = unlanded_log("moved")?;
    let mut shown = "base".to_owned();
    let mut sent = Vec::with_capacity(k);
    for _ in 0..k {
        shown.push('x');
        sent.push(device.write(Some(&shown))?);
    }
    device.fed_under(vec![&seed, &prepend], 5)?;
    let let_go = device.store.fields().let_go();
    let (rows, records) = device.queued_rows()?;
    let body = device.body()?;
    let lost = u64::from(body.as_deref() != Some(shown.as_str()))
        + u64::try_from(k.saturating_sub(records)).unwrap_or(0);
    let carried = u64::try_from(rows.len()).unwrap_or(u64::MAX);
    for one in &sent {
        device.answer(
            one,
            SettledRows::Stamped {
                stamp: 2,
                named: Vec::new(),
                archives: true,
            },
        )?;
    }
    let kept = device.revisions()?;
    Ok((let_go, carried + lost, kept))
}

fn killed(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open(dir, "fold-killed")?;
    let first = device.write(Some("a"))?;
    let second = device.write(Some("ab"))?;
    device = device.reopen()?;
    device.merged(&first)?;
    device.merged(&second)?;
    device = device.reopen()?;
    let (Some(one), Some(two)) = (first.row, second.row) else {
        return Err(invariant("a write carried no row".to_owned()));
    };
    let held = device.body()?;
    device.feed(vec![(&stamped(&one, 1), false)])?;
    device = device.reopen()?;
    device.feed(vec![(&two, true)])?;
    let device = device.reopen()?;
    let (body, kept) = (device.body()?, device.revisions()?);
    let pass = held.as_deref() == Some("ab") && body.as_deref() == Some("a") && kept == 1;
    println!("killed: held {held:?}, then {body:?}, {kept} revisions: {pass}");
    Ok(pass)
}

/// docs/spec/fields/merge.yaml, Ready: a row the log refuses that the device never held is spent,
/// so a later row naming it folds; and the log refusing a row the device filed settled is a typed
/// refusal, never a silent divergence.
fn spent(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open(dir, "fold-spent")?;
    let first = device.write(Some("a"))?;
    device.merged(&first)?;
    let Some(base) = first.row else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    let base = stamped(&base, 1);
    device.feed(vec![(&base, false)])?;
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    model
        .apply(&base)
        .map_err(|_| invariant("base".to_owned()))?;
    let refused = Row {
        writer: other,
        counter: 1,
        stamp: 2,
        frontier: Frontier::new(Vec::new()),
        ops: Vec::new(),
    };
    model
        .spend(&other, 1)
        .map_err(|_| invariant("spend".to_owned()))?;
    let frontier = model.frontier();
    let ops = model
        .write(
            None,
            (&other, 2),
            (&other, 1),
            &Value::String("aQ".to_owned()),
        )
        .map_err(|_| invariant("the later row".to_owned()))?;
    let later = Row {
        writer: other,
        counter: 2,
        stamp: 3,
        frontier,
        ops,
    };
    device.feed(vec![(&refused, true)])?;
    device.feed(vec![(&later, false)])?;
    let body = device.body()?;
    let mut device = device.reopen()?;
    let reopened = device.body()?;
    let rendered = body.as_deref() == Some("aQ") && reopened.as_deref() == Some("aQ");
    let typed = matches!(
        device.feed(vec![(&later, true)]),
        Err(StorageError::Invariant(_))
    );
    println!("spent: {body:?}, reopened {reopened:?}, a settled row refused is typed: {typed}");
    Ok(rendered && typed)
}

/// docs/spec/fields/merge.yaml, Ready
fn parked(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open(dir, "fold-parked")?;
    let first = device.write(Some("a"))?;
    let second = device.write(Some("ab"))?;
    let Some(one) = first.row.clone() else {
        return Err(invariant("the write carried no row".to_owned()));
    };
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    let theirs = committed(&mut model, (&other, 1), 1, "Q", 1)?;
    let head = committed(&mut model, (&one.writer, one.counter), 1 << 40, "Qa", 2)?;
    device.carried(&first, &head, &[&theirs])?;
    device.named(&second, None)?;
    device.feed(vec![(&theirs, false), (&head, false)])?;
    let settled = device.body()?;
    let mut device = device.reopen()?;
    let typed = device.write(Some("Qaz")).and_then(|_| device.body());
    let pass =
        settled.as_deref() == Some("Qa") && matches!(&typed, Ok(Some(body)) if body == "Qaz");
    println!(
        "parked: settled {settled:?}, reopened and typed {typed:?}, want \"Qa\" then \"Qaz\": \
         {pass}"
    );
    Ok(pass)
}

/// docs/spec/fields/merge.yaml, Ready, Replaced: an own row answered merged and held, a later own
/// row refused, and a later own row typed on the first: a reopened fold restores the first behind
/// the spent counter and renders what the device showed.
fn behind(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open(dir, "fold-behind")?;
    let first = device.write(Some("a"))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    let deferred = device.write(Some("ab"))?;
    device.merged(&deferred)?;
    let refused = device.write(Some("abc"))?;
    device.named(&refused, None)?;
    let after = device.body()?;
    device.write(Some("abd"))?;
    let live = device.body()?;
    let mut device = device.reopen()?;
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    model.apply(&base).map_err(sequence_error)?;
    let other = committed(&mut model, (&Writer([9; sequence::WRITER]), 1), 1, "Za", 2)?;
    device.feed(vec![(&other, false)])?;
    let reopened = device.body()?;
    let pass = after.as_deref() == Some("ab")
        && live.as_deref() == Some("abd")
        && reopened.as_deref() == Some("Zabd");
    println!(
        "behind: refused {after:?}, typed {live:?}, reopened with another row {reopened:?}, \
         want \"Zabd\": {pass}"
    );
    Ok(pass)
}

fn chain(levels: usize) -> Value {
    let node = |children| {
        Value::Object(Object::from([(
            "children".to_owned(),
            Value::Array(children),
        )]))
    };
    let mut held = node(Vec::new());
    for _ in 1..levels {
        held = node(vec![held]);
    }
    held
}

fn children(node: &mut Value) -> Result<&mut Vec<Value>, Failed> {
    match node {
        Value::Object(fields) => match fields.get_mut("children") {
            Some(Value::Array(children)) => Ok(children),
            _ => Err(invariant("a node holds no children".to_owned())),
        },
        _ => Err(invariant("a node is no object".to_owned())),
    }
}

fn roots(tree: &mut Value) -> Result<&mut Vec<Value>, Failed> {
    match tree {
        Value::Array(roots) => Ok(roots),
        _ => Err(invariant("a tree is no array".to_owned())),
    }
}

fn under_last(chain: &mut Value, node: Value) -> Result<(), Failed> {
    let held = children(chain)?;
    if let Some(next) = held.first_mut() {
        return under_last(next, node);
    }
    held.push(node);
    Ok(())
}

fn take_last(chain: &mut Value) -> Result<Value, Failed> {
    let held = children(chain)?;
    let Some(next) = held.first_mut() else {
        return Err(invariant(
            "a chain of one node has no last to take".to_owned(),
        ));
    };
    if children(next)?.is_empty() {
        return Ok(held.remove(0));
    }
    take_last(next)
}

fn outline(value: Value) -> Object {
    Object::from([(OUTLINE.to_owned(), value)])
}

fn levels(tree: &Value) -> usize {
    let below = |nodes: &[Value]| {
        nodes
            .iter()
            .map(|node| match node {
                Value::Object(fields) => fields
                    .get("children")
                    .map_or(1, |children| 1 + levels(children)),
                _ => 1,
            })
            .max()
            .unwrap_or(0)
    };
    match tree {
        Value::Array(nodes) => below(nodes),
        _ => 0,
    }
}

fn moved(model: &mut Fold, other: Writer, counter: u64, to_root: bool) -> Result<Row, Failed> {
    let frontier = model.frontier();
    let mut tree = model.value(None).map_err(sequence_error)?;
    let nodes = roots(&mut tree)?;
    if to_root {
        let node = take_last(&mut nodes[0])?;
        nodes.push(node);
    } else {
        let node = nodes.remove(1);
        under_last(&mut nodes[0], node)?;
    }
    let ops = model
        .write(None, (&other, counter), (&other, 1_000 * counter), &tree)
        .map_err(sequence_error)?;
    model
        .settle(&other, counter, counter + 1)
        .map_err(sequence_error)?;
    Ok(Row {
        writer: other,
        counter,
        stamp: counter + 1,
        frontier,
        ops,
    })
}

/// One whole outline `tree` written by `writer` at the head of `model`, settled at `stamp`.
fn authored(
    model: &mut Fold,
    (writer, counter, stamp): (Writer, u64, u64),
    tree: &Value,
) -> Result<Row, Failed> {
    let frontier = model.frontier();
    let ops = model
        .write(None, (&writer, counter), (&writer, 1_000 * counter), tree)
        .map_err(sequence_error)?;
    model
        .settle(&writer, counter, stamp)
        .map_err(sequence_error)?;
    Ok(Row {
        writer,
        counter,
        stamp,
        frontier,
        ops,
    })
}

/// docs/spec/fields/base.yaml, Shown: two other writers, each from the outline a client read,
/// one placing a chain under its second root and one moving that root under the first's chain,
/// leave a fold past Depth that no document shows. The client then writes a whole outline from
/// what it read, a root added, so the document holds its argument, and writes again from what
/// the document shows, that root taken out. Answers how many of the other writers' two edits the
/// deployment's fold lost: the second write's base holds them only if the field claims the
/// document showed them.
pub(super) fn unshown(dir: &Path) -> Result<usize, Failed> {
    const CHAIN: usize = 4;
    const PLACED: usize = 6;
    let mut device = Device::open_on(dir, "fold-unshown", OUTLINES, OUTLINE)?;
    let kind = Kind::Tree(Box::new(Kind::Map(Vec::new())));
    let mut model = Fold::new(kind.clone(), Fold::TOP);
    let mut moving = Fold::new(kind, Fold::TOP);
    let first = device.put(outline(Value::Array(vec![chain(CHAIN), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    moving.apply(&base).map_err(sequence_error)?;
    let read = device.store.fields().landed()?;
    let Some(seen) = device.value()? else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    let mut tree = model.value(None).map_err(sequence_error)?;
    *children(&mut roots(&mut tree)?[1])? = vec![chain(PLACED)];
    let deeper = authored(&mut model, (Writer([7; sequence::WRITER]), 1, 2), &tree)?;
    let mover = moved(&mut moving, Writer([8; sequence::WRITER]), 1, false)?;
    let mover = stamped(&mover, 3);
    model.apply(&mover).map_err(sequence_error)?;
    device.feed(vec![(&deeper, false), (&mover, false)])?;
    let mut added = seen;
    roots(&mut added)?.push(chain(1));
    let one = device.handed(outline(added), read)?;
    let Some(mut next) = device.value()? else {
        return Err(invariant("the write left no outline".to_owned()));
    };
    let shown = roots(&mut next)?.len();
    roots(&mut next)?.pop();
    let read = device.store.fields().landed()?;
    let two = device.handed(outline(next), read)?;
    for (sent, stamp) in [(&one, 4), (&two, 5)] {
        let Some(row) = sent.row.as_ref() else {
            return Err(invariant("a write carried no row".to_owned()));
        };
        model.apply(&stamped(row, stamp)).map_err(sequence_error)?;
    }
    let lost = match model.value(None) {
        Ok(mut tree) => {
            let nodes = roots(&mut tree)?.len();
            usize::from(nodes != 1) + usize::from(levels(&tree) < CHAIN + 1 + PLACED)
        }
        Err(sequence::Error::Limit(_)) => 0,
        Err(error) => return Err(sequence_error(error)),
    };
    println!(
        "based: unshown: the document showed {shown} roots over a fold past Depth; the next write \
         lost {lost} of the other writers' 2 edits"
    );
    Ok(lost)
}

#[derive(Clone, Copy)]
enum Deep {
    Answered,
    Local,
    Settled,
    Rotated,
}

/// docs/spec/fields/log.yaml, Deep
fn deep(dir: &Path, how: Deep) -> Result<bool, Failed> {
    const CHAIN: usize = 4;
    const PLACED: usize = 6;
    let label = match how {
        Deep::Answered => "answered",
        Deep::Local => "local",
        Deep::Settled => "settled",
        Deep::Rotated => "rotated",
    };
    let mut device = Device::open_on(dir, &format!("fold-deep-{label}"), OUTLINES, OUTLINE)?;
    let kind = Kind::Tree(Box::new(Kind::Map(Vec::new())));
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(kind, Fold::TOP);
    let first = device.put(outline(Value::Array(vec![chain(CHAIN), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut mine) = device.value()? else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    *children(&mut roots(&mut mine)?[1])? = vec![chain(PLACED)];
    let sent = device.put(outline(mine))?;
    let Some(own) = sent.row.clone() else {
        return Err(invariant("the write carried no row".to_owned()));
    };
    let written = device.value()?;
    let under = moved(&mut model, other, 1, false)?;
    let want = model.value(None).map_err(sequence_error)?;
    let paged = device.page(vec![(&under, false)], true);
    let between = device.value()?;
    let mut kept = match paged {
        Ok(kept) => kept,
        Err(error) => {
            println!("deep {label}: the first page failed: {error}");
            return Ok(false);
        }
    };
    if matches!(how, Deep::Answered) {
        device.rejected(&sent)?;
    }
    let rendered = device.store.fields().rendered();
    let last = device.page(Vec::new(), false);
    let renders = device.store.fields().rendered() - rendered;
    match last {
        Ok(more) => kept.extend(more),
        Err(error) => {
            println!("deep {label}: the last page failed: {error}");
            return Ok(false);
        }
    }
    let refused = device.value()?;
    let mut pass = between == written && refused.as_ref() == Some(&want);
    let image = |device: &Device,
                 kept: &[RetainedRevision]|
     -> Result<(Option<String>, Option<usize>), Failed> {
        let Some(rev) = kept.first() else {
            return Ok((None, None));
        };
        let row = device.revision(&rev.archived_rev_id)?;
        let code = row.as_ref().and_then(|row| match row.get("code") {
            Some(Value::String(code)) => Some(code.clone()),
            _ => None,
        });
        let nodes = row.as_ref().and_then(|row| match row.get("value") {
            Some(Value::Object(value)) => value.get(OUTLINE).map(levels),
            _ => None,
        });
        Ok((code, nodes))
    };
    let (code, nodes) = image(&device, &kept)?;
    let local = !matches!(how, Deep::Answered);
    if local {
        pass &= kept.len() == 1
            && code.as_deref() == Some("EMBEDDED_INADMISSIBLE")
            && nodes == Some(1 + PLACED);
    }
    let mut settled = None;
    let mut renamed = None;
    match how {
        Deep::Answered => {}
        Deep::Local => device.rejected(&sent)?,
        Deep::Rotated => {
            device.store.replica().rotate()?;
            let to = device.store.fields().writer()?;
            let queued = device.store.remote().envelope().after(None)?;
            let row = queued
                .and_then(|queued| queued.push.fields.first().map(|field| field.row.clone()))
                .map(|row| Row::decode(&row))
                .transpose()
                .map_err(|_| invariant("the moved row does not decode".to_owned()))?;
            renamed = Some(row.is_some_and(|row| Some(row.writer) == to && row.counter == 1));
            device.rejected(&sent)?;
        }
        Deep::Settled => {
            let back = moved(&mut model, other, 2, true)?;
            let landed = stamped(&own, 4);
            model.apply(&landed).map_err(sequence_error)?;
            device.merged(&sent)?;
            device.feed(vec![(&back, false), (&landed, false)])?;
            settled = Some(model.value(None).map_err(sequence_error)?);
        }
    }
    let after = device.value()?;
    let (code_after, nodes_after) = image(&device, &kept)?;
    let revisions = device.revisions()?;
    let device = device.reopen()?;
    let reopened = device.value()?;
    let last = settled.as_ref().unwrap_or(&want);
    let kept_after = u64::from(!matches!(how, Deep::Settled));
    pass &= after.as_ref() == Some(last)
        && reopened.as_ref() == Some(last)
        && revisions == kept_after
        && renamed != Some(false);
    if matches!(how, Deep::Local | Deep::Rotated) {
        pass &= code_after == code && nodes_after == nodes;
    }
    println!(
        "deep {label}: written {} levels, between pages {} levels, refused {} levels \
         (want {}) in {renders} renders, {} revisions ({code:?}, {nodes:?} levels kept, then {code_after:?}, \
         {nodes_after:?}), last {} levels, reopened {} levels (want {}), want {kept_after} revisions \
         after, the queued row moved to the fresh writer {renamed:?}: {pass}",
        written.as_ref().map_or_default(levels),
        between.as_ref().map_or_default(levels),
        refused.as_ref().map_or_default(levels),
        levels(&want),
        revisions,
        after.as_ref().map_or_default(levels),
        reopened.as_ref().map_or_default(levels),
        levels(last),
    );
    Ok(pass)
}

/// docs/spec/fields/log.yaml, Deep: a push answer's render refuses an own row the log then settles.
fn deep_pushed(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open_on(dir, "fold-deep-pushed", OUTLINES, OUTLINE)?;
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(Kind::Tree(Box::new(Kind::Map(Vec::new()))), Fold::TOP);
    let first = device.put(outline(Value::Array(vec![chain(4), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut tree) = device.value()? else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    *children(&mut roots(&mut tree)?[1])? = vec![chain(6)];
    let placed = device.put(outline(tree.clone()))?;
    roots(&mut tree)?.push(chain(1));
    let added = device.put(outline(tree))?;
    let (Some(own), Some(later)) = (placed.row.clone(), added.row.clone()) else {
        return Err(invariant("a write carried no row".to_owned()));
    };
    let under = moved(&mut model, other, 1, false)?;
    device.merged(&placed)?;
    let answered = device.carried(&added, &later, &[&under]);
    let shown = device.value()?;
    let refused = device.revisions()?;
    let back = moved(&mut model, other, 2, true)?;
    let (own, later) = (stamped(&own, 4), stamped(&later, 5));
    model.apply(&own).map_err(sequence_error)?;
    model.apply(&later).map_err(sequence_error)?;
    let want = model.value(None).map_err(sequence_error)?;
    let fed = device.feed(vec![
        (&under, false),
        (&back, false),
        (&own, false),
        (&later, false),
    ]);
    let settled = device.value()?;
    let revisions = device.revisions()?;
    let device = device.reopen()?;
    let reopened = device.value();
    let pass = answered.is_ok()
        && shown.as_ref().map(levels) == Some(5)
        && refused == 1
        && fed.is_ok()
        && settled.as_ref() == Some(&want)
        && revisions == 0
        && matches!(&reopened, Ok(Some(value)) if *value == want);
    println!(
        "deep pushed: answered {}, shown {} levels, {refused} revisions, fed {}, settled {} \
         levels (want {}), {revisions} revisions, reopened {}: {pass}",
        answered.map_or_else(|error| error.to_string(), |()| "ok".to_owned()),
        shown.as_ref().map_or_default(levels),
        fed.map_or_else(|error| error.to_string(), |_| "ok".to_owned()),
        settled.as_ref().map_or_default(levels),
        levels(&want),
        match &reopened {
            Ok(value) => format!("{} levels", value.as_ref().map_or_default(levels)),
            Err(error) => error.to_string(),
        },
    );
    Ok(pass)
}

/// docs/spec/fields/log.yaml, Deep
fn deep_foreign(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open_on(dir, "fold-deep-foreign", OUTLINES, OUTLINE)?;
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(Kind::Tree(Box::new(Kind::Map(Vec::new()))), 0);
    let first = device.put(outline(Value::Array(vec![chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut tree) = device.value()? else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    roots(&mut tree)?.push(chain(1));
    let sent = device.put(outline(tree))?;
    let Some(own) = sent.row.clone() else {
        return Err(invariant("the write carried no row".to_owned()));
    };
    let written = device.value()?;
    let frontier = model.frontier();
    let mut deep = model.value(None).map_err(sequence_error)?;
    roots(&mut deep)?.push(chain(8));
    let ops = model
        .write(None, (&other, 1), (&other, 1_000), &deep)
        .map_err(sequence_error)?;
    let theirs = Row {
        writer: other,
        counter: 1,
        stamp: 2,
        frontier,
        ops,
    };
    let fed = device.feed(vec![(&theirs, false)]);
    let after = device.value()?;
    let settled = device.named(&sent, Some(&own));
    let answered = device.value()?;
    let revisions = device.revisions()?;
    let pass =
        fed.is_ok() && settled.is_ok() && revisions == 0 && after == written && answered == written;
    println!(
        "deep foreign: fed {}, settled at head {}, {revisions} revisions, the document kept {} \
         then {}: {pass}",
        fed.map_or_else(|error| error.to_string(), |_| "ok".to_owned()),
        settled.map_or_else(|error| error.to_string(), |()| "ok".to_owned()),
        after == written,
        answered == written,
    );
    Ok(pass)
}

/// docs/spec/mutations/revisions.yaml, Kept
fn deep_shared(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open_on(dir, "fold-deep-shared", OUTLINES, OUTLINE)?;
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(Kind::Tree(Box::new(Kind::Map(Vec::new()))), Fold::TOP);
    let first = device.put(outline(Value::Array(vec![chain(4), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut tree) = device.value()? else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    *children(&mut roots(&mut tree)?[1])? = vec![chain(6)];
    let mut patch = outline(tree);
    patch.insert(NOTE, Value::String("n".to_owned()));
    let sent = device.put(patch)?;
    let Some(own) = sent.row.clone() else {
        return Err(invariant("the write carried no row".to_owned()));
    };
    let under = moved(&mut model, other, 1, false)?;
    device.page(vec![(&under, false)], true)?;
    device.page(Vec::new(), false)?;
    let refused = device.revisions()?;
    device.answer(
        &sent,
        SettledRows::Stamped {
            stamp: 1,
            named: Vec::new(),
            archives: true,
        },
    )?;
    let archived = device.revisions()?;
    let back = moved(&mut model, other, 2, true)?;
    let landed = stamped(&own, 4);
    model.apply(&landed).map_err(sequence_error)?;
    let fed = device.feed(vec![(&back, false), (&landed, false)]);
    let kept = device.revisions()?;
    let want = model.value(None).map_err(sequence_error)?;
    let settled = device.value()?;
    let pass = fed.is_ok()
        && refused == 1
        && archived == 1
        && kept == 1
        && settled.as_ref() == Some(&want);
    println!(
        "deep shared: refused {refused} revisions, archived {archived}, fed {}, kept {kept} \
         (want 1), settled {} levels (want {}): {pass}",
        fed.map_or_else(|error| error.to_string(), |_| "ok".to_owned()),
        settled.as_ref().map_or_default(levels),
        levels(&want),
    );
    Ok(pass)
}

/// docs/spec/mutations/revisions.yaml, Kept
fn deep_headed(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open_on(dir, "fold-deep-headed", OUTLINES, OUTLINE)?;
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(Kind::Tree(Box::new(Kind::Map(Vec::new()))), Fold::TOP);
    let first = device.put(outline(Value::Array(vec![chain(4), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut tree) = device.value()? else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    *children(&mut roots(&mut tree)?[1])? = vec![chain(6)];
    let mut patch = outline(tree);
    patch.insert(NOTE, Value::String("n".to_owned()));
    let sent = device.put(patch)?;
    device.answer(
        &sent,
        SettledRows::Stamped {
            stamp: 1,
            named: Vec::new(),
            archives: true,
        },
    )?;
    let note = |device: &Device, rev_id: &str| -> Result<Option<Value>, Failed> {
        Ok(device
            .revision(rev_id)?
            .and_then(|row| match row.get("value") {
                Some(Value::Object(value)) => value.get(NOTE).cloned(),
                _ => None,
            }))
    };
    let mut theirs = Fold::new(Kind::Text, Fold::TOP);
    let typed = committed(&mut theirs, (&other, 1), 1, "x", 1)?;
    let tail = Tail {
        rows: vec![TailRow {
            row: typed.encode(),
            refused: false,
        }],
        cursor: Some(Cursor { ts: 1, seq: 0 }),
        more: false,
    };
    let noted = (OUTLINES.to_owned(), device.id.clone(), NOTE.to_owned());
    device.store.fields().feed(&noted, &tail, None)?;
    let shown = match device.store.doc().image(OUTLINES, &device.id)? {
        Some(Value::Object(row)) => row.get(NOTE).cloned(),
        _ => None,
    };
    let under = moved(&mut model, other, 1, false)?;
    device.page(vec![(&under, false)], true)?;
    let kept = device.page(Vec::new(), false)?;
    let revisions = device.revisions()?;
    let archived = match kept.first() {
        Some(rev) => note(&device, &rev.archived_rev_id)?,
        None => None,
    };
    let want = Value::String("n".to_owned());
    let pass = kept.len() == 1
        && revisions == 1
        && shown.as_ref() != Some(&want)
        && archived.as_ref() == Some(&want);
    println!(
        "deep headed: the note shown {shown:?} when the outline is refused, {} refused, \
         {revisions} revisions, the revision keeps the note {archived:?} (want \"n\"): {pass}",
        kept.len(),
    );
    Ok(pass)
}

/// docs/spec/mutations/revisions.yaml, Denial: the revision an insert's Head answer keeps names the
/// row by the hosted id its settlement files it under.
fn minted(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open_on(dir, "fold-minted", OUTLINES, NOTE)?;
    let mut row = Object::new();
    row.insert(NOTE, Value::String("a".to_owned()));
    let inserted = device.insert(crate::fixture::minted(OUTLINES, 1), row)?;
    let minted = device.id.clone();
    let kept = device.hosted(&inserted, convex_id(2), true)?;
    let revisions = device.revisions()?;
    let named: Vec<_> = kept
        .iter()
        .map(|rev| {
            (
                rev.local_document_id == device.id,
                rev.local_document_id == minted,
            )
        })
        .collect();
    let listed = match kept.first() {
        Some(rev) => {
            device
                .revision(&rev.archived_rev_id)?
                .and_then(|row| match row.get("rowId") {
                    Some(Value::String(id)) => Some(id.clone()),
                    _ => None,
                })
        }
        None => None,
    };
    let pass =
        revisions == 1 && named == [(true, false)] && listed.as_deref() == Some(device.id.as_str());
    println!(
        "minted: the insert's Head answer kept {revisions} revisions, reported naming (hosted, \
         minted) {named:?}, listed under the hosted id {}: {pass}",
        listed.as_deref() == Some(device.id.as_str()),
    );
    Ok(pass)
}

/// docs/spec/sync/reclaim.yaml, Rotate
fn rotated(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open(dir, "fold-rotated")?;
    let first = device.write(Some("abc"))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    model.apply(&base).map_err(sequence_error)?;
    let other = Writer([7; sequence::WRITER]);
    let theirs = committed(&mut model, (&other, 1), 1, "abcZ", 2)?;
    device.write(Some("c"))?;
    let written = device.body()?;
    device.store.replica().rotate()?;
    let queued = device.store.remote().envelope().after(None)?;
    let Some(moved) = queued
        .and_then(|queued| queued.push.fields.first().map(|field| field.row.clone()))
        .map(|row| Row::decode(&row))
        .transpose()
        .map_err(|_| invariant("the moved row does not decode".to_owned()))?
    else {
        return Err(invariant("no record was moved".to_owned()));
    };
    model.apply(&stamped(&moved, 3)).map_err(sequence_error)?;
    let want = match model.value(None).map_err(sequence_error)? {
        Value::String(text) => Some(text),
        _ => None,
    };
    let mut device = device.reopen()?;
    device.feed(vec![(&theirs, false)])?;
    let shown = device.body()?;
    let pass = written.as_deref() == Some("c")
        && want.as_deref() == Some("cZ")
        && shown.as_deref() == Some("cZ");
    println!(
        "rotated: written {written:?}, the moved row names (retired writer, counter) {:?}, \
         reopened with another row {shown:?}, the deployment's fold {want:?}, want \"cZ\": {pass}",
        moved
            .frontier
            .entries()
            .iter()
            .map(|(writer, counter)| (*writer == base.writer, *counter))
            .collect::<Vec<_>>(),
    );
    Ok(pass)
}

/// docs/spec/fields/disclosure.yaml, Manifest: a required field checked by its key.
fn returned(dir: &Path) -> Result<bool, Failed> {
    let device = Device::open_on(dir, "fold-returned", PAGES, DOC)?;
    let id = convex_id(2);
    let mut row = Object::new();
    row.insert("_id", Value::String(id.clone()));
    row.insert("_creationTime", Value::Float64(1.0));
    row.insert(DOC, Value::String("held".to_owned()));
    device.store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "held".to_owned(),
        members: Membership::Whole(vec![RemoteMember {
            table: PAGES.to_owned(),
            server_document_id: id.clone(),
        }]),
        projections: vec![AuthoritativeRow {
            table: PAGES.to_owned(),
            local_document_id: None,
            server_document_id: id.clone(),
            plain_hash: "1".repeat(64),
            row: Some(Value::Object(row)),
            logical_clock: Some(1),
            received_time: 1,
        }],
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
    })?;
    let whole = device.store.doc().returned(PAGES, &[id], &[]);
    let keyed =
        device
            .store
            .doc()
            .returned(PAGES, std::slice::from_ref(&device.id), &[DOC.to_owned()]);
    let pass = whole.is_ok() && matches!(keyed, Err(StorageError::Pending(_)));
    println!(
        "returned: a held field whole {}, a lacking one under its key {}: {pass}",
        whole.map_or_else(|error| error.to_string(), |_| "answered".to_owned()),
        keyed.map_or_else(|error| error.to_string(), |_| "answered".to_owned()),
    );
    Ok(pass)
}

/// docs/spec/fields/log.yaml, Answer
fn unspent(dir: &Path) -> Result<bool, Failed> {
    let mut device = Device::open(dir, "fold-unspent")?;
    let sent = device.write(Some("a"))?;
    let Some(own) = sent.row.clone() else {
        return Err(invariant("the write carried no row".to_owned()));
    };
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(Kind::Text, Fold::TOP);
    model
        .spend(&own.writer, own.counter)
        .map_err(sequence_error)?;
    let ops = model
        .write(
            None,
            (&other, 1),
            (&other, 1),
            &Value::String("Q".to_owned()),
        )
        .map_err(sequence_error)?;
    let theirs = Row {
        writer: other,
        counter: 1,
        stamp: 1,
        frontier: Frontier::new(vec![(own.writer, own.counter)]),
        ops,
    };
    device.rejected(&sent)?;
    let live = device.feed(vec![(&theirs, false)]).map(|_| device.body());
    let device = device.reopen()?;
    let reopened = device.body()?;
    let pass =
        matches!(&live, Ok(Ok(Some(body))) if body == "Q") && reopened.as_deref() == Some("Q");
    println!("unspent: live {live:?}, reopened {reopened:?}, want \"Q\": {pass}");
    Ok(pass)
}

/// `n` followed fields under a capability, with unlanded writes: a frame beside them all costs
/// what it costs beside none. Answers a frame's allocations.
fn followed(dir: &Path, n: usize) -> Result<u64, String> {
    let (store, entropy) = super::driver::store(dir, &format!("fold-followed-{n}"))?;
    let failed = |error: StorageError| error.to_string();
    store.migration().prepare(&schema()).map_err(failed)?;
    let ids: Vec<String> = (1..=n).map(convex_id).collect();
    let rows = ids
        .iter()
        .map(|id| {
            let mut row = Object::new();
            row.insert("_id", Value::String(id.clone()));
            row.insert("_creationTime", Value::Float64(1.0));
            AuthoritativeRow {
                table: NOTES.to_owned(),
                local_document_id: None,
                server_document_id: id.clone(),
                plain_hash: "0".repeat(64),
                row: Some(Value::Object(row)),
                logical_clock: Some(1),
                received_time: 1,
            }
        })
        .collect::<Vec<_>>();
    store
        .remote()
        .page()
        .write(RemotePageWrite {
            withheld: Vec::new(),
            subscription: "s".to_owned(),
            members: Membership::Whole(
                ids.iter()
                    .map(|id| RemoteMember {
                        table: NOTES.to_owned(),
                        server_document_id: id.clone(),
                    })
                    .collect(),
            ),
            projections: rows,
            holdings: Vec::new(),
            files: Vec::new(),
            received_time: 1,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: None,
            read_at: None,
            tails: Vec::new(),
        })
        .map_err(failed)?;
    for (at, chunk) in ids.chunks(64).enumerate() {
        store
            .run()
            .start(RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(RunPush {
                    mutation_id: format!("seed{at}"),
                    function: "notes:put".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    handed: None,
                    declared: Vec::new(),
                }),
            })
            .map_err(failed)?;
        for id in chunk {
            let mut patch = Object::new();
            patch.insert(BODY, Value::String("x".to_owned()));
            store
                .run()
                .write(
                    &RunWrite::Patch {
                        table: NOTES.to_owned(),
                        id: id.clone(),
                        unset: Vec::new(),
                        time: None,
                        root: true,
                    },
                    ROOM,
                    &Value::Object(patch).encode(),
                )
                .map_err(failed)?;
        }
        store
            .run()
            .finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })
            .map_err(failed)?;
    }
    let grants: Vec<_> = ids
        .iter()
        .map(|id| {
            (
                NOTES.to_owned(),
                id.clone(),
                BODY.to_owned(),
                "cap".to_owned(),
                1,
            )
        })
        .collect();
    store.fields().grant_all(&grants).map_err(failed)?;
    let (mut driver, socket, _) = super::driver::scoped(store, entropy, Vec::new())?;
    let ping = |driver: &mut remote::RemoteDriver| {
        driver.input(
            value::Time::ZERO,
            remote::Input::Frame {
                socket,
                text: "{\"type\":\"Ping\"}",
            },
        );
    };
    ping(&mut driver);
    driver.effects();
    let (frame, ()) = HEAP.measure(|| ping(&mut driver));
    Ok(frame.blocks)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let dir = args
        .first()
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    match gates(&dir) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            println!("fold: {error}");
            ExitCode::FAILURE
        }
    }
}

fn gates(dir: &Path) -> Result<bool, Failed> {
    let mut held = true;
    let (n, m) = (64, 640);
    let ((small, hidden, per), (large, hidden_large, per_large)) =
        (flipped(dir, n)?, flipped(dir, m)?);
    held &= super::none("S5", "flipped: writes vanished", "writes", 64, small, large);
    held &= super::none(
        "S5",
        "flipped: revisions no tick shows",
        "revisions",
        64,
        hidden,
        hidden_large,
    );
    held &= super::linear(
        "S5",
        "flipped: a flip",
        "allocations a write",
        64,
        per,
        per_large,
    );
    let (small, large) = (refused(dir, n)?, refused(dir, m)?);
    held &= super::none("S5", "refused: writes vanished", "writes", 64, small, large);
    for how in [Arrives::Answer, Arrives::Feed, Arrives::Reopened] {
        for later in [0, 1, 16] {
            held &= written(dir, how, later)?;
        }
    }
    let (a, a_settled) = offline(dir, 1_000)?;
    let (b, b_settled) = offline(dir, 10_000)?;
    held &= super::flat("S1", "offline: a record", "allocations", 1_000, a, b);
    held &= super::flat(
        "S1",
        "offline: a record's settling",
        "allocations",
        1_000,
        a_settled,
        b_settled,
    );
    held &= super::flat(
        "S1",
        "beside: a fed row of another writer",
        "allocations",
        1_000,
        beside(dir, 1_000)?,
        beside(dir, 10_000)?,
    );
    held &= killed(dir)?;
    held &= spent(dir)?;
    held &= behind(dir)?;
    held &= parked(dir)?;
    for how in [Arrives::Answer, Arrives::Feed, Arrives::Reopened] {
        for head in [false, true] {
            held &= ordered(dir, how, head)?;
        }
    }
    for split in [false, true] {
        held &= known(dir, split)?;
    }
    for written in ["Qa", "aQ"] {
        held &= unheld(dir, written)?;
    }
    for (seeded, reopened) in [(false, false), (false, true), (true, false), (true, true)] {
        unlanded(dir, 16, 16, seeded, reopened)?;
    }
    let (per, landing) = unlanded(dir, 1_000, 8, false, false)?;
    let (per_large, landing_large) = unlanded(dir, 10_000, 8, false, false)?;
    held &= super::flat(
        "S1",
        "unlanded: a keystroke",
        "allocations",
        1_000,
        per,
        per_large,
    );
    held &= super::flat(
        "S1",
        "unlanded: a landing per keystroke",
        "allocations",
        1_000,
        landing,
        landing_large,
    );
    held &= wedged(dir)?;
    for how in [Deep::Answered, Deep::Local, Deep::Settled, Deep::Rotated] {
        held &= deep(dir, how)?;
    }
    held &= deep_pushed(dir)?;
    held &= deep_foreign(dir)?;
    held &= deep_shared(dir)?;
    held &= deep_headed(dir)?;
    held &= minted(dir)?;
    held &= rotated(dir)?;
    held &= returned(dir)?;
    held &= unspent(dir)?;
    for dependent in [true, false] {
        held &= replayed(dir, dependent);
        held &= rebuilt(dir, dependent)?;
    }
    let (let_go, wrong, kept) = unreachable_base(dir, 16)?;
    println!(
        "unreachable base: {let_go} fields let go, {wrong} rows or writes wrong, {kept} of 16 kept as revisions"
    );
    held &= let_go == 1 && wrong == 0 && kept == 16;
    let followed = |n| followed(dir, n).map_err(invariant);
    let (small, large) = (followed(100)?, followed(1_000)?);
    held &= super::flat(
        "B1",
        "followed fields: a frame",
        "allocations",
        100,
        small,
        large,
    );
    Ok(held)
}

/// What a device holds resident for one followed text field of `k` keystrokes, every one settled,
/// and what reopening it and reading the field costs: resident is what dropping the device frees.
pub(crate) fn memory(dir: &Path) -> Result<(), Failed> {
    for k in [1_000_usize, 10_000] {
        let mut device = Device::open(dir, &format!("fold-memory-{k}"))?;
        let mut text = String::with_capacity(k);
        for at in 0..k {
            text.push(char::from(b'a' + u8::try_from(at % 26).unwrap_or(0)));
            let sent = device.write(Some(&text))?;
            device.merged(&sent)?;
        }
        let (opening, device) = HEAP.measure(|| {
            let device = device.reopen()?;
            device.body()?;
            Ok::<_, Failed>(device)
        });
        let device = device?;
        let before = HEAP.process().live;
        drop(device);
        let resident = before - HEAP.process().live;
        let per = resident / i64::try_from(k).unwrap_or(i64::MAX);
        println!(
            "memory text {k} keystrokes: resident {resident} bytes ({per} a keystroke), \
             reopening and reading {} bytes at peak, {} allocations",
            opening.peak, opening.blocks
        );
    }
    Ok(())
}
