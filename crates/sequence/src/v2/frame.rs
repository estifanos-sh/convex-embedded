//! A writer's branch (docs/laws/conflicts.md, Branches): the shared order with that writer's
//! unexpired overrides applied. An overridden run is the root of its shared subtree, and its
//! author's branch holds that subtree as the newest child of its `under`, right after it: every
//! other child `under` has was placed before it, since `under` was a tombstone when the run was
//! placed and tombstones take no canonical children. So the branch is the shared order cut into a
//! few segments, each a shared interval at a depth offset, and every branch read is the order's own
//! read per segment. A writer with no overrides reads the shared order as it is.
//!
//! An override was placed on its record's branch: the writer's overrides placed past that
//! record's floor, its `pin`. So a branch stands on the lowest floor among the overrides it holds
//! (`Override::floor`), as the full branch replays from the lowest base its records' chain
//! reaches: holding one override without those its run was placed among would carry the run
//! past visible items, which a list's moves and retractions put there, and the branch would show
//! another visible order than the shared one.

use crate::error::Error;
use crate::id::{Id, Writer};

use super::held::{Held, Track};
use super::integrate::absent;
use super::order::{Order, Spot};
use super::tag::{Tag, Under};

/// A descent over one segment's shared interval at its depth shift.
type Search<'a> = dyn FnMut(&Order, u64, u64, i64) -> Result<Option<u64>, Error> + 'a;

/// One override, as the container's index holds it: its writer, its run's first item, where its
/// branch holds the run, when the run was placed, and the floor of the record that placed it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Override {
    pub writer: Writer,
    pub first: Id,
    pub under: Under,
    pub placed: Tag,
    pub pin: u64,
}

impl Track for Override {
    fn writer(&self) -> Writer {
        self.writer
    }

    fn seq(&self) -> u64 {
        self.placed.seq
    }

    fn pin(&self) -> u64 {
        self.pin
    }

    fn names(&self) -> [Option<Id>; 2] {
        let under = match self.under {
            Under::After(id) => Some(id),
            Under::Start => None,
        };
        [Some(self.first), under]
    }

    fn with(self, writer: Writer) -> Self {
        Self { writer, ..self }
    }
}

impl Override {
    /// The floor `writer`'s branch stands on for a record of floor `pin`: lowered to the floor of
    /// every override it holds, until it holds none placed on a lower one.
    #[must_use]
    pub fn floor(overrides: &Held<Self>, writer: Writer, pin: u64) -> u64 {
        overrides.floor(writer, pin)
    }
}

/// A shared interval at its branch position, its depths shifted by `shift`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Segment {
    pub from: u64,
    pub to: u64,
    pub at: u64,
    pub shift: i64,
}

struct Block {
    start: u64,
    end: u64,
    depth: i64,
    placed: Tag,
}

#[derive(Clone, Copy)]
enum Event {
    /// A block starts here; the walk passes over it.
    Start(usize),
    /// Blocks spliced after the item here, newest first.
    Splice,
}

pub struct Frame {
    pub writer: Writer,
    total: u64,
    /// In branch order; empty for the shared order itself, which `whole` is, so a branch with no
    /// overrides, every record's of a writer that has none, allocates nothing.
    segments: Vec<Segment>,
    /// Indexes into `segments`, by shared position; empty with them.
    shared: Vec<usize>,
    whole: [Segment; 1],
    /// The visible items before each segment, in branch order: counted once, the first time a
    /// rank is read on the branch.
    visible: std::cell::OnceCell<Vec<u64>>,
}

/// The shared order's one segment, by shared position.
const WHOLE: [usize; 1] = [0];

impl Frame {
    /// `writer`'s branch of `order`, from the container's overrides.
    pub fn new(order: &Order, writer: Writer, overrides: &Held<Override>) -> Result<Self, Error> {
        Self::standing(order, writer, overrides, 0)
    }

    /// `writer`'s branch as a record of floor `pin` reads it: with the writer's overrides placed
    /// past the floor alone (`Placing::pin`).
    pub fn standing(
        order: &Order,
        writer: Writer,
        overrides: &Held<Override>,
        pin: u64,
    ) -> Result<Self, Error> {
        let total = order.total();
        let pin = Override::floor(overrides, writer, pin);
        let mut blocks = Vec::new();
        let mut unders: Vec<(i64, i64, usize)> = Vec::new();
        for held in overrides.after(writer, pin) {
            let spot = order
                .locate(&held.first)?
                .ok_or_else(|| Error::mismatch("an override of a run the order does not hold"))?;
            let end = order.end(&spot)?;
            let (at, depth) = match held.under {
                Under::Start => (-1, -1),
                Under::After(id) => {
                    let under = order.locate(&id)?.ok_or_else(|| {
                        Error::mismatch("an override under a placement the order does not hold")
                    })?;
                    (signed(under.total), i64::from(under.depth()))
                }
            };
            unders.push((at, depth, blocks.len()));
            blocks.push(Block {
                start: spot.total,
                end,
                depth: i64::from(spot.depth()),
                placed: held.placed,
            });
        }
        if blocks.is_empty() {
            return Ok(Self::shared(writer, total));
        }
        unders.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then(blocks[b.2].placed.cmp(&blocks[a.2].placed))
        });
        let mut events: Vec<(i64, Event)> = Vec::new();
        for (index, block) in blocks.iter().enumerate() {
            events.push((signed(block.start), Event::Start(index)));
        }
        let mut index = 0;
        while index < unders.len() {
            let at = unders[index].0;
            events.push((at, Event::Splice));
            while index < unders.len() && unders[index].0 == at {
                index += 1;
            }
        }
        events.sort_by_key(|(at, _)| *at);
        let mut walk = Walk {
            blocks: &blocks,
            unders: &unders,
            events: &events,
            segments: Vec::new(),
            at: 0,
        };
        walk.splices(-1, -1);
        walk.emit(0, total, 0, None);
        let segments = walk.segments;
        let mut shared: Vec<usize> = (0..segments.len()).collect();
        shared.sort_by_key(|index| segments[*index].from);
        Ok(Self {
            writer,
            total,
            segments,
            shared,
            whole: [Self::all_of(total)],
            visible: std::cell::OnceCell::new(),
        })
    }

    /// The shared order as a branch with no overrides.
    #[must_use]
    pub fn shared(writer: Writer, total: u64) -> Self {
        Self {
            writer,
            total,
            segments: Vec::new(),
            shared: Vec::new(),
            whole: [Self::all_of(total)],
            visible: std::cell::OnceCell::new(),
        }
    }

    const fn all_of(total: u64) -> Segment {
        Segment {
            from: 0,
            to: total,
            at: 0,
            shift: 0,
        }
    }

    /// Its segments, in branch order.
    fn all(&self) -> &[Segment] {
        if self.segments.is_empty() {
            &self.whole
        } else {
            &self.segments
        }
    }

    /// Indexes into its segments, by shared position.
    fn by_position(&self) -> &[usize] {
        if self.shared.is_empty() {
            &WHOLE
        } else {
            &self.shared
        }
    }

    /// Whether the branch is the shared order itself: no override of its writer stands.
    #[must_use]
    pub fn identity(&self) -> bool {
        matches!(
            self.all(),
            [Segment {
                from: 0,
                at: 0,
                shift: 0,
                ..
            }]
        )
    }

    #[must_use]
    pub const fn total(&self) -> u64 {
        self.total
    }

    #[must_use]
    pub fn segments(&self) -> &[Segment] {
        self.all()
    }

    fn by_shared(&self, position: u64) -> Option<&Segment> {
        let index = self
            .by_position()
            .partition_point(|index| self.all()[*index].from <= position);
        let segment = &self.all()[self.by_position()[index.checked_sub(1)?]];
        (position < segment.to).then_some(segment)
    }

    fn by_branch(&self, position: u64) -> Option<usize> {
        let index = self.all().partition_point(|segment| segment.at <= position);
        let index = index.checked_sub(1)?;
        let segment = &self.all()[index];
        (position < segment.at + (segment.to - segment.from)).then_some(index)
    }

    /// The branch position of shared position `position`.
    #[must_use]
    pub fn branch(&self, position: u64) -> u64 {
        self.by_shared(position)
            .map_or(self.total, |segment| segment.at + position - segment.from)
    }

    /// The shared position of branch position `position`.
    #[must_use]
    pub fn unbranch(&self, position: u64) -> u64 {
        self.by_branch(position).map_or(self.total, |index| {
            let segment = &self.all()[index];
            segment.from + position - segment.at
        })
    }

    /// The item at branch position `position`, its depth that of the branch.
    pub fn seek(&self, order: &Order, position: u64) -> Result<Option<Spot>, Error> {
        let Some(index) = self.by_branch(position) else {
            return Ok(None);
        };
        let segment = self.all()[index];
        let mut spot = order.seek(segment.from + position - segment.at)?;
        if let Some(spot) = &mut spot {
            spot.run.depth = shifted(spot.run.depth, segment.shift);
        }
        Ok(spot)
    }

    /// The first branch position at or after `from` whose run `hit` accepts, by the order's
    /// descent over each segment from there.
    fn first(&self, order: &Order, from: u64, search: &mut Search<'_>) -> Result<u64, Error> {
        let Some(mut index) = self.by_branch(from) else {
            return Ok(self.total);
        };
        let mut start = {
            let segment = &self.all()[index];
            segment.from + from - segment.at
        };
        loop {
            let segment = self.all()[index];
            if let Some(found) = search(order, start, segment.to, segment.shift)? {
                return Ok(segment.at + found - segment.from);
            }
            index += 1;
            let Some(next) = self.all().get(index) else {
                return Ok(self.total);
            };
            start = next.from;
        }
    }

    /// The branch position where the segment holding `position` ends.
    #[must_use]
    pub fn span(&self, position: u64) -> u64 {
        self.by_branch(position).map_or(self.total, |index| {
            let segment = &self.all()[index];
            segment.at + (segment.to - segment.from)
        })
    }

    /// A right origin's read-through of drops, in branch order.
    pub fn undropped(&self, order: &Order, from: u64) -> Result<u64, Error> {
        self.first(order, from, &mut |order, start, end, _| {
            order.find(
                start,
                end,
                &|summary| summary.undropped > 0,
                &|run| run.dropped.is_none(),
                false,
            )
        })
    }

    /// The first branch position at or after `from` that a record at `base` holds: one no drop at
    /// or before `base` took out.
    pub fn present(&self, order: &Order, from: u64, base: u64) -> Result<u64, Error> {
        self.first(order, from, &mut |order, start, end, _| {
            order.find(
                start,
                end,
                &|summary| summary.undropped > 0 || !absent(Some(summary.dropped), base),
                &|run| !absent(run.dropped, base),
                false,
            )
        })
    }

    /// `present` from the item after `left` in the branch: the search starts at `left`'s cursor
    /// where the branch continues it in the shared order.
    pub fn present_after(&self, order: &Order, left: &Spot, base: u64) -> Result<u64, Error> {
        let test = |summary: &super::summary::Summary| {
            summary.undropped > 0 || !absent(Some(summary.dropped), base)
        };
        let hit = |run: &super::run::Run| !absent(run.dropped, base);
        let mut cursor = Some(left);
        self.first(
            order,
            self.branch(left.total) + 1,
            &mut |order, start, end, _| match cursor.take() {
                Some(left) if left.total + 1 == start => order.find_from(left, end, &test, &hit),
                _ => order.find(start, end, &test, &hit, false),
            },
        )
    }

    /// `seek` of a branch position past `left`, read off `left`'s cursor where it can be.
    pub fn seek_after(
        &self,
        order: &Order,
        position: u64,
        left: &Spot,
    ) -> Result<Option<Spot>, Error> {
        let Some(index) = self.by_branch(position) else {
            return Ok(None);
        };
        let segment = self.all()[index];
        let shared = segment.from + position - segment.at;
        let mut spot = if shared > left.total {
            order.seek_from(left, shared)?
        } else {
            order.seek(shared)?
        };
        if let Some(spot) = &mut spot {
            spot.run.depth = shifted(spot.run.depth, segment.shift);
        }
        Ok(spot)
    }

    /// The end of the branch subtree of the item at branch position `from`, at branch depth
    /// `depth`: the first item after it no deeper.
    pub fn end(&self, order: &Order, from: u64, depth: u32) -> Result<u64, Error> {
        if from + 1 >= self.total {
            return Ok(self.total);
        }
        let depth = i64::from(depth);
        self.first(order, from + 1, &mut |order, start, end, shift| {
            let Ok(limit) = u32::try_from(depth - shift) else {
                return Ok(None);
            };
            if let Some(spot) = order.seek(start)? {
                if spot.offset > 0 {
                    if spot.depth() <= limit {
                        return Ok(Some(start));
                    }
                    return order.find(
                        start + 1,
                        end,
                        &|summary| summary.depth <= limit,
                        &|run| run.depth <= limit,
                        true,
                    );
                }
            }
            order.find(
                start,
                end,
                &|summary| summary.depth <= limit,
                &|run| run.depth <= limit,
                true,
            )
        })
    }

    /// Visible items before branch position `position`: those of the segments laid out before
    /// it. An override moves its run's items, visible ones included, so a branch's count can
    /// part from the shared order's.
    pub fn visible_before(&self, order: &Order, position: u64) -> Result<u64, Error> {
        let segments = self.all();
        let index = segments.partition_point(|segment| segment.at < position);
        let Some(last) = index.checked_sub(1) else {
            return Ok(0);
        };
        let before = if let Some(visible) = self.visible.get() {
            visible[last]
        } else {
            let mut visible = Vec::with_capacity(segments.len());
            let mut out = 0u64;
            for segment in segments {
                visible.push(out);
                out += Self::counted(order, segment, segment.to)?;
            }
            self.visible.get_or_init(|| visible)[last]
        };
        let segment = &segments[last];
        let to = segment.from + (position - segment.at).min(segment.to - segment.from);
        Ok(before + Self::counted(order, segment, to)?)
    }

    /// The visible items of `segment` before shared position `to`.
    fn counted(order: &Order, segment: &Segment, to: u64) -> Result<u64, Error> {
        let from = if segment.from == 0 {
            0
        } else {
            order.visible_before(segment.from)?
        };
        Ok(order.visible_before(to)? - from)
    }
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn shifted(depth: u32, shift: i64) -> u32 {
    u32::try_from(i64::from(depth) + shift).unwrap_or(0)
}

/// The walk that lays the branch out: the shared order, each block passed over where it starts
/// and emitted, recursively, right after its `under`.
struct Walk<'a> {
    blocks: &'a [Block],
    unders: &'a [(i64, i64, usize)],
    events: &'a [(i64, Event)],
    segments: Vec<Segment>,
    at: u64,
}

impl Walk<'_> {
    fn push(&mut self, from: u64, to: u64, shift: i64) {
        if from < to {
            self.segments.push(Segment {
                from,
                to,
                at: self.at,
                shift,
            });
            self.at += to - from;
        }
    }

    /// The blocks under the item at shared position `at`, its branch depth `depth`.
    fn splices(&mut self, at: i64, depth: i64) {
        let first = self.unders.partition_point(|under| under.0 < at);
        let mut index = first;
        while index < self.unders.len() && self.unders[index].0 == at {
            let block = &self.blocks[self.unders[index].2];
            let shift = depth + 1 - block.depth;
            let (start, end) = (block.start, block.end);
            self.emit(start, end, shift, Some(self.unders[index].2));
            index += 1;
        }
    }

    /// Lay out shared `from..to` at `shift`, `own` being the block it is, whose start the walk
    /// does not pass over.
    fn emit(&mut self, from: u64, to: u64, shift: i64, own: Option<usize>) {
        let mut position = from;
        let mut index = self.events.partition_point(|event| event.0 < signed(from));
        while index < self.events.len() && self.events[index].0 < signed(to) {
            let (at, event) = self.events[index];
            match event {
                Event::Start(block) if Some(block) == own => index += 1,
                Event::Start(block) => {
                    let (start, end) = (self.blocks[block].start, self.blocks[block].end);
                    self.push(position, start, shift);
                    position = end;
                    index = self.events.partition_point(|event| event.0 < signed(end));
                }
                Event::Splice => {
                    let after = u64::try_from(at).unwrap_or(0) + 1;
                    self.push(position, after, shift);
                    position = after;
                    let depth = self.depth(at, shift);
                    self.splices(at, depth);
                    index += 1;
                }
            }
        }
        self.push(position, to, shift);
    }

    fn depth(&self, at: i64, shift: i64) -> i64 {
        let first = self.unders.partition_point(|under| under.0 < at);
        self.unders.get(first).map_or(0, |under| under.1) + shift
    }
}
