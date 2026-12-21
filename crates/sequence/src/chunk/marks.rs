//! docs/spec/fields/log.yaml, Valued

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use rustc_hash::FxHashMap;
use value::{Object, Reader, Refusal, Value, Writer as Bytes};

use crate::error::Error;

use super::codec::Chunk;
use super::op::Op;
use super::text::{Span, Text};
use super::values::{Values, lookup};

/// docs/spec/fields/kinds.yaml, Rich
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub from: usize,
    pub key: String,
    pub to: usize,
    pub value: Value,
}

impl Shown {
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

#[derive(Clone, Debug)]
pub struct Frame {
    pub prefix: usize,
    pub kept: usize,
    pub chars: usize,
    pub inserted: Option<Span>,
}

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
                && run.2.same(&value)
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

/// docs/spec/fields/kinds.yaml, Rich
pub fn written(value: &Value) -> Result<(&str, &[Value]), Error> {
    let Some(Value::String(text)) = value.get("text") else {
        return Err(unshaped("a rich text's value is { text, marks }"));
    };
    let marks = match value.get("marks") {
        None => &[][..],
        Some(Value::Array(marks)) => marks.as_slice(),
        Some(_) => return Err(unshaped("a rich text's marks are an array")),
    };
    let chars = text.chars().count();
    for mark in marks {
        Mark::read(mark, chars)?;
    }
    Ok((text, marks))
}

static NULL: Value = Value::Null;

/// docs/spec/fields/kinds.yaml, Diff
#[derive(Clone, Copy)]
struct Mark<'a> {
    from: usize,
    key: &'a str,
    to: usize,
    value: &'a Value,
}

impl<'a> Mark<'a> {
    fn read(mark: &'a Value, chars: usize) -> Result<Self, Error> {
        let Some(Value::String(key)) = mark.get("key") else {
            return Err(unshaped("a mark is { from, to, key, value }"));
        };
        let from = unit(mark.get("from"))?;
        let to = unit(mark.get("to"))?.min(chars);
        Ok(Self {
            from,
            key,
            to,
            value: mark.get("value").unwrap_or(&NULL),
        })
    }
}

/// docs/spec/fields/kinds.yaml, Diff
struct Held<'a> {
    chunks: &'a [&'a Chunk],
    values: &'a [&'a Values],
    frame: &'a Frame,
    old: usize,
    side: Side,
    chunk: usize,
    base: usize,
    at: usize,
    sorted: Vec<&'a Stretch>,
}

/// docs/spec/fields/kinds.yaml, Diff
#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Prefix,
    Kept,
}

impl<'a> Held<'a> {
    fn new(
        chunks: &'a [&'a Chunk],
        values: &'a [&'a Values],
        frame: &'a Frame,
        old: usize,
    ) -> Self {
        let mut held = Self {
            chunks,
            values,
            frame,
            old,
            side: Side::Prefix,
            chunk: 0,
            base: 0,
            at: 0,
            sorted: Vec::new(),
        };
        held.fill();
        held
    }

    fn fill(&mut self) {
        self.sorted.clear();
        self.at = 0;
        if let Some(chunk) = self.chunks.get(self.chunk) {
            self.sorted.extend(
                chunk
                    .marks
                    .stretches
                    .iter()
                    .filter(|stretch| stretch.len > 0),
            );
            self.sorted.sort_unstable_by_key(|stretch| stretch.start);
        }
    }

    fn step(&mut self) {
        let chars = self
            .chunks
            .get(self.chunk)
            .map_or_default(|chunk| chunk.text.chars());
        self.base += chars;
        self.chunk += 1;
        self.fill();
    }

    /// docs/spec/fields/kinds.yaml, Diff
    fn kept(&mut self) {
        self.side = Side::Kept;
        while let Some(before) = self.chunk.checked_sub(1).and_then(|at| self.chunks.get(at)) {
            if self.base <= self.frame.kept {
                break;
            }
            self.base -= before.text.chars();
            self.chunk -= 1;
        }
        self.fill();
    }

    fn next(&mut self) -> Result<Option<(usize, usize, &'a str, &'a Value)>, Error> {
        loop {
            if self.chunk >= self.chunks.len()
                || (self.side == Side::Prefix && self.base >= self.frame.prefix)
            {
                if self.side == Side::Kept {
                    return Ok(None);
                }
                self.kept();
                continue;
            }
            let Some(&stretch) = self.sorted.get(self.at) else {
                self.step();
                continue;
            };
            self.at += 1;
            let start = self.base + stretch.start as usize;
            let end = self.base + stretch.end() as usize;
            let (from, to) = match self.side {
                Side::Prefix if start < self.frame.prefix => (start, end.min(self.frame.prefix)),
                Side::Kept if end > self.frame.kept => {
                    let shift = |at: usize| at + self.frame.chars - self.old;
                    (shift(start.max(self.frame.kept)), shift(end))
                }
                Side::Prefix | Side::Kept => continue,
            };
            return Ok(Some((
                from,
                to,
                &stretch.key,
                lookup(self.values, stretch.id)?,
            )));
        }
    }
}

/// docs/spec/fields/kinds.yaml, Diff
struct Track<'a> {
    key: &'a str,
    has: Option<(usize, &'a Value)>,
    want: Vec<(usize, usize, &'a Value)>,
    run: Option<(usize, Option<&'a Value>)>,
    ops: Vec<Op>,
}

impl Track<'_> {
    fn settle(&mut self, at: usize, view: &Text, frame: &Frame) {
        let want = self
            .want
            .iter()
            .max_by_key(|open| open.0)
            .map(|open| open.2);
        let differs = !same(want, self.has.map(|has| has.1));
        if let Some((from, value)) = self.run {
            if differs && same(value, want) {
                return;
            }
            self.ops.push(Op::Mark {
                key: self.key.to_owned(),
                value: value.cloned(),
                spans: keys_of(view, frame, from, at),
            });
            self.run = None;
        }
        if differs {
            self.run = Some((at, want));
        }
    }
}

fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.same(b),
        (None, None) => true,
        _ => false,
    }
}

/// docs/spec/fields/kinds.yaml, Diff
struct Written<'a> {
    marks: &'a [Value],
    chars: usize,
    order: Vec<usize>,
    next: usize,
}

impl<'a> Written<'a> {
    fn new(marks: &'a [Value], chars: usize) -> Result<Self, Error> {
        let mut written = Self {
            marks,
            chars,
            order: Vec::new(),
            next: 0,
        };
        let mut last = 0;
        for mark in marks {
            let from = Mark::read(mark, chars)?.from;
            if from < last {
                written.order.extend(0..marks.len());
                let from = |at: &usize| {
                    marks
                        .get(*at)
                        .and_then(|mark| Mark::read(mark, chars).ok())
                        .map_or_default(|mark| mark.from)
                };
                written.order.sort_by_key(from);
                break;
            }
            last = from;
        }
        Ok(written)
    }

    fn next(&mut self) -> Result<Option<(usize, Mark<'a>)>, Error> {
        let at = if self.order.is_empty() {
            self.next
        } else {
            self.order
                .get(self.next)
                .copied()
                .unwrap_or(self.marks.len())
        };
        self.next += 1;
        self.marks
            .get(at)
            .map(|mark| Ok((at, Mark::read(mark, self.chars)?)))
            .transpose()
    }
}

/// docs/spec/fields/kinds.yaml, Diff
#[derive(Default)]
struct Sweep<'a> {
    tracks: Vec<Track<'a>>,
    named: FxHashMap<&'a str, usize>,
    ends: BinaryHeap<Reverse<(usize, usize)>>,
    dirty: Vec<usize>,
}

impl<'a> Sweep<'a> {
    fn track(&mut self, key: &'a str) -> Option<&mut Track<'a>> {
        let tracks = &mut self.tracks;
        let index = *self.named.entry(key).or_insert_with(|| {
            tracks.push(Track {
                key,
                has: None,
                want: Vec::new(),
                run: None,
                ops: Vec::new(),
            });
            tracks.len() - 1
        });
        self.dirty.push(index);
        self.tracks.get_mut(index)
    }

    fn opened(&mut self, key: &'a str, to: usize) {
        if let Some(&index) = self.named.get(key) {
            self.ends.push(Reverse((to, index)));
        }
    }

    fn ended(&mut self, at: usize) {
        while let Some(&Reverse((end, index))) = self.ends.peek()
            && end == at
        {
            self.ends.pop();
            if let Some(track) = self.tracks.get_mut(index) {
                if track.has.is_some_and(|has| has.0 == at) {
                    track.has = None;
                }
                track.want.retain(|open| open.1 != at);
                self.dirty.push(index);
            }
        }
    }

    fn settle(&mut self, at: usize, view: &Text, frame: &Frame) {
        self.dirty.sort_unstable();
        self.dirty.dedup();
        for &index in &self.dirty {
            if let Some(track) = self.tracks.get_mut(index) {
                track.settle(at, view, frame);
            }
        }
        self.dirty.clear();
    }
}

/// docs/spec/fields/kinds.yaml, Diff; docs/spec/fields/conflicts.yaml, Marks
pub fn diff<'a>(
    view: &Text,
    chunks: &'a [&'a Chunk],
    values: &'a [&'a Values],
    frame: &'a Frame,
    written: &'a [Value],
) -> Result<Vec<Op>, Error> {
    let mut held = Held::new(chunks, values, frame, view.chars());
    let mut written = Written::new(written, frame.chars)?;
    let (mut next_held, mut next_written) = (held.next()?, written.next()?);
    let mut sweep = Sweep::default();
    loop {
        let at = [
            next_held.map(|held| held.0),
            next_written.map(|(_, mark)| mark.from),
            sweep.ends.peek().map(|end| end.0.0),
        ]
        .into_iter()
        .flatten()
        .min();
        let Some(at) = at else {
            break;
        };
        sweep.ended(at);
        while let Some((from, to, key, value)) = next_held
            && from == at
        {
            if from < to {
                if let Some(track) = sweep.track(key) {
                    track.has = Some((to, value));
                }
                sweep.opened(key, to);
            }
            next_held = held.next()?;
        }
        while let Some((index, mark)) = next_written
            && mark.from == at
        {
            if mark.from < mark.to {
                if let Some(track) = sweep.track(mark.key) {
                    track.want.push((index, mark.to, mark.value));
                }
                sweep.opened(mark.key, mark.to);
            }
            next_written = written.next()?;
        }
        sweep.settle(at, view, frame);
    }
    let mut tracks = sweep.tracks;
    tracks.sort_unstable_by(|a, b| a.key.cmp(b.key));
    Ok(tracks.into_iter().flat_map(|track| track.ops).collect())
}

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

impl Marks {
    #[must_use]
    pub const fn new(stretches: Vec<Stretch>) -> Self {
        Self { stretches }
    }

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
