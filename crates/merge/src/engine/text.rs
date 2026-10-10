use std::sync::Arc;

use imbl::OrdMap as PersistentOrdMap;

use crate::hash::{PersistentMap, PersistentSet};

use crate::protocol::TextMarkAffinity;
use crate::{OperationId, ScalarId, ScalarRun};

use super::{
    text_keys::VisibleKeys,
    text_mark_index::{MarkIndex, Winners},
    text_mark_tree::{MarkTree, Point},
    text_marks::MarkSweep,
    text_order::{TextOrder, TextOrderPosition},
    text_runs::Runs,
    text_scalars::MarkedScalars,
    view::Author,
    MarkBoundaryAffinity, MaterializedTextMark, MaterializedTextScalar, OpRef, Operation, Priority,
};

pub(super) enum StartBound {
    At(ScalarId),
    After(Option<ScalarId>),
}

pub(super) enum EndBound {
    Through(ScalarId),
    Before(Option<ScalarId>),
}

pub(super) struct MarkWindow {
    pub(super) targets: Arc<[ScalarRun]>,
    pub(super) start: StartBound,
    pub(super) end: EndBound,
}

impl MarkWindow {
    /// A window bounding nothing: the mark covers only the scalars it names.
    pub(super) fn named(targets: &[ScalarRun], first: ScalarId) -> Self {
        Self {
            targets: targets.into(),
            start: StartBound::At(first),
            end: EndBound::Through(first),
        }
    }

    /// The window an image froze for `operation`, a mark; `None` for one that covers nothing.
    pub(super) fn installed(
        operation: &crate::protocol::Operation,
        window: crate::image::Window,
    ) -> Option<Self> {
        use crate::image::{Bound, Window};
        operation.mark()?;
        let scalars = operation.named_scalars()?;
        let first = scalars.first()?.first_scalar();
        match window {
            Window::Skip => None,
            Window::Named => Some(Self::named(scalars, first)),
            Window::Span { start, end } => Some(Self {
                targets: scalars.into(),
                start: match start {
                    Bound::Holding(scalar) => StartBound::At(scalar),
                    Bound::Beside(scalar) => StartBound::After(Some(scalar)),
                    Bound::Edge => StartBound::After(None),
                },
                end: match end {
                    Bound::Holding(scalar) => EndBound::Through(scalar),
                    Bound::Beside(scalar) => EndBound::Before(Some(scalar)),
                    Bound::Edge => EndBound::Before(None),
                },
            }),
        }
    }

    pub(super) fn frozen(
        targets: &[ScalarRun],
        (first, last): (ScalarId, ScalarId),
        affinity: TextMarkAffinity,
        neighbours: (Option<ScalarId>, Option<ScalarId>),
    ) -> Self {
        let start = match affinity.start {
            MarkBoundaryAffinity::Fixed => StartBound::At(first),
            MarkBoundaryAffinity::Expand => StartBound::After(neighbours.0),
        };
        let end = match affinity.end {
            MarkBoundaryAffinity::Fixed => EndBound::Through(last),
            MarkBoundaryAffinity::Expand => EndBound::Before(neighbours.1),
        };
        Self {
            targets: targets.into(),
            start,
            end,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub(super) struct ScalarKey {
    pub(super) insert: OperationId,
    pub(super) offset: u16,
}

impl ScalarKey {
    pub(super) const fn of(scalar: ScalarId) -> Self {
        Self {
            insert: scalar.operation_id,
            offset: scalar.scalar_offset,
        }
    }

    pub(super) const fn scalar(self) -> ScalarId {
        ScalarId {
            operation_id: self.insert,
            scalar_offset: self.offset,
        }
    }
}

/// An insertion's characters, read from the operation that carries them, which the insertion
/// keeps as its source anyway, so it holds no second copy. An ASCII text is indexed byte by byte;
/// any other keeps the byte offset of every `STRIDE`th scalar, so reaching a scalar walks at most
/// `STRIDE - 1` characters past one of them.
#[derive(Clone)]
enum Characters {
    Ascii(usize),
    Wide { length: usize, offsets: Arc<[u32]> },
}

/// How many scalars of a non-ASCII insertion share one recorded byte offset.
const STRIDE: usize = 64;

impl Characters {
    fn new(text: &str) -> Self {
        if text.is_ascii() {
            return Self::Ascii(text.len());
        }
        let mut length = 0;
        let mut offsets = Vec::new();
        for (byte, _) in text.char_indices() {
            if length % STRIDE == 0 {
                offsets.push(u32::try_from(byte).unwrap_or(u32::MAX));
            }
            length += 1;
        }
        Self::Wide {
            length,
            offsets: offsets.into(),
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Ascii(len) => *len,
            Self::Wide { length, .. } => *length,
        }
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The byte offset in `text` of scalar `offset`.
    fn byte(&self, text: &str, offset: usize) -> usize {
        match self {
            Self::Ascii(_) => offset,
            Self::Wide { length, .. } if offset >= *length => text.len(),
            Self::Wide { offsets, .. } => {
                let from = offsets
                    .get(offset / STRIDE)
                    .map_or(0, |byte| usize::try_from(*byte).unwrap_or(usize::MAX));
                text[from..]
                    .char_indices()
                    .nth(offset % STRIDE)
                    .map_or(text.len(), |(at, _)| from + at)
            }
        }
    }

    fn at(&self, source: &OpRef, offset: usize) -> char {
        let text = inserted(source);
        text[self.byte(text, offset)..]
            .chars()
            .next()
            .unwrap_or_default()
    }

    fn run(&self, source: &OpRef, first: usize, last: usize) -> String {
        let text = inserted(source);
        let start = self.byte(text, first);
        let end = self.byte(text, last + 1);
        text[start..end].to_owned()
    }
}

/// The text a text insertion carries.
fn inserted(source: &OpRef) -> &str {
    match source.operation() {
        Operation::TextInsert { text, .. } => text,
        _ => "",
    }
}

#[derive(Clone)]
struct TextInsert {
    characters: Characters,
    anchor: Option<ScalarKey>,
    priority: Priority,
    source: OpRef,
    depth: usize,
}

#[derive(Clone)]
pub(super) struct TextSegment {
    pub(super) insert: OperationId,
    pub(super) first: u16,
    pub(super) last: u16,
    pub(super) depth: usize,
}

/// Every insertion by the scalar it anchors after (`None` for the start) and its priority, in one
/// ordered map rather than a map per anchoring insertion and offset: a keystroke adds one entry.
type Children = PersistentOrdMap<(Option<ScalarKey>, Priority), OperationId>;

#[derive(Clone, Default)]
pub(super) struct TextState {
    inserts: PersistentMap<OperationId, TextInsert>,
    children: Children,
    visible_inserts: PersistentSet<OperationId>,
    /// How many applied retractions name each scalar.
    retracted: Runs<usize>,
    /// The retractions applied, each once.
    retracts: PersistentSet<OperationId>,
    /// Every delivered retraction naming each scalar, shown or hidden, so an author's view can
    /// weigh the ones that author saw shown.
    /// Each run's retractions sorted by id; runs a retraction splits share the slice it held.
    retractors: Runs<Arc<[OpRef]>>,
    marks: MarkIndex,
    order: TextOrder,
    /// Whether the order's written chunks are all a projection must rebuild: false for a text
    /// never projected, and after a mark or an order rebuild changed what any chunk renders.
    chunked: bool,
}

impl TextState {
    /// An empty text whose mark windows balance by `seed`.
    pub(super) fn seeded(seed: [u8; 16]) -> Self {
        Self {
            marks: MarkIndex::seeded(seed),
            ..Self::default()
        }
    }

    /// Record that a projection of this text as it stands has been written.
    pub(super) fn projected(&mut self) {
        self.chunked = true;
        self.order.projected();
    }

    /// The chunks written since the last recorded projection that still show a scalar, each with
    /// its rank and visible count, and the labels a projection must drop: taken out, or left
    /// showing nothing. `None` when every chunk must be taken as written: a mark or an order
    /// rebuild changed what any of them renders.
    pub(super) fn projection_changes(&self) -> Option<super::TextProjectionChanges> {
        let unprojected = self.order.unprojected().filter(|_| self.chunked)?;
        let mut changes = super::TextProjectionChanges::default();
        for &label in &unprojected.written {
            match self.order.chunk(label) {
                Some((rank, count)) if count > 0 => changes.written.push((label, rank, count)),
                _ => changes.dropped.push(label),
            }
        }
        changes.dropped.extend(
            unprojected
                .dropped
                .iter()
                .filter(|label| !unprojected.written.contains(*label)),
        );
        changes.dropped.sort_unstable();
        Some(changes)
    }

    /// Every chunk holding visible scalars, label and visible count, in order.
    pub(super) fn all_chunks(&self) -> Vec<(u128, usize)> {
        self.order.chunks()
    }

    pub(super) fn insert(&mut self, op: &OpRef) {
        let Operation::TextInsert {
            id,
            after_scalar_id,
            text,
            ..
        } = op.operation()
        else {
            return;
        };
        if self.inserts.contains_key(id) {
            return;
        }
        let insert = *id;
        let anchor = after_scalar_id.map(ScalarKey::of);
        let characters = Characters::new(text);
        // Admission holds an anchor to its author's context, which folds first, so an insertion
        // always lands after the one it anchors on.
        let depth = match &anchor {
            None => 0,
            Some(anchor) => match self.inserts.get(&anchor.insert) {
                Some(held) => held.depth + usize::from(anchor.offset) + 1,
                None => return,
            },
        };
        if characters.is_empty() {
            return;
        }
        let priority = op.priority();
        self.inserts.insert(
            insert,
            TextInsert {
                characters,
                anchor,
                priority: priority.clone(),
                source: op.clone(),
                depth,
            },
        );
        self.children.insert((anchor, priority), insert);
        let last = u16::try_from(self.inserts[&insert].characters.len() - 1)
            .expect("validated text insertion scalar count");
        let first = ScalarKey { insert, offset: 0 };
        let predecessor = self.predecessor(&first);
        let moved = self.order.insert_after(
            predecessor.as_ref(),
            &TextSegment {
                depth: self.inserts[&insert].depth,
                insert,
                first: 0,
                last,
            },
            &self.visible_inserts,
            &self.retracted,
        );
        let _ = moved;
    }

    /// A window's boundaries as points of the order, or `None` when the order holds one of them
    /// not: a window is frozen off the order, and a placed scalar is never unplaced, so that is a
    /// boundary no insertion names.
    fn placement(&self, window: &MarkWindow) -> Option<(Point, Point)> {
        let start = match &window.start {
            StartBound::At(id) => Point::At(self.bound(*id)?, 0),
            StartBound::After(None) => Point::First,
            StartBound::After(Some(id)) => Point::At(self.bound(*id)?, 1),
        };
        let end = match &window.end {
            EndBound::Through(id) => Point::At(self.bound(*id)?, 0),
            EndBound::Before(None) => Point::Last,
            EndBound::Before(Some(id)) => Point::At(self.bound(*id)?, -1),
        };
        Some((start, end))
    }

    /// Records the chunks a mark's window spans as written: the scalars it can render on are
    /// those it names and those between its ends, so only those chunks render anew.
    fn touch(&mut self, window: &MarkWindow, placement: Option<&(Point, Point)>) {
        let end = |point: &Point| match point {
            Point::At(key, _) => Some(*key),
            Point::First | Point::Last => None,
        };
        if let Some((start, last)) = placement {
            self.order.touch(end(start).as_ref(), end(last).as_ref());
        }
        for target in window.targets.iter().flat_map(|run| run.scalars()) {
            let target = ScalarKey::of(target);
            self.order.touch(Some(&target), Some(&target));
        }
    }

    fn bound(&self, id: ScalarId) -> Option<ScalarKey> {
        let key = self.key(id)?;
        self.order.place(&key)?;
        Some(key)
    }

    /// Record a delivered retraction, whether or not its group is shown.
    pub(super) fn retract(&mut self, op: &OpRef) {
        let Operation::TextRetract { scalars, .. } = op.operation() else {
            return;
        };
        let runs = self.held_runs(scalars);
        let id = op.id();
        for (insert, span) in runs {
            self.retractors.update(
                insert,
                span,
                &|left, right| {
                    left.len() == right.len()
                        && left.iter().zip(right.iter()).all(|(l, r)| l.id() == r.id())
                },
                &|held| {
                    let slice = held.map_or(&[][..], |held| &held[..]);
                    match slice.binary_search_by(|retractor| retractor.id().cmp(&id)) {
                        Ok(_) => held.cloned(),
                        Err(at) => Some(
                            slice[..at]
                                .iter()
                                .cloned()
                                .chain(std::iter::once(op.clone()))
                                .chain(slice[at..].iter().cloned())
                                .collect(),
                        ),
                    }
                },
            );
        }
    }

    /// The part of each run this text holds: its insertion placed, and its offsets cut at the
    /// insertion's length.
    fn held_runs(&self, runs: &[ScalarRun]) -> Vec<(OperationId, (u16, u16))> {
        runs.iter()
            .filter_map(|run| {
                let length = self.inserts.get(&run.operation_id)?.characters.len();
                let last = u16::try_from(length.checked_sub(1)?).ok()?.min(run.last);
                (run.first <= last).then_some((run.operation_id, (run.first, last)))
            })
            .collect()
    }

    pub(super) fn add(&mut self, op: &OpRef, window: Option<Arc<MarkWindow>>) {
        match op.operation() {
            Operation::TextInsert { id, .. } => {
                self.visible_inserts.insert(*id);
                self.order
                    .refresh_insert(id, &self.visible_inserts, &self.retracted);
            }
            Operation::TextRetract { id, scalars, .. } => {
                if self.retracts.insert(*id).is_some() {
                    return;
                }
                let runs = self.held_runs(scalars);
                for (insert, span) in &runs {
                    self.retracted
                        .update(*insert, *span, &|left, right| left == right, &|count| {
                            Some(count.copied().unwrap_or(0) + 1)
                        });
                }
                self.settle(&runs);
            }
            Operation::TextMarkAssign(_) | Operation::TextMarkRetract { .. } => {
                let (Some((key, _)), Some(window)) = (op.operation().mark(), window) else {
                    return;
                };
                let placement = self.placement(&window);
                self.touch(&window, placement.as_ref());
                self.marks.add(op, key, &window, placement, &self.order);
            }
            _ => {}
        }
    }

    /// Re-weigh the runs of scalars whose retraction changed. The wire's runs ascend and never
    /// touch, so each is one stretch to settle.
    fn settle(&mut self, runs: &[(OperationId, (u16, u16))]) {
        for (insert, span) in runs {
            self.order
                .settle(insert, *span, &self.visible_inserts, &self.retracted);
        }
    }

    fn key(&self, value: ScalarId) -> Option<ScalarKey> {
        let key = ScalarKey::of(value);
        let insert = self.inserts.get(&key.insert)?;
        (usize::from(key.offset) < insert.characters.len()).then_some(key)
    }

    pub(super) fn shown(&self, key: &ScalarKey) -> bool {
        self.visible_inserts.contains(&key.insert) && !self.retracted.contains_key(key)
    }

    fn parent(&self, key: &ScalarKey) -> Option<ScalarKey> {
        if key.offset > 0 {
            return Some(ScalarKey {
                insert: key.insert,
                offset: key.offset - 1,
            });
        }
        self.inserts[&key.insert].anchor
    }

    fn continuation(&self, key: &ScalarKey) -> Option<ScalarKey> {
        (usize::from(key.offset) + 1 < self.inserts[&key.insert].characters.len()).then(|| {
            ScalarKey {
                insert: key.insert,
                offset: key.offset + 1,
            }
        })
    }

    /// The child of `parent` with the least priority above `bound`: its next higher sibling.
    fn child_above(&self, parent: Option<&ScalarKey>, bound: &Priority) -> Option<ScalarKey> {
        let parent = parent.copied();
        let external = self
            .children
            .range((
                std::ops::Bound::Excluded((parent, bound.clone())),
                std::ops::Bound::Unbounded,
            ))
            .next()
            .filter(|((anchor, _), _)| *anchor == parent)
            .map(|((_, priority), insert)| (priority, insert));
        let parent = parent.as_ref();
        let continuation = parent.and_then(|parent| {
            self.continuation(parent).and_then(|key| {
                let priority = &self.inserts[&key.insert].priority;
                (priority > bound).then_some((priority, key))
            })
        });
        let external = external.map(|(priority, insert)| {
            (
                priority,
                ScalarKey {
                    insert: *insert,
                    offset: 0,
                },
            )
        });
        match (external, continuation) {
            (Some((left_priority, left)), Some((right_priority, right))) => {
                Some(if left_priority <= right_priority {
                    left
                } else {
                    right
                })
            }
            (Some((_, key)), None) | (None, Some((_, key))) => Some(key),
            (None, None) => None,
        }
    }

    fn predecessor(&self, key: &ScalarKey) -> Option<ScalarKey> {
        let priority = &self.inserts[&key.insert].priority;
        let parent = self.parent(key);
        if let Some(sibling) = self.child_above(parent.as_ref(), priority) {
            return self.order.subtree_last(&sibling);
        }
        parent
    }

    fn character(&self, key: &ScalarKey) -> char {
        let insert = &self.inserts[&key.insert];
        insert
            .characters
            .at(&insert.source, usize::from(key.offset))
    }

    pub(super) fn visible_neighbours(
        &self,
        first: ScalarId,
        last: ScalarId,
    ) -> Option<(Option<ScalarId>, Option<ScalarId>)> {
        let first = self.key(first)?;
        let last = self.key(last)?;
        let left = self.order.visible_before(&first)?;
        let right = self.order.visible_before(&last)? + usize::from(self.shown(&last));
        let left = left
            .checked_sub(1)
            .and_then(|index| self.order.scalar(index));
        let right = self.order.scalar(right);
        Some((left.map(ScalarKey::scalar), right.map(ScalarKey::scalar)))
    }

    /// Whether the author held this scalar: the state as it is when the author saw all of it, or
    /// else inserted in its view and not retracted in it.
    fn held(&self, key: &ScalarKey, author: Option<Author<'_>>) -> bool {
        match author {
            None => self.shown(key),
            Some(author) => {
                let insert = &self.inserts[&key.insert];
                author.held(&insert.source)
                    && !self.retractors.get(key).is_some_and(|retractors| {
                        retractors.iter().any(|retractor| author.held(retractor))
                    })
            }
        }
    }

    /// The named scalars earliest and latest in the text's order, hidden ones included, or `None`
    /// when the text holds none of them.
    pub(super) fn ends(&self, scalars: &[ScalarRun]) -> Option<(ScalarId, ScalarId)> {
        let placed = scalars
            .iter()
            .flat_map(|run| run.scalars())
            .filter_map(|id| Some((self.order.place(&self.key(id)?)?, id)));
        let (mut first, mut last) = (None, None);
        for (place, id) in placed {
            if first.as_ref().is_none_or(|(at, _)| place < *at) {
                first = Some((place, id));
            }
            if last.as_ref().is_none_or(|(at, _)| place > *at) {
                last = Some((place, id));
            }
        }
        Some((first?.1, last?.1))
    }

    /// Whether a mark's named run, walked from its first named scalar to its last, passes a scalar
    /// its author held without naming it. Such a mark is admitted and applies nothing.
    ///
    /// Read as the state stands, that is whether more scalars render between the ends than the
    /// mark names there, counted by rank. An author's view walks the order a segment at a time and
    /// passes over each insertion it never held whole, so hidden history costs its segments.
    pub(super) fn skips(
        &self,
        scalars: &[ScalarRun],
        (first, last): (ScalarId, ScalarId),
        author: Option<Author<'_>>,
    ) -> bool {
        let (Some(from), Some(to)) = (self.key(first), self.key(last)) else {
            return false;
        };
        let listed = |key: &ScalarKey| ScalarRun::named(scalars, key.scalar());
        let Some(author) = author else {
            let (Some(start), Some(end)) = (
                self.order.visible_before(&from),
                self.order.visible_before(&to),
            ) else {
                return false;
            };
            let between = end.saturating_sub(start + usize::from(self.shown(&from)));
            let named = scalars
                .iter()
                .flat_map(|run| run.scalars())
                .filter_map(|id| self.key(id))
                .filter(|key| *key != from && *key != to && self.shown(key))
                .count();
            return between > named;
        };
        for segment in self.order.walk(&from, true) {
            let first = if segment.contains(&from) {
                from.offset.checked_add(1)
            } else {
                Some(segment.first)
            };
            let ends = segment.contains(&to);
            let last = if ends {
                to.offset.checked_sub(1)
            } else {
                Some(segment.last)
            };
            let held = author.held(&self.inserts[&segment.insert].source);
            if let (true, Some(first), Some(last)) = (held, first, last) {
                for offset in first..=last {
                    let key = ScalarKey {
                        insert: segment.insert,
                        offset,
                    };
                    if !listed(&key) && self.held(&key, Some(author)) {
                        return true;
                    }
                }
            }
            if ends {
                return false;
            }
        }
        false
    }

    /// The scalars either side of the run `first..=last` that the mark's author held: read by rank
    /// as the state stands, else walked a segment at a time past every insertion the author never
    /// held.
    pub(super) fn neighbours(
        &self,
        first: ScalarId,
        last: ScalarId,
        author: Option<Author<'_>>,
    ) -> Option<(Option<ScalarId>, Option<ScalarId>)> {
        let Some(author) = author else {
            return self.visible_neighbours(first, last);
        };
        let (first, last) = (self.key(first)?, self.key(last)?);
        let knew = |key: &ScalarKey| author.saw(&self.inserts[&key.insert].source);
        if !knew(&first) || !knew(&last) {
            return None;
        }
        let nearest = |from: &ScalarKey, forward: bool| {
            self.order.walk(from, forward).find_map(|segment| {
                if !author.held(&self.inserts[&segment.insert].source) {
                    return None;
                }
                let (low, high) = match (segment.contains(from), forward) {
                    (true, true) => (from.offset.checked_add(1)?, segment.last),
                    (true, false) => (segment.first, from.offset.checked_sub(1)?),
                    (false, _) => (segment.first, segment.last),
                };
                let key = |offset| ScalarKey {
                    insert: segment.insert,
                    offset,
                };
                let held = |offset: &u16| self.held(&key(*offset), Some(author));
                if forward {
                    (low..=high).find(held)
                } else {
                    (low..=high).rev().find(held)
                }
                .map(|offset| key(offset).scalar())
            })
        };
        Some((nearest(&first, false), nearest(&last, true)))
    }

    pub(super) fn order_next<'a>(
        &'a self,
        position: &mut TextOrderPosition<'a>,
    ) -> Option<&'a TextSegment> {
        self.order.next(position)
    }

    /// The text and its marks as runs: each stretch of consecutive visible scalars one key holds
    /// one value on. It is built in one walk on every read rather than kept, so a text holds no
    /// per-scalar rendering between edits.
    pub(super) fn observed(&self) -> super::Observed {
        super::Observed::Text(super::ObservedText {
            text: self.plain_string(),
            marks: if self.marks.empty() {
                Vec::new()
            } else {
                self.mark_runs()
            },
        })
    }

    /// The marks as runs: each stretch of consecutive visible scalars one key holds one value on.
    /// A key is looked at again only where its covering winner changes (a window opens or closes)
    /// or the marks naming the scalar change, so a read costs the scalars, the windows and named
    /// runs it crosses, and a logarithm, never the keys at every scalar or insertion.
    fn mark_runs(&self) -> Vec<super::ObservedMark> {
        let mut runs: Vec<super::ObservedMark> = Vec::new();
        // Each key's open run, by its index in `runs`.
        let mut open: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        let mut sweep = MarkSweep::new(self, 0);
        let mut winners = sweep.winners();
        let mut named: Option<&Arc<[Priority]>> = None;
        let mut changed: Vec<&str> = winners.keys().copied().collect();
        let mut rank = 0;
        for key in self.keys(0) {
            sweep.advance(self, rank);
            sweep.update_keys(&mut winners, &mut changed);
            let here = self.marks.named_run(&key);
            let same = match (named, here) {
                (None, None) => true,
                (Some(held), Some(here)) => Arc::ptr_eq(held, here),
                _ => false,
            };
            if !same {
                // Both runs hold one mark per key, ordered by key: walked side by side, only the
                // keys whose mark differs are looked at again.
                let (before, after): (&[Priority], &[Priority]) = (
                    named.map_or(&[], |marks| marks),
                    here.map_or(&[], |marks| marks),
                );
                let (mut left, mut right) = (0, 0);
                while left < before.len() || right < after.len() {
                    let was = before.get(left).map(|mark| self.marks.entry(mark));
                    let is = after.get(right).map(|mark| self.marks.entry(mark));
                    match (was, is) {
                        (Some(was), Some(is)) => match was.key.cmp(&is.key) {
                            std::cmp::Ordering::Less => {
                                changed.push(&was.key);
                                left += 1;
                            }
                            std::cmp::Ordering::Greater => {
                                changed.push(&is.key);
                                right += 1;
                            }
                            std::cmp::Ordering::Equal => {
                                if before[left] != after[right] {
                                    changed.push(&is.key);
                                }
                                left += 1;
                                right += 1;
                            }
                        },
                        (Some(was), None) => {
                            changed.push(&was.key);
                            left += 1;
                        }
                        (None, Some(is)) => {
                            changed.push(&is.key);
                            right += 1;
                        }
                        (None, None) => break,
                    }
                }
                named = here;
            }
            changed.sort_unstable();
            changed.dedup();
            for mark_key in std::mem::take(&mut changed) {
                let mut shown = winners.get(mark_key).copied();
                if let Some(entry) = named.and_then(|marks| {
                    marks
                        .binary_search_by(|mark| self.marks.entry(mark).key.as_str().cmp(mark_key))
                        .ok()
                        .map(|at| self.marks.entry(&marks[at]))
                }) {
                    if shown.is_none_or(|held| held.op.priority() < entry.op.priority()) {
                        shown = Some(entry);
                    }
                }
                let value = shown.and_then(|entry| match entry.op.operation() {
                    Operation::TextMarkAssign(mark) => Some(&mark.value),
                    _ => None,
                });
                let held = open.get(mark_key).copied();
                if let (Some(run), Some(value)) = (held, value) {
                    if runs[run].value == *value {
                        continue;
                    }
                }
                if let Some(run) = held {
                    runs[run].to = rank;
                    open.remove(mark_key);
                }
                if let Some(value) = value {
                    open.insert(mark_key, runs.len());
                    runs.push(super::ObservedMark {
                        from: rank,
                        to: rank,
                        key: mark_key.to_owned(),
                        value: value.clone(),
                    });
                }
            }
            rank += 1;
        }
        for run in open.into_values() {
            runs[run].to = rank;
        }
        runs
    }

    /// The rendered characters alone, as one string, read run by run off the order's weighted
    /// segments: no scalar is named and no hidden one is visited, so the cost is the visible
    /// text's length in characters and a handful of allocations, not one per scalar.
    pub(super) fn plain_string(&self) -> String {
        let mut out = String::with_capacity(self.length());
        let mut position = self.order.position(0);
        while let Some(segment) = self.order.next(&mut position) {
            let insert = &self.inserts[&segment.insert];
            out.push_str(&insert.characters.run(
                &insert.source,
                usize::from(segment.first),
                usize::from(segment.last),
            ));
        }
        out
    }

    /// The visible scalars from rank `start` onward, with their marks.
    pub(super) fn marked(&self, start: usize) -> MarkedScalars<'_> {
        MarkedScalars {
            keys: self.keys(start),
            sweep: MarkSweep::new(self, start),
            rank: start,
            winners: None,
        }
    }

    /// A reader standing at visible rank `start`.
    pub(super) fn keys(&self, start: usize) -> VisibleKeys<'_> {
        VisibleKeys {
            state: self,
            position: self.order.position(start),
            current: None,
        }
    }

    /// The visible scalar at `index`, found by rank.
    pub(super) fn scalar_key(&self, index: usize) -> Option<ScalarKey> {
        self.order.scalar(index)
    }

    pub(super) fn mark_tree(&self) -> &MarkTree {
        self.marks.tree()
    }

    pub(super) fn mark_index(&self) -> &MarkIndex {
        &self.marks
    }

    pub(super) fn order(&self) -> &TextOrder {
        &self.order
    }

    /// How many visible scalars stand before `point`: the rank a window starting there opens at.
    pub(super) fn below(&self, point: &Point) -> Option<usize> {
        match point {
            Point::First => Some(0),
            Point::At(key, side) => {
                Some(self.order.visible_before(key)? + usize::from(*side > 0 && self.shown(key)))
            }
            Point::Last => Some(self.length()),
        }
    }

    /// How many visible scalars stand at or before `point`: the rank a window ending there
    /// closes at.
    pub(super) fn through(&self, point: &Point) -> Option<usize> {
        match point {
            Point::First => Some(0),
            Point::At(key, side) => {
                Some(self.order.visible_before(key)? + usize::from(*side >= 0 && self.shown(key)))
            }
            Point::Last => Some(self.length()),
        }
    }

    /// The marks on `key` when a mark names it, which beats any lower mark on its key, or `None`
    /// when no mark names it and the covering winners stand.
    pub(super) fn named(
        &self,
        key: &ScalarKey,
        winners: &Winners<'_>,
    ) -> Option<Vec<MaterializedTextMark>> {
        let mut named = self.marks.named(key).peekable();
        named.peek()?;
        let mut winners = winners.clone();
        for mark in named {
            MarkIndex::offer(&mut winners, mark);
        }
        Some(MarkIndex::render(&winners))
    }

    pub(super) fn materialized_marked(
        &self,
        key: &ScalarKey,
        marks: Vec<MaterializedTextMark>,
    ) -> MaterializedTextScalar {
        MaterializedTextScalar {
            marks,
            ..self.materialized_plain(key)
        }
    }

    pub(super) fn materialized_plain(&self, key: &ScalarKey) -> MaterializedTextScalar {
        MaterializedTextScalar {
            scalar_id: key.scalar(),
            value: self.character(key),
            marks: Vec::new(),
        }
    }

    pub(super) fn length(&self) -> usize {
        self.order.length()
    }

    /// The keys a scalar inserted after the one rendered at `index - 1` renders: per key the
    /// highest window covering that scalar and ending past it, when it assigns. No such window
    /// covers an insertion at the start, or past the text's end.
    pub(super) fn carried(&self, index: usize) -> Vec<String> {
        let Some(key) = index.checked_sub(1).and_then(|at| self.scalar_key(at)) else {
            return Vec::new();
        };
        let past = self.mark_tree().past(&Point::At(key, 0), self.order());
        MarkIndex::render(&self.marks.winners(past.into_iter()))
            .into_iter()
            .map(|mark| mark.key)
            .collect()
    }

    pub(super) fn scalar_at(&self, index: usize) -> Option<MaterializedTextScalar> {
        let key = self.scalar_key(index)?;
        Some(self.materialized_plain(&key))
    }
}
