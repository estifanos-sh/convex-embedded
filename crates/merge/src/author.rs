use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::bytes::{decode_hex_array, hex};
use crate::encode::{encode_group, AuthoredOperation, EncodeError, GroupHeader};
use crate::identity::{ActorId, EncodedScalarId};
use crate::protocol::{
    canonical_integer, CanonicalValue, ContainerKind, Operation as ProtocolOperation,
    TextMarkAffinity,
};
use crate::token::{
    encode_position_token, PositionAffinity, PositionAnchor, PositionContainer, PositionKind,
    PositionTokenValue,
};
use crate::{ContainerId, ElementId, GroupId, NodeId, OperationId, PositionId, ScalarId};

const MAX_SCALAR_OFFSET: u16 = 32_767;
pub type RawPosition = [u8; 25];
pub type RawScalar = [u8; 27];
/// A container's operation bytes; `None` is the root.
type Scope = Option<RawPosition>;
type TreeScope = (Scope, Option<RawPosition>);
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

/// One container's order as its source answered it.
enum Loaded {
    Scalars(Vec<RawScalar>),
    Sequence(Vec<RawPosition>),
    Tree(AuthorTree),
    Flat,
}

pub struct GroupAuthorView {
    root_kind: ContainerKind,
    containers: HashMap<RawPosition, ContainerKind>,
    nodes: HashMap<Scope, HashSet<RawPosition>>,
    sequence_order: HashMap<Scope, Vec<RawPosition>>,
    tree_order: TreeOrder,
    scalars: HashMap<Scope, Vec<RawScalar>>,
    capsule_observation: Option<serde_json::Value>,
    source: Option<Arc<dyn AuthorSource>>,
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
    pub fn from_source(root_kind: ContainerKind, source: Arc<dyn AuthorSource>) -> Self {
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
            let scope = if container_id.is_empty() {
                if kind != root_kind {
                    return Err(EncodeError::InvalidReference);
                }
                None
            } else {
                let raw = parse_operation_text(container_id)?;
                view.containers.insert(raw, kind);
                Some(raw)
            };
            match kind {
                ContainerKind::Tree => {
                    let mut nodes = HashSet::new();
                    collect_observed_tree(
                        scope,
                        value.get("roots"),
                        &mut nodes,
                        &mut view.tree_order,
                    )?;
                    view.nodes.insert(scope, nodes);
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
                    view.sequence_order.insert(scope, elements);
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
                    view.scalars.insert(scope, scalars);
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
    root_kind: ContainerKind,
    operations: Vec<AuthoredOperation>,
    operation_ids: Vec<OperationId>,
    observed: HashMap<RawPosition, ContainerKind>,
    containers: HashMap<ContainerId, ContainerKind>,
    publications: HashMap<ContainerId, usize>,
    owners: HashMap<ContainerId, Option<ContainerId>>,
    nodes: HashMap<Scope, HashSet<RawPosition>>,
    sequence_order: HashMap<Scope, Vec<RawPosition>>,
    sequence_placements: HashMap<Scope, HashMap<RawPosition, RawPosition>>,
    tree_order: TreeOrder,
    tree_placements: HashMap<Scope, HashMap<RawPosition, RawPosition>>,
    scalar_order: HashMap<Scope, Vec<RawScalar>>,
    capsule_observation: Option<serde_json::Value>,
    source: Option<Arc<dyn AuthorSource>>,
    /// Containers already read from the source into the orders above.
    loaded: HashSet<Scope>,
}

impl GroupAuthor {
    pub fn new(header: GroupHeader, view: GroupAuthorView) -> Result<Self, EncodeError> {
        let actor = ActorId::decode(&header.actor).map_err(|_| EncodeError::InvalidReference)?;
        let GroupAuthorView {
            root_kind,
            containers: observed,
            nodes,
            mut sequence_order,
            mut tree_order,
            scalars: mut scalar_order,
            capsule_observation,
            source,
        } = view;
        let sequence_placements = sequence_order
            .iter()
            .map(|(scope, order)| (*scope, order.iter().map(|at| (*at, *at)).collect()))
            .collect();
        let mut tree_placements: HashMap<Scope, HashMap<RawPosition, RawPosition>> = HashMap::new();
        for ((scope, _), order) in &tree_order {
            tree_placements
                .entry(*scope)
                .or_default()
                .extend(order.iter().map(|at| (*at, *at)));
        }
        match root_kind {
            ContainerKind::Sequence => {
                sequence_order.entry(None).or_default();
            }
            ContainerKind::Text => {
                scalar_order.entry(None).or_default();
            }
            ContainerKind::Tree => {
                tree_order.entry((None, None)).or_default();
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
            root_kind,
            operations: Vec::new(),
            operation_ids: Vec::new(),
            observed,
            containers: HashMap::new(),
            publications: HashMap::new(),
            owners: HashMap::new(),
            nodes,
            sequence_order,
            sequence_placements,
            tree_order,
            tree_placements,
            scalar_order,
            capsule_observation,
            source,
            loaded: HashSet::new(),
        })
    }

    /// Read a container's order from the source before the group first touches it. A container
    /// this group created, or one already read, is left as it is.
    fn load(&mut self, container: Option<&ContainerId>) {
        let Some(source) = &self.source else {
            return;
        };
        if container.is_some_and(|container| self.containers.contains_key(container)) {
            return;
        }
        let key = scope(container);
        if !self.loaded.insert(key) {
            return;
        }
        let text = container.map_or_else(String::new, |container| {
            operation_text(container.operation())
        });
        let kind = match key {
            None => self.root_kind,
            Some(_) => match source.container_kind(&text) {
                Some(kind) => kind,
                None => return,
            },
        };
        let loaded = match kind {
            ContainerKind::Text => Loaded::Scalars(source.scalars(&text).unwrap_or_default()),
            ContainerKind::Sequence => Loaded::Sequence(source.sequence(&text).unwrap_or_default()),
            ContainerKind::Tree => Loaded::Tree(source.tree(&text).unwrap_or_else(|| AuthorTree {
                nodes: HashSet::new(),
                children: HashMap::new(),
            })),
            ContainerKind::Register
            | ContainerKind::Count
            | ContainerKind::Set
            | ContainerKind::Map => Loaded::Flat,
        };
        if let Some(raw) = key {
            self.observed.insert(raw, kind);
        }
        match loaded {
            Loaded::Scalars(scalars) => {
                self.scalar_order.insert(key, scalars);
            }
            Loaded::Sequence(order) => {
                self.sequence_placements
                    .insert(key, order.iter().map(|at| (*at, *at)).collect());
                self.sequence_order.insert(key, order);
            }
            Loaded::Tree(tree) => {
                let placements = self.tree_placements.entry(key).or_default();
                for order in tree.children.values() {
                    placements.extend(order.iter().map(|at| (*at, *at)));
                }
                self.tree_order.entry((key, None)).or_default();
                for (parent, order) in tree.children {
                    self.tree_order.insert((key, parent), order);
                }
                self.nodes.insert(key, tree.nodes);
            }
            Loaded::Flat => {}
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
            root_kind: self.root_kind,
            observation: self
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
            if self.replay(operation)? != expected_id {
                return Err(EncodeError::InvalidReference);
            }
        }
        let authored = self.finish()?;
        if authored.frame() != frame {
            return Err(EncodeError::InvalidReference);
        }
        Ok(authored)
    }

    /// Re-authors one decoded operation and returns the id it produced.
    fn replay(&mut self, operation: ProtocolOperation) -> Result<String, EncodeError> {
        let id = match operation {
            ProtocolOperation::ContainerCreate { kind, .. } => {
                *self.container_create(kind)?.operation()
            }
            ProtocolOperation::RegisterAssign {
                container_id,
                value,
                ..
            } => self.register_assign(container(&container_id)?.as_ref(), value)?,
            ProtocolOperation::CountAdd {
                container_id,
                delta,
                ..
            } => self.count_add(container(&container_id)?.as_ref(), delta)?,
            ProtocolOperation::SetAdd {
                container_id,
                value,
                ..
            } => self.set_add(container(&container_id)?.as_ref(), value)?,
            ProtocolOperation::SetRetract {
                container_id,
                value,
                ..
            } => self.set_retract(container(&container_id)?.as_ref(), value)?,
            ProtocolOperation::MapAssign {
                container_id,
                key,
                value,
                ..
            } => self.map_assign(container(&container_id)?.as_ref(), key, value)?,
            ProtocolOperation::MapRetract {
                container_id, key, ..
            } => self.map_retract(container(&container_id)?.as_ref(), key)?,
            other => return self.replay_sequence(other),
        };
        Ok(operation_text(&id))
    }

    fn replay_sequence(&mut self, operation: ProtocolOperation) -> Result<String, EncodeError> {
        let id = match operation {
            ProtocolOperation::SequenceInsert {
                container_id,
                element_id,
                after_position_id,
                value,
                ..
            } => {
                let container = container(&container_id)?;
                let position = self
                    .replay_sequence_position(container.as_ref(), after_position_id.as_deref())?;
                let inserted = self.sequence_insert_at(container.as_ref(), &position, value)?;
                if operation_text(inserted.operation()) != element_id {
                    return Err(EncodeError::InvalidReference);
                }
                *inserted.operation()
            }
            ProtocolOperation::SequenceMove {
                container_id,
                element_id,
                after_position_id,
                ..
            } => {
                let container = container(&container_id)?;
                let position = self
                    .replay_sequence_position(container.as_ref(), after_position_id.as_deref())?;
                self.sequence_move_at(container.as_ref(), &element(&element_id)?, &position)?
            }
            ProtocolOperation::SequenceRetract {
                container_id,
                element_id,
                ..
            } => {
                self.sequence_retract(container(&container_id)?.as_ref(), &element(&element_id)?)?
            }
            other => return self.replay_text(other),
        };
        Ok(operation_text(&id))
    }

    fn replay_text(&mut self, operation: ProtocolOperation) -> Result<String, EncodeError> {
        let id = match operation {
            ProtocolOperation::TextInsert {
                container_id,
                after_scalar_id,
                text,
                ..
            } => {
                self.text_insert_raw(
                    container(&container_id)?.as_ref(),
                    after_scalar_id.as_deref().map(scalar).transpose()?.as_ref(),
                    text,
                )?
                .operation_id
            }
            ProtocolOperation::TextRetract {
                container_id,
                scalar_ids,
                ..
            } => self.text_retract(container(&container_id)?.as_ref(), &scalars(&scalar_ids)?)?,
            ProtocolOperation::TextMarkAssign {
                container_id,
                scalar_ids,
                key,
                value,
                affinity,
                ..
            } => self.text_mark_assign(
                container(&container_id)?.as_ref(),
                &scalars(&scalar_ids)?,
                key,
                value,
                affinity.ok_or(EncodeError::InvalidReference)?,
            )?,
            ProtocolOperation::TextMarkRetract {
                container_id,
                scalar_ids,
                key,
                affinity,
                ..
            } => self.text_mark_retract(
                container(&container_id)?.as_ref(),
                &scalars(&scalar_ids)?,
                key,
                affinity.ok_or(EncodeError::InvalidReference)?,
            )?,
            other => return self.replay_tree(other),
        };
        Ok(operation_text(&id))
    }

    fn replay_tree(&mut self, operation: ProtocolOperation) -> Result<String, EncodeError> {
        let id = match operation {
            ProtocolOperation::TreeInsert {
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                value,
                ..
            } => {
                let container = container(&container_id)?;
                let position = self.replay_tree_position(
                    container.as_ref(),
                    parent_node_id.as_deref(),
                    after_position_id.as_deref(),
                )?;
                let inserted = self.tree_insert_at(container.as_ref(), &position, value)?;
                if operation_text(inserted.operation()) != node_id {
                    return Err(EncodeError::InvalidReference);
                }
                *inserted.operation()
            }
            ProtocolOperation::TreeMove {
                container_id,
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => {
                let container = container(&container_id)?;
                let position = self.replay_tree_position(
                    container.as_ref(),
                    parent_node_id.as_deref(),
                    after_position_id.as_deref(),
                )?;
                self.tree_move_at(container.as_ref(), &node(&node_id)?, &position)?
            }
            ProtocolOperation::TreeRetract {
                container_id,
                node_id,
                ..
            } => self.tree_retract(container(&container_id)?.as_ref(), &node(&node_id)?)?,
            _ => return Err(EncodeError::InvalidReference),
        };
        Ok(operation_text(&id))
    }

    fn replay_sequence_position(
        &self,
        container: Option<&ContainerId>,
        after: Option<&str>,
    ) -> Result<GroupPosition, EncodeError> {
        let after = after.map(element).transpose()?;
        Ok(self.replay_position(
            container,
            PositionKind::Sequence,
            None,
            after.as_ref().map(operation_bytes_from_element),
        ))
    }

    fn replay_tree_position(
        &self,
        container: Option<&ContainerId>,
        parent: Option<&str>,
        after: Option<&str>,
    ) -> Result<GroupPosition, EncodeError> {
        let parent = parent.map(node).transpose()?;
        let after = after.map(node).transpose()?;
        Ok(self.replay_position(
            container,
            PositionKind::Tree,
            parent.as_ref().map(node_bytes),
            after.as_ref().map(node_bytes),
        ))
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
        self.publications.insert(container, 0);
        let scope = Some(operation_bytes(&container));
        match kind {
            ContainerKind::Sequence => {
                self.sequence_order.insert(scope, Vec::new());
                self.sequence_placements.insert(scope, HashMap::new());
            }
            ContainerKind::Text => {
                self.scalar_order.insert(scope, Vec::new());
            }
            ContainerKind::Tree => {
                self.nodes.entry(scope).or_default();
                self.tree_order.insert((scope, None), Vec::new());
                self.tree_placements.insert(scope, HashMap::new());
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
        let key = scope(container);
        if parent.is_some_and(|node| !self.node_belongs(key, node)) {
            return Err(EncodeError::InvalidReference);
        }
        let parent_raw = parent.map(node_bytes);
        let scope = (key, parent_raw);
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
        let raw = node_bytes(&node);
        self.nodes.entry(key).or_default().insert(raw);
        self.tree_placements
            .entry(key)
            .or_default()
            .insert(raw, raw);
        self.tree_order
            .entry(scope)
            .or_default()
            .insert(insertion_index, raw);
        self.tree_order.entry((key, Some(raw))).or_default();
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
        let key = scope(container);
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
        let key = scope(container);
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
            .ok_or(EncodeError::InvalidReference)?;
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
        let key = scope(container);
        let element_raw = *element.operation().as_bytes();
        let order = self
            .sequence_order
            .get(&key)
            .ok_or(EncodeError::InvalidReference)?;
        let placements = self
            .sequence_placements
            .get(&key)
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
        let placements = &self.sequence_placements[&key];
        if let Some(order) = self.sequence_order.get_mut(&key) {
            order.retain(|placement| placements.get(placement) != Some(&element_raw));
        }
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
        let key = scope(container);
        let insertion_index = match after {
            Some(scalar) => self
                .scalar_position(key, scalar)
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
        self.scalar_order.entry(key).or_default().splice(
            insertion_index..insertion_index,
            scalars.iter().map(scalar_raw),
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
        let key = scope(container);
        if !self.node_belongs(key, node) {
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
        let placements = &self.tree_placements[&key];
        for ((container_key, _), order) in &mut self.tree_order {
            if *container_key == key {
                order.retain(|candidate| placements.get(candidate) != Some(&node_raw));
            }
        }
        let order = self
            .tree_order
            .get_mut(&(key, position.parent))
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
        let key = scope(container);
        if !self.node_belongs(key, node) || !self.tree_placements.contains_key(&key) {
            return Err(EncodeError::InvalidReference);
        }
        let node_raw = node_bytes(node);
        let operation = self.push(AuthoredOperation::TreeRetract {
            container: container.map(operation_bytes),
            node: node_raw,
        })?;
        let placements = &self.tree_placements[&key];
        for ((container_key, _), order) in &mut self.tree_order {
            if *container_key == key {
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
        self.validate_scalar_range(scope(container), scalars)?;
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
        self.validate_scalar_range(scope(container), scalars)?;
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
        self.validate_scalar_range(scope(container), scalars)?;
        let mut encoded_scalars = scalars
            .iter()
            .map(scalar_bytes)
            .collect::<Result<Vec<_>, _>>()?;
        encoded_scalars.sort_unstable();
        self.push(AuthoredOperation::TextRetract {
            container: container.map(operation_bytes),
            scalars: encoded_scalars,
        })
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
        let container_key = scope(container);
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
        if parent.is_some_and(|node| !self.node_belongs(container_key, node)) {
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
        let container_key = scope(container);
        if kind != PositionKind::Tree && parent.is_some() {
            return Err(EncodeError::InvalidReference);
        }
        if parent.is_some_and(|node| !self.node_belongs(container_key, node)) {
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
                    .get(&(container_key, parent))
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
        let container_key = scope(container);
        let parent = parent.map(node_bytes);
        let present = match kind {
            PositionKind::Sequence => self.sequence_order.contains_key(&container_key),
            PositionKind::Text => self.scalar_order.contains_key(&container_key),
            PositionKind::Tree => self.tree_order.contains_key(&(container_key, parent)),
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
        let container_key = scope(container);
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
        container.map_or(Some(self.root_kind), |container| {
            self.containers
                .get(container)
                .or_else(|| self.observed.get(&operation_bytes(container)))
                .copied()
                .or_else(|| {
                    self.source.as_ref().and_then(|source| {
                        source.container_kind(&operation_text(container.operation()))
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
                let created = container(container_id)?.ok_or(EncodeError::InvalidReference)?;
                if self.containers.get(&created) != Some(kind) {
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
            .filter(|container| self.containers.contains_key(*container))
            .copied()
    }

    fn node_belongs(&self, container: Scope, node: &NodeId) -> bool {
        self.nodes
            .get(&container)
            .is_some_and(|nodes| nodes.contains(&node_bytes(node)))
    }

    fn scalar_position(&self, container: Scope, scalar: &ScalarId) -> Option<usize> {
        let scalar = scalar_bytes(scalar).ok()?;
        self.scalar_order
            .get(&container)?
            .iter()
            .position(|candidate| candidate == &scalar)
    }

    fn validate_scalar_range(
        &self,
        container: Scope,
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

fn scalar_bytes(scalar: &ScalarId) -> Result<[u8; 27], EncodeError> {
    EncodedScalarId::from_scalar_id(scalar)
        .map(|encoded| *encoded.as_bytes())
        .map_err(|_| EncodeError::ScalarOffsetOverflow)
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
    container: Scope,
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
        order.insert((container, parent), sibling_order);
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
