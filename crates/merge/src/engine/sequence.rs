//! The ordered element container.
//!
//! An element's identity and its placement are separate. `SequenceMove` authors a new placement
//! for an element that already exists, so one element has as many placements as it has been moved
//! and renders at exactly one of them — the highest priority. The order is the depth-first walk of
//! the anchor forest those placements form, taking siblings in descending priority, so an insert at
//! an occupied gap precedes the element that already held it.
//!
//! Every reachable placement sits in the shared [`Order`], visible or not, at its place in that
//! walk. An arriving placement goes after its anchor, or after the subtree of the last sibling that
//! outranks it. A placement whose anchor is not in the walk is stranded, as the walk strands it,
//! and joins when that anchor does; a placement taken back takes its subtree out with it and
//! strands the rest of that subtree under their anchors, so a placement brought back restores it.

use crate::hash::HashSet;

use imbl::{OrdMap as PersistentOrdMap, Vector as PersistentVector};

use crate::hash::PersistentMap;
#[cfg(feature = "testkit")]
use serde_json::{json, Value};

use super::order::{Chunk, Item, Order};
use super::{MaterializedSequenceEntry, OpRef, Operation, Priority};
use crate::OperationId;

type Siblings = PersistentVector<(Priority, OperationId)>;

/// One placement in the walk, weighted by whether its element renders there.
#[derive(Clone)]
struct Slot {
    placement: OperationId,
    depth: usize,
    visible: bool,
}

impl Item for Slot {
    fn weight(&self) -> usize {
        usize::from(self.visible)
    }

    fn depth(&self) -> usize {
        self.depth
    }
}

#[derive(Clone, Default)]
struct Element {
    inserts: PersistentOrdMap<Priority, OperationId>,
    placements: PersistentOrdMap<Priority, OperationId>,
    retractions: usize,
    /// The placement it renders at now.
    shown: Option<OperationId>,
}

impl Element {
    /// The insert supplying the element's value: the last, as the walk reads them.
    fn insert(&self) -> Option<&OperationId> {
        self.inserts.get_max().map(|(_, insert)| insert)
    }
}

/// Every placement, insert, and retraction the container holds, keyed by the priority that both
/// orders siblings and identifies the operation for retraction.
#[derive(Default, Clone)]
pub(super) struct SequenceState {
    placements: PersistentMap<OperationId, OpRef>,
    elements: PersistentMap<OperationId, Element>,
    /// Each placed anchor's placed placements, in descending priority.
    children: PersistentMap<Option<OperationId>, Siblings>,
    order: Order<Slot>,
    locations: PersistentMap<OperationId, u128>,
    /// Placements waiting for an anchor that is not in the walk.
    stranded: PersistentMap<OperationId, PersistentVector<OperationId>>,
    /// The inserts of the rendered elements.
    visible: crate::hash::PersistentSet<OperationId>,
    /// Inserts whose element's rendering flipped since activation last asked.
    moved: HashSet<OperationId>,
}

impl SequenceState {
    pub(super) fn add(&mut self, op: &OpRef) {
        match op.operation() {
            Operation::SequenceInsert {
                after_position_id, ..
            }
            | Operation::SequenceMove {
                after_position_id, ..
            } => {
                let placement = op.id();
                let Some(element) = op.operation().element() else {
                    return;
                };
                self.placements.insert(placement, op.clone());
                let held = self.elements.entry(element).or_default();
                held.placements.insert(op.priority(), placement);
                if matches!(op.operation(), Operation::SequenceInsert { .. }) {
                    held.inserts.insert(op.priority(), placement);
                }
                match *after_position_id {
                    Some(anchor) if !self.locations.contains_key(&anchor) => {
                        self.stranded
                            .entry(anchor)
                            .or_default()
                            .push_back(placement);
                        self.render(&element);
                    }
                    _ => self.arrive(placement),
                }
            }
            Operation::SequenceRetract { element_id, .. } => {
                let element = *element_id;
                self.elements.entry(element).or_default().retractions += 1;
                self.render(&element);
            }
            _ => {}
        }
    }

    pub(super) fn remove(&mut self, op: &OpRef) {
        match op.operation() {
            Operation::SequenceInsert {
                after_position_id, ..
            }
            | Operation::SequenceMove {
                after_position_id, ..
            } => {
                let placement = op.id();
                let Some(element) = op.operation().element() else {
                    return;
                };
                if self.placements.remove(&placement).is_none() {
                    return;
                }
                if let Some(held) = self.elements.get_mut(&element) {
                    held.placements.remove(&op.priority());
                    held.inserts.remove(&op.priority());
                }
                if self.locations.contains_key(&placement) {
                    if let Some(siblings) = self.children.get_mut(after_position_id) {
                        siblings.retain(|(_, sibling)| *sibling != placement);
                    }
                    for touched in self.cut(placement) {
                        self.render(&touched);
                    }
                } else if let Some(anchor) = after_position_id {
                    if let Some(waiting) = self.stranded.get_mut(anchor) {
                        waiting.retain(|held| *held != placement);
                    }
                }
                self.render(&element);
            }
            Operation::SequenceRetract { element_id, .. } => {
                let element = *element_id;
                if let Some(held) = self.elements.get_mut(&element) {
                    held.retractions = held.retractions.saturating_sub(1);
                }
                self.render(&element);
            }
            _ => {}
        }
    }

    /// Put a placement into the walk, then everything that was waiting for it, breadth first so a
    /// long chain of anchors never deepens the call stack.
    fn arrive(&mut self, placement: OperationId) {
        let mut pending = std::collections::VecDeque::from([placement]);
        let mut touched = Vec::new();
        while let Some(placement) = pending.pop_front() {
            let Some(op) = self.placements.get(&placement).cloned() else {
                continue;
            };
            let (Operation::SequenceInsert {
                after_position_id, ..
            }
            | Operation::SequenceMove {
                after_position_id, ..
            }) = op.operation()
            else {
                continue;
            };
            self.place(*after_position_id, placement, op.priority());
            touched.extend(op.operation().element());
            if let Some(waiting) = self.stranded.remove(&placement) {
                pending.extend(waiting);
            }
        }
        for element in &touched {
            self.render(element);
        }
    }

    fn place(&mut self, anchor: Option<OperationId>, placement: OperationId, priority: Priority) {
        let siblings = self.children.get(&anchor).cloned().unwrap_or_default();
        let at = siblings
            .binary_search_by(|(held, _)| priority.cmp(held))
            .unwrap_or_else(|at| at);
        let depth = anchor
            .as_ref()
            .and_then(|anchor| self.slot(*anchor))
            .map_or(0, |slot| slot.depth + 1);
        let predecessor = if at == 0 {
            anchor.and_then(|anchor| self.locate(anchor))
        } else {
            self.subtree_end(siblings[at - 1].1)
        };
        self.insert_after(
            predecessor,
            Slot {
                placement,
                depth,
                visible: false,
            },
        );
        self.children
            .entry(anchor)
            .or_default()
            .insert(at, (priority, placement));
    }

    /// Take `placement`'s subtree out of the walk, stranding each placement below it under its
    /// anchor, and answer the elements whose placements left.
    fn cut(&mut self, placement: OperationId) -> Vec<OperationId> {
        let (Some(from), Some(to)) = (self.locate(placement), self.subtree_end(placement)) else {
            return Vec::new();
        };
        let Self {
            order, locations, ..
        } = self;
        let removed = order.cut(from, to, &mut |chunk: &Chunk<Slot>| {
            Self::index(locations, chunk);
        });
        let mut touched = Vec::with_capacity(removed.len());
        for (at, slot) in removed.iter().enumerate() {
            self.locations.remove(&slot.placement);
            self.children.remove(&Some(slot.placement));
            let Some(op) = self.placements.get(&slot.placement) else {
                continue;
            };
            let (Operation::SequenceInsert {
                after_position_id, ..
            }
            | Operation::SequenceMove {
                after_position_id, ..
            }) = op.operation()
            else {
                continue;
            };
            touched.extend(op.operation().element());
            if at > 0 {
                if let Some(anchor) = after_position_id {
                    self.stranded
                        .entry(*anchor)
                        .or_default()
                        .push_back(slot.placement);
                }
            }
        }
        touched
    }

    /// Show the element at the one placement it should render at, if any.
    fn render(&mut self, element: &OperationId) {
        let Some(held) = self.elements.get(element) else {
            return;
        };
        let desired = held
            .insert()
            .filter(|_| held.retractions == 0)
            .and(held.placements.get_max())
            .map(|(_, placement)| *placement)
            .filter(|placement| self.locations.contains_key(placement));
        let shown = held.shown;
        let insert = held.insert().copied();
        if desired == shown {
            return;
        }
        if let Some(shown) = shown {
            self.show(shown, false);
        }
        if let Some(desired) = desired {
            self.show(desired, true);
        }
        if let Some(held) = self.elements.get_mut(element) {
            held.shown = desired;
        }
        if shown.is_some() != desired.is_some() {
            if let Some(insert) = insert {
                if desired.is_some() {
                    self.visible.insert(insert);
                } else {
                    self.visible.remove(&insert);
                }
                self.moved.insert(insert);
            }
        }
    }

    fn show(&mut self, placement: OperationId, visible: bool) {
        let Some(label) = self.locations.get(&placement).copied() else {
            return;
        };
        let Self {
            order, locations, ..
        } = self;
        order.edit(
            label,
            |entries| {
                if let Some(slot) = entries.iter_mut().find(|slot| slot.placement == placement) {
                    slot.visible = visible;
                }
            },
            &mut |chunk: &Chunk<Slot>| Self::index(locations, chunk),
        );
    }

    fn insert_after(&mut self, predecessor: Option<(u128, usize)>, slot: Slot) {
        let Self {
            order, locations, ..
        } = self;
        let mut index = |chunk: &Chunk<Slot>| Self::index(locations, chunk);
        if order.is_empty() {
            order.seed(slot, &mut index);
            return;
        }
        let (label, at) = predecessor.map_or_else(
            || (order.first().expect("ordered sequence has chunks").label, 0),
            |(label, at)| (label, at + 1),
        );
        order.edit(label, |entries| entries.insert(at, slot), &mut index);
    }

    fn index(locations: &mut PersistentMap<OperationId, u128>, chunk: &Chunk<Slot>) {
        for slot in &chunk.entries {
            locations.insert(slot.placement, chunk.label);
        }
    }

    /// The chunk and index of a placement in the walk.
    fn locate(&self, placement: OperationId) -> Option<(u128, usize)> {
        let label = *self.locations.get(&placement)?;
        let at = self
            .order
            .find(label)?
            .entries
            .iter()
            .position(|slot| slot.placement == placement)?;
        Some((label, at))
    }

    fn slot(&self, placement: OperationId) -> Option<&Slot> {
        let (label, at) = self.locate(placement)?;
        self.order.find(label)?.entries.get(at)
    }

    /// The last placement of the subtree `placement` heads.
    fn subtree_end(&self, placement: OperationId) -> Option<(u128, usize)> {
        let (label, at) = self.locate(placement)?;
        let depth = self.order.find(label)?.entries[at].depth;
        self.order.subtree_end(label, at, depth)
    }

    /// Chunks, tree nodes and entries the order's walks and seeks examined since last asked.
    #[cfg(any(test, feature = "testkit"))]
    pub(super) fn take_work(&self) -> usize {
        self.order
            .examined
            .swap(0, std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether the insert `id` introduces an element that renders.
    pub(super) fn is_materialized(&self, id: OperationId) -> bool {
        self.visible.contains(&id)
    }

    /// The inserts whose rendering flipped since the last time activation asked.
    pub(super) fn take_moved(&mut self) -> HashSet<OperationId> {
        std::mem::take(&mut self.moved)
    }

    pub(super) fn observed(&self) -> super::Observed {
        super::Observed::Sequence(
            self.entries()
                .into_iter()
                .map(|entry| (*entry.element_id.operation(), entry.value))
                .collect(),
        )
    }

    #[cfg(feature = "testkit")]
    pub(super) fn observe(&self) -> Value {
        let elements: Vec<_> = self
            .entries()
            .into_iter()
            .map(|entry| {
                json!({ "id": entry.element_id.operation().to_string(), "value": entry.value.observe() })
            })
            .collect();
        json!({ "kind": "sequence", "elements": elements })
    }

    pub(super) fn length(&self) -> usize {
        self.order.length()
    }

    pub(super) fn entries(&self) -> Vec<MaterializedSequenceEntry> {
        self.page(0, self.length()).1
    }

    /// The count of rendered elements and the `limit` entries from `offset`, walking only those.
    pub(super) fn page(
        &self,
        offset: usize,
        limit: usize,
    ) -> (usize, Vec<MaterializedSequenceEntry>) {
        let length = self.length();
        let mut entries = Vec::with_capacity(limit.min(length.saturating_sub(offset)));
        if offset < length {
            let mut cursor = self.order.position(offset);
            while entries.len() < limit {
                let Some(slot) = self.order.next(&mut cursor) else {
                    break;
                };
                entries.extend(self.shown(slot.placement));
            }
            #[cfg(any(test, feature = "testkit"))]
            self.order
                .examined
                .fetch_add(cursor.examined, std::sync::atomic::Ordering::Relaxed);
        }
        (length, entries)
    }

    fn shown(&self, placement: OperationId) -> Option<MaterializedSequenceEntry> {
        let placed = self.placements.get(&placement)?;
        let element = placed.operation().element()?;
        let insert = self.elements.get(&element)?.insert()?;
        Some(sequence_entry(self.placements.get(insert)?, placed))
    }
}

fn sequence_entry(insert: &OpRef, placement: &OpRef) -> MaterializedSequenceEntry {
    let Operation::SequenceInsert { value, .. } = insert.operation() else {
        unreachable!("an element's entry pairs it with its insert")
    };
    MaterializedSequenceEntry {
        element_id: crate::ElementId::from_operation(insert.id()),
        position_id: crate::PositionId::from_operation(placement.id()),
        value: value.clone(),
    }
}
