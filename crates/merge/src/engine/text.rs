use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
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
    text_order::{TextOrder, TextOrderPosition},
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

#[derive(Clone)]
pub(super) struct MarkEntry {
    pub(super) op: OpRef,
    pub(super) key: String,
    pub(super) window: Arc<MarkWindow>,
}

#[derive(Clone, Eq, PartialEq, Hash)]
pub(super) struct ScalarKey {
    pub(super) insert: Arc<str>,
    pub(super) offset: u16,
}

impl ScalarKey {
    fn decode(value: &str) -> Option<Self> {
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

#[derive(Clone)]
struct TextInsert {
    characters: Arc<[char]>,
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
pub(super) struct TextState {
    inserts: PersistentMap<Arc<str>, TextInsert>,
    root_children: Children,
    children: PersistentMap<Arc<str>, AnchoredChildren>,
    linked: PersistentSet<Arc<str>>,
    parked: PersistentMap<ScalarKey, PersistentVector<Arc<str>>>,
    visible_inserts: PersistentSet<String>,
    retracted: PersistentMap<ScalarKey, usize>,
    retracts: PersistentMap<String, Arc<[ScalarKey]>>,
    retractors: PersistentMap<ScalarKey, PersistentVector<OpRef>>,
    marks: PersistentOrdMap<Priority, MarkEntry>,
    order: TextOrder,
    rendered: OnceLock<Arc<Vec<MaterializedTextScalar>>>,
    plain: OnceLock<Arc<Vec<MaterializedTextScalar>>>,
}

impl TextState {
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
        let characters: Arc<[char]> = text.chars().collect::<Vec<_>>().into();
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
            } else {
                let predecessor = self.predecessor(&first);
                let _ = self.order.insert_after(
                    predecessor.as_ref(),
                    TextSegment {
                        depth: self.inserts[&insert].depth,
                        insert,
                        first: 0,
                        last,
                    },
                    &self.visible_inserts,
                    &self.retracted,
                );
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
                    self.retractors
                        .entry(key.clone())
                        .or_default()
                        .push_back(op.clone());
                }
                self.retracts.insert(id.clone(), keys.into());
                let inserts = self.retracts[id]
                    .iter()
                    .map(|key| Arc::clone(&key.insert))
                    .collect::<HashSet<_>>();
                for insert in inserts {
                    self.order
                        .refresh_insert(&insert, &self.visible_inserts, &self.retracted);
                }
            }
            Operation::TextMarkAssign { key, .. } | Operation::TextMarkRetract { key, .. } => {
                let Some(window) = window else { return };
                self.marks.insert(
                    op.priority(),
                    MarkEntry {
                        op: op.clone(),
                        key: key.clone(),
                        window,
                    },
                );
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
                let inserts = keys
                    .iter()
                    .map(|key| Arc::clone(&key.insert))
                    .collect::<HashSet<_>>();
                for key in keys.iter() {
                    if let Some(retractors) = self.retractors.get_mut(key) {
                        retractors.retain(|retractor| retractor.id() != id);
                    }
                    if let Some(count) = self.retracted.get_mut(key) {
                        *count -= 1;
                        if *count == 0 {
                            self.retracted.remove(key);
                        }
                    }
                }
                for insert in inserts {
                    self.order
                        .refresh_insert(&insert, &self.visible_inserts, &self.retracted);
                }
            }
            Operation::TextMarkAssign { .. } | Operation::TextMarkRetract { .. } => {
                self.marks.remove(&op.priority());
            }
            _ => return,
        }
        self.changed();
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

    pub(super) fn insert_visible(&self, insert: &str) -> bool {
        self.linked.contains(insert) && self.visible_inserts.contains(insert)
    }

    pub(super) fn retractions_empty(&self) -> bool {
        self.retracted.is_empty()
    }

    fn first(&self) -> Option<ScalarKey> {
        self.root_children.get_max().map(|(_, insert)| ScalarKey {
            insert: Arc::clone(insert),
            offset: 0,
        })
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

    fn child(&self, parent: Option<&ScalarKey>, bound: ChildBound<'_>) -> Option<ScalarKey> {
        let external = self.external(parent).and_then(|children| match bound {
            ChildBound::Highest => children.get_max().map(|(key, value)| (key, value)),
            ChildBound::Lower(priority) => children.range(..priority).next_back(),
            ChildBound::Higher(priority) => children
                .range((
                    std::ops::Bound::Excluded(priority),
                    std::ops::Bound::Unbounded,
                ))
                .next(),
        });
        let continuation = parent.and_then(|parent| {
            self.continuation(parent).and_then(|key| {
                let priority = &self.inserts[&key.insert].priority;
                let within = match bound {
                    ChildBound::Highest => true,
                    ChildBound::Lower(bound) => priority < bound,
                    ChildBound::Higher(bound) => priority > bound,
                };
                within.then_some((priority, key))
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
                let left_wins = match bound {
                    ChildBound::Higher(_) => left_priority <= right_priority,
                    ChildBound::Highest | ChildBound::Lower(_) => left_priority >= right_priority,
                };
                Some(if left_wins { left } else { right })
            }
            (Some((_, key)), None) | (None, Some((_, key))) => Some(key),
            (None, None) => None,
        }
    }

    fn successor(&self, key: &ScalarKey) -> Option<ScalarKey> {
        if let Some(child) = self.child(Some(key), ChildBound::Highest) {
            return Some(child);
        }
        let mut current = key.clone();
        loop {
            let priority = &self.inserts[&current.insert].priority;
            let parent = self.parent(&current);
            if let Some(sibling) = self.child(parent.as_ref(), ChildBound::Lower(priority)) {
                return Some(sibling);
            }
            current = parent?;
        }
    }

    fn predecessor(&self, key: &ScalarKey) -> Option<ScalarKey> {
        let priority = &self.inserts[&key.insert].priority;
        let parent = self.parent(key);
        if let Some(sibling) = self.child(parent.as_ref(), ChildBound::Higher(priority)) {
            return self.order.subtree_last(&sibling);
        }
        parent
    }

    fn order(&self) -> Vec<ScalarKey> {
        let mut order = Vec::new();
        let mut cursor = self.first();
        while let Some(key) = cursor {
            cursor = self.successor(&key);
            order.push(key);
        }
        order
    }

    fn character(&self, key: &ScalarKey) -> char {
        self.inserts[&key.insert].characters[usize::from(key.offset)]
    }

    pub(super) fn renders_scalar(&self, id: &str) -> bool {
        self.key(id).is_some_and(|key| self.shown(&key))
    }

    pub(super) fn visible_neighbours(
        &self,
        first: &str,
        last: &str,
    ) -> Option<(Option<String>, Option<String>)> {
        let first = self.key(first)?;
        let last = self.key(last)?;
        let left = self
            .order
            .visible_before(&first, &self.visible_inserts, &self.retracted)?;
        let right = self
            .order
            .visible_before(&last, &self.visible_inserts, &self.retracted)?
            + usize::from(self.shown(&last));
        let left = left
            .checked_sub(1)
            .and_then(|index| self.order.scalar(index, &self.retracted));
        let right = self.order.scalar(right, &self.retracted);
        Some((left.map(|key| key.encode()), right.map(|key| key.encode())))
    }

    pub(super) fn neighbours(
        &self,
        first: &str,
        last: &str,
        known: Option<&OpRef>,
    ) -> Option<(Option<String>, Option<String>)> {
        let visible = |key: &ScalarKey| match known {
            None => self.shown(key),
            Some(author) => {
                let insert = &self.inserts[&key.insert];
                author.saw(&insert.source)
                    && !self.retractors.get(key).is_some_and(|retractors| {
                        retractors.iter().any(|retractor| author.saw(retractor))
                    })
            }
        };
        let mut left = self.predecessor(&self.key(first)?);
        while left.as_ref().is_some_and(|key| !visible(key)) {
            left = self.predecessor(left.as_ref()?);
        }
        let mut right = self.successor(&self.key(last)?);
        while right.as_ref().is_some_and(|key| !visible(key)) {
            right = self.successor(right.as_ref()?);
        }
        Some((left.map(|key| key.encode()), right.map(|key| key.encode())))
    }

    pub(super) fn segments(&self) -> Vec<TextSegment> {
        self.order.segments()
    }

    fn rebuild_order(&mut self) {
        let segments = self.causal_segments();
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
        let source = if self.marks.is_empty() {
            TextCursorSource::Runs {
                position: self.order.position(start),
                current: None,
                offset: 0,
            }
        } else {
            TextCursorSource::Rendered {
                scalars: self.scalars(),
                offset: start,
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

    pub(super) fn scalars(&self) -> Arc<Vec<MaterializedTextScalar>> {
        Arc::clone(
            self.rendered
                .get_or_init(|| Arc::new(self.derive_scalars(true))),
        )
    }

    pub(super) fn plain_scalars(&self) -> Arc<Vec<MaterializedTextScalar>> {
        Arc::clone(
            self.plain
                .get_or_init(|| Arc::new(self.derive_scalars(false))),
        )
    }

    fn derive_scalars(&self, marked: bool) -> Vec<MaterializedTextScalar> {
        let mut out = Vec::new();
        if !marked || self.marks.is_empty() {
            for segment in self.segments() {
                if !self.insert_visible(&segment.insert) {
                    continue;
                }
                for offset in segment.first..=segment.last {
                    let key = ScalarKey {
                        insert: Arc::clone(&segment.insert),
                        offset,
                    };
                    if self.shown(&key) {
                        out.push(self.materialized_plain(&key));
                    }
                }
            }
            return out;
        }
        let order = self.order();
        let identities = order.iter().map(ScalarKey::encode).collect::<Vec<_>>();
        let position = identities
            .iter()
            .enumerate()
            .map(|(index, id)| (id.as_str(), index))
            .collect::<HashMap<_, _>>();
        let marks = self.marks.values().collect::<Vec<_>>();
        let (opens, closes) = schedule(&marks, &position, order.len());
        let targeted = targeted(&marks);
        let mut active: BTreeMap<&str, BTreeSet<(Priority, usize)>> = BTreeMap::new();
        for (index, key) in order.iter().enumerate() {
            update_active_marks(index, &opens, &closes, &marks, &mut active);
            if !self.shown(key) {
                continue;
            }
            let insert = &self.inserts[&key.insert];
            let id = &identities[index];
            let named = targeted.get(id.as_str()).map_or(&[][..], Vec::as_slice);
            let marks = materialized_marks(&insert.source, &active, &marks, named);
            out.push(MaterializedTextScalar {
                scalar_id: id.clone(),
                production_scalar_id: insert.source.production_id().map(|operation_id| ScalarId {
                    operation_id,
                    scalar_offset: key.offset,
                }),
                value: self.character(key),
                marks,
            });
        }
        out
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
            text: insert.characters[usize::from(first)..=usize::from(last)]
                .iter()
                .collect(),
            marks: Vec::new(),
        }
    }

    pub(super) fn position_index(&self, anchor: &str, affinity: PositionAffinity) -> Option<usize> {
        let anchor = self.key(anchor)?;
        let visible = self
            .order
            .visible_before(&anchor, &self.visible_inserts, &self.retracted)?;
        Some(visible + usize::from(affinity == PositionAffinity::Left && self.shown(&anchor)))
    }

    pub(super) fn length(&self) -> usize {
        self.order.length()
    }

    pub(super) fn scalar_at(&self, index: usize) -> Option<MaterializedTextScalar> {
        let key = self.order.scalar(index, &self.retracted)?;
        Some(self.materialized_plain(&key))
    }

    pub(super) fn scalar(&self, id: &str) -> Option<MaterializedTextScalar> {
        let key = self.key(id)?;
        self.shown(&key).then(|| self.materialized_plain(&key))
    }
}

#[derive(Clone, Copy)]
enum ChildBound<'a> {
    Highest,
    Lower(&'a Priority),
    Higher(&'a Priority),
}

fn targeted<'a>(marks: &[&'a MarkEntry]) -> HashMap<&'a str, Vec<usize>> {
    let mut result: HashMap<&str, Vec<usize>> = HashMap::new();
    for (entry, mark) in marks.iter().enumerate() {
        for target in &mark.window.targets {
            result.entry(target.as_str()).or_default().push(entry);
        }
    }
    result
}

fn schedule(
    marks: &[&MarkEntry],
    position: &HashMap<&str, usize>,
    length: usize,
) -> (Vec<Vec<usize>>, Vec<Vec<usize>>) {
    let mut opens = vec![Vec::new(); length + 1];
    let mut closes = vec![Vec::new(); length + 1];
    for (entry, mark) in marks.iter().enumerate() {
        let start = match &mark.window.start {
            StartBound::At(id) => position.get(id.as_str()).copied(),
            StartBound::After(None) => Some(0),
            StartBound::After(Some(id)) => position.get(id.as_str()).map(|index| index + 1),
        };
        let end = match &mark.window.end {
            EndBound::Through(id) => position.get(id.as_str()).map(|index| index + 1),
            EndBound::Before(None) => Some(length),
            EndBound::Before(Some(id)) => position.get(id.as_str()).copied(),
        };
        let (Some(start), Some(end)) = (start, end) else {
            continue;
        };
        if start >= end || start > length {
            continue;
        }
        opens[start].push(entry);
        if end < length {
            closes[end].push(entry);
        }
    }
    (opens, closes)
}

fn update_active_marks<'a>(
    index: usize,
    opens: &[Vec<usize>],
    closes: &[Vec<usize>],
    marks: &[&'a MarkEntry],
    active: &mut BTreeMap<&'a str, BTreeSet<(Priority, usize)>>,
) {
    for entry in &opens[index] {
        let mark = marks[*entry];
        active
            .entry(mark.key.as_str())
            .or_default()
            .insert((mark.op.priority(), *entry));
    }
    for entry in &closes[index] {
        let mark = marks[*entry];
        if let Some(set) = active.get_mut(mark.key.as_str()) {
            set.remove(&(mark.op.priority(), *entry));
            if set.is_empty() {
                active.remove(mark.key.as_str());
            }
        }
    }
}

fn materialized_marks(
    source: &OpRef,
    active: &BTreeMap<&str, BTreeSet<(Priority, usize)>>,
    marks: &[&MarkEntry],
    named: &[usize],
) -> Vec<MaterializedTextMark> {
    let mut winners = BTreeMap::new();
    for (&key, candidates) in active {
        if let Some(winner) = candidates
            .iter()
            .rev()
            .map(|(_, entry)| marks[*entry])
            .find(|mark| !mark.op.saw(source))
        {
            winners.insert(key, winner);
        }
    }
    for entry in named {
        let mark = marks[*entry];
        if winners
            .get(mark.key.as_str())
            .is_none_or(|current: &&MarkEntry| current.op.priority() < mark.op.priority())
        {
            winners.insert(mark.key.as_str(), mark);
        }
    }
    winners
        .into_iter()
        .filter_map(|(key, winner)| {
            let Operation::TextMarkAssign { value, .. } = winner.op.operation() else {
                return None;
            };
            Some(MaterializedTextMark {
                key: key.to_owned(),
                operation_id: winner.op.id().to_owned(),
                production_operation_id: winner.op.production_id(),
                value: value.clone(),
            })
        })
        .collect()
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
                id: id.clone(),
                actor_id: "actor".to_owned(),
                counter: counter.to_string(),
                epoch: "1".to_owned(),
                dependency_group_ids: previous.iter().cloned().collect(),
                context_root: None,
                context: Vec::new(),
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
        assert_eq!(
            state
                .inserts
                .values()
                .map(|insert| insert.characters.len() * size_of::<char>())
                .sum::<usize>(),
            16 * 1024
        );
        assert!(state
            .inserts
            .iter()
            .all(|(id, insert)| Arc::ptr_eq(&insert.characters, &fork.inserts[id].characters)));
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
}
