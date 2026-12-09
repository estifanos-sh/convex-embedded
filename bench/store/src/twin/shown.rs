//! A drawn history's field-log case (docs/spec/mutations/revisions.yaml, Shown): the drawn
//! histories hold their fields in `storage::held`, which no history's answer takes to the store's
//! field log (`crates/storage/src/store/fields.rs`), so none kept an after-image there. Each seed
//! also draws this case from a stream of its own: a note's rich text, object of plain keys or list
//! of objects (each held by the field log, not the held store), its own record answered replaced (its run wrote at head) or refused while a later
//! own record of the same field is pending, and
//! half the time a power cut between them, the later record its retired writer's and a write of
//! the fresh writer over it pending too (docs/spec/sync/reclaim.yaml, Fresh); half the time
//! another writer's row lands first. Every later record is then refused, and its archive must be
//! what its write showed; the note then lands the head and must read as the deployment's. A
//! second case a seed (`over`) refuses a record while two later ones typed over it are pending,
//! each then run at head, the refused row's page fed before or after its answer.
#![expect(
    clippy::arc_with_non_send_sync,
    reason = "a harness end reaches its store on one thread; the store's held fields share their runs by `Rc`"
)]

use std::path::Path;
use std::sync::Arc;

use sequence::fold::{Bases, Fold, Row};
use sequence::{Kind, Writer};
use storage::{
    AuthoritativeRow, ColumnDef, Cursor, EmbeddedStore, Fed, Followed, IndexDef, Membership,
    MergeFieldDef, MergeFieldKind, PageTail, Refusal, Rejection, RemoteIdMap, RemoteMember,
    RemotePageWrite, RemoteRowTarget, RemoteSettlementOutcome, RemoteSettlementWrite, RunEffects,
    RunFinish, RunPush, RunRoom, RunStart, RunWrite, SettledRows, StoreSchema, TableDef,
    TablePlacement, Tail, TailRow,
};
use value::{Domain, Hasher, Hex, Minted, Object, Value};

use super::Out;
use super::deployment::held;
use super::history::Random;

const NOTES: &str = "notes";
/// The note's held text, which no case but `row held` writes (docs/spec/fields/merge.yaml, Holds).
pub(super) const TITLE: &str = "title";
/// The note's held set, map, list and count, which only `row held`'s based case writes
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
/// A power cut between the answered record and the later one this often, and another writer's
/// row landing before the answer this often.
const CUT: f64 = 0.5;
const LANDED: f64 = 0.5;
/// The answered record is answered replaced, not refused, this often.
const REPLACED: f64 = 0.5;
/// The mint the deployment's run at head writes from, past any the device's rows use.
const MINT: u64 = 50_000;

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

/// The note's field a case writes, each a kind the store's field log holds rather than its held
/// store (`store/held.rs`, `holds`): a rich text, an object of plain keys (cells) beside a rich
/// `note`, or a list of objects each a `text` beside plain keys (docs/spec/fields/kinds.yaml).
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
    const KEYS: [&str; 3] = ["a", "b", "c"];
    /// The object's rich key, and a list item's text key.
    const NOTE: &str = "note";
    const TEXT: &str = "text";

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
                        shaped("map", vec![("keys", keyed(Self::TEXT, "text"))]),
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

    pub(super) fn kind(self) -> Kind {
        match self {
            Self::Rich => Kind::Rich,
            Self::Object => Kind::Map(vec![(Self::NOTE.to_owned(), Kind::Rich)]),
            Self::Items => Kind::List(Box::new(Kind::Map(vec![(
                Self::TEXT.to_owned(),
                Kind::Text,
            )]))),
        }
    }

    pub(super) fn empty(self) -> Value {
        match self {
            Self::Rich => rich(""),
            Self::Object => Value::Object(Object::new()),
            Self::Items => Value::Array(Vec::new()),
        }
    }

    /// `value` with one drawn edit: a char, a key or an item put in, taken out or changed.
    pub(super) fn edited(self, random: &mut Random, value: &Value) -> Value {
        match (self, value) {
            (Self::Rich, _) => rich(&edited(random, &texted(value))),
            (Self::Object, Value::Object(keys)) => {
                let mut keys = keys.clone();
                if random.next() < 0.5 {
                    let note = keys.get(Self::NOTE).map_or_else(String::new, texted);
                    keys.insert(Self::NOTE.to_owned(), rich(&edited(random, &note)));
                    return Value::Object(keys);
                }
                let key = Self::KEYS[random.below(Self::KEYS.len()) % Self::KEYS.len()];
                if keys.contains_key(key) && random.next() < 0.3 {
                    keys.remove(key);
                } else {
                    keys.insert(key.to_owned(), number(random));
                }
                Value::Object(keys)
            }
            (Self::Items, Value::Array(items)) => {
                let mut items = items.clone();
                let roll = random.next();
                if !items.is_empty() && roll < 0.25 {
                    items.remove(random.below(items.len()));
                } else if !items.is_empty() && roll < 0.6 {
                    let at = random.below(items.len());
                    if let Some(Value::Object(item)) = items.get_mut(at) {
                        let text = match item.get(Self::TEXT) {
                            Some(Value::String(text)) => text.clone(),
                            _ => String::new(),
                        };
                        item.insert(Self::TEXT.to_owned(), Value::String(edited(random, &text)));
                    }
                } else {
                    let at = random.below(items.len() + 1);
                    let text = edited(random, "");
                    let item = Object::from([
                        (Self::TEXT.to_owned(), Value::String(text)),
                        ("n".to_owned(), number(random)),
                    ]);
                    items.insert(at, Value::Object(item));
                }
                Value::Array(items)
            }
            _ => self.edited(random, &self.empty()),
        }
    }

    /// `value` with a mark no drawn edit writes: what the deployment's run or another writer
    /// wrote over it.
    pub(super) fn marked(self, value: &Value, mark: &str) -> Value {
        match (self, value) {
            (Self::Rich, _) => rich(&format!("{}{mark}", texted(value))),
            (Self::Object, Value::Object(keys)) => {
                let mut keys = keys.clone();
                keys.insert(mark.to_owned(), Value::String(mark.to_owned()));
                Value::Object(keys)
            }
            (Self::Items, Value::Array(items)) => {
                let mut items = items.clone();
                items.push(Value::Object(Object::from([(
                    Self::TEXT.to_owned(),
                    Value::String(mark.to_owned()),
                )])));
                Value::Array(items)
            }
            _ => self.marked(&self.empty(), mark),
        }
    }

    /// `value` as two views of it compare: a list's item `_id`s aside, which a writer's
    /// dictionary renames (docs/spec/sync/peers.yaml, Indexed).
    pub(super) fn compared(self, value: &Value) -> Value {
        match (self, value) {
            (Self::Items, Value::Array(items)) => Value::Array(
                items
                    .iter()
                    .map(|item| match item {
                        Value::Object(item) => {
                            let mut item = item.clone();
                            item.remove("_id");
                            Value::Object(item)
                        }
                        item => item.clone(),
                    })
                    .collect(),
            ),
            _ => value.clone(),
        }
    }
}

fn number(random: &mut Random) -> Value {
    #[expect(clippy::cast_precision_loss, reason = "a draw below 100")]
    let drawn = random.below(100) as f64;
    Value::Float64(drawn)
}

/// What the case drew and counted.
#[derive(Default)]
pub(super) struct Shown {
    pub cases: u64,
    /// Cases by [`Shape`]: rich, object, list of objects.
    pub shapes: [u64; 3],
    pub replaced: u64,
    pub cut: u64,
    pub landed: u64,
    pub archives: u64,
}

impl Shown {
    pub(super) fn add(&mut self, other: &Self) {
        self.cases += other.cases;
        for (held, more) in self.shapes.iter_mut().zip(other.shapes) {
            *held += more;
        }
        self.replaced += other.replaced;
        self.cut += other.cut;
        self.landed += other.landed;
        self.archives += other.archives;
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} field-log cases ({} rich, {} object, {} list of objects; {} answered replaced, the rest refused; {} across a power cut; {} beside a landing), {} later records' archives checked against what they showed",
            self.cases,
            self.shapes[0],
            self.shapes[1],
            self.shapes[2],
            self.replaced,
            self.cut,
            self.landed,
            self.archives
        )
    }
}

/// One queued record: its mutation, commit sequence, the dot its row is written at, and what
/// its write showed.
pub(super) struct Sent {
    mutation: String,
    seq: i64,
    pub(super) dot: u64,
    pub(super) row: Option<Row>,
    pub(super) shown: Value,
}

/// One field's tail in a `rows` answer ([`Note::tails`]).
pub(super) struct Answered<'a> {
    pub(super) shape: Shape,
    pub(super) bases: &'a mut Bases,
    pub(super) rows: Vec<&'a Row>,
    pub(super) cursor: Option<Cursor>,
    pub(super) more: bool,
    pub(super) up_to: i64,
}

pub(super) struct Note {
    pub(super) store: std::sync::Arc<EmbeddedStore>,
    shape: Shape,
    db: String,
    opens: u8,
    id: String,
    made: usize,
    previous: Option<(i64, String)>,
    bases: Bases,
    cursor: i64,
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
            bases: Bases::default(),
            cursor: 0,
        })
    }

    /// A note the device inserts holding `writes`, each field born on the seed of its value
    /// (docs/spec/fields/log.yaml, Born), and the insert's commit sequence: the note goes by its
    /// minted id until [`Self::hosted`] answers the insert.
    pub(super) fn born(
        dir: &Path,
        seed: u32,
        shape: Shape,
        writes: &[(Shape, Value)],
    ) -> Out<(Self, i64)> {
        let db = dir
            .join(format!("born-{seed}.db"))
            .to_string_lossy()
            .into_owned();
        let store = Self::opened(&db, 0)?;
        let minted = bench_trace::fixture::minted(NOTES, 0);
        let mut row = Object::new();
        for (shape, value) in writes {
            row.insert(shape.field(), value.clone());
        }
        store
            .run()
            .start(RunStart {
                device: false,
                args: Some(Value::Object(Object::new())),
                call: None,
                push: Some(RunPush {
                    mutation_id: "born".to_owned(),
                    function: "notes:put".to_owned(),
                    id_paths: Vec::new(),
                    schema_hash: "0".repeat(64),
                    module_graph_hash: "0".repeat(64),
                    handed: None,
                    declared: Vec::new(),
                }),
            })
            .map_err(held)?;
        store
            .run()
            .write(
                &RunWrite::Insert {
                    table: NOTES.to_owned(),
                    id: minted.clone(),
                    root: true,
                },
                ROOM,
                &Value::Object(row).encode(),
            )
            .map_err(held)?;
        let seq = store
            .run()
            .finish(RunFinish::Returned {
                result: None,
                commit_ts: false,
                effects: RunEffects::default(),
                changes: false,
            })
            .map_err(held)?
            .commit_seq;
        let note = Self {
            store,
            shape,
            db,
            opens: 0,
            id: minted,
            made: 0,
            previous: Some((seq, "born".to_owned())),
            bases: Bases::default(),
            cursor: 0,
        };
        Ok((note, seq))
    }

    /// The insert at `seq` of a [`Self::born`] note answered under its hosted id, which the note
    /// goes by from now; a later record of the note still queued keeps it on the device.
    pub(super) fn hosted(&mut self, seq: i64) -> Out<()> {
        let hosted = bench_trace::fixture::convex_id(0);
        self.store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: "born",
                expected_commit_seq: seq,
                now_ms: 1,
                outcome: RemoteSettlementOutcome::Applied {
                    ids: vec![RemoteIdMap {
                        table: NOTES.to_owned(),
                        server_document_id: hosted.clone(),
                        local_document_id: self.id.clone(),
                    }],
                    dropped: Vec::new(),
                    schedules: Vec::new(),
                    projections: Vec::new(),
                    revisions: Arc::from(Vec::new()),
                    committed_at: None,
                },
                rows: Some(SettledRows::Stamped {
                    stamp: 1,
                    refused: Vec::new(),
                    archives: false,
                }),
                observed: None,
            })
            .map_err(held)?;
        if self
            .store
            .doc()
            .image(NOTES, &hosted)
            .map_err(held)?
            .is_none()
        {
            return Err(format!(
                "born: the insert's answer did not file the note under {hosted}"
            ));
        }
        self.id = hosted;
        Ok(())
    }

    /// The rows the note's field of `shape` keeps in its window, and whether its row waits
    /// (docs/spec/fields/log.yaml, Unrendered).
    pub(super) fn window(&self, shape: Shape) -> Out<(u64, bool)> {
        self.store
            .fields()
            .window(&self.place_of(shape))
            .map_err(held)
    }

    /// The note's row as a page answer shows it with its held title `title`, before any of its
    /// fields lands.
    pub(super) fn titled(&self, title: &str) -> Out<()> {
        self.paged_with(TITLE, Value::String(title.to_owned()))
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

    pub(super) const fn shape(&self) -> Shape {
        self.shape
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

    pub(super) fn writer(&self) -> Out<Writer> {
        self.store
            .fields()
            .writer()
            .map_err(held)?
            .ok_or_else(|| "shown: the device authored no writer".to_owned())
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

    /// One record writing both of `writes`' fields of the note in one patch, each field's row
    /// queued: one `Sent` a field, the record's mutation, sequence and dot shared.
    pub(super) fn put_both(&mut self, writes: [(Shape, Value); 2]) -> Out<Vec<Sent>> {
        let shapes = [writes[0].0, writes[1].0];
        let patch = Object::from(writes.map(|(shape, value)| (shape.field().to_owned(), value)));
        self.patched(&shapes, vec![patch])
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
            sent.push(Sent {
                mutation: mutation.clone(),
                seq: push.commit_seq,
                dot: push.counter + 1,
                row,
                shown: self.value_of(*shape)?,
            });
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

    fn settle(
        &self,
        sent: &Sent,
        outcome: RemoteSettlementOutcome<'_>,
        rows: SettledRows,
    ) -> Out<()> {
        self.store
            .remote()
            .settlement()
            .write(&RemoteSettlementWrite {
                mutation_id: &sent.mutation,
                expected_commit_seq: sent.seq,
                now_ms: 1,
                outcome,
                rows: Some(rows),
                observed: None,
            })
            .map_err(held)?;
        Ok(())
    }

    fn applied() -> RemoteSettlementOutcome<'static> {
        RemoteSettlementOutcome::Applied {
            ids: Vec::new(),
            dropped: Vec::new(),
            schedules: Vec::new(),
            projections: Vec::new(),
            revisions: Arc::from(Vec::new()),
            committed_at: Some(1),
        }
    }

    /// The deployment ran `sent` as the device did, its row logged at `stamp`.
    pub(super) fn merged(&self, sent: &Sent, stamp: u64) -> Out<()> {
        self.settle(
            sent,
            Self::applied(),
            SettledRows::Stamped {
                stamp,
                refused: Vec::new(),
                archives: false,
            },
        )
    }

    /// The deployment's run of `sent` wrote at head, not the device's row: its answer names no
    /// row, the head row coming by the feed (docs/spec/fields/merge.yaml, Answered).
    pub(super) fn replaced(&self, sent: &Sent) -> Out<()> {
        self.settle(
            sent,
            Self::applied(),
            SettledRows::Stamped {
                stamp: 1,
                refused: Vec::new(),
                archives: true,
            },
        )
    }

    /// docs/spec/fields/log.yaml, Written: the deployment's run of `sent` committed at `stamp` and
    /// did not write `shape`'s field, so its answer refuses the row the record carried there.
    pub(super) fn unwritten(&self, sent: &Sent, stamp: u64, shape: Shape) -> Out<()> {
        self.settle(
            sent,
            Self::applied(),
            SettledRows::Stamped {
                stamp,
                refused: vec![storage::reference(NOTES, &self.id, shape.field())],
                archives: false,
            },
        )
    }

    /// docs/spec/mutations/revisions.yaml, Origin
    pub(super) fn rejected(&self, sent: &Sent) -> Out<()> {
        self.settle(
            sent,
            RemoteSettlementOutcome::Rejected {
                rejection: Rejection::Inadmissible(Refusal::LimitExceeded),
                schedules: Vec::new(),
                targets: vec![RemoteRowTarget {
                    table: NOTES,
                    local_document_id: self.id.as_str().into(),
                    retain: true,
                }],
                projections: Vec::new(),
            },
            SettledRows::Refused {
                data: None,
                reclaimed: false,
            },
        )
    }

    /// The row `sent`'s queued push carries for `shape`'s field now, lowered or not
    /// (docs/spec/fields/log.yaml, Lowered); none once the push left the queue.
    pub(super) fn queued(&self, sent: &Sent, shape: Shape) -> Out<Option<Row>> {
        let Some(push) = self
            .store
            .remote()
            .envelope()
            .push(&sent.mutation)
            .map_err(held)?
        else {
            return Ok(None);
        };
        push.fields
            .iter()
            .find(|field| field.field == shape.field())
            .map(|field| Row::decode(&field.row))
            .transpose()
            .map_err(|_| format!("shown: {}'s queued row does not decode", sent.mutation))
    }

    /// The note's field lands: the last page of a feed answer asked through `up_to`, the bound
    /// its grant holds, carrying no row.
    pub(super) fn landed_at(&mut self, up_to: i64) -> Out<()> {
        self.cursor += 1;
        let tail = Tail {
            rows: Vec::new(),
            prefix: usize::MAX,
            cursor: Some(Cursor {
                ts: self.cursor,
                seq: 0,
            }),
            more: false,
        };
        self.store
            .fields()
            .feed(&self.place(), &tail, Some(up_to))
            .map_err(held)?;
        Ok(())
    }

    /// A feed page of `rows`, the last of its answer unless `more`
    /// (docs/spec/fields/log.yaml, Unrendered).
    pub(super) fn feed(&mut self, rows: &[&Row], more: bool) -> Out<()> {
        let mut bases = std::mem::take(&mut self.bases);
        let fed = self.feed_to(self.shape, &mut bases, rows, more);
        self.bases = bases;
        fed
    }

    /// The last feed page of an answer, each of `rows` with its refused flag.
    pub(super) fn feed_marked(&mut self, rows: &[(&Row, bool)]) -> Out<()> {
        let mut bases = std::mem::take(&mut self.bases);
        let fed = self.fed(self.shape, &mut bases, rows, false);
        self.bases = bases;
        fed
    }

    /// A feed page, each of `rows` with its refused flag, the last of its answer unless `more`,
    /// and what the store answered of it: a driver asks the page again from its cursor unless it
    /// applied whole.
    pub(super) fn feed_answered(&mut self, rows: &[(&Row, bool)], more: bool) -> Out<Fed> {
        self.cursor += 1;
        let mut bases = self.bases.clone();
        let tail = Tail {
            rows: rows
                .iter()
                .map(|(row, refused)| TailRow {
                    row: bases.log(row),
                    refused: *refused,
                })
                .collect(),
            prefix: usize::MAX,
            cursor: Some(Cursor {
                ts: self.cursor,
                seq: 0,
            }),
            more,
        };
        let (fed, ..) = self
            .store
            .fields()
            .feed(&self.place(), &tail, None)
            .map_err(held)?;
        if !matches!(fed, Fed::Wait(_)) {
            self.bases = bases;
        }
        Ok(fed)
    }

    /// A feed page of `rows` to `shape`'s field, spelled against `bases`, that field's own.
    pub(super) fn feed_to(
        &mut self,
        shape: Shape,
        bases: &mut Bases,
        rows: &[&Row],
        more: bool,
    ) -> Out<()> {
        let rows: Vec<_> = rows.iter().map(|row| (*row, false)).collect();
        self.fed(shape, bases, &rows, more)
    }

    fn fed(
        &mut self,
        shape: Shape,
        bases: &mut Bases,
        rows: &[(&Row, bool)],
        more: bool,
    ) -> Out<()> {
        self.cursor += 1;
        let tail = Tail {
            rows: rows
                .iter()
                .map(|(row, refused)| TailRow {
                    row: bases.log(row),
                    refused: *refused,
                })
                .collect(),
            prefix: usize::MAX,
            cursor: Some(Cursor {
                ts: self.cursor,
                seq: 0,
            }),
            more,
        };
        self.store
            .fields()
            .feed(&self.place_of(shape), &tail, None)
            .map_err(held)?;
        Ok(())
    }

    /// What the device's next `rows` read names of the note's fields, each then read as the
    /// driver reads what it follows (docs/spec/fields/feeds.yaml, Tail).
    pub(super) fn follows(&self) -> Out<Vec<Followed>> {
        let fields = self.store.fields();
        let followed = fields.follows(&[(NOTES, self.id.as_str())]).map_err(held)?;
        let places: Vec<_> = followed.iter().map(|field| field.place.clone()).collect();
        fields.reading(&places).map_err(held)?;
        Ok(followed)
    }

    /// The page reading the note's field of `shape` closed: no read follows it.
    pub(super) fn unfollowed(&self, shape: Shape) -> Out<()> {
        self.store
            .fields()
            .unfollowed(&self.place_of(shape))
            .map_err(held)
    }

    /// One `rows` answer's tails of the note's fields, filed in one page write as the driver
    /// files them (docs/spec/fields/feeds.yaml, Tail): each its shape's page of `rows`, spelled
    /// against `bases`, that field's own, ending at `cursor`, read through `up_to`.
    pub(super) fn tails(&mut self, answered: Vec<Answered<'_>>) -> Out<()> {
        let tails = answered
            .into_iter()
            .map(|answer| PageTail {
                table: NOTES.to_owned(),
                row: self.id.clone(),
                field: answer.shape.field().to_owned(),
                tail: Tail {
                    rows: answer
                        .rows
                        .iter()
                        .map(|row| TailRow {
                            row: answer.bases.log(row),
                            refused: false,
                        })
                        .collect(),
                    prefix: usize::MAX,
                    cursor: answer.cursor,
                    more: answer.more,
                },
                up_to: answer.up_to,
                named: Vec::new(),
                walked: false,
            })
            .collect();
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
                projections: Vec::new(),
                holdings: Vec::new(),
                files: Vec::new(),
                received_time: 1,
                results: Vec::new(),
                kept: false,
                stands: false,
                observed: None,
                read_at: None,
                tails,
                landed: Vec::new(),
            })
            .map_err(held)?;
        Ok(())
    }

    /// The body the revision a refusal of `sent` kept holds (`snapshot.rs`, `refused_rev_id`;
    /// `revision.rs`, `rev_local_id`).
    fn archive(&self, sent: &Sent) -> Out<Option<Value>> {
        let mut hasher = Hasher::new(Domain::REFUSED);
        hasher
            .bytes(sent.mutation.as_bytes())
            .bytes(NOTES.as_bytes())
            .bytes(self.id.as_bytes());
        let digest = hasher.finish();
        let mut rev_id = "archive:".to_owned();
        for &byte in &digest[..16] {
            Hex::push(&mut rev_id, byte);
        }
        let mut bits = [0; 16];
        bits.copy_from_slice(&Domain::REVISION_ROW.hash(rev_id.as_bytes())[..16]);
        let id = Minted {
            table: REVISIONS,
            bits,
        }
        .text();
        let Some(Value::Object(revision)) = self.store.doc().image(REVISIONS, &id).map_err(held)?
        else {
            return Ok(None);
        };
        let Some(Value::Bytes(bytes)) = revision.get("value") else {
            return Ok(None);
        };
        match Value::decode(bytes) {
            Ok(Value::Object(row)) => Ok(row.get(self.shape.field()).cloned()),
            _ => Err(format!(
                "shown: {}'s revision decodes as no row",
                sent.mutation
            )),
        }
    }
}

/// `text` with the char drawn at `pick` taken out, or one drawn from `chars` put in at `at`.
fn edited(random: &mut Random, text: &str) -> String {
    let mut chars: Vec<char> = text.chars().collect();
    if !chars.is_empty() && random.next() < 0.3 {
        let at = random.below(chars.len());
        chars.remove(at);
    } else {
        let at = random.below(chars.len() + 1);
        let put = char::from(b'a' + u8::try_from(random.below(26)).unwrap_or_default());
        chars.insert(at, put);
    }
    chars.into_iter().collect()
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

/// docs/spec/fields/log.yaml, Stated: the entry of `row`'s frontier the deployment holding `log`
/// refuses it for: another writer's counter above what the log shows of that writer at no row
/// the log holds, or its own writer's at or past its own dot.
pub(super) fn unstated<'a>(
    log: &(impl Iterator<Item = &'a Row> + Clone),
    row: &Row,
) -> Option<(Writer, u64)> {
    row.frontier
        .entries()
        .iter()
        .find(|(writer, counter)| {
            if *writer == row.writer {
                return *counter >= row.counter;
            }
            let mut held = log.clone().filter(|held| held.writer == *writer);
            let shown = held.clone().map(|held| held.counter).max().unwrap_or(0);
            *counter > shown && !held.any(|held| held.counter == *counter)
        })
        .copied()
}

pub(super) fn engine(error: &sequence::Error) -> String {
    format!("shown: the model: {error}")
}

/// A row `model` commits at `stamp`: `writer`'s `counter`, writing `value`.
pub(super) fn committed(
    model: &mut Fold,
    (writer, counter): (&Writer, u64),
    mint: u64,
    value: &Value,
    stamp: u64,
) -> Out<Row> {
    let frontier = model.frontier();
    let ops = model
        .write(None, (writer, counter), (writer, mint), value)
        .map_err(|error| engine(&error))?;
    model
        .settle(writer, counter, stamp)
        .map_err(|error| engine(&error))?;
    Ok(Row {
        writer: *writer,
        counter,
        stamp,
        frontier,
        ops,
    })
}

fn case(dir: &Path, seed: u32, counted: &mut Shown) -> Out<()> {
    let mut random = Random::new(seed ^ 0x7368_6f77);
    let shape = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let cut = random.next() < CUT;
    let landed = random.next() < LANDED;
    let replaced = random.next() < REPLACED;
    let mut note = Note::new(dir, seed, shape)?;
    let mut model = Fold::new(shape.kind(), Fold::TOP);
    let mut value = shape.empty();
    for _ in 0..=random.below(6) {
        value = shape.edited(&mut random, &value);
    }
    let first = note.put(value)?;
    note.merged(&first, 1)?;
    let writer = note.writer()?;
    let Some(row) = &first.row else {
        return Err("shown: the first write carried no row".to_owned());
    };
    let base = Row {
        stamp: 1,
        ..row.clone()
    };
    model.apply(&base).map_err(|error| engine(&error))?;
    note.feed(&[&base], false)?;
    let answered = note.put(shape.edited(&mut random, &first.shown))?;
    let mut later = Vec::with_capacity(2);
    later.push(note.put(shape.edited(&mut random, &answered.shown))?);
    if cut {
        note = note.cut()?;
        counted.cut += 1;
        let shown = later[0].shown.clone();
        later.push(note.put(shape.edited(&mut random, &shown))?);
    }
    let mut stamp = 2;
    let mut fed = Vec::with_capacity(2);
    if landed {
        let other = Writer([7; sequence::WRITER]);
        let head = model.value(None).map_err(|error| engine(&error))?;
        let theirs = committed(&mut model, (&other, 1), 1, &shape.marked(&head, "o"), stamp)?;
        stamp += 1;
        note.feed(&[&theirs], false)?;
        counted.landed += 1;
    }
    if replaced {
        let at = model.value(None).map_err(|error| engine(&error))?;
        let wrote = shape.marked(&at, "z");
        let head = committed(&mut model, (&writer, answered.dot), MINT, &wrote, stamp)?;
        note.replaced(&answered)?;
        fed.push(head);
        counted.replaced += 1;
    } else {
        note.rejected(&answered)?;
    }
    for sent in &later {
        note.rejected(sent)?;
        let archive = note.archive(sent)?;
        counted.archives += 1;
        if archive.as_ref().map(|archive| shape.compared(archive))
            != Some(shape.compared(&sent.shown))
        {
            return Err(format!(
                "shown: {}'s archive: kept {archive:?}, its write showed {:?}",
                sent.mutation, sent.shown
            ));
        }
    }
    let rows: Vec<&Row> = fed.iter().collect();
    if !rows.is_empty() {
        note.feed(&rows, false)?;
    }
    let want = model.value(None).map_err(|error| engine(&error))?;
    let read = note.value()?;
    if shape.compared(&read) != shape.compared(&want) {
        return Err(format!(
            "shown: the note's head: read {read:?}, the deployment's {want:?}"
        ));
    }
    counted.cases += 1;
    if let Some(held) = counted.shapes.get_mut(shape as usize) {
        *held += 1;
    }
    Ok(())
}

/// The live `revisions` check's keystrokes: a record refused while a later record of the same
/// writer, typed over the first's chars, is pending; the deployment logs the first empty and
/// refused and runs the later at head under its dot, its frontier naming the refused counter
/// (docs/spec/fields/log.yaml, Refused, Written). The feed brings both and the device's note must
/// read as the deployment's (docs/spec/fields/merge.yaml, Ready).
fn over(dir: &Path, seed: u32, counted: &mut Shown) -> Out<()> {
    let mut random = Random::new(seed ^ 0x6f76_6572);
    let shape = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let mut note = Note::new(dir, seed.wrapping_add(1 << 31), shape)?;
    let mut model = Fold::new(shape.kind(), Fold::TOP);
    let mut value = shape.empty();
    for _ in 0..=random.below(6) {
        value = shape.edited(&mut random, &value);
    }
    let first = note.put(value)?;
    note.merged(&first, 1)?;
    let writer = note.writer()?;
    let Some(row) = &first.row else {
        return Err("shown: the first write carried no row".to_owned());
    };
    let base = Row {
        stamp: 1,
        ..row.clone()
    };
    model.apply(&base).map_err(|error| engine(&error))?;
    note.feed(&[&base], false)?;
    let refused = note.put(shape.edited(&mut random, &first.shown))?;
    let later = note.put(shape.edited(&mut random, &refused.shown))?;
    let early = random.next() < 0.5;
    let last = note.put(shape.edited(&mut random, &later.shown))?;
    let Some(sent) = &refused.row else {
        return Err("shown: the refused write carried no row".to_owned());
    };
    let empty = Row {
        stamp: 2,
        ops: Vec::new(),
        ..sent.clone()
    };
    model
        .spend(&writer, refused.dot)
        .map_err(|error| engine(&error))?;
    if early {
        note.feed_marked(&[(&empty, true)])?;
    }
    note.rejected(&refused)?;
    let at = model.value(None).map_err(|error| engine(&error))?;
    let wrote = shape.marked(&at, "z");
    let mut frontier = model.frontier();
    frontier.raise(writer, refused.dot);
    let ops = model
        .write(
            None,
            (&writer, later.dot),
            (&Writer::head(writer, later.dot), 0),
            &wrote,
        )
        .map_err(|error| engine(&error))?;
    model
        .settle(&writer, later.dot, 3)
        .map_err(|error| engine(&error))?;
    let head = Row {
        writer,
        counter: later.dot,
        stamp: 3,
        frontier,
        ops,
    };
    note.replaced(&later)?;
    counted.replaced += 1;
    note.feed_marked(&[(&empty, true), (&head, false)])?;
    let at = model.value(None).map_err(|error| engine(&error))?;
    let wrote = shape.marked(&at, "y");
    let mut frontier = model.frontier();
    frontier.raise(writer, later.dot);
    let ops = model
        .write(
            None,
            (&writer, last.dot),
            (&Writer::head(writer, last.dot), 0),
            &wrote,
        )
        .map_err(|error| engine(&error))?;
    model
        .settle(&writer, last.dot, 4)
        .map_err(|error| engine(&error))?;
    let tail = Row {
        writer,
        counter: last.dot,
        stamp: 4,
        frontier,
        ops,
    };
    note.replaced(&last)?;
    note.feed_marked(&[(&tail, false)])?;
    let want = model.value(None).map_err(|error| engine(&error))?;
    let read = note.value()?;
    if shape.compared(&read) != shape.compared(&want) {
        return Err(format!(
            "shown: over a refused record (early {early}), the note's head: read {read:?}, the deployment's {want:?}"
        ));
    }
    counted.cases += 1;
    if let Some(held) = counted.shapes.get_mut(shape as usize) {
        *held += 1;
    }
    Ok(())
}

/// Seed `seed`'s field-log case: what it counted, and its failure.
pub(super) fn shown(seed: u32) -> (Shown, Option<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-shown-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Shown::default();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        return (counted, Some(format!("shown: threw {error}")));
    }
    let cased = case(&dir, seed, &mut counted).err();
    let overed = over(&dir, seed, &mut counted).err();
    let failed = cased.or(overed);
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}
