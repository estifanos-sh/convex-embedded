//! The materialized value of each active container, read off the folded state.

use std::sync::Arc;

use super::{Engine, EngineError, KindState, Slot, TextState};
use crate::protocol::{CanonicalValue, ContainerKind};
use crate::token::{PositionAffinity, PositionAnchor, PositionKind, PositionTokenValue};
use crate::{ElementId, NodeId, OperationId, PositionId, ScalarId};

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedCellEntry {
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub value: CanonicalValue,
}

/// One set member with the live add a reader names it by: the least by operation bytes, so every
/// replica holding the same adds names the same one.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedSetEntry {
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
}

/// Why a tree operation holds no place.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Discard {
    /// The move names a node that is retracted or was never introduced.
    StructuralIdentityNotLive,
    /// The cycle law refused the placement; the node renders at its next candidate.
    TreeCycle,
    /// The mark's named run skips a scalar its author held, so it applies nothing.
    InvalidTextMarkRange,
}

impl std::fmt::Display for Discard {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::StructuralIdentityNotLive => "structuralIdentityNotLive",
            Self::TreeCycle => "treeCycle",
            Self::InvalidTextMarkRange => "invalidTextMarkRange",
        })
    }
}

/// One tree operation that holds no place, and why.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedDiscard {
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub reason: Discard,
}

/// How one contribution to a cell or map key stands, decided by that contribution alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Disposition {
    /// The default projection renders it.
    Current,
    /// No live contribution's author saw it, and the projection prefers another.
    Concurrent,
    /// A live contribution's author saw it.
    Replaced,
    /// A retraction covers it.
    Retracted,
    /// A placement the tree cycle law refused; its node renders at its next candidate.
    Discarded,
}

impl Disposition {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Concurrent => "concurrent",
            Self::Replaced => "replaced",
            Self::Retracted => "retracted",
            Self::Discarded => "discarded",
        }
    }
}

/// One retained contribution to a slot — a cell, a map key, or one element's or node's
/// placements — with its group and disposition.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedContribution {
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub key: Option<String>,
    /// `None` for a move, which places an existing element or node and carries no value.
    pub value: Option<CanonicalValue>,
    pub disposition: Disposition,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedMapEntry {
    pub key: String,
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedSequenceEntry {
    pub element_id: String,
    pub production_element_id: Option<ElementId>,
    pub position_id: String,
    pub production_position_id: Option<PositionId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedTreeEntry {
    pub node_id: String,
    pub production_node_id: Option<NodeId>,
    pub parent_node_id: Option<String>,
    pub production_parent_node_id: Option<NodeId>,
    pub position_id: String,
    pub production_position_id: Option<PositionId>,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedTextMark {
    pub key: String,
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub value: CanonicalValue,
}

/// What changed in a text's chunks since its projection was last recorded: each chunk written
/// that still holds a visible scalar, by label with where it starts among the visible scalars and
/// how many it holds, and every label a projection must no longer list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextProjectionChanges {
    pub written: Vec<(u128, usize, usize)>,
    pub dropped: Vec<u128>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedTextScalar {
    pub scalar_id: String,
    pub production_scalar_id: Option<ScalarId>,
    pub value: char,
    pub marks: Vec<MaterializedTextMark>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedTextSpan {
    pub scalar_id: Arc<str>,
    pub production_scalar_id: Option<ScalarId>,
    pub text: String,
    pub marks: Vec<MaterializedTextMark>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaterializedPositionAnchor<'a> {
    Start,
    End,
    Position(&'a str),
    Scalar(&'a str),
}

/// Every active container's rendered value: `engine.materialized().text(id)`.
#[derive(Clone, Copy)]
pub struct Materialized<'a> {
    pub(super) engine: &'a Engine,
}

impl<'a> Materialized<'a> {
    /// Every counted operation whose container is not active: an edit that landed in a container
    /// a concurrent group retired. It stays held and renders nothing. Sorted by identity bytes, so
    /// every replica holding the same operations names them in the same order.
    #[must_use]
    pub fn dormant(self) -> Vec<OperationId> {
        let engine = self.engine;
        let mut dormant: Vec<OperationId> = engine
            .admitted
            .iter()
            .filter_map(|(group, ordinal)| {
                let op = super::OpRef {
                    group: engine.reachable.get(group.as_ref())?.clone(),
                    ordinal: *ordinal,
                };
                let container = op.operation().container_id()?;
                let live =
                    engine.root_kinds.contains_key(container) || engine.active.contains(container);
                if live {
                    return None;
                }
                op.production_id()
            })
            .collect();
        dormant.sort_unstable_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
        dormant
    }

    /// Every active text container a create published, by name with its production identity:
    /// the texts a paged field projects.
    #[must_use]
    pub fn texts(self) -> Vec<(&'a str, crate::ContainerId)> {
        let engine = self.engine;
        engine
            .creates
            .iter()
            .filter(|(name, record)| {
                record.kind == ContainerKind::Text && engine.active.contains(name.as_str())
            })
            .filter_map(|(name, record)| Some((name.as_str(), record.identity?)))
            .collect()
    }

    #[must_use]
    pub fn cell(self, container_id: &str) -> Option<Option<MaterializedCellEntry>> {
        let slot = self.slot(container_id, ContainerKind::Cell)?;
        let KindState::Cell(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entry())
    }

    #[must_use]
    pub fn count(self, container_id: &str) -> Option<String> {
        let slot = self.slot(container_id, ContainerKind::Count)?;
        let KindState::Count(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.value())
    }

    #[must_use]
    pub fn set(self, container_id: &str) -> Option<Vec<CanonicalValue>> {
        let slot = self.slot(container_id, ContainerKind::Set)?;
        let KindState::Set(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.values())
    }

    #[must_use]
    pub fn set_entry(
        self,
        container_id: &str,
        member: &CanonicalValue,
    ) -> Option<Option<MaterializedSetEntry>> {
        let slot = self.slot(container_id, ContainerKind::Set)?;
        let KindState::Set(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entry(member))
    }

    #[must_use]
    pub fn map(self, container_id: &str) -> Option<Vec<MaterializedMapEntry>> {
        let slot = self.slot(container_id, ContainerKind::Map)?;
        let KindState::Map(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entries())
    }

    #[must_use]
    pub fn map_entry(self, container_id: &str, key: &str) -> Option<Option<MaterializedMapEntry>> {
        let slot = self.slot(container_id, ContainerKind::Map)?;
        let KindState::Map(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entry(key))
    }

    #[must_use]
    pub fn map_page(
        self,
        container_id: &str,
        offset: usize,
        limit: usize,
    ) -> Option<(usize, Vec<MaterializedMapEntry>)> {
        let slot = self.slot(container_id, ContainerKind::Map)?;
        let KindState::Map(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.page(offset, limit))
    }

    #[must_use]
    pub fn set_page(
        self,
        container_id: &str,
        offset: usize,
        limit: usize,
    ) -> Option<(usize, Vec<CanonicalValue>)> {
        let slot = self.slot(container_id, ContainerKind::Set)?;
        let KindState::Set(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.page(offset, limit))
    }

    #[must_use]
    pub fn set_contains(self, container_id: &str, member: &CanonicalValue) -> Option<bool> {
        let slot = self.slot(container_id, ContainerKind::Set)?;
        let KindState::Set(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.contains(member))
    }

    #[must_use]
    pub fn sequence_entry(
        self,
        container_id: &str,
        element_id: &str,
    ) -> Option<Option<MaterializedSequenceEntry>> {
        let slot = self.slot(container_id, ContainerKind::Sequence)?;
        let KindState::Sequence(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entry(element_id))
    }

    /// The rendered elements either side of `element_id`'s place in the sequence.
    pub(super) fn sequence_visible_neighbours(
        self,
        container_id: &str,
        element_id: &str,
    ) -> Option<(Option<String>, Option<String>)> {
        let slot = self.slot(container_id, ContainerKind::Sequence)?;
        let KindState::Sequence(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        state.visible_neighbours(element_id)
    }

    #[must_use]
    pub fn sequence_page(
        self,
        container_id: &str,
        offset: usize,
        limit: usize,
    ) -> Option<(usize, Vec<MaterializedSequenceEntry>)> {
        let slot = self.slot(container_id, ContainerKind::Sequence)?;
        let KindState::Sequence(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.page(offset, limit))
    }

    #[must_use]
    pub fn sequence(self, container_id: &str) -> Option<Vec<MaterializedSequenceEntry>> {
        let slot = self.slot(container_id, ContainerKind::Sequence)?;
        let KindState::Sequence(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entries())
    }

    #[must_use]
    pub fn tree(self, container_id: &str) -> Option<Vec<MaterializedTreeEntry>> {
        let slot = self.slot(container_id, ContainerKind::Tree)?;
        let KindState::Tree(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entries())
    }

    /// Where a change derivation starts reading the tree's journal.
    pub(super) fn tree_mark(self, container_id: &str) -> Option<super::tree::Mark> {
        let slot = self.slot(container_id, ContainerKind::Tree)?;
        let KindState::Tree(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.mark())
    }

    /// The tree's entry changes since `mark`, as they were and as they are.
    pub(super) fn tree_changes(
        self,
        container_id: &str,
        mark: &super::tree::Mark,
    ) -> Option<Vec<super::tree::TreeChange>> {
        let slot = self.slot(container_id, ContainerKind::Tree)?;
        let KindState::Tree(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        state.changes_since(mark)
    }

    /// Every tree operation of an active container that holds no place, and every mark of an active
    /// text container that applies nothing, in identity order.
    #[must_use]
    pub fn discarded(self) -> Vec<MaterializedDiscard> {
        let mut discarded: Vec<MaterializedDiscard> = self
            .engine
            .slots
            .iter()
            .filter_map(|(id, _)| self.slot(id, ContainerKind::Tree))
            .flat_map(|slot| {
                let KindState::Tree(state) = &slot.out else {
                    unreachable!("the slot kind was checked")
                };
                state
                    .discarded()
                    .into_iter()
                    .map(|(op, reason)| MaterializedDiscard {
                        operation_id: op.id().to_owned(),
                        production_operation_id: op.production_id(),
                        reason,
                    })
            })
            .collect();
        discarded.extend(
            self.engine
                .skipped
                .values()
                .filter(|op| {
                    op.operation().container_id().is_some_and(|container| {
                        self.slot(container, ContainerKind::Text).is_some()
                    })
                })
                .map(|op| MaterializedDiscard {
                    operation_id: op.id().to_owned(),
                    production_operation_id: op.production_id(),
                    reason: Discard::InvalidTextMarkRange,
                }),
        );
        discarded.sort_by(|left, right| identity_order(&left.operation_id, &right.operation_id));
        discarded
    }

    #[must_use]
    pub fn tree_read(self, container_id: &str) -> Option<super::TreeView<'a>> {
        let slot = self.slot(container_id, ContainerKind::Tree)?;
        let KindState::Tree(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.view())
    }

    #[must_use]
    pub fn text(self, container_id: &str) -> Option<Arc<[MaterializedTextScalar]>> {
        let slot = self.slot(container_id, ContainerKind::Text)?;
        let KindState::Text(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.scalars())
    }

    #[must_use]
    pub fn plain_text(self, container_id: &str) -> Option<Arc<[MaterializedTextScalar]>> {
        Some(self.text_state(container_id)?.plain_scalars())
    }

    /// The text's order chunks holding visible scalars, label and visible count, in order.
    #[must_use]
    pub fn text_chunks(self, container_id: &str) -> Option<Vec<(u128, usize)>> {
        Some(self.text_state(container_id)?.all_chunks())
    }

    /// What changed in the text's chunks since [`Engine::text_projected`] last recorded a
    /// projection, read by label and rank, never by walking the text; `Some(None)` when every
    /// chunk must be taken as written.
    #[must_use]
    pub fn text_projection_changes(
        self,
        container_id: &str,
    ) -> Option<Option<TextProjectionChanges>> {
        Some(self.text_state(container_id)?.projection_changes())
    }

    /// The rendered text of `container_id` as one string, without naming its scalars.
    #[must_use]
    pub fn text_string(self, container_id: &str) -> Option<String> {
        Some(self.text_state(container_id)?.plain_string())
    }

    #[must_use]
    pub fn text_length(self, container_id: &str) -> Option<usize> {
        Some(self.text_state(container_id)?.length())
    }

    #[must_use]
    pub fn text_scalar_at(
        self,
        container_id: &str,
        index: usize,
    ) -> Option<Option<MaterializedTextScalar>> {
        Some(self.text_state(container_id)?.scalar_at(index))
    }

    #[must_use]
    pub fn text_scalar(
        self,
        container_id: &str,
        id: &str,
    ) -> Option<Option<MaterializedTextScalar>> {
        Some(self.text_state(container_id)?.scalar(id))
    }

    /// The visible scalars from rank `start` onward with their marks; a page reads what it takes.
    #[must_use]
    pub fn text_scalars(
        self,
        container_id: &str,
        start: usize,
    ) -> Option<super::MarkedScalars<'a>> {
        Some(self.text_state(container_id)?.marked(start))
    }

    /// One visible scalar with its marks, by its fixture name.
    #[must_use]
    pub fn text_marked_scalar(
        self,
        container_id: &str,
        id: &str,
    ) -> Option<Option<MaterializedTextScalar>> {
        Some(self.text_state(container_id)?.marked_scalar(id))
    }

    #[must_use]
    pub fn text_cursor(self, container_id: &str, start: usize) -> Option<super::TextCursor<'a>> {
        Some(self.text_state(container_id)?.cursor(start))
    }

    /// Whether `scalar` renders in `container_id` as this engine stands.
    pub(super) fn text_scalar_visible(self, container_id: &str, scalar: &str) -> bool {
        self.text_state(container_id)
            .is_some_and(|state| state.renders_scalar(scalar))
    }

    /// Where `scalar` renders among the visible scalars of `container_id`.
    pub(super) fn text_visible_rank(self, container_id: &str, scalar: &str) -> Option<usize> {
        self.text_state(container_id)?.visible_rank(scalar)
    }

    /// The visible scalars with their marks across the span `scalars` names in `container_id`.
    pub(super) fn text_marked_span(
        self,
        container_id: &str,
        scalars: &[String],
    ) -> Vec<MaterializedTextScalar> {
        self.text_state(container_id)
            .map_or_default(|state| state.marked_span(scalars))
    }

    /// The rendered scalars either side of the run `first..=last` in `container_id`, or `None`
    /// when the run is not in the order.
    pub(super) fn text_visible_neighbours(
        self,
        container_id: &str,
        first: &str,
        last: &str,
    ) -> Option<(Option<String>, Option<String>)> {
        self.text_state(container_id)?
            .visible_neighbours(first, last)
    }

    fn text_state(self, container_id: &str) -> Option<&'a TextState> {
        let slot = self.slot(container_id, ContainerKind::Text)?;
        let KindState::Text(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state)
    }

    pub fn position_index(
        self,
        container_id: &str,
        parent_node_id: Option<&str>,
        kind: PositionKind,
        affinity: PositionAffinity,
        anchor: MaterializedPositionAnchor<'_>,
    ) -> Result<Option<usize>, EngineError> {
        let slot_kind = match kind {
            PositionKind::Sequence => ContainerKind::Sequence,
            PositionKind::Text => ContainerKind::Text,
            PositionKind::Tree => ContainerKind::Tree,
        };
        let Some(slot) = self.slot(container_id, slot_kind) else {
            return Ok(None);
        };
        let index = match (&slot.out, kind, anchor) {
            (_, _, MaterializedPositionAnchor::Start) => Some(0),
            (
                KindState::Sequence(state),
                PositionKind::Sequence,
                MaterializedPositionAnchor::End,
            ) => Some(state.length()),
            (KindState::Text(state), PositionKind::Text, MaterializedPositionAnchor::End) => {
                Some(state.length())
            }
            (KindState::Tree(state), PositionKind::Tree, MaterializedPositionAnchor::End) => {
                Some(state.view().list(parent_node_id, 0).len())
            }
            (
                KindState::Sequence(state),
                PositionKind::Sequence,
                MaterializedPositionAnchor::Position(anchor),
            ) => state.position_index(anchor, affinity),
            (
                KindState::Text(state),
                PositionKind::Text,
                MaterializedPositionAnchor::Scalar(anchor),
            ) => state.position_index(anchor, affinity),
            (
                KindState::Tree(state),
                PositionKind::Tree,
                MaterializedPositionAnchor::Position(anchor),
            ) => state.position_index(parent_node_id, anchor, affinity),
            (
                _,
                _,
                MaterializedPositionAnchor::Position(_) | MaterializedPositionAnchor::Scalar(_),
            ) => None,
            _ => unreachable!("the slot kind was checked"),
        };
        index.ok_or(EngineError::UnknownPositionAnchor).map(Some)
    }

    pub fn position_token_index(
        self,
        container_id: &str,
        parent_node_id: Option<&str>,
        token: &PositionTokenValue,
    ) -> Result<Option<usize>, EngineError> {
        let names = self.engine.names();
        let anchor = match &token.anchor {
            PositionAnchor::Start => MaterializedPositionAnchor::Start,
            PositionAnchor::End => MaterializedPositionAnchor::End,
            PositionAnchor::Position(bytes) => {
                let anchor = names
                    .operation(bytes)
                    .ok_or(EngineError::UnknownPositionAnchor)?;
                MaterializedPositionAnchor::Position(anchor)
            }
            PositionAnchor::Scalar(bytes) => {
                let anchor = names
                    .scalar(bytes)
                    .ok_or(EngineError::UnknownPositionAnchor)?;
                return self.position_index(
                    container_id,
                    parent_node_id,
                    token.kind,
                    token.affinity,
                    MaterializedPositionAnchor::Scalar(&anchor),
                );
            }
        };
        self.position_index(
            container_id,
            parent_node_id,
            token.kind,
            token.affinity,
            anchor,
        )
    }

    /// The contributions one slot holds, or only the maximal ones: how many the listing holds,
    /// and the `limit` from `offset`. `None` when the container is not an active container of the
    /// slot's kind or the text holds no such scalar; an unassigned slot lists nothing.
    #[must_use]
    pub fn contributions(
        self,
        container_id: &str,
        slot: SlotName<'_>,
        maximal: bool,
        offset: usize,
        limit: usize,
    ) -> Option<(usize, Vec<MaterializedContribution>)> {
        let held = self.held(container_id, slot)?;
        let (length, page) = held.page(maximal, offset, limit);
        let page = page
            .iter()
            .filter_map(|op| self.contribution_of(container_id, op, &held))
            .collect();
        Some((length, page))
    }

    /// The maximal contributions of one slot by descending priority: its conflict. Costs
    /// the conflict's width, or for a mark slot the marks covering its scalar.
    #[must_use]
    pub fn maximal(
        self,
        container_id: &str,
        slot: SlotName<'_>,
    ) -> Option<Vec<Option<OperationId>>> {
        let (_, page) = self.held(container_id, slot)?.page(true, 0, usize::MAX);
        Some(page.iter().map(super::OpRef::production_id).collect())
    }

    /// The contributions that directly replaced `operation` in its slot, by descending priority:
    /// how many, and the `limit` from `offset`. A mark is answered on the one `scalar` its
    /// disposition is decided on. `None` when no active slot holds it.
    #[must_use]
    pub fn replacers(
        self,
        operation: &OperationId,
        scalar: Option<&str>,
        offset: usize,
        limit: usize,
    ) -> Option<(usize, Vec<MaterializedContribution>)> {
        let op = self.op(operation)?;
        let container = op.operation().container_id()?;
        let held = self.held(container, slot_name(op.operation(), scalar)?)?;
        self.contribution_of(container, &op, &held)?;
        let (length, page) = held.replacers(&op, offset, limit);
        Some((
            length,
            page.iter()
                .filter_map(|replacer| self.contribution_of(container, replacer, &held))
                .collect(),
        ))
    }

    /// One operation of the field by its production bytes, when it is a contribution an active
    /// slot holds now; a mark is answered on the one `scalar` its disposition is decided on.
    #[must_use]
    pub fn contribution(
        self,
        operation: &OperationId,
        scalar: Option<&str>,
    ) -> Option<MaterializedContribution> {
        let op = self.op(operation)?;
        let container = op.operation().container_id()?;
        let held = self.held(container, slot_name(op.operation(), scalar)?)?;
        self.contribution_of(container, &op, &held)
    }

    /// Which kind of slot `operation` names an applied contribution to: none, a slot of its
    /// container, or a mark slot, which only a scalar completes.
    #[must_use]
    pub fn slot_kind(self, operation: &OperationId) -> Option<SlotKind> {
        let op = self.op(operation)?;
        Some(match op.operation() {
            super::Operation::CellAssign { .. }
            | super::Operation::MapAssign { .. }
            | super::Operation::SequenceInsert { .. }
            | super::Operation::SequenceMove { .. }
            | super::Operation::TreeInsert { .. }
            | super::Operation::TreeMove { .. } => SlotKind::Slot,
            super::Operation::TextMarkAssign { .. } | super::Operation::TextMarkRetract { .. } => {
                SlotKind::Mark
            }
            _ => SlotKind::Unslotted,
        })
    }

    /// The contributions one slot holds, or `None` when the container is not an active container
    /// of the slot's kind.
    fn held(self, container_id: &str, slot: SlotName<'_>) -> Option<Held<'a>> {
        let held = match (slot, &self.slot_any(container_id)?.out) {
            (SlotName::Cell, KindState::Cell(state)) => Some(state.contributions()),
            (SlotName::Key(key), KindState::Map(state)) => state.contributions(key),
            (SlotName::Key(element), KindState::Sequence(state)) => {
                return Some(Held::placements(
                    state.contributions(element),
                    state.placing(element),
                ))
            }
            (SlotName::Key(node), KindState::Tree(state)) => {
                return Some(Held::placements(
                    state.contributions(node),
                    state.placing(node),
                ))
            }
            (SlotName::Mark { scalar, key }, KindState::Text(state)) => {
                return state.mark_slot(scalar, key).map(Held::Marks)
            }
            _ => return None,
        };
        Some(held.map_or(Held::Empty, Held::Slot))
    }

    fn op(self, operation: &OperationId) -> Option<super::OpRef> {
        let bytes = operation.as_bytes();
        self.engine.names().operation(bytes)?;
        let counter = u64::from_be_bytes(bytes[16..24].try_into().ok()?);
        let group = self
            .engine
            .reachable
            .get(&format!("{}:{counter}", crate::bytes::hex(&bytes[..16])))?;
        Some(super::OpRef {
            group: group.clone(),
            ordinal: usize::from(u16::from_be_bytes([bytes[24], bytes[25]])),
        })
    }

    fn contribution_of(
        self,
        container_id: &str,
        op: &super::OpRef,
        held: &Held<'_>,
    ) -> Option<MaterializedContribution> {
        let disposition = match (held, &self.slot_any(container_id)?.out) {
            (Held::Marks(marks), _) => marks.disposition(op),
            (_, KindState::Cell(state)) => state.disposition(op),
            (_, KindState::Map(state)) => state.disposition(op),
            (_, KindState::Sequence(state)) => state.disposition(op),
            (_, KindState::Tree(state)) => state.disposition(op),
            _ => None,
        }?;
        let key = match op.operation() {
            super::Operation::MapAssign { key, .. }
            | super::Operation::TextMarkAssign { key, .. }
            | super::Operation::TextMarkRetract { key, .. } => Some(key.clone()),
            _ => None,
        };
        Some(MaterializedContribution {
            operation_id: op.id().to_owned(),
            production_operation_id: op.production_id(),
            key,
            value: super::operation_value(op.operation()).cloned(),
            disposition,
        })
    }

    fn slot_any(self, container_id: &str) -> Option<&'a Slot> {
        let container = self.engine.container(container_id);
        (container.activity() == Some(super::ContainerActivity::Active))
            .then(|| self.engine.slots.get(container_id))
            .flatten()
    }

    fn slot(self, container_id: &str, kind: ContainerKind) -> Option<&'a Slot> {
        let container = self.engine.container(container_id);
        (container.activity() == Some(super::ContainerActivity::Active)
            && container.kind() == Some(kind))
        .then(|| &self.engine.slots[container_id])
    }
}

/// `actor:counter:ordinal` by actor, then counter and ordinal as numbers: identity-byte order.
fn identity_order(left: &str, right: &str) -> std::cmp::Ordering {
    let parts = |id: &str| {
        let mut parts = id.split(':');
        let actor = parts.next().unwrap_or_default().to_owned();
        let counter: u64 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        let ordinal: u64 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        (actor, counter, ordinal)
    };
    parts(left).cmp(&parts(right))
}

/// The slot an operation contributes to within its container: the cell's own, the key for a map,
/// the element or node for a placement, and for a mark its key on `scalar`, which only a mark
/// takes.
fn slot_name<'a>(operation: &'a super::Operation, scalar: Option<&'a str>) -> Option<SlotName<'a>> {
    Some(match (operation, scalar) {
        (super::Operation::CellAssign { .. }, None) => SlotName::Cell,
        (super::Operation::MapAssign { key, .. }, None) => SlotName::Key(key),
        (
            super::Operation::SequenceInsert { element_id, .. }
            | super::Operation::SequenceMove { element_id, .. },
            None,
        ) => SlotName::Key(element_id),
        (
            super::Operation::TreeInsert { node_id, .. }
            | super::Operation::TreeMove { node_id, .. },
            None,
        ) => SlotName::Key(node_id),
        (
            super::Operation::TextMarkAssign { key, .. }
            | super::Operation::TextMarkRetract { key, .. },
            Some(scalar),
        ) => SlotName::Mark { scalar, key },
        _ => return None,
    })
}

/// One slot of a container, named for a read.
#[derive(Clone, Copy, Debug)]
pub enum SlotName<'a> {
    /// A cell's own slot.
    Cell,
    /// A map key, or the element or node whose placements a sequence or tree slot holds.
    Key(&'a str),
    /// One text scalar and mark key.
    Mark { scalar: &'a str, key: &'a str },
}

/// What kind of slot an operation contributes to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SlotKind {
    /// It contributes to no slot.
    Unslotted,
    /// A cell, a map key, or an element's or node's placements.
    Slot,
    /// A text mark, whose slot is one scalar and its key.
    Mark,
}

/// One slot's contributions, an element's or node's placements with whether a retraction took it
/// out and the placement it renders at, a text-mark slot derived for one scalar, or a slot nothing
/// has contributed to.
enum Held<'a> {
    Slot(&'a super::contributions::Contributions),
    Placements(
        &'a super::contributions::Contributions,
        bool,
        Option<super::OpRef>,
    ),
    Marks(super::text_mark_slot::MarkSlot<'a>),
    Empty,
}

impl<'a> Held<'a> {
    fn placements(
        held: Option<&'a super::contributions::Contributions>,
        (retracted, current): (bool, Option<super::OpRef>),
    ) -> Self {
        held.map_or(Self::Empty, |held| {
            Self::Placements(held, retracted, current)
        })
    }

    fn page(&self, maximal: bool, offset: usize, limit: usize) -> (usize, Vec<super::OpRef>) {
        match self {
            Self::Slot(held) => held.page(maximal, offset, limit),
            Self::Placements(held, retracted, current) if maximal => {
                held.conflict(*retracted, current.as_ref(), offset, limit)
            }
            Self::Placements(held, ..) => held.page(false, offset, limit),
            Self::Marks(held) => held.page(maximal, offset, limit),
            Self::Empty => (0, Vec::new()),
        }
    }

    fn replacers(
        &self,
        op: &super::OpRef,
        offset: usize,
        limit: usize,
    ) -> (usize, Vec<super::OpRef>) {
        match self {
            Self::Slot(held) | Self::Placements(held, ..) => held.replacers(op, offset, limit),
            Self::Marks(held) => held.replacers(op, offset, limit),
            Self::Empty => (0, Vec::new()),
        }
    }
}
