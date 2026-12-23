//! docs/spec/fields/disclosure.yaml, Accessors, Unbuilt, Released

use std::ffi::c_int;

use std::collections::BTreeSet;

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Tag, Value, Writer};

use crate::engine::{asked, rebuilt, state};
use crate::port::{Handed, Kind, Stands, asked as op};
use crate::sys::{self, JSAtom, JSContext, JSValue};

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
    /// docs/spec/sync/pages.yaml, Unreturned
    handed: FxHashMap<usize, usize>,
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
struct Batch {
    table: Box<str>,
    rows: Vec<JSValue>,
    ids: Vec<Box<str>>,
    times: Vec<f64>,
    places: FxHashMap<usize, u32>,
    roots: Vec<Option<Unread>>,
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
struct Unread {
    key: JSAtom,
    root: Box<str>,
    names: Box<[Box<str>]>,
    getter: JSValue,
    setter: JSValue,
    rows: BTreeSet<u32>,
    carried: FxHashMap<u32, Carried>,
    assigned: FxHashSet<u32>,
    /// docs/spec/sync/pages.yaml, Unreturned
    read: FxHashMap<u32, Box<[u8]>>,
    asked: bool,
}

/// docs/spec/sync/pages.yaml, Unreturned
struct Carried {
    value: JSValue,
    bytes: Box<[u8]>,
}

impl Default for Carried {
    fn default() -> Self {
        Self {
            value: JSValue::UNDEFINED,
            bytes: Box::default(),
        }
    }
}

const GET: c_int = 0;
const SET: c_int = 1;

impl Disclosure {
    /// docs/spec/fields/disclosure.yaml, Released
    pub(crate) fn open(ctx: *mut JSContext, kind: Kind) {
        let disclosure = &mut state(ctx).disclosure;
        let ended = std::mem::take(&mut disclosure.run);
        disclosure.generation = (disclosure.generation + 1) & 0x3fff_ffff;
        if kind != Kind::Action {
            disclosure.run = Run::Open(Open {
                mutation: kind == Kind::Mutation,
                marked: Vec::new(),
                batches: Vec::new(),
                handed: FxHashMap::default(),
            });
        }
        release(ctx, ended);
    }

    /// docs/spec/fields/disclosure.yaml, Released
    pub(crate) fn close(ctx: *mut JSContext) {
        let ended = std::mem::take(&mut state(ctx).disclosure.run);
        release(ctx, ended);
    }

    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(crate) fn hand(
        ctx: *mut JSContext,
        value: JSValue,
        handed: &Handed,
        under: &str,
        bytes: (&[u8], bool),
    ) -> Result<(), ()> {
        let disclosure = &state(ctx).disclosure;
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
        let documents = documents(ctx, value, under);
        let copies = copies(bytes, under, open.mutation, handed);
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
        for (index, &row) in documents.iter().enumerate() {
            if failed {
                break;
            }
            let Some((id, time)) = identity(ctx, row) else {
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
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                unsafe {
                    if stands == Stands::Held {
                        carry(ctx, row, unread, place, (copies.get(index), &root.key));
                    }
                    if sys::JS_DefinePropertyGetSet(
                        ctx,
                        row,
                        unread.key,
                        sys::JS_DupValue(ctx, unread.getter),
                        sys::JS_DupValue(ctx, unread.setter),
                        sys::JS_PROP_CONFIGURABLE_ENUMERABLE,
                    ) < 0
                    {
                        failed = true;
                        break;
                    }
                }
            }
            if held {
                made.places.insert(row.ptr() as usize, place);
                // SAFETY: docs/spec/runtime/engine.yaml, Freed
                made.rows.push(unsafe { sys::JS_DupValue(ctx, row) });
                made.ids.push(id);
                made.times.push(time);
            }
        }
        for row in documents {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, row) };
        }
        match &mut state(ctx).disclosure.run {
            Run::Open(open) => {
                open.handed
                    .extend(made.places.keys().map(|&row| (row, batch)));
                open.batches.push(made);
            }
            Run::Closed => free(ctx, made),
        }
        if failed { Err(()) } else { Ok(()) }
    }
}

impl Unread {
    fn new(
        ctx: *mut JSContext,
        generation: i32,
        batch: usize,
        at: usize,
        table: &str,
        root: &crate::port::Root,
    ) -> Option<Self> {
        let at_batch = i32::try_from(batch).ok()?;
        let at_root = i32::try_from(at).ok()?;
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe {
            let key = sys::JS_NewAtomLen(ctx, root.key.as_ptr().cast(), root.key.len());
            if key == 0 {
                return None;
            }
            let names: Vec<JSValue> = root.names.iter().map(|name| text(ctx, name)).collect();
            let mut data = [
                JSValue::number(f64::from(generation)),
                JSValue::number(f64::from(at_batch)),
                JSValue::number(f64::from(at_root)),
                text(ctx, table),
                text(ctx, &root.key),
                sys::JS_NewArrayFrom(
                    ctx,
                    c_int::try_from(names.len()).unwrap_or(0),
                    names.as_ptr(),
                ),
            ];
            let getter = sys::JS_NewCFunctionData(ctx, access, 0, GET, 6, data.as_mut_ptr());
            let setter = sys::JS_NewCFunctionData(ctx, access, 1, SET, 6, data.as_mut_ptr());
            for value in data {
                sys::JS_FreeValue(ctx, value);
            }
            if getter.is_exception() || setter.is_exception() {
                sys::JS_FreeValue(ctx, getter);
                sys::JS_FreeValue(ctx, setter);
                sys::JS_FreeAtom(ctx, key);
                return None;
            }
            Some(Self {
                key,
                root: root.key.as_str().into(),
                names: root.names.iter().map(|name| name.as_str().into()).collect(),
                getter,
                setter,
                rows: BTreeSet::new(),
                carried: FxHashMap::default(),
                assigned: FxHashSet::default(),
                read: FxHashMap::default(),
                asked: false,
            })
        }
    }
}

fn documents(ctx: *mut JSContext, value: JSValue, under: &str) -> Vec<JSValue> {
    let mut name = Vec::with_capacity(under.len() + 1);
    name.extend_from_slice(under.as_bytes());
    name.push(0);
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        let held = sys::JS_GetPropertyStr(ctx, value, name.as_ptr().cast());
        if !sys::JS_IsArray(held) {
            return vec![held];
        }
        let out = items(ctx, held, None);
        sys::JS_FreeValue(ctx, held);
        out
    }
}

/// docs/spec/fields/disclosure.yaml, Accessors
fn carry(
    ctx: *mut JSContext,
    row: JSValue,
    unread: &mut Unread,
    place: u32,
    (copy, key): (Option<&Value>, &str),
) {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let value = unsafe { sys::JS_GetProperty(ctx, row, unread.key) };
    let bytes = copy
        .and_then(|document| document.get(key))
        .map_or_default(|field| field.encode().into_boxed_slice());
    unread.carried.insert(place, Carried { value, bytes });
}

/// docs/spec/sync/pages.yaml, Unreturned
fn copies((bytes, row): (&[u8], bool), under: &str, mutation: bool, handed: &Handed) -> Vec<Value> {
    if mutation || !handed.stands.contains(&Stands::Held) {
        return Vec::new();
    }
    let Ok(decoded) = Value::decode(bytes) else {
        return Vec::new();
    };
    let held = if row {
        decoded
    } else {
        match decoded {
            Value::Object(mut object) => object.remove(under).unwrap_or(Value::Null),
            _ => Value::Null,
        }
    };
    match held {
        Value::Array(items) => items,
        held => vec![held],
    }
}

/// docs/spec/sync/pages.yaml, Unreturned
fn valued(bytes: &[u8], asking: &[u32], copying: bool) -> FxHashMap<u32, Box<[u8]>> {
    if !copying {
        return FxHashMap::default();
    }
    let Ok(decoded) = Value::decode(bytes) else {
        return FxHashMap::default();
    };
    let (Some(Value::Array(at)), Some(Value::Array(values))) =
        (decoded.get("at"), decoded.get("values"))
    else {
        return FxHashMap::default();
    };
    at.iter()
        .zip(values)
        .filter_map(|(at, value)| {
            let Value::Float64(at) = at else {
                return None;
            };
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "docs/spec/fields/disclosure.yaml, Unbuilt"
            )]
            let index = *at as usize;
            Some((*asking.get(index)?, value.encode().into_boxed_slice()))
        })
        .collect()
}

fn identity(ctx: *mut JSContext, row: JSValue) -> Option<(Box<str>, f64)> {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        if !row.is_object() || sys::JS_IsArray(row) {
            return None;
        }
        let id = sys::JS_GetPropertyStr(ctx, row, c"_id".as_ptr());
        let time = sys::JS_GetPropertyStr(ctx, row, c"_creationTime".as_ptr());
        let read = if id.is_string() && matches!(time.tag(), sys::JS_TAG_INT | sys::JS_TAG_FLOAT64)
        {
            let mut at = 0.0;
            sys::JS_ToFloat64(ctx, &raw mut at, time);
            string(ctx, id).map(|id| (id, at))
        } else {
            None
        };
        sys::JS_FreeValue(ctx, id);
        sys::JS_FreeValue(ctx, time);
        read
    }
}

fn string(ctx: *mut JSContext, value: JSValue) -> Option<Box<str>> {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        let mut len = 0;
        let text = sys::JS_ToCStringLen2(ctx, &raw mut len, value, false);
        if text.is_null() {
            return None;
        }
        let read = std::str::from_utf8(std::slice::from_raw_parts(text.cast::<u8>(), len))
            .ok()
            .map(Box::from);
        sys::JS_FreeCString(ctx, text);
        read
    }
}

fn text(ctx: *mut JSContext, text: &str) -> JSValue {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_NewStringLen(ctx, text.as_ptr().cast(), text.len()) }
}

fn int(value: JSValue) -> Option<usize> {
    (value.tag() == sys::JS_TAG_INT)
        .then(|| usize::try_from(value.int32()).ok())
        .flatten()
}

/// docs/spec/fields/disclosure.yaml, Accessors
fn give(ctx: *mut JSContext, row: JSValue, key: JSAtom, value: JSValue) {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        sys::JS_DefinePropertyValue(
            ctx,
            row,
            key,
            value,
            sys::JS_PROP_CONFIGURABLE_WRITABLE_ENUMERABLE,
        );
    }
}

#[derive(Clone, Copy)]
enum Read {
    Batch(JSAtom),
    Kept(JSAtom),
}

unsafe extern "C" fn access(
    ctx: *mut JSContext,
    this: JSValue,
    count: c_int,
    values: *mut JSValue,
    magic: c_int,
    data: *mut JSValue,
) -> JSValue {
    if !this.is_object() {
        return JSValue::UNDEFINED;
    }
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let field = |at: usize| unsafe { *data.add(at) };
    let (Some(generation), Some(batch), Some(root)) = (int(field(0)), int(field(1)), int(field(2)))
    else {
        return JSValue::UNDEFINED;
    };
    let current = {
        let disclosure = &state(ctx).disclosure;
        usize::try_from(disclosure.generation).ok() == Some(generation)
            && matches!(&disclosure.run, Run::Open(open) if open.batches.len() > batch)
    };
    if magic == SET {
        let value = if count > 0 {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_DupValue(ctx, *values) }
        } else {
            JSValue::UNDEFINED
        };
        set(ctx, this, value, current.then_some((batch, root)), field(4));
        return JSValue::UNDEFINED;
    }
    let taken = if current {
        take(ctx, this, batch, root)
    } else {
        kept(ctx, this, field(3), field(4), field(5))
    };
    match taken {
        Ok(Some(read)) => {
            let (Read::Batch(key) | Read::Kept(key)) = read;
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe {
                let value = sys::JS_GetProperty(ctx, this, key);
                if let Read::Kept(key) = read {
                    sys::JS_FreeAtom(ctx, key);
                }
                value
            }
        }
        Ok(None) => JSValue::UNDEFINED,
        Err(()) => JSValue::EXCEPTION,
    }
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
fn set(
    ctx: *mut JSContext,
    this: JSValue,
    value: JSValue,
    current: Option<(usize, usize)>,
    key: JSValue,
) {
    if let Some((batch, root)) = current
        && let Run::Open(open) = &mut state(ctx).disclosure.run
        && let Some(batch) = open.batches.get_mut(batch)
        && let Some(Some(unread)) = batch.roots.get_mut(root)
    {
        if let Some(&place) = batch.places.get(&(this.ptr() as usize)) {
            unread.assigned.insert(place);
        }
        let key = unread.key;
        give(ctx, this, key, value);
        return;
    }
    let Some(atom) = atom(ctx, key) else {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, value) };
        return;
    };
    give(ctx, this, atom, value);
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_FreeAtom(ctx, atom) };
}

/// docs/spec/fields/disclosure.yaml, Accessors, Unbuilt
fn take(ctx: *mut JSContext, this: JSValue, batch: usize, root: usize) -> Result<Option<Read>, ()> {
    let (place, copying) = match &state(ctx).disclosure.run {
        Run::Open(open) => (
            open.batches
                .get(batch)
                .and_then(|batch| batch.places.get(&(this.ptr() as usize)).copied()),
            !open.mutation,
        ),
        Run::Closed => (None, false),
    };
    let own = if place.is_none() {
        identity(ctx, this).map(|(id, _)| id)
    } else {
        None
    };
    let Run::Open(open) = &mut state(ctx).disclosure.run else {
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
    let key = unread.key;
    let unmarked = unmarked(&mut open.marked, &table, &names);
    if let Some(place) = place
        && let Some(carried) = unread.carried.remove(&place)
    {
        unread.rows.remove(&place);
        unread.read.insert(place, carried.bytes);
        hand_over(ctx, &handed.rows, place, key, carried.value);
        for name in &unmarked {
            disclose(ctx, &table, name)?;
        }
        return Ok(Some(Read::Batch(key)));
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
    let (mut read, pending, mut bytes) = if asking.is_empty() {
        Default::default()
    } else {
        let (answer, bytes) = built(ctx, &table, &ids, &times, &names, reader.as_deref())?;
        let (read, pending) = answered(ctx, answer, &asking);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, answer) };
        (read, pending, valued(&bytes, &asking, copying))
    };
    let mut reading = None;
    if let Run::Open(open) = &mut state(ctx).disclosure.run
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
                Some(value) => Carried {
                    value,
                    bytes: bytes.remove(&at).unwrap_or_default(),
                },
                None => unread.carried.remove(&at).unwrap_or_default(),
            };
            if place.is_some_and(|place| place != at) {
                unread.carried.insert(at, carried);
                left.insert(at);
            } else {
                if place == Some(at) {
                    unread.read.insert(at, carried.bytes);
                }
                hand_over(ctx, &handed.rows, at, key, carried.value);
            }
        }
        reading = Some(place.is_none_or(|place| !left.contains(&place)));
        unread.rows = left;
    }
    for (_, value) in read {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, value) };
    }
    Ok((reading == Some(true)).then_some(Read::Batch(key)))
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
fn hand_over(ctx: *mut JSContext, rows: &[JSValue], at: u32, key: JSAtom, value: JSValue) {
    if let Some(&row) = rows.get(at as usize) {
        give(ctx, row, key, value);
    } else {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, value) };
    }
}

/// docs/spec/sync/pages.yaml, Unreturned
pub(crate) fn read(ctx: *mut JSContext, row: JSValue, root: &str) -> JSValue {
    let original = match &state(ctx).disclosure.run {
        Run::Open(open) => {
            let at = row.ptr() as usize;
            open.handed
                .get(&at)
                .and_then(|&batch| open.batches.get(batch))
                .and_then(|batch| {
                    let place = batch.places.get(&at)?;
                    let unread = batch
                        .roots
                        .iter()
                        .flatten()
                        .find(|unread| &*unread.root == root)?;
                    unread.read.get(place).cloned()
                })
        }
        Run::Closed => None,
    };
    let Some(original) = original else {
        return JSValue::NULL;
    };
    let mut value = rebuilt(ctx, &original);
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_NewArrayFrom(ctx, 1, &raw mut value) }
}

/// docs/spec/sync/pages.yaml, Unreturned
pub(crate) fn roots(ctx: *mut JSContext, row: JSValue) -> JSValue {
    let Run::Open(open) = &state(ctx).disclosure.run else {
        return JSValue::NULL;
    };
    let at = row.ptr() as usize;
    let Some(batch) = open
        .handed
        .get(&at)
        .and_then(|&batch| open.batches.get(batch))
    else {
        return JSValue::NULL;
    };
    let Some(&place) = batch.places.get(&at) else {
        return JSValue::NULL;
    };
    let mut names: Vec<JSValue> = batch
        .roots
        .iter()
        .flatten()
        .filter(|unread| unread.rows.contains(&place))
        .map(|unread| text(ctx, &unread.root))
        .collect();
    let Ok(count) = c_int::try_from(names.len()) else {
        for name in names {
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, name) };
        }
        return JSValue::NULL;
    };
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_NewArrayFrom(ctx, count, names.as_mut_ptr()) }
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
fn kept(
    ctx: *mut JSContext,
    this: JSValue,
    table: JSValue,
    key: JSValue,
    names: JSValue,
) -> Result<Option<Read>, ()> {
    let Some(table) = string(ctx, table) else {
        return Ok(None);
    };
    let names: Vec<Box<str>> = items(ctx, names, None)
        .into_iter()
        .filter_map(|name| {
            let text = string(ctx, name);
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            unsafe { sys::JS_FreeValue(ctx, name) };
            text
        })
        .collect();
    for name in &names {
        disclose(ctx, &table, name)?;
    }
    let Some((id, time)) = identity(ctx, this) else {
        return Ok(None);
    };
    let (answer, _) = built(
        ctx,
        &table,
        std::slice::from_ref(&id),
        &[time],
        &names,
        Some(&id),
    )?;
    let (mut read, _) = answered(ctx, answer, &[0]);
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_FreeValue(ctx, answer) };
    let value = read.remove(&0);
    for (_, value) in read {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, value) };
    }
    let Some(value) = value else {
        return Ok(None);
    };
    let Some(atom) = atom(ctx, key) else {
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, value) };
        return Ok(None);
    };
    give(ctx, this, atom, value);
    Ok(Some(Read::Kept(atom)))
}

/// docs/spec/fields/disclosure.yaml, Accessors
fn disclose(ctx: *mut JSContext, table: &str, field: &str) -> Result<(), ()> {
    let mut out = Writer::new();
    out.byte(Tag::OBJECT);
    out.count(2);
    out.str("field");
    out.byte(Tag::STRING);
    out.str(field);
    out.str("table");
    out.byte(Tag::STRING);
    out.str(table);
    let (answer, _) = asked(ctx, op::DISCLOSE, &out.finish())?;
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe { sys::JS_FreeValue(ctx, answer) };
    Ok(())
}

/// docs/spec/fields/disclosure.yaml, Unbuilt
fn built(
    ctx: *mut JSContext,
    table: &str,
    ids: &[Box<str>],
    times: &[f64],
    names: &[Box<str>],
    reader: Option<&str>,
) -> Result<(JSValue, Box<[u8]>), ()> {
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
        out.byte(Tag::STRING);
        out.str(id);
    }
    if let Some(reader) = reader {
        out.str("read");
        out.byte(Tag::STRING);
        out.str(reader);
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
    asked(ctx, op::BUILT, &out.finish())
}

fn answered(
    ctx: *mut JSContext,
    answer: JSValue,
    asking: &[u32],
) -> (FxHashMap<u32, JSValue>, FxHashSet<u32>) {
    let place = |value: JSValue| {
        let at = int(value);
        // SAFETY: docs/spec/runtime/engine.yaml, Freed
        unsafe { sys::JS_FreeValue(ctx, value) };
        at.and_then(|at| asking.get(at).copied())
    };
    let at: Vec<Option<u32>> = items(ctx, answer, Some(c"at"))
        .into_iter()
        .map(place)
        .collect();
    let mut read = FxHashMap::default();
    for (value, at) in items(ctx, answer, Some(c"values")).into_iter().zip(at) {
        match at {
            Some(at) => {
                if let Some(old) = read.insert(at, value) {
                    // SAFETY: docs/spec/runtime/engine.yaml, Freed
                    unsafe { sys::JS_FreeValue(ctx, old) };
                }
            }
            // SAFETY: docs/spec/runtime/engine.yaml, Freed
            None => unsafe { sys::JS_FreeValue(ctx, value) },
        }
    }
    let pending = items(ctx, answer, Some(c"pending"))
        .into_iter()
        .filter_map(place)
        .collect();
    (read, pending)
}

fn items(ctx: *mut JSContext, value: JSValue, key: Option<&std::ffi::CStr>) -> Vec<JSValue> {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        let array = match key {
            Some(key) => sys::JS_GetPropertyStr(ctx, value, key.as_ptr()),
            None => sys::JS_DupValue(ctx, value),
        };
        let mut length = 0;
        let mut out = Vec::new();
        if sys::JS_IsArray(array) && sys::JS_GetLength(ctx, array, &raw mut length) == 0 {
            for index in 0..u32::try_from(length).unwrap_or(0) {
                out.push(sys::JS_GetPropertyUint32(ctx, array, index));
            }
        }
        sys::JS_FreeValue(ctx, array);
        out
    }
}

fn atom(ctx: *mut JSContext, key: JSValue) -> Option<JSAtom> {
    let key = string(ctx, key)?;
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    let atom = unsafe { sys::JS_NewAtomLen(ctx, key.as_ptr().cast(), key.len()) };
    (atom != 0).then_some(atom)
}

/// docs/spec/fields/disclosure.yaml, Released
fn release(ctx: *mut JSContext, run: Run) {
    if let Run::Open(open) = run {
        for batch in open.batches {
            free(ctx, batch);
        }
    }
}

fn free(ctx: *mut JSContext, batch: Batch) {
    // SAFETY: docs/spec/runtime/engine.yaml, Freed
    unsafe {
        for row in batch.rows {
            sys::JS_FreeValue(ctx, row);
        }
        for unread in batch.roots.into_iter().flatten() {
            for (_, carried) in unread.carried {
                sys::JS_FreeValue(ctx, carried.value);
            }
            sys::JS_FreeValue(ctx, unread.getter);
            sys::JS_FreeValue(ctx, unread.setter);
            sys::JS_FreeAtom(ctx, unread.key);
        }
    }
}
