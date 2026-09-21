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

    fn decode(tag: u8) -> Result<Self, String> {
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
    #[must_use]
    pub const fn new(field_lineage_key: [u8; 32], epoch: u64, group_id: &GroupId) -> Self {
        Self {
            field_lineage_key,
            epoch,
            raw_group_id: *group_id.as_bytes(),
        }
    }

    pub fn group_id(&self) -> Result<GroupId, String> {
        GroupId::decode(&self.raw_group_id).map_err(|error| error.to_string())
    }

    pub fn encode(&self) -> Result<[u8; GROUP_TOKEN_BYTES], String> {
        let group = self.group_id()?;
        let mut output = [0_u8; GROUP_TOKEN_BYTES];
        output[..4].copy_from_slice(GROUP_TOKEN_MAGIC);
        output[4..36].copy_from_slice(&self.field_lineage_key);
        output[36..44].copy_from_slice(&self.epoch.to_be_bytes());
        output[44..].copy_from_slice(group.as_bytes());
        Ok(output)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != GROUP_TOKEN_BYTES {
            return Err("group token has invalid width".to_owned());
        }
        if &bytes[..4] != GROUP_TOKEN_MAGIC {
            return Err("group token has invalid magic".to_owned());
        }
        let value = Self {
            field_lineage_key: bytes[4..36].try_into().map_err(|_| "lineage key")?,
            epoch: u64::from_be_bytes(bytes[36..44].try_into().map_err(|_| "epoch")?),
            raw_group_id: bytes[44..].try_into().map_err(|_| "group id")?,
        };
        value.encode()?;
        Ok(value)
    }

    /// The opaque key an encoded group token is addressed by.
    #[must_use]
    pub fn key(bytes: &[u8]) -> String {
        token_key("cg", bytes)
    }

    /// Whether the token names a group this field currently holds at this scope.
    pub fn verify(
        &self,
        lineage_key: &[u8; 32],
        epoch: u64,
        current_ordinary_group_ids: &BTreeSet<[u8; 24]>,
    ) -> Result<(), String> {
        if &self.field_lineage_key != lineage_key {
            return Err("scopeMismatch".to_owned());
        }
        if self.epoch != epoch {
            return Err("staleEpoch".to_owned());
        }
        if !current_ordinary_group_ids.contains(&self.raw_group_id) {
            return Err("unknownGroup".to_owned());
        }
        Ok(())
    }
}

/// The identity an identity token names, held under its brand.
#[derive(Clone, Copy, Debug)]
pub enum TokenIdentity<'a> {
    Operation(&'a OperationId),
    Container(&'a ContainerId),
    Element(&'a crate::ElementId),
    Node(&'a NodeId),
    Position(&'a PositionId),
}

impl<'a> TokenIdentity<'a> {
    const fn operation(self) -> &'a OperationId {
        match self {
            Self::Operation(operation) => operation,
            Self::Container(container) => container.operation(),
            Self::Element(element) => element.operation(),
            Self::Node(node) => node.operation(),
            Self::Position(position) => position.operation(),
        }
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
    #[must_use]
    pub const fn new(
        field_lineage_key: [u8; 32],
        epoch: u64,
        kind: IdentityKind,
        identity: TokenIdentity<'_>,
    ) -> Self {
        Self {
            kind,
            field_lineage_key,
            epoch,
            raw_identity: *identity.operation().as_bytes(),
        }
    }

    pub fn encode(&self) -> Result<[u8; 66], String> {
        let identity =
            OperationId::decode(&self.raw_identity).map_err(|error| error.to_string())?;
        let mut output = [0_u8; 66];
        output[0] = self.kind.tag();
        output[1..33].copy_from_slice(&self.field_lineage_key);
        output[33..41].copy_from_slice(&self.epoch.to_be_bytes());
        output[41..].copy_from_slice(identity.as_bytes());
        Ok(output)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() != 66 {
            return Err("identity token has invalid width".to_owned());
        }
        let value = Self {
            kind: IdentityKind::decode(bytes[0])?,
            field_lineage_key: bytes[1..33].try_into().map_err(|_| "lineage key")?,
            epoch: u64::from_be_bytes(bytes[33..41].try_into().map_err(|_| "epoch")?),
            raw_identity: bytes[41..].try_into().map_err(|_| "raw identity")?,
        };
        value.encode()?;
        Ok(value)
    }

    /// The opaque key an encoded identity token is addressed by.
    #[must_use]
    pub fn key(bytes: &[u8]) -> String {
        token_key("ci", bytes)
    }

    /// The scalar identity `scalar_offset` into the operation an encoded operation token names.
    pub fn scalar(operation_token: &[u8], scalar_offset: u16) -> Result<Vec<u8>, String> {
        let operation = Self::decode(operation_token)?;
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

    pub fn scalar_key(operation_token: &[u8], scalar_offset: u16) -> Result<String, String> {
        Ok(token_key(
            "cs",
            &Self::scalar(operation_token, scalar_offset)?,
        ))
    }

    /// Whether the token names an identity of `kind` this field currently holds at this scope.
    pub fn verify(
        &self,
        lineage_key: &[u8; 32],
        epoch: u64,
        kind: IdentityKind,
        current_raw_identities: &BTreeSet<[u8; 25]>,
    ) -> Result<(), String> {
        if &self.field_lineage_key != lineage_key {
            return Err("scopeMismatch".to_owned());
        }
        if self.epoch != epoch {
            return Err("staleEpoch".to_owned());
        }
        if self.kind != kind {
            return Err("wrongIdentityKind".to_owned());
        }
        if !current_raw_identities.contains(&self.raw_identity) {
            return Err("unknownIdentity".to_owned());
        }
        Ok(())
    }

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

    fn check(&self) -> Result<(), String> {
        if self.kind != PositionKind::Tree && self.parent.is_some() {
            return Err("non-tree position carries a parent".to_owned());
        }
        if let PositionContainer::Dynamic(identity) = &self.container {
            OperationId::decode(identity).map_err(|error| error.to_string())?;
        }
        if let Some(parent) = self.parent {
            OperationId::decode(&parent).map_err(|error| error.to_string())?;
        }
        match (&self.kind, &self.anchor) {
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
            (self.affinity, &self.anchor),
            (PositionAffinity::Left, PositionAnchor::End)
                | (PositionAffinity::Right, PositionAnchor::Start)
        ) {
            return Err("absolute anchor conflicts with affinity".to_owned());
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.check()?;
        let mut output = Vec::with_capacity(MAX_POSITION_TOKEN_BYTES);
        output.extend_from_slice(&self.field_lineage_key);
        output.extend_from_slice(&self.epoch.to_be_bytes());
        match self.container {
            PositionContainer::Root => output.push(0),
            PositionContainer::Dynamic(identity) => {
                output.push(1);
                output.extend_from_slice(&identity);
            }
        }
        output.push(match self.kind {
            PositionKind::Sequence => 4,
            PositionKind::Text => 5,
            PositionKind::Tree => 6,
        });
        if self.kind == PositionKind::Tree {
            match self.parent {
                None => output.push(0),
                Some(parent) => {
                    output.push(1);
                    output.extend_from_slice(&parent);
                }
            }
        }
        output.push(match self.affinity {
            PositionAffinity::Left => 0,
            PositionAffinity::Right => 1,
        });
        match self.anchor {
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

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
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
        let value = Self {
            field_lineage_key,
            epoch,
            container,
            kind,
            parent,
            affinity,
            anchor,
        };
        value.check()?;
        Ok(value)
    }

    /// The opaque key an encoded position token is addressed by.
    #[must_use]
    pub fn key(bytes: &[u8]) -> String {
        token_key("cp", bytes)
    }

    /// Whether the token was captured in this container at this scope.
    pub fn verify(
        &self,
        lineage_key: &[u8; 32],
        epoch: u64,
        container: &PositionContainer,
        kind: PositionKind,
        parent: Option<[u8; 25]>,
    ) -> Result<(), String> {
        if &self.field_lineage_key != lineage_key {
            return Err("position lineage differs".to_owned());
        }
        if self.epoch != epoch {
            return Err("position epoch differs".to_owned());
        }
        if &self.container != container {
            return Err("position container differs".to_owned());
        }
        if self.kind != kind {
            return Err("position kind differs".to_owned());
        }
        if self.parent != parent {
            return Err("position tree parent differs".to_owned());
        }
        Ok(())
    }
}

fn token_key(prefix: &str, bytes: &[u8]) -> String {
    format!("{prefix}_{}", URL_SAFE_NO_PAD.encode(bytes))
}
