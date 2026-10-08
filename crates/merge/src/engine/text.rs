use crate::hash::HashSet;
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

use imbl::{OrdMap as PersistentOrdMap, Vector as PersistentVector};

use crate::hash::{PersistentMap, PersistentSet};
#[cfg(feature = "testkit")]
use serde_json::{json, Value};

use crate::protocol::TextMarkAffinity;
use crate::{token::PositionAffinity, ScalarId};

use super::{
    text_cursor::{TextCursor, TextCursorSource},
    text_keys::VisibleKeys,
    text_mark_index::{MarkIndex, Winners},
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

    /// The window an image froze for `operation`, a mark; `None` for one that covers nothing.
    pub(super) fn installed(
        operation: &crate::protocol::Operation,
        window: crate::image::Window,
    ) -> Option<Self> {
        use crate::image::{Bound, Window};
        let (crate::protocol::Operation::TextMarkAssign { scalar_ids, .. }
        | crate::protocol::Operation::TextMarkRetract { scalar_ids, .. }) = operation
        else {
            return None;
        };
        let first = scalar_ids.first().map_or("", String::as_str);
        match window {
            Window::Skip => None,
            Window::Named => Some(Self::named(scalar_ids, first)),
            Window::Span { start, end } => Some(Self {
                targets: scalar_ids.iter().cloned().collect(),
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

    /// The chunks written since the last recorded projection that still show a scalar, each with
    /// its rank and visible count, and the labels a projection must drop: taken out, or left
    /// showing nothing. `None` when every chunk must be taken as written: a mark or an order
    /// rebuild changed what any of them renders.
    pub(super) fn projection_changes(&self) -> Option<super::TextProjectionChanges> {
        if !self.chunked {
            return None;
        }
        let mut changes = super::TextProjectionChanges::default();
        for &label in self.order.written() {
            match self.order.chunk(label) {
                Some((rank, count)) if count > 0 => changes.written.push((label, rank, count)),
                _ => changes.dropped.push(label),
            }
        }
        changes.dropped.extend(
            self.order
                .dropped()
                .iter()
                .filter(|label| !self.order.written().contains(*label)),
        );
        changes.dropped.sort_unstable();
        Some(changes)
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
            Arc::clone(&insert),
            TextInsert {
                characters,
                anchor: anchor.clone(),
                priority: priority.clone(),
                source: op.clone(),
                depth,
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
        self.changed();
        let last = u16::try_from(self.inserts[&insert].characters.len() - 1)
            .expect("validated text insertion scalar count");
        let first = ScalarKey {
            insert: Arc::clone(&insert),
            offset: 0,
        };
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

    /// Records the chunks a mark's window spans as written: the scalars it can render on are
    /// those it names and those between its ends, so only those chunks render anew.
    fn touch(&mut self, window: &MarkWindow, placement: Option<&(Point, Point)>) {
        let end = |point: &Point| match point {
            Point::At(key, _) => Some(key.clone()),
            Point::First | Point::Last => None,
        };
        if let Some((start, last)) = placement {
            self.order.touch(end(start).as_ref(), end(last).as_ref());
        }
        for target in window.targets.iter().filter_map(|id| ScalarKey::decode(id)) {
            self.order.touch(Some(&target), Some(&target));
        }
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

    pub(super) fn add(&mut self, op: &OpRef, window: Option<Arc<MarkWindow>>) {
        match op.operation() {
            Operation::TextInsert { id, .. } => {
                self.visible_inserts.insert(id.clone());
                self.order
                    .refresh_insert(id, &self.visible_inserts, &self.retracted);
            }
            Operation::TextRetract { id, scalar_ids, .. } => {
                let keys: Arc<[ScalarKey]> = scalar_ids
                    .iter()
                    .filter_map(|id| self.key(id))
                    .collect::<Vec<_>>()
                    .into();
                if self
                    .retracts
                    .insert(id.clone(), Arc::clone(&keys))
                    .is_some()
                {
                    return;
                }
                for key in keys.iter() {
                    *self.retracted.entry(key.clone()).or_insert(0) += 1;
                }
                self.settle(&keys);
            }
            Operation::TextMarkAssign { key, .. } | Operation::TextMarkRetract { key, .. } => {
                let Some(window) = window else { return };
                let placement = self.placement(&window);
                self.touch(&window, placement.as_ref());
                self.marks.add(op, key, &window, placement, &self.order);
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

    pub(super) fn shown(&self, key: &ScalarKey) -> bool {
        self.visible_inserts.contains(key.insert.as_ref()) && !self.retracted.contains_key(key)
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
                    (true, true) => (from.offset.checked_add(1)?, segment.last),
                    (true, false) => (segment.first, from.offset.checked_sub(1)?),
                    (false, _) => (segment.first, segment.last),
                };
                let key = |offset| ScalarKey {
                    insert: Arc::clone(&segment.insert),
                    offset,
                };
                let held = |offset: &u16| self.held(&key(*offset), Some(author));
                if forward {
                    (low..=high).find(held)
                } else {
                    (low..=high).rev().find(held)
                }
                .map(|offset| key(offset).encode())
            })
        };
        Some((nearest(&first, false), nearest(&last, true)))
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

    pub(super) fn observed(&self) -> super::Observed {
        let scalars = self.scalars();
        super::Observed::Text(super::ObservedText {
            text: scalars.iter().map(|scalar| scalar.value).collect(),
            marks: scalars
                .iter()
                .enumerate()
                .flat_map(|(at, scalar)| {
                    scalar.marks.iter().map(move |mark| super::ObservedMark {
                        at,
                        key: mark.key.clone(),
                        value: mark.value.clone(),
                    })
                })
                .collect(),
        })
    }

    #[cfg(feature = "testkit")]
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
                    json!({ "item": scalar.scalar_id.as_str(), "key": mark.key, "value": mark.value.observe() })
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
            production_scalar_id: ScalarId {
                operation_id: insert.source.production_id(),
                scalar_offset: key.offset,
            },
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
            production_scalar_id: ScalarId {
                operation_id: insert.source.production_id(),
                scalar_offset: first,
            },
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
