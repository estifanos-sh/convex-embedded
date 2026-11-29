//! A chunk's mark section (wmarkspike.md, build3.md §9): positional stretches over the chunk's own
//! char order, so a re-key, which keeps char order, never touches it.
//!
//! ```text
//! marks   = uv(entries)                    -- 0: no marks, and nothing follows
//!           entry*   = lp(mark key) uv(id) -- the id of a value the field's values hold
//!           uv(stretches)
//!           stretch* = uv(start − previous start) uv(length) uv(entry)
//! ```
//!
//! A stretch names its value by id (`values.rs`), so a chunk's size is its chars' and keys',
//! whatever its marks' values hold (docs/spec/fields/log.yaml, Valued). The bytes are canonical,
//! so both ports write one spelling of one state: a stretch is a maximal run of chars holding one
//! entry; the table is in order of first appearance in char order, then by mark key bytes within a
//! char; stretches sort by (start, entry). Two stretches of one mark key never overlap.

use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Object, Reader, Refusal, Value, Writer as Bytes};

use crate::error::Error;

use super::codec::Chunk;
use super::op::Op;
use super::text::{Span, Text};
use super::values::{Values, lookup};

/// One mark of a rich text's value: chars `from` to `to` hold `value` under `key`
/// (docs/spec/fields/kinds.yaml, Rich).
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub from: usize,
    pub key: String,
    pub to: usize,
    pub value: Value,
}

impl Shown {
    /// The mark as a rich text's value holds it.
    #[must_use]
    pub fn value(&self) -> Value {
        let mut out = Object::new();
        out.insert("from", Value::Float64(position_f(self.from)));
        out.insert("key", Value::String(self.key.clone()));
        out.insert("to", Value::Float64(position_f(self.to)));
        out.insert("value", self.value.clone());
        Value::Object(out)
    }
}

/// Where a text diff cut its view: the chars it kept before the window, the view's first char it
/// kept after it, the written chars and the key span its insert minted.
#[derive(Clone, Debug)]
pub struct Frame {
    pub prefix: usize,
    pub kept: usize,
    pub chars: usize,
    pub inserted: Option<Span>,
}

/// One key's marks as disjoint stretches by `from`.
type Stretches = Vec<(usize, usize, Value)>;

fn position_f(n: usize) -> f64 {
    f64::from(position(n))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unshaped(what: &str) -> Error {
    Error::invalid(what.to_owned())
}

fn unit(value: Option<&Value>) -> Result<usize, Error> {
    let at = match value {
        Some(Value::Float64(at)) => *at,
        _ => -1.0,
    };
    if at.fract() == 0.0 && (0.0..4_294_967_296.0).contains(&at) {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a nonnegative integer below 2^32"
        )]
        return Ok(at as usize);
    }
    Err(unshaped(
        "a mark's from and to are character offsets: nonnegative integers",
    ))
}

fn equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => spelled(a) == spelled(b),
        (None, None) => true,
        _ => false,
    }
}

/// What `stretches` hold at each position asked, asked in order.
struct Cursor<'a> {
    stretches: &'a [(usize, usize, Value)],
    at: usize,
}

impl<'a> Cursor<'a> {
    const fn new(stretches: &'a [(usize, usize, Value)]) -> Self {
        Self { stretches, at: 0 }
    }

    fn at(&mut self, position: usize) -> Option<&'a Value> {
        while self
            .stretches
            .get(self.at)
            .is_some_and(|stretch| stretch.1 <= position)
        {
            self.at += 1;
        }
        self.stretches
            .get(self.at)
            .filter(|stretch| stretch.0 <= position)
            .map(|stretch| &stretch.2)
    }
}

/// A rich text's marks from its chunks in router order, each value as `values` holds its id:
/// each a maximal run of one key's one value, by `from`, then key.
pub fn shown(chunks: &[&Chunk], values: &[&Values]) -> Result<Vec<Shown>, Error> {
    let mut keyed: BTreeMap<&str, Stretches> = BTreeMap::new();
    let mut base = 0;
    for chunk in chunks {
        for stretch in &chunk.marks.stretches {
            if stretch.len == 0 {
                continue;
            }
            let start = base + stretch.start as usize;
            keyed.entry(&stretch.key).or_default().push((
                start,
                start + stretch.len as usize,
                lookup(values, stretch.id)?.clone(),
            ));
        }
        base += chunk.text.chars();
    }
    let mut out = Vec::new();
    for (key, mut held) in keyed {
        held.sort_by_key(|stretch| stretch.0);
        let mut last: Option<(usize, usize, Value)> = None;
        for (from, to, value) in held {
            if let Some(run) = last.as_mut()
                && run.1 == from
                && equal(Some(&run.2), Some(&value))
            {
                run.1 = to;
                continue;
            }
            if let Some((from, to, value)) = last.take() {
                out.push(Shown {
                    from,
                    key: key.to_owned(),
                    to,
                    value,
                });
            }
            last = Some((from, to, value));
        }
        if let Some((from, to, value)) = last {
            out.push(Shown {
                from,
                key: key.to_owned(),
                to,
                value,
            });
        }
    }
    out.sort_by(|a, b| a.from.cmp(&b.from).then_with(|| a.key.cmp(&b.key)));
    Ok(out)
}

/// A rich text's written value: its text and its marks in their written order, each `to` held
/// within the text; refused unless it is `{ text, marks }` with marks `{ from, to, key, value }`
/// (docs/spec/fields/kinds.yaml, Rich).
pub fn written(value: &Value) -> Result<(&str, Vec<Shown>), Error> {
    let Some(Value::String(text)) = value.get("text") else {
        return Err(unshaped("a rich text's value is { text, marks }"));
    };
    let chars = text.chars().count();
    let marks = match value.get("marks") {
        None => &[][..],
        Some(Value::Array(marks)) => marks.as_slice(),
        Some(_) => return Err(unshaped("a rich text's marks are an array")),
    };
    let mut out = Vec::with_capacity(marks.len());
    for mark in marks {
        let Some(Value::String(key)) = mark.get("key") else {
            return Err(unshaped("a mark is { from, to, key, value }"));
        };
        let from = unit(mark.get("from"))?;
        let to = unit(mark.get("to"))?.min(chars);
        out.push(Shown {
            from,
            key: key.clone(),
            to,
            value: mark.get("value").cloned().unwrap_or(Value::Null),
        });
    }
    Ok((text, out))
}

/// The marks a rich text's diff authors after its text's (docs/spec/fields/kinds.yaml, Diff):
/// per key, in key order, each maximal run whose written mark differs from what renders after the
/// text's ops (`held` on the chars `frame` kept, none on those it inserted), a mark of the
/// written value, or none, over the keys of its chars (docs/spec/fields/conflicts.yaml, Marks).
#[must_use]
pub fn diff(view: &Text, held: &[Shown], frame: &Frame, written: &[Shown]) -> Vec<Op> {
    let old = view.chars();
    let mut after: BTreeMap<&str, Stretches> = BTreeMap::new();
    let mut want: BTreeMap<&str, Vec<&Shown>> = BTreeMap::new();
    for mark in held {
        let stretches = after.entry(&mark.key).or_default();
        if mark.from < frame.prefix {
            stretches.push((mark.from, mark.to.min(frame.prefix), mark.value.clone()));
        }
        if mark.to > frame.kept {
            stretches.push((
                mark.from.max(frame.kept) + frame.chars - old,
                mark.to + frame.chars - old,
                mark.value.clone(),
            ));
        }
    }
    for mark in written {
        want.entry(&mark.key).or_default().push(mark);
    }
    let keys: BTreeSet<&str> = after.keys().chain(want.keys()).copied().collect();
    let mut ops = Vec::new();
    for key in keys {
        let has = after.remove(key).unwrap_or_default();
        let wants = painted(want.get(key).map_or(&[][..], Vec::as_slice));
        let mut cuts: Vec<usize> = vec![0, frame.chars];
        for stretch in has.iter().chain(&wants) {
            cuts.push(stretch.0);
            cuts.push(stretch.1);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let (mut has_at, mut want_at) = (Cursor::new(&has), Cursor::new(&wants));
        let mut run: Option<(usize, usize, Option<&Value>)> = None;
        let mut flush = |run: &mut Option<(usize, usize, Option<&Value>)>| {
            if let Some((from, to, value)) = run.take() {
                ops.push(Op::Mark {
                    key: key.to_owned(),
                    value: value.cloned(),
                    spans: keys_of(view, frame, from, to),
                });
            }
        };
        for pair in cuts.windows(2) {
            let &[from, to] = pair else {
                continue;
            };
            let value = want_at.at(from);
            if equal(value, has_at.at(from)) {
                flush(&mut run);
            } else if let Some(open) = run
                .as_mut()
                .filter(|open| open.1 == from && equal(open.2, value))
            {
                open.1 = to;
            } else {
                flush(&mut run);
                run = Some((from, to, value));
            }
        }
        flush(&mut run);
    }
    ops
}

/// One key's written marks as disjoint stretches, a later one over an earlier where they overlap:
/// a sweep over their ends, the latest mark open at each holding it.
fn painted(marks: &[&Shown]) -> Stretches {
    let mut ends: Vec<(usize, usize, bool)> = Vec::with_capacity(marks.len() * 2);
    for (order, mark) in marks.iter().enumerate() {
        if mark.from < mark.to {
            ends.push((mark.from, order, true));
            ends.push((mark.to, order, false));
        }
    }
    ends.sort_by_key(|end| end.0);
    let mut open: FxHashSet<usize> = FxHashSet::default();
    let mut heap: BinaryHeap<usize> = BinaryHeap::new();
    let mut out: Stretches = Vec::new();
    let mut at = 0;
    while let Some(&(position, _, _)) = ends.get(at) {
        while let Some(&(here, order, opens)) = ends.get(at) {
            if here != position {
                break;
            }
            if opens {
                open.insert(order);
                heap.push(order);
            } else {
                open.remove(&order);
            }
            at += 1;
        }
        while heap.peek().is_some_and(|top| !open.contains(top)) {
            heap.pop();
        }
        let (Some(&top), Some(&(next, _, _))) = (heap.peek(), ends.get(at)) else {
            continue;
        };
        let value = marks
            .get(top)
            .map_or(Value::Null, |mark| mark.value.clone());
        if let Some(last) = out.last_mut()
            && last.1 == position
            && equal(Some(&last.2), Some(&value))
        {
            last.1 = next;
            continue;
        }
        out.push((position, next, value));
    }
    out
}

/// The keys of the written chars `from` to `to`: the view's where the text's diff kept them, the
/// insert's where it inserted them.
fn keys_of(view: &Text, frame: &Frame, from: usize, to: usize) -> Vec<Span> {
    let old = view.chars();
    let len = frame.inserted.as_ref().map_or_default(|span| span.len);
    let end = frame.prefix + len;
    let mut out = Vec::new();
    if from < frame.prefix {
        out.extend(view.spans(from, to.min(frame.prefix)));
    }
    if let Some(inserted) = &frame.inserted
        && to > frame.prefix
        && from < end
    {
        let lo = from.max(frame.prefix);
        let hi = to.min(end);
        out.push(Span {
            run: super::key::Run::clone(&inserted.run),
            off: inserted.off + super::text::count(lo - frame.prefix),
            len: hi - lo,
        });
    }
    if to > end {
        let back = |at: usize| at + old - frame.chars;
        out.extend(view.spans(back(from.max(end)), back(to)));
    }
    out
}

/// Chars `start` to `start + len` of a chunk hold the value the field's values give `id`, under
/// mark `key`.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub start: u32,
    pub len: u32,
    pub key: String,
    pub id: u32,
}

impl Stretch {
    const fn end(&self) -> u32 {
        self.start.saturating_add(self.len)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub stretches: Vec<Stretch>,
}

fn position(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

pub(super) fn spelled(value: &Value) -> Vec<u8> {
    let mut out = Bytes::new();
    value.write(&mut out);
    out.finish()
}

impl Marks {
    #[must_use]
    pub const fn new(stretches: Vec<Stretch>) -> Self {
        Self { stretches }
    }

    /// The ids of mark `key`'s stretches that touch or cover chars of `ranges` (each a start and a
    /// length, in order and apart), by start.
    #[must_use]
    pub fn touching(&self, ranges: &[(usize, usize)], key: &str) -> Vec<u32> {
        let mut found: Vec<&Stretch> = self
            .stretches
            .iter()
            .filter(|stretch| stretch.len > 0 && stretch.key == key)
            .filter(|stretch| {
                let at = ranges
                    .partition_point(|&(at, len)| position(at.saturating_add(len)) < stretch.start);
                ranges
                    .get(at)
                    .is_some_and(|&(at, _)| position(at) <= stretch.end())
            })
            .collect();
        found.sort_unstable_by_key(|stretch| stretch.start);
        found.into_iter().map(|stretch| stretch.id).collect()
    }

    /// `n` unmarked chars come in at char `at`; a stretch across `at` is cut around them.
    pub fn open(&mut self, at: usize, n: usize) {
        let (at, n) = (position(at), position(n));
        let mut cut = Vec::new();
        for stretch in &mut self.stretches {
            if stretch.start >= at {
                stretch.start = stretch.start.saturating_add(n);
            } else if stretch.end() > at {
                cut.push(Stretch {
                    start: at.saturating_add(n),
                    len: stretch.end() - at,
                    key: stretch.key.clone(),
                    id: stretch.id,
                });
                stretch.len = at - stretch.start;
            }
        }
        self.stretches.extend(cut);
    }

    /// Chars `at` to `at + n` are gone.
    pub fn close(&mut self, at: usize, n: usize) {
        let (lo, n) = (position(at), position(n));
        let hi = lo.saturating_add(n);
        self.stretches.retain_mut(|stretch| {
            let moved = |edge: u32| if edge >= hi { edge - n } else { edge.min(lo) };
            let (start, end) = (moved(stretch.start), moved(stretch.end()));
            stretch.start = start;
            stretch.len = end - start;
            stretch.len > 0
        });
    }

    /// Chars of `ranges` (each a start and a length, in order and apart) take the value of `id`
    /// under mark `key`, or lose the key when there is none: the last paint of a char and key
    /// stands.
    pub fn paint(&mut self, ranges: &[(usize, usize)], key: &str, id: Option<u32>) {
        if ranges.is_empty() {
            return;
        }
        let ranges: Vec<(u32, u32)> = ranges
            .iter()
            .map(|&(at, n)| (position(at), position(at).saturating_add(position(n))))
            .collect();
        let mut kept = Vec::with_capacity(self.stretches.len() + ranges.len());
        let mut own = Vec::new();
        for stretch in std::mem::take(&mut self.stretches) {
            if stretch.key != key {
                kept.push(stretch);
                continue;
            }
            let mut start = stretch.start;
            for &(lo, hi) in &ranges {
                if hi <= start {
                    continue;
                }
                if lo >= stretch.end() {
                    break;
                }
                if lo > start {
                    own.push(Stretch {
                        start,
                        len: lo - start,
                        key: stretch.key.clone(),
                        id: stretch.id,
                    });
                }
                start = start.max(hi);
            }
            if start < stretch.end() {
                own.push(Stretch {
                    start,
                    len: stretch.end() - start,
                    key: stretch.key,
                    id: stretch.id,
                });
            }
        }
        if let Some(id) = id {
            for &(lo, hi) in &ranges {
                own.push(Stretch {
                    start: lo,
                    len: hi - lo,
                    key: key.to_owned(),
                    id,
                });
            }
        }
        own.sort_by_key(|stretch| stretch.start);
        let mut merged: Vec<Stretch> = Vec::with_capacity(own.len());
        for stretch in own {
            if let Some(last) = merged.last_mut()
                && last.end() == stretch.start
                && last.id == stretch.id
            {
                last.len += stretch.len;
                continue;
            }
            merged.push(stretch);
        }
        kept.extend(merged);
        self.stretches = kept;
    }

    /// The section of a chunk of `chars` chars, in the canonical spelling, whatever order and
    /// splitting its stretches stand in.
    pub fn write(&self, out: &mut Bytes, chars: usize) -> Result<(), Error> {
        let mut sorted: Vec<&Stretch> = self
            .stretches
            .iter()
            .filter(|stretch| stretch.len > 0)
            .collect();
        if sorted.is_empty() {
            out.count(0);
            return Ok(());
        }
        sorted.sort_by(|a, b| {
            a.key
                .as_bytes()
                .cmp(b.key.as_bytes())
                .then(a.start.cmp(&b.start))
                .then(a.id.cmp(&b.id))
        });
        let mut merged: Vec<Stretch> = Vec::with_capacity(sorted.len());
        for stretch in sorted {
            if usize::try_from(stretch.end()).unwrap_or(usize::MAX) > chars {
                return Err(Error::invalid("a mark past its chunk's chars"));
            }
            if let Some(last) = merged.last_mut() {
                if last.key == stretch.key && stretch.start < last.end() {
                    return Err(Error::invalid("two stretches of one mark key overlap"));
                }
                if last.key == stretch.key && stretch.start == last.end() && last.id == stretch.id {
                    last.len += stretch.len;
                    continue;
                }
            }
            merged.push(stretch.clone());
        }
        merged.sort_by(|a, b| {
            a.start
                .cmp(&b.start)
                .then_with(|| a.key.as_bytes().cmp(b.key.as_bytes()))
        });
        let mut table: Vec<(&str, u32)> = Vec::new();
        let mut slots: FxHashMap<(&str, u32), usize> = FxHashMap::default();
        let mut entries: Vec<usize> = Vec::with_capacity(merged.len());
        for stretch in &merged {
            let slot = *slots
                .entry((stretch.key.as_str(), stretch.id))
                .or_insert_with(|| {
                    table.push((&stretch.key, stretch.id));
                    table.len() - 1
                });
            entries.push(slot);
        }
        let mut order: Vec<(usize, &Stretch)> = entries.iter().copied().zip(&merged).collect();
        order.sort_by(|(x, a), (y, b)| a.start.cmp(&b.start).then(x.cmp(y)));
        out.count(table.len());
        for (key, id) in &table {
            out.str(key);
            out.u32(*id);
        }
        out.count(order.len());
        let mut start = 0;
        for (entry, stretch) in order {
            out.u32(stretch.start - start);
            out.u32(stretch.len);
            out.u32(u32::try_from(entry).unwrap_or(u32::MAX));
            start = stretch.start;
        }
        Ok(())
    }

    pub fn read(reader: &mut Reader<'_>, chars: usize) -> Result<Self, Refusal> {
        let n = reader.count()?;
        if n == 0 {
            return Ok(Self::default());
        }
        let mut table = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            let key = reader.str()?;
            table.push((key, reader.u32()?));
        }
        let count = reader.count()?;
        let mut stretches: Vec<Stretch> = Vec::with_capacity(count);
        let mut start = 0u32;
        for _ in 0..count {
            let at = reader.at();
            start = start.saturating_add(reader.u32()?);
            let len = reader.u32()?;
            // An index into the table, not a count of items after it: a short chunk's last
            // stretch may name an entry past the bytes left.
            let entry = usize::try_from(reader.u32()?).unwrap_or(usize::MAX);
            let Some((key, id)) = table.get(entry) else {
                return Err(reader.refusal_at(at, "a mark entry the section names"));
            };
            let end = usize::try_from(start.saturating_add(len)).unwrap_or(usize::MAX);
            if len == 0 || end > chars {
                return Err(reader.refusal_at(at, "a stretch within its chunk"));
            }
            stretches.push(Stretch {
                start,
                len,
                key: key.clone(),
                id: *id,
            });
        }
        Ok(Self { stretches })
    }
}
