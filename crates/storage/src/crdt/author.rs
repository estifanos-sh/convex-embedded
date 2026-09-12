use std::collections::HashMap;

use merge::checkpoint::CausalScope;
use merge::protocol::{CanonicalValue, ContainerKind, ObjectEntry, TextMarkAffinity};
use merge::token::{
    decode_identity_token, decode_position_token, encode_container_id_token,
    encode_container_operation_token, encode_element_id_token, encode_element_operation_token,
    encode_element_position_token, encode_group_id_token, encode_node_id_token,
    encode_node_operation_token, encode_node_position_token, encode_operation_id_token,
    group_token_key, identity_token_key, position_token_key, validate_position_token_scope,
    IdentityKind, PositionAffinity, PositionContainer, PositionKind,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store::CrdtGroupDraft;
use crate::{CrdtFieldKind, StorageError};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CrdtToken {
    pub bytes: Vec<u8>,
    pub key: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CrdtFieldAuthorRequest {
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: CrdtFieldKind,
}

#[derive(Clone, Debug)]
pub enum CrdtAuthorValue {
    Null,
    Boolean(bool),
    String(String),
    Integer(String),
    Float(String),
    Bytes(String),
    Container { id: CrdtToken, kind: ContainerKind },
    Array(Vec<Self>),
    Object(Vec<(String, Self)>),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum CrdtAuthorValueWire {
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
        id: CrdtToken,
        kind: ContainerKind,
    },
    Array {
        items: Vec<Self>,
    },
    Object {
        entries: Vec<CrdtAuthorObjectEntryWire>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CrdtAuthorObjectEntryWire {
    key: String,
    value: CrdtAuthorValueWire,
}

impl CrdtAuthorValue {
    pub fn from_json(json: &str) -> Result<Self, StorageError> {
        serde_json::from_str::<CrdtAuthorValueWire>(json)
            .map(Self::from)
            .map_err(|error| author_error(format!("invalid author value: {error}")))
    }
}

impl From<CrdtAuthorValueWire> for CrdtAuthorValue {
    fn from(value: CrdtAuthorValueWire) -> Self {
        match value {
            CrdtAuthorValueWire::Null => Self::Null,
            CrdtAuthorValueWire::Boolean { value } => Self::Boolean(value),
            CrdtAuthorValueWire::String { value } => Self::String(value),
            CrdtAuthorValueWire::Integer { value } => Self::Integer(value),
            CrdtAuthorValueWire::Float { bits } => Self::Float(bits),
            CrdtAuthorValueWire::Bytes { base64 } => Self::Bytes(base64),
            CrdtAuthorValueWire::Container { id, kind } => Self::Container { id, kind },
            CrdtAuthorValueWire::Array { items } => {
                Self::Array(items.into_iter().map(Self::from).collect())
            }
            CrdtAuthorValueWire::Object { entries } => Self::Object(
                entries
                    .into_iter()
                    .map(|entry| (entry.key, Self::from(entry.value)))
                    .collect(),
            ),
        }
    }
}

const AUTHOR_PLAN_MAX_BYTES: usize = 262_144;
const AUTHOR_PLAN_MAX_COMMANDS: usize = 256;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CrdtAuthorPlan {
    commands: Vec<CrdtAuthorCommand>,
    result: CrdtAuthorProjection,
}

impl CrdtAuthorPlan {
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
enum CrdtAuthorCommand {
    ContainerCreate {
        slot: u32,
        kind: ContainerKind,
    },
    RegisterAssign {
        slot: u32,
        target: CrdtAuthorTarget,
        value: CrdtAuthorPlanValue,
    },
    CountAdd {
        slot: u32,
        target: CrdtAuthorTarget,
        delta: String,
    },
    SetAdd {
        slot: u32,
        target: CrdtAuthorTarget,
        value: CrdtAuthorPlanValue,
    },
    SetRetract {
        slot: u32,
        target: CrdtAuthorTarget,
        value: CrdtAuthorPlanValue,
    },
    MapAssign {
        slot: u32,
        target: CrdtAuthorTarget,
        key: String,
        value: CrdtAuthorPlanValue,
    },
    MapRetract {
        slot: u32,
        target: CrdtAuthorTarget,
        key: String,
    },
    SequenceInsert {
        slot: u32,
        target: CrdtAuthorTarget,
        anchor: CrdtAuthorAnchor,
        value: CrdtAuthorPlanValue,
    },
    SequenceMove {
        slot: u32,
        target: CrdtAuthorTarget,
        element: CrdtAuthorReference,
        anchor: CrdtAuthorAnchor,
    },
    SequenceRetract {
        slot: u32,
        target: CrdtAuthorTarget,
        element: CrdtAuthorReference,
    },
    TreeInsert {
        slot: u32,
        target: CrdtAuthorTarget,
        parent: Option<CrdtAuthorReference>,
        anchor: CrdtAuthorAnchor,
        value: CrdtAuthorPlanValue,
    },
    TreeMove {
        slot: u32,
        target: CrdtAuthorTarget,
        node: CrdtAuthorReference,
        parent: Option<CrdtAuthorReference>,
        anchor: CrdtAuthorAnchor,
    },
    TreeRetract {
        slot: u32,
        target: CrdtAuthorTarget,
        node: CrdtAuthorReference,
    },
    TextInsert {
        slot: u32,
        target: CrdtAuthorTarget,
        anchor: CrdtAuthorAnchor,
        text: String,
    },
    TextMarkAssign {
        slot: u32,
        target: CrdtAuthorTarget,
        scalars: Vec<CrdtAuthorReference>,
        key: String,
        value: CrdtAuthorPlanValue,
        affinity: TextMarkAffinity,
    },
    TextRetract {
        slot: u32,
        target: CrdtAuthorTarget,
        scalars: Vec<CrdtAuthorReference>,
    },
    TextMarkRetract {
        slot: u32,
        target: CrdtAuthorTarget,
        scalars: Vec<CrdtAuthorReference>,
        key: String,
        affinity: TextMarkAffinity,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum CrdtAuthorTarget {
    Root,
    Slot { slot: u32 },
    External { token: CrdtToken },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum CrdtAuthorAnchor {
    Start,
    End,
    Before {
        #[serde(rename = "ref")]
        reference: CrdtAuthorReference,
    },
    After {
        #[serde(rename = "ref")]
        reference: CrdtAuthorReference,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum CrdtAuthorReference {
    External {
        token: CrdtToken,
    },
    Slot {
        slot: u32,
        #[serde(default)]
        output: Option<CrdtAuthorSlotOutput>,
        #[serde(default, rename = "scalarOffset")]
        scalar_offset: Option<u16>,
    },
    ExternalScalar {
        selector: CrdtScalarSelector,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
enum CrdtAuthorSlotOutput {
    Container,
    Scalar,
    Position,
    Node,
    Element,
    Operation,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum CrdtAuthorPlanValue {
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
        reference: CrdtAuthorReference,
    },
    Array {
        items: Vec<Self>,
    },
    Object {
        entries: Vec<CrdtAuthorPlanObjectEntry>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
enum CrdtAuthorProjection {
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
        token: CrdtToken,
    },
    Slot {
        slot: u32,
        output: CrdtAuthorSlotOutput,
        #[serde(default, rename = "scalarOffset")]
        scalar_offset: Option<u16>,
    },
    Array {
        items: Vec<Self>,
    },
    Object {
        entries: Vec<CrdtAuthorProjectionObjectEntry>,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CrdtAuthorProjectionObjectEntry {
    key: String,
    value: CrdtAuthorProjection,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CrdtAuthorPlanObjectEntry {
    key: String,
    value: CrdtAuthorPlanValue,
}

enum CrdtAuthorSlot {
    Container(CrdtCreatedContainer),
    Operation(CrdtToken),
    Text(CrdtTextInsertion),
    Sequence(CrdtSequenceInsertion),
    Tree(CrdtTreeInsertion),
}

pub struct CrdtAuthorExecution {
    pub group_id: CrdtToken,
    pub result: serde_json::Value,
    pub update: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CrdtScalarSelector {
    pub operation_id: CrdtToken,
    pub scalar_offset: u16,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtCreatedContainer {
    pub id: CrdtToken,
    pub operation_id: CrdtToken,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtTreeInsertion {
    pub id: CrdtToken,
    pub operation_id: CrdtToken,
    pub position_id: CrdtToken,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtSequenceInsertion {
    pub id: CrdtToken,
    pub operation_id: CrdtToken,
    pub position_id: CrdtToken,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtPositionWrite {
    pub id: CrdtToken,
    pub operation_id: CrdtToken,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrdtTextInsertion {
    pub operation_id: CrdtToken,
    pub scalars: Vec<CrdtScalarSelector>,
}

pub struct CrdtFieldDraft {
    pub(crate) scope: CausalScope,
    pub(crate) inner: CrdtGroupDraft,
    positions: HashMap<Vec<u8>, merge::GroupPosition>,
    capsule: Vec<u8>,
}

pub struct CrdtEncodedGroup {
    pub group_id: CrdtToken,
    update: Vec<u8>,
}

pub struct CrdtVisibilityGroup {
    pub group_id: CrdtToken,
    pub operation_id: CrdtToken,
    update: Vec<u8>,
}

impl CrdtVisibilityGroup {
    pub(crate) fn new(group_id: CrdtToken, operation_id: CrdtToken, update: Vec<u8>) -> Self {
        Self {
            group_id,
            operation_id,
            update,
        }
    }

    #[must_use]
    pub fn into_update(self) -> Vec<u8> {
        self.update
    }

    #[cfg(feature = "testkit")]
    #[must_use]
    pub fn update_for_testkit(&self) -> &[u8] {
        &self.update
    }
}

impl CrdtEncodedGroup {
    #[doc(hidden)]
    #[must_use]
    pub fn new(group_id: CrdtToken, update: Vec<u8>) -> Self {
        Self { group_id, update }
    }

    pub(crate) fn into_parts(self) -> (CrdtToken, Vec<u8>) {
        (self.group_id, self.update)
    }

    #[doc(hidden)]
    #[must_use]
    pub fn into_update(self) -> Vec<u8> {
        self.update
    }

    #[cfg(feature = "testkit")]
    #[must_use]
    pub fn update_for_testkit(&self) -> &[u8] {
        &self.update
    }
}

impl CrdtFieldDraft {
    pub(crate) fn new(scope: CausalScope, inner: CrdtGroupDraft) -> Result<Self, StorageError> {
        let capsule = encode_field_author_capsule(scope, &inner.capsule()?)?;
        Ok(Self {
            scope,
            inner,
            positions: HashMap::new(),
            capsule,
        })
    }

    pub(crate) fn for_execution(scope: CausalScope, inner: CrdtGroupDraft) -> Self {
        Self {
            scope,
            inner,
            positions: HashMap::new(),
            capsule: Vec::new(),
        }
    }

    #[doc(hidden)]
    #[must_use]
    pub fn capsule(&self) -> Vec<u8> {
        self.capsule.clone()
    }

    #[doc(hidden)]
    pub fn from_capsule(bytes: &[u8]) -> Result<Self, StorageError> {
        let (scope, author) = decode_field_author_capsule(bytes)?;
        Ok(Self {
            scope,
            inner: CrdtGroupDraft::from_capsule(author)?,
            positions: HashMap::new(),
            capsule: bytes.to_vec(),
        })
    }

    #[doc(hidden)]
    pub fn encode_capsule(self) -> Result<CrdtEncodedGroup, StorageError> {
        let scope = self.scope;
        let authored = self.inner.encode_capsule()?;
        Ok(CrdtEncodedGroup::new(
            group_token(scope, &authored.group_id)?,
            authored.frame().to_vec(),
        ))
    }

    pub(crate) fn into_parts(self) -> (CausalScope, CrdtGroupDraft) {
        (self.scope, self.inner)
    }

    pub fn create_container(
        &mut self,
        kind: ContainerKind,
    ) -> Result<CrdtCreatedContainer, StorageError> {
        let container = self.inner.container_create(kind)?;
        Ok(CrdtCreatedContainer {
            id: self.container_token(&container)?,
            operation_id: self.container_operation_token(&container)?,
        })
    }

    pub fn map_assign(
        &mut self,
        container: Option<&CrdtToken>,
        key: impl Into<String>,
        value: CrdtAuthorValue,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.map_assign(container.as_ref(), key, value)?;
        self.operation_token(&operation)
    }

    pub fn register_assign(
        &mut self,
        container: Option<&CrdtToken>,
        value: CrdtAuthorValue,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.register_assign(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub fn count_add(
        &mut self,
        container: Option<&CrdtToken>,
        delta: impl Into<String>,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let operation = self.inner.count_add(container.as_ref(), delta)?;
        self.operation_token(&operation)
    }

    pub fn set_add(
        &mut self,
        container: Option<&CrdtToken>,
        value: CrdtAuthorValue,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.set_add(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub fn set_retract(
        &mut self,
        container: Option<&CrdtToken>,
        value: CrdtAuthorValue,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.set_retract(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub fn map_retract(
        &mut self,
        container: Option<&CrdtToken>,
        key: impl Into<String>,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let operation = self.inner.map_retract(container.as_ref(), key)?;
        self.operation_token(&operation)
    }

    pub fn tree_insert(
        &mut self,
        container: &CrdtToken,
        parent: Option<&CrdtToken>,
        after: Option<&CrdtToken>,
        value: CrdtAuthorValue,
    ) -> Result<CrdtTreeInsertion, StorageError> {
        let container = self.container_id(container)?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let after = after.map(|token| self.node_id(token)).transpose()?;
        let value = self.value(value)?;
        let node = self
            .inner
            .tree_insert(&container, parent.as_ref(), after.as_ref(), value)?;
        Ok(CrdtTreeInsertion {
            id: self.node_token(&node)?,
            operation_id: self.node_operation_token(&node)?,
            position_id: self.node_position_token(&node)?,
        })
    }

    pub fn text_insert(
        &mut self,
        container: &CrdtToken,
        after: Option<&CrdtScalarSelector>,
        text: impl Into<String>,
    ) -> Result<CrdtTextInsertion, StorageError> {
        let container = self.container_id(container)?;
        let after = after.map(|selector| self.scalar(selector)).transpose()?;
        let insertion = self.inner.text_insert(&container, after.as_ref(), text)?;
        let operation_id = self.operation_token(&insertion.operation_id)?;
        let scalars = insertion
            .scalars
            .into_iter()
            .map(|scalar| CrdtScalarSelector {
                operation_id: operation_id.clone(),
                scalar_offset: scalar.scalar_offset,
            })
            .collect();
        Ok(CrdtTextInsertion {
            operation_id,
            scalars,
        })
    }

    pub fn position_capture(
        &mut self,
        container: Option<&CrdtToken>,
        parent: Option<&CrdtToken>,
        index: u64,
        affinity: PositionAffinity,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let position =
            self.inner
                .position_capture(container.as_ref(), parent.as_ref(), index, affinity)?;
        let bytes = position
            .encode_token(self.scope.lineage_key, self.scope.epoch)
            .map_err(author_error)?;
        self.positions.insert(bytes.clone(), position);
        Ok(CrdtToken {
            key: position_token_key(&bytes),
            bytes,
        })
    }

    fn position_end(
        &mut self,
        container: Option<&CrdtToken>,
        parent: Option<&CrdtToken>,
        kind: PositionKind,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let position = self
            .inner
            .position_end(container.as_ref(), parent.as_ref(), kind)?;
        let bytes = position
            .encode_token(self.scope.lineage_key, self.scope.epoch)
            .map_err(author_error)?;
        self.positions.insert(bytes.clone(), position);
        Ok(CrdtToken {
            key: position_token_key(&bytes),
            bytes,
        })
    }

    fn position_relative_id(
        &mut self,
        container: Option<&CrdtToken>,
        parent: Option<&CrdtToken>,
        kind: PositionKind,
        reference: &CrdtToken,
        affinity: PositionAffinity,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let parent = parent.map(|token| self.node_id(token)).transpose()?;
        let position_id = self.position_id(reference)?;
        let position = self.inner.position_relative_id(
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
        Ok(CrdtToken {
            key: position_token_key(&bytes),
            bytes,
        })
    }

    fn position_relative_scalar(
        &mut self,
        container: Option<&CrdtToken>,
        selector: &CrdtScalarSelector,
        affinity: PositionAffinity,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalar = self.scalar(selector)?;
        let position =
            self.inner
                .position_relative_scalar(container.as_ref(), &scalar, affinity)?;
        let bytes = position
            .encode_token(self.scope.lineage_key, self.scope.epoch)
            .map_err(author_error)?;
        self.positions.insert(bytes.clone(), position);
        Ok(CrdtToken {
            key: position_token_key(&bytes),
            bytes,
        })
    }

    pub fn tree_insert_at(
        &mut self,
        container: Option<&CrdtToken>,
        position: &CrdtToken,
        value: CrdtAuthorValue,
    ) -> Result<CrdtTreeInsertion, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let position = self.group_position(position, &position_container, PositionKind::Tree)?;
        let value = self.value(value)?;
        let node = self
            .inner
            .tree_insert_at(container.as_ref(), &position, value)?;
        Ok(CrdtTreeInsertion {
            id: self.node_token(&node)?,
            operation_id: self.node_operation_token(&node)?,
            position_id: self.node_position_token(&node)?,
        })
    }

    pub fn sequence_insert_at(
        &mut self,
        container: Option<&CrdtToken>,
        position: &CrdtToken,
        value: CrdtAuthorValue,
    ) -> Result<CrdtSequenceInsertion, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let position =
            self.group_position(position, &position_container, PositionKind::Sequence)?;
        let value = self.value(value)?;
        let element = self
            .inner
            .sequence_insert_at(container.as_ref(), &position, value)?;
        Ok(CrdtSequenceInsertion {
            id: self.element_token(&element)?,
            operation_id: self.element_operation_token(&element)?,
            position_id: self.element_position_token(&element)?,
        })
    }

    pub fn sequence_move_at(
        &mut self,
        container: Option<&CrdtToken>,
        element: &CrdtToken,
        position: &CrdtToken,
    ) -> Result<CrdtPositionWrite, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let element = self.element_id(element)?;
        let position =
            self.group_position(position, &position_container, PositionKind::Sequence)?;
        let operation = self
            .inner
            .sequence_move_at(container.as_ref(), &element, &position)?;
        self.position_write(&operation)
    }

    pub fn sequence_retract(
        &mut self,
        container: Option<&CrdtToken>,
        element: &CrdtToken,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let element = self.element_id(element)?;
        let operation = self.inner.sequence_retract(container.as_ref(), &element)?;
        self.operation_token(&operation)
    }

    pub fn text_insert_at(
        &mut self,
        container: Option<&CrdtToken>,
        position: &CrdtToken,
        text: impl Into<String>,
    ) -> Result<CrdtTextInsertion, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let position = self.group_position(position, &position_container, PositionKind::Text)?;
        let insertion = self
            .inner
            .text_insert_at(container.as_ref(), &position, text)?;
        let operation_id = self.operation_token(&insertion.operation_id)?;
        let scalars = insertion
            .scalars
            .into_iter()
            .map(|scalar| CrdtScalarSelector {
                operation_id: operation_id.clone(),
                scalar_offset: scalar.scalar_offset,
            })
            .collect();
        Ok(CrdtTextInsertion {
            operation_id,
            scalars,
        })
    }

    pub fn text_mark_assign(
        &mut self,
        container: Option<&CrdtToken>,
        scalars: &[CrdtScalarSelector],
        key: impl Into<String>,
        value: CrdtAuthorValue,
        affinity: TextMarkAffinity,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalars = scalars
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let value = self.value(value)?;
        let operation =
            self.inner
                .text_mark_assign(container.as_ref(), &scalars, key, value, affinity)?;
        self.operation_token(&operation)
    }

    pub fn tree_move_at(
        &mut self,
        container: Option<&CrdtToken>,
        node: &CrdtToken,
        position: &CrdtToken,
    ) -> Result<CrdtPositionWrite, StorageError> {
        let position_container = self.position_container(container)?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let node = self.node_id(node)?;
        let position = self.group_position(position, &position_container, PositionKind::Tree)?;
        let operation = self
            .inner
            .tree_move_at(container.as_ref(), &node, &position)?;
        self.position_write(&operation)
    }

    pub fn tree_retract(
        &mut self,
        container: Option<&CrdtToken>,
        node: &CrdtToken,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let node = self.node_id(node)?;
        let operation = self.inner.tree_retract(container.as_ref(), &node)?;
        self.operation_token(&operation)
    }

    pub fn text_mark_retract(
        &mut self,
        container: Option<&CrdtToken>,
        scalars: &[CrdtScalarSelector],
        key: impl Into<String>,
        affinity: TextMarkAffinity,
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalars = scalars
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let operation =
            self.inner
                .text_mark_retract(container.as_ref(), &scalars, key, affinity)?;
        self.operation_token(&operation)
    }

    pub fn text_retract(
        &mut self,
        container: Option<&CrdtToken>,
        scalars: &[CrdtScalarSelector],
    ) -> Result<CrdtToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let scalars = scalars
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let operation = self.inner.text_retract(container.as_ref(), &scalars)?;
        self.operation_token(&operation)
    }

    pub(crate) fn execute_plan(
        &mut self,
        plan: CrdtAuthorPlan,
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
        command: CrdtAuthorCommand,
        slots: &mut Vec<CrdtAuthorSlot>,
    ) -> Result<(), StorageError> {
        match command {
            CrdtAuthorCommand::ContainerCreate { slot, kind } => {
                let value = CrdtAuthorSlot::Container(self.create_container(kind)?);
                Self::insert_slot(slots, slot, value)
            }
            CrdtAuthorCommand::RegisterAssign {
                slot,
                target,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let operation =
                    self.register_assign(target.as_ref(), Self::plan_value(slots, value)?)?;
                Self::operation_slot(slots, slot, operation)
            }
            CrdtAuthorCommand::CountAdd {
                slot,
                target,
                delta,
            } => {
                let target = Self::target(slots, &target)?;
                let operation = self.count_add(target.as_ref(), delta)?;
                Self::operation_slot(slots, slot, operation)
            }
            CrdtAuthorCommand::SetAdd {
                slot,
                target,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let operation = self.set_add(target.as_ref(), Self::plan_value(slots, value)?)?;
                Self::operation_slot(slots, slot, operation)
            }
            CrdtAuthorCommand::SetRetract {
                slot,
                target,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let operation =
                    self.set_retract(target.as_ref(), Self::plan_value(slots, value)?)?;
                Self::operation_slot(slots, slot, operation)
            }
            CrdtAuthorCommand::MapAssign {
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
            CrdtAuthorCommand::MapRetract { slot, target, key } => {
                let target = Self::target(slots, &target)?;
                let operation = self.map_retract(target.as_ref(), key)?;
                Self::operation_slot(slots, slot, operation)
            }
            CrdtAuthorCommand::TextInsert {
                slot,
                target,
                anchor,
                text,
            } => {
                let target = Self::target(slots, &target)?;
                let position = self.plan_text_position(target.as_ref(), &anchor, slots)?;
                let inserted = self.text_insert_at(target.as_ref(), &position, text)?;
                Self::insert_slot(slots, slot, CrdtAuthorSlot::Text(inserted))
            }
            CrdtAuthorCommand::SequenceInsert {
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
                Self::insert_slot(slots, slot, CrdtAuthorSlot::Sequence(inserted))
            }
            CrdtAuthorCommand::SequenceMove {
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
                Self::insert_slot(
                    slots,
                    slot,
                    CrdtAuthorSlot::Sequence(CrdtSequenceInsertion {
                        id: element,
                        operation_id: moved.operation_id,
                        position_id: moved.id,
                    }),
                )
            }
            CrdtAuthorCommand::SequenceRetract {
                slot,
                target,
                element,
            } => {
                let target = Self::target(slots, &target)?;
                let element = Self::element_reference(slots, &element)?;
                let operation = self.sequence_retract(target.as_ref(), &element)?;
                Self::operation_slot(slots, slot, operation)
            }
            CrdtAuthorCommand::TreeInsert {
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
                Self::insert_slot(slots, slot, CrdtAuthorSlot::Tree(inserted))
            }
            CrdtAuthorCommand::TreeMove {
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
                Self::insert_slot(
                    slots,
                    slot,
                    CrdtAuthorSlot::Tree(CrdtTreeInsertion {
                        id: node,
                        operation_id: moved.operation_id,
                        position_id: moved.id,
                    }),
                )
            }
            CrdtAuthorCommand::TreeRetract { slot, target, node } => {
                let target = Self::target(slots, &target)?;
                let node = Self::node_reference(slots, &node)?;
                let operation = self.tree_retract(target.as_ref(), &node)?;
                Self::operation_slot(slots, slot, operation)
            }
            CrdtAuthorCommand::TextMarkAssign {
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
            CrdtAuthorCommand::TextRetract {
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
            CrdtAuthorCommand::TextMarkRetract {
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
        slots: &mut Vec<CrdtAuthorSlot>,
        slot: u32,
        value: CrdtAuthorSlot,
    ) -> Result<(), StorageError> {
        if usize::try_from(slot).ok() != Some(slots.len()) {
            return Err(author_error("slots must be monotonic"));
        }
        slots.push(value);
        Ok(())
    }

    fn operation_slot(
        slots: &mut Vec<CrdtAuthorSlot>,
        slot: u32,
        operation: CrdtToken,
    ) -> Result<(), StorageError> {
        Self::insert_slot(slots, slot, CrdtAuthorSlot::Operation(operation))
    }

    fn slot(slots: &[CrdtAuthorSlot], slot: u32) -> Result<&CrdtAuthorSlot, StorageError> {
        usize::try_from(slot)
            .ok()
            .and_then(|slot| slots.get(slot))
            .ok_or_else(|| author_error("slot is forward or missing"))
    }

    fn target(
        slots: &[CrdtAuthorSlot],
        target: &CrdtAuthorTarget,
    ) -> Result<Option<CrdtToken>, StorageError> {
        match target {
            CrdtAuthorTarget::Root => Ok(None),
            CrdtAuthorTarget::Slot { slot } => Ok(Some(Self::container_slot(slots, *slot)?)),
            CrdtAuthorTarget::External { token } => Ok(Some(token.clone())),
        }
    }

    fn container_slot(slots: &[CrdtAuthorSlot], slot: u32) -> Result<CrdtToken, StorageError> {
        match Self::slot(slots, slot)? {
            CrdtAuthorSlot::Container(container) => Ok(container.id.clone()),
            _ => Err(author_error("slot is not a container")),
        }
    }

    fn scalar_reference(
        &self,
        slots: &[CrdtAuthorSlot],
        reference: &CrdtAuthorReference,
    ) -> Result<CrdtScalarSelector, StorageError> {
        match reference {
            CrdtAuthorReference::ExternalScalar { selector } => {
                self.scalar(selector)?;
                Ok(selector.clone())
            }
            CrdtAuthorReference::Slot {
                slot,
                output,
                scalar_offset,
            } if *output == Some(CrdtAuthorSlotOutput::Scalar) => match Self::slot(slots, *slot)? {
                CrdtAuthorSlot::Text(insertion) => insertion
                    .scalars
                    .get(usize::from(scalar_offset.ok_or_else(|| {
                        author_error("scalar slot needs an offset")
                    })?))
                    .cloned()
                    .ok_or_else(|| author_error("scalar slot offset is unknown")),
                _ => Err(author_error("slot is not text")),
            },
            CrdtAuthorReference::External { .. } | CrdtAuthorReference::Slot { .. } => {
                Err(author_error("reference is not a scalar"))
            }
        }
    }

    fn node_reference(
        slots: &[CrdtAuthorSlot],
        reference: &CrdtAuthorReference,
    ) -> Result<CrdtToken, StorageError> {
        match reference {
            CrdtAuthorReference::External { token } => Ok(token.clone()),
            CrdtAuthorReference::Slot { slot, output, .. }
                if *output == Some(CrdtAuthorSlotOutput::Node) =>
            {
                match Self::slot(slots, *slot)? {
                    CrdtAuthorSlot::Tree(insertion) => Ok(insertion.id.clone()),
                    _ => Err(author_error("slot is not a tree node")),
                }
            }
            _ => Err(author_error("reference is not a node")),
        }
    }

    fn element_reference(
        slots: &[CrdtAuthorSlot],
        reference: &CrdtAuthorReference,
    ) -> Result<CrdtToken, StorageError> {
        match reference {
            CrdtAuthorReference::External { token } => Ok(token.clone()),
            CrdtAuthorReference::Slot { slot, output, .. }
                if *output == Some(CrdtAuthorSlotOutput::Element) =>
            {
                match Self::slot(slots, *slot)? {
                    CrdtAuthorSlot::Sequence(insertion) => Ok(insertion.id.clone()),
                    _ => Err(author_error("slot is not a sequence element")),
                }
            }
            CrdtAuthorReference::ExternalScalar { .. } => {
                Err(author_error("reference is not an element"))
            }
            CrdtAuthorReference::Slot { .. } => Err(author_error("reference is not an element")),
        }
    }

    fn position_reference(
        slots: &[CrdtAuthorSlot],
        reference: &CrdtAuthorReference,
    ) -> Result<CrdtToken, StorageError> {
        match reference {
            CrdtAuthorReference::External { token } => Ok(token.clone()),
            CrdtAuthorReference::Slot { slot, output, .. }
                if *output == Some(CrdtAuthorSlotOutput::Position) =>
            {
                match Self::slot(slots, *slot)? {
                    CrdtAuthorSlot::Sequence(insertion) => Ok(insertion.position_id.clone()),
                    CrdtAuthorSlot::Tree(insertion) => Ok(insertion.position_id.clone()),
                    _ => Err(author_error("slot is not a placement")),
                }
            }
            _ => Err(author_error("reference is not a placement")),
        }
    }

    fn plan_text_position(
        &mut self,
        container: Option<&CrdtToken>,
        anchor: &CrdtAuthorAnchor,
        slots: &[CrdtAuthorSlot],
    ) -> Result<CrdtToken, StorageError> {
        match anchor {
            CrdtAuthorAnchor::Start => {
                self.position_capture(container, None, 0, PositionAffinity::Left)
            }
            CrdtAuthorAnchor::End => self.position_end(container, None, PositionKind::Text),
            CrdtAuthorAnchor::Before { reference } => self.position_relative_scalar(
                container,
                &self.scalar_reference(slots, reference)?,
                PositionAffinity::Right,
            ),
            CrdtAuthorAnchor::After { reference } => self.position_relative_scalar(
                container,
                &self.scalar_reference(slots, reference)?,
                PositionAffinity::Left,
            ),
        }
    }

    fn plan_position(
        &mut self,
        container: Option<&CrdtToken>,
        parent: Option<&CrdtToken>,
        anchor: &CrdtAuthorAnchor,
        slots: &[CrdtAuthorSlot],
        kind: PositionKind,
    ) -> Result<CrdtToken, StorageError> {
        match anchor {
            CrdtAuthorAnchor::Start => {
                self.position_capture(container, parent, 0, PositionAffinity::Left)
            }
            CrdtAuthorAnchor::End => self.position_end(container, parent, kind),
            CrdtAuthorAnchor::Before { reference } => self.position_relative_id(
                container,
                parent,
                kind,
                &Self::position_reference(slots, reference)?,
                PositionAffinity::Right,
            ),
            CrdtAuthorAnchor::After { reference } => self.position_relative_id(
                container,
                parent,
                kind,
                &Self::position_reference(slots, reference)?,
                PositionAffinity::Left,
            ),
        }
    }

    fn plan_value(
        slots: &[CrdtAuthorSlot],
        value: CrdtAuthorPlanValue,
    ) -> Result<CrdtAuthorValue, StorageError> {
        Ok(match value {
            CrdtAuthorPlanValue::Null => CrdtAuthorValue::Null,
            CrdtAuthorPlanValue::Boolean { value } => CrdtAuthorValue::Boolean(value),
            CrdtAuthorPlanValue::String { value } => CrdtAuthorValue::String(value),
            CrdtAuthorPlanValue::Integer { value } => CrdtAuthorValue::Integer(value),
            CrdtAuthorPlanValue::Float { bits } => CrdtAuthorValue::Float(bits),
            CrdtAuthorPlanValue::Bytes { base64 } => CrdtAuthorValue::Bytes(base64),
            CrdtAuthorPlanValue::Container { kind, reference } => match reference {
                CrdtAuthorReference::Slot {
                    slot,
                    output: Some(CrdtAuthorSlotOutput::Container),
                    ..
                } => CrdtAuthorValue::Container {
                    id: Self::container_slot(slots, slot)?,
                    kind,
                },
                CrdtAuthorReference::External { token } => {
                    CrdtAuthorValue::Container { id: token, kind }
                }
                _ => return Err(author_error("container value needs a container reference")),
            },
            CrdtAuthorPlanValue::Array { items } => CrdtAuthorValue::Array(
                items
                    .into_iter()
                    .map(|item| Self::plan_value(slots, item))
                    .collect::<Result<_, _>>()?,
            ),
            CrdtAuthorPlanValue::Object { entries } => CrdtAuthorValue::Object(
                entries
                    .into_iter()
                    .map(|entry| Ok((entry.key, Self::plan_value(slots, entry.value)?)))
                    .collect::<Result<_, StorageError>>()?,
            ),
        })
    }

    fn projection(
        slots: &[CrdtAuthorSlot],
        projection: CrdtAuthorProjection,
    ) -> Result<serde_json::Value, StorageError> {
        Ok(match projection {
            CrdtAuthorProjection::Null => serde_json::Value::Null,
            CrdtAuthorProjection::Boolean { value } => {
                serde_json::json!({"type": "boolean", "value": value})
            }
            CrdtAuthorProjection::String { value } => {
                serde_json::json!({"type": "string", "value": value})
            }
            CrdtAuthorProjection::Integer { value } => {
                serde_json::json!({"type": "integer", "value": value})
            }
            CrdtAuthorProjection::Float { bits } => {
                serde_json::json!({"type": "float", "bits": bits})
            }
            CrdtAuthorProjection::Bytes { base64 } => {
                serde_json::json!({"type": "bytes", "base64": base64})
            }
            CrdtAuthorProjection::External { token } => {
                serde_json::to_value(token).map_err(author_error)?
            }
            CrdtAuthorProjection::Slot {
                slot,
                output,
                scalar_offset,
            } => match (Self::slot(slots, slot)?, output) {
                (CrdtAuthorSlot::Container(value), CrdtAuthorSlotOutput::Container) => {
                    serde_json::to_value(&value.id)
                }
                (CrdtAuthorSlot::Operation(value), CrdtAuthorSlotOutput::Operation) => {
                    serde_json::to_value(value)
                }
                (CrdtAuthorSlot::Text(value), CrdtAuthorSlotOutput::Operation) => {
                    serde_json::to_value(&value.operation_id)
                }
                (CrdtAuthorSlot::Text(value), CrdtAuthorSlotOutput::Scalar) => {
                    let scalar = value
                        .scalars
                        .get(usize::from(scalar_offset.ok_or_else(|| {
                            author_error("scalar projection needs an offset")
                        })?))
                        .ok_or_else(|| author_error("scalar projection offset is unknown"))?;
                    serde_json::to_value(scalar)
                }
                (CrdtAuthorSlot::Sequence(value), CrdtAuthorSlotOutput::Element) => {
                    serde_json::to_value(&value.id)
                }
                (CrdtAuthorSlot::Sequence(value), CrdtAuthorSlotOutput::Position) => {
                    serde_json::to_value(&value.position_id)
                }
                (CrdtAuthorSlot::Tree(value), CrdtAuthorSlotOutput::Node) => {
                    serde_json::to_value(&value.id)
                }
                (CrdtAuthorSlot::Tree(value), CrdtAuthorSlotOutput::Position) => {
                    serde_json::to_value(&value.position_id)
                }
                _ => return Err(author_error("projection output does not match its slot")),
            }
            .map_err(author_error)?,
            CrdtAuthorProjection::Array { items } => serde_json::Value::Array(
                items
                    .into_iter()
                    .map(|item| Self::projection(slots, item))
                    .collect::<Result<_, _>>()?,
            ),
            CrdtAuthorProjection::Object { entries } => serde_json::Value::Object(
                entries
                    .into_iter()
                    .map(|entry| Ok((entry.key, Self::projection(slots, entry.value)?)))
                    .collect::<Result<_, StorageError>>()?,
            ),
        })
    }

    fn value(&self, value: CrdtAuthorValue) -> Result<CanonicalValue, StorageError> {
        Ok(match value {
            CrdtAuthorValue::Null => CanonicalValue::Null,
            CrdtAuthorValue::Boolean(value) => CanonicalValue::Boolean { value },
            CrdtAuthorValue::String(value) => CanonicalValue::String { value },
            CrdtAuthorValue::Integer(value) => CanonicalValue::Integer { value },
            CrdtAuthorValue::Float(bits) => CanonicalValue::Float { bits },
            CrdtAuthorValue::Bytes(base64) => CanonicalValue::Bytes { base64 },
            CrdtAuthorValue::Container { id, kind } => {
                let container = self.container_id(&id)?;
                let value = self.inner.container_value(&container)?;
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
            CrdtAuthorValue::Array(items) => CanonicalValue::Array {
                items: items
                    .into_iter()
                    .map(|item| self.value(item))
                    .collect::<Result<_, _>>()?,
            },
            CrdtAuthorValue::Object(entries) => {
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
        token: &CrdtToken,
        kind: IdentityKind,
    ) -> Result<merge::token::IdentityTokenValue, StorageError> {
        if identity_token_key(&token.bytes) != token.key {
            return Err(author_error("forged"));
        }
        let value = decode_identity_token(&token.bytes).map_err(author_error)?;
        if value.field_lineage_key != self.scope.lineage_key {
            return Err(author_error("scopeMismatch"));
        }
        if value.epoch != self.scope.epoch {
            return Err(author_error("staleEpoch"));
        }
        if value.kind != kind {
            return Err(author_error("wrongIdentityKind"));
        }
        Ok(value)
    }

    fn group_position(
        &self,
        token: &CrdtToken,
        container: &PositionContainer,
        kind: PositionKind,
    ) -> Result<merge::GroupPosition, StorageError> {
        if position_token_key(&token.bytes) != token.key {
            return Err(author_error("forged"));
        }
        let value = decode_position_token(&token.bytes).map_err(author_error)?;
        validate_position_token_scope(
            &value,
            &self.scope.lineage_key,
            self.scope.epoch,
            container,
            kind,
            value.parent,
        )
        .map_err(author_error)?;
        self.positions
            .get(&token.bytes)
            .cloned()
            .ok_or_else(|| author_error("position token belongs to another group"))
    }

    fn position_container(
        &self,
        token: Option<&CrdtToken>,
    ) -> Result<PositionContainer, StorageError> {
        token.map_or(Ok(PositionContainer::Root), |token| {
            self.checked_identity(token, IdentityKind::Container)
                .map(|value| PositionContainer::Dynamic(value.raw_identity))
        })
    }

    fn container_id(&self, token: &CrdtToken) -> Result<merge::ContainerId, StorageError> {
        self.checked_identity(token, IdentityKind::Container)?
            .container_id()
            .map_err(author_error)
    }

    fn node_id(&self, token: &CrdtToken) -> Result<merge::NodeId, StorageError> {
        self.checked_identity(token, IdentityKind::Node)?
            .node_id()
            .map_err(author_error)
    }

    fn element_id(&self, token: &CrdtToken) -> Result<merge::ElementId, StorageError> {
        self.checked_identity(token, IdentityKind::Element)?
            .element_id()
            .map_err(author_error)
    }

    fn position_id(&self, token: &CrdtToken) -> Result<merge::PositionId, StorageError> {
        self.checked_identity(token, IdentityKind::Position)?
            .position_id()
            .map_err(author_error)
    }

    fn scalar(&self, selector: &CrdtScalarSelector) -> Result<merge::ScalarId, StorageError> {
        let operation_id = self
            .checked_identity(&selector.operation_id, IdentityKind::Operation)?
            .operation_id()
            .map_err(author_error)?;
        Ok(merge::ScalarId {
            operation_id,
            scalar_offset: selector.scalar_offset,
        })
    }

    fn operation_token(&self, operation: &merge::OperationId) -> Result<CrdtToken, StorageError> {
        operation_token(self.scope, operation)
    }

    fn container_token(&self, container: &merge::ContainerId) -> Result<CrdtToken, StorageError> {
        Ok(identity_token(
            encode_container_id_token(self.scope.lineage_key, self.scope.epoch, container)
                .map_err(author_error)?,
        ))
    }

    fn container_operation_token(
        &self,
        container: &merge::ContainerId,
    ) -> Result<CrdtToken, StorageError> {
        Ok(identity_token(
            encode_container_operation_token(self.scope.lineage_key, self.scope.epoch, container)
                .map_err(author_error)?,
        ))
    }

    fn node_token(&self, node: &merge::NodeId) -> Result<CrdtToken, StorageError> {
        Ok(identity_token(
            encode_node_id_token(self.scope.lineage_key, self.scope.epoch, node)
                .map_err(author_error)?,
        ))
    }

    fn element_token(&self, element: &merge::ElementId) -> Result<CrdtToken, StorageError> {
        Ok(identity_token(
            encode_element_id_token(self.scope.lineage_key, self.scope.epoch, element)
                .map_err(author_error)?,
        ))
    }

    fn element_operation_token(
        &self,
        element: &merge::ElementId,
    ) -> Result<CrdtToken, StorageError> {
        Ok(identity_token(
            encode_element_operation_token(self.scope.lineage_key, self.scope.epoch, element)
                .map_err(author_error)?,
        ))
    }

    fn element_position_token(
        &self,
        element: &merge::ElementId,
    ) -> Result<CrdtToken, StorageError> {
        Ok(identity_token(
            encode_element_position_token(self.scope.lineage_key, self.scope.epoch, element)
                .map_err(author_error)?,
        ))
    }

    fn position_write(
        &self,
        operation: &merge::OperationId,
    ) -> Result<CrdtPositionWrite, StorageError> {
        Ok(CrdtPositionWrite {
            id: identity_token(
                encode_operation_id_token(
                    self.scope.lineage_key,
                    self.scope.epoch,
                    IdentityKind::Position,
                    operation,
                )
                .map_err(author_error)?,
            ),
            operation_id: self.operation_token(operation)?,
        })
    }

    fn node_operation_token(&self, node: &merge::NodeId) -> Result<CrdtToken, StorageError> {
        Ok(identity_token(
            encode_node_operation_token(self.scope.lineage_key, self.scope.epoch, node)
                .map_err(author_error)?,
        ))
    }

    fn node_position_token(&self, node: &merge::NodeId) -> Result<CrdtToken, StorageError> {
        Ok(identity_token(
            encode_node_position_token(self.scope.lineage_key, self.scope.epoch, node)
                .map_err(author_error)?,
        ))
    }
}

pub(crate) fn group_token(
    scope: CausalScope,
    group: &merge::GroupId,
) -> Result<CrdtToken, StorageError> {
    let bytes = encode_group_id_token(scope.lineage_key, scope.epoch, group)
        .map_err(author_error)?
        .to_vec();
    Ok(CrdtToken {
        key: group_token_key(&bytes),
        bytes,
    })
}

pub(crate) fn decode_group_token(
    scope: CausalScope,
    token: &CrdtToken,
) -> Result<merge::GroupId, StorageError> {
    if group_token_key(&token.bytes) != token.key {
        return Err(StorageError::Unsatisfiable(
            "CRDT group token is forged".to_owned(),
        ));
    }
    let decoded =
        merge::token::decode_group_token(&token.bytes).map_err(StorageError::Unsatisfiable)?;
    if decoded.field_lineage_key != scope.lineage_key || decoded.epoch != scope.epoch {
        return Err(StorageError::Unsatisfiable(
            "CRDT group token belongs to another field scope".to_owned(),
        ));
    }
    decoded.group_id().map_err(StorageError::Unsatisfiable)
}

pub(crate) fn operation_token(
    scope: CausalScope,
    operation: &merge::OperationId,
) -> Result<CrdtToken, StorageError> {
    Ok(identity_token(
        encode_operation_id_token(
            scope.lineage_key,
            scope.epoch,
            IdentityKind::Operation,
            operation,
        )
        .map_err(author_error)?,
    ))
}

fn identity_token(bytes: [u8; 66]) -> CrdtToken {
    let bytes = bytes.to_vec();
    CrdtToken {
        key: identity_token_key(&bytes),
        bytes,
    }
}

fn author_error(error: impl std::fmt::Display) -> StorageError {
    StorageError::Unsatisfiable(format!("CRDT field authoring refused: {error}"))
}

fn encode_field_author_capsule(scope: CausalScope, author: &[u8]) -> Result<Vec<u8>, StorageError> {
    let length = u32::try_from(author.len())
        .map_err(|_| author_error("field author capsule exceeds its length field"))?;
    let mut output = Vec::with_capacity(76 + author.len());
    output.extend_from_slice(&scope.lineage_key);
    output.extend_from_slice(&scope.epoch.to_be_bytes());
    output.extend_from_slice(&length.to_be_bytes());
    output.extend_from_slice(author);
    output.extend_from_slice(&Sha256::digest(&output));
    Ok(output)
}

fn decode_field_author_capsule(bytes: &[u8]) -> Result<(CausalScope, &[u8]), StorageError> {
    if bytes.len() < 76 {
        return Err(author_error("invalid field author capsule"));
    }
    let lineage_key = bytes[..32]
        .try_into()
        .map_err(|_| author_error("invalid field author capsule lineage"))?;
    let epoch = u64::from_be_bytes(
        bytes[32..40]
            .try_into()
            .map_err(|_| author_error("invalid field author capsule epoch"))?,
    );
    let length = usize::try_from(u32::from_be_bytes(
        bytes[40..44]
            .try_into()
            .map_err(|_| author_error("invalid field author capsule length"))?,
    ))
    .map_err(|_| author_error("invalid field author capsule length"))?;
    let payload_end = 44_usize.saturating_add(length);
    if bytes.len() != payload_end.saturating_add(32) {
        return Err(author_error("invalid field author capsule length"));
    }
    if Sha256::digest(&bytes[..payload_end]).as_slice() != &bytes[payload_end..] {
        return Err(author_error("invalid field author capsule integrity"));
    }
    Ok((CausalScope { lineage_key, epoch }, &bytes[44..payload_end]))
}
