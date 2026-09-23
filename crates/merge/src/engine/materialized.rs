//! The materialized value of each active container, read off the folded state.

use std::sync::Arc;

use super::{Engine, EngineError, KindState, Slot, TextState};
use crate::protocol::{CanonicalValue, ContainerKind};
use crate::token::{PositionAffinity, PositionAnchor, PositionKind, PositionTokenValue};
use crate::{ElementId, NodeId, OperationId, PositionId, ScalarId};

#[derive(Clone, Debug, PartialEq)]
pub struct MaterializedRegisterEntry {
    pub operation_id: String,
    pub production_operation_id: Option<OperationId>,
    pub value: CanonicalValue,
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
    #[must_use]
    pub fn register(self, container_id: &str) -> Option<Option<MaterializedRegisterEntry>> {
        let slot = self.slot(container_id, ContainerKind::Register)?;
        let KindState::Register(state) = &slot.out else {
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
    pub fn map(self, container_id: &str) -> Option<Vec<MaterializedMapEntry>> {
        let slot = self.slot(container_id, ContainerKind::Map)?;
        let KindState::Map(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.entries())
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

    #[must_use]
    pub fn tree_read(self, container_id: &str) -> Option<&'a super::TreeRead> {
        let slot = self.slot(container_id, ContainerKind::Tree)?;
        let KindState::Tree(state) = &slot.out else {
            unreachable!("the slot kind was checked")
        };
        Some(state.read())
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

    /// Whether `scalar` renders in `container_id` as this engine stands.
    pub(super) fn text_scalar_visible(self, container_id: &str, scalar: &str) -> bool {
        self.text_state(container_id)
            .is_some_and(|state| state.is_visible_scalar(scalar))
    }

    /// The rendered scalars either side of the run `first..=last` in `container_id`, or `None`
    /// when the run is not in the order.
    pub(super) fn text_visible_neighbours(
        self,
        container_id: &str,
        first: &str,
        last: &str,
    ) -> Option<(Option<&'a str>, Option<&'a str>)> {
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
            ) => Some(state.entries().len()),
            (KindState::Text(state), PositionKind::Text, MaterializedPositionAnchor::End) => {
                Some(state.scalars().len())
            }
            (KindState::Tree(state), PositionKind::Tree, MaterializedPositionAnchor::End) => {
                Some(state.read().list(parent_node_id, 0).len())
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

    fn slot(self, container_id: &str, kind: ContainerKind) -> Option<&'a Slot> {
        let container = self.engine.container(container_id);
        (container.activity() == Some(super::ContainerActivity::Active)
            && container.kind() == Some(kind))
        .then(|| &self.engine.slots[container_id])
    }
}
