//! One order-tree entry: a run of key-consecutive placements with one
//! parent and one placing entry. Item `i` of a run is a child of item `i - 1`, so a run is a
//! chain in the origin tree and its items' depths rise by one. What few runs carry (a move's
//! item, an override, a retraction, own-authored-delete marks) is held apart behind a count, so a
//! page of runs stays small to copy along a write's path and a copy shares it.
//!
//! A run keeps no origins: an author's own items are known to every record of its writer, so its
//! resolved origins are never read, and every other branch derives them from the tree. What drop
//! rule 3 asks of them, whether a placement above the floor names a tombstone, is the `named`
//! watermark its placement raised.

use std::sync::Arc;

use crate::id::{Id, Writer};

use super::codec;
use super::tag::{Tag, Under};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extra {
    /// The item a move's placement places; absent when the placement is keyed by its item.
    pub item: Option<Id>,
    pub under: Option<Under>,
    /// With `under`: the floor of the record that placed the run, which its override stands on.
    pub pin: u64,
    pub retracted: Option<Tag>,
    /// Per writer, the seq of a placed record of that writer that deleted the run
    /// (docs/laws/conflicts.md, Branches).
    pub authored: Vec<(Writer, u64)>,
    /// The writer whose branch placed the run as its own when its items are another writer's:
    /// a Head written for that writer's record, minted under the record's Head writer.
    pub owner: Option<Writer>,
    /// A list or tree placement's successor: the item's next placement, in placement order.
    pub next: Option<Id>,
    /// On an item's first placement, once it has others: its newest placement.
    pub latest: Option<Id>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub first: Id,
    pub len: u32,
    pub depth: u32,
    /// The first item's parent in the shared tree: the visible item it was placed right after,
    /// contracted onto a purged parent's parent.
    pub parent: Option<Id>,
    pub placed: Tag,
    /// Item `i` was placed by the entry `i` after the first's (one item an entry, as a writer
    /// types), each at the first's op; otherwise every item was placed by the first's.
    pub stride: bool,
    /// The first entry that took the first item out.
    pub deleted: Option<Tag>,
    /// How each later item's delete seq steps from the one before (−1, 0 or 1), at the first's
    /// op: a run deleted backwards or forwards a scalar an entry stays one run.
    pub slope: i8,
    /// The head seq the drop that took the run out of every view was appended at.
    pub dropped: Option<u64>,
    /// The newest seq a placement made the run readable at (docs/laws/retention.md).
    pub named: u64,
    pub extra: Option<Arc<Extra>>,
}

impl Run {
    #[must_use]
    pub const fn new(first: Id, len: u32, parent: Option<Id>, depth: u32, placed: Tag) -> Self {
        Self {
            first,
            len,
            depth,
            parent,
            placed,
            stride: false,
            deleted: None,
            slope: 0,
            dropped: None,
            named: 0,
            extra: None,
        }
    }

    #[must_use]
    pub fn last(&self) -> Id {
        self.first.add(self.len - 1)
    }

    /// The offset of `id` in the run.
    #[must_use]
    pub fn offset(&self, id: &Id) -> Option<u32> {
        if id.writer != self.first.writer || id.clock < self.first.clock {
            return None;
        }
        u32::try_from(id.clock - self.first.clock)
            .ok()
            .filter(|offset| *offset < self.len)
    }

    /// The tag that placed the item at `offset`.
    #[must_use]
    pub const fn tag(&self, offset: u32) -> Tag {
        if self.stride {
            Tag::new(self.placed.seq + offset as u64, self.placed.op)
        } else {
            self.placed
        }
    }

    /// The first offset placed after `base`, when there is one.
    #[must_use]
    pub fn after(&self, base: u64) -> Option<u32> {
        if self.placed.seq > base {
            Some(0)
        } else if self.stride && self.tag(self.len - 1).seq > base {
            u32::try_from(base + 1 - self.placed.seq).ok()
        } else {
            None
        }
    }

    #[must_use]
    pub fn writer(&self) -> Writer {
        self.first.writer
    }

    /// The writer whose own the run is: its owner's for a Head's items, else its items' writer.
    #[must_use]
    pub fn author(&self) -> Writer {
        self.extra
            .as_ref()
            .and_then(|extra| extra.owner)
            .unwrap_or(self.first.writer)
    }

    #[must_use]
    pub fn under(&self) -> Option<Under> {
        self.extra.as_ref().and_then(|extra| extra.under)
    }

    #[must_use]
    pub fn retracted(&self) -> Option<Tag> {
        self.extra.as_ref().and_then(|extra| extra.retracted)
    }

    #[must_use]
    pub fn authored(&self) -> &[(Writer, u64)] {
        self.extra.as_ref().map_or(&[], |extra| &extra.authored)
    }

    #[must_use]
    pub fn visible(&self) -> bool {
        self.deleted.is_none() && self.retracted().is_none()
    }

    /// The shared fields, made when first written, and copied when a clone of the run shares
    /// them: a run's clone, as every read of one takes, copies no extra.
    pub fn extra(&mut self) -> &mut Extra {
        Arc::make_mut(self.extra.get_or_insert_with(Arc::default))
    }

    /// Drop the box once it holds nothing.
    pub fn settle(&mut self) {
        if self
            .extra
            .as_deref()
            .is_some_and(|extra| *extra == Extra::default())
        {
            self.extra = None;
        }
    }

    /// The items from `at` on, as a run of their own; this run keeps those before.
    #[must_use]
    pub fn split(&mut self, at: u32) -> Self {
        let mut tail = Self::new(
            self.first.add(at),
            self.len - at,
            Some(self.first.add(at - 1)),
            self.depth + at,
            self.tag(at),
        );
        tail.stride = self.stride;
        tail.deleted = self.deleted_at(at);
        tail.slope = self.slope;
        tail.dropped = self.dropped;
        tail.named = self.named;
        if let Some(extra) = &self.extra {
            tail.extra = Some(Arc::new(Extra {
                item: extra.item.map(|item| item.add(at)),
                under: None,
                pin: 0,
                retracted: extra.retracted,
                authored: extra.authored.clone(),
                owner: extra.owner,
                next: None,
                latest: None,
            }));
            tail.settle();
        }
        self.len = at;
        tail
    }

    /// Whether `next`'s placements continue this run's: one entry placed both, or each item was
    /// the next entry's.
    fn continues(&self, next: &Self) -> bool {
        if !self.stride && !next.stride && next.placed == self.placed {
            return true;
        }
        (self.stride || self.len == 1)
            && (next.stride || next.len == 1)
            && next.placed.op == self.placed.op
            && next.placed.seq == self.placed.seq + u64::from(self.len)
    }

    /// The tag that took the item at `offset` out.
    #[must_use]
    pub fn deleted_at(&self, offset: u32) -> Option<Tag> {
        self.deleted.map(|tag| {
            let seq = i64::try_from(tag.seq).unwrap_or(i64::MAX)
                + i64::from(self.slope) * i64::from(offset);
            Tag::new(u64::try_from(seq).unwrap_or(0), tag.op)
        })
    }

    /// The oldest seq that took any of its items out, by a delete or a retraction; none when
    /// none did.
    #[must_use]
    pub fn taken(&self) -> Option<u64> {
        let first = if self.slope > 0 { 0 } else { self.len - 1 };
        let deleted = self.deleted_at(first).map(|tag| tag.seq);
        let retracted = self.retracted().map(|tag| tag.seq);
        match (deleted, retracted) {
            (Some(deleted), Some(retracted)) => Some(deleted.min(retracted)),
            (deleted, retracted) => deleted.or(retracted),
        }
    }

    /// The newest seq that took an item out, 0 when none did.
    #[must_use]
    pub fn removed(&self) -> u64 {
        let last = if self.slope > 0 { self.len - 1 } else { 0 };
        self.deleted_at(last).map_or(0, |tag| tag.seq)
    }

    /// The offsets `from..to` of the items taken out after `base`.
    #[must_use]
    pub fn deleted_after(&self, base: u64) -> Option<(u32, u32)> {
        let tag = self.deleted?;
        let count = |seq: u64| u32::try_from(seq).unwrap_or(u32::MAX).min(self.len);
        match self.slope {
            0 => (tag.seq > base).then_some((0, self.len)),
            1 => {
                let from = count((base + 1).saturating_sub(tag.seq));
                (from < self.len).then_some((from, self.len))
            }
            _ => {
                let to = count(tag.seq.saturating_sub(base));
                (to > 0).then_some((0, to))
            }
        }
    }

    /// The slope the deletes of this run and `next` share as one run, when they do: −1, 0 or 1,
    /// read in a wide integer before it is narrowed, so no difference wraps into range.
    fn sloped(&self, next: &Self) -> Option<i8> {
        let (Some(first), Some(then)) = (self.deleted, next.deleted) else {
            return (self.deleted.is_none() && next.deleted.is_none()).then_some(0);
        };
        let (first_seq, then_seq) = (
            i64::try_from(first.seq).ok()?,
            i64::try_from(then.seq).ok()?,
        );
        let slope = if self.len > 1 {
            i64::from(self.slope)
        } else if next.len > 1 {
            i64::from(next.slope)
        } else {
            then_seq - first_seq
        };
        if !(-1..=1).contains(&slope) {
            return None;
        }
        let reach = first_seq + slope * i64::from(self.len);
        let slope = i8::try_from(slope).ok()?;
        (then.op == first.op
            && then_seq == reach
            && (next.len == 1 || next.slope == slope)
            && (self.len == 1 || self.slope == slope))
            .then_some(slope)
    }

    /// The run `next` joined onto this one. Its `named` is the newer of the two: `named` only
    /// bounds how long a drop or purge waits, so a joined run waits as long as either part.
    pub fn absorb(&mut self, next: &Self) {
        self.stride = self.stride || next.stride || next.placed != self.placed;
        if let Some(slope) = self.sloped(next) {
            self.slope = slope;
        }
        self.named = self.named.max(next.named);
        self.len += next.len;
    }

    /// Whether `next`, right after this run in the order, continues it.
    #[must_use]
    pub fn joins(&self, next: &Self) -> bool {
        let last = self.last();
        last.precedes(&next.first)
            && next.parent == Some(last)
            && next.depth == self.depth + self.len
            && self.continues(next)
            && self.sloped(next).is_some()
            && next.dropped == self.dropped
            && self.extra.as_ref().is_none_or(|extra| {
                extra.item.is_none() && extra.next.is_none() && extra.latest.is_none()
            })
            && next.extra.as_ref().is_none_or(|extra| {
                extra.item.is_none()
                    && extra.under.is_none()
                    && extra.next.is_none()
                    && extra.latest.is_none()
            })
            && next.retracted() == self.retracted()
            && next.authored() == self.authored()
            && next.author() == self.author()
    }
}

impl Run {
    /// `first u32(len) u32(depth) opt(parent) tag(placed) opt(tag(deleted)) opt(u64(dropped))
    /// u64(named) opt(extra)`, `extra := opt(item) opt(under u64(pin)) opt(tag(retracted))
    /// count (writer u64(seq))* opt(writer) opt(next) opt(latest)`, `under := 0x00 | 0x01 id`.
    pub fn write(&self, out: &mut value::Writer) {
        codec::id(out, &self.first);
        out.u32(self.len);
        out.u32(self.depth);
        codec::opt_id(out, self.parent.as_ref());
        self.placed.write(out);
        out.bool(self.stride);
        out.option(self.deleted.as_ref(), &mut |out, held| {
            held.write(out);
            out.byte(match self.slope {
                0 => 0,
                1 => 1,
                _ => 2,
            });
        });
        out.option(self.dropped.as_ref(), &mut |out, held| out.u64(*held));
        out.u64(self.named);
        out.option(self.extra.as_deref(), &mut |out, extra| {
            codec::opt_id(out, extra.item.as_ref());
            out.option(extra.under.as_ref(), &mut |out, under| {
                match under {
                    Under::Start => out.byte(0),
                    Under::After(id) => {
                        out.byte(1);
                        codec::id(out, id);
                    }
                }
                out.u64(extra.pin);
            });
            out.option(extra.retracted.as_ref(), &mut |out, held| held.write(out));
            out.count(extra.authored.len());
            for (writer, seq) in &extra.authored {
                out.raw(&writer.0);
                out.u64(*seq);
            }
            out.option(extra.owner.as_ref(), &mut |out, owner| out.raw(&owner.0));
            codec::opt_id(out, extra.next.as_ref());
            codec::opt_id(out, extra.latest.as_ref());
        });
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let mut run = Self::new(
            codec::read_id(reader)?,
            reader.u32()?,
            None,
            0,
            Tag::default(),
        );
        run.depth = reader.u32()?;
        run.parent = codec::read_opt_id(reader)?;
        run.placed = Tag::read(reader)?;
        run.stride = reader.bool()?;
        let mut slope = 0;
        run.deleted = reader.option(&mut |reader| {
            let tag = Tag::read(reader)?;
            slope = match reader.tag(3)? {
                0 => 0,
                1 => 1,
                _ => -1,
            };
            Ok(tag)
        })?;
        run.slope = slope;
        run.dropped = reader.option(&mut |reader| reader.u64())?;
        run.named = reader.u64()?;
        run.extra = reader
            .option(&mut |reader| {
                let item = codec::read_opt_id(reader)?;
                let mut pin = 0;
                let under = reader.option(&mut |reader| {
                    let under = match reader.tag(2)? {
                        0 => Under::Start,
                        _ => Under::After(codec::read_id(reader)?),
                    };
                    pin = reader.u64()?;
                    Ok(under)
                })?;
                let retracted = reader.option(&mut |reader| Tag::read(reader))?;
                let count = reader.count()?;
                let mut authored = Vec::with_capacity(count.min(64));
                for _ in 0..count {
                    let at = reader.at();
                    let bytes = reader.take(crate::id::WRITER)?;
                    let writer: [u8; crate::id::WRITER] = bytes
                        .try_into()
                        .map_err(|_| reader.refusal_at(at, "a writer"))?;
                    authored.push((crate::id::Writer(writer), reader.u64()?));
                }
                let owner = reader.option(&mut |reader| {
                    let at = reader.at();
                    let bytes = reader.take(crate::id::WRITER)?;
                    let writer: [u8; crate::id::WRITER] = bytes
                        .try_into()
                        .map_err(|_| reader.refusal_at(at, "a writer"))?;
                    Ok(crate::id::Writer(writer))
                })?;
                Ok(Extra {
                    item,
                    under,
                    pin,
                    retracted,
                    authored,
                    owner,
                    next: codec::read_opt_id(reader)?,
                    latest: codec::read_opt_id(reader)?,
                })
            })?
            .map(Arc::new);
        Ok(run)
    }
}

impl crate::tree::Unit for Run {
    type Key = Id;
    type Sum = super::summary::Summary;
    type Tag = super::summary::Lazy;
    type Layout = crate::shared::Shared;
    const CAP: usize = 32;

    fn key(&self) -> Id {
        self.first
    }

    fn last(&self) -> Id {
        Self::last(self)
    }

    fn len(&self) -> u32 {
        self.len
    }

    fn offset(&self, key: &Id) -> Option<u32> {
        Self::offset(self, key)
    }

    fn split(&mut self, at: u32) -> Self {
        Self::split(self, at)
    }

    fn continues(&self, next: &Self) -> bool {
        self.joins(next)
    }

    fn absorb(&mut self, next: &Self) {
        Self::absorb(self, next);
    }

    fn sum(&self) -> super::summary::Summary {
        super::summary::Summary::of(self)
    }
}
