use std::collections::HashMap;

use merge::checkpoint::CausalScope;
use merge::protocol::{CanonicalValue, ContainerKind, ObjectEntry, TextMarkAffinity};
use merge::token::{
    GroupTokenValue, IdentityKind, IdentityTokenValue, PositionAffinity, PositionContainer,
    PositionKind, PositionTokenValue,
};
use serde::{Deserialize, Serialize};

use crate::store::MergeGroupDraft;
use crate::{MergeFieldKind, StorageError};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MergeToken {
    pub bytes: Vec<u8>,
    pub key: String,
}

impl MergeToken {
    /// The identity of `kind` this token names at `scope`.
    pub(crate) fn identity(
        &self,
        scope: CausalScope,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, String> {
        if IdentityTokenValue::key(&self.bytes) != self.key {
            return Err("forged identity token".to_owned());
        }
        let value = IdentityTokenValue::decode(&self.bytes)?;
        if value.field_lineage_key != scope.lineage_key {
            return Err("scopeMismatch".to_owned());
        }
        if value.epoch != scope.epoch {
            return Err("staleEpoch".to_owned());
        }
        if value.kind != kind {
            return Err("wrongIdentityKind".to_owned());
        }
        Ok(value)
    }

    /// The position this token names, captured in `container` at `scope`.
    pub(crate) fn position(
        &self,
        scope: CausalScope,
        container: &PositionContainer,
        kind: PositionKind,
    ) -> Result<PositionTokenValue, String> {
        if PositionTokenValue::key(&self.bytes) != self.key {
            return Err("forged position token".to_owned());
        }
        let value = PositionTokenValue::decode(&self.bytes)?;
        value.verify(&scope.lineage_key, scope.epoch, container, kind)?;
        Ok(value)
    }

    /// The container a position is captured in: the root, or the dynamic container `token` names.
    pub(crate) fn position_container(
        scope: CausalScope,
        token: Option<&Self>,
    ) -> Result<PositionContainer, String> {
        token.map_or(Ok(PositionContainer::Root), |token| {
            token
                .identity(scope, IdentityKind::Container)
                .map(|value| PositionContainer::Dynamic(value.raw_identity))
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MergeFieldAuthorRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: MergeFieldKind,
}

#[derive(Clone, Debug)]
pub enum MergeAuthorValue {
    Null,
    Boolean(bool),
    String(String),
    Integer(String),
    Float(String),
    Bytes(String),
    Container { id: MergeToken, kind: ContainerKind },
    Array(Vec<Self>),
    Object(Vec<(String, Self)>),
}

const AUTHOR_PLAN_MAX_BYTES: usize = 262_144;
const AUTHOR_PLAN_MAX_COMMANDS: usize = 256;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MergeAuthorPlan {
    commands: Vec<MergeAuthorCommand>,
    result: MergeAuthorProjection,
}

impl MergeAuthorPlan {
    pub fn from_json(json: &str) -> Result<Self, StorageError> {
        if json.len() > AUTHOR_PLAN_MAX_BYTES {
            return Err(author_error("plan exceeds its byte limit"));
        }
        let plan = serde_json::from_str::<Self>(json)
            .map_err(|error| author_error(format!("invalid author plan: {error}")))?;
        if plan.commands.len() > AUTHOR_PLAN_MAX_COMMANDS {
            return Err(author_error("plan exceeds its command limit"));
        }
        Ok(plan)
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum MergeAuthorCommand {
    ContainerCreate {
        slot: u32,
        kind: ContainerKind,
    },
    RegisterAssign {
        slot: u32,
        target: MergeAuthorTarget,
        value: MergeAuthorPlanValue,
    },
    CountAdd {
        slot: u32,
        target: MergeAuthorTarget,
        delta: String,
    },
    SetAdd {
        slot: u32,
        target: MergeAuthorTarget,
        value: MergeAuthorPlanValue,
    },
    SetRetract {
        slot: u32,
        target: MergeAuthorTarget,
        value: MergeAuthorPlanValue,
    },
    MapAssign {
        slot: u32,
        target: MergeAuthorTarget,
        key: String,
        value: MergeAuthorPlanValue,
    },
    MapRetract {
        slot: u32,
        target: MergeAuthorTarget,
        key: String,
    },
    SequenceInsert {
        slot: u32,
        target: MergeAuthorTarget,
        anchor: MergeAuthorAnchor,
        value: MergeAuthorPlanValue,
    },
    SequenceMove {
        slot: u32,
        target: MergeAuthorTarget,
        element: MergeAuthorReference,
        anchor: MergeAuthorAnchor,
    },
    SequenceRetract {
        slot: u32,
        target: MergeAuthorTarget,
        element: MergeAuthorReference,
    },
    TreeInsert {
        slot: u32,
        target: MergeAuthorTarget,
        parent: Option<MergeAuthorReference>,
        anchor: MergeAuthorAnchor,
        value: MergeAuthorPlanValue,
    },
    TreeMove {
        slot: u32,
        target: MergeAuthorTarget,
        node: MergeAuthorReference,
        parent: Option<MergeAuthorReference>,
        anchor: MergeAuthorAnchor,
    },
    TreeRetract {
        slot: u32,
        target: MergeAuthorTarget,
        node: MergeAuthorReference,
    },
    TextInsert {
        slot: u32,
        target: MergeAuthorTarget,
        anchor: MergeAuthorAnchor,
        text: String,
    },
    TextMarkAssign {
        slot: u32,
        target: MergeAuthorTarget,
        scalars: Vec<MergeAuthorReference>,
        key: String,
        value: MergeAuthorPlanValue,
        affinity: TextMarkAffinity,
    },
    TextRetract {
        slot: u32,
        target: MergeAuthorTarget,
        scalars: Vec<MergeAuthorReference>,
    },
    TextMarkRetract {
        slot: u32,
        target: MergeAuthorTarget,
        scalars: Vec<MergeAuthorReference>,
        key: String,
        affinity: TextMarkAffinity,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum MergeAuthorTarget {
    Root,
    Slot { slot: u32 },
    External { token: MergeToken },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum MergeAuthorAnchor {
    Start,
    End,
    Before {
        #[serde(rename = "ref")]
        reference: MergeAuthorReference,
    },
    After {
        #[serde(rename = "ref")]
        reference: MergeAuthorReference,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum MergeAuthorReference {
    External {
        token: MergeToken,
    },
    Slot {
        slot: u32,
        #[serde(default)]
        output: Option<MergeAuthorSlotOutput>,
        #[serde(default, rename = "scalarOffset")]
        scalar_offset: Option<u16>,
    },
    ExternalScalar {
        selector: MergeScalarSelector,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
enum MergeAuthorSlotOutput {
    Container,
    Scalar,
    Position,
    Node,
    Element,
    Operation,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum MergeAuthorPlanValue {
    Null,
    Boolean {
        value: bool,
    },
    String {
        value: String,
    },
    Integer {
        value: String,
    },
    Float {
        bits: String,
    },
    Bytes {
        base64: String,
    },
    Container {
        kind: ContainerKind,
        #[serde(rename = "ref")]
        reference: MergeAuthorReference,
    },
    Array {
        items: Vec<Self>,
    },
    Object {
        entries: Vec<MergeAuthorPlanObjectEntry>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum MergeAuthorProjection {
    Null,
    Boolean {
        value: bool,
    },
    String {
        value: String,
    },
    Integer {
        value: String,
    },
    Float {
        bits: String,
    },
    Bytes {
        base64: String,
    },
    External {
        token: MergeToken,
    },
    Slot {
        slot: u32,
        output: MergeAuthorSlotOutput,
        #[serde(default, rename = "scalarOffset")]
        scalar_offset: Option<u16>,
    },
    Array {
        items: Vec<Self>,
    },
    Object {
        entries: Vec<MergeAuthorProjectionObjectEntry>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MergeAuthorProjectionObjectEntry {
    key: String,
    value: MergeAuthorProjection,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MergeAuthorPlanObjectEntry {
    key: String,
    value: MergeAuthorPlanValue,
}

enum MergeAuthorSlot {
    Container(MergeCreatedContainer),
    Operation(MergeToken),
    Text(MergeTextInsertion),
    Placement(MergePlacement),
}

pub struct MergeAuthorExecution {
    pub group_id: MergeToken,
    pub result: serde_json::Value,
    pub update: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MergeScalarSelector {
    pub operation_id: MergeToken,
    pub scalar_offset: u16,
}

#[derive(Clone, Debug)]
pub struct MergeCreatedContainer {
    pub id: MergeToken,
    pub operation_id: MergeToken,
}

/// An element or node placed by this group: its identity, the operation, and the placement.
#[derive(Clone, Debug)]
pub struct MergePlacement {
    pub id: MergeToken,
    pub operation_id: MergeToken,
    pub position_id: MergeToken,
}

#[derive(Clone, Debug)]
pub struct MergeTextInsertion {
    pub operation_id: MergeToken,
    pub scalars: Vec<MergeScalarSelector>,
}

pub struct MergeFieldDraft {
    pub(crate) scope: CausalScope,
    pub(crate) inner: MergeGroupDraft,
    positions: HashMap<Vec<u8>, merge::GroupPosition>,
}

pub struct MergeEncodedGroup {
    pub group_id: MergeToken,
    pub update: Vec<u8>,
}

pub struct MergeVisibilityGroup {
    pub group_id: MergeToken,
    pub operation_id: MergeToken,
    pub update: Vec<u8>,
}

impl MergeFieldDraft {
    pub(crate) fn new(scope: CausalScope, inner: MergeGroupDraft) -> Self {
        Self {
            scope,
            inner,
            positions: HashMap::new(),
        }
    }

    pub(crate) fn into_parts(self) -> (CausalScope, MergeGroupDraft) {
        (self.scope, self.inner)
    }

    pub fn create_container(
        &mut self,
        kind: ContainerKind,
    ) -> Result<MergeCreatedContainer, StorageError> {
        let container = self.inner.author.container_create(kind)?;
        Ok(MergeCreatedContainer {
            id: self.token(IdentityKind::Container, container.operation())?,
            operation_id: self.token(IdentityKind::Operation, container.operation())?,
        })
    }

    pub fn map_assign(
        &mut self,
        container: Option<&MergeToken>,
        key: impl Into<String>,
        value: MergeAuthorValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self
            .inner
            .author
            .map_assign(container.as_ref(), key, value)?;
        self.operation_token(&operation)
    }

    pub fn register_assign(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeAuthorValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self
            .inner
            .author
            .register_assign(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub fn count_add(
        &mut self,
        container: Option<&MergeToken>,
        delta: impl Into<String>,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let operation = self.inner.author.count_add(container.as_ref(), delta)?;
        self.operation_token(&operation)
    }

    pub fn set_add(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeAuthorValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.author.set_add(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub fn set_retract(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeAuthorValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.author.set_retract(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub fn map_retract(
        &mut self,
        container: Option<&MergeToken>,
        key: impl Into<String>,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let operation = self.inner.author.map_retract(container.as_ref(), key)?;
        self.operation_token(&operation)
    }

    pub fn tree_insert(
        &mut self,
        container: &MergeToken,
        parent: Option<&MergeToken>,
        after: Option<&MergeToken>,
        value: MergeAuthorValue,
    ) -> Result<MergePlacement, StorageError> {
        let container = self.container_id(container)?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let after = after.map(|token| self.node_id(token)).transpose()?;
        let value = self.value(value)?;
        let node = self.inner.author.tree_insert(
            Some(&container),
            parent.as_ref(),
            after.as_ref(),
            value,
        )?;
        self.placement(IdentityKind::Node, node.operation())
    }

    pub fn text_insert(
        &mut self,
        container: &MergeToken,
        after: Option<&MergeScalarSelector>,
        text: impl Into<String>,
    ) -> Result<MergeTextInsertion, StorageError> {
        let container = self.container_id(container)?;
        let after = after.map(|selector| self.scalar(selector)).transpose()?;
        let insertion = self
            .inner
            .author
            .text_insert(Some(&container), after.as_ref(), text)?;
        let operation_id = self.operation_token(&insertion.operation_id)?;
        let scalars = insertion
            .scalars
            .into_iter()
            .map(|scalar| MergeScalarSelector {
                operation_id: operation_id.clone(),
                scalar_offset: scalar.scalar_offset,
            })
            .collect();
        Ok(MergeTextInsertion {
            operation_id,
            scalars,
        })
    }

    pub fn position_capture(
        &mut self,
        container: Option<&MergeToken>,
        parent: Option<&MergeToken>,
        index: u64,
        affinity: PositionAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let position = self.inner.author.position_capture(
            container.as_ref(),
            parent.as_ref(),
            index,
            affinity,
        )?;
        let bytes = position
            .encode_token(self.scope.lineage_key, self.scope.epoch)
            .map_err(author_error)?;
        self.positions.insert(bytes.clone(), position);
        Ok(MergeToken {
            key: PositionTokenValue::key(&bytes),
            bytes,
        })
    }

    fn position_end(
        &mut self,
        container: Option<&MergeToken>,
        parent: Option<&MergeToken>,
        kind: PositionKind,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let position = self
            .inner
            .author
            .position_end(container.as_ref(), parent.as_ref(), kind)?;
        let bytes = position
            .encode_token(self.scope.lineage_key, self.scope.epoch)
            .map_err(author_error)?;
        self.positions.insert(bytes.clone(), position);
        Ok(MergeToken {
            key: PositionTokenValue::key(&bytes),
            bytes,
        })
    }

    fn position_relative_id(
        &mut self,
        container: Option<&MergeToken>,
        parent: Option<&MergeToken>,
        kind: PositionKind,
        reference: &MergeToken,
        affinity: PositionAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let position_id = self.position_id(reference)?;
        let position = self.inner.author.position_relative_id(
            container.as_ref(),
            parent.as_ref(),
            kind,
            &position_id,
            affinity,
        )?;
        let bytes = position
            .encode_token(self.scope.lineage_key, self.scope.epoch)
            .map_err(author_error)?;
        self.positions.insert(bytes.clone(), position);
        Ok(MergeToken {
            key: PositionTokenValue::key(&bytes),
            bytes,
        })
    }

    fn position_relative_scalar(
        &mut self,
        container: Option<&MergeToken>,
        selector: &MergeScalarSelector,
        affinity: PositionAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalar = self.scalar(selector)?;
        let position =
            self.inner
                .author
                .position_relative_scalar(container.as_ref(), &scalar, affinity)?;
        let bytes = position
            .encode_token(self.scope.lineage_key, self.scope.epoch)
            .map_err(author_error)?;
        self.positions.insert(bytes.clone(), position);
        Ok(MergeToken {
            key: PositionTokenValue::key(&bytes),
            bytes,
        })
    }

    pub fn tree_insert_at(
        &mut self,
        container: Option<&MergeToken>,
        position: &MergeToken,
        value: MergeAuthorValue,
    ) -> Result<MergePlacement, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let position = self.group_position(position, &position_container, PositionKind::Tree)?;
        let value = self.value(value)?;
        let node = self
            .inner
            .author
            .tree_insert_at(container.as_ref(), &position, value)?;
        self.placement(IdentityKind::Node, node.operation())
    }

    pub fn sequence_insert_at(
        &mut self,
        container: Option<&MergeToken>,
        position: &MergeToken,
        value: MergeAuthorValue,
    ) -> Result<MergePlacement, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let position =
            self.group_position(position, &position_container, PositionKind::Sequence)?;
        let value = self.value(value)?;
        let element = self
            .inner
            .author
            .sequence_insert_at(container.as_ref(), &position, value)?;
        self.placement(IdentityKind::Element, element.operation())
    }

    pub fn sequence_move_at(
        &mut self,
        container: Option<&MergeToken>,
        element: &MergeToken,
        position: &MergeToken,
    ) -> Result<MergePlacement, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let element_token = element.clone();
        let element = self.element_id(element)?;
        let position =
            self.group_position(position, &position_container, PositionKind::Sequence)?;
        let operation =
            self.inner
                .author
                .sequence_move_at(container.as_ref(), &element, &position)?;
        self.moved(element_token, &operation)
    }

    pub fn sequence_retract(
        &mut self,
        container: Option<&MergeToken>,
        element: &MergeToken,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let element = self.element_id(element)?;
        let operation = self
            .inner
            .author
            .sequence_retract(container.as_ref(), &element)?;
        self.operation_token(&operation)
    }

    pub fn text_insert_at(
        &mut self,
        container: Option<&MergeToken>,
        position: &MergeToken,
        text: impl Into<String>,
    ) -> Result<MergeTextInsertion, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let position = self.group_position(position, &position_container, PositionKind::Text)?;
        let insertion = self
            .inner
            .author
            .text_insert_at(container.as_ref(), &position, text)?;
        let operation_id = self.operation_token(&insertion.operation_id)?;
        let scalars = insertion
            .scalars
            .into_iter()
            .map(|scalar| MergeScalarSelector {
                operation_id: operation_id.clone(),
                scalar_offset: scalar.scalar_offset,
            })
            .collect();
        Ok(MergeTextInsertion {
            operation_id,
            scalars,
        })
    }

    pub fn text_mark_assign(
        &mut self,
        container: Option<&MergeToken>,
        scalars: &[MergeScalarSelector],
        key: impl Into<String>,
        value: MergeAuthorValue,
        affinity: TextMarkAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalars = scalars
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let value = self.value(value)?;
        let operation = self.inner.author.text_mark_assign(
            container.as_ref(),
            &scalars,
            key,
            value,
            affinity,
        )?;
        self.operation_token(&operation)
    }

    pub fn tree_move_at(
        &mut self,
        container: Option<&MergeToken>,
        node: &MergeToken,
        position: &MergeToken,
    ) -> Result<MergePlacement, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let node_token = node.clone();
        let node = self.node_id(node)?;
        let position = self.group_position(position, &position_container, PositionKind::Tree)?;
        let operation = self
            .inner
            .author
            .tree_move_at(container.as_ref(), &node, &position)?;
        self.moved(node_token, &operation)
    }

    pub fn tree_retract(
        &mut self,
        container: Option<&MergeToken>,
        node: &MergeToken,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let node = self.node_id(node)?;
        let operation = self.inner.author.tree_retract(container.as_ref(), &node)?;
        self.operation_token(&operation)
    }

    pub fn text_mark_retract(
        &mut self,
        container: Option<&MergeToken>,
        scalars: &[MergeScalarSelector],
        key: impl Into<String>,
        affinity: TextMarkAffinity,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalars = scalars
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let operation =
            self.inner
                .author
                .text_mark_retract(container.as_ref(), &scalars, key, affinity)?;
        self.operation_token(&operation)
    }

    pub fn text_retract(
        &mut self,
        container: Option<&MergeToken>,
        scalars: &[MergeScalarSelector],
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalars = scalars
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let operation = self
            .inner
            .author
            .text_retract(container.as_ref(), &scalars)?;
        self.operation_token(&operation)
    }

    pub(crate) fn execute_plan(
        &mut self,
        plan: MergeAuthorPlan,
    ) -> Result<serde_json::Value, StorageError> {
        let mut slots = Vec::new();
        for command in plan.commands {
            self.execute_command(command, &mut slots)?;
        }
        Self::projection(&slots, plan.result)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the plan dispatcher keeps the wire command surface exhaustive"
    )]
    fn execute_command(
        &mut self,
        command: MergeAuthorCommand,
        slots: &mut Vec<MergeAuthorSlot>,
    ) -> Result<(), StorageError> {
        match command {
            MergeAuthorCommand::ContainerCreate { slot, kind } => {
                let value = MergeAuthorSlot::Container(self.create_container(kind)?);
                Self::insert_slot(slots, slot, value)
            }
            MergeAuthorCommand::RegisterAssign {
                slot,
                target,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let operation =
                    self.register_assign(target.as_ref(), Self::plan_value(slots, value)?)?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::CountAdd {
                slot,
                target,
                delta,
            } => {
                let target = Self::target(slots, &target)?;
                let operation = self.count_add(target.as_ref(), delta)?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::SetAdd {
                slot,
                target,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let operation = self.set_add(target.as_ref(), Self::plan_value(slots, value)?)?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::SetRetract {
                slot,
                target,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let operation =
                    self.set_retract(target.as_ref(), Self::plan_value(slots, value)?)?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::MapAssign {
                slot,
                target,
                key,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let operation =
                    self.map_assign(target.as_ref(), key, Self::plan_value(slots, value)?)?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::MapRetract { slot, target, key } => {
                let target = Self::target(slots, &target)?;
                let operation = self.map_retract(target.as_ref(), key)?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::TextInsert {
                slot,
                target,
                anchor,
                text,
            } => {
                let target = Self::target(slots, &target)?;
                let position = self.plan_text_position(target.as_ref(), &anchor, slots)?;
                let inserted = self.text_insert_at(target.as_ref(), &position, text)?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Text(inserted))
            }
            MergeAuthorCommand::SequenceInsert {
                slot,
                target,
                anchor,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let position = self.plan_position(
                    target.as_ref(),
                    None,
                    &anchor,
                    slots,
                    PositionKind::Sequence,
                )?;
                let inserted = self.sequence_insert_at(
                    target.as_ref(),
                    &position,
                    Self::plan_value(slots, value)?,
                )?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Placement(inserted))
            }
            MergeAuthorCommand::SequenceMove {
                slot,
                target,
                element,
                anchor,
            } => {
                let target = Self::target(slots, &target)?;
                let element = Self::element_reference(slots, &element)?;
                let position = self.plan_position(
                    target.as_ref(),
                    None,
                    &anchor,
                    slots,
                    PositionKind::Sequence,
                )?;
                let moved = self.sequence_move_at(target.as_ref(), &element, &position)?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Placement(moved))
            }
            MergeAuthorCommand::SequenceRetract {
                slot,
                target,
                element,
            } => {
                let target = Self::target(slots, &target)?;
                let element = Self::element_reference(slots, &element)?;
                let operation = self.sequence_retract(target.as_ref(), &element)?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::TreeInsert {
                slot,
                target,
                parent,
                anchor,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let parent = parent
                    .as_ref()
                    .map(|reference| Self::node_reference(slots, reference))
                    .transpose()?;
                let position = self.plan_position(
                    target.as_ref(),
                    parent.as_ref(),
                    &anchor,
                    slots,
                    PositionKind::Tree,
                )?;
                let inserted = self.tree_insert_at(
                    target.as_ref(),
                    &position,
                    Self::plan_value(slots, value)?,
                )?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Placement(inserted))
            }
            MergeAuthorCommand::TreeMove {
                slot,
                target,
                node,
                parent,
                anchor,
            } => {
                let target = Self::target(slots, &target)?;
                let node = Self::node_reference(slots, &node)?;
                let parent = parent
                    .as_ref()
                    .map(|reference| Self::node_reference(slots, reference))
                    .transpose()?;
                let position = self.plan_position(
                    target.as_ref(),
                    parent.as_ref(),
                    &anchor,
                    slots,
                    PositionKind::Tree,
                )?;
                let moved = self.tree_move_at(target.as_ref(), &node, &position)?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Placement(moved))
            }
            MergeAuthorCommand::TreeRetract { slot, target, node } => {
                let target = Self::target(slots, &target)?;
                let node = Self::node_reference(slots, &node)?;
                let operation = self.tree_retract(target.as_ref(), &node)?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::TextMarkAssign {
                slot,
                target,
                scalars,
                key,
                value,
                affinity,
            } => {
                let target = Self::target(slots, &target)?;
                let scalars = scalars
                    .iter()
                    .map(|reference| self.scalar_reference(slots, reference))
                    .collect::<Result<Vec<_>, _>>()?;
                let operation = self.text_mark_assign(
                    target.as_ref(),
                    &scalars,
                    key,
                    Self::plan_value(slots, value)?,
                    affinity,
                )?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::TextRetract {
                slot,
                target,
                scalars,
            } => {
                let target = Self::target(slots, &target)?;
                let scalars = scalars
                    .iter()
                    .map(|reference| self.scalar_reference(slots, reference))
                    .collect::<Result<Vec<_>, _>>()?;
                let operation = self.text_retract(target.as_ref(), &scalars)?;
                Self::operation_slot(slots, slot, operation)
            }
            MergeAuthorCommand::TextMarkRetract {
                slot,
                target,
                scalars,
                key,
                affinity,
            } => {
                let target = Self::target(slots, &target)?;
                let scalars = scalars
                    .iter()
                    .map(|reference| self.scalar_reference(slots, reference))
                    .collect::<Result<Vec<_>, _>>()?;
                let operation = self.text_mark_retract(target.as_ref(), &scalars, key, affinity)?;
                Self::operation_slot(slots, slot, operation)
            }
        }
    }

    fn insert_slot(
        slots: &mut Vec<MergeAuthorSlot>,
        slot: u32,
        value: MergeAuthorSlot,
    ) -> Result<(), StorageError> {
        if usize::try_from(slot).ok() != Some(slots.len()) {
            return Err(author_error("slots must be monotonic"));
        }
        slots.push(value);
        Ok(())
    }

    fn operation_slot(
        slots: &mut Vec<MergeAuthorSlot>,
        slot: u32,
        operation: MergeToken,
    ) -> Result<(), StorageError> {
        Self::insert_slot(slots, slot, MergeAuthorSlot::Operation(operation))
    }

    fn slot(slots: &[MergeAuthorSlot], slot: u32) -> Result<&MergeAuthorSlot, StorageError> {
        usize::try_from(slot)
            .ok()
            .and_then(|slot| slots.get(slot))
            .ok_or_else(|| author_error("slot is forward or missing"))
    }

    fn target(
        slots: &[MergeAuthorSlot],
        target: &MergeAuthorTarget,
    ) -> Result<Option<MergeToken>, StorageError> {
        match target {
            MergeAuthorTarget::Root => Ok(None),
            MergeAuthorTarget::Slot { slot } => Ok(Some(Self::container_slot(slots, *slot)?)),
            MergeAuthorTarget::External { token } => Ok(Some(token.clone())),
        }
    }

    fn container_slot(slots: &[MergeAuthorSlot], slot: u32) -> Result<MergeToken, StorageError> {
        match Self::slot(slots, slot)? {
            MergeAuthorSlot::Container(container) => Ok(container.id.clone()),
            _ => Err(author_error("slot is not a container")),
        }
    }

    fn scalar_reference(
        &self,
        slots: &[MergeAuthorSlot],
        reference: &MergeAuthorReference,
    ) -> Result<MergeScalarSelector, StorageError> {
        match reference {
            MergeAuthorReference::ExternalScalar { selector } => {
                self.scalar(selector)?;
                Ok(selector.clone())
            }
            MergeAuthorReference::Slot {
                slot,
                output,
                scalar_offset,
            } if *output == Some(MergeAuthorSlotOutput::Scalar) => {
                match Self::slot(slots, *slot)? {
                    MergeAuthorSlot::Text(insertion) => insertion
                        .scalars
                        .get(usize::from(scalar_offset.ok_or_else(|| {
                            author_error("scalar slot needs an offset")
                        })?))
                        .cloned()
                        .ok_or_else(|| author_error("scalar slot offset is unknown")),
                    _ => Err(author_error("slot is not text")),
                }
            }
            MergeAuthorReference::External { .. } | MergeAuthorReference::Slot { .. } => {
                Err(author_error("reference is not a scalar"))
            }
        }
    }

    fn node_reference(
        slots: &[MergeAuthorSlot],
        reference: &MergeAuthorReference,
    ) -> Result<MergeToken, StorageError> {
        match reference {
            MergeAuthorReference::External { token } => Ok(token.clone()),
            MergeAuthorReference::Slot { slot, output, .. }
                if *output == Some(MergeAuthorSlotOutput::Node) =>
            {
                match Self::slot(slots, *slot)? {
                    MergeAuthorSlot::Placement(placed) => Ok(placed.id.clone()),
                    _ => Err(author_error("slot is not a placement")),
                }
            }
            _ => Err(author_error("reference is not a node")),
        }
    }

    fn element_reference(
        slots: &[MergeAuthorSlot],
        reference: &MergeAuthorReference,
    ) -> Result<MergeToken, StorageError> {
        match reference {
            MergeAuthorReference::External { token } => Ok(token.clone()),
            MergeAuthorReference::Slot { slot, output, .. }
                if *output == Some(MergeAuthorSlotOutput::Element) =>
            {
                match Self::slot(slots, *slot)? {
                    MergeAuthorSlot::Placement(placed) => Ok(placed.id.clone()),
                    _ => Err(author_error("slot is not a placement")),
                }
            }
            MergeAuthorReference::ExternalScalar { .. } => {
                Err(author_error("reference is not an element"))
            }
            MergeAuthorReference::Slot { .. } => Err(author_error("reference is not an element")),
        }
    }

    fn position_reference(
        slots: &[MergeAuthorSlot],
        reference: &MergeAuthorReference,
    ) -> Result<MergeToken, StorageError> {
        match reference {
            MergeAuthorReference::External { token } => Ok(token.clone()),
            MergeAuthorReference::Slot { slot, output, .. }
                if *output == Some(MergeAuthorSlotOutput::Position) =>
            {
                match Self::slot(slots, *slot)? {
                    MergeAuthorSlot::Placement(placed) => Ok(placed.position_id.clone()),
                    _ => Err(author_error("slot is not a placement")),
                }
            }
            _ => Err(author_error("reference is not a placement")),
        }
    }

    fn plan_text_position(
        &mut self,
        container: Option<&MergeToken>,
        anchor: &MergeAuthorAnchor,
        slots: &[MergeAuthorSlot],
    ) -> Result<MergeToken, StorageError> {
        match anchor {
            MergeAuthorAnchor::Start => {
                self.position_capture(container, None, 0, PositionAffinity::Left)
            }
            MergeAuthorAnchor::End => self.position_end(container, None, PositionKind::Text),
            MergeAuthorAnchor::Before { reference } => self.position_relative_scalar(
                container,
                &self.scalar_reference(slots, reference)?,
                PositionAffinity::Right,
            ),
            MergeAuthorAnchor::After { reference } => self.position_relative_scalar(
                container,
                &self.scalar_reference(slots, reference)?,
                PositionAffinity::Left,
            ),
        }
    }

    fn plan_position(
        &mut self,
        container: Option<&MergeToken>,
        parent: Option<&MergeToken>,
        anchor: &MergeAuthorAnchor,
        slots: &[MergeAuthorSlot],
        kind: PositionKind,
    ) -> Result<MergeToken, StorageError> {
        match anchor {
            MergeAuthorAnchor::Start => {
                self.position_capture(container, parent, 0, PositionAffinity::Left)
            }
            MergeAuthorAnchor::End => self.position_end(container, parent, kind),
            MergeAuthorAnchor::Before { reference } => self.position_relative_id(
                container,
                parent,
                kind,
                &Self::position_reference(slots, reference)?,
                PositionAffinity::Right,
            ),
            MergeAuthorAnchor::After { reference } => self.position_relative_id(
                container,
                parent,
                kind,
                &Self::position_reference(slots, reference)?,
                PositionAffinity::Left,
            ),
        }
    }

    fn plan_value(
        slots: &[MergeAuthorSlot],
        value: MergeAuthorPlanValue,
    ) -> Result<MergeAuthorValue, StorageError> {
        Ok(match value {
            MergeAuthorPlanValue::Null => MergeAuthorValue::Null,
            MergeAuthorPlanValue::Boolean { value } => MergeAuthorValue::Boolean(value),
            MergeAuthorPlanValue::String { value } => MergeAuthorValue::String(value),
            MergeAuthorPlanValue::Integer { value } => MergeAuthorValue::Integer(value),
            MergeAuthorPlanValue::Float { bits } => MergeAuthorValue::Float(bits),
            MergeAuthorPlanValue::Bytes { base64 } => MergeAuthorValue::Bytes(base64),
            MergeAuthorPlanValue::Container { kind, reference } => match reference {
                MergeAuthorReference::Slot {
                    slot,
                    output: Some(MergeAuthorSlotOutput::Container),
                    ..
                } => MergeAuthorValue::Container {
                    id: Self::container_slot(slots, slot)?,
                    kind,
                },
                MergeAuthorReference::External { token } => {
                    MergeAuthorValue::Container { id: token, kind }
                }
                _ => return Err(author_error("container value needs a container reference")),
            },
            MergeAuthorPlanValue::Array { items } => MergeAuthorValue::Array(
                items
                    .into_iter()
                    .map(|item| Self::plan_value(slots, item))
                    .collect::<Result<_, _>>()?,
            ),
            MergeAuthorPlanValue::Object { entries } => MergeAuthorValue::Object(
                entries
                    .into_iter()
                    .map(|entry| Ok((entry.key, Self::plan_value(slots, entry.value)?)))
                    .collect::<Result<_, StorageError>>()?,
            ),
        })
    }

    fn projection(
        slots: &[MergeAuthorSlot],
        projection: MergeAuthorProjection,
    ) -> Result<serde_json::Value, StorageError> {
        Ok(match projection {
            MergeAuthorProjection::Null => serde_json::Value::Null,
            MergeAuthorProjection::Boolean { value } => {
                serde_json::json!({"type": "boolean", "value": value})
            }
            MergeAuthorProjection::String { value } => {
                serde_json::json!({"type": "string", "value": value})
            }
            MergeAuthorProjection::Integer { value } => {
                serde_json::json!({"type": "integer", "value": value})
            }
            MergeAuthorProjection::Float { bits } => {
                serde_json::json!({"type": "float", "bits": bits})
            }
            MergeAuthorProjection::Bytes { base64 } => {
                serde_json::json!({"type": "bytes", "base64": base64})
            }
            MergeAuthorProjection::External { token } => {
                serde_json::to_value(token).map_err(author_error)?
            }
            MergeAuthorProjection::Slot {
                slot,
                output,
                scalar_offset,
            } => match (Self::slot(slots, slot)?, output) {
                (MergeAuthorSlot::Container(value), MergeAuthorSlotOutput::Container) => {
                    serde_json::to_value(&value.id)
                }
                (MergeAuthorSlot::Operation(value), MergeAuthorSlotOutput::Operation) => {
                    serde_json::to_value(value)
                }
                (MergeAuthorSlot::Text(value), MergeAuthorSlotOutput::Operation) => {
                    serde_json::to_value(&value.operation_id)
                }
                (MergeAuthorSlot::Text(value), MergeAuthorSlotOutput::Scalar) => {
                    let scalar = value
                        .scalars
                        .get(usize::from(scalar_offset.ok_or_else(|| {
                            author_error("scalar projection needs an offset")
                        })?))
                        .ok_or_else(|| author_error("scalar projection offset is unknown"))?;
                    serde_json::to_value(scalar)
                }
                (
                    MergeAuthorSlot::Placement(value),
                    MergeAuthorSlotOutput::Element | MergeAuthorSlotOutput::Node,
                ) => serde_json::to_value(&value.id),
                (MergeAuthorSlot::Placement(value), MergeAuthorSlotOutput::Position) => {
                    serde_json::to_value(&value.position_id)
                }
                _ => return Err(author_error("projection output does not match its slot")),
            }
            .map_err(author_error)?,
            MergeAuthorProjection::Array { items } => serde_json::Value::Array(
                items
                    .into_iter()
                    .map(|item| Self::projection(slots, item))
                    .collect::<Result<_, _>>()?,
            ),
            MergeAuthorProjection::Object { entries } => serde_json::Value::Object(
                entries
                    .into_iter()
                    .map(|entry| Ok((entry.key, Self::projection(slots, entry.value)?)))
                    .collect::<Result<_, StorageError>>()?,
            ),
        })
    }

    fn value(&self, value: MergeAuthorValue) -> Result<CanonicalValue, StorageError> {
        Ok(match value {
            MergeAuthorValue::Null => CanonicalValue::Null,
            MergeAuthorValue::Boolean(value) => CanonicalValue::Boolean { value },
            MergeAuthorValue::String(value) => CanonicalValue::String { value },
            MergeAuthorValue::Integer(value) => CanonicalValue::Integer { value },
            MergeAuthorValue::Float(bits) => CanonicalValue::Float { bits },
            MergeAuthorValue::Bytes(base64) => CanonicalValue::Bytes { base64 },
            MergeAuthorValue::Container { id, kind } => {
                let container = self.container_id(&id)?;
                let value = self.inner.author.container_value(&container)?;
                let CanonicalValue::Container {
                    kind: actual_kind, ..
                } = value
                else {
                    unreachable!("container values retain their kind")
                };
                if actual_kind != kind {
                    return Err(author_error("container token kind mismatch"));
                }
                value
            }
            MergeAuthorValue::Array(items) => CanonicalValue::Array {
                items: items
                    .into_iter()
                    .map(|item| self.value(item))
                    .collect::<Result<_, _>>()?,
            },
            MergeAuthorValue::Object(entries) => {
                let mut entries = entries
                    .into_iter()
                    .map(|(key, value)| {
                        Ok(ObjectEntry {
                            key,
                            value: self.value(value)?,
                        })
                    })
                    .collect::<Result<Vec<_>, StorageError>>()?;
                entries.sort_by(|left, right| left.key.as_bytes().cmp(right.key.as_bytes()));
                if entries.windows(2).any(|pair| pair[0].key == pair[1].key) {
                    return Err(author_error("object keys are duplicated"));
                }
                CanonicalValue::Object { entries }
            }
        })
    }

    fn checked_identity(
        &self,
        token: &MergeToken,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, StorageError> {
        token.identity(self.scope, kind).map_err(author_error)
    }

    fn group_position(
        &self,
        token: &MergeToken,
        container: &PositionContainer,
        kind: PositionKind,
    ) -> Result<merge::GroupPosition, StorageError> {
        token
            .position(self.scope, container, kind)
            .map_err(author_error)?;
        self.positions
            .get(&token.bytes)
            .cloned()
            .ok_or_else(|| author_error("position token belongs to another group"))
    }

    fn position_container(
        &self,
        token: Option<&MergeToken>,
    ) -> Result<PositionContainer, StorageError> {
        MergeToken::position_container(self.scope, token).map_err(author_error)
    }

    fn container_id(&self, token: &MergeToken) -> Result<merge::ContainerId, StorageError> {
        self.checked_identity(token, IdentityKind::Container)?
            .container_id()
            .map_err(author_error)
    }

    fn node_id(&self, token: &MergeToken) -> Result<merge::NodeId, StorageError> {
        self.checked_identity(token, IdentityKind::Node)?
            .node_id()
            .map_err(author_error)
    }

    fn element_id(&self, token: &MergeToken) -> Result<merge::ElementId, StorageError> {
        self.checked_identity(token, IdentityKind::Element)?
            .element_id()
            .map_err(author_error)
    }

    fn position_id(&self, token: &MergeToken) -> Result<merge::PositionId, StorageError> {
        self.checked_identity(token, IdentityKind::Position)?
            .position_id()
            .map_err(author_error)
    }

    fn scalar(&self, selector: &MergeScalarSelector) -> Result<merge::ScalarId, StorageError> {
        let operation_id = self
            .checked_identity(&selector.operation_id, IdentityKind::Operation)?
            .operation_id()
            .map_err(author_error)?;
        Ok(merge::ScalarId {
            operation_id,
            scalar_offset: selector.scalar_offset,
        })
    }

    fn operation_token(&self, operation: &merge::OperationId) -> Result<MergeToken, StorageError> {
        self.token(IdentityKind::Operation, operation)
    }

    fn token(
        &self,
        kind: IdentityKind,
        operation: &merge::OperationId,
    ) -> Result<MergeToken, StorageError> {
        identity_token(self.scope, kind, operation)
    }

    /// The placement a move produces: the moved element or node under its new position.
    fn moved(
        &self,
        id: MergeToken,
        operation: &merge::OperationId,
    ) -> Result<MergePlacement, StorageError> {
        Ok(MergePlacement {
            id,
            operation_id: self.token(IdentityKind::Operation, operation)?,
            position_id: self.token(IdentityKind::Position, operation)?,
        })
    }

    /// The placement an insert produces: its identity, the operation, and the position are all
    /// spelled by the one operation, under three kinds.
    fn placement(
        &self,
        kind: IdentityKind,
        operation: &merge::OperationId,
    ) -> Result<MergePlacement, StorageError> {
        Ok(MergePlacement {
            id: self.token(kind, operation)?,
            operation_id: self.token(IdentityKind::Operation, operation)?,
            position_id: self.token(IdentityKind::Position, operation)?,
        })
    }
}

pub(crate) fn group_token(
    scope: CausalScope,
    group: &merge::GroupId,
) -> Result<MergeToken, StorageError> {
    let bytes = GroupTokenValue::new(scope.lineage_key, scope.epoch, group)
        .encode()
        .map_err(author_error)?
        .to_vec();
    Ok(MergeToken {
        key: GroupTokenValue::key(&bytes),
        bytes,
    })
}

pub(crate) fn identity_token(
    scope: CausalScope,
    kind: IdentityKind,
    operation: &merge::OperationId,
) -> Result<MergeToken, StorageError> {
    let bytes = IdentityTokenValue::new(scope.lineage_key, scope.epoch, kind, operation)
        .encode()
        .map_err(author_error)?
        .to_vec();
    Ok(MergeToken {
        key: IdentityTokenValue::key(&bytes),
        bytes,
    })
}

fn author_error(error: impl std::fmt::Display) -> StorageError {
    StorageError::Unsatisfiable(format!("merge field authoring refused: {error}"))
}
