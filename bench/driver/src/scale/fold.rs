//! `fold [dir]`: the device's field log against a deployment played in process
//! (docs/spec/fields/log.yaml, Flipped; docs/spec/fields/merge.yaml, Unsettled, Ready, Answered). A
//! text, and a tree of plain maps, is held (`storage::held`), and its rows count on the held path
//! in `bench-merge merge chunk held`. A page's members asked which hold a followed field cost each
//! member its own reads at `r` and `10r` members.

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
    AuthoritativeRow, ColumnDef, Cursor, EmbeddedStore, IndexDef, Membership, MergeFieldDef,
    MergeFieldKind, Refusal, Rejection, RemoteMember, RemotePageWrite, RemoteRowTarget,
    RemoteSettlementOutcome, RemoteSettlementWrite, RetainedRevision, RunEffects, RunFinish,
    RunPush, RunRoom, RunStart, RunWrite, SettledRows, StorageError, StoreSchema, TableDef,
    TablePlacement, Tail, TailRow, Value,
};
use value::Object;

use super::store::convex_id;
use crate::fixture::fresh;

pub const NOTES: &str = "notes";
pub const BODY: &str = "body";
pub const KINDS: &str = "kinds";
pub const OUTLINES: &str = "outlines";
const OUTLINE: &str = "outline";
const LABEL: &str = "label";
pub const NOTE: &str = "note";
pub const PAGES: &str = "pages";
pub const DOC: &str = "doc";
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

pub fn schema() -> StoreSchema {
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
                        kind: MergeFieldKind::List,
                        optional: true,
                        validator: None,
                        shape: storage::json::value(crate::fixture::device::LOGGED)
                            .ok()
                            .map(|shape| value::Encoded::from(&shape)),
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
pub struct Sent {
    mutation: String,
    seq: i64,
    pub row: Option<Row>,
}

pub struct Device {
    pub store: EmbeddedStore,
    pub path: String,
    table: &'static str,
    field: &'static str,
    id: String,
    cursor: i64,
    bases: Bases,
    made: usize,
    previous: Option<(i64, String)>,
}

impl Device {
    pub fn open_on(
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
                row: Some(value::Shared::from(&Value::Object(row))),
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
            landed: Vec::new(),
        })?;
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

    pub fn reopen(self) -> Result<Self, Failed> {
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

    pub fn place(&self) -> (String, String, String) {
        (
            self.table.to_owned(),
            self.id.clone(),
            self.field.to_owned(),
        )
    }

    pub fn put(&mut self, patch: Object) -> Result<Sent, Failed> {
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
    pub fn argued(&mut self, patch: Object) -> Result<Sent, Failed> {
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
    pub fn queued(&self, sent: &Sent) -> Result<storage::push::FieldRow, Failed> {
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
                mutation_id: &sent.mutation,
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

    pub fn merged(&self, sent: &Sent) -> Result<(), Failed> {
        self.answer(
            sent,
            SettledRows::Stamped {
                stamp: 1,
                refused: Vec::new(),
                archives: false,
            },
        )
    }

    fn reference(&self) -> String {
        storage::reference(self.table, &self.id, self.field)
    }

    /// docs/spec/mutations/revisions.yaml, Origin
    pub fn rejected(&self, sent: &Sent) -> Result<(), Failed> {
        self.refused(sent, false)
    }

    fn refused(&self, sent: &Sent, reclaimed: bool) -> Result<(), Failed> {
        self.store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: &sent.mutation,
                expected_commit_seq: sent.seq,
                now_ms: 1,
                outcome: RemoteSettlementOutcome::Rejected {
                    rejection: Rejection::Inadmissible(Refusal::LimitExceeded),
                    schedules: Vec::new(),
                    targets: vec![RemoteRowTarget {
                        table: self.table,
                        local_document_id: self.id.as_str().into(),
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

    /// Answers `sent` applied, naming the field to refuse its row.
    pub fn named(&self, sent: &Sent) -> Result<(), Failed> {
        self.answer(
            sent,
            SettledRows::Stamped {
                stamp: 1,
                refused: vec![self.reference()],
                archives: true,
            },
        )
    }

    pub fn feed(&mut self, rows: Vec<(&Row, bool)>) -> Result<usize, Failed> {
        Ok(self.page(rows, false)?.len())
    }

    pub fn page(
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

    pub fn value(&self) -> Result<Option<Value>, Failed> {
        let Some(Value::Object(row)) = self.store.doc().image(self.table, &self.id)? else {
            return Err(invariant("the row is gone".to_owned()));
        };
        Ok(row.get(self.field).cloned())
    }

    pub fn body(&self) -> Result<Option<String>, Failed> {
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

pub fn stamped(row: &Row, stamp: u64) -> Row {
    Row {
        writer: row.writer,
        counter: row.counter,
        stamp,
        frontier: row.frontier.clone(),
        ops: row.ops.clone(),
    }
}

impl Device {}

/// A value of the field log's kind holding `text` (docs/spec/fields/merge.yaml, Holds): one item
/// whose text is `text`.
pub fn logged(text: &str) -> Value {
    Value::Array(vec![Value::Object(Object::from([(
        "text".to_owned(),
        Value::String(text.to_owned()),
    )]))])
}

/// The value of the field log's kind the deployment's seed shows for `text`: its one item under
/// the id the deployment's first write minted (docs/spec/fields/lineage.yaml, Row), as a page
/// answer carries it and a device writes it back.
pub fn shown(text: &str) -> Value {
    let writer = Writer::deployment();
    let mut fold = Fold::new(logged_kind(), Fold::TOP);
    fold.write(None, (&writer, 1), (&writer, 1), &logged(text))
        .and_then(|_| fold.value(None))
        .unwrap_or(Value::Null)
}

/// `text` written over `read`, the field's value as a writer reads it: the item it read keeps its
/// `_id` (docs/spec/fields/lineage.yaml, Row), a field holding none gains a new item.
pub fn edited(read: Option<&Value>, text: &str) -> Value {
    let id = match read {
        Some(Value::Array(items)) => match items.first() {
            Some(Value::Object(item)) => item.get("_id").cloned(),
            _ => None,
        },
        _ => None,
    };
    match id {
        Some(id) => Value::Array(vec![Value::Object(Object::from([
            ("_id".to_owned(), id),
            ("text".to_owned(), Value::String(text.to_owned())),
        ]))]),
        None => logged(text),
    }
}

/// [`shown`] as the JSON a page answer carries.
pub fn shown_json(text: &str) -> String {
    storage::json::text(&shown(text))
}

/// docs/spec/fields/merge.yaml, Holds: the field log's kind, a list whose items nest a text.
pub fn logged_kind() -> Kind {
    Kind::List(Box::new(Kind::Map(vec![("text".to_owned(), Kind::Text)])))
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
/// A device holding the logged `note` under a grant, with no log.
pub fn unlanded_device(dir: &Path, label: &str, body: &str) -> Result<Device, Failed> {
    let device = Device::open_on(dir, label, OUTLINES, NOTE)?;
    let mut row = Object::new();
    row.insert("_creationTime", Value::Float64(1.0));
    row.insert(TITLE, Value::Float64(0.0));
    row.insert(NOTE, logged(body));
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
            row: Some(value::Shared::from(&Value::Object(row))),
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
        landed: Vec::new(),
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
    pub fn fed_under(&mut self, rows: Vec<&Row>, up_to: i64) -> Result<storage::Fed, Failed> {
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
    pub fn queued_rows(&self) -> Result<(Vec<Row>, usize), Failed> {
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

/// docs/spec/sync/reclaim.yaml, Spent: a record whose run wrote the note at head, its row naming
/// another writer's row the device has not been fed, so the row comes by the feed; the next
/// record's held row is refused meanwhile, spending its counter ahead of the feed, which then
/// brings the head row below that spend. `reopened` closes the store before the feed, so the fold
/// is rebuilt from the row log.
fn spent_below(dir: &Path, reopened: bool) -> Result<bool, Failed> {
    let label = if reopened { "reopened" } else { "resident" };
    let mut device = Device::open_on(dir, &format!("fold-spent-{label}"), OUTLINES, NOTE)?;
    let other = Writer([7; sequence::WRITER]);
    let mut model = Fold::new(logged_kind(), Fold::TOP);
    let first = device.put(Object::from([(NOTE.to_owned(), logged("a"))]))?;
    device.merged(&first)?;
    let Some(base) = first.row.map(|row| stamped(&row, 1)) else {
        return Err(invariant("the first write carried no row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    model.apply(&base).map_err(sequence_error)?;
    let Some(writer) = device.store.fields().writer()? else {
        return Err(invariant("the device authored no writer".to_owned()));
    };
    let plain = device.put(Object::from([(TITLE.to_owned(), Value::Float64(1.0))]))?;
    let dot = device.dot(&plain)?;
    let refused = device.put(Object::from([(NOTE.to_owned(), logged("ab"))]))?;
    let theirs = committed(&mut model, (&other, 1), 1, &logged("ao"), 2)?;
    let head = committed(&mut model, (&writer, dot), 50_000, &logged("aoh"), 3)?;
    let want = model.value(None).map_err(sequence_error)?;
    device.merged(&plain)?;
    device.rejected(&refused)?;
    let spent = device
        .store
        .fields()
        .spent(&device.place())?
        .contains(&(writer, dot + 1));
    if reopened {
        device = device.reopen()?;
    }
    let fed = device.feed(vec![(&theirs, false), (&head, false)]);
    let settled = device.value()?;
    let revisions = device.revisions()?;
    let device = device.reopen()?;
    let again = device.value();
    let pass = fed.is_ok()
        && spent
        && settled.as_ref() == Some(&want)
        && revisions == 1
        && matches!(&again, Ok(Some(value)) if *value == want);
    println!(
        "spent {label}: the refused row's counter {} spent ahead of the feed {spent}, the head \
         row at {dot} fed {}, settled {settled:?} (want {want:?}), {revisions} revisions (want \
         1), reopened {}: {pass}",
        dot + 1,
        fed.map_or_else(|error| error.to_string(), |_| "ok".to_owned()),
        match &again {
            Ok(value) => format!("{value:?}"),
            Err(error) => error.to_string(),
        },
    );
    Ok(pass)
}

impl Device {
    /// The dot `sent`'s record writes its fields under: the counter after its queued one.
    fn dot(&self, sent: &Sent) -> Result<u64, Failed> {
        let mut after = None;
        while let Some(queued) = self.store.remote().envelope().after(
            after
                .as_ref()
                .map(|(seq, mutation): &(i64, String)| (*seq, mutation.as_str())),
        )? {
            if queued.push.mutation_id == sent.mutation {
                return Ok(queued.push.counter + 1);
            }
            after = Some((queued.push.commit_seq, queued.push.mutation_id));
        }
        Err(invariant(format!("{} is not queued", sent.mutation)))
    }
}

pub fn run(args: &[String]) -> ExitCode {
    let dir = args
        .first()
        .map_or_else(std::env::temp_dir, std::path::PathBuf::from);
    match spent(&dir).and_then(|spent| Ok(refused(&dir)? & followed(&dir)? && spent)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            println!("fold: {error}");
            ExitCode::FAILURE
        }
    }
}

/// docs/spec/fields/log.yaml, Followed: a page's members asked which hold a followed field, the
/// first of `r` holding one, costs each member its own reads: the engine's ops and steps and the
/// allocations a member.
fn followed(dir: &Path) -> Result<bool, Failed> {
    let r = 100;
    let (small, large) = (follows(dir, r)?, follows(dir, 10 * r)?);
    let n = r as u64;
    let named = small[2] == 1 && large[2] == 1;
    println!(
        "{}",
        super::gate(
            "follows",
            "follows: the followed member named",
            "members followed",
            (n, 10 * n),
            (small[2], large[2]),
            "= 1",
            named,
        )
    );
    let mut held = named;
    held &= super::flat(
        "follows",
        "follows: work a page member",
        "engine ops and steps a member",
        n,
        small[0],
        large[0],
    );
    held &= super::flat(
        "follows",
        "follows: allocations a page member",
        "allocations a member",
        n,
        small[1],
        large[1],
    );
    Ok(held)
}

/// One page of `r` members whose first holds a followed field, asked which are followed: the
/// engine's ops and steps a member, the allocations a member, and the members followed.
fn follows(dir: &Path, r: usize) -> Result<[u64; 3], Failed> {
    let mut device = Device::open_on(dir, &format!("follows-{r}"), OUTLINES, NOTE)?;
    let first = device.put(Object::from([(NOTE.to_owned(), logged("a"))]))?;
    device.merged(&first)?;
    let Some(base) = first.row.as_ref().map(|row| stamped(row, 1)) else {
        return Err(StorageError::Invariant("follows: no first row".to_owned()));
    };
    device.feed(vec![(&base, false)])?;
    let mut members = vec![RemoteMember {
        table: OUTLINES.to_owned(),
        server_document_id: device.place().1,
    }];
    let mut projections = Vec::with_capacity(r);
    for id in (2..=r).map(convex_id) {
        let mut row = Object::new();
        row.insert("_creationTime", Value::Float64(1.0));
        row.insert(TITLE, Value::Float64(0.0));
        members.push(RemoteMember {
            table: OUTLINES.to_owned(),
            server_document_id: id.clone(),
        });
        projections.push(AuthoritativeRow {
            table: OUTLINES.to_owned(),
            local_document_id: None,
            server_document_id: id,
            plain_hash: "0".repeat(64),
            row: Some(value::Shared::from(&Value::Object(row))),
            logical_clock: Some(1),
            received_time: 1,
        });
    }
    device.store.remote().page().write(RemotePageWrite {
        withheld: Vec::new(),
        subscription: "follows".to_owned(),
        members: Membership::Whole(members.clone()),
        projections,
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
    })?;
    let rows: Vec<(&str, &str)> = members
        .iter()
        .map(|member| (member.table.as_str(), member.server_document_id.as_str()))
        .collect();
    let store = &device.store;
    let before = store.maintenance().counters();
    let (usage, asked) = crate::HEAP.measure(|| store.fields().follows(&rows));
    let followed = asked?.len() as u64;
    let after = store.maintenance().counters();
    let work = after.operations - before.operations + after.steps - before.steps;
    let each = r as u64;
    Ok([work / each, usage.blocks / each, followed])
}

/// docs/spec/sync/reclaim.yaml, Spent: rows the feed brings below a counter a push answer spent.
fn spent(dir: &Path) -> Result<bool, Failed> {
    let rows = [spent_below(dir, false)?, spent_below(dir, true)?];
    let broke = rows.iter().filter(|held| !**held).count();
    println!(
        "{}",
        super::gate(
            "spent",
            "fold: rows filed below a spend that broke their rule",
            "rows",
            (2, 2),
            (broke, broke),
            "0",
            broke == 0,
        )
    );
    Ok(broke == 0)
}

/// The engine steps each refusal took when the log refuses, one answer each, every one of `h`
/// queued rows of one field, oldest first: each answer deletes its own entry and seeks the first
/// one left (docs/spec/storage/lsm.yaml, Buried).
fn refusals(dir: &Path, h: usize) -> Result<Vec<u64>, Failed> {
    let mut device = Device::open_on(dir, &format!("refused-{h}"), OUTLINES, NOTE)?;
    let first = device.put(Object::from([(NOTE.to_owned(), logged("a"))]))?;
    device.merged(&first)?;
    let base = first
        .row
        .as_ref()
        .map(|row| stamped(row, 1))
        .ok_or_else(|| invariant("no first row".to_owned()))?;
    device.feed(vec![(&base, false)])?;
    let mut sent = Vec::with_capacity(h);
    for at in 0..h {
        sent.push(device.put(Object::from([(NOTE.to_owned(), logged(&format!("a{at}")))]))?);
    }
    let mut rows = Vec::with_capacity(h);
    for (stamp, one) in (2..).zip(&sent) {
        let row = one
            .row
            .as_ref()
            .ok_or_else(|| invariant("a sent row has none".to_owned()))?;
        rows.push(stamped(row, stamp));
        device.merged(one)?;
    }
    let mut steps = Vec::with_capacity(h);
    for row in &rows {
        let before = device.store.maintenance().counters().steps;
        device.feed(vec![(row, true)])?;
        steps.push(device.store.maintenance().counters().steps - before);
    }
    Ok(steps)
}

/// docs/spec/storage/lsm.yaml, Buried: the log refusing all of `h` queued rows, one answer each,
/// costs each refusal what it touches: the steps a refusal takes, all of them over `h` and the p50
/// refusal's, stay flat when `h` grows tenfold. The first refusal's view builds the field's shadow
/// once a run, linear in its log, so the most one refusal takes is printed, not judged.
fn refused(dir: &Path) -> Result<bool, Failed> {
    const H: usize = 20;
    let (small, large) = (refusals(dir, H)?, refusals(dir, 10 * H)?);
    let each = |steps: &[u64]| steps.iter().sum::<u64>() / (steps.len() as u64).max(1);
    let p50 = |steps: &[u64]| {
        let mut sorted = steps.to_vec();
        sorted.sort_unstable();
        sorted.get(sorted.len() / 2).copied().unwrap_or(0)
    };
    let most = |steps: &[u64]| steps.iter().copied().max().unwrap_or(0);
    println!(
        "fold: refusing all of h queued rows, engine steps a refusal: h = {H} mean {} p50 {} max {}, h = {} mean {} p50 {} max {}",
        each(&small),
        p50(&small),
        most(&small),
        10 * H,
        each(&large),
        p50(&large),
        most(&large)
    );
    let mean = super::flat(
        "Buried",
        "fold: engine steps a refusal of all h queued rows takes, all of them over h",
        "steps",
        H as u64,
        each(&small),
        each(&large),
    );
    let middle = super::flat(
        "Buried",
        "fold: engine steps the p50 refusal of all h queued rows takes",
        "steps",
        H as u64,
        p50(&small),
        p50(&large),
    );
    Ok(mean && middle)
}
