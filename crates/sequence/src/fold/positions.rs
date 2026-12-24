use std::collections::BTreeMap;

use crate::chunk::Chosen;
use value::{Reader, Refusal, Writer as Bytes};

use crate::codec::Writers;
use crate::id::{Id, WRITER, Writer};
use crate::shared::Shared;
use crate::tree::{At, Total, Tree, Unit, Write};

use super::Work;
use super::handles::Handles;
use super::row::{Side, read_side, write_side};
use super::rows::{FLOOR, NONE};

pub(super) const ROOT: u32 = 0;

#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placed {
    pub id: Id,
    pub anchor: Option<Id>,
    pub side: Side,
}

/// docs/spec/fields/log.yaml, Second
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Stays {
    Yes,
    Alone,
    Row(u64),
    Rest,
}

#[derive(Clone, Copy)]
struct Chain {
    writer: u32,
    clock: u64,
    len: u32,
    parent: u32,
    side: Side,
}

const LEAST: Id = Id {
    writer: Writer([0; WRITER]),
    clock: 0,
};

const MOST: Id = Id {
    writer: Writer([u8::MAX; WRITER]),
    clock: u64::MAX,
};

/// docs/spec/fields/conflicts.yaml, Siblings
struct Kids<'a> {
    held: std::collections::btree_map::Range<'a, (u32, Side, Id), u32>,
    chained: Option<(Id, u32)>,
}

impl Iterator for Kids<'_> {
    type Item = (Id, u32);

    fn next(&mut self) -> Option<(Id, u32)> {
        let mut held = self.held.clone();
        match (held.next(), self.chained) {
            (Some(((_, _, id), _)), Some(chained)) if chained.0 < *id => self.chained.take(),
            (Some(_), _) => self.held.next().map(|((_, _, id), kid)| (*id, *kid)),
            (None, _) => self.chained.take(),
        }
    }
}

impl DoubleEndedIterator for Kids<'_> {
    fn next_back(&mut self) -> Option<(Id, u32)> {
        let mut held = self.held.clone();
        match (held.next_back(), self.chained) {
            (Some(((_, _, id), _)), Some(chained)) if chained.0 > *id => self.chained.take(),
            (Some(_), _) => self.held.next_back().map(|((_, _, id), kid)| (*id, *kid)),
            (None, _) => self.chained.take(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Run {
    first: u32,
    len: u32,
    shown: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Count {
    items: u64,
    shown: u64,
}

impl Total for Count {
    const ZERO: Self = Self { items: 0, shown: 0 };

    fn add(&mut self, other: &Self) {
        self.items += other.items;
        self.shown += other.shown;
    }

    fn items(&self) -> u64 {
        self.items
    }
}

impl Unit for Run {
    type Key = u32;
    type Sum = Count;
    type Tag = ();
    type Layout = Shared;
    const CAP: usize = 16;
    const TAGGED: bool = false;

    fn key(&self) -> u32 {
        self.first
    }

    fn last(&self) -> u32 {
        self.first + self.len - 1
    }

    fn len(&self) -> u32 {
        self.len
    }

    fn offset(&self, key: &u32) -> Option<u32> {
        (self.first..self.first + self.len)
            .contains(key)
            .then(|| key - self.first)
    }

    fn split(&mut self, at: u32) -> Self {
        let tail = Self {
            first: self.first + at,
            len: self.len - at,
            shown: self.shown,
        };
        self.len = at;
        tail
    }

    fn continues(&self, next: &Self) -> bool {
        next.first == self.first + self.len && next.shown == self.shown
    }

    fn absorb(&mut self, next: &Self) {
        self.len += next.len;
    }

    fn sum(&self) -> Count {
        Count {
            items: u64::from(self.len),
            shown: if self.shown { u64::from(self.len) } else { 0 },
        }
    }
}

pub(super) struct Shifts(Tree<Run>);

impl Shifts {
    pub(super) fn new() -> Self {
        Self(Tree::new())
    }

    fn nth(&self, index: u64) -> Option<(u32, i64, bool, At)> {
        let found = self.0.seek(&|sum| sum.items, index)?;
        let run = self.0.span(found.at);
        let item = i64::from(found.at.item);
        let delta = Self::delta(&found.before) + if run.shown { item } else { -item };
        Some((run.first + found.at.item, delta, run.shown, found.at))
    }

    #[expect(
        clippy::cast_possible_wrap,
        reason = "a field's items stay far below 2^63"
    )]
    fn delta(sum: &Count) -> i64 {
        2 * sum.shown as i64 - sum.items as i64
    }

    fn below(&self, pos: &Positions, node: u32, work: &mut Work) -> u64 {
        let (target, _) = pos.before(node, work);
        let (mut low, mut high) = (0, self.0.total().items);
        while low < high {
            let middle = low + (high - low) / 2;
            let Some((held, ..)) = self.nth(middle) else {
                break;
            };
            if pos.before(held, work).0 < target {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        low
    }

    pub(super) fn set(
        &mut self,
        pos: &Positions,
        (node, len): (u32, u32),
        wanted: Option<bool>,
        work: &mut Work,
    ) {
        let held = self.0.find(node).map(|at| self.0.span(at).shown);
        if held == wanted {
            return;
        }
        if held.is_some() {
            self.drop(node);
        }
        let Some(visible) = wanted else {
            return;
        };
        let index = self.below(pos, node, work);
        let place = match index.checked_sub(1) {
            None => self.0.leftmost().map(|leaf| At {
                leaf,
                span: 0,
                item: 0,
            }),
            Some(before) => self.nth(before).map(|(.., at)| self.0.after(at)),
        };
        if let Some(place) = place {
            self.0.insert(
                place,
                Run {
                    first: node,
                    len,
                    shown: visible,
                },
            );
        }
    }

    pub(super) fn drop(&mut self, node: u32) {
        let Some(at) = self.0.find(node) else {
            return;
        };
        let (sum, ()) = self.0.prefix(at);
        let index = sum.items + u64::from(at.item);
        self.0.write(index, index + 1, &mut Write::Remove);
    }

    pub(super) fn rank(&self, pos: &Positions, node: u32, work: &mut Work) -> u64 {
        let index = self.below(pos, node, work);
        let delta = match self.nth(index) {
            Some((_, delta, ..)) => delta,
            None => Self::delta(&self.0.total()),
        };
        let (_, shown) = pos.before(node, work);
        u64::try_from(i64::try_from(shown).unwrap_or(0) + delta).unwrap_or(0)
    }

    pub(super) fn seek(&self, pos: &Positions, rank: u64, work: &mut Work) -> Option<u32> {
        let wanted = i64::try_from(rank).ok()?;
        let lands = |index: u64, work: &mut Work| {
            let (node, delta, visible, _) = self.nth(index)?;
            let (_, shown) = pos.before(node, work);
            Some((node, i64::try_from(shown).ok()? + delta, visible))
        };
        let (mut low, mut high) = (0, self.0.total().items);
        while low < high {
            let middle = low + (high - low) / 2;
            let (_, before, _) = lands(middle, work)?;
            if before <= wanted {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        if let Some(last) = low.checked_sub(1) {
            let (node, before, visible) = lands(last, work)?;
            if visible && before == wanted {
                return Some(node);
            }
        }
        let offset = match self.nth(low) {
            Some((_, delta, ..)) => delta,
            None => Self::delta(&self.0.total()),
        };
        pos.seek(u64::try_from(wanted - offset).ok()?, work)
    }
}

/// docs/spec/fields/conflicts.yaml, Origins
pub(super) struct Positions {
    rows: Handles,
    chains: BTreeMap<u32, Chain>,
    kids: BTreeMap<(u32, Side, Id), u32>,
    slots: Chosen<Writer, u32>,
    minted: Vec<(Writer, BTreeMap<u64, u32>)>,
    live: usize,
    order: Tree<Run>,
    free: BTreeMap<u32, Vec<u32>>,
    freeing: (u32, u32),
}

impl Positions {
    pub(super) fn new() -> Self {
        let root = Chain {
            writer: 0,
            clock: 0,
            len: 1,
            parent: NONE,
            side: Side::Right,
        };
        Self {
            rows: Handles::new(NONE),
            chains: BTreeMap::from([(ROOT, root)]),
            kids: BTreeMap::new(),
            slots: Chosen::from_iter([(Writer([0; WRITER]), 0)]),
            minted: vec![(Writer([0; WRITER]), BTreeMap::new())],
            live: 0,
            order: Tree::new(),
            free: BTreeMap::new(),
            freeing: (0, 0),
        }
    }

    fn chain(&self, node: u32) -> Option<(u32, Chain)> {
        let (first, chain) = self.chains.range(..=node).next_back()?;
        (node - first < chain.len).then_some((*first, *chain))
    }

    fn writer(&mut self, writer: &Writer) -> u32 {
        if let Some(slot) = self.slots.get(writer) {
            return *slot;
        }
        let slot = u32::try_from(self.minted.len()).unwrap_or(NONE);
        self.minted.push((*writer, BTreeMap::new()));
        self.slots.insert(*writer, slot);
        slot
    }

    pub(super) fn id(&self, node: u32) -> Id {
        let (first, chain) = self.chain(node).unwrap_or((
            node,
            Chain {
                writer: 0,
                clock: 0,
                len: 1,
                parent: NONE,
                side: Side::Right,
            },
        ));
        Id {
            writer: self.minted[chain.writer as usize].0,
            clock: chain.clock + u64::from(node - first),
        }
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn sow<E>(&mut self, row: &mut dyn FnMut(u32) -> Result<u32, E>) -> Result<(), E> {
        let Self { order, rows, .. } = self;
        for run in order
            .kept(&|sum| sum.shown > 0, false)
            .filter(|run| run.shown)
        {
            for node in run.first..run.first + run.len {
                rows.set(node, row(node)?);
            }
        }
        Ok(())
    }

    pub(super) fn row(&self, node: u32) -> u32 {
        self.rows.get(node)
    }

    pub(super) fn parent(&self, node: u32) -> (u32, Side) {
        match self.chain(node) {
            Some((first, chain)) if first == node => (chain.parent, chain.side),
            Some(_) => (node - 1, Side::Right),
            None => (NONE, Side::Right),
        }
    }

    pub(super) fn handles(&self) -> usize {
        self.rows.len()
    }

    fn chained(&self, node: u32) -> Option<u32> {
        self.chain(node)
            .filter(|(first, chain)| node - first + 1 < chain.len)
            .map(|_| node + 1)
    }

    fn kids(&self, node: u32, side: Side, above: Option<&Id>) -> Kids<'_> {
        let from = above.map_or(std::ops::Bound::Included((node, side, LEAST)), |above| {
            std::ops::Bound::Excluded((node, side, *above))
        });
        let chained = match side {
            Side::Left => None,
            Side::Right => self.chained(node).map(|kid| (self.id(kid), kid)),
        };
        Kids {
            held: self
                .kids
                .range((from, std::ops::Bound::Included((node, side, MOST)))),
            chained: chained.filter(|(id, _)| above.is_none_or(|above| id > above)),
        }
    }

    fn adopt(&mut self, parent: u32, side: Side, node: u32) {
        let id = self.id(node);
        self.kids.insert((parent, side, id), node);
    }

    fn split(&mut self, node: u32) {
        let Some((first, chain)) = self.chain(node) else {
            return;
        };
        if first == node {
            return;
        }
        let before = node - 1;
        let offset = node - first;
        if let Some(held) = self.chains.get_mut(&first) {
            held.len = offset;
        }
        let clock = chain.clock + u64::from(offset);
        self.chains.insert(
            node,
            Chain {
                clock,
                len: chain.len - offset,
                parent: before,
                side: Side::Right,
                ..chain
            },
        );
        self.minted[chain.writer as usize].1.insert(clock, node);
        self.adopt(before, Side::Right, node);
    }

    fn mint(&mut self, (parent, side): (u32, Side), first: &Id, start: u32, len: u32) {
        let writer = self.writer(&first.writer);
        if side == Side::Right && parent != ROOT && parent + 1 == start {
            let held = self.chain(parent).filter(|(at, chain)| {
                at + chain.len == start
                    && chain.writer == writer
                    && chain.clock + u64::from(chain.len) == first.clock
            });
            if let Some((at, _)) = held {
                if let Some(chain) = self.chains.get_mut(&at) {
                    chain.len += len;
                }
                return;
            }
        }
        self.chains.insert(
            start,
            Chain {
                writer,
                clock: first.clock,
                len,
                parent,
                side,
            },
        );
        self.minted[writer as usize].1.insert(first.clock, start);
        self.adopt(parent, side, start);
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn encode(&self, out: &mut Bytes, ids: &mut Writers) {
        let mut chains: Vec<(u32, u32)> = Vec::new();
        let mut stretches: Vec<u64> = Vec::new();
        let (mut before, mut showing, mut stretch) = (ROOT, true, 0);
        for (node, shown) in self.ahead() {
            if before != ROOT
                && self.parent(node) == (before, Side::Right)
                && self.id(node) == self.id(before).add(1)
            {
                if let Some(chain) = chains.last_mut() {
                    chain.1 += 1;
                }
            } else {
                chains.push((node, 1));
            }
            if shown != showing {
                stretches.push(stretch);
                (showing, stretch) = (shown, 0);
            }
            stretch += 1;
            before = node;
        }
        stretches.push(stretch);
        out.count(chains.len());
        for (node, len) in chains {
            let (parent, side) = self.parent(node);
            let anchor = (parent != ROOT).then(|| self.id(parent));
            ids.opt_id(out, anchor.as_ref());
            write_side(out, side);
            ids.id(out, &self.id(node));
            out.u64(u64::from(len));
        }
        out.count(stretches.len());
        for stretch in stretches {
            out.u64(stretch);
        }
    }

    pub(super) fn decode(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        let mut out = Self::new();
        let chains = reader.count()?;
        let mut anchors = Vec::with_capacity(chains.min(1024));
        for _ in 0..chains {
            let anchor = ids.read_opt_id(reader)?;
            let side = read_side(reader)?;
            let first = ids.read_id(reader)?;
            let len = reader.u32()?;
            let start = u32::try_from(out.rows.len()).unwrap_or(NONE);
            anchors.push((start, anchor, side));
            out.rows
                .fill(out.rows.len(), out.rows.len() + len as usize, FLOOR);
            if len > 0 {
                let writer = out.writer(&first.writer);
                out.chains.insert(
                    start,
                    Chain {
                        writer,
                        clock: first.clock,
                        len,
                        parent: ROOT,
                        side,
                    },
                );
                out.minted[writer as usize].1.insert(first.clock, start);
                out.live += len as usize;
            }
        }
        for (start, anchor, side) in anchors {
            let parent = match anchor {
                Some(anchor) => out
                    .find(&anchor)
                    .ok_or_else(|| reader.refusal_at(reader.at(), "a chain's anchor"))?,
                None => ROOT,
            };
            if let Some(chain) = out.chains.get_mut(&start) {
                chain.parent = parent;
            }
            out.adopt(parent, side, start);
        }
        let (mut first, mut shown) = (1, true);
        let mut place = out.start();
        for _ in 0..reader.count()? {
            let len = reader.u32()?;
            if len > 0 {
                if let Some(at) = place {
                    let run = Run { first, len, shown };
                    let landed = out.order.insert(at, run);
                    place = Some(out.order.after(At {
                        item: len - 1,
                        ..landed
                    }));
                }
                first += len;
            }
            shown = !shown;
        }
        if first as usize != out.rows.len() {
            return Err(reader.refusal_at(reader.at(), "a shown stretch per position"));
        }
        Ok(out)
    }

    fn shelve(&mut self) {
        let (first, len) = std::mem::take(&mut self.freeing);
        if len > 0 {
            self.free.entry(len).or_default().push(first);
        }
    }

    fn claim(&mut self, len: u32) -> u32 {
        self.shelve();
        let found = self
            .free
            .range_mut(len..)
            .next()
            .and_then(|(held, runs)| runs.pop().map(|first| (*held, first)));
        let Some((held, first)) = found else {
            return u32::try_from(self.rows.len()).unwrap_or(NONE);
        };
        if self.free.get(&held).is_some_and(Vec::is_empty) {
            self.free.remove(&held);
        }
        if held > len {
            self.free.entry(held - len).or_default().push(first + len);
        }
        first
    }

    fn release(&mut self, node: u32) {
        let (first, len) = self.freeing;
        if len > 0 && first == node + 1 {
            self.freeing = (node, len + 1);
        } else {
            self.shelve();
            self.freeing = (node, 1);
        }
    }

    pub(super) fn find(&self, id: &Id) -> Option<u32> {
        let slot = self.slots.get(&id.writer)?;
        let (clock, first) = self.minted[*slot as usize]
            .1
            .range(..=id.clock)
            .next_back()?;
        let chain = self.chains.get(first)?;
        let offset = id.clock - clock;
        (offset < u64::from(chain.len)).then(|| first + u32::try_from(offset).unwrap_or(NONE))
    }

    pub(super) fn live(&self, node: u32) -> bool {
        node != ROOT && self.chain(node).is_some()
    }

    pub(super) fn len(&self) -> usize {
        self.live
    }

    fn handle(&self, at: At) -> u32 {
        self.order.span(at).first + at.item
    }

    fn at(&self, node: u32, work: &mut Work) -> Option<At> {
        work.sought += 1;
        self.order.find(node)
    }

    fn start(&self) -> Option<At> {
        self.order.leftmost().map(|leaf| At {
            leaf,
            span: 0,
            item: 0,
        })
    }

    pub(super) fn before(&self, node: u32, work: &mut Work) -> (u64, u64) {
        let Some(at) = self.at(node, work) else {
            return (0, 0);
        };
        let (sum, ()) = self.order.prefix(at);
        let shown = if self.order.span(at).shown {
            u64::from(at.item)
        } else {
            0
        };
        (sum.items + u64::from(at.item), sum.shown + shown)
    }

    pub(super) fn show(&mut self, node: u32, shown: bool, work: &mut Work) {
        let Some(at) = self.at(node, work) else {
            return;
        };
        if self.order.span(at).shown == shown {
            return;
        }
        let (at, _) = self.before(node, work);
        work.sought += 1;
        self.order
            .write(at, at + 1, &mut Write::Change(&mut |run| run.shown = shown));
    }

    pub(super) fn seek(&self, rank: u64, work: &mut Work) -> Option<u32> {
        work.sought += 1;
        let found = self.order.seek(&|sum| sum.shown, rank)?;
        Some(self.handle(found.at))
    }

    pub(super) fn next(&self, node: u32, work: &mut Work) -> u32 {
        work.steps += 1;
        let place = if node == ROOT {
            self.start()
        } else {
            self.at(node, work).map(|at| self.order.after(at))
        };
        place
            .and_then(|place| self.order.item(place))
            .map_or(NONE, |at| self.handle(at))
    }

    pub(super) fn each(
        &self,
        work: &mut Work,
        visit: &mut dyn FnMut(u32, bool, &mut Work) -> bool,
    ) {
        for run in self.order.spans() {
            for node in run.first..run.first + run.len {
                work.rendered += 1;
                if !visit(node, run.shown, work) {
                    return;
                }
            }
        }
    }

    pub(super) fn ahead(&self) -> impl Iterator<Item = (u32, bool)> + '_ {
        self.order
            .spans()
            .flat_map(|run| (run.first..run.first + run.len).map(|node| (node, run.shown)))
    }

    pub(super) fn shown(&self) -> u64 {
        self.order.total().shown
    }

    pub(super) fn reached(&self, known: &dyn Fn(u32) -> bool, work: &mut Work) -> bool {
        let mut reached = false;
        self.each(work, &mut |node, _, _| {
            reached = known(node);
            !reached
        });
        reached
    }

    #[cfg(feature = "counters")]
    fn placed_at(&self, node: u32) -> Placed {
        let (parent, side) = self.parent(node);
        Placed {
            id: self.id(node),
            anchor: (parent != ROOT).then(|| self.id(parent)),
            side,
        }
    }

    /// docs/spec/fields/conflicts.yaml, Seat
    pub(super) fn insert(
        &mut self,
        (left, right, side): (u32, u32, Side),
        (first, len): (&Id, u32),
        (row, shown): (u32, bool),
        work: &mut Work,
    ) -> u32 {
        let anchor = match side {
            Side::Left => right,
            Side::Right => left,
        };
        let place = self.seat((left, right, side), first, work);
        let start = self.claim(len);
        self.rows.fill(start as usize, (start + len) as usize, row);
        if len > 0 {
            self.mint((anchor, side), first, start, len);
            self.live += len as usize;
        }
        work.sought += 1;
        if let Some(place) = place {
            self.order.insert(
                place,
                Run {
                    first: start,
                    len,
                    shown,
                },
            );
        }
        start
    }

    fn seat(
        &self,
        (left, right, side): (u32, u32, Side),
        first: &Id,
        work: &mut Work,
    ) -> Option<At> {
        let anchor = match side {
            Side::Left => right,
            Side::Right => left,
        };
        let after = |node: u32, work: &mut Work| {
            if node == ROOT {
                self.start()
            } else {
                self.at(node, work).map(|at| self.order.after(at))
            }
        };
        let ahead = |work: &mut Work| match side {
            Side::Left => self.at(right, work),
            Side::Right => after(left, work),
        };
        if self.kids(anchor, side, None).next().is_none() {
            return ahead(work);
        }
        let mut low = (left != ROOT).then(|| self.before(left, work).0);
        let mut high = (right != NONE).then(|| self.before(right, work).0);
        if matches!((low, high), (Some(from), Some(to)) if from >= to) {
            match side {
                Side::Left => low = None,
                Side::Right => high = None,
            }
        }
        let mut between = |(_, node): &(Id, u32)| {
            work.steps += 1;
            let rank = self.before(*node, work).0;
            low.is_none_or(|low| rank > low) && high.is_none_or(|high| rank < high)
        };
        if let Some((_, larger)) = self.kids(anchor, side, Some(first)).find(&mut between) {
            let mut opening = larger;
            while let Some((_, node)) = self.kids(opening, Side::Left, None).find(&mut between) {
                opening = node;
            }
            return self.at(opening, work);
        }
        let last = match side {
            Side::Left => None,
            Side::Right => self.kids(anchor, side, None).rev().find(&mut between),
        };
        match last {
            Some((_, mut closing)) => {
                while let Some((_, node)) = self
                    .kids(closing, Side::Right, None)
                    .rev()
                    .find(&mut between)
                {
                    closing = node;
                }
                after(closing, work)
            }
            None => ahead(work),
        }
    }

    pub(super) fn neighbours(&self, (node, len): (u32, u32), work: &mut Work) -> (u32, u32) {
        let rank = self.before(node, work).0;
        let at = |rank: u64, work: &mut Work| {
            work.sought += 1;
            self.order
                .seek(&|sum| sum.items, rank)
                .map_or(NONE, |found| self.handle(found.at))
        };
        let before = rank.checked_sub(1).map_or(ROOT, |rank| at(rank, work));
        (before, at(rank + u64::from(len), work))
    }

    pub(super) fn unseat(&mut self, node: u32, work: &mut Work) {
        self.split(node);
        let (parent, side) = self.parent(node);
        let id = self.id(node);
        self.kids.remove(&(parent, side, id));
        let (at, _) = self.before(node, work);
        work.sought += 1;
        self.order.write(at, at + 1, &mut Write::Remove);
    }

    pub(super) fn reseat(
        &mut self,
        (left, right, side): (u32, u32, Side),
        first: &Id,
        len: u32,
        shown: bool,
        work: &mut Work,
    ) {
        let Some(start) = self.find(first) else {
            return;
        };
        let place = self.seat((left, right, side), first, work);
        let mut parent = match side {
            Side::Left => right,
            Side::Right => left,
        };
        let mut on = side;
        for node in start..start + len {
            self.split(node);
            if let Some(chain) = self.chains.get_mut(&node) {
                chain.parent = parent;
                chain.side = on;
            }
            self.adopt(parent, on, node);
            (parent, on) = (node, Side::Right);
        }
        work.sought += 1;
        if let Some(place) = place {
            self.order.insert(
                place,
                Run {
                    first: start,
                    len,
                    shown,
                },
            );
        }
    }

    pub(super) fn unlink(&mut self, node: u32, work: &mut Work) {
        self.unseat(node, work);
        self.split(node + 1);
        if let Some(chain) = self.chains.remove(&node) {
            self.minted[chain.writer as usize].1.remove(&chain.clock);
            self.live -= 1;
        }
        self.release(node);
    }

    pub(super) fn bare(&self, node: u32, row: u32) -> bool {
        self.kids(node, Side::Left, None)
            .chain(self.kids(node, Side::Right, None))
            .all(|(_, kid)| self.rows.get(kid) == row)
    }

    pub(super) fn leaf(&self, node: u32) -> bool {
        self.kids(node, Side::Left, None).next().is_none()
            && self.kids(node, Side::Right, None).next().is_none()
    }

    /// docs/spec/fields/conflicts.yaml, Origins
    pub(super) fn origin(
        &self,
        left: u32,
        known: &dyn Fn(u32) -> bool,
        work: &mut Work,
    ) -> (u32, u32, Side) {
        let mut right = self.next(left, work);
        while right != NONE && !known(right) {
            work.passed += 1;
            right = self.next(right, work);
        }
        let child = self.kids(left, Side::Right, None).find(|(_, kid)| {
            let held = known(*kid);
            work.passed += u64::from(!held);
            held
        });
        let side = if child.is_none() {
            Side::Right
        } else {
            Side::Left
        };
        (left, right, side)
    }

    /// docs/spec/fields/log.yaml, Second
    fn stretch(&self, node: u32, work: &mut Work) -> (u32, u32) {
        work.passed += 1;
        let (Some(at), Some((first, chain))) = (self.at(node, work), self.chain(node)) else {
            return (node, node);
        };
        let run = self.order.span(at);
        (
            run.first.max(first),
            (run.first + run.len).min(first + chain.len) - 1,
        )
    }

    /// docs/spec/fields/log.yaml, Second
    fn bound(
        (node, end): (u32, u32),
        stays: &dyn Fn(u32) -> Stays,
        going: Stays,
        work: &mut Work,
    ) -> u32 {
        let (mut held, mut far) = (node, end);
        while held != far {
            work.steps += 1;
            let middle = if held < far {
                far - (far - held) / 2
            } else {
                far + (held - far) / 2
            };
            if stays(middle) == going {
                held = middle;
            } else if held < far {
                far = middle - 1;
            } else {
                far = middle + 1;
            }
        }
        held
    }

    /// docs/spec/fields/log.yaml, Second
    fn onward(&self, mut node: u32, stays: &dyn Fn(u32) -> Stays, work: &mut Work) -> u32 {
        while node != NONE {
            let going = stays(node);
            let last = match going {
                Stays::Yes => break,
                Stays::Alone => node,
                Stays::Rest => self.stretch(node, work).1,
                Stays::Row(_) => {
                    let (_, last) = self.stretch(node, work);
                    Self::bound((node, last), stays, going, work)
                }
            };
            node = self.next(last, work);
        }
        node
    }

    /// docs/spec/fields/log.yaml, Second
    fn backward(&self, mut node: u32, stays: &dyn Fn(u32) -> Stays, work: &mut Work) -> u32 {
        while node != ROOT {
            let going = stays(node);
            let first = match going {
                Stays::Yes => break,
                Stays::Alone => node,
                Stays::Rest | Stays::Row(_) => {
                    let (first, _) = self.stretch(node, work);
                    Self::bound((node, first), stays, going, work)
                }
            };
            node = self.neighbours((first, 1), work).0;
        }
        node
    }

    /// docs/spec/fields/log.yaml, Second
    pub(super) fn beside(
        &self,
        left: u32,
        stays: &dyn Fn(u32) -> Stays,
        own: &dyn Fn(u32) -> bool,
        work: &mut Work,
    ) -> (u32, u32, Side) {
        let left = self.backward(left, stays, work);
        let right = self.onward(self.next(left, work), stays, work);
        let kid = self.kids(left, Side::Right, None).any(|(_, kid)| {
            work.passed += 1;
            stays(kid) == Stays::Yes
        });
        let side = if right != NONE && (kid || own(right)) {
            Side::Left
        } else {
            Side::Right
        };
        (left, right, side)
    }

    /// docs/spec/fields/log.yaml, Second
    pub(super) fn within(
        &self,
        from: u32,
        to: u32,
        stays: &dyn Fn(u32) -> Stays,
        work: &mut Work,
    ) -> Option<(u32, u32)> {
        let (from, to) = (
            self.onward(from, stays, work),
            self.backward(to, stays, work),
        );
        let held =
            from != NONE && to != ROOT && self.before(from, work).0 <= self.before(to, work).0;
        held.then_some((from, to))
    }

    /// docs/spec/fields/merge.yaml, Replaced
    pub(super) fn range(
        &self,
        from: u32,
        to: u32,
        work: &mut Work,
        each: &mut dyn FnMut(u32, u32, bool),
    ) {
        if self.before(from, work).0 > self.before(to, work).0 {
            return;
        }
        let mut place = self.at(from, work);
        while let Some(at) = place.and_then(|place| self.order.item(place)) {
            let run = self.order.span(at);
            let (start, end) = (run.first + at.item, run.first + run.len);
            work.walked += 1;
            if (start..end).contains(&to) {
                each(start, to + 1 - start, run.shown);
                return;
            }
            each(start, end - start, run.shown);
            place = Some(self.order.past(at));
        }
    }

    pub(super) fn spans(&self) -> impl Iterator<Item = (u32, u32, bool)> + '_ {
        self.order
            .spans()
            .map(|run| (run.first, run.len, run.shown))
    }

    #[cfg(feature = "counters")]
    pub(super) fn slots(&self) -> (usize, usize) {
        (self.rows.len() - 1, self.live)
    }

    #[cfg(feature = "counters")]
    pub(super) fn placed(&self) -> Vec<Placed> {
        self.order
            .spans()
            .flat_map(|run| run.first..run.first + run.len)
            .map(|node| self.placed_at(node))
            .collect()
    }

    #[cfg(feature = "counters")]
    pub(super) fn shed(&mut self, each: &mut dyn FnMut(&'static str)) {
        drop(std::mem::take(&mut self.rows));
        each("positions");
        drop(std::mem::take(&mut self.chains));
        each("chains");
        drop(std::mem::take(&mut self.kids));
        each("kids");
        drop(std::mem::take(&mut self.minted));
        drop(std::mem::take(&mut self.slots));
        each("minted");
        drop(std::mem::take(&mut self.order));
        each("order");
        drop(std::mem::take(&mut self.free));
        each("free");
    }

    #[cfg(feature = "counters")]
    pub(super) fn ordered(&self) -> Vec<u32> {
        self.order
            .spans()
            .flat_map(|run| run.first..run.first + run.len)
            .collect()
    }
}
