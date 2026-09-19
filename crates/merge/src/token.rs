use std::collections::BTreeSet;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::{Deserialize, Serialize};

use crate::{
    identity::EncodedScalarId, ContainerId, GroupId, NodeId, OperationId, PositionId, ScalarId,
};

const MAX_POSITION_TOKEN_BYTES: usize = 160;
const GROUP_TOKEN_MAGIC: &[u8; 4] = b"CCGI";
const GROUP_TOKEN_BYTES: usize = 68;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum IdentityKind {
    Operation,
    Container,
    Element,
    Node,
    Position,
}

impl IdentityKind {
    const fn tag(self) -> u8 {
        match self {
            Self::Operation => 1,
            Self::Container => 2,
            Self::Element => 3,
            Self::Node => 4,
            Self::Position => 5,
        }
    }

    fn from_tag(tag: u8) -> Result<Self, String> {
        match tag {
            1 => Ok(Self::Operation),
            2 => Ok(Self::Container),
            3 => Ok(Self::Element),
            4 => Ok(Self::Node),
            5 => Ok(Self::Position),
            _ => Err("identity token has unknown kind".to_owned()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupTokenValue {
    pub field_lineage_key: [u8; 32],
    pub epoch: u64,
    pub raw_group_id: [u8; 24],
}

impl GroupTokenValue {
    pub fn group_id(&self) -> Result<GroupId, String> {
        GroupId::decode(&self.raw_group_id).map_err(|error| error.to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityTokenValue {
    pub kind: IdentityKind,
    pub field_lineage_key: [u8; 32],
    pub epoch: u64,
    pub raw_identity: [u8; 25],
}

impl IdentityTokenValue {
    pub fn operation_id(&self) -> Result<OperationId, String> {
        if self.kind != IdentityKind::Operation {
            return Err("identity token is not an operation".to_owned());
        }
        OperationId::decode(&self.raw_identity).map_err(|error| error.to_string())
    }

    pub fn container_id(&self) -> Result<ContainerId, String> {
        if self.kind != IdentityKind::Container {
            return Err("identity token is not a container".to_owned());
        }
        OperationId::decode(&self.raw_identity)
            .map(ContainerId::from_operation)
            .map_err(|error| error.to_string())
    }

    pub fn element_id(&self) -> Result<crate::ElementId, String> {
        if self.kind != IdentityKind::Element {
            return Err("identity token is not an element".to_owned());
        }
        OperationId::decode(&self.raw_identity)
            .map(crate::ElementId::from_operation)
            .map_err(|error| error.to_string())
    }

    pub fn node_id(&self) -> Result<NodeId, String> {
        if self.kind != IdentityKind::Node {
            return Err("identity token is not a node".to_owned());
        }
        OperationId::decode(&self.raw_identity)
            .map(NodeId::from_operation)
            .map_err(|error| error.to_string())
    }

    pub fn position_id(&self) -> Result<PositionId, String> {
        if self.kind != IdentityKind::Position {
            return Err("identity token is not a position".to_owned());
        }
        OperationId::decode(&self.raw_identity)
            .map(PositionId::from_operation)
            .map_err(|error| error.to_string())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionContainer {
    Root,
    Dynamic([u8; 25]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionKind {
    Sequence,
    Text,
    Tree,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionAffinity {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PositionAnchor {
    Start,
    End,
    Position([u8; 25]),
    Scalar([u8; 27]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionTokenValue {
    pub field_lineage_key: [u8; 32],
    pub epoch: u64,
    pub container: PositionContainer,
    pub kind: PositionKind,
    pub parent: Option<[u8; 25]>,
    pub affinity: PositionAffinity,
    pub anchor: PositionAnchor,
}

impl PositionTokenValue {
    pub fn parent_node_id(&self) -> Result<Option<NodeId>, String> {
        self.parent
            .map(|bytes| {
                OperationId::decode(&bytes)
                    .map(NodeId::from_operation)
                    .map_err(|error| error.to_string())
            })
            .transpose()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionTreeParentValidity {
    pub encoded: Option<[u8; 25]>,
    pub historical: Option<[u8; 25]>,
}

pub fn encode_group_token(value: &GroupTokenValue) -> Result<[u8; GROUP_TOKEN_BYTES], String> {
    let group = GroupId::decode(&value.raw_group_id).map_err(|error| error.to_string())?;
    let mut output = [0_u8; GROUP_TOKEN_BYTES];
    output[..4].copy_from_slice(GROUP_TOKEN_MAGIC);
    output[4..36].copy_from_slice(&value.field_lineage_key);
    output[36..44].copy_from_slice(&value.epoch.to_be_bytes());
    output[44..].copy_from_slice(group.as_bytes());
    Ok(output)
}

fn token_key(prefix: &str, bytes: &[u8]) -> String {
    format!("{prefix}_{}", URL_SAFE_NO_PAD.encode(bytes))
}

#[must_use]
pub fn group_token_key(bytes: &[u8]) -> String {
    token_key("cg", bytes)
}

pub fn decode_group_token(bytes: &[u8]) -> Result<GroupTokenValue, String> {
    if bytes.len() != GROUP_TOKEN_BYTES {
        return Err("group token has invalid width".to_owned());
    }
    if &bytes[..4] != GROUP_TOKEN_MAGIC {
        return Err("group token has invalid magic".to_owned());
    }
    let value = GroupTokenValue {
        field_lineage_key: bytes[4..36].try_into().map_err(|_| "lineage key")?,
        epoch: u64::from_be_bytes(bytes[36..44].try_into().map_err(|_| "epoch")?),
        raw_group_id: bytes[44..].try_into().map_err(|_| "group id")?,
    };
    encode_group_token(&value)?;
    Ok(value)
}

pub fn validate_group_token(
    value: &GroupTokenValue,
    lineage_key: &[u8; 32],
    epoch: u64,
    current_ordinary_group_ids: &BTreeSet<[u8; 24]>,
) -> Result<(), String> {
    if &value.field_lineage_key != lineage_key {
        return Err("scopeMismatch".to_owned());
    }
    if value.epoch != epoch {
        return Err("staleEpoch".to_owned());
    }
    if !current_ordinary_group_ids.contains(&value.raw_group_id) {
        return Err("unknownGroup".to_owned());
    }
    Ok(())
}

pub fn encode_identity_token(value: &IdentityTokenValue) -> Result<[u8; 66], String> {
    let identity = OperationId::decode(&value.raw_identity).map_err(|error| error.to_string())?;
    let mut output = [0_u8; 66];
    output[0] = value.kind.tag();
    output[1..33].copy_from_slice(&value.field_lineage_key);
    output[33..41].copy_from_slice(&value.epoch.to_be_bytes());
    output[41..].copy_from_slice(identity.as_bytes());
    Ok(output)
}

pub fn encode_group_id_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    group_id: &GroupId,
) -> Result<[u8; GROUP_TOKEN_BYTES], String> {
    encode_group_token(&GroupTokenValue {
        field_lineage_key,
        epoch,
        raw_group_id: *group_id.as_bytes(),
    })
}

pub fn encode_operation_id_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    kind: IdentityKind,
    operation_id: &OperationId,
) -> Result<[u8; 66], String> {
    encode_identity_token(&IdentityTokenValue {
        kind,
        field_lineage_key,
        epoch,
        raw_identity: *operation_id.as_bytes(),
    })
}

pub fn encode_container_id_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    container_id: &ContainerId,
) -> Result<[u8; 66], String> {
    encode_operation_id_token(
        field_lineage_key,
        epoch,
        IdentityKind::Container,
        container_id.operation(),
    )
}

pub fn encode_container_operation_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    container_id: &ContainerId,
) -> Result<[u8; 66], String> {
    encode_operation_id_token(
        field_lineage_key,
        epoch,
        IdentityKind::Operation,
        container_id.operation(),
    )
}

pub fn encode_element_id_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    element_id: &crate::ElementId,
) -> Result<[u8; 66], String> {
    encode_operation_id_token(
        field_lineage_key,
        epoch,
        IdentityKind::Element,
        element_id.operation(),
    )
}

pub fn encode_element_operation_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    element_id: &crate::ElementId,
) -> Result<[u8; 66], String> {
    encode_operation_id_token(
        field_lineage_key,
        epoch,
        IdentityKind::Operation,
        element_id.operation(),
    )
}

pub fn encode_element_position_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    element_id: &crate::ElementId,
) -> Result<[u8; 66], String> {
    encode_operation_id_token(
        field_lineage_key,
        epoch,
        IdentityKind::Position,
        element_id.operation(),
    )
}

pub fn encode_node_id_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    node_id: &NodeId,
) -> Result<[u8; 66], String> {
    encode_operation_id_token(
        field_lineage_key,
        epoch,
        IdentityKind::Node,
        node_id.operation(),
    )
}

pub fn encode_node_operation_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    node_id: &NodeId,
) -> Result<[u8; 66], String> {
    encode_operation_id_token(
        field_lineage_key,
        epoch,
        IdentityKind::Operation,
        node_id.operation(),
    )
}

pub fn encode_node_position_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    node_id: &NodeId,
) -> Result<[u8; 66], String> {
    encode_operation_id_token(
        field_lineage_key,
        epoch,
        IdentityKind::Position,
        node_id.operation(),
    )
}

pub fn encode_position_id_token(
    field_lineage_key: [u8; 32],
    epoch: u64,
    position_id: &PositionId,
) -> Result<[u8; 66], String> {
    encode_operation_id_token(
        field_lineage_key,
        epoch,
        IdentityKind::Position,
        position_id.operation(),
    )
}

pub fn decode_identity_token(bytes: &[u8]) -> Result<IdentityTokenValue, String> {
    if bytes.len() != 66 {
        return Err("identity token has invalid width".to_owned());
    }
    let value = IdentityTokenValue {
        kind: IdentityKind::from_tag(bytes[0])?,
        field_lineage_key: bytes[1..33].try_into().map_err(|_| "lineage key")?,
        epoch: u64::from_be_bytes(bytes[33..41].try_into().map_err(|_| "epoch")?),
        raw_identity: bytes[41..].try_into().map_err(|_| "raw identity")?,
    };
    encode_identity_token(&value)?;
    Ok(value)
}

#[must_use]
pub fn identity_token_key(bytes: &[u8]) -> String {
    token_key("ci", bytes)
}

pub fn scalar_identity_bytes(
    operation_token: &[u8],
    scalar_offset: u16,
) -> Result<Vec<u8>, String> {
    let operation = decode_identity_token(operation_token)?;
    if operation.kind != IdentityKind::Operation {
        return Err("scalar identity requires operation token".to_owned());
    }
    let scalar = EncodedScalarId::from_scalar_id(&ScalarId {
        operation_id: OperationId::decode(&operation.raw_identity)
            .map_err(|error| error.to_string())?,
        scalar_offset,
    })
    .map_err(|error| error.to_string())?;
    let mut bytes = operation_token.to_vec();
    bytes.extend_from_slice(&scalar.as_bytes()[25..]);
    Ok(bytes)
}

pub fn scalar_identity_key(operation_token: &[u8], scalar_offset: u16) -> Result<String, String> {
    Ok(token_key(
        "cs",
        &scalar_identity_bytes(operation_token, scalar_offset)?,
    ))
}

pub fn validate_identity_token(
    value: &IdentityTokenValue,
    lineage_key: &[u8; 32],
    epoch: u64,
    kind: IdentityKind,
    current_raw_identities: &BTreeSet<[u8; 25]>,
) -> Result<(), String> {
    if &value.field_lineage_key != lineage_key {
        return Err("scopeMismatch".to_owned());
    }
    if value.epoch != epoch {
        return Err("staleEpoch".to_owned());
    }
    if value.kind != kind {
        return Err("wrongIdentityKind".to_owned());
    }
    if !current_raw_identities.contains(&value.raw_identity) {
        return Err("unknownIdentity".to_owned());
    }
    Ok(())
}

fn validate_position_token(value: &PositionTokenValue) -> Result<(), String> {
    if value.kind != PositionKind::Tree && value.parent.is_some() {
        return Err("non-tree position carries a parent".to_owned());
    }
    if let PositionContainer::Dynamic(identity) = &value.container {
        OperationId::decode(identity).map_err(|error| error.to_string())?;
    }
    if let Some(parent) = value.parent {
        OperationId::decode(&parent).map_err(|error| error.to_string())?;
    }
    match (&value.kind, &value.anchor) {
        (PositionKind::Text, PositionAnchor::Position(_)) => {
            return Err("text requires a scalar anchor".to_owned());
        }
        (PositionKind::Sequence | PositionKind::Tree, PositionAnchor::Scalar(_)) => {
            return Err("non-text requires a placement anchor".to_owned());
        }
        (_, PositionAnchor::Position(identity)) => {
            OperationId::decode(identity).map_err(|error| error.to_string())?;
        }
        (_, PositionAnchor::Scalar(identity)) => {
            EncodedScalarId::decode(identity).map_err(|error| error.to_string())?;
        }
        (_, PositionAnchor::Start | PositionAnchor::End) => {}
    }
    if matches!(
        (value.affinity, &value.anchor),
        (PositionAffinity::Left, PositionAnchor::End)
            | (PositionAffinity::Right, PositionAnchor::Start)
    ) {
        return Err("absolute anchor conflicts with affinity".to_owned());
    }
    Ok(())
}

pub fn encode_position_token(value: &PositionTokenValue) -> Result<Vec<u8>, String> {
    validate_position_token(value)?;
    let mut output = Vec::with_capacity(MAX_POSITION_TOKEN_BYTES);
    output.extend_from_slice(&value.field_lineage_key);
    output.extend_from_slice(&value.epoch.to_be_bytes());
    match value.container {
        PositionContainer::Root => output.push(0),
        PositionContainer::Dynamic(identity) => {
            output.push(1);
            output.extend_from_slice(&identity);
        }
    }
    output.push(match value.kind {
        PositionKind::Sequence => 4,
        PositionKind::Text => 5,
        PositionKind::Tree => 6,
    });
    if value.kind == PositionKind::Tree {
        match value.parent {
            None => output.push(0),
            Some(parent) => {
                output.push(1);
                output.extend_from_slice(&parent);
            }
        }
    }
    output.push(match value.affinity {
        PositionAffinity::Left => 0,
        PositionAffinity::Right => 1,
    });
    match value.anchor {
        PositionAnchor::Start => output.push(0),
        PositionAnchor::End => output.push(1),
        PositionAnchor::Position(identity) => {
            output.push(2);
            output.extend_from_slice(&identity);
        }
        PositionAnchor::Scalar(identity) => {
            output.push(3);
            output.extend_from_slice(&identity);
        }
    }
    if output.len() > MAX_POSITION_TOKEN_BYTES {
        return Err("position token is too long".to_owned());
    }
    Ok(output)
}

pub fn decode_position_token(bytes: &[u8]) -> Result<PositionTokenValue, String> {
    if bytes.len() > MAX_POSITION_TOKEN_BYTES {
        return Err("position token is too long".to_owned());
    }
    let mut offset = 0_usize;
    let mut take = |length: usize| {
        let end = offset
            .checked_add(length)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| "position token is truncated".to_owned())?;
        let result = &bytes[offset..end];
        offset = end;
        Ok::<_, String>(result)
    };
    let field_lineage_key = take(32)?.try_into().map_err(|_| "lineage key")?;
    let epoch = u64::from_be_bytes(take(8)?.try_into().map_err(|_| "epoch")?);
    let container = match take(1)?[0] {
        0 => PositionContainer::Root,
        1 => PositionContainer::Dynamic(take(25)?.try_into().map_err(|_| "container")?),
        _ => return Err("position container tag is unknown".to_owned()),
    };
    let kind = match take(1)?[0] {
        4 => PositionKind::Sequence,
        5 => PositionKind::Text,
        6 => PositionKind::Tree,
        _ => return Err("position kind tag is unknown".to_owned()),
    };
    let parent = if kind == PositionKind::Tree {
        match take(1)?[0] {
            0 => None,
            1 => Some(take(25)?.try_into().map_err(|_| "parent")?),
            _ => return Err("position parent tag is unknown".to_owned()),
        }
    } else {
        None
    };
    let affinity = match take(1)?[0] {
        0 => PositionAffinity::Left,
        1 => PositionAffinity::Right,
        _ => return Err("position affinity tag is unknown".to_owned()),
    };
    let anchor = match take(1)?[0] {
        0 => PositionAnchor::Start,
        1 => PositionAnchor::End,
        2 => PositionAnchor::Position(take(25)?.try_into().map_err(|_| "anchor")?),
        3 => PositionAnchor::Scalar(take(27)?.try_into().map_err(|_| "anchor")?),
        _ => return Err("position anchor tag is unknown".to_owned()),
    };
    if offset != bytes.len() {
        return Err("position token has trailing bytes".to_owned());
    }
    let value = PositionTokenValue {
        field_lineage_key,
        epoch,
        container,
        kind,
        parent,
        affinity,
        anchor,
    };
    validate_position_token(&value)?;
    Ok(value)
}

pub fn validate_position_token_scope(
    value: &PositionTokenValue,
    lineage_key: &[u8; 32],
    epoch: u64,
    container: &PositionContainer,
    kind: PositionKind,
    parent: Option<[u8; 25]>,
) -> Result<(), String> {
    if &value.field_lineage_key != lineage_key {
        return Err("position lineage differs".to_owned());
    }
    if value.epoch != epoch {
        return Err("position epoch differs".to_owned());
    }
    if &value.container != container {
        return Err("position container differs".to_owned());
    }
    if value.kind != kind {
        return Err("position kind differs".to_owned());
    }
    if value.parent != parent {
        return Err("position tree parent differs".to_owned());
    }
    Ok(())
}

pub fn validate_position_anchor(
    known: bool,
    collected: bool,
    scalar: Option<(usize, usize)>,
    tree_parents: Option<PositionTreeParentValidity>,
) -> Result<(), String> {
    if !known {
        return Err("position anchor is unknown".to_owned());
    }
    if collected {
        return Err("position anchor was collected".to_owned());
    }
    if scalar.is_some_and(|(offset, count)| offset >= count) {
        return Err("position scalar is out of range".to_owned());
    }
    if tree_parents.is_some_and(|parents| parents.encoded != parents.historical) {
        return Err("position tree parent differs".to_owned());
    }
    Ok(())
}

pub fn validate_position_capture(
    visible_length: usize,
    position: usize,
    affinity: &str,
) -> Result<(), String> {
    if position > visible_length {
        return Err("position capture index is invalid".to_owned());
    }
    if affinity != "left" && affinity != "right" {
        return Err("position capture affinity is invalid".to_owned());
    }
    Ok(())
}

#[must_use]
pub fn position_token_key(bytes: &[u8]) -> String {
    token_key("cp", bytes)
}
