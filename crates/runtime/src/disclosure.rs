//! docs/spec/fields/disclosure.yaml, Accessors, Unbuilt, Released

use std::collections::BTreeMap;
use std::ffi::CStr;

use ::value::{Tag, Writer};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::engine::asked;
use crate::port::{Handed, Kind, Root, Stands, asked as op};
use crate::spelling::string;
use crate::value::{Args, Atom, Context, Data, Held, Thrown};

/// docs/spec/fields/disclosure.yaml, Accessors, Released
#[derive(Default)]
pub(crate) struct Disclosure {
    /// docs/spec/fields/disclosure.yaml, Released
    generation: i32,
    run: Run,
}

/// docs/spec/fields/disclosure.yaml, Accessors
type Marked = Vec<(Box<str>, Box<str>)>;

#[derive(Default)]
enum Run {
    #[default]
    Closed,
    Open(Open),
}

impl Run {
    /// docs/spec/fields/disclosure.yaml, Unbuilt
    fn batch(&mut self, at: At) -> Option<(&mut Batch, &mut Marked)> {
        let Self::Open(open) = self else {
            return None;
        };
        Some((open.batches.get_mut(at.batch)?, &mut open.marked))
    }
}

struct Open {
    /// docs/spec/fields/disclosure.yaml, Lazy
    mutation: bool,
    /// docs/spec/fields/disclosure.yaml, Accessors
    marked: Marked,
    batches: Vec<Batch>,
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
struct Batch {
    table: Box<str>,
    rows: Vec<Row>,
    places: FxHashMap<usize, u32>,
    roots: Vec<Option<Unread>>,
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
struct Row {
    held: Held<'static>,
    id: Box<str>,
    time: f64,
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
struct Unread {
    key: Atom<'static>,
    names: Box<[Box<str>]>,
    getter: Held<'static>,
    setter: Held<'static>,
    cells: BTreeMap<u32, Cell>,
    asked: bool,
}

/// docs/spec/fields/disclosure.yaml, Accessors, Unbuilt
enum Cell {
    Unbuilt,
    Carried(Held<'static>),
    Assigned(Option<Held<'static>>),
}

/// docs/spec/fields/disclosure.yaml, Accessors
#[derive(Clone, Copy)]
struct At {
    batch: usize,
    root: usize,
}

/// docs/spec/fields/disclosure.yaml, Accessors, Unbuilt
struct Deed {
    key: Atom<'static>,
    table: Box<str>,
    disclose: Vec<Box<str>>,
    then: Then,
}

/// docs/spec/fields/disclosure.yaml, Accessors, Unbuilt
enum Then {
    Hand(Held<'static>),
    Ask {
        names: Box<[Box<str>]>,
        asking: Vec<u32>,
        ids: Vec<Box<str>>,
        times: Vec<f64>,
        reader: Option<Box<str>>,
    },
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
struct Reply<'c> {
    read: FxHashMap<u32, Held<'c>>,
    pending: FxHashSet<u32>,
}

impl Disclosure {
    /// docs/spec/fields/disclosure.yaml, Released
    pub(crate) fn open(ctx: &Context, kind: Kind) {
        let disclosure = &mut ctx.state().disclosure;
        disclosure.generation = (disclosure.generation + 1) & 0x3fff_ffff;
        disclosure.run = if kind == Kind::Action {
            Run::Closed
        } else {
            Run::Open(Open {
                mutation: kind == Kind::Mutation,
                marked: Vec::new(),
                batches: Vec::new(),
            })
        };
    }

    /// docs/spec/fields/disclosure.yaml, Released
    pub(crate) fn close(&mut self) {
        self.run = Run::Closed;
    }

    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(crate) fn hand(
        ctx: &Context,
        value: &Held<'_>,
        handed: &Handed,
        under: &str,
    ) -> Result<(), ()> {
        let disclosure = &ctx.state().disclosure;
        let generation = disclosure.generation;
        let Run::Open(open) = &disclosure.run else {
            return Ok(());
        };
        let width = handed.roots.len();
        if width == 0
            || (open.mutation && !handed.stands.contains(&Stands::Unbuilt))
            || !value.is_object()
        {
            return Ok(());
        }
        let documents = documents(value, under);
        let Run::Open(open) = &ctx.state().disclosure.run else {
            return Ok(());
        };
        let batch = open.batches.len();
        let mut made = Batch {
            table: handed.table.as_str().into(),
            rows: Vec::new(),
            places: FxHashMap::default(),
            roots: (0..width).map(|_| None).collect(),
        };
        let laid = made.lay(ctx, generation, batch, handed, &documents);
        if let Run::Open(open) = &mut ctx.state().disclosure.run {
            open.batches.push(made);
        }
        laid
    }

    /// docs/spec/fields/disclosure.yaml, Released
    fn holds(&self, generation: usize, batch: usize) -> bool {
        usize::try_from(self.generation).ok() == Some(generation)
            && matches!(&self.run, Run::Open(open) if open.batches.len() > batch)
    }

    /// docs/spec/fields/disclosure.yaml, Accessors
    fn place(&self, at: At, address: usize) -> Option<u32> {
        match &self.run {
            Run::Open(open) => open.batches.get(at.batch)?.places.get(&address).copied(),
            Run::Closed => None,
        }
    }

    /// docs/spec/fields/disclosure.yaml, Unbuilt
    fn assign(&mut self, at: At, address: usize) -> Option<Atom<'static>> {
        let (batch, _) = self.run.batch(at)?;
        let unread = batch.roots.get_mut(at.root)?.as_mut()?;
        if let Some(&place) = batch.places.get(&address) {
            unread.assign(place);
        }
        Some(unread.key.dup())
    }

    /// docs/spec/fields/disclosure.yaml, Accessors, Unbuilt
    fn take(&mut self, at: At, place: Option<u32>, own: Option<Box<str>>) -> Option<Deed> {
        let (batch, marked) = self.run.batch(at)?;
        let unread = batch.roots.get_mut(at.root)?.as_mut()?;
        let table = batch.table.clone();
        let disclose = unmarked(marked, &table, &unread.names);
        let key = unread.key.dup();
        let then = if let Some(value) = place.and_then(|place| unread.carried(place)) {
            Then::Hand(value)
        } else {
            let reader = place
                .and_then(|place| batch.rows.get(place as usize))
                .map(|row| row.id.clone())
                .or(own);
            let asking = unread.asking(&batch.rows, reader.as_deref());
            let (ids, times) = asking
                .iter()
                .map(|&at| {
                    batch
                        .rows
                        .get(at as usize)
                        .map_or_default(|row| (row.id.clone(), row.time))
                })
                .unzip();
            Then::Ask {
                names: unread.names.clone(),
                asking,
                ids,
                times,
                reader,
            }
        };
        Some(Deed {
            key,
            table,
            disclose,
            then,
        })
    }

    /// docs/spec/fields/disclosure.yaml, Unbuilt
    fn fill(
        &mut self,
        ctx: &Context,
        at: At,
        place: Option<u32>,
        asking: &[u32],
        mut reply: Reply<'_>,
    ) -> Option<bool> {
        let (batch, _) = self.run.batch(at)?;
        let unread = batch.roots.get_mut(at.root)?.as_mut()?;
        for (at, cell) in std::mem::take(&mut unread.cells) {
            let built = asking.binary_search(&at).is_ok() && !reply.pending.contains(&at);
            let value = match (cell, built) {
                (Cell::Carried(value), _) => value,
                (Cell::Unbuilt, true) => reply
                    .read
                    .remove(&at)
                    .map_or_else(|| ctx.undefined().keep(), Held::keep),
                (cell @ (Cell::Unbuilt | Cell::Assigned(_)), _) => {
                    unread.cells.insert(at, cell);
                    continue;
                }
            };
            if place.is_some_and(|place| place != at) {
                unread.cells.insert(at, Cell::Carried(value));
            } else if let Some(row) = batch.rows.get(at as usize) {
                give(&row.held, &unread.key, value);
            }
        }
        let left = place.and_then(|place| unread.cells.get(&place));
        Some(!matches!(left, Some(Cell::Unbuilt | Cell::Carried(_))))
    }
}

impl Batch {
    /// docs/spec/fields/disclosure.yaml, Accessors
    fn lay(
        &mut self,
        ctx: &Context,
        generation: i32,
        batch: usize,
        handed: &Handed,
        documents: &[Held<'_>],
    ) -> Result<(), ()> {
        let width = handed.roots.len();
        for (index, row) in documents.iter().enumerate() {
            let Some((id, time)) = identity(row) else {
                continue;
            };
            let place = u32::try_from(self.rows.len()).map_err(|_| ())?;
            let stands = |at: usize| {
                handed
                    .stands
                    .get(index * width + at)
                    .copied()
                    .unwrap_or(Stands::Absent)
            };
            if (0..width).all(|at| stands(at) == Stands::Absent) {
                continue;
            }
            self.places.insert(row.address(), place);
            self.rows.push(Row {
                held: row.dup().keep(),
                id,
                time,
            });
            for (at, (root, slot)) in handed.roots.iter().zip(&mut self.roots).enumerate() {
                let stands = stands(at);
                if stands == Stands::Absent {
                    continue;
                }
                let unread = match slot {
                    Some(unread) => unread,
                    None => slot.insert(
                        Unread::new(ctx, generation, At { batch, root: at }, &handed.table, root)
                            .ok_or(())?,
                    ),
                };
                unread.lay(row, place, stands)?;
            }
        }
        Ok(())
    }
}

impl Unread {
    fn new(ctx: &Context, generation: i32, at: At, table: &str, root: &Root) -> Option<Self> {
        let at_batch = i32::try_from(at.batch).ok()?;
        let at_root = i32::try_from(at.root).ok()?;
        let key = ctx.atom(&root.key)?;
        let data = [
            ctx.number(f64::from(generation)),
            ctx.number(f64::from(at_batch)),
            ctx.number(f64::from(at_root)),
            ctx.string(table).ok()?,
            ctx.string(&root.key).ok()?,
            ctx.strings(root.names.iter().map(String::as_str)).ok()?,
        ];
        let getter = ctx.closure(0, Data::Get, data.each_ref()).ok()?;
        let setter = ctx.closure(1, Data::Set, data.each_ref()).ok()?;
        Some(Self {
            key: key.keep(),
            names: root.names.iter().map(|name| name.as_str().into()).collect(),
            getter: getter.keep(),
            setter: setter.keep(),
            cells: BTreeMap::new(),
            asked: false,
        })
    }

    /// docs/spec/fields/disclosure.yaml, Accessors
    fn lay(&mut self, row: &Held<'_>, place: u32, stands: Stands) -> Result<(), ()> {
        self.cells.insert(place, Cell::Unbuilt);
        if stands == Stands::Held {
            let value = row.get_atom(&self.key).map_err(|Thrown| ())?;
            self.cells.insert(place, Cell::Carried(value.keep()));
        }
        row.accessor(&self.key, self.getter.dup(), self.setter.dup())
            .map_err(|Thrown| ())
    }

    /// docs/spec/fields/disclosure.yaml, Unbuilt
    fn assign(&mut self, place: u32) {
        let kept = self.carried(place);
        self.cells.insert(place, Cell::Assigned(kept));
    }

    /// docs/spec/fields/disclosure.yaml, Accessors
    fn carried(&mut self, place: u32) -> Option<Held<'static>> {
        let (value, left) = match self.cells.remove(&place)? {
            Cell::Carried(value) => (Some(value), None),
            Cell::Assigned(kept) => (kept, Some(Cell::Assigned(None))),
            Cell::Unbuilt => (None, Some(Cell::Unbuilt)),
        };
        self.cells.extend(left.map(|cell| (place, cell)));
        value
    }

    /// docs/spec/fields/disclosure.yaml, Unbuilt
    fn asking(&mut self, rows: &[Row], reader: Option<&str>) -> Vec<u32> {
        let mut asking = Vec::new();
        for (&at, cell) in &self.cells {
            let id = rows.get(at as usize).map_or_default(|row| &*row.id);
            if matches!(cell, Cell::Unbuilt) && (!self.asked || Some(id) == reader) {
                asking.push(at);
            }
        }
        self.asked = true;
        asking
    }
}

fn documents<'c>(value: &Held<'c>, under: &str) -> Vec<Held<'c>> {
    let Some(held) = value
        .ctx()
        .atom(under)
        .and_then(|under| value.get_atom(&under).ok())
    else {
        return Vec::new();
    };
    held.items().unwrap_or_else(|| vec![held])
}

fn identity(row: &Held<'_>) -> Option<(Box<str>, f64)> {
    if !row.is_object() || row.is_array() {
        return None;
    }
    let id = row.get(c"_id");
    let time = row.get(c"_creationTime");
    let (Ok(id), Ok(time)) = (id, time) else {
        return None;
    };
    if !id.is_string() || !time.is_number() {
        return None;
    }
    let at = time.to_number().ok()?;
    string(&id).map(|id| (id.into_boxed_str(), at))
}

fn int(value: &Held<'_>) -> Option<usize> {
    value.int32().and_then(|value| usize::try_from(value).ok())
}

/// docs/spec/fields/disclosure.yaml, Accessors
fn give(row: &Held<'_>, key: &Atom<'_>, value: Held<'_>) {
    if row.set_atom(key, value).is_err() {
        row.ctx().swallow();
    }
}

/// docs/spec/fields/disclosure.yaml, Accessors, Released
struct Accessed {
    live: Option<At>,
}

/// docs/spec/fields/disclosure.yaml, Accessors, Released
fn accessed(ctx: &Context, this: &Held<'_>, data: Args<'_>) -> Option<Accessed> {
    if !this.is_object() {
        return None;
    }
    let (Some(generation), Some(batch), Some(root)) =
        (int(&data.get(0)), int(&data.get(1)), int(&data.get(2)))
    else {
        return None;
    };
    let live = ctx
        .state()
        .disclosure
        .holds(generation, batch)
        .then_some(At { batch, root });
    Some(Accessed { live })
}

/// docs/spec/fields/disclosure.yaml, Accessors
pub(crate) fn get<'c>(
    ctx: &'c Context,
    this: &Held<'c>,
    data: Args<'c>,
) -> Result<Held<'c>, Thrown> {
    let Some(Accessed { live }) = accessed(ctx, this, data) else {
        return Ok(ctx.undefined());
    };
    let taken = match live {
        Some(at) => take(ctx, this, at),
        None => kept(this, &data.get(3), &data.get(4), &data.get(5)),
    };
    match taken {
        Ok(Some(key)) => this.get_atom(&key),
        Ok(None) => Ok(ctx.undefined()),
        Err(()) => Err(Thrown),
    }
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
pub(crate) fn set<'c>(
    ctx: &'c Context,
    this: &Held<'c>,
    args: Args<'c>,
    data: Args<'c>,
) -> Held<'c> {
    let Some(Accessed { live }) = accessed(ctx, this, data) else {
        return ctx.undefined();
    };
    let value = args.get(0).dup();
    let key = live
        .and_then(|at| ctx.state().disclosure.assign(at, this.address()))
        .or_else(|| ctx.atom_of(&data.get(4)));
    if let Some(key) = key {
        give(this, &key, value);
    }
    ctx.undefined()
}

/// docs/spec/fields/disclosure.yaml, Accessors, Unbuilt
fn take(ctx: &Context, this: &Held<'_>, at: At) -> Result<Option<Atom<'static>>, ()> {
    let place = ctx.state().disclosure.place(at, this.address());
    let own = match place {
        Some(_) => None,
        None => identity(this).map(|(id, _)| id),
    };
    let Some(Deed {
        key,
        table,
        disclose: names,
        then,
    }) = ctx.state().disclosure.take(at, place, own)
    else {
        return Ok(None);
    };
    match then {
        Then::Hand(value) => {
            give(this, &key, value);
            disclose(ctx, &table, &names)?;
            Ok(Some(key))
        }
        Then::Ask {
            names: fields,
            asking,
            ids,
            times,
            reader,
        } => {
            disclose(ctx, &table, &names)?;
            let reply = if asking.is_empty() {
                Reply {
                    read: FxHashMap::default(),
                    pending: FxHashSet::default(),
                }
            } else {
                let answer = built(ctx, &table, &ids, &times, &fields, reader.as_deref())?;
                answered(&answer, &asking)
            };
            let reading = ctx.state().disclosure.fill(ctx, at, place, &asking, reply);
            Ok((reading == Some(true)).then_some(key))
        }
    }
}

fn unmarked(
    marked: &mut Vec<(Box<str>, Box<str>)>,
    table: &str,
    names: &[Box<str>],
) -> Vec<Box<str>> {
    let unmarked: Vec<Box<str>> = names
        .iter()
        .filter(|name| {
            !marked
                .iter()
                .any(|(at, field)| &**at == table && field == *name)
        })
        .cloned()
        .collect();
    for name in &unmarked {
        marked.push((table.into(), name.clone()));
    }
    unmarked
}

/// docs/spec/fields/disclosure.yaml, Released
fn kept<'c>(
    this: &Held<'c>,
    table: &Held<'_>,
    key: &Held<'_>,
    names: &Held<'_>,
) -> Result<Option<Atom<'c>>, ()> {
    let ctx = this.ctx();
    let Some(table) = string(table) else {
        return Ok(None);
    };
    let names: Vec<Box<str>> = names
        .items()
        .unwrap_or_default()
        .iter()
        .filter_map(|name| string(name).map(String::into_boxed_str))
        .collect();
    disclose(ctx, &table, &names)?;
    let Some((id, time)) = identity(this) else {
        return Ok(None);
    };
    let answer = built(
        ctx,
        &table,
        std::slice::from_ref(&id),
        &[time],
        &names,
        Some(&id),
    )?;
    let mut read = answered(&answer, &[0]).read;
    let Some(value) = read.remove(&0) else {
        return Ok(None);
    };
    let Some(atom) = ctx.atom_of(key) else {
        return Ok(None);
    };
    give(this, &atom, value);
    Ok(Some(atom))
}

/// docs/spec/fields/disclosure.yaml, Accessors
fn disclose(ctx: &Context, table: &str, fields: &[Box<str>]) -> Result<(), ()> {
    for field in fields {
        let mut out = Writer::new();
        out.byte(Tag::OBJECT);
        out.count(2);
        out.str("field");
        out.byte(Tag::STRING);
        out.str(field);
        out.str("table");
        out.byte(Tag::STRING);
        out.str(table);
        asked(ctx, op::DISCLOSE, &out.finish()).map_err(|Thrown| ())?;
    }
    Ok(())
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
fn built<'c>(
    ctx: &'c Context,
    table: &str,
    ids: &[Box<str>],
    times: &[f64],
    names: &[Box<str>],
    reader: Option<&str>,
) -> Result<Held<'c>, ()> {
    let mut out = Writer::new();
    out.byte(Tag::OBJECT);
    out.count(4 + usize::from(reader.is_some()));
    out.str("fields");
    out.byte(Tag::ARRAY);
    out.count(names.len());
    for name in names {
        out.byte(Tag::STRING);
        out.str(name);
    }
    out.str("ids");
    out.byte(Tag::ARRAY);
    out.count(ids.len());
    for id in ids {
        ::value::Value::string(&mut out, id);
    }
    if let Some(reader) = reader {
        out.str("read");
        ::value::Value::string(&mut out, reader);
    }
    out.str("table");
    out.byte(Tag::STRING);
    out.str(table);
    out.str("times");
    out.byte(Tag::ARRAY);
    out.count(times.len());
    for time in times {
        out.byte(Tag::FLOAT64);
        out.f64(*time);
    }
    asked(ctx, op::BUILT, &out.finish()).map_err(|Thrown| ())
}

fn answered<'c>(answer: &Held<'c>, asking: &[u32]) -> Reply<'c> {
    let listed = |key: &CStr| {
        answer
            .get(key)
            .map_or_else(|Thrown| None, |list| list.items())
            .unwrap_or_default()
    };
    let place = |value: Held<'c>| int(&value).and_then(|at| asking.get(at).copied());
    let at: Vec<Option<u32>> = listed(c"at").into_iter().map(place).collect();
    let mut read = FxHashMap::default();
    for (value, at) in listed(c"values").into_iter().zip(at) {
        if let Some(at) = at {
            read.insert(at, value);
        }
    }
    let pending = listed(c"pending").into_iter().filter_map(place).collect();
    Reply { read, pending }
}
