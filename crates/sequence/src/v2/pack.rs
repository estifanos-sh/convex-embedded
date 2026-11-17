//! A stored order page's runs, packed against each other: a page names its
//! writers once, and each run spells its ids, depth and tags as differences from the run before
//! it, so a run of a fragmented text costs a few bytes rather than its ids' 50. Only a stored leaf
//! page is packed.
//!
//! `count(writers) writer* count(leaves) (count(runs) run*)*`, a run being
//! `u8(flags) [u64(writer)] i64(clock) u32(len) i64(depth) [id(parent)] i64(seq) u32(op)
//! [i64(seq) u32(op) u8(slope)] [i64(dropped)] [i64(named)] [extra]`. An id is
//! `u64(writer) i64(clock)`, its clock against the writer's next (the clock after the last run of
//! it the page holds before); a run's depth is against the end of the run before, its seq against
//! that run's, and its delete, drop, named and extra seqs against its own placement.
//!
//! A node's children are packed the same way: `count(writers) writer* count(children) child*`, a
//! child being `u8(flags) [id(anchor) i64(version) | key] summary lazy u64(bytes) [id(anchor)]`:
//! its key the one before's, or its anchor and version (its tree, container and level the page's
//! children's), or whole; its version against the key before's, and an id's clock against the
//! last of its writer the page wrote.
//! `packages/embedded/src/sequence/v2/pack.ts` writes the same bytes.

use std::sync::Arc;

use rustc_hash::FxHashMap;
use value::{Reader, Refusal, Writer as Bytes};

use crate::id::{Id, SAFE, WRITER, Writer};

use super::order::Child;
use super::run::{Branch, Extra, Run};
use super::store::{Key, Position, Span, Tree};
use super::summary::{Lazy, Summary};
use super::tag::{Tag, Under};

const PARENT: u8 = 0b11;
const BEFORE: u8 = 1;
const NAMED_ID: u8 = 2;
const DELETED: u8 = 1 << 2;
const DROPPED: u8 = 1 << 3;
const EXTRA: u8 = 1 << 4;
const STRIDE: u8 = 1 << 5;
const NAMED: u8 = 1 << 6;
const SAME: u8 = 1 << 7;
const SAME_KEY: u8 = 1;
const ANCHOR: u8 = 1 << 1;
const WHOLE_KEY: u8 = 1 << 2;

/// The state a page's runs are spelled against: its writers, each one's next clock, and the run
/// before.
#[derive(Default)]
pub struct Pack {
    writers: Vec<Writer>,
    index: FxHashMap<Writer, usize>,
    clocks: Vec<u64>,
    before: Option<(Writer, u64, u32, u32, u64)>,
}

/// `value - base`, both at most 2^53 − 1.
fn delta(value: u64, base: u64) -> i64 {
    value.cast_signed().wrapping_sub(base.cast_signed())
}

impl Pack {
    /// `leaves`, each its runs, as one stored page's packed body.
    pub fn write(out: &mut Bytes, leaves: &[Vec<Run>]) {
        let held: Vec<&[Run]> = leaves.iter().map(Vec::as_slice).collect();
        Self::default().body(out, &held);
    }

    /// The encoded size of `runs` packed as a page of their own, spelled against this pack's
    /// tables emptied first: a persist measures leaf after leaf in one pack.
    pub fn size(&mut self, runs: &[Run]) -> u64 {
        self.writers.clear();
        self.index.clear();
        self.clocks.clear();
        self.before = None;
        let mut out = Bytes::measure();
        self.body(&mut out, &[runs]);
        u64::try_from(out.size()).unwrap_or(u64::MAX)
    }

    fn body(&mut self, out: &mut Bytes, leaves: &[&[Run]]) {
        let pack = self;
        for run in leaves.iter().copied().flatten() {
            pack.name(run);
        }
        out.count(pack.writers.len());
        for writer in &pack.writers {
            out.raw(&writer.0);
        }
        out.count(leaves.len());
        for runs in leaves {
            out.count(runs.len());
            for run in *runs {
                pack.run(out, run);
            }
        }
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Vec<Vec<Run>>, Refusal> {
        let mut pack = Self::default();
        let writers = reader.count()?;
        for _ in 0..writers {
            let at = reader.at();
            let bytes: [u8; WRITER] = reader
                .take(WRITER)?
                .try_into()
                .map_err(|_| reader.refusal_at(at, "a writer"))?;
            pack.add(Writer(bytes));
        }
        let count = reader.count()?;
        let mut leaves = Vec::with_capacity(count.min(64));
        for _ in 0..count {
            let held = reader.count()?;
            let mut runs = Vec::with_capacity(held.min(64));
            for _ in 0..held {
                runs.push(pack.read_run(reader)?);
            }
            leaves.push(runs);
        }
        Ok(leaves)
    }

    /// A node's children, as `position`'s page writes them.
    pub fn write_children(out: &mut Bytes, position: &Position, children: &[Child]) {
        let mut pack = Self::default();
        for child in children {
            if let Some(anchor) = Self::derived(position, &child.key) {
                pack.add(anchor.writer);
            }
            if let Some(anchor) = child.anchor {
                pack.add(anchor.writer);
            }
        }
        out.count(pack.writers.len());
        for writer in &pack.writers {
            out.raw(&writer.0);
        }
        out.count(children.len());
        let mut version = 0;
        let mut before: Option<&Key> = None;
        for child in children {
            let derived = Self::derived(position, &child.key);
            let mut flags = 0;
            if before == Some(&child.key) {
                flags |= SAME_KEY;
            } else if derived.is_none() {
                flags |= WHOLE_KEY;
            }
            if child.anchor.is_some() {
                flags |= ANCHOR;
            }
            out.byte(flags);
            if flags & SAME_KEY == 0 {
                match derived {
                    Some(anchor) => {
                        pack.next(out, &anchor);
                        out.i64(delta(child.key.version, version));
                    }
                    None => child.key.write(out),
                }
                version = child.key.version;
            }
            child.summary.write(out);
            child.lazy.write(out);
            out.u64(child.bytes);
            if let Some(anchor) = &child.anchor {
                pack.next(out, anchor);
            }
            before = Some(&child.key);
        }
    }

    pub fn read_children(
        reader: &mut Reader<'_>,
        position: &Position,
    ) -> Result<Vec<Child>, Refusal> {
        let mut pack = Self::default();
        let writers = reader.count()?;
        for _ in 0..writers {
            let at = reader.at();
            let bytes: [u8; WRITER] = reader
                .take(WRITER)?
                .try_into()
                .map_err(|_| reader.refusal_at(at, "a writer"))?;
            pack.add(Writer(bytes));
        }
        let count = reader.count()?;
        let mut children: Vec<Child> = Vec::with_capacity(count.min(64));
        let mut version = 0;
        for _ in 0..count {
            let at = reader.at();
            let flags = reader.byte()?;
            if flags & !(SAME_KEY | ANCHOR | WHOLE_KEY) != 0 {
                return Err(reader.refusal_at(at, "a packed child's flags"));
            }
            let key = if flags & SAME_KEY != 0 {
                children
                    .last()
                    .map(|child| child.key.clone())
                    .ok_or_else(|| reader.refusal_at(at, "a child before"))?
            } else if flags & WHOLE_KEY != 0 {
                Key::read(reader)?
            } else {
                let anchor = pack.read_next(reader)?;
                let level = position
                    .level
                    .checked_sub(1)
                    .ok_or_else(|| reader.refusal_at(at, "a child of a leaf"))?;
                Key {
                    position: Position {
                        tree: Tree::Order,
                        container: position.container,
                        level,
                        anchor: Span::from(&anchor.bytes()[..]),
                    },
                    version: Self::sum(reader, version)?,
                }
            };
            version = key.version;
            let summary = Summary::read(reader)?;
            let lazy = Lazy::read(reader)?;
            let bytes = reader.u64()?;
            let anchor = if flags & ANCHOR == 0 {
                None
            } else {
                Some(pack.read_next(reader)?)
            };
            children.push(Child {
                key,
                summary,
                lazy,
                bytes,
                anchor,
            });
        }
        Ok(children)
    }

    /// The anchor of a child key the page's own position gives every other part of.
    fn derived(position: &Position, key: &Key) -> Option<Id> {
        let child = &key.position;
        (child.tree == Tree::Order
            && child.container == position.container
            && u16::from(child.level) + 1 == u16::from(position.level))
        .then(|| Id::decode(&child.anchor))
        .flatten()
    }

    /// `id`, its clock against the last of its writer written, which it becomes.
    fn next(&mut self, out: &mut Bytes, id: &Id) {
        let at = self.index.get(&id.writer).copied().unwrap_or(0);
        out.u64(self.writer(id.writer));
        out.i64(delta(id.clock, self.clocks.get(at).copied().unwrap_or(0)));
        if let Some(clock) = self.clocks.get_mut(at) {
            *clock = id.clock;
        }
    }

    fn read_next(&mut self, reader: &mut Reader<'_>) -> Result<Id, Refusal> {
        let writer = self.read_writer(reader)?;
        let clock = Self::sum(reader, self.clocks[writer])?;
        self.clocks[writer] = clock;
        Ok(Id {
            writer: self.writers[writer],
            clock,
        })
    }

    fn add(&mut self, writer: Writer) -> usize {
        if let Some(at) = self.index.get(&writer) {
            return *at;
        }
        self.index.insert(writer, self.writers.len());
        self.writers.push(writer);
        self.clocks.push(0);
        self.writers.len() - 1
    }

    /// Every writer `run` names, into the table in the order it names them.
    fn name(&mut self, run: &Run) {
        self.add(run.first.writer);
        if let Some(parent) = run.parent {
            self.add(parent.writer);
        }
        if let Some(extra) = &run.extra {
            for id in [extra.item, extra.next, extra.latest].into_iter().flatten() {
                self.add(id.writer);
            }
            if let Some(Under::After(id)) = extra.under() {
                self.add(id.writer);
            }
            for (writer, _) in extra.authored() {
                self.add(*writer);
            }
            if let Some(owner) = extra.owner() {
                self.add(owner);
            }
        }
    }

    fn writer(&self, writer: Writer) -> u64 {
        self.index
            .get(&writer)
            .map_or(u64::MAX, |at| u64::try_from(*at).unwrap_or(u64::MAX))
    }

    fn id(&self, out: &mut Bytes, id: &Id) {
        let at = self.index.get(&id.writer).copied().unwrap_or(0);
        out.u64(self.writer(id.writer));
        out.i64(delta(id.clock, self.clocks.get(at).copied().unwrap_or(0)));
    }

    fn run(&mut self, out: &mut Bytes, run: &Run) {
        let before = self.before;
        let last = before.map(|(writer, clock, len, _, _)| Id {
            writer,
            clock: clock + u64::from(len) - 1,
        });
        let mut flags = match run.parent {
            None => 0,
            Some(parent) if Some(parent) == last => BEFORE,
            Some(_) => NAMED_ID,
        };
        if run.deleted.is_some() {
            flags |= DELETED;
        }
        if run.dropped.is_some() {
            flags |= DROPPED;
        }
        if run.extra.is_some() {
            flags |= EXTRA;
        }
        if run.stride {
            flags |= STRIDE;
        }
        if run.named != 0 {
            flags |= NAMED;
        }
        let same = before.is_some_and(|(writer, ..)| writer == run.first.writer);
        if same {
            flags |= SAME;
        }
        out.byte(flags);
        let at = self.index.get(&run.first.writer).copied().unwrap_or(0);
        if !same {
            out.u64(self.writer(run.first.writer));
        }
        out.i64(delta(
            run.first.clock,
            self.clocks.get(at).copied().unwrap_or(0),
        ));
        out.u32(run.len);
        let end = before.map_or_default(|(_, _, len, depth, _)| u64::from(depth) + u64::from(len));
        out.i64(delta(u64::from(run.depth), end));
        if flags & PARENT == NAMED_ID
            && let Some(parent) = &run.parent
        {
            self.id(out, parent);
        }
        let seq = run.placed.seq;
        out.i64(delta(seq, before.map_or_default(|(.., seq)| seq)));
        out.u32(run.placed.op);
        if let Some(deleted) = run.deleted {
            out.i64(delta(deleted.seq, seq));
            out.u32(deleted.op);
            out.byte(match run.slope {
                0 => 0,
                1 => 1,
                _ => 2,
            });
        }
        if let Some(dropped) = run.dropped {
            out.i64(delta(dropped, seq));
        }
        if run.named != 0 {
            out.i64(delta(run.named, seq));
        }
        if let Some(extra) = &run.extra {
            self.extra(out, extra, seq);
        }
        if let Some(clock) = self.clocks.get_mut(at) {
            *clock = run.first.clock + u64::from(run.len);
        }
        self.before = Some((run.first.writer, run.first.clock, run.len, run.depth, seq));
    }

    fn extra(&self, out: &mut Bytes, extra: &Extra, seq: u64) {
        out.option(extra.item.as_ref(), &mut |out, id| self.id(out, id));
        out.option(extra.under().as_ref(), &mut |out, under| {
            match under {
                Under::Start => out.byte(0),
                Under::After(id) => {
                    out.byte(1);
                    self.id(out, id);
                }
            }
            out.u64(extra.pin());
        });
        out.option(extra.retracted().as_ref(), &mut |out, held| {
            out.i64(delta(held.seq, seq));
            out.u32(held.op);
        });
        out.count(extra.authored().len());
        for (writer, at) in extra.authored() {
            out.u64(self.writer(*writer));
            out.i64(delta(*at, seq));
        }
        out.option(extra.owner().as_ref(), &mut |out, owner| {
            out.u64(self.writer(*owner));
        });
        out.option(extra.next.as_ref(), &mut |out, id| self.id(out, id));
        out.option(extra.latest.as_ref(), &mut |out, id| self.id(out, id));
    }

    fn read_writer(&self, reader: &mut Reader<'_>) -> Result<usize, Refusal> {
        let at = reader.at();
        let index = reader.u64()?;
        usize::try_from(index)
            .ok()
            .filter(|index| *index < self.writers.len())
            .ok_or_else(|| reader.refusal_at(at, "a writer of the page"))
    }

    /// `base` plus the difference read next, refused unless it is a safe count.
    fn sum(reader: &mut Reader<'_>, base: u64) -> Result<u64, Refusal> {
        let at = reader.at();
        let delta = reader.i64()?;
        base.cast_signed()
            .checked_add(delta)
            .and_then(|value| u64::try_from(value).ok())
            .filter(|value| *value <= SAFE)
            .ok_or_else(|| reader.refusal_at(at, "a packed count"))
    }

    fn read_id(&self, reader: &mut Reader<'_>) -> Result<Id, Refusal> {
        let writer = self.read_writer(reader)?;
        Ok(Id {
            writer: self.writers[writer],
            clock: Self::sum(reader, self.clocks[writer])?,
        })
    }

    fn read_run(&mut self, reader: &mut Reader<'_>) -> Result<Run, Refusal> {
        let before = self.before;
        let at = reader.at();
        let flags = reader.byte()?;
        let writer = if flags & SAME == 0 {
            self.read_writer(reader)?
        } else {
            let held = before
                .ok_or_else(|| reader.refusal_at(at, "a run before"))?
                .0;
            self.index[&held]
        };
        let clock = Self::sum(reader, self.clocks[writer])?;
        let len = reader.u32()?;
        let end = before.map_or_default(|(_, _, len, depth, _)| u64::from(depth) + u64::from(len));
        let at = reader.at();
        let depth =
            u32::try_from(Self::sum(reader, end)?).map_err(|_| reader.refusal_at(at, "a depth"))?;
        let first = Id {
            writer: self.writers[writer],
            clock,
        };
        let parent = match flags & PARENT {
            0 => None,
            BEFORE => {
                let (writer, clock, len, ..) =
                    before.ok_or_else(|| reader.refusal_at(at, "a run before"))?;
                Some(Id {
                    writer,
                    clock: clock + u64::from(len) - 1,
                })
            }
            NAMED_ID => Some(self.read_id(reader)?),
            _ => return Err(reader.refusal_at(at, "a parent's form")),
        };
        let seq = Self::sum(reader, before.map_or_default(|(.., seq)| seq))?;
        let mut run = Run::new(first, len, parent, depth, Tag::new(seq, reader.u32()?));
        run.stride = flags & STRIDE != 0;
        if flags & DELETED != 0 {
            let deleted = Self::sum(reader, seq)?;
            run.deleted = Some(Tag::new(deleted, reader.u32()?));
            run.slope = match reader.tag(3)? {
                0 => 0,
                1 => 1,
                _ => -1,
            };
        }
        if flags & DROPPED != 0 {
            run.dropped = Some(Self::sum(reader, seq)?);
        }
        if flags & NAMED != 0 {
            run.named = Self::sum(reader, seq)?;
        }
        if flags & EXTRA != 0 {
            run.extra = Some(Arc::new(self.read_extra(reader, seq)?));
        }
        self.clocks[writer] = clock + u64::from(len);
        self.before = Some((first.writer, clock, len, depth, seq));
        Ok(run)
    }

    fn read_extra(&self, reader: &mut Reader<'_>, seq: u64) -> Result<Extra, Refusal> {
        let item = reader.option(&mut |reader| self.read_id(reader))?;
        let mut pin = 0;
        let under = reader.option(&mut |reader| {
            let under = match reader.tag(2)? {
                0 => Under::Start,
                _ => Under::After(self.read_id(reader)?),
            };
            pin = reader.u64()?;
            Ok(under)
        })?;
        let retracted = reader.option(&mut |reader| {
            let held = Self::sum(reader, seq)?;
            Ok(Tag::new(held, reader.u32()?))
        })?;
        let count = reader.count()?;
        let mut authored = Vec::with_capacity(count.min(64));
        for _ in 0..count {
            let writer = self.writers[self.read_writer(reader)?];
            authored.push((writer, Self::sum(reader, seq)?));
        }
        let owner = reader.option(&mut |reader| Ok(self.writers[self.read_writer(reader)?]))?;
        let next = reader.option(&mut |reader| self.read_id(reader))?;
        let latest = reader.option(&mut |reader| self.read_id(reader))?;
        Ok(Extra::with(
            item,
            next,
            latest,
            Branch {
                under,
                pin,
                retracted,
                authored,
                owner,
            },
        ))
    }
}
