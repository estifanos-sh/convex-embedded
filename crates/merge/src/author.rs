use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use imbl::{HashSet as PersistentSet, Vector as PersistentVector};

use crate::bytes::{decode_hex_array, hex};
use crate::encode::{
    encode_group, AuthoredOperation, Boundary, EncodeError, GroupHeader, Holds, Selector,
};
use crate::identity::{ActorId, EncodedScalarId};
use crate::protocol::{canonical_integer, CanonicalValue, ContainerKind, TextMarkAffinity};
use crate::token::{
    PositionAffinity, PositionAnchor, PositionContainer, PositionKind, PositionTokenValue,
};
use crate::{ContainerId, ElementId, GroupId, NodeId, OperationId, PositionId, ScalarId};

const MAX_SCALAR_OFFSET: u16 = 32_767;
/// The scalars one retract or mark may cover: the same bound as one insert may write.
const MAX_REFERENCED_SCALARS: usize = 32_768;
pub type RawPosition = [u8; 25];
pub type RawScalar = [u8; 27];
#[derive(Clone, Default)]
pub struct AuthorText {
    pub scalars: PersistentVector<RawScalar>,
    pub retracted: PersistentSet<RawScalar>,
}
/// A container's operation bytes; `None` is the root.
type Scope = Option<RawPosition>;

pub struct TextInsertion {
    pub operation_id: OperationId,
    pub scalars: Vec<ScalarId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GroupPosition {
    group_id: GroupId,
    container: PositionContainer,
    kind: PositionKind,
    parent: Option<RawPosition>,
    affinity: PositionAffinity,
    anchor: PositionAnchor,
}

impl GroupPosition {
    pub fn encode_token(&self, field_lineage_key: [u8; 32], epoch: u64) -> Result<Vec<u8>, String> {
        PositionTokenValue {
            field_lineage_key,
            epoch,
            container: self.container,
            kind: self.kind,
            parent: self.parent,
            affinity: self.affinity,
            anchor: self.anchor,
        }
        .encode()
    }
}

pub struct AuthoredGroup {
    pub group_id: GroupId,
    pub operation_ids: Vec<OperationId>,
    frame: Vec<u8>,
}

/// What a group's author needs to know about the field it writes to, container by container.
///
/// Orders include every element, node, and scalar the field has ever placed, retracted ones
/// included: an author may anchor after a scalar another writer has since removed. Answering per
/// container lets an edit to one paragraph cost that paragraph, not the document.
pub trait AuthorSource: Send + Sync {
    fn container_kind(&self, container: &str) -> Option<ContainerKind>;
    /// Every scalar in order, each with whether it is still visible: a mark or retraction names
    /// a run of what a reader lists, and a deleted span between two of them is not a gap.
    fn scalars(&self, container: &str) -> Option<AuthorText>;
    /// Every placement in order, superseded ones included: a position is a stable gap, so an
    /// author may anchor after a placement its element has since left.
    fn sequence(&self, container: &str) -> Option<AuthorSequence>;
    fn tree(&self, container: &str) -> Option<AuthorTree>;
}

/// A sequence container as an author sees it: every placement in order, the element each one
/// places, and the placement that currently holds each element.
#[derive(Default)]
pub struct AuthorSequence {
    pub order: Vec<RawPosition>,
    pub placements: HashMap<RawPosition, RawPosition>,
    pub current: HashMap<RawPosition, RawPosition>,
}

/// A tree container as an author sees it: its nodes, the order of placements under each parent,
/// and the node each placement stands for.
#[derive(Default)]
pub struct AuthorTree {
    pub nodes: HashSet<RawPosition>,
    pub children: HashMap<Option<RawPosition>, Vec<RawPosition>>,
    pub placements: HashMap<RawPosition, RawPosition>,
    pub current: HashMap<RawPosition, RawPosition>,
}

/// One container as the group's author holds it: its kind, and for an ordered kind every
/// placement it has ever held, with the element or node each placement stands for.
enum Container {
    Flat(ContainerKind),
    Sequence(AuthorSequence),
    Text(AuthorText),
    Tree(AuthorTree),
}

impl Container {
    fn new(kind: ContainerKind) -> Self {
        match kind {
            ContainerKind::Sequence => Self::Sequence(AuthorSequence::default()),
            ContainerKind::Text => Self::Text(AuthorText::default()),
            ContainerKind::Tree => Self::Tree(AuthorTree::default()),
            kind => Self::Flat(kind),
        }
    }

    fn loaded(kind: ContainerKind, source: &dyn AuthorSource, id: &str) -> Self {
        match kind {
            ContainerKind::Sequence => Self::Sequence(source.sequence(id).unwrap_or_default()),
            ContainerKind::Text => Self::Text(source.scalars(id).unwrap_or_default()),
            ContainerKind::Tree => Self::Tree(source.tree(id).unwrap_or_default()),
            kind => Self::Flat(kind),
        }
    }

    const fn kind(&self) -> ContainerKind {
        match self {
            Self::Flat(kind) => *kind,
            Self::Sequence(_) => ContainerKind::Sequence,
            Self::Text(_) => ContainerKind::Text,
            Self::Tree(_) => ContainerKind::Tree,
        }
    }

    fn scalars(&self) -> Result<&PersistentVector<RawScalar>, EncodeError> {
        match self {
            Self::Text(text) => Ok(&text.scalars),
            _ => Err(EncodeError::InvalidReference),
        }
    }

    fn sequence(&self) -> Result<&[RawPosition], EncodeError> {
        match self {
            Self::Sequence(sequence) => Ok(&sequence.order),
            _ => Err(EncodeError::InvalidReference),
        }
    }

    /// The placements under `parent`: the root, or a node this tree holds.
    fn siblings(&self, parent: Option<RawPosition>) -> Result<&[RawPosition], EncodeError> {
        match self {
            Self::Tree(tree) if parent.is_none_or(|node| tree.nodes.contains(&node)) => {
                Ok(tree.children.get(&parent).map_or(&[], Vec::as_slice))
            }
            _ => Err(EncodeError::InvalidReference),
        }
    }

    fn has_node(&self, node: &NodeId) -> bool {
        matches!(self, Self::Tree(tree) if tree.nodes.contains(&node_bytes(node)))
    }

    fn scalar_position(&self, scalar: &ScalarId) -> Option<usize> {
        let scalar = scalar_bytes(scalar).ok()?;
        self.scalars()
            .ok()?
            .iter()
            .position(|candidate| candidate == &scalar)
    }

    /// A nonempty run of scalars in order with no visible scalar between two of them.
    fn validate_scalar_range(&self, scalars: &[ScalarId]) -> Result<(), EncodeError> {
        let Self::Text(AuthorText {
            scalars: held,
            retracted,
        }) = self
        else {
            return Err(EncodeError::InvalidReference);
        };
        if scalars.len() > MAX_REFERENCED_SCALARS {
            return Err(EncodeError::TooManyScalars);
        }
        let positions = scalars
            .iter()
            .map(|scalar| self.scalar_position(scalar))
            .collect::<Option<Vec<_>>>()
            .ok_or(EncodeError::InvalidReference)?;
        if positions.is_empty()
            || positions.windows(2).any(|pair| {
                pair[1] <= pair[0]
                    || held
                        .iter()
                        .skip(pair[0] + 1)
                        .take(pair[1] - pair[0] - 1)
                        .any(|between| !retracted.contains(between))
            })
        {
            return Err(EncodeError::InvalidReference);
        }
        Ok(())
    }
}

impl AuthoredGroup {
    #[must_use]
    pub fn frame(&self) -> &[u8] {
        &self.frame
    }

    /// A group whose one operation shows or hides an earlier group of the same actor.
    pub fn visibility(
        header: &GroupHeader,
        target: &GroupId,
        visible: bool,
    ) -> Result<Self, EncodeError> {
        let actor = ActorId::decode(&header.actor).map_err(|_| EncodeError::InvalidReference)?;
        if target.actor() != actor || target.counter() >= header.counter {
            return Err(EncodeError::InvalidReference);
        }
        let group_id = GroupId::from_parts(actor, header.counter);
        let operation_id = OperationId::from_parts(group_id, 0);
        let frame = encode_group(
            header,
            &[AuthoredOperation::GroupVisibilityAssign {
                group: *target.as_bytes(),
                visible,
            }],
        )?;
        Ok(Self {
            group_id,
            operation_ids: vec![operation_id],
            frame,
        })
    }
}

pub struct Author {
    header: GroupHeader,
    group_id: GroupId,
    root_kind: ContainerKind,
    operations: Vec<AuthoredOperation>,
    operation_ids: Vec<OperationId>,
    requirements: Vec<AuthoredOperation>,
    /// Every container the group has touched, read from the source the first time.
    containers: HashMap<Scope, Container>,
    /// Containers this group created, with how many values have published each.
    publications: HashMap<ContainerId, usize>,
    owners: HashMap<ContainerId, Option<ContainerId>>,
    source: Arc<dyn AuthorSource>,
}

impl Author {
    pub fn new(
        header: GroupHeader,
        root_kind: ContainerKind,
        source: Arc<dyn AuthorSource>,
    ) -> Result<Self, EncodeError> {
        let actor = ActorId::decode(&header.actor).map_err(|_| EncodeError::InvalidReference)?;
        let group_id = GroupId::from_parts(actor, header.counter);
        Ok(Self {
            header,
            group_id,
            root_kind,
            operations: Vec::new(),
            operation_ids: Vec::new(),
            requirements: Vec::new(),
            containers: HashMap::new(),
            publications: HashMap::new(),
            owners: HashMap::new(),
            source,
        })
    }

    /// One container as this author holds it, read from the source the first time the group
    /// touches it. A container this group created is what it built.
    fn container(&mut self, container: Option<&ContainerId>) -> Option<&mut Container> {
        let key = scope(container);
        if !self.containers.contains_key(&key) {
            let text = container.map_or_else(String::new, |container| {
                operation_text(container.operation())
            });
            let kind = match container {
                None => self.root_kind,
                Some(_) => self.source.container_kind(&text)?,
            };
            self.containers
                .insert(key, Container::loaded(kind, self.source.as_ref(), &text));
        }
        self.containers.get_mut(&key)
    }

    fn require(
        &mut self,
        container: Option<&ContainerId>,
        expected: ContainerKind,
    ) -> Result<&mut Container, EncodeError> {
        self.container(container)
            .filter(|held| held.kind() == expected)
            .ok_or(EncodeError::InvalidReference)
    }

    fn push(&mut self, operation: AuthoredOperation) -> Result<OperationId, EncodeError> {
        let ordinal =
            u8::try_from(self.operations.len()).map_err(|_| EncodeError::TooManyOperations)?;
        let id = OperationId::from_parts(self.group_id, ordinal);
        self.operations.push(operation);
        self.operation_ids.push(id);
        Ok(id)
    }

    pub fn container_create(&mut self, kind: ContainerKind) -> Result<ContainerId, EncodeError> {
        let operation = self.push(AuthoredOperation::ContainerCreate {
            kind: container_kind_tag(kind),
        })?;
        let container = ContainerId::from_operation(operation);
        self.publications.insert(container, 0);
        self.containers
            .insert(Some(operation_bytes(&container)), Container::new(kind));
        Ok(container)
    }

    pub fn container_value(&self, container: &ContainerId) -> Result<CanonicalValue, EncodeError> {
        if !self.publications.contains_key(container) {
            return Err(EncodeError::InvalidReference);
        }
        Ok(CanonicalValue::Container {
            container_id: operation_text(container.operation()),
            kind: self.containers[&Some(operation_bytes(container))].kind(),
        })
    }

    pub fn map_assign(
        &mut self,
        container: Option<&ContainerId>,
        key: impl Into<String>,
        value: CanonicalValue,
    ) -> Result<OperationId, EncodeError> {
        self.require(container, ContainerKind::Map)?;
        let publications = self.value_publications(&value)?;
        let owner = self.created_container(container);
        let operation = self.push(AuthoredOperation::MapAssign {
            container: container.map(operation_bytes),
            key: key.into(),
            value,
        })?;
        self.record_publications(&publications, owner.as_ref());
        Ok(operation)
    }

    /// Admit this group only while the cell's current contribution is `evidence`, or while it
    /// has none when `evidence` is `None`.
    pub fn cell_require(
        &mut self,
        container: Option<&ContainerId>,
        evidence: Option<&OperationId>,
    ) -> Result<(), EncodeError> {
        self.require(container, ContainerKind::Cell)?;
        self.requirement(container, Selector::Cell, evidence);
        Ok(())
    }

    /// Admit this group only while `key`'s current contribution is `evidence`, or while the key
    /// has none when `evidence` is `None`.
    pub fn map_require(
        &mut self,
        container: Option<&ContainerId>,
        key: impl Into<String>,
        evidence: Option<&OperationId>,
    ) -> Result<(), EncodeError> {
        self.require(container, ContainerKind::Map)?;
        self.requirement(container, Selector::Key(key.into()), evidence);
        Ok(())
    }

    /// Admit this group only while `evidence` is a live add of `member`, or while the member has
    /// no live add when `evidence` is `None`.
    pub fn set_require(
        &mut self,
        container: Option<&ContainerId>,
        member: CanonicalValue,
        evidence: Option<&OperationId>,
    ) -> Result<(), EncodeError> {
        self.require(container, ContainerKind::Set)?;
        self.requirement(container, Selector::Member(member), evidence);
        Ok(())
    }

    /// Admit this group only while `node` is placed by exactly the placement `evidence` names,
    /// or is not present when `evidence` is `None`.
    pub fn tree_require(
        &mut self,
        container: Option<&ContainerId>,
        node: &NodeId,
        evidence: Option<&PositionId>,
    ) -> Result<(), EncodeError> {
        self.require(container, ContainerKind::Tree)?;
        self.requirement(
            container,
            Selector::Node(node_bytes(node)),
            evidence.map(PositionId::operation),
        );
        Ok(())
    }

    /// Admit this group only while `element` is placed by `evidence`, or while the element is not
    /// present when `evidence` is `None`.
    pub fn sequence_require(
        &mut self,
        container: Option<&ContainerId>,
        element: &ElementId,
        evidence: Option<&PositionId>,
    ) -> Result<(), EncodeError> {
        let held = self.require(container, ContainerKind::Sequence)?;
        let element_bytes = *element.operation().as_bytes();
        // Evidence claims the element is placed here; an element this container never received
        // belongs to another. Absent evidence cannot tell that from undelivered, so admission does.
        if evidence.is_some()
            && !matches!(held, Container::Sequence(sequence)
                if sequence.placements.values().any(|placed| *placed == element_bytes))
        {
            return Err(EncodeError::InvalidReference);
        }
        self.requirement(
            container,
            Selector::Element(element_bytes),
            evidence.map(PositionId::operation),
        );
        Ok(())
    }

    /// Admit this group only while exactly `members`, in order, are the elements placed between
    /// the two gaps. Every anchor and member must be a placement this container holds.
    pub fn sequence_range_require(
        &mut self,
        container: Option<&ContainerId>,
        from: Boundary,
        to: Boundary,
        members: &[PositionId],
    ) -> Result<(), EncodeError> {
        let Container::Sequence(sequence) = self.require(container, ContainerKind::Sequence)?
        else {
            unreachable!("the container kind was checked")
        };
        let gap = |raw: &RawPosition| sequence.order.contains(raw);
        let placed = |raw: &RawPosition| sequence.current.values().any(|current| current == raw);
        let anchored = |boundary: Boundary| match boundary.anchor {
            PositionAnchor::Position(raw) => gap(&raw),
            PositionAnchor::Scalar(_) => false,
            PositionAnchor::Start | PositionAnchor::End => true,
        };
        let members: Vec<RawPosition> = members
            .iter()
            .map(|member| *member.operation().as_bytes())
            .collect();
        if !anchored(from) || !anchored(to) || !members.iter().all(placed) {
            return Err(EncodeError::InvalidReference);
        }
        self.requirements.push(AuthoredOperation::Require {
            container: container.map(operation_bytes),
            selector: Selector::SequenceRange { from, to },
            holds: Holds::Placements(members),
        });
        Ok(())
    }

    /// Admit this group only while exactly `members`, in order, are the scalars shown between
    /// the two gaps. Every anchor and member must be a scalar this container holds.
    pub fn text_range_require(
        &mut self,
        container: Option<&ContainerId>,
        from: Boundary,
        to: Boundary,
        members: &[ScalarId],
    ) -> Result<(), EncodeError> {
        let held = self.require(container, ContainerKind::Text)?;
        let order = held.scalars()?;
        let written = |raw: &RawScalar| order.iter().any(|scalar| scalar == raw);
        let anchored = |boundary: Boundary| match boundary.anchor {
            PositionAnchor::Scalar(raw) => written(&raw),
            PositionAnchor::Position(_) => false,
            PositionAnchor::Start | PositionAnchor::End => true,
        };
        let members = members
            .iter()
            .map(scalar_bytes)
            .collect::<Result<Vec<RawScalar>, _>>()?;
        if !anchored(from) || !anchored(to) || !members.iter().all(written) {
            return Err(EncodeError::InvalidReference);
        }
        self.requirements.push(AuthoredOperation::Require {
            container: container.map(operation_bytes),
            selector: Selector::TextRange { from, to },
            holds: Holds::Scalars(members),
        });
        Ok(())
    }

    fn requirement(
        &mut self,
        container: Option<&ContainerId>,
        selector: Selector,
        evidence: Option<&OperationId>,
    ) {
        self.requirements.push(AuthoredOperation::Require {
            container: container.map(operation_bytes),
            selector,
            holds: Holds::Operation(evidence.map(|operation| *operation.as_bytes())),
        });
    }

    pub fn cell_assign(
        &mut self,
        container: Option<&ContainerId>,
        value: CanonicalValue,
    ) -> Result<OperationId, EncodeError> {
        self.require(container, ContainerKind::Cell)?;
        let publications = self.value_publications(&value)?;
        let owner = self.created_container(container);
        let operation = self.push(AuthoredOperation::CellAssign {
            container: container.map(operation_bytes),
            value,
        })?;
        self.record_publications(&publications, owner.as_ref());
        Ok(operation)
    }

    pub fn count_add(
        &mut self,
        container: Option<&ContainerId>,
        delta: impl Into<String>,
    ) -> Result<OperationId, EncodeError> {
        self.require(container, ContainerKind::Count)?;
        let delta = delta.into();
        if !canonical_integer(&delta) {
            return Err(EncodeError::InvalidReference);
        }
        self.push(AuthoredOperation::CountAdd {
            container: container.map(operation_bytes),
            delta,
        })
    }

    pub fn set_add(
        &mut self,
        container: Option<&ContainerId>,
        value: CanonicalValue,
    ) -> Result<OperationId, EncodeError> {
        self.require(container, ContainerKind::Set)?;
        let publications = self.value_publications(&value)?;
        let owner = self.created_container(container);
        let operation = self.push(AuthoredOperation::SetAdd {
            container: container.map(operation_bytes),
            value,
        })?;
        self.record_publications(&publications, owner.as_ref());
        Ok(operation)
    }

    pub fn set_retract(
        &mut self,
        container: Option<&ContainerId>,
        value: CanonicalValue,
    ) -> Result<OperationId, EncodeError> {
        self.require(container, ContainerKind::Set)?;
        if !self.value_publications(&value)?.is_empty() {
            return Err(EncodeError::InvalidOwnership);
        }
        self.push(AuthoredOperation::SetRetract {
            container: container.map(operation_bytes),
            value,
        })
    }

    pub fn map_retract(
        &mut self,
        container: Option<&ContainerId>,
        key: impl Into<String>,
    ) -> Result<OperationId, EncodeError> {
        self.require(container, ContainerKind::Map)?;
        self.push(AuthoredOperation::MapRetract {
            container: container.map(operation_bytes),
            key: key.into(),
        })
    }

    pub fn tree_insert(
        &mut self,
        container: Option<&ContainerId>,
        parent: Option<&NodeId>,
        after: Option<&NodeId>,
        value: CanonicalValue,
    ) -> Result<NodeId, EncodeError> {
        let held = self.require(container, ContainerKind::Tree)?;
        if parent.is_some_and(|node| !held.has_node(node)) {
            return Err(EncodeError::InvalidReference);
        }
        let parent_raw = parent.map(node_bytes);
        let insertion_index = match after {
            Some(node) => held
                .siblings(parent_raw)?
                .iter()
                .position(|candidate| *candidate == node_bytes(node))
                .map(|index| index + 1)
                .ok_or(EncodeError::InvalidReference)?,
            None => 0,
        };
        let publications = self.value_publications(&value)?;
        let owner = self.created_container(container);
        let operation = self.push(AuthoredOperation::TreeInsert {
            container: container.map(operation_bytes),
            parent: parent_raw,
            after: after.map(node_bytes),
            value,
        })?;
        self.record_publications(&publications, owner.as_ref());
        let node = NodeId::from_operation(operation);
        let raw = node_bytes(&node);
        let Some(Container::Tree(tree)) = self.containers.get_mut(&scope(container)) else {
            unreachable!("the container kind was checked")
        };
        tree.nodes.insert(raw);
        tree.placements.insert(raw, raw);
        tree.current.insert(raw, raw);
        tree.children
            .entry(parent_raw)
            .or_default()
            .insert(insertion_index, raw);
        Ok(node)
    }

    pub fn sequence_insert_at(
        &mut self,
        container: Option<&ContainerId>,
        position: &GroupPosition,
        value: CanonicalValue,
    ) -> Result<crate::ElementId, EncodeError> {
        let after = match self.resolve_position(container, position, PositionKind::Sequence)? {
            PositionAnchor::Start => None,
            PositionAnchor::Position(raw) => Some(raw),
            PositionAnchor::End | PositionAnchor::Scalar(_) => {
                return Err(EncodeError::InvalidReference);
            }
        };
        let publications = self.value_publications(&value)?;
        let owner = self.created_container(container);
        let operation = self.push(AuthoredOperation::SequenceInsert {
            container: container.map(operation_bytes),
            after,
            value,
        })?;
        self.record_publications(&publications, owner.as_ref());
        let element = crate::ElementId::from_operation(operation);
        let position = *element.operation().as_bytes();
        self.place_sequence(container, after, position, position)?;
        Ok(element)
    }

    pub fn sequence_move_at(
        &mut self,
        container: Option<&ContainerId>,
        element: &ElementId,
        position: &GroupPosition,
    ) -> Result<OperationId, EncodeError> {
        let after = match self.resolve_position(container, position, PositionKind::Sequence)? {
            PositionAnchor::Start => None,
            PositionAnchor::Position(raw) => Some(raw),
            PositionAnchor::End | PositionAnchor::Scalar(_) => {
                return Err(EncodeError::InvalidReference);
            }
        };
        let element_raw = *element.operation().as_bytes();
        let Container::Sequence(sequence) = self.require(container, ContainerKind::Sequence)?
        else {
            unreachable!("the container kind was checked")
        };
        let current = sequence
            .current
            .get(&element_raw)
            .ok_or(EncodeError::InvalidReference)?;
        if after == Some(*current) {
            return Err(EncodeError::InvalidReference);
        }
        let operation = self.push(AuthoredOperation::SequenceMove {
            container: container.map(operation_bytes),
            element: element_raw,
            after,
        })?;
        self.place_sequence(container, after, *operation.as_bytes(), element_raw)?;
        Ok(operation)
    }

    fn place_sequence(
        &mut self,
        container: Option<&ContainerId>,
        after: Option<RawPosition>,
        placement: RawPosition,
        element: RawPosition,
    ) -> Result<(), EncodeError> {
        let Some(Container::Sequence(sequence)) = self.containers.get_mut(&scope(container)) else {
            return Err(EncodeError::InvalidReference);
        };
        let insertion_index = after
            .map_or(Some(0), |anchor| {
                sequence
                    .order
                    .iter()
                    .position(|candidate| candidate == &anchor)
                    .map(|index| index + 1)
            })
            .ok_or(EncodeError::InvalidReference)?;
        sequence.order.insert(insertion_index, placement);
        sequence.placements.insert(placement, element);
        sequence.current.insert(element, placement);
        Ok(())
    }

    pub fn sequence_retract(
        &mut self,
        container: Option<&ContainerId>,
        element: &ElementId,
    ) -> Result<OperationId, EncodeError> {
        let element_raw = *element.operation().as_bytes();
        let Container::Sequence(sequence) = self.require(container, ContainerKind::Sequence)?
        else {
            unreachable!("the container kind was checked")
        };
        if sequence.current.remove(&element_raw).is_none() {
            return Err(EncodeError::InvalidReference);
        }
        self.push(AuthoredOperation::SequenceRetract {
            container: container.map(operation_bytes),
            element: element_raw,
        })
    }

    pub fn text_insert(
        &mut self,
        container: Option<&ContainerId>,
        after: Option<&ScalarId>,
        text: impl Into<String>,
    ) -> Result<TextInsertion, EncodeError> {
        let held = self.require(container, ContainerKind::Text)?;
        let insertion_index = match after {
            Some(scalar) => held
                .scalar_position(scalar)
                .map(|position| position + 1)
                .ok_or(EncodeError::InvalidReference)?,
            None => 0,
        };
        let text = text.into();
        let scalar_count = text.chars().count();
        if scalar_count == 0 {
            return Err(EncodeError::EmptyText);
        }
        let last = u16::try_from(scalar_count - 1)
            .ok()
            .filter(|offset| *offset <= MAX_SCALAR_OFFSET)
            .ok_or(EncodeError::ScalarOffsetOverflow)?;
        let after = after.map(scalar_bytes).transpose()?;
        let operation_id = self.push(AuthoredOperation::TextInsert {
            container: container.map(operation_bytes),
            after,
            text,
        })?;
        let scalars = (0..=last)
            .map(|scalar_offset| ScalarId {
                operation_id,
                scalar_offset,
            })
            .collect::<Vec<_>>();
        let Some(Container::Text(AuthorText { scalars: held, .. })) =
            self.containers.get_mut(&scope(container))
        else {
            unreachable!("the container kind was checked")
        };
        let mut tail = held.split_off(insertion_index);
        held.append(scalars.iter().map(scalar_raw).collect());
        held.append(std::mem::take(&mut tail));
        Ok(TextInsertion {
            operation_id,
            scalars,
        })
    }

    pub fn text_insert_at(
        &mut self,
        container: Option<&ContainerId>,
        position: &GroupPosition,
        text: impl Into<String>,
    ) -> Result<TextInsertion, EncodeError> {
        let after = match self.resolve_position(container, position, PositionKind::Text)? {
            PositionAnchor::Start => None,
            PositionAnchor::Scalar(raw) => Some(
                EncodedScalarId::decode(&raw)
                    .map_err(|_| EncodeError::InvalidReference)?
                    .scalar_id(),
            ),
            PositionAnchor::End | PositionAnchor::Position(_) => {
                return Err(EncodeError::InvalidReference);
            }
        };
        self.text_insert(container, after.as_ref(), text)
    }

    pub fn tree_insert_at(
        &mut self,
        container: Option<&ContainerId>,
        position: &GroupPosition,
        value: CanonicalValue,
    ) -> Result<NodeId, EncodeError> {
        let after = match self.resolve_position(container, position, PositionKind::Tree)? {
            PositionAnchor::Start => None,
            PositionAnchor::Position(raw) => Some(node_from_raw(&raw)?),
            PositionAnchor::End | PositionAnchor::Scalar(_) => {
                return Err(EncodeError::InvalidReference);
            }
        };
        let parent = position.parent.map(|raw| node_from_raw(&raw)).transpose()?;
        self.tree_insert(container, parent.as_ref(), after.as_ref(), value)
    }

    pub fn tree_move_at(
        &mut self,
        container: Option<&ContainerId>,
        node: &NodeId,
        position: &GroupPosition,
    ) -> Result<OperationId, EncodeError> {
        if !self.require(container, ContainerKind::Tree)?.has_node(node) {
            return Err(EncodeError::InvalidReference);
        }
        let after = match self.resolve_position(container, position, PositionKind::Tree)? {
            PositionAnchor::Start => None,
            PositionAnchor::Position(raw) => Some(raw),
            PositionAnchor::End | PositionAnchor::Scalar(_) => {
                return Err(EncodeError::InvalidReference);
            }
        };
        let node_raw = node_bytes(node);
        let Some(Container::Tree(tree)) = self.containers.get_mut(&scope(container)) else {
            unreachable!("the container kind was checked")
        };
        if position.parent == Some(node_raw)
            || after.is_some_and(|anchor| tree.current.get(&node_raw) == Some(&anchor))
        {
            return Err(EncodeError::InvalidReference);
        }
        let order = tree.children.entry(position.parent).or_default();
        let insertion_index = after
            .map_or(Some(0), |anchor| {
                order
                    .iter()
                    .position(|candidate| candidate == &anchor)
                    .map(|index| index + 1)
            })
            .ok_or(EncodeError::InvalidReference)?;
        let operation = self.push(AuthoredOperation::TreeMove {
            container: container.map(operation_bytes),
            node: node_raw,
            parent: position.parent,
            after,
        })?;
        let Some(Container::Tree(tree)) = self.containers.get_mut(&scope(container)) else {
            unreachable!("the container kind was checked")
        };
        let placement = *operation.as_bytes();
        tree.children
            .entry(position.parent)
            .or_default()
            .insert(insertion_index, placement);
        tree.placements.insert(placement, node_raw);
        tree.current.insert(node_raw, placement);
        Ok(operation)
    }

    pub fn tree_retract(
        &mut self,
        container: Option<&ContainerId>,
        node: &NodeId,
    ) -> Result<OperationId, EncodeError> {
        let Container::Tree(tree) = self.require(container, ContainerKind::Tree)? else {
            unreachable!("the container kind was checked")
        };
        let node_raw = node_bytes(node);
        if !tree.nodes.contains(&node_raw) {
            return Err(EncodeError::InvalidReference);
        }
        tree.current.remove(&node_raw);
        self.push(AuthoredOperation::TreeRetract {
            container: container.map(operation_bytes),
            node: node_raw,
        })
    }

    pub fn text_mark_assign(
        &mut self,
        container: Option<&ContainerId>,
        scalars: &[ScalarId],
        key: impl Into<String>,
        value: CanonicalValue,
        affinity: TextMarkAffinity,
    ) -> Result<OperationId, EncodeError> {
        self.require(container, ContainerKind::Text)?
            .validate_scalar_range(scalars)?;
        if !self.value_publications(&value)?.is_empty() {
            return Err(EncodeError::InvalidOwnership);
        }
        self.push(AuthoredOperation::TextMarkAssign {
            container: container.map(operation_bytes),
            scalars: sorted_scalars(scalars)?,
            key: key.into(),
            value,
            affinity,
        })
    }

    pub fn text_mark_retract(
        &mut self,
        container: Option<&ContainerId>,
        scalars: &[ScalarId],
        key: impl Into<String>,
        affinity: TextMarkAffinity,
    ) -> Result<OperationId, EncodeError> {
        self.require(container, ContainerKind::Text)?
            .validate_scalar_range(scalars)?;
        self.push(AuthoredOperation::TextMarkRetract {
            container: container.map(operation_bytes),
            scalars: sorted_scalars(scalars)?,
            key: key.into(),
            affinity,
        })
    }

    pub fn text_retract(
        &mut self,
        container: Option<&ContainerId>,
        scalars: &[ScalarId],
    ) -> Result<OperationId, EncodeError> {
        let held = self.require(container, ContainerKind::Text)?;
        held.validate_scalar_range(scalars)?;
        let Container::Text(AuthorText { retracted, .. }) = held else {
            unreachable!("the container kind was checked")
        };
        let scalars = sorted_scalars(scalars)?;
        retracted.extend(scalars.iter().copied());
        self.push(AuthoredOperation::TextRetract {
            container: container.map(operation_bytes),
            scalars,
        })
    }

    pub fn finish(self) -> Result<AuthoredGroup, EncodeError> {
        if self.publications.values().any(|count| *count != 1) {
            return Err(EncodeError::InvalidOwnership);
        }
        for container in self.publications.keys() {
            let mut at = Some(container);
            let mut path = HashSet::new();
            while let Some(current) = at {
                if !path.insert(current) {
                    return Err(EncodeError::InvalidOwnership);
                }
                at = self.owners.get(current).and_then(Option::as_ref);
            }
        }
        let mut operations = self.operations;
        operations.extend(self.requirements);
        let frame = encode_group(&self.header, &operations)?;
        Ok(AuthoredGroup {
            group_id: self.group_id,
            operation_ids: self.operation_ids,
            frame,
        })
    }

    pub fn position_capture(
        &mut self,
        container: Option<&ContainerId>,
        parent: Option<&NodeId>,
        index: u64,
        affinity: PositionAffinity,
    ) -> Result<GroupPosition, EncodeError> {
        let index = usize::try_from(index).map_err(|_| EncodeError::InvalidReference)?;
        let held = self
            .container(container)
            .ok_or(EncodeError::InvalidReference)?;
        let kind = position_kind(held.kind())?;
        if kind != PositionKind::Tree && parent.is_some() {
            return Err(EncodeError::InvalidReference);
        }
        if parent.is_some_and(|node| !held.has_node(node)) {
            return Err(EncodeError::InvalidReference);
        }
        let parent = parent.map(node_bytes);
        let anchor = match kind {
            PositionKind::Sequence => {
                capture_anchor(held.sequence()?, index, affinity, PositionAnchor::Position)?
            }
            PositionKind::Text => capture_text_anchor(held.scalars()?, index, affinity)?,
            PositionKind::Tree => capture_anchor(
                held.siblings(parent)?,
                index,
                affinity,
                PositionAnchor::Position,
            )?,
        };
        Ok(GroupPosition {
            group_id: self.group_id,
            container: position_container(container),
            kind,
            parent,
            affinity,
            anchor,
        })
    }

    pub fn position_relative_id(
        &mut self,
        container: Option<&ContainerId>,
        parent: Option<&NodeId>,
        kind: PositionKind,
        position: &PositionId,
        affinity: PositionAffinity,
    ) -> Result<GroupPosition, EncodeError> {
        self.position_relative(
            container,
            parent,
            kind,
            PositionAnchor::Position(*position.operation().as_bytes()),
            affinity,
        )
    }

    pub fn position_relative_scalar(
        &mut self,
        container: Option<&ContainerId>,
        scalar: &ScalarId,
        affinity: PositionAffinity,
    ) -> Result<GroupPosition, EncodeError> {
        self.position_relative(
            container,
            None,
            PositionKind::Text,
            PositionAnchor::Scalar(scalar_bytes(scalar)?),
            affinity,
        )
    }

    fn position_relative(
        &mut self,
        container: Option<&ContainerId>,
        parent: Option<&NodeId>,
        kind: PositionKind,
        anchor: PositionAnchor,
        affinity: PositionAffinity,
    ) -> Result<GroupPosition, EncodeError> {
        let held = self.require(container, container_kind(kind))?;
        if kind != PositionKind::Tree && parent.is_some() {
            return Err(EncodeError::InvalidReference);
        }
        if parent.is_some_and(|node| !held.has_node(node)) {
            return Err(EncodeError::InvalidReference);
        }
        let parent = parent.map(node_bytes);
        let valid = match (kind, anchor) {
            (PositionKind::Sequence, PositionAnchor::Position(raw)) => {
                held.sequence()?.contains(&raw)
            }
            (PositionKind::Text, PositionAnchor::Scalar(raw)) => {
                held.scalars()?.iter().any(|candidate| *candidate == raw)
            }
            (PositionKind::Tree, PositionAnchor::Position(raw)) => {
                held.siblings(parent)?.contains(&raw)
            }
            _ => false,
        };
        if !valid {
            return Err(EncodeError::InvalidReference);
        }
        Ok(GroupPosition {
            group_id: self.group_id,
            container: position_container(container),
            kind,
            parent,
            affinity,
            anchor,
        })
    }

    pub fn position_end(
        &mut self,
        container: Option<&ContainerId>,
        parent: Option<&NodeId>,
        kind: PositionKind,
    ) -> Result<GroupPosition, EncodeError> {
        let held = self.require(container, container_kind(kind))?;
        let parent = parent.map(node_bytes);
        if kind == PositionKind::Tree {
            held.siblings(parent)?;
        }
        Ok(GroupPosition {
            group_id: self.group_id,
            container: position_container(container),
            kind,
            parent,
            affinity: PositionAffinity::Right,
            anchor: PositionAnchor::End,
        })
    }

    fn resolve_position(
        &mut self,
        container: Option<&ContainerId>,
        position: &GroupPosition,
        expected_kind: PositionKind,
    ) -> Result<PositionAnchor, EncodeError> {
        if position.group_id != self.group_id
            || position.container != position_container(container)
            || position.kind != expected_kind
        {
            return Err(EncodeError::InvalidReference);
        }
        let held = self.require(container, container_kind(expected_kind))?;
        match expected_kind {
            PositionKind::Sequence => {
                resolve_anchor(held.sequence()?, position, PositionAnchor::Position)
            }
            PositionKind::Text => resolve_text_anchor(held.scalars()?, position),
            PositionKind::Tree => resolve_anchor(
                held.siblings(position.parent)?,
                position,
                PositionAnchor::Position,
            ),
        }
    }

    fn value_publications(&self, value: &CanonicalValue) -> Result<Vec<ContainerId>, EncodeError> {
        value
            .validate()
            .map_err(|_| EncodeError::InvalidReference)?;
        let mut publications = Vec::new();
        self.collect_value_publications(value, &mut publications)?;
        Ok(publications)
    }

    fn collect_value_publications(
        &self,
        value: &CanonicalValue,
        publications: &mut Vec<ContainerId>,
    ) -> Result<(), EncodeError> {
        match value {
            CanonicalValue::Container { container_id, kind } => {
                let created = OperationId::decode(&parse_operation_text(container_id)?)
                    .map(ContainerId::from_operation)
                    .map_err(|_| EncodeError::InvalidReference)?;
                if !self.publications.contains_key(&created)
                    || self.containers[&Some(operation_bytes(&created))].kind() != *kind
                {
                    return Err(EncodeError::InvalidReference);
                }
                publications.push(created);
            }
            CanonicalValue::Array { items } => {
                for item in items {
                    self.collect_value_publications(item, publications)?;
                }
            }
            CanonicalValue::Object { entries } => {
                for entry in entries {
                    self.collect_value_publications(&entry.value, publications)?;
                }
            }
            CanonicalValue::Null
            | CanonicalValue::Boolean { .. }
            | CanonicalValue::String { .. }
            | CanonicalValue::Integer { .. }
            | CanonicalValue::Float { .. }
            | CanonicalValue::Bytes { .. } => {}
        }
        Ok(())
    }

    fn record_publications(&mut self, publications: &[ContainerId], owner: Option<&ContainerId>) {
        for container in publications {
            if let Some(count) = self.publications.get_mut(container) {
                *count += 1;
            }
            self.owners
                .entry(*container)
                .or_insert_with(|| owner.copied());
        }
    }

    fn created_container(&self, container: Option<&ContainerId>) -> Option<ContainerId> {
        container
            .filter(|container| self.publications.contains_key(*container))
            .copied()
    }
}

fn container_kind_tag(kind: ContainerKind) -> u8 {
    match kind {
        ContainerKind::Cell => 0,
        ContainerKind::Count => 1,
        ContainerKind::Set => 2,
        ContainerKind::Map => 3,
        ContainerKind::Sequence => 4,
        ContainerKind::Text => 5,
        ContainerKind::Tree => 6,
    }
}

const fn container_kind(kind: PositionKind) -> ContainerKind {
    match kind {
        PositionKind::Sequence => ContainerKind::Sequence,
        PositionKind::Text => ContainerKind::Text,
        PositionKind::Tree => ContainerKind::Tree,
    }
}

const fn position_kind(kind: ContainerKind) -> Result<PositionKind, EncodeError> {
    match kind {
        ContainerKind::Sequence => Ok(PositionKind::Sequence),
        ContainerKind::Text => Ok(PositionKind::Text),
        ContainerKind::Tree => Ok(PositionKind::Tree),
        _ => Err(EncodeError::InvalidReference),
    }
}

fn position_container(container: Option<&ContainerId>) -> PositionContainer {
    container.map_or(PositionContainer::Root, |container| {
        PositionContainer::Dynamic(operation_bytes(container))
    })
}

fn operation_bytes(container: &ContainerId) -> RawPosition {
    *container.operation().as_bytes()
}

fn scope(container: Option<&ContainerId>) -> Scope {
    container.map(operation_bytes)
}

fn scalar_raw(scalar: &ScalarId) -> RawScalar {
    let mut raw = [0; 27];
    raw[..25].copy_from_slice(scalar.operation_id.as_bytes());
    raw[25..].copy_from_slice(&scalar.scalar_offset.to_be_bytes());
    raw
}

fn node_bytes(node: &NodeId) -> [u8; 25] {
    *node.operation().as_bytes()
}

fn node_from_raw(raw: &RawPosition) -> Result<NodeId, EncodeError> {
    OperationId::decode(raw)
        .map(NodeId::from_operation)
        .map_err(|_| EncodeError::InvalidReference)
}

fn scalar_bytes(scalar: &ScalarId) -> Result<[u8; 27], EncodeError> {
    EncodedScalarId::from_scalar_id(scalar)
        .map(|encoded| *encoded.as_bytes())
        .map_err(|_| EncodeError::ScalarOffsetOverflow)
}

fn sorted_scalars(scalars: &[ScalarId]) -> Result<Vec<[u8; 27]>, EncodeError> {
    let mut encoded = scalars
        .iter()
        .map(scalar_bytes)
        .collect::<Result<Vec<_>, _>>()?;
    encoded.sort_unstable();
    Ok(encoded)
}

fn operation_text(operation: &OperationId) -> String {
    let group = operation.group();
    format!(
        "{}:{}:{}",
        hex(group.actor().as_bytes()),
        group.counter(),
        operation.ordinal()
    )
}

/// The raw operation identity a position or node names in text form, if well formed.
#[must_use]
pub fn raw_position(value: &str) -> Option<RawPosition> {
    parse_operation_text(value).ok()
}

/// The raw scalar identity `operation/offset` names in text form, if well formed.
#[must_use]
pub fn raw_scalar(value: &str) -> Option<RawScalar> {
    let (operation, offset) = value.split_once('/')?;
    let offset = offset.parse::<u16>().ok()?;
    let raw = raw_scalar_at(&parse_operation_text(operation).ok()?, usize::from(offset))?;
    (scalar_text(&raw)? == value).then_some(raw)
}

/// The raw scalar `offset` scalars into the text `operation` inserted, if the offset fits.
#[must_use]
pub fn raw_scalar_at(operation: &RawPosition, offset: usize) -> Option<RawScalar> {
    let offset = u16::try_from(offset)
        .ok()
        .filter(|offset| *offset <= MAX_SCALAR_OFFSET)?;
    let mut raw = [0; 27];
    raw[..25].copy_from_slice(operation);
    raw[25..].copy_from_slice(&offset.to_be_bytes());
    Some(raw)
}

/// The text form of a raw scalar, `operation/offset`.
#[must_use]
pub fn scalar_text(raw: &RawScalar) -> Option<String> {
    let operation = OperationId::decode(&raw[..25]).ok()?;
    let offset = u16::from_be_bytes([raw[25], raw[26]]);
    Some(format!("{}/{offset}", operation_text(&operation)))
}

fn parse_operation_text(value: &str) -> Result<RawPosition, EncodeError> {
    let mut parts = value.split(':');
    let (Some(actor), Some(counter), Some(ordinal), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(EncodeError::InvalidReference);
    };
    let actor = decode_hex_array::<16>(actor).map_err(|_| EncodeError::InvalidReference)?;
    if actor.iter().all(|byte| *byte == 0) {
        return Err(EncodeError::InvalidReference);
    }
    let counter = counter
        .parse::<u64>()
        .map_err(|_| EncodeError::InvalidReference)?;
    let ordinal = ordinal
        .parse::<u8>()
        .map_err(|_| EncodeError::InvalidReference)?;
    let mut raw = [0; 25];
    raw[..16].copy_from_slice(&actor);
    raw[16..24].copy_from_slice(&counter.to_be_bytes());
    raw[24] = ordinal;
    if operation_text(&OperationId::decode(&raw).map_err(|_| EncodeError::InvalidReference)?)
        != value
    {
        return Err(EncodeError::InvalidReference);
    }
    Ok(raw)
}

fn capture_anchor<T: Copy>(
    order: &[T],
    index: usize,
    affinity: PositionAffinity,
    identity: impl Fn(T) -> PositionAnchor,
) -> Result<PositionAnchor, EncodeError> {
    if index > order.len() {
        return Err(EncodeError::InvalidReference);
    }
    Ok(match affinity {
        PositionAffinity::Left if index == 0 => PositionAnchor::Start,
        PositionAffinity::Left => identity(order[index - 1]),
        PositionAffinity::Right if index == order.len() => PositionAnchor::End,
        PositionAffinity::Right => identity(order[index]),
    })
}

fn capture_text_anchor(
    order: &PersistentVector<RawScalar>,
    index: usize,
    affinity: PositionAffinity,
) -> Result<PositionAnchor, EncodeError> {
    if index > order.len() {
        return Err(EncodeError::InvalidReference);
    }
    Ok(match affinity {
        PositionAffinity::Left if index == 0 => PositionAnchor::Start,
        PositionAffinity::Left => PositionAnchor::Scalar(order[index - 1]),
        PositionAffinity::Right if index == order.len() => PositionAnchor::End,
        PositionAffinity::Right => PositionAnchor::Scalar(order[index]),
    })
}

fn resolve_text_anchor(
    order: &PersistentVector<RawScalar>,
    position: &GroupPosition,
) -> Result<PositionAnchor, EncodeError> {
    match position.affinity {
        PositionAffinity::Left => match position.anchor {
            PositionAnchor::Start => Ok(PositionAnchor::Start),
            PositionAnchor::Scalar(raw) if order.iter().any(|item| *item == raw) => {
                Ok(PositionAnchor::Scalar(raw))
            }
            _ => Err(EncodeError::InvalidReference),
        },
        PositionAffinity::Right => match position.anchor {
            PositionAnchor::End => Ok(order
                .back()
                .copied()
                .map_or(PositionAnchor::Start, PositionAnchor::Scalar)),
            PositionAnchor::Scalar(raw) => {
                let index = order
                    .iter()
                    .position(|item| *item == raw)
                    .ok_or(EncodeError::InvalidReference)?;
                Ok(index.checked_sub(1).map_or(PositionAnchor::Start, |index| {
                    PositionAnchor::Scalar(order[index])
                }))
            }
            _ => Err(EncodeError::InvalidReference),
        },
    }
}

fn resolve_anchor<T: Copy>(
    order: &[T],
    position: &GroupPosition,
    identity: impl Fn(T) -> PositionAnchor,
) -> Result<PositionAnchor, EncodeError> {
    match position.affinity {
        PositionAffinity::Left => match &position.anchor {
            PositionAnchor::Start => Ok(PositionAnchor::Start),
            anchor if order.iter().any(|item| identity(*item) == *anchor) => Ok(*anchor),
            _ => Err(EncodeError::InvalidReference),
        },
        PositionAffinity::Right => match &position.anchor {
            PositionAnchor::End => Ok(order
                .last()
                .copied()
                .map_or(PositionAnchor::Start, &identity)),
            anchor => {
                let index = order
                    .iter()
                    .position(|item| identity(*item) == *anchor)
                    .ok_or(EncodeError::InvalidReference)?;
                Ok(index
                    .checked_sub(1)
                    .map_or(PositionAnchor::Start, |index| identity(order[index])))
            }
        },
    }
}
