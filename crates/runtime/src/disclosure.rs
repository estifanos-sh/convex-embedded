//! docs/spec/fields/disclosure.yaml, Accessors, Unbuilt, Released

use std::collections::BTreeSet;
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

#[derive(Default)]
enum Run {
    #[default]
    Closed,
    Open(Open),
}

struct Open {
    /// docs/spec/fields/disclosure.yaml, Lazy
    mutation: bool,
    /// docs/spec/fields/disclosure.yaml, Accessors
    marked: Vec<(Box<str>, Box<str>)>,
    batches: Vec<Batch>,
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
struct Batch {
    table: Box<str>,
    rows: Vec<Held<'static>>,
    ids: Vec<Box<str>>,
    times: Vec<f64>,
    places: FxHashMap<usize, u32>,
    roots: Vec<Option<Unread>>,
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
struct Unread {
    key: Atom<'static>,
    names: Box<[Box<str>]>,
    getter: Held<'static>,
    setter: Held<'static>,
    rows: BTreeSet<u32>,
    carried: FxHashMap<u32, Held<'static>>,
    assigned: FxHashSet<u32>,
    asked: bool,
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
            ids: Vec::new(),
            times: Vec::new(),
            places: FxHashMap::default(),
            roots: (0..width).map(|_| None).collect(),
        };
        let mut failed = false;
        for (index, row) in documents.iter().enumerate() {
            if failed {
                break;
            }
            let Some((id, time)) = identity(row) else {
                continue;
            };
            let Ok(place) = u32::try_from(made.rows.len()) else {
                failed = true;
                break;
            };
            let mut held = false;
            for (at, root) in handed.roots.iter().enumerate() {
                let stands = handed
                    .stands
                    .get(index * width + at)
                    .copied()
                    .unwrap_or(Stands::Absent);
                if stands == Stands::Absent {
                    continue;
                }
                held = true;
                let Some(unread) = made.roots.get_mut(at) else {
                    continue;
                };
                if unread.is_none() {
                    let Some(new) = Unread::new(ctx, generation, batch, at, &handed.table, root)
                    else {
                        failed = true;
                        break;
                    };
                    *unread = Some(new);
                }
                let Some(unread) = unread.as_mut() else {
                    continue;
                };
                unread.rows.insert(place);
                if (stands == Stands::Held && carry(row, unread, place).is_err())
                    || row
                        .accessor(&unread.key, unread.getter.dup(), unread.setter.dup())
                        .is_err()
                {
                    failed = true;
                    break;
                }
            }
            if held {
                made.places.insert(row.address(), place);
                made.rows.push(row.dup().keep());
                made.ids.push(id);
                made.times.push(time);
            }
        }
        if let Run::Open(open) = &mut ctx.state().disclosure.run {
            open.batches.push(made);
        }
        if failed { Err(()) } else { Ok(()) }
    }
}

impl Unread {
    fn new(
        ctx: &Context,
        generation: i32,
        batch: usize,
        at: usize,
        table: &str,
        root: &Root,
    ) -> Option<Self> {
        let at_batch = i32::try_from(batch).ok()?;
        let at_root = i32::try_from(at).ok()?;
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
            rows: BTreeSet::new(),
            carried: FxHashMap::default(),
            assigned: FxHashSet::default(),
            asked: false,
        })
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
    if held.is_array() {
        held.items()
    } else {
        vec![held]
    }
}

/// docs/spec/fields/disclosure.yaml, Accessors
fn carry(row: &Held<'_>, unread: &mut Unread, place: u32) -> Result<(), Thrown> {
    let value = row.get_atom(&unread.key)?;
    unread.carried.insert(place, value.keep());
    Ok(())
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

pub(crate) fn access<'c>(
    ctx: &'c Context,
    set: bool,
    this: &Held<'c>,
    args: Args<'c>,
    data: Args<'c>,
) -> Result<Held<'c>, Thrown> {
    if !this.is_object() {
        return Ok(ctx.undefined());
    }
    let (Some(generation), Some(batch), Some(root)) =
        (int(&data.get(0)), int(&data.get(1)), int(&data.get(2)))
    else {
        return Ok(ctx.undefined());
    };
    let current = {
        let disclosure = &ctx.state().disclosure;
        usize::try_from(disclosure.generation).ok() == Some(generation)
            && matches!(&disclosure.run, Run::Open(open) if open.batches.len() > batch)
    };
    if set {
        let value = args.get(0).dup();
        assign(this, value, current.then_some((batch, root)), &data.get(4));
        return Ok(ctx.undefined());
    }
    let taken = if current {
        take(ctx, this, batch, root)
    } else {
        kept(this, &data.get(3), &data.get(4), &data.get(5))
    };
    match taken {
        Ok(Some(key)) => this.get_atom(&key),
        Ok(None) => Ok(ctx.undefined()),
        Err(()) => Err(Thrown),
    }
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
fn assign(this: &Held<'_>, value: Held<'_>, current: Option<(usize, usize)>, key: &Held<'_>) {
    let ctx = this.ctx();
    let unread = current.and_then(|(batch, root)| {
        let Run::Open(open) = &mut ctx.state().disclosure.run else {
            return None;
        };
        let batch = open.batches.get_mut(batch)?;
        let unread = batch.roots.get_mut(root)?.as_mut()?;
        if let Some(&place) = batch.places.get(&this.address()) {
            unread.assigned.insert(place);
        }
        Some(unread.key.dup())
    });
    if let Some(key) = unread {
        give(this, &key, value);
    } else if let Some(key) = ctx.atom_of(key) {
        give(this, &key, value);
    }
}

/// docs/spec/fields/disclosure.yaml, Accessors, Unbuilt
fn take(
    ctx: &Context,
    this: &Held<'_>,
    batch: usize,
    root: usize,
) -> Result<Option<Atom<'static>>, ()> {
    let place = match &ctx.state().disclosure.run {
        Run::Open(open) => open
            .batches
            .get(batch)
            .and_then(|batch| batch.places.get(&this.address()).copied()),
        Run::Closed => None,
    };
    let own = if place.is_none() {
        identity(this).map(|(id, _)| id)
    } else {
        None
    };
    let Run::Open(open) = &mut ctx.state().disclosure.run else {
        return Ok(None);
    };
    let Some(handed) = open.batches.get_mut(batch) else {
        return Ok(None);
    };
    let Some(Some(unread)) = handed.roots.get_mut(root) else {
        return Ok(None);
    };
    let table = handed.table.clone();
    let names = unread.names.clone();
    let key = unread.key.dup();
    let unmarked = unmarked(&mut open.marked, &table, &names);
    if let Some(place) = place
        && let Some(carried) = unread.carried.remove(&place)
    {
        unread.rows.remove(&place);
        hand_over(&handed.rows, place, &key, carried);
        for name in &unmarked {
            disclose(ctx, &table, name)?;
        }
        return Ok(Some(key));
    }
    let reader: Option<Box<str>> = place
        .and_then(|place| handed.ids.get(place as usize).cloned())
        .or(own);
    let (asking, unasked) = asking(unread, &handed.ids, reader.as_deref());
    let ids: Vec<Box<str>> = asking
        .iter()
        .map(|&at| handed.ids.get(at as usize).cloned().unwrap_or_default())
        .collect();
    let times: Vec<f64> = asking
        .iter()
        .map(|&at| handed.times.get(at as usize).copied().unwrap_or_default())
        .collect();
    for name in &unmarked {
        disclose(ctx, &table, name)?;
    }
    let (mut read, pending) = if asking.is_empty() {
        Default::default()
    } else {
        let answer = built(ctx, &table, &ids, &times, &names, reader.as_deref())?;
        answered(&answer, &asking)
    };
    let mut reading = None;
    if let Run::Open(open) = &mut ctx.state().disclosure.run
        && let Some(handed) = open.batches.get_mut(batch)
        && let Some(Some(unread)) = handed.roots.get_mut(root)
    {
        let mut left = BTreeSet::new();
        for at in std::mem::take(&mut unread.rows) {
            if unread.assigned.contains(&at) {
                continue;
            }
            if pending.contains(&at) || unasked.contains(&at) {
                left.insert(at);
                continue;
            }
            let carried = match read.remove(&at) {
                Some(value) => value,
                None => unread
                    .carried
                    .remove(&at)
                    .unwrap_or_else(|| ctx.undefined().keep()),
            };
            if place.is_some_and(|place| place != at) {
                unread.carried.insert(at, carried.keep());
                left.insert(at);
            } else {
                hand_over(&handed.rows, at, &key, carried);
            }
        }
        reading = Some(place.is_none_or(|place| !left.contains(&place)));
        unread.rows = left;
    }
    Ok((reading == Some(true)).then_some(key))
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
fn asking(
    unread: &mut Unread,
    ids: &[Box<str>],
    reader: Option<&str>,
) -> (Vec<u32>, FxHashSet<u32>) {
    let mut asking = Vec::new();
    let mut unasked = FxHashSet::default();
    for &at in &unread.rows {
        if unread.assigned.contains(&at) || unread.carried.contains_key(&at) {
            continue;
        }
        let id = ids.get(at as usize).map_or_default(|id| &**id);
        if unread.asked && Some(id) != reader {
            unasked.insert(at);
            continue;
        }
        asking.push(at);
    }
    unread.asked = true;
    (asking, unasked)
}

/// docs/spec/fields/disclosure.yaml, Accessors
fn hand_over(rows: &[Held<'_>], at: u32, key: &Atom<'_>, value: Held<'_>) {
    if let Some(row) = rows.get(at as usize) {
        give(row, key, value);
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
        .iter()
        .filter_map(|name| string(name).map(String::into_boxed_str))
        .collect();
    for name in &names {
        disclose(ctx, &table, name)?;
    }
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
    let (mut read, _) = answered(&answer, &[0]);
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
fn disclose(ctx: &Context, table: &str, field: &str) -> Result<(), ()> {
    let mut out = Writer::new();
    out.byte(Tag::OBJECT);
    out.count(2);
    out.str("field");
    out.byte(Tag::STRING);
    out.str(field);
    out.str("table");
    out.byte(Tag::STRING);
    out.str(table);
    asked(ctx, op::DISCLOSE, &out.finish())
        .map(drop)
        .map_err(|Thrown| ())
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

fn answered<'c>(answer: &Held<'c>, asking: &[u32]) -> (FxHashMap<u32, Held<'c>>, FxHashSet<u32>) {
    let listed = |key: &CStr| {
        answer
            .get(key)
            .map_or_else(|Thrown| Vec::new(), |list| list.items())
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
    (read, pending)
}
