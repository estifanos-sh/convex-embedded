//! The twin's note: one row of a store whose collaborative fields its harnesses write, each a
//! [`Shape`] or a held field of `HELD` (docs/spec/fields/merge.yaml, Holds).
#![expect(
    clippy::arc_with_non_send_sync,
    reason = "a harness end reaches its store on one thread; the store's held fields share their runs by `Rc`"
)]

use std::path::Path;
use std::sync::Arc;

use sequence::fold::Row;
use storage::{
    AuthoritativeRow, ColumnDef, EmbeddedStore, IndexDef, Membership, MergeFieldDef,
    MergeFieldKind, RemoteMember, RemotePageWrite, RunEffects, RunFinish, RunPush, RunRoom,
    RunStart, RunWrite, StoreSchema, TableDef, TablePlacement,
};
use value::{Object, Value};

use super::Out;
use super::deployment::held;

const NOTES: &str = "notes";
/// The note's held text (docs/spec/fields/merge.yaml, Holds).
pub(super) const TITLE: &str = "title";
/// The note's held set, map, list and count, which `twin restart` writes
/// (docs/spec/fields/merge.yaml, Holds): each field, its kind and its shape's kind.
pub(super) const HELD: [(&str, MergeFieldKind, Option<&str>); 4] = [
    ("tags", MergeFieldKind::Set, None),
    ("props", MergeFieldKind::Object, None),
    ("entries", MergeFieldKind::List, Some("list")),
    ("tally", MergeFieldKind::Count, None),
];
const REVISIONS: &str = "__e_revisions";
const ROOM: RunRoom = RunRoom {
    read: usize::MAX,
    written: usize::MAX,
};

fn schema() -> StoreSchema {
    StoreSchema {
        hash: "0".repeat(64),
        tables: vec![
            Arc::new(TableDef {
                name: NOTES.to_owned(),
                placement: TablePlacement::Replicated,
                columns: Vec::new(),
                merge_fields: Shape::ALL
                    .iter()
                    .map(|shape| shape.def())
                    .chain([MergeFieldDef {
                        field: TITLE.to_owned(),
                        kind: MergeFieldKind::Text,
                        optional: true,
                        validator: None,
                        shape: None,
                        member: None,
                    }])
                    .chain(HELD.iter().map(|(field, kind, shape)| MergeFieldDef {
                        field: (*field).to_owned(),
                        kind: *kind,
                        optional: true,
                        validator: None,
                        shape: shape.map(|kind| value::Encoded::from(&shaped(kind, Vec::new()))),
                        member: None,
                    }))
                    .collect(),
                document: None,
                indexes: Vec::new(),
                search_indexes: Vec::new(),
            }),
            Arc::new(TableDef {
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

pub(super) fn rich(text: &str) -> Value {
    Value::Object(Object::from([
        ("text".to_owned(), Value::String(text.to_owned())),
        ("marks".to_owned(), Value::Array(Vec::new())),
    ]))
}

/// The note's collaborative field a case writes: a rich text, an object of plain keys (cells)
/// beside a rich `note`, or a list of objects each a `text` and a list of `tags` beside plain
/// keys (docs/spec/fields/kinds.yaml), the list the store's field log holds and the others its
/// held store (`store/held.rs`, `holds`).
#[derive(Clone, Copy)]
pub(super) enum Shape {
    Rich,
    Object,
    Items,
}

/// A shape's JSON-free value, `{ kind, ...fields }`.
fn shaped(kind: &str, fields: Vec<(&str, Value)>) -> Value {
    let mut shape = Object::from([("kind".to_owned(), Value::String(kind.to_owned()))]);
    for (name, value) in fields {
        shape.insert(name.to_owned(), value);
    }
    Value::Object(shape)
}

fn keyed(key: &str, kind: &str) -> Value {
    Value::Object(Object::from([(key.to_owned(), shaped(kind, Vec::new()))]))
}

impl Shape {
    pub(super) const ALL: [Self; 3] = [Self::Rich, Self::Object, Self::Items];
    /// The object's rich key, and a list item's text key.
    const NOTE: &str = "note";
    const TEXT: &str = "text";
    /// A list item's list, which keeps the field in the field log: the held store takes an
    /// item's texts but no list of its own (`store/held.rs`, `holds`).
    const TAGS: &str = "tags";

    pub(super) const fn field(self) -> &'static str {
        match self {
            Self::Rich => "body",
            Self::Object => "card",
            Self::Items => "items",
        }
    }

    fn def(self) -> MergeFieldDef {
        let (kind, shape) = match self {
            Self::Rich => (MergeFieldKind::Rich, None),
            Self::Object => (
                MergeFieldKind::Object,
                Some(shaped("map", vec![("keys", keyed(Self::NOTE, "rich"))])),
            ),
            Self::Items => (
                MergeFieldKind::List,
                Some(shaped(
                    "list",
                    vec![(
                        "item",
                        shaped(
                            "map",
                            vec![(
                                "keys",
                                Value::Object(Object::from([
                                    (Self::TEXT.to_owned(), shaped("text", Vec::new())),
                                    (Self::TAGS.to_owned(), shaped("list", Vec::new())),
                                ])),
                            )],
                        ),
                    )],
                )),
            ),
        };
        MergeFieldDef {
            field: self.field().to_owned(),
            kind,
            optional: true,
            validator: None,
            shape: shape.map(|shape| value::Encoded::from(&shape)),
            member: None,
        }
    }
}

/// One queued record: its field-log row.
pub(super) struct Sent {
    pub(super) row: Option<Row>,
}

pub(super) struct Note {
    pub(super) store: std::sync::Arc<EmbeddedStore>,
    shape: Shape,
    db: String,
    opens: u8,
    id: String,
    made: usize,
    previous: Option<(i64, String)>,
}

impl Note {
    fn opened(db: &str, opens: u8) -> Out<std::sync::Arc<EmbeddedStore>> {
        let now = value::Time::decode(1.0, 1.7e12).unwrap_or(value::Time::ZERO);
        let store = EmbeddedStore::open(db, "", "identity", [opens; 32], bench_trace::KEY, now)
            .map_err(held)?;
        store.migration().prepare(&schema()).map_err(held)?;
        Ok(std::sync::Arc::new(store))
    }

    pub(super) fn new(dir: &Path, seed: u32, shape: Shape) -> Out<Self> {
        let db = dir
            .join(format!("shown-{seed}.db"))
            .to_string_lossy()
            .into_owned();
        let store = Self::opened(&db, 0)?;
        let id = bench_trace::fixture::minted(NOTES, 0);
        let mut row = Object::new();
        row.insert("_creationTime", Value::Float64(1.0));
        store
            .remote()
            .page()
            .write(RemotePageWrite {
                withheld: Vec::new(),
                subscription: "s".to_owned(),
                members: Membership::Whole(vec![RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: id.clone(),
                }]),
                projections: vec![AuthoritativeRow {
                    table: NOTES.to_owned(),
                    local_document_id: None,
                    server_document_id: id.clone(),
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
            })
            .map_err(held)?;
        Ok(Self {
            store,
            shape,
            db,
            opens: 0,
            id,
            made: 0,
            previous: None,
        })
    }

    /// The note's row as a page answer shows it with its field `field` `value`, before any of its
    /// logged fields lands.
    pub(super) fn paged_with(&self, field: &str, value: Value) -> Out<()> {
        let mut row = Object::new();
        row.insert("_creationTime", Value::Float64(1.0));
        row.insert(field, value);
        self.store
            .remote()
            .page()
            .write(RemotePageWrite {
                withheld: Vec::new(),
                subscription: "s".to_owned(),
                members: Membership::Whole(vec![RemoteMember {
                    table: NOTES.to_owned(),
                    server_document_id: self.id.clone(),
                }]),
                projections: vec![AuthoritativeRow {
                    table: NOTES.to_owned(),
                    local_document_id: None,
                    server_document_id: self.id.clone(),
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
            })
            .map_err(held)?;
        Ok(())
    }

    /// The store loses power after an arm and opens again under a fresh writer.
    pub(super) fn cut(self) -> Out<Self> {
        let before = self.store.replica().id().map_err(held)?;
        self.store.replica().arm().map_err(held)?;
        let Self { store, opens, .. } = self;
        drop(store);
        let opens = opens.wrapping_add(1);
        let store = Self::opened(&self.db, opens)?;
        if store.replica().id().map_err(held)? == before {
            return Err("shown: the open after the cut drew no fresh writer".to_owned());
        }
        Ok(Self {
            store,
            opens,
            ..self
        })
    }

    /// The store closes and opens again under the same writer, nothing armed: every fact it keeps
    /// across a reopen, no other.
    pub(super) fn reopened(self) -> Out<Self> {
        let Self { store, opens, .. } = self;
        drop(store);
        let store = Self::opened(&self.db, opens)?;
        Ok(Self { store, ..self })
    }

    pub(super) fn place(&self) -> (String, String, String) {
        self.place_of(self.shape)
    }

    fn place_of(&self, shape: Shape) -> (String, String, String) {
        (NOTES.to_owned(), self.id.clone(), shape.field().to_owned())
    }

    pub(super) fn value(&self) -> Out<Value> {
        self.value_of(self.shape)
    }

    /// What the note's row shows of `shape`'s field.
    pub(super) fn value_of(&self, shape: Shape) -> Out<Value> {
        self.field_of(shape.field())
    }

    /// What the note's row shows of its field `field`.
    pub(super) fn field_of(&self, field: &str) -> Out<Value> {
        match self.store.doc().image(NOTES, &self.id).map_err(held)? {
            Some(Value::Object(row)) => Ok(row.get(field).cloned().unwrap_or(Value::Null)),
            _ => Err("shown: the note is gone".to_owned()),
        }
    }

    /// A record writing the note's field `value`, its row queued.
    pub(super) fn put(&mut self, value: Value) -> Out<Sent> {
        self.put_to(self.shape, value)
    }

    /// A record writing `shape`'s field of the note `value`, its row queued.
    pub(super) fn put_to(&mut self, shape: Shape, value: Value) -> Out<Sent> {
        self.put_each(shape, vec![value])
    }

    /// A record patching `shape`'s field of the note with each of `values` in turn, its row
    /// queued.
    pub(super) fn put_each(&mut self, shape: Shape, values: Vec<Value>) -> Out<Sent> {
        let patches = values
            .into_iter()
            .map(|value| Object::from([(shape.field().to_owned(), value)]))
            .collect();
        let mut sent = self.patched(&[shape], patches)?;
        sent.pop()
            .ok_or_else(|| "shown: a record queued no row".to_owned())
    }

    /// A record writing the note's held field `field` `value`, its push queued
    /// (docs/spec/fields/merge.yaml, Holds).
    pub(super) fn put_held(&mut self, field: &str, value: Value) -> Out<()> {
        self.queued_patch(vec![Object::from([(field.to_owned(), value)])], None)
            .map(drop)
    }

    /// [`Self::put_held`] by a client handed the store's landing token `handed`, the value its
    /// function's declared argument of `kind` (docs/spec/fields/base.yaml, Landed, Declared).
    pub(super) fn put_held_at(
        &mut self,
        field: &str,
        value: Value,
        (handed, kind): (Option<u64>, &str),
    ) -> Out<()> {
        self.queued_patch(
            vec![Object::from([(field.to_owned(), value)])],
            handed.map(|handed| (handed, kind)),
        )
        .map(drop)
    }

    fn patched(&mut self, shapes: &[Shape], patches: Vec<Object>) -> Out<Vec<Sent>> {
        let (mutation, push) = self.queued_patch(patches, None)?;
        let mut sent = Vec::with_capacity(shapes.len());
        for shape in shapes {
            let row = push
                .fields
                .iter()
                .find(|field| field.field == shape.field())
                .map(|field| Row::decode(&field.row))
                .transpose()
                .map_err(|_| format!("shown: {mutation}'s row does not decode"))?;
            sent.push(Sent { row });
        }
        Ok(sent)
    }

    /// One record of `patches`, run and queued: its mutation and push.
    fn queued_patch(
        &mut self,
        patches: Vec<Object>,
        handed: Option<(u64, &str)>,
    ) -> Out<(String, storage::push::Push)> {
        self.made += 1;
        let mutation = format!("m{}", self.made);
        let (args, declared) = match (handed, patches.first()) {
            (Some((_, kind)), Some(patch)) => (
                patch.clone(),
                patch
                    .keys()
                    .map(|field| (field.to_owned(), kind.to_owned()))
                    .collect(),
            ),
            _ => (Object::new(), Vec::new()),
        };
        self.store
            .run()
            .start(RunStart {
                device: false,
                args: Some(Value::Object(args)),
                call: None,
                push: Some(RunPush {
                    mutation_id: mutation.clone(),
                    function: "notes:put".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    handed: handed.map(|(handed, _)| handed),
                    declared,
                }),
            })
            .map_err(held)?;
        for patch in patches {
            self.store
                .run()
                .write(
                    &RunWrite::Patch {
                        table: NOTES.to_owned(),
                        id: self.id.clone(),
                        unset: Vec::new(),
                        time: None,
                        root: true,
                    },
                    ROOM,
                    &Value::Object(patch).encode(),
                )
                .map_err(held)?;
        }
        self.store
            .run()
            .finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })
            .map_err(held)?;
        let previous = self
            .previous
            .as_ref()
            .map(|(seq, mutation)| (*seq, mutation.as_str()));
        let queued = self
            .store
            .remote()
            .envelope()
            .after(previous)
            .map_err(held)?
            .ok_or_else(|| format!("shown: {mutation} is not queued"))?;
        let push = queued.push;
        self.previous = Some((push.commit_seq, push.mutation_id.clone()));
        Ok((mutation, push))
    }
}

/// A rich body's text.
pub(super) fn texted(body: &Value) -> String {
    match body {
        Value::Object(body) => match body.get("text") {
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}
