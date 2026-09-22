//! Ordered Unicode scalars, their retractions, and the marks laid over them.
//!
//! The scalars live in a linked arena rather than being rebuilt from the insertion operations on
//! every read. Integration uses the one property causality gives this order: a scalar's anchor was
//! already in its author's view, so every child outranks its parent, and a whole subtree therefore
//! outranks the element it hangs from. Placing a run is then a walk rightward from its anchor for
//! as long as priority stays above it — no subtree sizes, no tree rebalancing, and nothing at all
//! for the append that dominates real editing.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::{Arc, OnceLock},
};

use serde_json::{json, Value};

use crate::protocol::TextMarkAffinity;
use crate::{token::PositionAffinity, ScalarId};

use super::{
    MarkBoundaryAffinity, MaterializedTextMark, MaterializedTextScalar, OpRef, Operation, Priority,
};

/// Where a mark's coverage opens, in the anchors its author froze.
pub(super) enum StartBound {
    /// A fixed start sits on the scalar itself.
    At(String),
    /// An expanding start sits in the gap after the scalar its author saw before the range.
    After(Option<String>),
}

/// Where a mark's coverage closes.
pub(super) enum EndBound {
    /// A fixed end includes the scalar itself.
    Through(String),
    /// An expanding end stops before the scalar its author saw after the range.
    Before(Option<String>),
}

/// The half of mark coverage that its author fixed and no later operation can move.
pub(super) struct MarkWindow {
    pub(super) targets: HashSet<String>,
    pub(super) start: StartBound,
    pub(super) end: EndBound,
}

impl MarkWindow {
    /// Build the window from the author's own visible run and the affinities it carries.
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

#[derive(Clone)]
enum Children {
    One(Priority, usize),
    Many(BTreeMap<Priority, usize>),
}

impl Children {
    fn at_or_below(&self, priority: &Priority) -> Option<usize> {
        match self {
            Self::One(candidate, child) => (candidate <= priority).then_some(*child),
            Self::Many(children) => children
                .range(..=priority)
                .next_back()
                .map(|(_, child)| *child),
        }
    }

    fn lower_than(&self, priority: &Priority) -> Option<usize> {
        match self {
            Self::One(candidate, child) => (candidate < priority).then_some(*child),
            Self::Many(children) => children
                .range(..priority)
                .next_back()
                .map(|(_, child)| *child),
        }
    }

    fn insert(&mut self, priority: Priority, child: usize) {
        match self {
            Self::One(existing_priority, existing_child) => {
                let mut children = BTreeMap::from([(existing_priority.clone(), *existing_child)]);
                children.insert(priority, child);
                *self = Self::Many(children);
            }
            Self::Many(children) => {
                children.insert(priority, child);
            }
        }
    }
}

#[derive(Clone)]
struct ScalarNode {
    id: String,
    character: char,
    scalar_offset: u16,
    parent: Option<usize>,
    previous: Option<usize>,
    next: Option<usize>,
    continuation: Option<usize>,
    children: Option<Children>,
    priority: Priority,
    source: OpRef,
    linked: bool,
}

#[derive(Default, Clone)]
pub(super) struct TextState {
    nodes: Vec<ScalarNode>,
    index: HashMap<String, usize>,
    head: Option<usize>,
    tail: Option<usize>,
    root_children: BTreeMap<Priority, usize>,
    /// Runs whose anchor scalar does not exist. The reference reaches scalars only from the
    /// document start, so an unreachable run contributes nothing; it is kept in case its anchor
    /// arrives rather than discarded.
    parked: HashMap<String, Vec<(usize, usize, Priority)>>,
    visible_inserts: HashSet<String>,
    retracted: HashMap<String, usize>,
    retracts: HashMap<String, Vec<String>>,
    /// The retractions naming each scalar, so a concurrent author's view of it is answered by
    /// asking which of them it had seen.
    retractors: HashMap<String, Vec<OpRef>>,
    marks: BTreeMap<Priority, MarkEntry>,
    /// The rendered scalars, derived once per state: a long text is read a page at a time, and
    /// every page is the same walk until the next operation.
    rendered: OnceLock<Arc<Vec<MaterializedTextScalar>>>,
    plain: OnceLock<Arc<Vec<MaterializedTextScalar>>>,
}

impl TextState {
    fn changed(&mut self) {
        self.rendered = OnceLock::new();
        self.plain = OnceLock::new();
    }

    /// Fold one insertion into the order. This is the tier every read of the document depends on,
    /// and it is deliberately independent of visibility: a hidden group's scalars stay anchors.
    pub(super) fn insert(&mut self, op: &OpRef) {
        self.changed();
        let Operation::TextInsert {
            id,
            after_scalar_id,
            text,
            ..
        } = op.operation()
        else {
            return;
        };
        let priority = op.priority();
        let mut first = None;
        let mut last: Option<usize> = None;
        for (offset, character) in text.chars().enumerate() {
            let position = self.nodes.len();
            let scalar_id = format!("{id}/{offset}");
            self.index.insert(scalar_id.clone(), position);
            self.nodes.push(ScalarNode {
                id: scalar_id,
                character,
                scalar_offset: u16::try_from(offset)
                    .expect("validated text insertion scalar count"),
                parent: last,
                previous: last,
                next: None,
                continuation: None,
                children: None,
                priority: priority.clone(),
                source: op.clone(),
                linked: false,
            });
            if let Some(previous) = last {
                self.nodes[previous].next = Some(position);
                self.nodes[previous].continuation = Some(position);
            }
            first.get_or_insert(position);
            last = Some(position);
        }
        let (Some(first), Some(last)) = (first, last) else {
            return;
        };
        self.attach(after_scalar_id.as_deref(), first, last, &priority);
    }

    fn attach(&mut self, anchor: Option<&str>, first: usize, last: usize, priority: &Priority) {
        let parent = match anchor {
            None => None,
            Some(id) => match self.index.get(id).copied() {
                Some(node) if self.nodes[node].linked => Some(node),
                _ => {
                    let parked = self.parked.entry(id.to_owned()).or_default();
                    parked.push((first, last, priority.clone()));
                    return;
                }
            },
        };
        let before = self
            .child_at_or_below(parent, priority)
            .or_else(|| self.after_subtree(parent));
        self.insert_child(parent, priority.clone(), first);
        self.nodes[first].parent = parent;
        self.splice(first, last, before);
        self.adopt(first, last);
    }

    fn child_at_or_below(&self, parent: Option<usize>, priority: &Priority) -> Option<usize> {
        let external = match parent {
            Some(parent) => self.nodes[parent]
                .children
                .as_ref()
                .and_then(|children| children.at_or_below(priority)),
            None => self
                .root_children
                .range(..=priority)
                .next_back()
                .map(|(_, child)| *child),
        };
        let continuation = parent.and_then(|parent| {
            self.nodes[parent]
                .continuation
                .filter(|child| self.nodes[*child].priority <= *priority)
        });
        self.higher_priority_child(external, continuation)
    }

    fn lower_child(&self, parent: Option<usize>, priority: &Priority) -> Option<usize> {
        let external = match parent {
            Some(parent) => self.nodes[parent]
                .children
                .as_ref()
                .and_then(|children| children.lower_than(priority)),
            None => self
                .root_children
                .range(..priority)
                .next_back()
                .map(|(_, child)| *child),
        };
        let continuation = parent.and_then(|parent| {
            self.nodes[parent]
                .continuation
                .filter(|child| self.nodes[*child].priority < *priority)
        });
        self.higher_priority_child(external, continuation)
    }

    fn higher_priority_child(&self, left: Option<usize>, right: Option<usize>) -> Option<usize> {
        match (left, right) {
            (Some(left), Some(right)) => (self.nodes[left].priority >= self.nodes[right].priority)
                .then_some(left)
                .or(Some(right)),
            (Some(child), None) | (None, Some(child)) => Some(child),
            (None, None) => None,
        }
    }

    fn after_subtree(&self, parent: Option<usize>) -> Option<usize> {
        let parent = parent?;
        if self.nodes[parent].continuation.is_none() && self.nodes[parent].children.is_none() {
            return self.nodes[parent].next;
        }
        let ancestor = self.nodes[parent].parent;
        let priority = &self.nodes[parent].priority;
        self.lower_child(ancestor, priority)
            .or_else(|| self.after_subtree(ancestor))
    }

    fn insert_child(&mut self, parent: Option<usize>, priority: Priority, child: usize) {
        match parent {
            Some(parent) => match &mut self.nodes[parent].children {
                Some(children) => children.insert(priority, child),
                None => self.nodes[parent].children = Some(Children::One(priority, child)),
            },
            None => {
                self.root_children.insert(priority, child);
            }
        }
    }

    fn splice(&mut self, first: usize, last: usize, before: Option<usize>) {
        let previous = match before {
            Some(node) => self.nodes[node].previous,
            None => self.tail,
        };
        self.nodes[first].previous = previous;
        self.nodes[last].next = before;
        match previous {
            Some(node) => self.nodes[node].next = Some(first),
            None => self.head = Some(first),
        }
        match before {
            Some(node) => self.nodes[node].previous = Some(last),
            None => self.tail = Some(last),
        }
    }

    /// Link the freshly placed run and attach anything that was waiting on one of its scalars.
    fn adopt(&mut self, first: usize, last: usize) {
        let mut pending = Vec::new();
        let mut cursor = Some(first);
        while let Some(node) = cursor {
            self.nodes[node].linked = true;
            pending.push(self.nodes[node].id.clone());
            if node == last {
                break;
            }
            cursor = self.nodes[node].next;
        }
        while let Some(id) = pending.pop() {
            let Some(waiting) = self.parked.remove(&id) else {
                continue;
            };
            for (child_first, child_last, priority) in waiting {
                self.attach(Some(&id), child_first, child_last, &priority);
                let mut cursor = Some(child_first);
                while let Some(node) = cursor {
                    pending.push(self.nodes[node].id.clone());
                    if node == child_last {
                        break;
                    }
                    cursor = self.nodes[node].next;
                }
            }
        }
    }

    pub(super) fn add(&mut self, op: &OpRef, window: Option<Arc<MarkWindow>>) {
        self.changed();
        match op.operation() {
            Operation::TextInsert { id, .. } => {
                self.visible_inserts.insert(id.clone());
            }
            Operation::TextRetract { id, scalar_ids, .. } => {
                self.retracts.insert(id.clone(), scalar_ids.clone());
                for scalar in scalar_ids {
                    *self.retracted.entry(scalar.clone()).or_insert(0) += 1;
                    self.retractors
                        .entry(scalar.clone())
                        .or_default()
                        .push(op.clone());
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
            _ => {}
        }
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        self.changed();
        match op.operation() {
            Operation::TextInsert { id, .. } => {
                self.visible_inserts.remove(id);
            }
            Operation::TextRetract { id, .. } => {
                let Some(scalars) = self.retracts.remove(id) else {
                    return;
                };
                for scalar in &scalars {
                    if let Some(retractors) = self.retractors.get_mut(scalar) {
                        retractors.retain(|retractor| retractor.id() != id);
                    }
                    if let Some(count) = self.retracted.get_mut(scalar) {
                        *count -= 1;
                        if *count == 0 {
                            self.retracted.remove(scalar);
                        }
                    }
                }
            }
            Operation::TextMarkAssign { .. } | Operation::TextMarkRetract { .. } => {
                self.marks.remove(&op.priority());
            }
            _ => {}
        }
    }

    /// Whether `id` is a scalar this state renders.
    pub(super) fn is_visible_scalar(&self, id: &str) -> bool {
        self.index
            .get(id)
            .is_some_and(|node| self.nodes[*node].linked && self.is_shown(*node))
    }

    /// The nearest rendered scalars either side of the run `first..=last`, walking the order the
    /// run sits in whether or not the run itself renders: what an edit's neighbours are after it.
    pub(super) fn visible_neighbours(
        &self,
        first: &str,
        last: &str,
    ) -> Option<(Option<&str>, Option<&str>)> {
        let start = self.index.get(first).copied()?;
        let end = self.index.get(last).copied()?;
        if !self.nodes[start].linked || !self.nodes[end].linked {
            return None;
        }
        let mut left = self.nodes[start].previous;
        while let Some(node) = left {
            if self.is_shown(node) {
                break;
            }
            left = self.nodes[node].previous;
        }
        let mut right = self.nodes[end].next;
        while let Some(node) = right {
            if self.is_shown(node) {
                break;
            }
            right = self.nodes[node].next;
        }
        Some((
            left.map(|node| self.nodes[node].id.as_str()),
            right.map(|node| self.nodes[node].id.as_str()),
        ))
    }

    fn is_shown(&self, node: usize) -> bool {
        let scalar = &self.nodes[node];
        self.visible_inserts.contains(scalar.source.id())
            && !self.retracted.contains_key(&scalar.id)
    }

    /// The scalars an author would have seen either side of a run, which is what an expanding
    /// boundary anchors to: the nearest shown scalars in the current view, or in a `known`
    /// author's — the scalars whose insertion it had seen and whose retraction it had not.
    ///
    /// A causal closure is a union of whole subtrees of the anchor tree, and dropping whole
    /// subtrees from a depth-first order keeps the rest in order, so the author's document is
    /// this order with the unknown scalars skipped.
    pub(super) fn neighbours(
        &self,
        first: &str,
        last: &str,
        known: Option<&OpRef>,
    ) -> Option<(Option<String>, Option<String>)> {
        let start = self.index.get(first).copied()?;
        let end = self.index.get(last).copied()?;
        let shown = |node: usize| {
            let scalar = &self.nodes[node];
            match known {
                None => self.is_shown(node),
                Some(author) => {
                    author.saw(&scalar.source)
                        && !self.retractors.get(&scalar.id).is_some_and(|retractors| {
                            retractors.iter().any(|retractor| author.saw(retractor))
                        })
                }
            }
        };
        let mut before = self.nodes[start].previous;
        while let Some(node) = before {
            if shown(node) {
                break;
            }
            before = self.nodes[node].previous;
        }
        let mut after = self.nodes[end].next;
        while let Some(node) = after {
            if shown(node) {
                break;
            }
            after = self.nodes[node].next;
        }
        Some((
            before.map(|node| self.nodes[node].id.clone()),
            after.map(|node| self.nodes[node].id.clone()),
        ))
    }

    fn order(&self) -> Vec<usize> {
        let mut order = Vec::with_capacity(self.index.len());
        let mut cursor = self.head;
        while let Some(node) = cursor {
            order.push(node);
            cursor = self.nodes[node].next;
        }
        order
    }

    pub(super) fn observe(&self) -> Value {
        let order = self.order();
        let position: HashMap<&str, usize> = order
            .iter()
            .enumerate()
            .map(|(index, node)| (self.nodes[*node].id.as_str(), index))
            .collect();
        let marks: Vec<&MarkEntry> = self.marks.values().collect();
        let (opens, closes) = schedule(&marks, &position, order.len());
        let targeted = targeted(&marks);
        let mut active: BTreeMap<&str, BTreeSet<(Priority, usize)>> = BTreeMap::new();
        let mut text = String::new();
        let mut scalars = Vec::new();
        let mut rendered = Vec::new();
        for (index, node) in order.iter().enumerate() {
            update_active_marks(index, &opens, &closes, &marks, &mut active);
            if !self.is_shown(*node) {
                continue;
            }
            let scalar = &self.nodes[*node];
            text.push(scalar.character);
            scalars.push(scalar.id.as_str());
            let named = targeted
                .get(scalar.id.as_str())
                .map_or(&[][..], Vec::as_slice);
            render(scalar, &active, &marks, named, &mut rendered);
        }
        json!({ "kind": "text", "text": text, "scalars": scalars, "marks": rendered })
    }

    pub(super) fn scalars(&self) -> Arc<Vec<MaterializedTextScalar>> {
        Arc::clone(
            self.rendered
                .get_or_init(|| Arc::new(self.derive_scalars())),
        )
    }

    fn derive_scalars(&self) -> Vec<MaterializedTextScalar> {
        if self.marks.is_empty() {
            return self.derive_plain_scalars();
        }
        let order = self.order();
        let position: HashMap<&str, usize> = order
            .iter()
            .enumerate()
            .map(|(index, node)| (self.nodes[*node].id.as_str(), index))
            .collect();
        let marks: Vec<&MarkEntry> = self.marks.values().collect();
        let (opens, closes) = schedule(&marks, &position, order.len());
        let targeted = targeted(&marks);
        let mut active: BTreeMap<&str, BTreeSet<(Priority, usize)>> = BTreeMap::new();
        let mut scalars = Vec::new();
        for (index, node) in order.iter().enumerate() {
            update_active_marks(index, &opens, &closes, &marks, &mut active);
            if !self.is_shown(*node) {
                continue;
            }
            let scalar = &self.nodes[*node];
            let named = targeted
                .get(scalar.id.as_str())
                .map_or(&[][..], Vec::as_slice);
            let marks = Self::materialized_marks(scalar, &active, &marks, named);
            scalars.push(MaterializedTextScalar {
                scalar_id: scalar.id.clone(),
                production_scalar_id: scalar.source.production_id().map(|operation_id| ScalarId {
                    operation_id,
                    scalar_offset: scalar.scalar_offset,
                }),
                value: scalar.character,
                marks,
            });
        }
        scalars
    }

    fn materialized_marks(
        scalar: &ScalarNode,
        active: &BTreeMap<&str, BTreeSet<(Priority, usize)>>,
        marks: &[&MarkEntry],
        named: &[usize],
    ) -> Vec<MaterializedTextMark> {
        if active.len() + named.len() > 8 {
            return winners(scalar, active, marks, named)
                .into_iter()
                .filter_map(|(key, winner)| Self::materialized_mark(key, winner))
                .collect();
        }
        let mut resolved = Vec::with_capacity(active.len() + named.len());
        for (&key, candidates) in active {
            if let Some(winner) = candidates
                .iter()
                .rev()
                .map(|(_, entry)| marks[*entry])
                .find(|mark| covers(mark, scalar))
            {
                resolved.push((key, winner));
            }
        }
        for entry in named {
            let candidate = marks[*entry];
            if let Some((_, current)) = resolved.iter_mut().find(|(key, _)| *key == candidate.key) {
                if current.op.priority() < candidate.op.priority() {
                    *current = candidate;
                }
            } else {
                resolved.push((candidate.key.as_str(), candidate));
            }
        }
        resolved.sort_unstable_by(|(left, _), (right, _)| left.as_bytes().cmp(right.as_bytes()));
        resolved
            .into_iter()
            .filter_map(|(key, winner)| Self::materialized_mark(key, winner))
            .collect()
    }

    fn materialized_mark(key: &str, winner: &MarkEntry) -> Option<MaterializedTextMark> {
        let Operation::TextMarkAssign { value, .. } = winner.op.operation() else {
            return None;
        };
        Some(MaterializedTextMark {
            key: key.to_owned(),
            operation_id: winner.op.id().to_owned(),
            production_operation_id: winner.op.production_id(),
            value: value.clone(),
        })
    }

    pub(super) fn plain_scalars(&self) -> Arc<Vec<MaterializedTextScalar>> {
        Arc::clone(
            self.plain
                .get_or_init(|| Arc::new(self.derive_plain_scalars())),
        )
    }

    fn derive_plain_scalars(&self) -> Vec<MaterializedTextScalar> {
        let mut scalars = Vec::new();
        let mut cursor = self.head;
        while let Some(node) = cursor {
            let scalar = &self.nodes[node];
            cursor = scalar.next;
            if !self.is_shown(node) {
                continue;
            }
            scalars.push(MaterializedTextScalar {
                scalar_id: scalar.id.clone(),
                production_scalar_id: scalar.source.production_id().map(|operation_id| ScalarId {
                    operation_id,
                    scalar_offset: scalar.scalar_offset,
                }),
                value: scalar.character,
                marks: Vec::new(),
            });
        }
        scalars
    }

    pub(super) fn position_index(&self, anchor: &str, affinity: PositionAffinity) -> Option<usize> {
        let order = self.order();
        let position = order
            .iter()
            .position(|node| self.nodes[*node].id == anchor)?;
        let visible_before = order[..position]
            .iter()
            .filter(|node| self.is_shown(**node))
            .count();
        Some(
            visible_before
                + usize::from(affinity == PositionAffinity::Left && self.is_shown(order[position])),
        )
    }
}

/// The winning mark per key at one scalar.
///
/// A mark reaches a scalar two ways, and both have to be weighed together: its boundary window,
/// which the sweep tracks, and the explicit range its author named, which holds even where the
/// window does not reach.
fn render(
    scalar: &ScalarNode,
    active: &BTreeMap<&str, BTreeSet<(Priority, usize)>>,
    marks: &[&MarkEntry],
    named: &[usize],
    into: &mut Vec<Value>,
) {
    for (key, winner) in winners(scalar, active, marks, named) {
        if let Operation::TextMarkAssign { value, .. } = winner.op.operation() {
            into.push(json!({ "item": scalar.id, "key": key, "value": value }));
        }
    }
}

fn winners<'a>(
    scalar: &ScalarNode,
    active: &BTreeMap<&'a str, BTreeSet<(Priority, usize)>>,
    marks: &[&'a MarkEntry],
    named: &[usize],
) -> BTreeMap<&'a str, &'a MarkEntry> {
    let mut winners = BTreeMap::new();
    for (&key, candidates) in active {
        if let Some(winner) = candidates
            .iter()
            .rev()
            .map(|(_, entry)| marks[*entry])
            .find(|mark| covers(mark, scalar))
        {
            winners.insert(key, winner);
        }
    }
    for entry in named {
        let mark = marks[*entry];
        let beaten = winners
            .get(mark.key.as_str())
            .is_none_or(|current| current.op.priority() < mark.op.priority());
        if beaten {
            winners.insert(mark.key.as_str(), mark);
        }
    }
    winners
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

/// Which marks name each scalar outright, indexed once rather than searched per scalar.
fn targeted<'a>(marks: &[&'a MarkEntry]) -> HashMap<&'a str, Vec<usize>> {
    let mut result: HashMap<&str, Vec<usize>> = HashMap::new();
    for (entry, mark) in marks.iter().enumerate() {
        for target in &mark.window.targets {
            result.entry(target.as_str()).or_default().push(entry);
        }
    }
    result
}

/// Turn each frozen window into the index it opens at and the index it closes at.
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

fn covers(mark: &MarkEntry, scalar: &ScalarNode) -> bool {
    if mark.window.targets.contains(&scalar.id) {
        return true;
    }
    !knows(&mark.op, scalar)
}

fn knows(mark: &OpRef, scalar: &ScalarNode) -> bool {
    mark.saw(&scalar.source)
}
