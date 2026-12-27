//! docs/spec/fields/kinds.yaml, Diff

use std::collections::BTreeSet;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Object, Value, Writer as Bytes};

use super::{Fold, Loaded, Stop, Wanted, inc_of, unheld};
use crate::chunk::ChosenSet;
use crate::chunk::codec::Chunk;
use crate::chunk::fold::correct::{self, Base, Documents, Part, Take, Viewed};
use crate::chunk::fold::{self as chunked, Content, Edited, FIRST, kind_at, reached, segment};
use crate::chunk::items::{ItemId, Items};
use crate::chunk::key::{Author, Inc, Tie};
use crate::chunk::keyed::{Slot, Slots, named};
use crate::chunk::list::Lis;
use crate::chunk::map::Maps;
use crate::chunk::marks::{self, Mark};
use crate::chunk::router::{Entry, Router};
use crate::chunk::text::{Span, Text};
use crate::doc::{Address, Doc, DocId, Found};
use crate::error::Error;
use crate::flat;
use crate::schema::Kind;
use crate::values::Values;
use crate::windows::{Window, streamed};

/// docs/spec/fields/kinds.yaml, Diff
pub enum Seek<'v> {
    /// docs/spec/fields/merge.yaml, Born
    Whole(&'v Value),
    /// docs/spec/fields/log.yaml, Intervals
    Windowed {
        written: &'v Value,
        shown: &'v [Value],
    },
    /// docs/spec/fields/merge.yaml, Born
    Born {
        address: Vec<String>,
        written: &'v Value,
    },
}

/// docs/spec/fields/merge.yaml, Born
#[derive(Clone, Copy)]
pub struct By {
    pub author: Author,
    pub tie: Tie,
    pub born: bool,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unwindowed(what: &str) -> Error {
    Error::mismatch(format!("chunked: {what}"))
}

impl Fold<'_> {
    /// docs/spec/fields/kinds.yaml, Diff; docs/spec/principles.yaml, Cost
    pub fn correct(
        &mut self,
        seek: Seek<'_>,
        by: By,
        counter: &mut i64,
    ) -> Result<Vec<Edited>, Stop> {
        let loaded = &mut self.loaded;
        let (kind, floor) = (loaded.kind, loaded.floor);
        let (parts, views, nested) = match seek {
            Seek::Born { address, written } => (
                vec![born(kind, address, written, floor)?],
                Vec::new(),
                false,
            ),
            Seek::Whole(written) => loaded.sought(written, None)?,
            Seek::Windowed { written, shown } => loaded.sought(written, Some(shown))?,
        };
        let author = (by.author, by.tie);
        Ok(correct::edits(
            kind,
            &parts,
            &views,
            (author, counter, by.born),
            (nested, floor),
        )?)
    }
}

/// docs/spec/fields/merge.yaml, Born
fn born(kind: &Kind, address: Vec<String>, written: &Value, floor: Inc) -> Result<Part, Error> {
    let inc = floor + FIRST;
    let chunk = match kind_at(kind, &address)? {
        Kind::List(_) | Kind::Tree(_) => Chunk::list(inc, Text::default(), Items::default()),
        _ => Chunk::new(inc, Text::default()),
    };
    let router = Router::new(vec![Entry {
        inc,
        version: 0,
        chars: 0,
    }]);
    Ok(Part {
        address,
        written: written.clone(),
        base: Some(Base {
            router,
            maps: Maps::default(),
        }),
        takes: vec![Take::Whole(Documents {
            chunks: vec![chunk],
            ..Documents::default()
        })],
    })
}

/// docs/spec/fields/kinds.yaml, Composed
pub(super) fn composed(kind: &Kind) -> Result<bool, Error> {
    for address in chunked::addresses(kind) {
        if let Kind::List(item) | Kind::Tree(item) = kind_at(kind, &address)?
            && !chunked::contained(item).is_empty()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// docs/spec/fields/kinds.yaml, Composed
enum Lent {
    View(Vec<String>),
    Unmoved(Vec<String>),
}

pub(super) fn id_of(value: &Value) -> Option<&str> {
    match value.get("_id") {
        Some(Value::String(id)) => Some(id),
        _ => None,
    }
}

/// docs/spec/fields/kinds.yaml, Composed
fn lent(
    kind: &Kind,
    address: &[String],
    written: &Value,
    shown: Option<&Value>,
    out: &mut Vec<Lent>,
) -> Result<(), Error> {
    let (Kind::List(item) | Kind::Tree(item), Value::Array(written)) = (kind, written) else {
        return Ok(());
    };
    let contained = chunked::contained(item);
    if contained.is_empty() {
        return Ok(());
    }
    let held: FxHashMap<&str, &Value> = match shown {
        Some(Value::Array(shown)) => shown
            .iter()
            .filter_map(|each| id_of(each).map(|id| (id, each)))
            .collect(),
        _ => FxHashMap::default(),
    };
    for each in written {
        let Some(name) = id_of(each) else { continue };
        let Some(id) = ItemId::decode(name) else {
            continue;
        };
        let mut at = address.to_vec();
        at.push(segment(id));
        let was = held.get(name).copied();
        if was.is_some_and(|was| Values::same(was, each)) {
            out.push(Lent::Unmoved(at));
            continue;
        }
        for path in &contained {
            let mut inner_at = at.clone();
            inner_at.extend(path.iter().cloned());
            out.push(Lent::View(inner_at.clone()));
            let inner = kind_at(item, path)?;
            lent(
                inner,
                &inner_at,
                reached(each, path).unwrap_or(&Value::Null),
                was.and_then(|was| reached(was, path)),
                out,
            )?;
        }
    }
    Ok(())
}

impl Loaded<'_> {
    /// docs/spec/fields/kinds.yaml, Diff, Composed; docs/spec/principles.yaml, Cost
    fn sought(
        &mut self,
        written: &Value,
        shown: Option<&[Value]>,
    ) -> Result<(Vec<Part>, Vec<Viewed>, bool), Stop> {
        let kind = self.kind;
        let nested = shown.is_none() || composed(kind)?;
        let mut wanted = Wanted::new();
        let mut parts = Vec::new();
        let mut lents = Vec::new();
        for (at, address) in chunked::addresses(kind).into_iter().enumerate() {
            let inner = kind_at(kind, &address)?;
            let now = if address.is_empty() {
                written.clone()
            } else {
                reached(written, &address)
                    .cloned()
                    .unwrap_or_else(|| inner.empty().unwrap_or(Value::Null))
            };
            let old = shown
                .map(|shown| {
                    shown
                        .get(at)
                        .ok_or_else(|| unwindowed("a container its shown values lack"))
                })
                .transpose()?;
            let place = Address::decode(&address)?;
            let part = match old {
                None => self
                    .held_whole(&place, &mut wanted)?
                    .map(|(base, docs)| Part {
                        address: address.clone(),
                        written: now,
                        base: Some(base),
                        takes: vec![Take::Whole(docs)],
                    }),
                Some(old) => self.seek(&place, inner, (old, now, nested), &mut wanted)?,
            };
            let Some(part) = part else { continue };
            if nested {
                lent(inner, &address, &part.written, old, &mut lents)?;
            }
            parts.push(part);
        }
        let mut views = Vec::with_capacity(lents.len());
        for each in lents {
            match each {
                Lent::Unmoved(at) => views.push((at, None)),
                Lent::View(at) => {
                    if let Some(held) = self.held_whole(&Address::decode(&at)?, &mut wanted)? {
                        views.push((at, Some(held)));
                    }
                }
            }
        }
        wanted.stop()?;
        Ok((parts, views, nested))
    }

    fn base(&self, address: &Address) -> Result<Base, Error> {
        let container = self.containers.get(address).ok_or_else(unheld)?;
        let maps = self
            .maps
            .get(&address.housing())
            .map_or_default(|mapped| mapped.maps.clone());
        Ok(Base {
            router: container.shelves.router.clone(),
            maps,
        })
    }

    /// docs/spec/principles.yaml, Cost
    fn documents(
        &mut self,
        address: &Address,
        ids: &[DocId],
        wanted: &mut Wanted,
    ) -> Result<Option<Documents>, Error> {
        for &id in ids {
            self.lend(address, id, wanted)?;
        }
        let container = self.containers.get(address).ok_or_else(unheld)?;
        let mut out = Documents::default();
        for &id in ids {
            match container.doc(id) {
                Some(Doc::Chunk(chunk)) => out.chunks.push(chunk.clone()),
                Some(Doc::Ids(ids)) => out.ids.push(ids.clone()),
                Some(Doc::Slots(slots)) => out.slots.push(slots.clone()),
                Some(Doc::Values(values)) => out.values.push(values.clone()),
                _ => return Ok(None),
            }
        }
        Ok(Some(out))
    }

    /// docs/spec/principles.yaml, Cost
    fn held_whole(
        &mut self,
        address: &Address,
        wanted: &mut Wanted,
    ) -> Result<Option<(Base, Documents)>, Error> {
        if !self.opened(address, wanted)? {
            return Ok(None);
        }
        let container = self.containers.get(address).ok_or_else(unheld)?;
        let ids = container.shelves.whole(container.content);
        let Some(docs) = self.documents(address, &ids, wanted)? else {
            return Ok(None);
        };
        Ok(Some((self.base(address)?, docs)))
    }

    /// docs/spec/principles.yaml, Cost
    fn chars(&mut self, address: &Address, entry: &Entry) -> Result<usize, Error> {
        let id = DocId::Chunk(entry.inc);
        let container = self.containers.get_mut(address).ok_or_else(unheld)?;
        if let Some(Doc::Chunk(chunk)) = container.doc(id) {
            return Ok(chunk.text.chars());
        }
        match self.docs.get(address, id)? {
            Found::Held(doc) => {
                let chars = match &*doc {
                    Doc::Chunk(chunk) => Some(chunk.text.chars()),
                    _ => None,
                };
                container.lent.insert(id, doc);
                Ok(chars.unwrap_or_else(|| usize::try_from(entry.chars).unwrap_or(usize::MAX)))
            }
            Found::Absent | Found::Unlent => Ok(usize::try_from(entry.chars).unwrap_or(usize::MAX)),
        }
    }

    /// docs/spec/fields/kinds.yaml, Diff
    fn seek(
        &mut self,
        address: &Address,
        kind: &Kind,
        (old, now, composed): (&Value, Value, bool),
        wanted: &mut Wanted,
    ) -> Result<Option<Part>, Error> {
        if !self.opened(address, wanted)? {
            return Ok(None);
        }
        let content = self.containers.get(address).ok_or_else(unheld)?.content;
        match content {
            Content::Keyed => Ok(Some(Part {
                address: address.spelled(),
                written: now,
                base: Some(self.base(address)?),
                takes: vec![Take::Whole(Documents {
                    slots: vec![held(kind, old)?],
                    ..Documents::default()
                })],
            })),
            Content::Tree => self.stood(address, old, &now, wanted),
            Content::List | Content::Text | Content::Marks => {
                self.windowed(address, content, (old, now, composed), wanted)
            }
        }
    }

    /// docs/spec/fields/kinds.yaml, Diff; docs/spec/fields/log.yaml, Intervals
    fn windowed(
        &mut self,
        address: &Address,
        content: Content,
        (old, now, composed): (&Value, Value, bool),
        wanted: &mut Wanted,
    ) -> Result<Option<Part>, Error> {
        let listed = content == Content::List;
        if Values::same(old, &now) {
            return Ok(Some(Part {
                address: address.spelled(),
                written: if listed {
                    Value::Array(Vec::new())
                } else {
                    Value::Null
                },
                base: None,
                takes: Vec::new(),
            }));
        }
        let units = Units::of(content, old, &now)?;
        let hunks = units.hunks(old, &now);
        let router = self
            .containers
            .get(address)
            .ok_or_else(unheld)?
            .shelves
            .router
            .clone();
        let mut windows: Vec<Windowed> = Vec::new();
        for hunk in hunks {
            let covering = self.covering(
                address,
                &router,
                hunk.old.0.saturating_sub(1),
                hunk.old.1 + 1,
            )?;
            joined(&mut windows, covering, hunk);
        }
        let ids: Vec<DocId> = windows
            .iter()
            .flat_map(|window| window.entries.iter().map(|entry| DocId::Chunk(entry.0)))
            .collect();
        let Some(chunks) = self.documents(address, &ids, wanted)? else {
            return Ok(None);
        };
        let held: FxHashMap<Inc, &Chunk> = chunks
            .chunks
            .iter()
            .map(|chunk| (chunk.inc, chunk))
            .collect();
        let mut takes = Vec::with_capacity(windows.len());
        for window in &windows {
            let chunks: Vec<Chunk> = window
                .entries
                .iter()
                .map(|entry| held.get(&entry.0).map(|chunk| (*chunk).clone()))
                .collect::<Option<_>>()
                .ok_or_else(unheld)?;
            let start = window.entries.first().map_or(window.past, |entry| entry.1);
            let end = match (window.entries.last(), chunks.last()) {
                (Some(entry), Some(chunk)) => entry.1 + chunk.text.chars(),
                _ => window.past,
            };
            if window.hunks.is_empty() {
                continue;
            }
            let values = if content == Content::Marks {
                let Some(values) = self.named(address, &chunks, wanted)? else {
                    return Ok(None);
                };
                values
            } else {
                Vec::new()
            };
            let docs = Documents {
                chunks,
                values,
                ..Documents::default()
            };
            takes.push(units.take(window, docs, (start, end))?);
        }
        let written = if listed {
            sparse(old, &now, &takes, composed)
        } else {
            Value::Null
        };
        Ok(Some(Part {
            address: address.spelled(),
            written,
            base: Some(Base {
                router,
                maps: self.base(address)?.maps,
            }),
            takes,
        }))
    }

    /// docs/spec/principles.yaml, Cost
    fn covering(
        &mut self,
        address: &Address,
        router: &Router,
        from: usize,
        to: usize,
    ) -> Result<(Vec<(Inc, usize)>, usize), Error> {
        let mut at = 0;
        let mut entries = Vec::new();
        for entry in router.entries() {
            let chars = self.chars(address, entry)?;
            let next = at + chars;
            let covers = next > from && at < to.max(from + 1);
            let empty = chars == 0 && at >= from && at <= to;
            if covers || empty {
                entries.push((entry.inc, at));
            }
            at = next;
        }
        Ok((entries, at))
    }

    /// docs/spec/fields/kinds.yaml, Diff
    fn named(
        &mut self,
        address: &Address,
        chunks: &[Chunk],
        wanted: &mut Wanted,
    ) -> Result<Option<Vec<crate::chunk::values::Values>>, Error> {
        let container = self.containers.get(address).ok_or_else(unheld)?;
        let valued = &container.shelves.valued;
        let numbers: BTreeSet<Inc> = chunks
            .iter()
            .flat_map(|chunk| chunk.marks.stretches.iter())
            .filter_map(|stretch| valued.find(stretch.id))
            .collect();
        let ids: Vec<DocId> = valued
            .shelves
            .iter()
            .filter(|shelf| numbers.contains(&shelf.number))
            .map(|shelf| DocId::Values(shelf.number))
            .collect();
        Ok(self
            .documents(address, &ids, wanted)?
            .map(|docs| docs.values))
    }

    /// docs/spec/fields/kinds.yaml, Diff
    fn stood(
        &mut self,
        address: &Address,
        old: &Value,
        now: &Value,
        wanted: &mut Wanted,
    ) -> Result<Option<Part>, Error> {
        let subtrees = Subtrees::new(old, now)?;
        let viewed = subtrees.viewed()?;
        let container = self.containers.get(address).ok_or_else(unheld)?;
        let mut numbers = Vec::new();
        for (id, _) in &viewed {
            let number = container.shelves.index.find(id)?;
            if !numbers.contains(&DocId::Ids(number)) {
                numbers.push(DocId::Ids(number));
            }
        }
        let before = wanted.marked();
        let Some(ids) = self.documents(address, &numbers, wanted)? else {
            return Ok(None);
        };
        if wanted.marked() != before {
            return Ok(None);
        }
        let maps = self.base(address)?.maps;
        let mut vertices = Vec::with_capacity(viewed.len());
        let mut incs: Vec<DocId> = Vec::new();
        for (id, value) in viewed {
            let placed = ids
                .ids
                .iter()
                .find_map(|held| held.get(&id))
                .ok_or_else(|| unwindowed("a tree's node the index does not hold"))?;
            let pieces = maps.current(
                &Span {
                    run: std::rc::Rc::clone(&placed.run),
                    off: placed.off,
                    len: 1,
                },
                u32::MAX,
                &mut ChosenSet::default(),
            )?;
            let [key] = <[Span; 1]>::try_from(pieces).map_err(|_| {
                Error::mismatch("an item's key that is not one key of the standing incarnations")
            })?;
            let inc = inc_of(&key.run).ok_or_else(unheld)?;
            if !incs.contains(&DocId::Chunk(inc)) {
                incs.push(DocId::Chunk(inc));
            }
            let parent = placed.node.as_ref().and_then(|node| node.parent);
            vertices.push((key, id, value, parent));
        }
        let Some(chunks) = self.documents(address, &incs, wanted)? else {
            return Ok(None);
        };
        Ok(Some(Part {
            address: address.spelled(),
            written: subtrees.written()?,
            base: Some(self.base(address)?),
            takes: vec![correct::standing(&chunks.chunks, vertices)?],
        }))
    }
}

/// docs/spec/fields/log.yaml, Intervals
fn joined(windows: &mut Vec<Windowed>, (entries, past): (Vec<(Inc, usize)>, usize), hunk: Hunk) {
    let joins = match (windows.last(), entries.first()) {
        (Some(last), Some(first)) => last.entries.last().is_some_and(|held| first.1 <= held.1),
        _ => false,
    };
    match windows.last_mut() {
        Some(last) if joins => {
            for entry in entries {
                if !last.entries.iter().any(|held| held.0 == entry.0) {
                    last.entries.push(entry);
                }
            }
            last.past = past;
            last.hunks.push(hunk);
        }
        _ => windows.push(Windowed {
            entries,
            past,
            hunks: vec![hunk],
        }),
    }
}

struct Windowed {
    entries: Vec<(Inc, usize)>,
    past: usize,
    hunks: Vec<Hunk>,
}

/// docs/spec/fields/log.yaml, Intervals
#[derive(Clone, Copy)]
struct Hunk {
    old: (usize, usize),
    now: (usize, usize),
}

/// docs/spec/fields/log.yaml, Intervals
fn hull(old: usize, now: usize, same: &dyn Fn(usize, usize) -> bool) -> Hunk {
    let mut prefix = 0;
    while prefix < old && prefix < now && same(prefix, prefix) {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.min(now) - prefix && same(old - 1 - suffix, now - 1 - suffix) {
        suffix += 1;
    }
    Hunk {
        old: (prefix, old - suffix),
        now: (prefix, now - suffix),
    }
}

/// docs/spec/fields/log.yaml, Intervals
fn changed<K: Eq + std::hash::Hash>(
    old: &[Option<K>],
    now: &[Option<K>],
    same: &dyn Fn(usize, usize) -> bool,
) -> Vec<Hunk> {
    let whole = hull(old.len(), now.len(), same);
    let (from, old_to) = whole.old;
    let now_to = whole.now.1;
    if from == old_to && from == now_to {
        return Vec::new();
    }
    let mut keyed: FxHashMap<&K, (Vec<usize>, Vec<usize>)> = FxHashMap::default();
    for (side, keys, to) in [(0, old, old_to), (1, now, now_to)] {
        for at in from..to {
            if let Some(Some(key)) = keys.get(at) {
                let held = keyed.entry(key).or_default();
                if side == 0 {
                    held.0.push(at);
                } else {
                    held.1.push(at);
                }
            }
        }
    }
    let mut pairs = Vec::new();
    for at in from..now_to {
        if let Some(Some(key)) = now.get(at)
            && let Some((olds, nows)) = keyed.get(key)
            && let ([was], [_]) = (olds.as_slice(), nows.as_slice())
            && same(*was, at)
        {
            pairs.push((*was, at));
        }
    }
    let seq: Vec<usize> = pairs.iter().map(|pair| pair.0).collect();
    let mut lis = Lis::default();
    let mut anchors: Vec<(usize, usize)> = lis
        .increasing(&seq)
        .iter()
        .filter_map(|index| pairs.get(*index).copied())
        .collect();
    anchors.push((old_to, now_to));
    let mut runs = Vec::new();
    let (mut was, mut is) = (from, from);
    for (anchor_old, anchor_now) in anchors {
        let (base_old, base_now) = (was, is);
        let run = hull(
            anchor_old.saturating_sub(was),
            anchor_now.saturating_sub(is),
            &|at, to| same(base_old + at, base_now + to),
        );
        if run.old.0 < run.old.1 || run.now.0 < run.now.1 {
            runs.push(Hunk {
                old: (was + run.old.0, was + run.old.1),
                now: (is + run.now.0, is + run.now.1),
            });
        }
        was = anchor_old + 1;
        is = anchor_now + 1;
    }
    let reach = reach(&runs, keyed.values());
    let mut out = Vec::new();
    let mut run = 0;
    while run < runs.len() {
        let mut high = reach.get(run).copied().unwrap_or(run);
        let mut next = run;
        while next <= high {
            high = high.max(reach.get(next).copied().unwrap_or(next));
            next += 1;
        }
        if let (Some(first), Some(last)) = (runs.get(run), runs.get(high)) {
            out.push(Hunk {
                old: (first.old.0, last.old.1),
                now: (first.now.0, last.now.1),
            });
        }
        run = high + 1;
    }
    out
}

/// docs/spec/fields/log.yaml, Intervals
fn reach<'k>(
    runs: &[Hunk],
    keyed: impl Iterator<Item = &'k (Vec<usize>, Vec<usize>)>,
) -> Vec<usize> {
    let mut reach: Vec<usize> = (0..runs.len()).collect();
    for (olds, nows) in keyed {
        if olds.len() + nows.len() < 2 {
            continue;
        }
        let mut inside = FxHashSet::default();
        let mut touched = BTreeSet::new();
        for (side, ats) in [(0, olds), (1, nows)] {
            for &at in ats {
                let end = |hunk: &Hunk| if side == 0 { hunk.old } else { hunk.now };
                let run = runs.partition_point(|hunk| end(hunk).1 <= at);
                if runs.get(run).is_some_and(|hunk| end(hunk).0 <= at) {
                    inside.insert(run);
                    touched.insert(run);
                } else if run > 0 && run < runs.len() {
                    touched.insert(run - 1);
                    touched.insert(run);
                }
            }
        }
        if inside.is_empty() || touched.len() < 2 {
            continue;
        }
        let (Some(&low), Some(&high)) = (touched.first(), touched.last()) else {
            continue;
        };
        for slot in reach.iter_mut().take(high + 1).skip(low) {
            *slot = (*slot).max(high);
        }
    }
    reach
}

/// docs/spec/fields/kinds.yaml, Diff
enum Units<'v> {
    List(&'v [Value], &'v [Value]),
    Text(Vec<char>, Vec<char>),
    Marks {
        was: Vec<Styled>,
        is: Vec<Styled>,
        chars: Vec<char>,
        marks: Vec<Mark<'v>>,
    },
}

type Styled = (char, Vec<(String, Vec<u8>)>);

fn encoded(value: &Value) -> Vec<u8> {
    let mut out = Bytes::new();
    value.write(&mut out);
    out.finish()
}

fn styled(text: &str, marks: &[Mark<'_>]) -> Vec<Styled> {
    let mut out: Vec<Styled> = text.chars().map(|char| (char, Vec::new())).collect();
    for mark in marks {
        let spelled = (mark.key.to_owned(), encoded(mark.value));
        for at in mark.from..mark.to {
            if let Some((_, over)) = out.get_mut(at) {
                over.push(spelled.clone());
            }
        }
    }
    for (_, over) in &mut out {
        over.sort();
    }
    out
}

pub(super) fn shown(value: &Value) -> Result<(&str, Vec<Mark<'_>>), Error> {
    let (text, marks) = marks::written(value)?;
    let chars = text.chars().count();
    let marks = marks
        .iter()
        .map(|mark| Mark::read(mark, chars))
        .collect::<Result<_, _>>()?;
    Ok((text, marks))
}

impl<'v> Units<'v> {
    fn of(content: Content, old: &'v Value, now: &'v Value) -> Result<Self, Error> {
        match (content, old, now) {
            (Content::List, Value::Array(old), Value::Array(now)) => Ok(Self::List(old, now)),
            (Content::List, ..) => Err(Error::invalid("a list's value is an array")),
            (Content::Text, Value::String(old), Value::String(now)) => {
                Ok(Self::Text(old.chars().collect(), now.chars().collect()))
            }
            (Content::Text, ..) => Err(Error::invalid("a text's value is a string")),
            _ => {
                let (old_text, old_marks) = shown(old)?;
                let (now_text, now_marks) = shown(now)?;
                Ok(Self::Marks {
                    was: styled(old_text, &old_marks),
                    is: styled(now_text, &now_marks),
                    chars: now_text.chars().collect(),
                    marks: now_marks,
                })
            }
        }
    }

    fn old(&self) -> usize {
        match self {
            Self::List(old, _) => old.len(),
            Self::Text(old, _) => old.len(),
            Self::Marks { was, .. } => was.len(),
        }
    }

    fn now(&self) -> usize {
        match self {
            Self::List(_, now) => now.len(),
            Self::Text(_, now) => now.len(),
            Self::Marks { is, .. } => is.len(),
        }
    }

    fn same(&self, at: usize, to: usize) -> bool {
        match self {
            Self::List(old, now) => match (old.get(at), now.get(to)) {
                (Some(old), Some(now)) => Values::same(old, now),
                (old, now) => old.is_none() && now.is_none(),
            },
            Self::Text(old, now) => old.get(at).is_some() && old.get(at) == now.get(to),
            Self::Marks { was, is, .. } => was.get(at).is_some() && was.get(at) == is.get(to),
        }
    }

    /// docs/spec/fields/log.yaml, Intervals
    fn hunks(&self, old: &Value, now: &Value) -> Vec<Hunk> {
        let same = |at, to| self.same(at, to);
        match (self, old, now) {
            (Self::List(old, now), ..) => {
                let keys = |items: &[Value]| -> Vec<Option<Vec<u8>>> {
                    items
                        .iter()
                        .map(|item| {
                            Some(match id_of(item) {
                                Some(id) => [b"$", id.as_bytes()].concat(),
                                None => [b"#".as_slice(), &encoded(item)].concat(),
                            })
                        })
                        .collect()
                };
                changed(&keys(old), &keys(now), &same)
            }
            (Self::Text(..), Value::String(old), Value::String(now)) => {
                streamed(&|| Box::new(old.chars()), now)
                    .0
                    .into_iter()
                    .map(|window| Hunk {
                        old: (window.from, window.to),
                        now: (window.at, window.at + window.len),
                    })
                    .collect()
            }
            _ => vec![hull(self.old(), self.now(), &same)],
        }
    }

    /// docs/spec/fields/log.yaml, Intervals
    fn take(
        &self,
        window: &Windowed,
        docs: Documents,
        (start, end): (usize, usize),
    ) -> Result<Take, Error> {
        let (Some(first), Some(last)) = (window.hunks.first(), window.hunks.last()) else {
            return Err(unwindowed("a window with no hunk"));
        };
        let from = (start + first.now.0)
            .checked_sub(first.old.0)
            .ok_or_else(|| unwindowed("a window before its list"))?;
        let to = self.now().min(
            (end + last.now.1)
                .checked_sub(last.old.1)
                .ok_or_else(|| unwindowed("a window before its list"))?,
        );
        Ok(match self {
            Units::List(..) => Take::Items(docs, from, to),
            Units::Text(..) => Take::Written(
                docs,
                self.part(from, to),
                Some(
                    window
                        .hunks
                        .iter()
                        .map(|hunk| Window {
                            from: hunk.old.0.saturating_sub(start),
                            to: hunk.old.1.saturating_sub(start),
                            at: hunk.now.0.saturating_sub(from),
                            len: hunk.now.1.saturating_sub(hunk.now.0),
                        })
                        .collect(),
                ),
            ),
            Units::Marks { .. } => Take::Written(docs, self.part(from, to), None),
        })
    }

    fn part(&self, from: usize, to: usize) -> Value {
        match self {
            Self::List(_, now) => Value::Array(now.get(from..to).unwrap_or_default().to_vec()),
            Self::Text(_, now) => {
                Value::String(now.get(from..to).unwrap_or_default().iter().collect())
            }
            Self::Marks { chars, marks, .. } => {
                let mut out = Object::new();
                let clipped = marks
                    .iter()
                    .filter_map(|mark| {
                        let (lo, hi) = (mark.from.max(from), mark.to.min(to));
                        (lo < hi).then(|| {
                            let mut each = Object::new();
                            each.insert("from", position(lo - from));
                            each.insert("key", Value::String(mark.key.to_owned()));
                            each.insert("to", position(hi - from));
                            each.insert("value", mark.value.clone());
                            Value::Object(each)
                        })
                    })
                    .collect();
                out.insert("marks", Value::Array(clipped));
                out.insert(
                    "text",
                    Value::String(chars.get(from..to).unwrap_or_default().iter().collect()),
                );
                Value::Object(out)
            }
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "docs/spec/fields/kinds.yaml, Diff"
)]
fn position(at: usize) -> Value {
    Value::Float64(at as f64)
}

/// docs/spec/fields/kinds.yaml, Diff, Composed
fn sparse(old: &Value, now: &Value, takes: &[Take], composed: bool) -> Value {
    let (Value::Array(old), Value::Array(now)) = (old, now) else {
        return now.clone();
    };
    let mut read = FxHashSet::default();
    for take in takes {
        if let Take::Items(_, from, to) = take {
            read.extend(*from..*to);
        }
    }
    let held: FxHashMap<Option<&str>, &Value> =
        old.iter().map(|each| (id_of(each), each)).collect();
    Value::Array(
        now.iter()
            .enumerate()
            .map(|(at, each)| {
                if read.contains(&at) {
                    return each.clone();
                }
                match held.get(&id_of(each)) {
                    _ if !composed => Value::Null,
                    Some(was) if Values::same(was, each) => Value::Null,
                    _ => each.clone(),
                }
            })
            .collect(),
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unkeyed(what: &str) -> Error {
    Error::mismatch(format!("a keyed container's {what}"))
}

/// docs/spec/fields/kinds.yaml, Composed; docs/spec/fields/conflicts.yaml, Keyed
fn held(kind: &Kind, value: &Value) -> Result<Slots, Error> {
    let mut out = Vec::new();
    entries(kind, &mut Vec::new(), value, &mut out, true)?;
    out.sort_by(|a: &Slot, b: &Slot| a.name.cmp(&b.name));
    Ok(Slots::new(0, out))
}

/// docs/spec/fields/kinds.yaml, Composed
pub(super) fn entries(
    kind: &Kind,
    path: &mut Vec<String>,
    value: &Value,
    out: &mut Vec<Slot>,
    heads: bool,
) -> Result<(), Error> {
    let name = |path: &[String]| -> Arc<[u8]> { named(path, None) };
    match kind {
        Kind::Map(_) => {
            if !path.is_empty() {
                out.push(Slot::plain(name(path), Value::Null));
            }
            let Value::Object(fields) = value else {
                return Err(unkeyed("map that is not an object"));
            };
            for (key, held) in fields.iter() {
                path.push(key.to_string());
                match kind.field(key) {
                    None => out.push(Slot::plain(name(path), held.clone())),
                    Some(Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_)) => {
                        if heads {
                            out.push(Slot::plain(name(path), Value::Null));
                        }
                    }
                    Some(inner) => entries(inner, path, held, out, heads)?,
                }
                path.pop();
            }
            Ok(())
        }
        Kind::Set => {
            if !path.is_empty() {
                out.push(Slot::plain(name(path), Value::Null));
            }
            let Value::Array(members) = value else {
                return Err(unkeyed("set that is not an array"));
            };
            for member in members {
                out.push(Slot::plain(named(path, Some(member)), Value::Null));
            }
            Ok(())
        }
        Kind::Count => match value {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "docs/spec/fields/conflicts.yaml, Exact"
            )]
            Value::Float64(count) if count.fract() == 0.0 && count.is_finite() => {
                out.push(Slot::plain(name(path), Value::Int64(*count as i64)));
                Ok(())
            }
            Value::Int64(count) => {
                out.push(Slot::plain(name(path), Value::Int64(*count)));
                Ok(())
            }
            _ => Err(unkeyed("count that is not an integer")),
        },
        Kind::Cell => {
            out.push(Slot::plain(name(path), value.clone()));
            Ok(())
        }
        Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_) | Kind::Value => {
            Err(unkeyed("entry its kind does not hold"))
        }
    }
}

/// docs/spec/fields/kinds.yaml, Diff
struct Now {
    id: Option<ItemId>,
    value: Object,
    parent: Option<usize>,
    children: Vec<usize>,
}

/// docs/spec/fields/kinds.yaml, Diff; docs/spec/fields/log.yaml, Intervals
struct Subtrees {
    was: FxHashMap<String, (Value, usize)>,
    under: FxHashMap<String, Vec<String>>,
    nodes: Vec<Now>,
    roots: Vec<usize>,
    viewed: FxHashSet<String>,
    taken: FxHashSet<usize>,
}

const ROOT: &str = "";

fn own(fields: &Object) -> Object {
    let mut out = Object::new();
    for (key, held) in fields.iter() {
        if key != "_id" && key != "parent" {
            out.insert(key, held.clone());
        }
    }
    out
}

impl Subtrees {
    fn new(old: &Value, now: &Value) -> Result<Self, Error> {
        let (Value::Array(old), Value::Array(now)) = (old, now) else {
            return Err(Error::invalid("a tree's value is an array"));
        };
        let mut out = Self {
            was: FxHashMap::default(),
            under: FxHashMap::default(),
            nodes: Vec::with_capacity(now.len()),
            roots: Vec::new(),
            viewed: FxHashSet::default(),
            taken: FxHashSet::default(),
        };
        for node in old {
            let (Value::Object(fields), Some(Value::String(id))) = (node, node.get("_id")) else {
                return Err(unwindowed("a tree's node with no _id"));
            };
            let parent = match fields.get("parent") {
                Some(Value::String(parent)) => parent.clone(),
                _ => ROOT.to_owned(),
            };
            let at = out.was.len();
            out.was.insert(id.clone(), (Value::Object(own(fields)), at));
            out.under.entry(parent).or_default().push(id.clone());
        }
        out.place(now)?;
        let mut arrays: Vec<(Option<String>, Option<usize>, Vec<usize>)> =
            vec![(Some(ROOT.to_owned()), None, out.roots.clone())];
        let mut at = 0;
        while let Some((parent, node, children)) = arrays.get(at).cloned() {
            for &child in &children {
                let entry = out.nodes.get(child).ok_or_else(unheld)?;
                arrays.push((
                    entry.id.map(|id| id.text()),
                    Some(child),
                    entry.children.clone(),
                ));
            }
            let olds = parent
                .and_then(|parent| out.under.get(&parent).cloned())
                .unwrap_or_default();
            out.stretch(&olds, node, &children);
            if let Some(node) = node
                && let Some(entry) = out.nodes.get(node)
                && let Some(id) = entry.id
                && let Some((was, _)) = out.was.get(&id.text())
                && !Values::same(was, &Value::Object(entry.value.clone()))
            {
                out.take(node);
            }
            at += 1;
        }
        let taken: Vec<usize> = out.taken.iter().copied().collect();
        for node in taken {
            let mut up = out.nodes.get(node).and_then(|entry| entry.parent);
            while let Some(parent) = up
                && !out.taken.contains(&parent)
            {
                out.take(parent);
                up = out.nodes.get(parent).and_then(|entry| entry.parent);
            }
        }
        Ok(out)
    }

    /// docs/spec/fields/kinds.yaml, Opaque
    fn place(&mut self, now: &[Value]) -> Result<(), Error> {
        let mut names = FxHashSet::default();
        for (node, at) in flat::preorder(now)? {
            let Value::Object(fields) = node else {
                return Err(Error::invalid("an object list's item is an object"));
            };
            let id = match fields.get("_id") {
                None => None,
                Some(Value::String(spelled)) => {
                    let id = ItemId::decode(spelled).ok_or_else(|| {
                        Error::invalid(format!("an _id the field does not hold: {spelled}"))
                    })?;
                    if !names.insert(id.text()) {
                        return Err(Error::invalid(format!("an _id written twice: {spelled}")));
                    }
                    Some(id)
                }
                Some(_) => return Err(Error::invalid("an _id is the string a read gave")),
            };
            let here = self.nodes.len();
            self.nodes.push(Now {
                id,
                value: own(fields),
                parent: at,
                children: Vec::new(),
            });
            match at.and_then(|parent| self.nodes.get_mut(parent)) {
                Some(parent) => parent.children.push(here),
                None => self.roots.push(here),
            }
        }
        Ok(())
    }

    fn take(&mut self, node: usize) {
        self.taken.insert(node);
        if let Some(id) = self.nodes.get(node).and_then(|entry| entry.id) {
            self.viewed.insert(id.text());
        }
    }

    /// docs/spec/fields/log.yaml, Intervals
    fn stretch(&mut self, olds: &[String], parent: Option<usize>, nows: &[usize]) {
        let keys: Vec<Option<String>> = nows
            .iter()
            .map(|node| {
                self.nodes
                    .get(*node)
                    .and_then(|entry| entry.id.map(|id| id.text()))
            })
            .collect();
        let olds_keyed: Vec<Option<String>> = olds.iter().cloned().map(Some).collect();
        let runs = changed(
            &olds_keyed,
            &keys,
            &|at, to| matches!((keys.get(to), olds.get(at)), (Some(Some(key)), Some(old)) if key == old),
        );
        if runs.is_empty() {
            return;
        }
        for run in &runs {
            let from = run.old.0.saturating_sub(1);
            for id in olds
                .get(from..(run.old.1 + 1).min(olds.len()))
                .unwrap_or_default()
            {
                self.viewed.insert(id.clone());
            }
            let from = run.now.0.saturating_sub(1);
            for &node in nows
                .get(from..(run.now.1 + 1).min(nows.len()))
                .unwrap_or_default()
            {
                self.take(node);
            }
        }
        if let Some(parent) = parent {
            self.take(parent);
        }
    }

    fn viewed(&self) -> Result<Vec<(ItemId, Value)>, Error> {
        let mut out = Vec::with_capacity(self.viewed.len());
        for text in &self.viewed {
            let Some((value, at)) = self.was.get(text) else {
                continue;
            };
            let id = ItemId::decode(text)
                .ok_or_else(|| unwindowed("a tree's node the index does not hold"))?;
            out.push((*at, id, value.clone()));
        }
        out.sort_by_key(|each| each.0);
        Ok(out.into_iter().map(|(_, id, value)| (id, value)).collect())
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "docs/spec/fields/kinds.yaml, Diff"
    )]
    fn written(&self) -> Result<Value, Error> {
        let mut out = Vec::new();
        let mut places: FxHashMap<usize, usize> = FxHashMap::default();
        let mut stack: Vec<usize> = self.roots.iter().rev().copied().collect();
        while let Some(node) = stack.pop() {
            let entry = self.nodes.get(node).ok_or_else(unheld)?;
            if self.taken.contains(&node) {
                let parent = entry.parent.and_then(|parent| places.get(&parent).copied());
                if entry.parent.is_some() && parent.is_none() {
                    return Err(unwindowed("a taken node's parent untaken"));
                }
                places.insert(node, out.len());
                let mut written = entry.value.clone();
                if let Some(id) = entry.id {
                    written.insert("_id", Value::String(id.text()));
                }
                if let Some(parent) = parent {
                    written.insert("parent", Value::Float64(parent as f64));
                }
                out.push(Value::Object(written));
            }
            stack.extend(entry.children.iter().rev());
        }
        Ok(Value::Array(out))
    }
}
