//! `fold [dir]`: the device's field log against a deployment played in process
//! (docs/spec/fields/log.yaml, Flipped; docs/spec/fields/merge.yaml, Pending, Ready, Carried), on
//! the kinds it still holds: a tree's nests and moves (`deep`), the tree's nodes holding a text so
//! the log keeps it. A text, and a tree of plain maps, is held (`storage::held`), and its rows
//! count on the held path in `bench merge chunk held`.

#![expect(
    clippy::use_debug,
    clippy::too_many_lines,
    reason = "a harness: its failures name what they saw, its gates read in order"
)]
use std::path::Path;
use std::process::ExitCode;

use sequence::fold::{Bases, Fold, Row};
use sequence::{Kind, Writer};
use storage::{
    AuthoritativeRow, ColumnDef, Cursor, EmbeddedStore, FieldAnswer, IndexDef, Membership,
    MergeFieldDef, MergeFieldKind, Refusal, Rejection, RemoteMember, RemotePageWrite,
    RemoteRowTarget, RemoteSettlementOutcome, RemoteSettlementWrite, RetainedRevision, RunEffects,
    RunFinish, RunPush, RunRoom, RunStart, RunWrite, SettledRows, StorageError, StoreSchema,
    TableDef, TablePlacement, Tail, TailRow, Value,
};
use value::Object;

use super::store::convex_id;
use crate::HEAP;
use crate::fixture::fresh;

pub(super) const NOTES: &str = "notes";
pub(super) const BODY: &str = "body";
pub(super) const KINDS: &str = "kinds";
pub(super) const OUTLINES: &str = "outlines";
const OUTLINE: &str = "outline";
const LABEL: &str = "label";
pub(super) const NOTE: &str = "note";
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
                    MergeFieldDef {
                        field: NOTE.to_owned(),
                        kind: MergeFieldKind::Rich,
                        optional: true,
                        validator: None,
                        shape: None,
                        member: None,
                    },
                    MergeFieldDef {
                        field: OUTLINE.to_owned(),
                        kind: MergeFieldKind::Tree,
                        optional: true,
                        validator: None,
                        shape: Some(value::Encoded::from(&Value::Object(Object::from([
                            ("kind".to_owned(), Value::String("tree".to_owned())),
                            (
                                "item".to_owned(),
                                Value::Object(Object::from([
                                    ("kind".to_owned(), Value::String("map".to_owned())),
                                    (
                                        "keys".to_owned(),
                                        Value::Object(Object::from([(
                                            LABEL.to_owned(),
                                            Value::Object(Object::from([(
                                                "kind".to_owned(),
                                                Value::String("text".to_owned()),
                                            )])),
                                        )])),
                                    ),
                                ])),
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
    bases: Bases,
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
            bases: Bases::default(),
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
        EmbeddedStore::open(
            path,
            "selector",
            "identity",
            inputs.entropy,
            crate::KEY,
            inputs.now,
        )
    }

    pub(super) fn reopen(self) -> Result<Self, Failed> {
        let Self {
            store,
            path,
            table,
            field,
            id,
            cursor,
            bases,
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
            bases,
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

    /// A patch whose call names it as its argument, its client handed no landing.
    pub(super) fn argued(&mut self, patch: Object) -> Result<Sent, Failed> {
        let write = RunWrite::Patch {
            table: self.table.to_owned(),
            id: self.id.clone(),
            unset: Vec::new(),
            time: None,
            root: true,
        };
        let args = patch.clone();
        self.run_with(&write, patch, None, args)
    }

    /// The field row `sent`'s record queues for the note, as the outbox holds it now.
    pub(super) fn queued(&self, sent: &Sent) -> Result<storage::push::FieldRow, Failed> {
        let mut after = None;
        while let Some(queued) = self.store.remote().envelope().after(
            after
                .as_ref()
                .map(|(seq, mutation): &(i64, String)| (*seq, mutation.as_str())),
        )? {
            if queued.push.mutation_id == sent.mutation {
                return queued
                    .push
                    .fields
                    .into_iter()
                    .find(|field| field.field == self.field)
                    .ok_or_else(|| invariant(format!("{} queues no row", sent.mutation)));
            }
            after = Some((queued.push.commit_seq, queued.push.mutation_id));
        }
        Err(invariant(format!("{} is not queued", sent.mutation)))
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

    fn run(
        &mut self,
        write: &RunWrite,
        patch: Object,
        handed: Option<u64>,
    ) -> Result<Sent, Failed> {
        let args = handed.map_or_else(Object::new, |_| patch.clone());
        self.run_with(write, patch, handed, args)
    }

    fn run_with(
        &mut self,
        write: &RunWrite,
        patch: Object,
        handed: Option<u64>,
        args: Object,
    ) -> Result<Sent, Failed> {
        self.made += 1;
        let mutation = format!("m{}", self.made);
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
    pub(super) fn named(&self, sent: &Sent, row: Option<&Row>) -> Result<(), Failed> {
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
                    row: self.bases.log(row),
                    refused,
                })
                .collect(),
            prefix: usize::MAX,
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

impl Device {}

/// A rich value of `text` with no marks: the note's kind, which stays on the field log.
pub(super) fn rich(text: &str) -> Value {
    Value::Object(Object::from([
        ("text".to_owned(), Value::String(text.to_owned())),
        ("marks".to_owned(), Value::Array(Vec::new())),
    ]))
}

/// A row `model` commits at `stamp`: `writer`'s `counter`, minting from `mint`.
fn committed(
    model: &mut Fold,
    (writer, counter): (&Writer, u64),
    mint: u64,
    value: &Value,
    stamp: u64,
) -> Result<Row, Failed> {
    let frontier = model.frontier();
    let ops = model
        .write(None, (writer, counter), (writer, mint), value)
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

/// The store closes between the answer and the log, and between the write and its answer: the
/// flip still keeps a revision, and a settled row still lands.
/// A device holding the rich `body` under a grant, with no log.
pub(super) fn unlanded_device(dir: &Path, label: &str, body: &str) -> Result<Device, Failed> {
    let device = Device::open_on(dir, label, OUTLINES, NOTE)?;
    let mut row = Object::new();
    row.insert("_id", Value::String(device.id.clone()));
    row.insert("_creationTime", Value::Float64(1.0));
    row.insert(TITLE, Value::Float64(0.0));
    row.insert(NOTE, rich(body));
    device.store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "s".to_owned(),
        members: Membership::Whole(vec![RemoteMember {
            table: OUTLINES.to_owned(),
            server_document_id: device.id.clone(),
        }]),
        projections: vec![AuthoritativeRow {
            table: OUTLINES.to_owned(),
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
        OUTLINES.to_owned(),
        device.id.clone(),
        NOTE.to_owned(),
        "cap".to_owned(),
        5,
    )])?;
    Ok(device)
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
                    row: self.bases.log(row),
                    refused: false,
                })
                .collect(),
            prefix: usize::MAX,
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

/// The outline's kind: a tree whose nodes may hold a text, which the field log keeps; a tree of
/// plain maps is held (`storage::held`).
fn outlined() -> Kind {
    Kind::Tree(Box::new(Kind::Map(vec![(LABEL.to_owned(), Kind::Text)])))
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

fn outline(value: &Value) -> Object {
    Object::from([(OUTLINE.to_owned(), crate::nested::flat(value))])
}

fn levels(tree: &Value) -> usize {
    nesting(&crate::nested::nested(tree))
}

fn nesting(tree: &Value) -> usize {
    let below = |nodes: &[Value]| {
        nodes
            .iter()
            .map(|node| match node {
                Value::Object(fields) => fields
                    .get("children")
                    .map_or(1, |children| 1 + nesting(children)),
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
    let mut tree = crate::nested::nested(&model.value(None).map_err(sequence_error)?);
    let nodes = roots(&mut tree)?;
    if to_root {
        let node = take_last(&mut nodes[0])?;
        nodes.push(node);
    } else {
        let node = nodes.remove(1);
        under_last(&mut nodes[0], node)?;
    }
    let ops = model
        .write(
            None,
            (&other, counter),
            (&other, 1_000 * counter),
            &crate::nested::flat(&tree),
        )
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
        .write(
            None,
            (&writer, counter),
            (&writer, 1_000 * counter),
            &crate::nested::flat(tree),
        )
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
    let kind = outlined();
    let mut model = Fold::new(kind.clone(), Fold::TOP);
    let mut moving = Fold::new(kind, Fold::TOP);
    let first = device.put(outline(&Value::Array(vec![chain(CHAIN), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    moving.apply(&base).map_err(sequence_error)?;
    let read = device.store.fields().landed()?;
    let Some(seen) = device.value()?.map(|tree| crate::nested::nested(&tree)) else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    let mut tree = crate::nested::nested(&model.value(None).map_err(sequence_error)?);
    *children(&mut roots(&mut tree)?[1])? = vec![chain(PLACED)];
    let deeper = authored(&mut model, (Writer([7; sequence::WRITER]), 1, 2), &tree)?;
    let mover = moved(&mut moving, Writer([8; sequence::WRITER]), 1, false)?;
    let mover = stamped(&mover, 3);
    model.apply(&mover).map_err(sequence_error)?;
    device.feed(vec![(&deeper, false), (&mover, false)])?;
    let mut added = seen;
    roots(&mut added)?.push(chain(1));
    let one = device.handed(outline(&added), read)?;
    let Some(mut next) = device.value()?.map(|tree| crate::nested::nested(&tree)) else {
        return Err(invariant("the write left no outline".to_owned()));
    };
    let shown = roots(&mut next)?.len();
    roots(&mut next)?.pop();
    let read = device.store.fields().landed()?;
    let two = device.handed(outline(&next), read)?;
    for (sent, stamp) in [(&one, 4), (&two, 5)] {
        let Some(row) = sent.row.as_ref() else {
            return Err(invariant("a write carried no row".to_owned()));
        };
        model.apply(&stamped(row, stamp)).map_err(sequence_error)?;
    }
    let lost = match model.value(None) {
        Ok(tree) => {
            let mut tree = crate::nested::nested(&tree);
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
    let kind = outlined();
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(kind, Fold::TOP);
    let first = device.put(outline(&Value::Array(vec![chain(CHAIN), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut mine) = device.value()?.map(|tree| crate::nested::nested(&tree)) else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    *children(&mut roots(&mut mine)?[1])? = vec![chain(PLACED)];
    let sent = device.put(outline(&mine))?;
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
    let mut model = Fold::new(outlined(), Fold::TOP);
    let first = device.put(outline(&Value::Array(vec![chain(4), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut tree) = device.value()?.map(|tree| crate::nested::nested(&tree)) else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    *children(&mut roots(&mut tree)?[1])? = vec![chain(6)];
    let placed = device.put(outline(&tree))?;
    roots(&mut tree)?.push(chain(1));
    let added = device.put(outline(&tree))?;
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
    let mut model = Fold::new(outlined(), 0);
    let first = device.put(outline(&Value::Array(vec![chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut tree) = device.value()?.map(|tree| crate::nested::nested(&tree)) else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    roots(&mut tree)?.push(chain(1));
    let sent = device.put(outline(&tree))?;
    let Some(own) = sent.row.clone() else {
        return Err(invariant("the write carried no row".to_owned()));
    };
    let written = device.value()?;
    let frontier = model.frontier();
    let mut deep = crate::nested::nested(&model.value(None).map_err(sequence_error)?);
    roots(&mut deep)?.push(chain(8));
    let ops = model
        .write(
            None,
            (&other, 1),
            (&other, 1_000),
            &crate::nested::flat(&deep),
        )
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
    let mut model = Fold::new(outlined(), Fold::TOP);
    let first = device.put(outline(&Value::Array(vec![chain(4), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut tree) = device.value()?.map(|tree| crate::nested::nested(&tree)) else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    *children(&mut roots(&mut tree)?[1])? = vec![chain(6)];
    let mut patch = outline(&tree);
    patch.insert(NOTE, rich("n"));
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
    let mut model = Fold::new(outlined(), Fold::TOP);
    let first = device.put(outline(&Value::Array(vec![chain(4), chain(1)])))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(mut tree) = device.value()?.map(|tree| crate::nested::nested(&tree)) else {
        return Err(invariant("the outline did not land".to_owned()));
    };
    *children(&mut roots(&mut tree)?[1])? = vec![chain(6)];
    let mut patch = outline(&tree);
    patch.insert(NOTE, rich("n"));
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
    let mut theirs = Fold::new(Kind::Rich, Fold::TOP);
    let typed = committed(&mut theirs, (&other, 1), 1, &rich("x"), 1)?;
    let tail = Tail {
        rows: vec![TailRow {
            row: Bases::default().log(&typed),
            refused: false,
        }],
        prefix: 1,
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
    let want = rich("n");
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

/// The field log's rows on the kinds it still holds. A text is held (`storage::held`), so its
/// rows count on the held path: `bench merge chunk held` at N and 10N.
fn gates(dir: &Path) -> Result<bool, Failed> {
    let mut rows = Vec::new();
    for how in [Deep::Answered, Deep::Local, Deep::Settled, Deep::Rotated] {
        rows.push(deep(dir, how)?);
    }
    rows.push(deep_pushed(dir)?);
    rows.push(deep_foreign(dir)?);
    rows.push(deep_shared(dir)?);
    rows.push(deep_headed(dir)?);
    let broke = rows.iter().filter(|held| !**held).count();
    let count = rows.len() as u64;
    println!(
        "{}",
        super::gate(
            "deep",
            "fold: deep rows that broke their rule",
            "rows",
            (count, count),
            (broke, broke),
            "0",
            broke == 0,
        )
    );
    Ok(broke == 0)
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
