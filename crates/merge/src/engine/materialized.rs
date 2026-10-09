//! The materialized value of each active container, read off the folded state.

use super::{Engine, KindState, Slot, TextState};
use crate::protocol::{Address, CanonicalValue, ContainerKind};
use crate::{ElementId, NodeId, OperationId, PositionId, ScalarId};

/// Why a tree operation holds no place.
#[cfg(feature = "testkit")]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Discard {
    /// The move names a node that is retracted or was never introduced.
    StructuralIdentityNotLive,
    /// The cycle law refused the placement; the node renders at its next candidate.
    TreeCycle,
    /// The mark's named run skips a scalar its author held, so it applies nothing.
    InvalidTextMarkRange,
}

#[cfg(feature = "testkit")]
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
#[cfg(feature = "testkit")]
#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedDiscard {
    pub operation_id: OperationId,
    pub reason: Discard,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedMapEntry {
    pub key: String,
    pub operation_id: OperationId,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedSequenceEntry {
    pub element_id: ElementId,
    pub position_id: PositionId,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedTreeEntry {
    pub node_id: NodeId,
    pub parent_node_id: Option<NodeId>,
    pub position_id: PositionId,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedTextMark {
    pub key: String,
    pub operation_id: OperationId,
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
    pub scalar_id: ScalarId,
    pub value: char,
    pub marks: Vec<MaterializedTextMark>,
}

/// Every active container's rendered value: `engine.materialized().text_string(id)`.
#[derive(Clone, Copy)]
pub struct Materialized<'a> {
    pub(super) engine: &'a Engine,
}

impl<'a> Materialized<'a> {
    /// Every counted operation whose container is not active: an edit that landed in a container
    /// a concurrent group retired. It stays held and renders nothing. Sorted by identity bytes, so
    /// every replica holding the same operations names them in the same order.
    #[cfg(feature = "testkit")]
    #[must_use]
    pub fn dormant(self) -> Vec<OperationId> {
        let engine = self.engine;
        let mut dormant: Vec<OperationId> = engine
            .admitted
            .iter()
            .filter_map(|(group, ordinal)| {
                let op = super::OpRef {
                    group: engine.reachable.get(group)?.clone(),
                    ordinal: *ordinal,
                };
                let container = op.operation().container_id()?;
                if engine.active.contains(&container) {
                    return None;
                }
                Some(op.id())
            })
            .collect();
        dormant.sort_unstable();
        dormant
    }

    /// Every active text container a create published: the texts a paged field projects.
    #[must_use]
    pub fn texts(self) -> Vec<crate::ContainerId> {
        let engine = self.engine;
        engine
            .creates
            .iter()
            .filter(|(id, record)| {
                record.kind == ContainerKind::Text
                    && engine.active.contains(&Address::Created(**id))
            })
            .map(|(id, _)| crate::ContainerId::from_operation(*id))
            .collect()
    }

    #[must_use]
    pub fn count(self, container_id: Address) -> Option<String> {
        let slot = self.slot(container_id, ContainerKind::Count)?;
        let KindState::Count(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.value())
    }

    #[must_use]
    pub fn map_page(
        self,
        container_id: Address,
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
    pub fn sequence_page(
        self,
        container_id: Address,
        offset: usize,
        limit: usize,
    ) -> Option<(usize, Vec<MaterializedSequenceEntry>)> {
        let slot = self.slot(container_id, ContainerKind::Sequence)?;
        let KindState::Sequence(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.page(offset, limit))
    }

    /// Every tree operation of an active container that holds no place, and every mark of an active
    /// text container that applies nothing, in identity order.
    #[cfg(feature = "testkit")]
    #[must_use]
    pub fn discarded(self) -> Vec<MaterializedDiscard> {
        let mut discarded: Vec<MaterializedDiscard> = self
            .engine
            .slots
            .iter()
            .filter_map(|(id, _)| self.slot(*id, ContainerKind::Tree))
            .flat_map(|slot| {
                let KindState::Tree(state) = &slot.out else {
                    unreachable!("the slot kind was checked")
                };
                state
                    .discarded()
                    .into_iter()
                    .map(|(op, reason)| MaterializedDiscard {
                        operation_id: op.id(),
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
                    operation_id: op.id(),
                    reason: Discard::InvalidTextMarkRange,
                }),
        );
        discarded.sort_by_key(|discard| discard.operation_id);
        discarded
    }

    #[must_use]
    pub fn tree_read(self, container_id: Address) -> Option<super::TreeView<'a>> {
        let slot = self.slot(container_id, ContainerKind::Tree)?;
        let KindState::Tree(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.view())
    }

    /// The text's order chunks holding visible scalars, label and visible count, in order.
    #[must_use]
    pub fn text_chunks(self, container_id: Address) -> Option<Vec<(u128, usize)>> {
        Some(self.text_state(container_id)?.all_chunks())
    }

    /// What changed in the text's chunks since [`Engine::text_projected`] last recorded a
    /// projection, read by label and rank, never by walking the text; `Some(None)` when every
    /// chunk must be taken as written.
    #[must_use]
    pub fn text_projection_changes(
        self,
        container_id: Address,
    ) -> Option<Option<TextProjectionChanges>> {
        Some(self.text_state(container_id)?.projection_changes())
    }

    /// The rendered text of `container_id` as one string, without naming its scalars.
    #[must_use]
    pub fn text_string(self, container_id: Address) -> Option<String> {
        Some(self.text_state(container_id)?.plain_string())
    }

    #[must_use]
    pub fn text_scalar_at(
        self,
        container_id: Address,
        index: usize,
    ) -> Option<Option<MaterializedTextScalar>> {
        Some(self.text_state(container_id)?.scalar_at(index))
    }

    /// The mark keys a scalar inserted at `index` of `container_id` renders before any mark
    /// names it.
    #[must_use]
    pub fn text_carried(self, container_id: Address, index: usize) -> Option<Vec<String>> {
        Some(self.text_state(container_id)?.carried(index))
    }

    /// The visible scalars from rank `start` onward with their marks; a page reads what it takes.
    #[must_use]
    pub fn text_scalars(
        self,
        container_id: Address,
        start: usize,
    ) -> Option<super::MarkedScalars<'a>> {
        Some(self.text_state(container_id)?.marked(start))
    }

    fn text_state(self, container_id: Address) -> Option<&'a TextState> {
        let slot = self.slot(container_id, ContainerKind::Text)?;
        let KindState::Text(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state)
    }

    fn slot(self, container_id: Address, kind: ContainerKind) -> Option<&'a Slot> {
        let container = self.engine.container(container_id);
        (container.activity() == Some(super::ContainerActivity::Active)
            && container.kind() == Some(kind))
        .then(|| &self.engine.slots[&container_id])
    }
}
