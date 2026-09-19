use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::bytes::{decode_hex_array, hex};
use crate::encode::{encode_group, AuthoredOperation, EncodeError, GroupHeader};
use crate::identity::{ActorId, EncodedScalarId};
use crate::protocol::{
    CanonicalValue, ContainerKind, Operation as ProtocolOperation, TextMarkAffinity,
};
use crate::token::{
    encode_position_token, PositionAffinity, PositionAnchor, PositionContainer, PositionKind,
    PositionTokenValue,
};
use crate::{ContainerId, ElementId, GroupId, NodeId, OperationId, PositionId, ScalarId};

const MAX_SCALAR_OFFSET: u16 = 32_767;
pub type RawPosition = [u8; 25];
pub type RawScalar = [u8; 27];
type TreeScope = (String, Option<RawPosition>);
type TreeOrder = HashMap<TreeScope, Vec<RawPosition>>;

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
        encode_position_token(&PositionTokenValue {
            field_lineage_key,
            epoch,
            container: self.container,
            kind: self.kind,
            parent: self.parent,
            affinity: self.affinity,
            anchor: self.anchor,
        })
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
    fn scalars(&self, container: &str) -> Option<Vec<RawScalar>>;
    fn sequence(&self, container: &str) -> Option<Vec<RawPosition>>;
    fn tree(&self, container: &str) -> Option<AuthorTree>;
}

/// A tree container as an author sees it: its nodes and the order of children under each parent.
pub struct AuthorTree {
    pub nodes: HashSet<RawPosition>,
    pub children: HashMap<Option<RawPosition>, Vec<RawPosition>>,
}

pub struct GroupAuthorView {
    root_kind: ContainerKind,
    containers: HashMap<String, ContainerKind>,
    nodes: HashMap<String, HashSet<RawPosition>>,
    sequence_order: HashMap<String, Vec<RawPosition>>,
    tree_order: TreeOrder,
    scalars: HashMap<String, Vec<RawScalar>>,
    capsule_observation: Option<serde_json::Value>,
    source: Option<std::sync::Arc<dyn AuthorSource>>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct GroupAuthorCapsule {
    actor: [u8; 16],
    counter: u64,
    epoch: u64,
    context_root: [u8; 32],
    #[serde(default)]
    context: Vec<CapsuleLeaf>,
    root_kind: ContainerKind,
    observation: serde_json::Value,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CapsuleLeaf {
    actor: [u8; 16],
    through_counter: u64,
    terminal_height: u64,
}

impl GroupAuthorView {
    /// A view that reads each container from `source` the first time the group touches it.
    pub fn from_source(root_kind: ContainerKind, source: std::sync::Arc<dyn AuthorSource>) -> Self {
        Self {
            root_kind,
            containers: HashMap::new(),
            nodes: HashMap::new(),
            sequence_order: HashMap::new(),
            tree_order: HashMap::new(),
            scalars: HashMap::new(),
            capsule_observation: None,
            source: Some(source),
        }
    }

    pub fn from_observation(
        root_kind: ContainerKind,
        observation: &serde_json::Value,
    ) -> Result<Self, EncodeError> {
        Self::from_observation_with_capsule(root_kind, observation, true)
    }

    pub fn from_execution_observation(
        root_kind: ContainerKind,
        observation: &serde_json::Value,
    ) -> Result<Self, EncodeError> {
        Self::from_observation_with_capsule(root_kind, observation, false)
    }

    fn from_observation_with_capsule(
        root_kind: ContainerKind,
        observation: &serde_json::Value,
        retain_capsule: bool,
    ) -> Result<Self, EncodeError> {
        let entries = observation
            .as_object()
            .ok_or(EncodeError::InvalidReference)?;
        let mut view = Self {
            root_kind,
            containers: HashMap::new(),
            nodes: HashMap::new(),
            sequence_order: HashMap::new(),
            tree_order: HashMap::new(),
            scalars: HashMap::new(),
            capsule_observation: retain_capsule.then(|| observation.clone()),
            source: None,
        };
        for (container_id, value) in entries {
            let kind = observed_kind(value).ok_or(EncodeError::InvalidReference)?;
            if container_id.is_empty() {
                if kind != root_kind {
                    return Err(EncodeError::InvalidReference);
                }
            } else {
                parse_operation_text(container_id)?;
                view.containers.insert(container_id.clone(), kind);
            }
            match kind {
                ContainerKind::Tree => {
                    let mut nodes = HashSet::new();
                    collect_observed_tree(
                        container_id,
                        value.get("roots"),
                        &mut nodes,
                        &mut view.tree_order,
                    )?;
                    view.nodes.insert(container_id.clone(), nodes);
                }
                ContainerKind::Sequence => {
                    let elements = value
                        .get("elements")
                        .and_then(serde_json::Value::as_array)
                        .ok_or(EncodeError::InvalidReference)?
                        .iter()
                        .map(|element| {
                            element
                                .get("id")
                                .and_then(serde_json::Value::as_str)
                                .ok_or(EncodeError::InvalidReference)
                                .and_then(parse_operation_text)
                        })
                        .collect::<Result<_, _>>()?;
                    view.sequence_order.insert(container_id.clone(), elements);
                }
                ContainerKind::Text => {
                    let scalars = value
                        .get("scalars")
                        .and_then(serde_json::Value::as_array)
                        .ok_or(EncodeError::InvalidReference)?
                        .iter()
                        .map(|scalar| {
                            scalar
                                .as_str()
                                .ok_or(EncodeError::InvalidReference)
                                .and_then(parse_scalar_text)
                        })
                        .collect::<Result<_, _>>()?;
                    view.scalars.insert(container_id.clone(), scalars);
                }
                ContainerKind::Register
                | ContainerKind::Count
                | ContainerKind::Set
                | ContainerKind::Map => {}
            }
        }
        Ok(view)
    }
}

impl AuthoredGroup {
    #[must_use]
    pub fn frame(&self) -> &[u8] {
        &self.frame
    }
}

pub fn author_visibility_group(
    header: &GroupHeader,
    target: &GroupId,
    visible: bool,
) -> Result<AuthoredGroup, EncodeError> {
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
    Ok(AuthoredGroup {
        group_id,
        operation_ids: vec![operation_id],
        frame,
    })
}

pub struct GroupAuthor {
    header: GroupHeader,
    group_id: GroupId,
    operations: Vec<AuthoredOperation>,
    operation_ids: Vec<OperationId>,
    containers: HashMap<ContainerId, ContainerKind>,
    container_text: HashMap<String, ContainerId>,
    publications: HashMap<ContainerId, usize>,
    owners: HashMap<ContainerId, Option<ContainerId>>,
    nodes: HashMap<String, HashSet<NodeId>>,
    sequence_order: HashMap<String, Vec<RawPosition>>,
    sequence_placements: HashMap<String, HashMap<RawPosition, RawPosition>>,
    tree_order: TreeOrder,
    tree_placements: HashMap<String, HashMap<RawPosition, RawPosition>>,
    scalar_order: HashMap<String, Vec<RawScalar>>,
    /// Containers already read from the view's source into the orders above.
    loaded: HashSet<String>,
    view: GroupAuthorView,
}

impl GroupAuthor {
    pub fn new(header: GroupHeader, view: GroupAuthorView) -> Result<Self, EncodeError> {
        let actor = ActorId::decode(&header.actor).map_err(|_| EncodeError::InvalidReference)?;
        let nodes = view
            .nodes
            .iter()
            .map(|(container, nodes)| {
                let nodes = nodes
                    .iter()
                    .map(|raw| {
                        OperationId::decode(raw)
                            .map(NodeId::from_operation)
                            .map_err(|_| EncodeError::InvalidReference)
                    })
                    .collect::<Result<_, _>>()?;
                Ok((container.clone(), nodes))
            })
            .collect::<Result<_, EncodeError>>()?;
        let mut sequence_order = view.sequence_order.clone();
        let mut tree_order = view.tree_order.clone();
        let mut scalar_order = view.scalars.clone();
        let mut sequence_placements = HashMap::new();
        for (container, order) in &sequence_order {
            sequence_placements.insert(
                container.clone(),
                order
                    .iter()
                    .map(|position| (*position, *position))
                    .collect(),
            );
        }
        let mut tree_placements = HashMap::new();
        for ((container, _), order) in &tree_order {
            tree_placements
                .entry(container.clone())
                .or_insert_with(HashMap::new)
                .extend(order.iter().map(|position| (*position, *position)));
        }
        match view.root_kind {
            ContainerKind::Sequence => {
                sequence_order.entry(String::new()).or_default();
            }
            ContainerKind::Text => {
                scalar_order.entry(String::new()).or_default();
            }
            ContainerKind::Tree => {
                tree_order.entry((String::new(), None)).or_default();
            }
            ContainerKind::Register
            | ContainerKind::Count
            | ContainerKind::Set
            | ContainerKind::Map => {}
        }
        let group_id = GroupId::from_parts(actor, header.counter);
        Ok(Self {
            header,
            group_id,
            operations: Vec::new(),
            operation_ids: Vec::new(),
            containers: HashMap::new(),
            container_text: HashMap::new(),
            publications: HashMap::new(),
            owners: HashMap::new(),
            nodes,
            sequence_order,
            sequence_placements,
            tree_order,
            tree_placements,
            scalar_order,
            loaded: HashSet::new(),
            view,
        })
    }

    /// Read a container's order from the view's source before the group first touches it. A
    /// container this group created, or one already read, is left as it is.
    fn load(&mut self, container: Option<&ContainerId>) {
        let Some(source) = self.view.source.clone() else {
            return;
        };
        if container.is_some_and(|container| self.containers.contains_key(container)) {
            return;
        }
        let key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        if !self.loaded.insert(key.clone()) {
            return;
        }
        let kind = if key.is_empty() {
            self.view.root_kind
        } else {
            let Some(kind) = source.container_kind(&key) else {
                return;
            };
            self.view.containers.insert(key.clone(), kind);
            kind
        };
        match kind {
            ContainerKind::Text => {
                let scalars = source.scalars(&key).unwrap_or_default();
                self.scalar_order.insert(key, scalars);
            }
            ContainerKind::Sequence => {
                let order = source.sequence(&key).unwrap_or_default();
                self.sequence_placements.insert(
                    key.clone(),
                    order
                        .iter()
                        .map(|position| (*position, *position))
                        .collect(),
                );
                self.sequence_order.insert(key, order);
            }
            ContainerKind::Tree => {
                let tree = source.tree(&key).unwrap_or_else(|| AuthorTree {
                    nodes: HashSet::new(),
                    children: HashMap::new(),
                });
                let placements = self.tree_placements.entry(key.clone()).or_default();
                for order in tree.children.values() {
                    placements.extend(order.iter().map(|position| (*position, *position)));
                }
                self.tree_order.entry((key.clone(), None)).or_default();
                for (parent, order) in tree.children {
                    self.tree_order.insert((key.clone(), parent), order);
                }
                self.nodes.insert(
                    key,
                    tree.nodes
                        .iter()
                        .filter_map(|raw| OperationId::decode(raw).ok().map(NodeId::from_operation))
                        .collect(),
                );
            }
            ContainerKind::Register
            | ContainerKind::Count
            | ContainerKind::Set
            | ContainerKind::Map => {}
        }
    }

    pub fn capsule(&self) -> Result<Vec<u8>, EncodeError> {
        if !self.operations.is_empty() {
            return Err(EncodeError::InvalidReference);
        }
        serde_json::to_vec(&GroupAuthorCapsule {
            actor: self.header.actor,
            counter: self.header.counter,
            epoch: self.header.epoch,
            context_root: self.header.context_root,
            context: self
                .header
                .context
                .iter()
                .map(|leaf| CapsuleLeaf {
                    actor: leaf.actor,
                    through_counter: leaf.through_counter,
                    terminal_height: leaf.terminal_height,
                })
                .collect(),
            root_kind: self.view.root_kind,
            observation: self
                .view
                .capsule_observation
                .clone()
                .ok_or(EncodeError::InvalidReference)?,
        })
        .map_err(|_| EncodeError::InvalidReference)
    }

    pub fn from_capsule(bytes: &[u8]) -> Result<Self, EncodeError> {
        let capsule = serde_json::from_slice::<GroupAuthorCapsule>(bytes)
            .map_err(|_| EncodeError::InvalidReference)?;
        Self::new(
            GroupHeader {
                actor: capsule.actor,
                counter: capsule.counter,
                epoch: capsule.epoch,
                context_root: capsule.context_root,
                context: capsule
                    .context
                    .iter()
                    .map(|leaf| crate::checkpoint::ActorClockLeaf {
                        actor: leaf.actor,
                        through_counter: leaf.through_counter,
                        terminal_height: leaf.terminal_height,
                    })
                    .collect(),
            },
            GroupAuthorView::from_observation(capsule.root_kind, &capsule.observation)?,
        )
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the exhaustive protocol operation replay keeps every admitted variant in one audit table"
    )]
    pub fn validate_frame(mut self, frame: &[u8]) -> Result<AuthoredGroup, EncodeError> {
        let decoded = crate::decode_group(frame).map_err(|_| EncodeError::InvalidReference)?;
        let expected_group = format!("{}:{}", hex(&self.header.actor), self.header.counter);
        if decoded.id != expected_group
            || decoded.actor_id != hex(&self.header.actor)
            || decoded.counter != self.header.counter.to_string()
            || decoded.epoch != self.header.epoch.to_string()
            || decoded.context_root != Some(self.header.context_root)
            || decoded.context != self.header.context
            || !decoded.dependency_group_ids.is_empty()
        {
            return Err(EncodeError::InvalidReference);
        }
        for operation in decoded.operations {
            let expected_id = operation.id().to_owned();
            let actual_id = match operation {
                ProtocolOperation::ContainerCreate { kind, .. } => {
                    operation_text(self.container_create(kind)?.operation())
                }
                ProtocolOperation::RegisterAssign {
                    container_id,
                    value,
                    ..
                } => operation_text(
                    &self.register_assign(container(&container_id)?.as_ref(), value)?,
                ),
                ProtocolOperation::CountAdd {
                    container_id,
                    delta,
                    ..
                } => operation_text(&self.count_add(container(&container_id)?.as_ref(), delta)?),
                ProtocolOperation::SetAdd {
                    container_id,
                    value,
                    ..
                } => operation_text(&self.set_add(container(&container_id)?.as_ref(), value)?),
                ProtocolOperation::SetRetract {
                    container_id,
                    value,
                    ..
                } => operation_text(&self.set_retract(container(&container_id)?.as_ref(), value)?),
                ProtocolOperation::MapAssign {
                    container_id,
                    key,
                    value,
                    ..
                } => operation_text(&self.map_assign(
                    container(&container_id)?.as_ref(),
                    key,
                    value,
                )?),
                ProtocolOperation::MapRetract {
                    container_id, key, ..
                } => operation_text(&self.map_retract(container(&container_id)?.as_ref(), key)?),
                ProtocolOperation::SequenceInsert {
                    container_id,
                    element_id,
                    after_position_id,
                    value,
                    ..
                } => {
                    let container = container(&container_id)?;
                    let after = after_position_id.as_deref().map(element).transpose()?;
                    let position = self.replay_position(
                        container.as_ref(),
                        PositionKind::Sequence,
                        None,
                        after.as_ref().map(operation_bytes_from_element),
                    );
                    let inserted = self.sequence_insert_at(container.as_ref(), &position, value)?;
                    if operation_text(inserted.operation()) != element_id {
                        return Err(EncodeError::InvalidReference);
                    }
                    operation_text(inserted.operation())
                }
                ProtocolOperation::SequenceMove {
                    container_id,
                    element_id,
                    after_position_id,
                    ..
                } => {
                    let container = container(&container_id)?;
                    let selected_element = element(&element_id)?;
                    let after = after_position_id.as_deref().map(element).transpose()?;
                    let position = self.replay_position(
                        container.as_ref(),
                        PositionKind::Sequence,
                        None,
                        after.as_ref().map(operation_bytes_from_element),
                    );
                    operation_text(&self.sequence_move_at(
                        container.as_ref(),
                        &selected_element,
                        &position,
                    )?)
                }
                ProtocolOperation::SequenceRetract {
                    container_id,
                    element_id,
                    ..
                } => operation_text(&self.sequence_retract(
                    container(&container_id)?.as_ref(),
                    &element(&element_id)?,
                )?),
                ProtocolOperation::TextInsert {
                    container_id,
                    after_scalar_id,
                    text,
                    ..
                } => operation_text(
                    &self
                        .text_insert_raw(
                            container(&container_id)?.as_ref(),
                            after_scalar_id.as_deref().map(scalar).transpose()?.as_ref(),
                            text,
                        )?
                        .operation_id,
                ),
                ProtocolOperation::TextRetract {
                    container_id,
                    scalar_ids,
                    ..
                } => operation_text(
                    &self
                        .text_retract(container(&container_id)?.as_ref(), &scalars(&scalar_ids)?)?,
                ),
                ProtocolOperation::TextMarkAssign {
                    container_id,
                    scalar_ids,
                    key,
                    value,
                    affinity,
                    ..
                } => operation_text(&self.text_mark_assign(
                    container(&container_id)?.as_ref(),
                    &scalars(&scalar_ids)?,
                    key,
                    value,
                    affinity.ok_or(EncodeError::InvalidReference)?,
                )?),
                ProtocolOperation::TextMarkRetract {
                    container_id,
                    scalar_ids,
                    key,
                    affinity,
                    ..
                } => operation_text(&self.text_mark_retract(
                    container(&container_id)?.as_ref(),
                    &scalars(&scalar_ids)?,
                    key,
                    affinity.ok_or(EncodeError::InvalidReference)?,
                )?),
                ProtocolOperation::TreeInsert {
                    container_id,
                    node_id,
                    parent_node_id,
                    after_position_id,
                    value,
                    ..
                } => {
                    let container = container(&container_id)?;
                    let parent = parent_node_id.as_deref().map(node).transpose()?;
                    let after = after_position_id.as_deref().map(node).transpose()?;
                    let position = self.replay_position(
                        container.as_ref(),
                        PositionKind::Tree,
                        parent.as_ref().map(node_bytes),
                        after.as_ref().map(node_bytes),
                    );
                    let inserted = self.tree_insert_at(container.as_ref(), &position, value)?;
                    if operation_text(inserted.operation()) != node_id {
                        return Err(EncodeError::InvalidReference);
                    }
                    operation_text(inserted.operation())
                }
                ProtocolOperation::TreeMove {
                    container_id,
                    node_id,
                    parent_node_id,
                    after_position_id,
                    ..
                } => {
                    let container = container(&container_id)?;
                    let selected_node = node(&node_id)?;
                    let parent = parent_node_id.as_deref().map(node).transpose()?;
                    let after = after_position_id.as_deref().map(node).transpose()?;
                    let position = self.replay_position(
                        container.as_ref(),
                        PositionKind::Tree,
                        parent.as_ref().map(node_bytes),
                        after.as_ref().map(node_bytes),
                    );
                    operation_text(&self.tree_move_at(
                        container.as_ref(),
                        &selected_node,
                        &position,
                    )?)
                }
                ProtocolOperation::TreeRetract {
                    container_id,
                    node_id,
                    ..
                } => operation_text(
                    &self.tree_retract(container(&container_id)?.as_ref(), &node(&node_id)?)?,
                ),
                ProtocolOperation::GroupVisibilityAssign { .. } => {
                    return Err(EncodeError::InvalidReference);
                }
            };
            if actual_id != expected_id {
                return Err(EncodeError::InvalidReference);
            }
        }
        let authored = self.finish()?;
        if authored.frame() != frame {
            return Err(EncodeError::InvalidReference);
        }
        Ok(authored)
    }

    fn replay_position(
        &self,
        container: Option<&ContainerId>,
        kind: PositionKind,
        parent: Option<RawPosition>,
        after: Option<RawPosition>,
    ) -> GroupPosition {
        GroupPosition {
            group_id: self.group_id,
            container: container.map_or(PositionContainer::Root, |container| {
                PositionContainer::Dynamic(operation_bytes(container))
            }),
            kind,
            parent,
            affinity: PositionAffinity::Left,
            anchor: after.map_or(PositionAnchor::Start, PositionAnchor::Position),
        }
    }

    #[must_use]
    pub const fn group_id(&self) -> &GroupId {
        &self.group_id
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
        self.containers.insert(container, kind);
        self.container_text
            .insert(operation_text(container.operation()), container);
        self.publications.insert(container, 0);
        let key = operation_text(container.operation());
        match kind {
            ContainerKind::Sequence => {
                self.sequence_order.insert(key, Vec::new());
                self.sequence_placements
                    .insert(operation_text(container.operation()), HashMap::new());
            }
            ContainerKind::Text => {
                self.scalar_order.insert(key, Vec::new());
            }
            ContainerKind::Tree => {
                self.nodes.entry(key.clone()).or_default();
                self.tree_order.insert((key, None), Vec::new());
                self.tree_placements
                    .insert(operation_text(container.operation()), HashMap::new());
            }
            ContainerKind::Register
            | ContainerKind::Count
            | ContainerKind::Set
            | ContainerKind::Map => {}
        }
        Ok(container)
    }

    pub fn container_value(&self, container: &ContainerId) -> Result<CanonicalValue, EncodeError> {
        let kind = self
            .containers
            .get(container)
            .copied()
            .ok_or(EncodeError::InvalidReference)?;
        Ok(CanonicalValue::Container {
            container_id: operation_text(container.operation()),
            kind,
        })
    }

    pub fn map_assign(
        &mut self,
        container: Option<&ContainerId>,
        key: impl Into<String>,
        value: CanonicalValue,
    ) -> Result<OperationId, EncodeError> {
        self.require_container_kind(container, ContainerKind::Map)?;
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

    pub fn register_assign(
        &mut self,
        container: Option<&ContainerId>,
        value: CanonicalValue,
    ) -> Result<OperationId, EncodeError> {
        self.require_container_kind(container, ContainerKind::Register)?;
        let publications = self.value_publications(&value)?;
        let owner = self.created_container(container);
        let operation = self.push(AuthoredOperation::RegisterAssign {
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
        self.require_container_kind(container, ContainerKind::Count)?;
        let delta = delta.into();
        CanonicalValue::Integer {
            value: delta.clone(),
        }
        .validate()
        .map_err(|_| EncodeError::InvalidReference)?;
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
        self.require_container_kind(container, ContainerKind::Set)?;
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
        self.require_container_kind(container, ContainerKind::Set)?;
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
        self.require_container_kind(container, ContainerKind::Map)?;
        self.push(AuthoredOperation::MapRetract {
            container: container.map(operation_bytes),
            key: key.into(),
        })
    }

    pub fn tree_insert(
        &mut self,
        container: &ContainerId,
        parent: Option<&NodeId>,
        after: Option<&NodeId>,
        value: CanonicalValue,
    ) -> Result<NodeId, EncodeError> {
        self.tree_insert_raw(Some(container), parent, after, value)
    }

    fn tree_insert_raw(
        &mut self,
        container: Option<&ContainerId>,
        parent: Option<&NodeId>,
        after: Option<&NodeId>,
        value: CanonicalValue,
    ) -> Result<NodeId, EncodeError> {
        self.require_container_kind(container, ContainerKind::Tree)?;
        let container_text = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        if parent.is_some_and(|node| !self.node_belongs(&container_text, node)) {
            return Err(EncodeError::InvalidReference);
        }
        let parent_raw = parent.map(node_bytes);
        let scope = (container_text.clone(), parent_raw);
        let insertion_index = match after {
            Some(node) => self
                .tree_order
                .get(&scope)
                .and_then(|order| {
                    order
                        .iter()
                        .position(|candidate| *candidate == node_bytes(node))
                })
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
        self.nodes
            .entry(container_text.clone())
            .or_default()
            .insert(node);
        self.tree_placements
            .entry(container_text.clone())
            .or_default()
            .insert(node_bytes(&node), node_bytes(&node));
        self.tree_order
            .entry(scope)
            .or_default()
            .insert(insertion_index, node_bytes(&node));
        self.tree_order
            .entry((container_text, Some(node_bytes(&node))))
            .or_default();
        Ok(node)
    }

    pub fn sequence_insert_at(
        &mut self,
        container: Option<&ContainerId>,
        position: &GroupPosition,
        value: CanonicalValue,
    ) -> Result<crate::ElementId, EncodeError> {
        let after = self.resolve_position(container, position, PositionKind::Sequence)?;
        let after = match after {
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
        let key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        let order = self
            .sequence_order
            .get_mut(&key)
            .ok_or(EncodeError::InvalidReference)?;
        let insertion_index = after
            .map_or(Some(0), |anchor| {
                order
                    .iter()
                    .position(|candidate| candidate == &anchor)
                    .map(|index| index + 1)
            })
            .ok_or(EncodeError::InvalidReference)?;
        let position = *element.operation().as_bytes();
        order.insert(insertion_index, position);
        self.sequence_placements
            .entry(key)
            .or_default()
            .insert(position, position);
        Ok(element)
    }

    pub fn sequence_move_at(
        &mut self,
        container: Option<&ContainerId>,
        element: &ElementId,
        position: &GroupPosition,
    ) -> Result<OperationId, EncodeError> {
        self.require_container_kind(container, ContainerKind::Sequence)?;
        let after = self.resolve_position(container, position, PositionKind::Sequence)?;
        let after = match after {
            PositionAnchor::Start => None,
            PositionAnchor::Position(raw) => Some(raw),
            PositionAnchor::End | PositionAnchor::Scalar(_) => {
                return Err(EncodeError::InvalidReference);
            }
        };
        let key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        let element_raw = *element.operation().as_bytes();
        let order = self
            .sequence_order
            .get(&key)
            .ok_or(EncodeError::InvalidReference)?;
        let placements = self
            .sequence_placements
            .get(&key)
            .ok_or(EncodeError::InvalidReference)?;
        let current = order
            .iter()
            .position(|placement| placements.get(placement) == Some(&element_raw))
            .ok_or(EncodeError::InvalidReference)?;
        if after == Some(order[current]) {
            return Err(EncodeError::InvalidReference);
        }
        let operation = self.push(AuthoredOperation::SequenceMove {
            container: container.map(operation_bytes),
            element: element_raw,
            after,
        })?;
        let order = self
            .sequence_order
            .get_mut(&key)
            .expect("validated sequence order");
        order.remove(current);
        let insertion_index = after
            .map_or(Some(0), |anchor| {
                order
                    .iter()
                    .position(|candidate| candidate == &anchor)
                    .map(|index| index + 1)
            })
            .ok_or(EncodeError::InvalidReference)?;
        let placement = *operation.as_bytes();
        order.insert(insertion_index, placement);
        self.sequence_placements
            .entry(key)
            .or_default()
            .insert(placement, element_raw);
        Ok(operation)
    }

    pub fn sequence_retract(
        &mut self,
        container: Option<&ContainerId>,
        element: &ElementId,
    ) -> Result<OperationId, EncodeError> {
        self.require_container_kind(container, ContainerKind::Sequence)?;
        let key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        let element_raw = *element.operation().as_bytes();
        let order = self
            .sequence_order
            .get(&key)
            .ok_or(EncodeError::InvalidReference)?;
        let placements = self
            .sequence_placements
            .get(&key)
            .cloned()
            .ok_or(EncodeError::InvalidReference)?;
        if !order
            .iter()
            .any(|placement| placements.get(placement) == Some(&element_raw))
        {
            return Err(EncodeError::InvalidReference);
        }
        let operation = self.push(AuthoredOperation::SequenceRetract {
            container: container.map(operation_bytes),
            element: element_raw,
        })?;
        self.sequence_order
            .get_mut(&key)
            .expect("validated sequence order")
            .retain(|placement| placements.get(placement) != Some(&element_raw));
        Ok(operation)
    }

    pub fn text_insert(
        &mut self,
        container: &ContainerId,
        after: Option<&ScalarId>,
        text: impl Into<String>,
    ) -> Result<TextInsertion, EncodeError> {
        self.text_insert_raw(Some(container), after, text)
    }

    pub fn text_insert_root(
        &mut self,
        after: Option<&ScalarId>,
        text: impl Into<String>,
    ) -> Result<TextInsertion, EncodeError> {
        self.text_insert_raw(None, after, text)
    }

    fn text_insert_raw(
        &mut self,
        container: Option<&ContainerId>,
        after: Option<&ScalarId>,
        text: impl Into<String>,
    ) -> Result<TextInsertion, EncodeError> {
        self.require_container_kind(container, ContainerKind::Text)?;
        let container_text = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        let insertion_index = match after {
            Some(scalar) => self
                .scalar_position(&container_text, scalar)
                .map(|position| position + 1)
                .ok_or(EncodeError::InvalidReference)?,
            None => 0,
        };
        let text = text.into();
        let scalar_count = text.chars().count();
        if scalar_count == 0 {
            return Err(EncodeError::EmptyText);
        }
        if scalar_count - 1 > usize::from(MAX_SCALAR_OFFSET) {
            return Err(EncodeError::ScalarOffsetOverflow);
        }
        let after = after.map(scalar_bytes).transpose()?;
        let operation_id = self.push(AuthoredOperation::TextInsert {
            container: container.map(operation_bytes),
            after,
            text,
        })?;
        let scalars = (0..scalar_count)
            .map(|scalar_offset| ScalarId {
                operation_id,
                scalar_offset: u16::try_from(scalar_offset).expect("bounded scalar offset"),
            })
            .collect::<Vec<_>>();
        self.scalar_order.entry(container_text).or_default().splice(
            insertion_index..insertion_index,
            scalars
                .iter()
                .map(|scalar| scalar_bytes(scalar).expect("bounded scalar")),
        );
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
        let after = self.resolve_position(container, position, PositionKind::Text)?;
        let after = match after {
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
        self.text_insert_raw(container, after.as_ref(), text)
    }

    pub fn tree_insert_at(
        &mut self,
        container: Option<&ContainerId>,
        position: &GroupPosition,
        value: CanonicalValue,
    ) -> Result<NodeId, EncodeError> {
        let after = self.resolve_position(container, position, PositionKind::Tree)?;
        let after = match after {
            PositionAnchor::Start => None,
            PositionAnchor::Position(raw) => Some(
                OperationId::decode(&raw)
                    .map(NodeId::from_operation)
                    .map_err(|_| EncodeError::InvalidReference)?,
            ),
            PositionAnchor::End | PositionAnchor::Scalar(_) => {
                return Err(EncodeError::InvalidReference);
            }
        };
        let parent = position
            .parent
            .map(|raw| {
                OperationId::decode(&raw)
                    .map(NodeId::from_operation)
                    .map_err(|_| EncodeError::InvalidReference)
            })
            .transpose()?;
        self.tree_insert_raw(container, parent.as_ref(), after.as_ref(), value)
    }

    pub fn tree_move_at(
        &mut self,
        container: Option<&ContainerId>,
        node: &NodeId,
        position: &GroupPosition,
    ) -> Result<OperationId, EncodeError> {
        self.require_container_kind(container, ContainerKind::Tree)?;
        let key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        if !self.node_belongs(&key, node) {
            return Err(EncodeError::InvalidReference);
        }
        let after = self.resolve_position(container, position, PositionKind::Tree)?;
        let after = match after {
            PositionAnchor::Start => None,
            PositionAnchor::Position(raw) => Some(raw),
            PositionAnchor::End | PositionAnchor::Scalar(_) => {
                return Err(EncodeError::InvalidReference);
            }
        };
        let node_raw = node_bytes(node);
        let placements = self
            .tree_placements
            .get(&key)
            .cloned()
            .ok_or(EncodeError::InvalidReference)?;
        if position.parent == Some(node_raw)
            || after.is_some_and(|anchor| placements.get(&anchor) == Some(&node_raw))
        {
            return Err(EncodeError::InvalidReference);
        }
        let operation = self.push(AuthoredOperation::TreeMove {
            container: container.map(operation_bytes),
            node: node_raw,
            parent: position.parent,
            after,
        })?;
        for ((container_key, _), order) in &mut self.tree_order {
            if container_key == &key {
                order.retain(|candidate| placements.get(candidate) != Some(&node_raw));
            }
        }
        let order = self
            .tree_order
            .get_mut(&(key.clone(), position.parent))
            .ok_or(EncodeError::InvalidReference)?;
        let insertion_index = after
            .map_or(Some(0), |anchor| {
                order
                    .iter()
                    .position(|candidate| candidate == &anchor)
                    .map(|index| index + 1)
            })
            .ok_or(EncodeError::InvalidReference)?;
        let placement = *operation.as_bytes();
        order.insert(insertion_index, placement);
        self.tree_placements
            .entry(key)
            .or_default()
            .insert(placement, node_raw);
        Ok(operation)
    }

    pub fn tree_retract(
        &mut self,
        container: Option<&ContainerId>,
        node: &NodeId,
    ) -> Result<OperationId, EncodeError> {
        self.require_container_kind(container, ContainerKind::Tree)?;
        let key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        if !self.node_belongs(&key, node) {
            return Err(EncodeError::InvalidReference);
        }
        let node_raw = node_bytes(node);
        let placements = self
            .tree_placements
            .get(&key)
            .cloned()
            .ok_or(EncodeError::InvalidReference)?;
        let operation = self.push(AuthoredOperation::TreeRetract {
            container: container.map(operation_bytes),
            node: node_raw,
        })?;
        for ((container_key, _), order) in &mut self.tree_order {
            if container_key == &key {
                order.retain(|placement| placements.get(placement) != Some(&node_raw));
            }
        }
        Ok(operation)
    }

    pub fn text_mark_assign(
        &mut self,
        container: Option<&ContainerId>,
        scalars: &[ScalarId],
        key: impl Into<String>,
        value: CanonicalValue,
        affinity: TextMarkAffinity,
    ) -> Result<OperationId, EncodeError> {
        self.require_container_kind(container, ContainerKind::Text)?;
        let container_text = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        self.validate_scalar_range(&container_text, scalars)?;
        if !self.value_publications(&value)?.is_empty() {
            return Err(EncodeError::InvalidOwnership);
        }
        let mut encoded_scalars = scalars
            .iter()
            .map(scalar_bytes)
            .collect::<Result<Vec<_>, _>>()?;
        encoded_scalars.sort_unstable();
        self.push(AuthoredOperation::TextMarkAssign {
            container: container.map(operation_bytes),
            scalars: encoded_scalars,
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
        self.require_container_kind(container, ContainerKind::Text)?;
        let container_text = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        self.validate_scalar_range(&container_text, scalars)?;
        let mut encoded_scalars = scalars
            .iter()
            .map(scalar_bytes)
            .collect::<Result<Vec<_>, _>>()?;
        encoded_scalars.sort_unstable();
        self.push(AuthoredOperation::TextMarkRetract {
            container: container.map(operation_bytes),
            scalars: encoded_scalars,
            key: key.into(),
            affinity,
        })
    }

    pub fn text_retract(
        &mut self,
        container: Option<&ContainerId>,
        scalars: &[ScalarId],
    ) -> Result<OperationId, EncodeError> {
        self.require_container_kind(container, ContainerKind::Text)?;
        let container_text = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        self.validate_scalar_range(&container_text, scalars)?;
        let mut encoded_scalars = scalars
            .iter()
            .map(scalar_bytes)
            .collect::<Result<Vec<_>, _>>()?;
        encoded_scalars.sort_unstable();
        let operation = self.push(AuthoredOperation::TextRetract {
            container: container.map(operation_bytes),
            scalars: encoded_scalars.clone(),
        })?;
        Ok(operation)
    }

    pub fn finish(self) -> Result<AuthoredGroup, EncodeError> {
        if self.publications.values().any(|count| *count != 1) {
            return Err(EncodeError::InvalidOwnership);
        }
        for container in self.containers.keys() {
            let mut at = Some(container);
            let mut path = HashSet::new();
            while let Some(current) = at {
                if !path.insert(current) {
                    return Err(EncodeError::InvalidOwnership);
                }
                at = self.owners.get(current).and_then(Option::as_ref);
            }
        }
        let frame = encode_group(&self.header, &self.operations)?;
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
        self.load(container);
        let index = usize::try_from(index).map_err(|_| EncodeError::InvalidReference)?;
        let container_key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        let container_scope = container.map_or(PositionContainer::Root, |container| {
            PositionContainer::Dynamic(operation_bytes(container))
        });
        let kind = match self.container_kind(container) {
            Some(ContainerKind::Sequence) => PositionKind::Sequence,
            Some(ContainerKind::Text) => PositionKind::Text,
            Some(ContainerKind::Tree) => PositionKind::Tree,
            _ => return Err(EncodeError::InvalidReference),
        };
        if kind != PositionKind::Tree && parent.is_some() {
            return Err(EncodeError::InvalidReference);
        }
        if parent.is_some_and(|node| !self.node_belongs(&container_key, node)) {
            return Err(EncodeError::InvalidReference);
        }
        let parent = parent.map(node_bytes);
        let anchor = match kind {
            PositionKind::Sequence => capture_anchor(
                self.sequence_order
                    .get(&container_key)
                    .ok_or(EncodeError::InvalidReference)?,
                index,
                affinity,
                PositionAnchor::Position,
            )?,
            PositionKind::Text => capture_anchor(
                self.scalar_order
                    .get(&container_key)
                    .ok_or(EncodeError::InvalidReference)?,
                index,
                affinity,
                PositionAnchor::Scalar,
            )?,
            PositionKind::Tree => capture_anchor(
                self.tree_order
                    .get(&(container_key, parent))
                    .ok_or(EncodeError::InvalidReference)?,
                index,
                affinity,
                PositionAnchor::Position,
            )?,
        };
        Ok(GroupPosition {
            group_id: self.group_id,
            container: container_scope,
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
        self.load(container);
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
        self.load(container);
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
        match kind {
            PositionKind::Sequence => {
                self.require_container_kind(container, ContainerKind::Sequence)?;
            }
            PositionKind::Text => {
                self.require_container_kind(container, ContainerKind::Text)?;
            }
            PositionKind::Tree => {
                self.require_container_kind(container, ContainerKind::Tree)?;
            }
        }
        let container_key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        if kind != PositionKind::Tree && parent.is_some() {
            return Err(EncodeError::InvalidReference);
        }
        if parent.is_some_and(|node| !self.node_belongs(&container_key, node)) {
            return Err(EncodeError::InvalidReference);
        }
        let parent = parent.map(node_bytes);
        let valid = match kind {
            PositionKind::Sequence => match anchor {
                PositionAnchor::Position(raw) => self
                    .sequence_order
                    .get(&container_key)
                    .is_some_and(|order| order.contains(&raw)),
                _ => false,
            },
            PositionKind::Text => match anchor {
                PositionAnchor::Scalar(raw) => self
                    .scalar_order
                    .get(&container_key)
                    .is_some_and(|order| order.contains(&raw)),
                _ => false,
            },
            PositionKind::Tree => match anchor {
                PositionAnchor::Position(raw) => self
                    .tree_order
                    .get(&(container_key.clone(), parent))
                    .is_some_and(|order| order.contains(&raw)),
                _ => false,
            },
        };
        if !valid {
            return Err(EncodeError::InvalidReference);
        }
        Ok(GroupPosition {
            group_id: self.group_id,
            container: container.map_or(PositionContainer::Root, |container| {
                PositionContainer::Dynamic(operation_bytes(container))
            }),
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
        match kind {
            PositionKind::Sequence => {
                self.require_container_kind(container, ContainerKind::Sequence)?;
            }
            PositionKind::Text => {
                self.require_container_kind(container, ContainerKind::Text)?;
            }
            PositionKind::Tree => {
                self.require_container_kind(container, ContainerKind::Tree)?;
            }
        }
        let container_key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        let parent = parent.map(node_bytes);
        let present = match kind {
            PositionKind::Sequence => self.sequence_order.contains_key(&container_key),
            PositionKind::Text => self.scalar_order.contains_key(&container_key),
            PositionKind::Tree => self
                .tree_order
                .contains_key(&(container_key.clone(), parent)),
        };
        if !present {
            return Err(EncodeError::InvalidReference);
        }
        Ok(GroupPosition {
            group_id: self.group_id,
            container: container.map_or(PositionContainer::Root, |container| {
                PositionContainer::Dynamic(operation_bytes(container))
            }),
            kind,
            parent,
            affinity: PositionAffinity::Right,
            anchor: PositionAnchor::End,
        })
    }

    fn resolve_position(
        &self,
        container: Option<&ContainerId>,
        position: &GroupPosition,
        expected_kind: PositionKind,
    ) -> Result<PositionAnchor, EncodeError> {
        let container_scope = container.map_or(PositionContainer::Root, |container| {
            PositionContainer::Dynamic(operation_bytes(container))
        });
        if position.group_id != self.group_id
            || position.container != container_scope
            || position.kind != expected_kind
        {
            return Err(EncodeError::InvalidReference);
        }
        let container_key = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        match expected_kind {
            PositionKind::Sequence => resolve_anchor(
                self.sequence_order
                    .get(&container_key)
                    .ok_or(EncodeError::InvalidReference)?,
                position,
                PositionAnchor::Position,
            ),
            PositionKind::Text => resolve_anchor(
                self.scalar_order
                    .get(&container_key)
                    .ok_or(EncodeError::InvalidReference)?,
                position,
                PositionAnchor::Scalar,
            ),
            PositionKind::Tree => resolve_anchor(
                self.tree_order
                    .get(&(container_key, position.parent))
                    .ok_or(EncodeError::InvalidReference)?,
                position,
                PositionAnchor::Position,
            ),
        }
    }

    fn require_container_kind(
        &mut self,
        container: Option<&ContainerId>,
        expected: ContainerKind,
    ) -> Result<(), EncodeError> {
        self.load(container);
        let actual = self.container_kind(container);
        if actual == Some(expected) {
            Ok(())
        } else {
            Err(EncodeError::InvalidReference)
        }
    }

    fn container_kind(&self, container: Option<&ContainerId>) -> Option<ContainerKind> {
        container.map_or(Some(self.view.root_kind), |container| {
            self.containers.get(container).copied().or_else(|| {
                let key = operation_text(container.operation());
                self.view.containers.get(&key).copied().or_else(|| {
                    self.view
                        .source
                        .as_ref()
                        .and_then(|source| source.container_kind(&key))
                })
            })
        })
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
                if let Some(container) = self.container_text.get(container_id) {
                    if self.containers.get(container) != Some(kind) {
                        return Err(EncodeError::InvalidReference);
                    }
                    publications.push(*container);
                } else {
                    return Err(EncodeError::InvalidReference);
                }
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
            *self
                .publications
                .get_mut(container)
                .expect("validated created container") += 1;
            self.owners
                .entry(*container)
                .or_insert_with(|| owner.copied());
        }
    }

    fn created_container(&self, container: Option<&ContainerId>) -> Option<ContainerId> {
        container
            .filter(|container| self.containers.contains_key(*container))
            .copied()
    }

    fn node_belongs(&self, container: &str, node: &NodeId) -> bool {
        self.nodes
            .get(container)
            .is_some_and(|nodes| nodes.contains(node))
    }

    fn scalar_position(&self, container: &str, scalar: &ScalarId) -> Option<usize> {
        let scalar = scalar_bytes(scalar).ok()?;
        self.scalar_order
            .get(container)?
            .iter()
            .position(|candidate| candidate == &scalar)
    }

    fn validate_scalar_range(
        &self,
        container: &str,
        scalars: &[ScalarId],
    ) -> Result<(), EncodeError> {
        let positions = scalars
            .iter()
            .map(|scalar| self.scalar_position(container, scalar))
            .collect::<Option<Vec<_>>>()
            .ok_or(EncodeError::InvalidReference)?;
        if positions.is_empty() || positions.windows(2).any(|pair| pair[1] != pair[0] + 1) {
            return Err(EncodeError::InvalidReference);
        }
        Ok(())
    }
}

fn container_kind_tag(kind: ContainerKind) -> u8 {
    match kind {
        ContainerKind::Register => 0,
        ContainerKind::Count => 1,
        ContainerKind::Set => 2,
        ContainerKind::Map => 3,
        ContainerKind::Sequence => 4,
        ContainerKind::Text => 5,
        ContainerKind::Tree => 6,
    }
}

fn operation_bytes(container: &ContainerId) -> [u8; 25] {
    *container.operation().as_bytes()
}

fn node_bytes(node: &NodeId) -> [u8; 25] {
    *node.operation().as_bytes()
}

fn scalar_bytes(scalar: &ScalarId) -> Result<[u8; 27], EncodeError> {
    EncodedScalarId::from_scalar_id(scalar)
        .map(|encoded| *encoded.as_bytes())
        .map_err(|_| EncodeError::ScalarOffsetOverflow)
}

fn operation_text(operation: &OperationId) -> String {
    let bytes = operation.as_bytes();
    let counter = u64::from_be_bytes(bytes[16..24].try_into().expect("counter bytes"));
    format!("{}:{counter}:{}", hex(&bytes[..16]), bytes[24])
}

fn observed_kind(value: &serde_json::Value) -> Option<ContainerKind> {
    match value.get("kind")?.as_str()? {
        "register" => Some(ContainerKind::Register),
        "count" => Some(ContainerKind::Count),
        "set" => Some(ContainerKind::Set),
        "map" => Some(ContainerKind::Map),
        "sequence" => Some(ContainerKind::Sequence),
        "text" => Some(ContainerKind::Text),
        "tree" => Some(ContainerKind::Tree),
        _ => None,
    }
}

/// The raw operation identity a position or node names in text form, if well formed.
#[must_use]
pub fn raw_position(value: &str) -> Option<RawPosition> {
    parse_operation_text(value).ok()
}

/// The raw scalar identity `operation/offset` names in text form, if well formed.
#[must_use]
pub fn raw_scalar(value: &str) -> Option<RawScalar> {
    parse_scalar_text(value).ok()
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

fn container(value: &str) -> Result<Option<ContainerId>, EncodeError> {
    if value.is_empty() {
        return Ok(None);
    }
    OperationId::decode(&parse_operation_text(value)?)
        .map(ContainerId::from_operation)
        .map(Some)
        .map_err(|_| EncodeError::InvalidReference)
}

fn element(value: &str) -> Result<ElementId, EncodeError> {
    OperationId::decode(&parse_operation_text(value)?)
        .map(ElementId::from_operation)
        .map_err(|_| EncodeError::InvalidReference)
}

fn operation_bytes_from_element(value: &ElementId) -> RawPosition {
    *value.operation().as_bytes()
}

fn node(value: &str) -> Result<NodeId, EncodeError> {
    OperationId::decode(&parse_operation_text(value)?)
        .map(NodeId::from_operation)
        .map_err(|_| EncodeError::InvalidReference)
}

fn parse_scalar_text(value: &str) -> Result<RawScalar, EncodeError> {
    let (operation, offset) = value.split_once('/').ok_or(EncodeError::InvalidReference)?;
    let offset = offset
        .parse::<u16>()
        .map_err(|_| EncodeError::InvalidReference)?;
    if offset > MAX_SCALAR_OFFSET {
        return Err(EncodeError::InvalidReference);
    }
    let mut raw = [0; 27];
    raw[..25].copy_from_slice(&parse_operation_text(operation)?);
    raw[25..].copy_from_slice(&offset.to_be_bytes());
    let operation = OperationId::decode(&raw[..25]).map_err(|_| EncodeError::InvalidReference)?;
    if format!("{}/{}", operation_text(&operation), offset) != value {
        return Err(EncodeError::InvalidReference);
    }
    Ok(raw)
}

fn scalar(value: &str) -> Result<ScalarId, EncodeError> {
    EncodedScalarId::decode(&parse_scalar_text(value)?)
        .map(|encoded| encoded.scalar_id())
        .map_err(|_| EncodeError::InvalidReference)
}

fn scalars(values: &[String]) -> Result<Vec<ScalarId>, EncodeError> {
    values.iter().map(|value| scalar(value)).collect()
}

fn collect_observed_tree(
    container: &str,
    value: Option<&serde_json::Value>,
    nodes: &mut HashSet<RawPosition>,
    order: &mut TreeOrder,
) -> Result<(), EncodeError> {
    let roots = value
        .and_then(serde_json::Value::as_array)
        .ok_or(EncodeError::InvalidReference)?;
    let mut pending = vec![(None, roots)];
    while let Some((parent, siblings)) = pending.pop() {
        let mut sibling_order = Vec::with_capacity(siblings.len());
        for node in siblings {
            let id = parse_operation_text(
                node.get("id")
                    .and_then(serde_json::Value::as_str)
                    .ok_or(EncodeError::InvalidReference)?,
            )?;
            if !nodes.insert(id) {
                return Err(EncodeError::InvalidReference);
            }
            sibling_order.push(id);
            let children = node
                .get("children")
                .and_then(serde_json::Value::as_array)
                .ok_or(EncodeError::InvalidReference)?;
            pending.push((Some(id), children));
        }
        order.insert((container.to_owned(), parent), sibling_order);
    }
    Ok(())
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
