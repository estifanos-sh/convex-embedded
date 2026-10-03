use std::{
    collections::{BTreeMap, HashSet},
    sync::{Arc, OnceLock},
};

use imbl::{
    HashMap as PersistentMap, HashSet as PersistentSet, OrdMap as PersistentOrdMap,
    Vector as PersistentVector,
};
use serde_json::{json, Value};

use crate::protocol::TextMarkAffinity;
use crate::{token::PositionAffinity, ScalarId};

use super::{
    text_cursor::{TextCursor, TextCursorSource},
    text_keys::VisibleKeys,
    text_mark_index::{MarkIndex, Winners},
    text_mark_slot::MarkSlot,
    text_mark_tree::{MarkTree, Point},
    text_marks::MarkSweep,
    text_order::{TextOrder, TextOrderPosition},
    text_scalars::MarkedScalars,
    view::Author,
    MarkBoundaryAffinity, MaterializedTextMark, MaterializedTextScalar, MaterializedTextSpan,
    OpRef, Operation, Priority,
};

pub(super) enum StartBound {
    At(String),
    After(Option<String>),
}

pub(super) enum EndBound {
    Through(String),
    Before(Option<String>),
}

pub(super) struct MarkWindow {
    pub(super) targets: HashSet<String>,
    pub(super) start: StartBound,
    pub(super) end: EndBound,
}

impl MarkWindow {
    /// A window bounding nothing: the mark covers only the scalars it names.
    pub(super) fn named(targets: &[String], first: &str) -> Self {
        Self {
            targets: targets.iter().cloned().collect(),
            start: StartBound::At(first.to_owned()),
            end: EndBound::Through(first.to_owned()),
        }
    }

    pub(super) fn frozen(
        targets: &[String],
        (first, last): (&str, &str),
        affinity: TextMarkAffinity,
        neighbours: (Option<String>, Option<String>),
    ) -> Self {
        let start = match affinity.start {
            MarkBoundaryAffinity::Fixed => StartBound::At(first.to_owned()),
            MarkBoundaryAffinity::Expand => StartBound::After(neighbours.0),
        };
        let end = match affinity.end {
            MarkBoundaryAffinity::Fixed => EndBound::Through(last.to_owned()),
            MarkBoundaryAffinity::Expand => EndBound::Before(neighbours.1),
        };
        Self {
            targets: targets.iter().cloned().collect(),
            start,
            end,
        }
    }
}

#[derive(Clone, Eq, PartialEq, Hash)]
pub(super) struct ScalarKey {
    pub(super) insert: Arc<str>,
    pub(super) offset: u16,
}

impl ScalarKey {
    pub(super) fn decode(value: &str) -> Option<Self> {
        let (insert, raw) = value.rsplit_once('/')?;
        let offset = raw.parse::<u16>().ok()?;
        (offset.to_string() == raw).then(|| Self {
            insert: Arc::from(insert),
            offset,
        })
    }

    fn encode(&self) -> String {
        format!("{}/{}", self.insert, self.offset)
    }
}

/// An insertion's characters. An ASCII text is read byte by byte from the operation that carries
/// it, which the insertion keeps as its source anyway, so it holds no second copy; any other text
/// is held decoded, one `char` per scalar, because there a scalar offset is not a byte offset.
#[derive(Clone)]
enum Characters {
    Ascii(usize),
    Wide(Arc<[char]>),
}

impl Characters {
    fn new(text: &str) -> Self {
        if text.is_ascii() {
            Self::Ascii(text.len())
        } else {
            Self::Wide(text.chars().collect::<Vec<_>>().into())
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Ascii(len) => *len,
            Self::Wide(characters) => characters.len(),
        }
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn at(&self, source: &OpRef, offset: usize) -> char {
        match self {
            Self::Ascii(_) => char::from(inserted(source).as_bytes()[offset]),
            Self::Wide(characters) => characters[offset],
        }
    }

    fn run(&self, source: &OpRef, first: usize, last: usize) -> String {
        match self {
            Self::Ascii(_) => inserted(source)[first..=last].to_owned(),
            Self::Wide(characters) => characters[first..=last].iter().collect(),
        }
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
    pub(super) insert: Arc<str>,
    pub(super) first: u16,
    pub(super) last: u16,
    pub(super) depth: usize,
}

type Children = PersistentOrdMap<Priority, Arc<str>>;
type AnchoredChildren = PersistentOrdMap<u16, Children>;

#[derive(Clone, Default)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct TextState {
    inserts: PersistentMap<Arc<str>, TextInsert>,
    root_children: Children,
    children: PersistentMap<Arc<str>, AnchoredChildren>,
    linked: PersistentSet<Arc<str>>,
    parked: PersistentMap<ScalarKey, PersistentVector<Arc<str>>>,
    visible_inserts: PersistentSet<String>,
    retracted: PersistentMap<ScalarKey, usize>,
    retracts: PersistentMap<String, Arc<[ScalarKey]>>,
    /// Every delivered retraction naming each scalar, shown or hidden, so an author's view can
    /// weigh the ones that author saw shown.
    retractors: PersistentMap<ScalarKey, PersistentVector<OpRef>>,
    marks: MarkIndex,
    order: TextOrder,
    /// Whether the order's written chunks are all a projection must rebuild: false for a text
    /// never projected, and after a mark or an order rebuild changed what any chunk renders.
    chunked: bool,
    rendered: OnceLock<Arc<[MaterializedTextScalar]>>,
    plain: OnceLock<Arc<[MaterializedTextScalar]>>,
}

impl TextState {
    /// Record that a projection of this text as it stands has been written.
    pub(super) fn projected(&mut self) {
        self.chunked = true;
        self.order.projected();
    }

    /// The order's chunks holding visible scalars — label, visible count, and whether it was
    /// written since the last recorded projection — or `None` when every chunk must be taken as
    /// written: a mark or an order rebuild changed what any of them renders.
    pub(super) fn projection_chunks(&self) -> Option<Vec<(u128, usize, bool)>> {
        if !self.chunked {
            return None;
        }
        let written = self.order.written();
        Some(
            self.order
                .chunks()
                .into_iter()
                .map(|(label, count)| (label, count, written.contains(&label)))
                .collect(),
        )
    }

    /// Every chunk holding visible scalars, label and visible count, in order.
    pub(super) fn all_chunks(&self) -> Vec<(u128, usize)> {
        self.order.chunks()
    }

    fn changed(&mut self) {
        self.rendered = OnceLock::new();
        self.plain = OnceLock::new();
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
        if self.inserts.contains_key(id.as_str()) {
            return;
        }
        let insert: Arc<str> = Arc::from(id.as_str());
        let anchor = after_scalar_id.as_deref().and_then(ScalarKey::decode);
        let characters = Characters::new(text);
        if characters.is_empty() {
            return;
        }
        let priority = op.priority();
        self.inserts.insert(
            Arc::clone(&insert),
            TextInsert {
                characters,
                anchor: anchor.clone(),
                priority: priority.clone(),
                source: op.clone(),
                depth: 0,
            },
        );
        match &anchor {
            None => {
                self.root_children.insert(priority, Arc::clone(&insert));
            }
            Some(anchor) => {
                self.children
                    .entry(Arc::clone(&anchor.insert))
                    .or_default()
                    .entry(anchor.offset)
                    .or_default()
                    .insert(priority, Arc::clone(&insert));
            }
        }
        if anchor.as_ref().is_none_or(|anchor| self.linked_key(anchor)) {
            self.adopt(Arc::clone(&insert));
        } else if let Some(anchor) = anchor {
            self.parked
                .entry(anchor)
                .or_default()
                .push_back(Arc::clone(&insert));
        }
        if self.linked.contains(&insert) {
            self.changed();
            let last = u16::try_from(self.inserts[&insert].characters.len() - 1)
                .expect("validated text insertion scalar count");
            let first = ScalarKey {
                insert: Arc::clone(&insert),
                offset: 0,
            };
            if self.children.contains_key(&insert) {
                self.rebuild_order();
                self.chunked = false;
            } else {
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
                #[cfg(any(test, feature = "testkit"))]
                self.work().schedule(moved);
                #[cfg(not(any(test, feature = "testkit")))]
                let _ = moved;
            }
        }
    }

    /// A window's boundaries as points of the order, or `None` when the order holds one of them
    /// not: a window is frozen off the order, and a placed scalar is never unplaced, so that is a
    /// boundary no insertion names.
    fn placement(&self, window: &MarkWindow) -> Option<(Point, Point)> {
        let start = match &window.start {
            StartBound::At(id) => Point::At(self.bound(id)?, 0),
            StartBound::After(None) => Point::First,
            StartBound::After(Some(id)) => Point::At(self.bound(id)?, 1),
        };
        let end = match &window.end {
            EndBound::Through(id) => Point::At(self.bound(id)?, 0),
            EndBound::Before(None) => Point::Last,
            EndBound::Before(Some(id)) => Point::At(self.bound(id)?, -1),
        };
        Some((start, end))
    }

    fn bound(&self, id: &str) -> Option<ScalarKey> {
        let key = self.key(id)?;
        self.order.place(&key)?;
        Some(key)
    }

    /// Record a delivered retraction, whether or not its group is shown.
    pub(super) fn retract(&mut self, op: &OpRef) {
        let Operation::TextRetract { scalar_ids, .. } = op.operation() else {
            return;
        };
        let keys = scalar_ids
            .iter()
            .filter_map(|id| self.key(id))
            .collect::<Vec<_>>();
        for key in keys {
            let retractors = self.retractors.entry(key).or_default();
            if !retractors.iter().any(|retractor| retractor.id() == op.id()) {
                retractors.push_back(op.clone());
            }
        }
    }

    fn adopt(&mut self, insert: Arc<str>) {
        let mut pending = vec![insert];
        while let Some(insert) = pending.pop() {
            if self.linked.insert(Arc::clone(&insert)).is_some() {
                continue;
            }
            let count = self.inserts[&insert].characters.len();
            let depth = self.inserts[&insert].anchor.as_ref().map_or(0, |anchor| {
                self.inserts[&anchor.insert].depth + usize::from(anchor.offset) + 1
            });
            self.inserts
                .get_mut(&insert)
                .expect("adopted insertion")
                .depth = depth;
            for offset in 0..count {
                let key = ScalarKey {
                    insert: Arc::clone(&insert),
                    offset: u16::try_from(offset).expect("validated text insertion scalar count"),
                };
                if let Some(waiting) = self.parked.remove(&key) {
                    pending.extend(waiting);
                }
            }
        }
    }

    pub(super) fn add(&mut self, op: &OpRef, window: Option<Arc<MarkWindow>>) {
        match op.operation() {
            Operation::TextInsert { id, .. } => {
                self.visible_inserts.insert(id.clone());
                self.order
                    .refresh_insert(id, &self.visible_inserts, &self.retracted);
            }
            Operation::TextRetract { id, scalar_ids, .. } => {
                let keys = scalar_ids
                    .iter()
                    .filter_map(|id| self.key(id))
                    .collect::<Vec<_>>();
                for key in &keys {
                    *self.retracted.entry(key.clone()).or_insert(0) += 1;
                }
                let keys: Arc<[ScalarKey]> = keys.into();
                self.retracts.insert(id.clone(), Arc::clone(&keys));
                self.settle(&keys);
            }
            Operation::TextMarkAssign { key, .. } | Operation::TextMarkRetract { key, .. } => {
                let Some(window) = window else { return };
                let placement = self.placement(&window);
                self.marks.add(op, key, window, placement, &self.order);
                self.chunked = false;
            }
            _ => return,
        }
        self.changed();
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        match op.operation() {
            Operation::TextInsert { id, .. } => {
                self.visible_inserts.remove(id);
                self.order
                    .refresh_insert(id, &self.visible_inserts, &self.retracted);
            }
            Operation::TextRetract { id, .. } => {
                let keys = self.retracts.remove(id).unwrap_or_default();
                for key in keys.iter() {
                    if let Some(count) = self.retracted.get_mut(key) {
                        *count -= 1;
                        if *count == 0 {
                            self.retracted.remove(key);
                        }
                    }
                }
                self.settle(&keys);
            }
            Operation::TextMarkAssign { .. } | Operation::TextMarkRetract { .. } => {
                if !self.marks.remove(op, &self.order) {
                    return;
                }
                self.chunked = false;
            }
            _ => return,
        }
        self.changed();
    }

    /// Re-weigh the runs of scalars whose retraction changed.
    fn settle(&mut self, keys: &[ScalarKey]) {
        let mut offsets: BTreeMap<&Arc<str>, Vec<u16>> = BTreeMap::new();
        for key in keys {
            offsets.entry(&key.insert).or_default().push(key.offset);
        }
        for (insert, mut offsets) in offsets {
            offsets.sort_unstable();
            offsets.dedup();
            for run in offsets.chunk_by(|left, right| left + 1 == *right) {
                self.order.settle(
                    insert,
                    (run[0], run[run.len() - 1]),
                    &self.visible_inserts,
                    &self.retracted,
                );
            }
        }
    }

    fn key(&self, value: &str) -> Option<ScalarKey> {
        let key = ScalarKey::decode(value)?;
        let insert = self.inserts.get(&key.insert)?;
        (usize::from(key.offset) < insert.characters.len()).then_some(key)
    }

    fn linked_key(&self, key: &ScalarKey) -> bool {
        self.linked.contains(&key.insert)
    }

    pub(super) fn shown(&self, key: &ScalarKey) -> bool {
        self.linked_key(key)
            && self.visible_inserts.contains(key.insert.as_ref())
            && !self.retracted.contains_key(key)
    }

    fn parent(&self, key: &ScalarKey) -> Option<ScalarKey> {
        if key.offset > 0 {
            return Some(ScalarKey {
                insert: Arc::clone(&key.insert),
                offset: key.offset - 1,
            });
        }
        self.inserts[&key.insert].anchor.clone()
    }

    fn continuation(&self, key: &ScalarKey) -> Option<ScalarKey> {
        (usize::from(key.offset) + 1 < self.inserts[&key.insert].characters.len()).then(|| {
            ScalarKey {
                insert: Arc::clone(&key.insert),
                offset: key.offset + 1,
            }
        })
    }

    fn external(&self, parent: Option<&ScalarKey>) -> Option<&Children> {
        parent.map_or(Some(&self.root_children), |parent| {
            self.children
                .get(&parent.insert)
                .and_then(|offsets| offsets.get(&parent.offset))
        })
    }

    /// The child of `parent` with the least priority above `bound`: its next higher sibling.
    fn child_above(&self, parent: Option<&ScalarKey>, bound: &Priority) -> Option<ScalarKey> {
        let external = self.external(parent).and_then(|children| {
            children
                .range::<_, Priority>((
                    std::ops::Bound::Excluded(bound),
                    std::ops::Bound::Unbounded,
                ))
                .next()
        });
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
                    insert: Arc::clone(insert),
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

    pub(super) fn renders_scalar(&self, id: &str) -> bool {
        self.key(id).is_some_and(|key| self.shown(&key))
    }

    /// How many visible scalars render before `id`.
    pub(super) fn visible_rank(&self, id: &str) -> Option<usize> {
        self.order.visible_before(&self.key(id)?)
    }

    /// The visible scalars, with their marks, from the first to the last rank `scalars` span:
    /// what a mark over them can change, read by rank rather than by rendering the text.
    pub(super) fn marked_span(&self, scalars: &[String]) -> Vec<MaterializedTextScalar> {
        let ranks = scalars.iter().filter_map(|scalar| {
            let key = self.key(scalar)?;
            let rank = self.order.visible_before(&key)?;
            Some((rank, rank + usize::from(self.shown(&key))))
        });
        let Some((start, end)) =
            ranks.reduce(|(start, end), (from, to)| (start.min(from), end.max(to)))
        else {
            return Vec::new();
        };
        self.marked(start).take(end.saturating_sub(start)).collect()
    }

    pub(super) fn visible_neighbours(
        &self,
        first: &str,
        last: &str,
    ) -> Option<(Option<String>, Option<String>)> {
        let first = self.key(first)?;
        let last = self.key(last)?;
        let left = self.order.visible_before(&first)?;
        let right = self.order.visible_before(&last)? + usize::from(self.shown(&last));
        let left = left
            .checked_sub(1)
            .and_then(|index| self.order.scalar(index));
        let right = self.order.scalar(right);
        Some((left.map(|key| key.encode()), right.map(|key| key.encode())))
    }

    /// Whether the author held this scalar: the state as it is when the author saw all of it, or
    /// else inserted in its view and not retracted in it.
    fn held(&self, key: &ScalarKey, author: Option<Author<'_>>) -> bool {
        #[cfg(test)]
        self.work().visit(1);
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
    pub(super) fn ends<'a>(&self, scalar_ids: &'a [String]) -> Option<(&'a str, &'a str)> {
        let placed = scalar_ids
            .iter()
            .filter_map(|id| Some((self.order.place(&self.key(id)?)?, id.as_str())));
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
        scalar_ids: &[String],
        (first, last): (&str, &str),
        author: Option<Author<'_>>,
    ) -> bool {
        let (Some(from), Some(to)) = (self.key(first), self.key(last)) else {
            return false;
        };
        let named: HashSet<ScalarKey> = scalar_ids.iter().filter_map(|id| self.key(id)).collect();
        let Some(author) = author else {
            let (Some(start), Some(end)) = (
                self.order.visible_before(&from),
                self.order.visible_before(&to),
            ) else {
                return false;
            };
            let between = end.saturating_sub(start + usize::from(self.shown(&from)));
            let named = named
                .iter()
                .filter(|key| **key != from && **key != to && self.shown(key))
                .count();
            return between > named;
        };
        for segment in self.order.walk(&from, true) {
            let first = if segment.contains(&from) {
                from.offset + 1
            } else {
                segment.first
            };
            let ends = segment.contains(&to);
            let end = if ends { to.offset } else { segment.last + 1 };
            if author.held(&self.inserts[&segment.insert].source) {
                for offset in first..end {
                    let key = ScalarKey {
                        insert: Arc::clone(&segment.insert),
                        offset,
                    };
                    if !named.contains(&key) && self.held(&key, Some(author)) {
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
        first: &str,
        last: &str,
        author: Option<Author<'_>>,
    ) -> Option<(Option<String>, Option<String>)> {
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
                    (true, true) => (from.offset + 1, segment.last + 1),
                    (true, false) => (segment.first, from.offset),
                    (false, _) => (segment.first, segment.last + 1),
                };
                let key = |offset| ScalarKey {
                    insert: Arc::clone(&segment.insert),
                    offset,
                };
                let held = |offset: &u16| self.held(&key(*offset), Some(author));
                if forward {
                    (low..high).find(held)
                } else {
                    (low..high).rev().find(held)
                }
                .map(|offset| key(offset).encode())
            })
        };
        Some((nearest(&first, false), nearest(&last, true)))
    }

    fn rebuild_order(&mut self) {
        let segments = self.causal_segments();
        #[cfg(test)]
        self.work().visit(segments.len());
        self.order
            .replace(&segments, &self.visible_inserts, &self.retracted);
    }

    fn causal_segments(&self) -> Vec<TextSegment> {
        let mut segments = Vec::with_capacity(self.inserts.len());
        let mut pending = self
            .root_children
            .values()
            .map(|insert| (Arc::clone(insert), 0))
            .collect::<Vec<_>>();
        while let Some((insert_id, offset)) = pending.pop() {
            let insert = &self.inserts[&insert_id];
            let anchored = self.children.get(&insert_id);
            let boundary = anchored
                .and_then(|offsets| offsets.range(offset..).next().map(|(offset, _)| *offset))
                .unwrap_or_else(|| {
                    u16::try_from(insert.characters.len() - 1)
                        .expect("validated text insertion scalar count")
                });
            segments.push(TextSegment {
                insert: Arc::clone(&insert_id),
                first: offset,
                last: boundary,
                depth: insert.depth + usize::from(offset),
            });
            if let Some(children) = anchored.and_then(|offsets| offsets.get(&boundary)) {
                let mut branches = children
                    .iter()
                    .map(|(priority, insert)| (priority.clone(), Arc::clone(insert), 0))
                    .collect::<Vec<_>>();
                if usize::from(boundary) + 1 < insert.characters.len() {
                    branches.push((
                        insert.priority.clone(),
                        Arc::clone(&insert_id),
                        boundary + 1,
                    ));
                }
                branches.sort_unstable_by(|left, right| left.0.cmp(&right.0));
                pending.extend(
                    branches
                        .into_iter()
                        .map(|(_, insert, offset)| (insert, offset)),
                );
            }
        }
        segments
    }

    pub(super) fn cursor(&self, start: usize) -> TextCursor<'_> {
        let source = if self.marks.empty() {
            TextCursorSource::Runs {
                position: self.order.position(start),
                pending: None,
            }
        } else {
            TextCursorSource::Marked {
                scalars: Box::new(self.marked(start)),
                pending: None,
            }
        };
        TextCursor {
            state: self,
            source,
        }
    }

    pub(super) fn order_next<'a>(
        &'a self,
        position: &mut TextOrderPosition<'a>,
    ) -> Option<&'a TextSegment> {
        self.order.next(position)
    }

    pub(super) fn observe(&self) -> Value {
        let scalars = self.scalars();
        let text: String = scalars.iter().map(|scalar| scalar.value).collect();
        let ids = scalars
            .iter()
            .map(|scalar| scalar.scalar_id.as_str())
            .collect::<Vec<_>>();
        let marks = scalars
            .iter()
            .flat_map(|scalar| {
                scalar.marks.iter().map(|mark| {
                    json!({ "item": scalar.scalar_id.as_str(), "key": mark.key, "value": mark.value })
                })
            })
            .collect::<Vec<_>>();
        json!({ "kind": "text", "text": text, "scalars": ids, "marks": marks })
    }

    pub(super) fn scalars(&self) -> Arc<[MaterializedTextScalar]> {
        Arc::clone(
            self.rendered
                .get_or_init(|| Arc::from(self.derive_scalars(true))),
        )
    }

    pub(super) fn plain_scalars(&self) -> Arc<[MaterializedTextScalar]> {
        Arc::clone(
            self.plain
                .get_or_init(|| Arc::from(self.derive_scalars(false))),
        )
    }

    /// The rendered characters alone, as one string, read run by run off the order's weighted
    /// segments: no scalar is named and no hidden one is visited, so the cost is the visible
    /// text's length in characters and a handful of allocations, not one per scalar.
    pub(super) fn plain_string(&self) -> String {
        let mut out = String::with_capacity(self.length());
        let mut position = self.order.position(0);
        while let Some(segment) = self.order.next(&mut position) {
            #[cfg(any(test, feature = "testkit"))]
            self.work()
                .visit(usize::from(segment.last - segment.first) + 1);
            let insert = &self.inserts[&segment.insert];
            out.push_str(&insert.characters.run(
                &insert.source,
                usize::from(segment.first),
                usize::from(segment.last),
            ));
        }
        out
    }

    fn derive_scalars(&self, marked: bool) -> Vec<MaterializedTextScalar> {
        if marked && !self.marks.empty() {
            return self.marked(0).collect();
        }
        self.keys(0)
            .map(|key| self.materialized_plain(&key))
            .collect()
    }

    /// The visible scalars from rank `start` onward, with their marks.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn marked(&self, start: usize) -> MarkedScalars<'_> {
        MarkedScalars {
            keys: self.keys(start),
            sweep: MarkSweep::new(self, start),
            rank: start,
            winners: None,
        }
    }

    /// The mark slot of scalar `id` and `key`, or `None` when the text holds no such scalar. A
    /// scalar the text does not render holds no marks.
    pub(super) fn mark_slot(&self, id: &str, key: &str) -> Option<MarkSlot<'_>> {
        let scalar = self.key(id)?;
        if !self.shown(&scalar) {
            return Some(MarkSlot::new(Vec::new()));
        }
        let covering = self.stab(&scalar);
        let covering = covering.into_iter();
        #[cfg(any(test, feature = "testkit"))]
        let covering = covering.inspect(|_| self.work().predicate(1));
        #[cfg(any(test, feature = "testkit"))]
        self.work().predicate(self.marks.named(&scalar).count());
        let source = &self.inserts.get(&scalar.insert)?.source;
        Some(MarkSlot::new(self.marks.slot(
            (source, &scalar),
            key,
            covering,
        )))
    }

    /// One visible scalar with its marks, located by rank rather than by rendering the text.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn marked_scalar(&self, id: &str) -> Option<MaterializedTextScalar> {
        let key = self.key(id)?;
        if !self.shown(&key) {
            return None;
        }
        let winners = self.covering(&key, self.stab(&key).into_iter());
        let marks = self
            .named(&key, &winners)
            .unwrap_or_else(|| MarkIndex::render(&winners));
        Some(self.materialized_marked(&key, marks))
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

    #[cfg(feature = "testkit")]
    pub fn examined(&self) -> &std::sync::atomic::AtomicUsize {
        &self.order.order.examined
    }

    #[cfg(any(test, feature = "testkit"))]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn work(&self) -> &super::text_work::TextWork {
        &self.order.work
    }

    pub(super) fn mark_tree(&self) -> &MarkTree {
        self.marks.tree()
    }

    pub(super) fn order(&self) -> &TextOrder {
        &self.order
    }

    /// The marks whose windows cover `key`, found in the mark tree.
    fn stab(&self, key: &ScalarKey) -> Vec<&Priority> {
        let (covering, visited) = self
            .marks
            .tree()
            .covering(&Point::At(key.clone(), 0), &self.order);
        #[cfg(any(test, feature = "testkit"))]
        self.work().schedule(visited);
        #[cfg(not(any(test, feature = "testkit")))]
        let _ = visited;
        covering.into_iter().map(|(mark, _)| mark).collect()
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

    /// Per key, the highest covering mark whose author had not seen the insertion that wrote
    /// `key`.
    pub(super) fn covering<'a, 's>(
        &'a self,
        key: &ScalarKey,
        covering: impl Iterator<Item = &'s Priority>,
    ) -> Winners<'a> {
        #[cfg(any(test, feature = "testkit"))]
        let covering = covering.inspect(|_| self.work().predicate(1));
        self.marks
            .covering(&self.inserts[&key.insert].source, covering)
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
            #[cfg(any(test, feature = "testkit"))]
            self.work().predicate(1);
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
        let insert = &self.inserts[&key.insert];
        MaterializedTextScalar {
            scalar_id: key.encode(),
            production_scalar_id: insert.source.production_id().map(|operation_id| ScalarId {
                operation_id,
                scalar_offset: key.offset,
            }),
            value: self.character(key),
            marks: Vec::new(),
        }
    }

    pub(super) fn materialized_span(
        &self,
        insert_id: &Arc<str>,
        first: u16,
        last: u16,
    ) -> MaterializedTextSpan {
        let insert = &self.inserts[insert_id];
        MaterializedTextSpan {
            scalar_id: Arc::from(
                ScalarKey {
                    insert: Arc::clone(insert_id),
                    offset: first,
                }
                .encode(),
            ),
            production_scalar_id: insert.source.production_id().map(|operation_id| ScalarId {
                operation_id,
                scalar_offset: first,
            }),
            text: insert
                .characters
                .run(&insert.source, usize::from(first), usize::from(last)),
            marks: Vec::new(),
        }
    }

    pub(super) fn position_index(&self, anchor: &str, affinity: PositionAffinity) -> Option<usize> {
        let anchor = self.key(anchor)?;
        let visible = self.order.visible_before(&anchor)?;
        Some(visible + usize::from(affinity == PositionAffinity::Left && self.shown(&anchor)))
    }

    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn length(&self) -> usize {
        self.order.length()
    }

    pub(super) fn scalar_at(&self, index: usize) -> Option<MaterializedTextScalar> {
        let key = self.scalar_key(index)?;
        Some(self.materialized_plain(&key))
    }

    pub(super) fn scalar(&self, id: &str) -> Option<MaterializedTextScalar> {
        let key = self.key(id)?;
        self.shown(&key).then(|| self.materialized_plain(&key))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::protocol::{Container, ContainerKind, Group, Operation};

    use super::super::{Engine, KindState};

    #[test]
    fn run_payloads_are_shared_across_engine_forks() {
        let mut engine = Engine::new(
            "1",
            &[Container {
                id: "text".to_owned(),
                kind: ContainerKind::Text,
            }],
        )
        .expect("engine opens");
        let mut previous = None;
        let mut anchor = None;
        for counter in 1..=4 {
            let id = format!("actor:{counter}");
            let operation = format!("{id}:0");
            let group = Group {
                lineage: [0; 32],
                id: id.clone(),
                actor_id: "actor".to_owned(),
                counter: counter.to_string(),
                epoch: "1".to_owned(),
                dependency_group_ids: previous.iter().cloned().collect(),
                context_root: None,
                witness: crate::witness::Witness::default(),
                operations: vec![Operation::TextInsert {
                    id: operation.clone(),
                    container_id: "text".to_owned(),
                    after_scalar_id: anchor.clone(),
                    text: "p".repeat(1024),
                }],
            };
            engine.deliver(&group).expect("run delivers");
            previous = Some(id);
            anchor = Some(format!("{operation}/1023"));
        }
        let slot = engine.slots.get("text").expect("text slot");
        let KindState::Text(state) = &slot.out else {
            panic!("text state");
        };
        let fork = state.clone();
        assert_eq!(state.inserts.len(), 4);
        assert!(state
            .inserts
            .values()
            .all(|insert| matches!(insert.characters, super::Characters::Ascii(1024))));
        assert!(state
            .inserts
            .iter()
            .all(|(id, insert)| Arc::ptr_eq(&insert.source.group, &fork.inserts[id].source.group)));
        let page = state.cursor(0).take(64).collect::<Vec<_>>();
        assert_eq!(page.len(), 4);
        assert_eq!(
            page.iter()
                .map(|span| span.text.chars().count())
                .sum::<usize>(),
            4_096
        );
        assert!(state.plain.get().is_none());
        assert!(state.rendered.get().is_none());
    }
    /// Scalars a 64-scalar marked page steps over from the middle of one `size`-scalar insertion
    /// under four marks each naming every scalar.
    fn page_steps(size: usize) -> usize {
        let mut engine = Engine::new(
            "1",
            &[Container {
                id: "text".to_owned(),
                kind: ContainerKind::Text,
            }],
        )
        .expect("engine opens");
        // One insertion, so a page entered at its middle has to reach its start inside it.
        engine
            .deliver(&Group {
                lineage: [0; 32],
                id: "actor:1".to_owned(),
                actor_id: "actor".to_owned(),
                counter: "1".to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: Vec::new(),
                context_root: None,
                witness: crate::witness::Witness::default(),
                operations: vec![Operation::TextInsert {
                    id: "actor:1:0".to_owned(),
                    container_id: "text".to_owned(),
                    after_scalar_id: None,
                    text: "p".repeat(size),
                }],
            })
            .expect("insert delivers");
        let scalars = (0..size)
            .map(|offset| format!("actor:1:0/{offset}"))
            .collect::<Vec<_>>();
        let mut previous = "actor:1".to_owned();
        for mark in 0..4 {
            let counter = 2 + mark;
            let id = format!("actor:{counter}");
            engine
                .deliver(&Group {
                    lineage: [0; 32],
                    id: id.clone(),
                    actor_id: "actor".to_owned(),
                    counter: counter.to_string(),
                    epoch: "1".to_owned(),
                    dependency_group_ids: vec![previous.clone()],
                    context_root: None,
                    witness: crate::witness::Witness::default(),
                    operations: vec![Operation::TextMarkAssign {
                        id: format!("{id}:0"),
                        container_id: "text".to_owned(),
                        scalar_ids: scalars.clone(),
                        key: format!("m{mark}"),
                        value: crate::protocol::CanonicalValue::Boolean { value: true },
                        affinity: Some(crate::protocol::TextMarkAffinity {
                            start: crate::protocol::MarkBoundaryAffinity::Fixed,
                            end: crate::protocol::MarkBoundaryAffinity::Fixed,
                        }),
                    }],
                })
                .expect("mark delivers");
            previous = id;
        }
        let slot = engine.slots.get("text").expect("text slot");
        let KindState::Text(state) = &slot.out else {
            panic!("text state");
        };
        state.work().take();
        assert_eq!(state.marked(size / 2).take(64).count(), 64);
        state.work().take().visits
    }

    #[test]
    fn a_marked_page_steps_over_its_own_scalars_only() {
        let small = page_steps(2_000);
        let large = page_steps(30_000);
        assert!(
            large <= 2 * small,
            "{large} steps at 30k scalars vs {small} at 2k"
        );
    }

    /// Scalars freezing one concurrent mark visits when its ends straddle `size` scalars its
    /// author held hidden, in a history with visibility controls, so the author's view is rebuilt.
    fn frozen_across_hidden(size: usize) -> usize {
        let text = |id: &str, after: Option<&str>, text: String| Operation::TextInsert {
            id: id.to_owned(),
            container_id: "text".to_owned(),
            after_scalar_id: after.map(str::to_owned),
            text,
        };
        let group = |id: &str, dependencies: &[&str], operation: Operation| {
            let (actor, counter) = id.split_once(':').expect("group id");
            Group {
                lineage: [0; 32],
                id: id.to_owned(),
                actor_id: actor.to_owned(),
                counter: counter.to_owned(),
                epoch: "1".to_owned(),
                dependency_group_ids: dependencies.iter().map(|id| (*id).to_owned()).collect(),
                context_root: None,
                witness: crate::witness::Witness::default(),
                operations: vec![operation],
            }
        };
        let mut engine = Engine::new(
            "1",
            &[Container {
                id: "text".to_owned(),
                kind: ContainerKind::Text,
            }],
        )
        .expect("engine opens");
        for (id, dependencies, operation) in [
            ("a:1", vec![], text("a:1:0", None, "AB".to_owned())),
            (
                "a:2",
                vec!["a:1"],
                text("a:2:0", Some("a:1:0/0"), "h".repeat(size)),
            ),
            (
                "a:3",
                vec!["a:2"],
                Operation::GroupVisibilityAssign {
                    id: "a:3:0".to_owned(),
                    group_id: "a:2".to_owned(),
                    visible: false,
                },
            ),
            (
                "c:1",
                vec!["a:1"],
                text("c:1:0", Some("a:1:0/1"), "z".to_owned()),
            ),
        ] {
            engine
                .deliver(&group(id, &dependencies, operation))
                .expect("setup delivers");
        }
        let state = |engine: &Engine| match &engine.slots.get("text").expect("text slot").out {
            KindState::Text(state) => state.work().take(),
            _ => panic!("text state"),
        };
        state(&engine);
        engine
            .deliver(&group(
                "m:1",
                &["a:3"],
                Operation::TextMarkAssign {
                    id: "m:1:0".to_owned(),
                    container_id: "text".to_owned(),
                    scalar_ids: vec!["a:1:0/0".to_owned(), "a:1:0/1".to_owned()],
                    key: "k".to_owned(),
                    value: crate::protocol::CanonicalValue::Boolean { value: true },
                    affinity: Some(crate::protocol::TextMarkAffinity {
                        start: crate::protocol::MarkBoundaryAffinity::Expand,
                        end: crate::protocol::MarkBoundaryAffinity::Expand,
                    }),
                },
            ))
            .expect("mark delivers");
        state(&engine).visits
    }

    #[test]
    fn a_mark_frozen_across_hidden_history_visits_its_segments_not_the_hidden_scalars() {
        let small = frozen_across_hidden(1_000);
        let large = frozen_across_hidden(10_000);
        assert!(
            large <= small + small / 4 + 16,
            "freezing a mark across hidden history grew with it: {small} visits, then {large}"
        );
    }

    fn text_engine() -> Engine {
        Engine::new(
            "1",
            &[Container {
                id: "text".to_owned(),
                kind: ContainerKind::Text,
            }],
        )
        .expect("engine opens")
    }

    fn one(id: &str, dependencies: &[&str], operation: Operation) -> Group {
        let (actor, counter) = id.split_once(':').expect("group id");
        Group {
            lineage: [0; 32],
            id: id.to_owned(),
            actor_id: actor.to_owned(),
            counter: counter.to_owned(),
            epoch: "1".to_owned(),
            dependency_group_ids: dependencies.iter().map(|id| (*id).to_owned()).collect(),
            context_root: None,
            witness: crate::witness::Witness::default(),
            operations: vec![operation],
        }
    }

    fn insert(id: &str, after: Option<&str>, text: &str) -> Operation {
        Operation::TextInsert {
            id: id.to_owned(),
            container_id: "text".to_owned(),
            after_scalar_id: after.map(str::to_owned),
            text: text.to_owned(),
        }
    }

    fn mark(id: &str, scalars: Vec<String>, key: &str, expand: (bool, bool)) -> Operation {
        let affinity = |expand| {
            if expand {
                crate::protocol::MarkBoundaryAffinity::Expand
            } else {
                crate::protocol::MarkBoundaryAffinity::Fixed
            }
        };
        Operation::TextMarkAssign {
            id: id.to_owned(),
            container_id: "text".to_owned(),
            scalar_ids: scalars,
            key: key.to_owned(),
            value: crate::protocol::CanonicalValue::String {
                value: id.to_owned(),
            },
            affinity: Some(crate::protocol::TextMarkAffinity {
                start: affinity(expand.0),
                end: affinity(expand.1),
            }),
        }
    }

    fn state(engine: &Engine) -> &super::TextState {
        match &engine.slots.get("text").expect("text slot").out {
            KindState::Text(state) => state,
            _ => panic!("text state"),
        }
    }

    /// Each visible scalar's character and the mark operations rendered on it.
    fn rendered(engine: &Engine) -> Vec<(char, Vec<String>)> {
        state(engine)
            .marked(0)
            .map(|scalar| {
                let marks = scalar
                    .marks
                    .iter()
                    .map(|mark| mark.operation_id.clone())
                    .collect();
                (scalar.value, marks)
            })
            .collect()
    }

    /// Ten base scalars `0`..`9`, fixed-window marks over drawn ranges on their own keys, then one
    /// late scalar after every base scalar, written after the marks and so covered by windows
    /// alone: every read of the text agrees with the windows the marks name, from every start.
    #[test]
    fn late_scalars_render_exactly_the_windows_over_them() {
        let mut engine = text_engine();
        engine
            .deliver(&one("a:1", &[], insert("a:1:0", None, "0123456789")))
            .expect("base delivers");
        let base = |at: usize| format!("a:1:0/{at}");
        let windows = [(1, 4), (0, 9), (3, 3), (5, 8), (2, 6), (7, 9), (4, 5)];
        let mut last = "a:1".to_owned();
        for (index, (from, to)) in windows.iter().enumerate() {
            let id = format!("m:{}", index + 1);
            engine
                .deliver(&one(
                    &id,
                    &[&last],
                    mark(
                        &format!("{id}:0"),
                        (*from..=*to).map(base).collect(),
                        &format!("k{index}"),
                        (false, false),
                    ),
                ))
                .expect("mark delivers");
            last = id;
        }
        for at in 0..10 {
            let id = format!("l:{}", at + 1);
            engine
                .deliver(&one(
                    &id,
                    &[&last],
                    insert(&format!("{id}:0"), Some(&base(at)), "x"),
                ))
                .expect("late scalar delivers");
            last = id;
        }
        let whole = rendered(&engine);
        assert_eq!(whole.len(), 20);
        for (at, (value, marks)) in whole.iter().enumerate() {
            let base = at / 2;
            let expected: Vec<String> = windows
                .iter()
                .enumerate()
                .filter(|(_, (from, to))| {
                    if at % 2 == 0 {
                        (*from..=*to).contains(&base)
                    } else {
                        *from <= base && base < *to
                    }
                })
                .map(|(index, _)| format!("m:{}:0", index + 1))
                .collect();
            let mut marks = marks.clone();
            marks.sort();
            assert_eq!(marks, expected, "scalar {at} ({value})");
        }
        for start in 0..20 {
            let page = rendered_from(&engine, start);
            assert_eq!(page, whole[start..], "page from {start}");
        }
        for scalar in state(&engine).marked(0) {
            assert_eq!(
                state(&engine).marked_scalar(&scalar.scalar_id).as_ref(),
                Some(&scalar),
                "point read of {}",
                scalar.scalar_id
            );
        }
        assert_eq!(
            state(&engine).plain_string(),
            "0x1x2x3x4x5x6x7x8x9x",
            "the value reads every visible scalar in order"
        );
    }

    fn rendered_from(engine: &Engine, start: usize) -> Vec<(char, Vec<String>)> {
        state(engine)
            .marked(start)
            .map(|scalar| {
                let marks = scalar
                    .marks
                    .iter()
                    .map(|mark| mark.operation_id.clone())
                    .collect();
                (scalar.value, marks)
            })
            .collect()
    }

    /// An expanding window ends before the scalar after its last one: a late scalar inserted
    /// after that neighbour is outside it, one inserted before it is inside, and hiding the mark's
    /// group takes its window out of every read.
    #[test]
    fn an_expanding_window_stops_at_its_neighbours_and_leaves_with_its_group() {
        let mut engine = text_engine();
        engine
            .deliver(&one("a:1", &[], insert("a:1:0", None, "ABCD")))
            .expect("base delivers");
        engine
            .deliver(&one(
                "m:1",
                &["a:1"],
                mark(
                    "m:1:0",
                    vec!["a:1:0/1".to_owned(), "a:1:0/2".to_owned()],
                    "k",
                    (true, true),
                ),
            ))
            .expect("mark delivers");
        engine
            .deliver(&one("l:1", &["m:1"], insert("l:1:0", Some("a:1:0/2"), "I")))
            .expect("inside delivers");
        engine
            .deliver(&one("l:2", &["l:1"], insert("l:2:0", Some("a:1:0/3"), "O")))
            .expect("outside delivers");
        let marked: String = rendered(&engine)
            .into_iter()
            .map(|(value, marks)| {
                if marks.is_empty() {
                    value.to_ascii_lowercase()
                } else {
                    value
                }
            })
            .collect();
        assert_eq!(marked, "aBCIdo");
        engine
            .deliver(&one(
                "m:2",
                &["l:2"],
                Operation::GroupVisibilityAssign {
                    id: "m:2:0".to_owned(),
                    group_id: "m:1".to_owned(),
                    visible: false,
                },
            ))
            .expect("hide delivers");
        assert!(rendered(&engine).iter().all(|(_, marks)| marks.is_empty()));
    }

    /// A mark whose named run passes a scalar its author held without naming it applies nothing,
    /// read by rank when its author saw the state as it stands.
    #[test]
    fn a_mark_skipping_a_held_scalar_applies_nothing() {
        let mut engine = text_engine();
        engine
            .deliver(&one("a:1", &[], insert("a:1:0", None, "ABC")))
            .expect("base delivers");
        engine
            .deliver(&one(
                "m:1",
                &["a:1"],
                mark(
                    "m:1:0",
                    vec!["a:1:0/0".to_owned(), "a:1:0/2".to_owned()],
                    "k",
                    (false, false),
                ),
            ))
            .expect("mark delivers");
        assert!(rendered(&engine).iter().all(|(_, marks)| marks.is_empty()));
        engine
            .deliver(&one(
                "m:2",
                &["m:1"],
                mark(
                    "m:2:0",
                    vec!["a:1:0/0".to_owned(), "a:1:0/1".to_owned()],
                    "k",
                    (false, false),
                ),
            ))
            .expect("mark delivers");
        let marked = rendered(&engine)
            .into_iter()
            .filter(|(_, marks)| !marks.is_empty())
            .count();
        assert_eq!(marked, 2);
    }

    /// A window whose every scalar is retracted is empty: the late scalar standing at the rank it
    /// would open at lies after its end and stays unmarked.
    #[test]
    fn an_emptied_window_covers_nothing_at_the_rank_it_opens() {
        let mut engine = text_engine();
        engine
            .deliver(&one("a:1", &[], insert("a:1:0", None, "ABCD")))
            .expect("base delivers");
        engine
            .deliver(&one(
                "m:1",
                &["a:1"],
                mark(
                    "m:1:0",
                    vec!["a:1:0/1".to_owned(), "a:1:0/2".to_owned()],
                    "k",
                    (false, false),
                ),
            ))
            .expect("mark delivers");
        engine
            .deliver(&one(
                "r:1",
                &["m:1"],
                Operation::TextRetract {
                    id: "r:1:0".to_owned(),
                    container_id: "text".to_owned(),
                    scalar_ids: vec!["a:1:0/1".to_owned(), "a:1:0/2".to_owned()],
                },
            ))
            .expect("retraction delivers");
        engine
            .deliver(&one("l:1", &["r:1"], insert("l:1:0", Some("a:1:0/2"), "X")))
            .expect("late scalar delivers");
        let whole = rendered(&engine);
        assert_eq!(
            whole.iter().map(|(value, _)| *value).collect::<String>(),
            "AXD"
        );
        assert!(whole.iter().all(|(_, marks)| marks.is_empty()), "{whole:?}");
        assert!(rendered_from(&engine, 1)
            .iter()
            .all(|(_, marks)| marks.is_empty()));
    }
}
