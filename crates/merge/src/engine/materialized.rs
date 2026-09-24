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
}

impl Disposition {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Concurrent => "concurrent",
            Self::Replaced => "replaced",
            Self::Retracted => "retracted",
        }
    }
}

/// One retained assignment to a cell or map key, with its group and disposition.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedContribution {
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub key: Option<String>,
    pub value: CanonicalValue,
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
        state.mark()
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
                .filter(|op| self.engine.registered.contains(op.group.id.as_ref()))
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
    pub fn text(self, container_id: &str) -> Option<Arc<Vec<MaterializedTextScalar>>> {
        let slot = self.slot(container_id, ContainerKind::Text)?;
        let KindState::Text(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.scalars())
    }

    #[must_use]
    pub fn plain_text(self, container_id: &str) -> Option<Arc<Vec<MaterializedTextScalar>>> {
        Some(self.text_state(container_id)?.plain_scalars())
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

    /// The contributions to a cell (`key` is `None`) or to one map key, or only the maximal ones:
    /// how many the listing holds, and the `limit` from `offset`. `None` when the container is not
    /// an active cell or map; an unassigned key lists nothing.
    #[must_use]
    pub fn contributions(
        self,
        container_id: &str,
        key: Option<&str>,
        maximal: bool,
        offset: usize,
        limit: usize,
    ) -> Option<(usize, Vec<MaterializedContribution>)> {
        let (length, page) = match (key, &self.slot_any(container_id)?.out) {
            (None, KindState::Cell(state)) => state.contributions().page(maximal, offset, limit),
            (Some(key), KindState::Map(state)) => state
                .contributions(key)
                .map_or((0, Vec::new()), |held| held.page(maximal, offset, limit)),
            _ => return None,
        };
        let page = page
            .iter()
            .filter_map(|op| self.contribution_of(container_id, op))
            .collect();
        Some((length, page))
    }

    /// The maximal contributions of a cell or map key by descending priority: what a basis seals.
    /// Costs the conflict's width.
    #[must_use]
    pub fn maximal(
        self,
        container_id: &str,
        key: Option<&str>,
    ) -> Option<Vec<Option<OperationId>>> {
        let (_, page) = match (key, &self.slot_any(container_id)?.out) {
            (None, KindState::Cell(state)) => state.contributions().page(true, 0, usize::MAX),
            (Some(key), KindState::Map(state)) => state
                .contributions(key)
                .map_or((0, Vec::new()), |held| held.page(true, 0, usize::MAX)),
            _ => return None,
        };
        Some(page.iter().map(super::OpRef::production_id).collect())
    }

    /// The contributions that directly replaced `operation` in its slot, by descending priority:
    /// how many, and the `limit` from `offset`. `None` when no active slot holds it.
    #[must_use]
    pub fn replacers(
        self,
        operation: &OperationId,
        offset: usize,
        limit: usize,
    ) -> Option<(usize, Vec<MaterializedContribution>)> {
        let op = self.op(operation)?;
        let container = op.operation().container_id()?.to_owned();
        self.contribution_of(&container, &op)?;
        let (length, page) = match (&self.slot_any(&container)?.out, op.operation()) {
            (KindState::Cell(state), _) => state.contributions().replacers(&op, offset, limit),
            (KindState::Map(state), super::Operation::MapAssign { key, .. }) => {
                state.contributions(key)?.replacers(&op, offset, limit)
            }
            _ => return None,
        };
        Some((
            length,
            page.iter()
                .filter_map(|replacer| self.contribution_of(&container, replacer))
                .collect(),
        ))
    }

    /// One operation of the field by its production bytes, when it is a contribution an active
    /// cell or map holds now.
    #[must_use]
    pub fn contribution(self, operation: &OperationId) -> Option<MaterializedContribution> {
        let op = self.op(operation)?;
        let container = op.operation().container_id()?.to_owned();
        self.contribution_of(&container, &op)
    }

    /// Whether `operation` names an applied operation that assigns a cell or map key.
    #[must_use]
    pub fn assignment(self, operation: &OperationId) -> Option<bool> {
        let op = self.op(operation)?;
        Some(matches!(
            op.operation(),
            super::Operation::CellAssign { .. } | super::Operation::MapAssign { .. }
        ))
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
            ordinal: usize::from(bytes[24]),
        })
    }

    fn contribution_of(
        self,
        container_id: &str,
        op: &super::OpRef,
    ) -> Option<MaterializedContribution> {
        let (disposition, key, value) = match (&self.slot_any(container_id)?.out, op.operation()) {
            (KindState::Cell(state), super::Operation::CellAssign { value, .. }) => {
                (state.disposition(op)?, None, value)
            }
            (KindState::Map(state), super::Operation::MapAssign { key, value, .. }) => {
                (state.disposition(op)?, Some(key.clone()), value)
            }
            _ => return None,
        };
        Some(MaterializedContribution {
            operation_id: op.id().to_owned(),
            production_operation_id: op.production_id(),
            key,
            value: value.clone(),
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
