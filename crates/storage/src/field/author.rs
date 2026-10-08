use merge::hash::HashMap;

use merge::checkpoint::CausalScope;
use merge::protocol::{CanonicalValue, ContainerKind, ObjectEntry, TextMarkAffinity};
use merge::token::{
    GroupTokenValue, IdentityKind, IdentityTokenValue, PositionAffinity, PositionContainer,
    PositionKind, PositionTokenValue, TokenRefusal,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use super::fields::Fields;
use super::{MergeObjectEntry, MergeValue};
use crate::store::MergeGroupDraft;
use crate::{MergeFieldKind, StorageError};

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeToken {
    #[serde(with = "token_bytes")]
    pub bytes: Vec<u8>,
    pub key: String,
}

/// Identity bytes on the wire as base64 text: a page of a document names thousands of
/// identities, and an array of numbers costs three characters a byte and a number parse each.
pub(crate) mod token_bytes {
    use base64::Engine as _;
    use serde::Serializer;

    pub(crate) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
    }
}

impl MergeToken {
    /// The identity of `kind` this token names at `scope`.
    pub(crate) fn identity(
        &self,
        scope: CausalScope,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, TokenRefusal> {
        if IdentityTokenValue::key(&self.bytes) != self.key {
            return Err(TokenRefusal::UnknownIdentity);
        }
        let value =
            IdentityTokenValue::decode(&self.bytes).map_err(|_| TokenRefusal::UnknownIdentity)?;
        if value.field_lineage_key != scope.lineage_key {
            return Err(TokenRefusal::ScopeMismatch);
        }
        if value.kind != kind {
            return Err(TokenRefusal::WrongIdentityKind);
        }
        Ok(value)
    }

    /// The group this token names at `scope`. A key that does not seal its bytes names a group
    /// this scope never issued.
    pub(crate) fn group(&self, scope: CausalScope) -> Result<GroupTokenValue, TokenRefusal> {
        if GroupTokenValue::key(&self.bytes) != self.key {
            return Err(TokenRefusal::UnknownGroup);
        }
        let value = GroupTokenValue::decode(&self.bytes).map_err(|_| TokenRefusal::UnknownGroup)?;
        if value.field_lineage_key != scope.lineage_key {
            return Err(TokenRefusal::ScopeMismatch);
        }
        Ok(value)
    }

    /// The position this token names, captured in `container` at `scope`.
    pub(crate) fn position(
        &self,
        scope: CausalScope,
        container: &PositionContainer,
        kind: PositionKind,
    ) -> Result<PositionTokenValue, TokenRefusal> {
        if PositionTokenValue::key(&self.bytes) != self.key {
            return Err(TokenRefusal::UnknownIdentity);
        }
        let value =
            PositionTokenValue::decode(&self.bytes).map_err(|_| TokenRefusal::UnknownIdentity)?;
        value.verify(&scope.lineage_key, container, kind)?;
        Ok(value)
    }

    /// The container a position is captured in: the root, or the dynamic container `token` names.
    pub(crate) fn position_container(
        scope: CausalScope,
        token: Option<&Self>,
    ) -> Result<PositionContainer, TokenRefusal> {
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

const AUTHOR_PLAN_MAX_COMMANDS: usize = 256;
/// The scalars one insert may write, and so the furthest a run into it may reach.
const MAX_RUN_SCALARS: usize = 65_536;

#[derive(Debug)]
pub struct MergeAuthorPlan {
    commands: Vec<MergeAuthorCommand>,
    result: MergeAuthorProjection,
}

impl MergeAuthorPlan {
    pub fn from_json(json: &str) -> Result<Self, StorageError> {
        let value = serde_json::from_str::<Json>(json)
            .map_err(|error| author_error(format!("invalid author plan: {error}")))?;
        let mut fields = Fields::open(value, &["commands", "result"], plan_error)?;
        let plan = Self {
            commands: fields
                .array("commands")?
                .into_iter()
                .map(MergeAuthorCommand::decode)
                .collect::<Result<_, _>>()?,
            result: MergeAuthorProjection::decode(fields.required("result")?)?,
        };
        if plan.commands.len() > AUTHOR_PLAN_MAX_COMMANDS {
            return Err(author_error("plan exceeds its command limit"));
        }
        Ok(plan)
    }
}

#[cold]
#[inline(never)]
fn plan_error(message: &str) -> StorageError {
    author_error(format!("invalid author plan: {message}"))
}

impl MergeAuthorCommand {
    /// A command as the plan's JSON spells it, `type` naming the variant; a field the variant does
    /// not name refuses.
    fn decode(value: Json) -> Result<Self, StorageError> {
        let kind = Fields::tag(&value).to_owned();
        let command = if kind.starts_with("text") {
            Self::texts(&kind, value)?
        } else if kind.starts_with("sequence") || kind.starts_with("tree") {
            Self::orders(&kind, value)?
        } else {
            Self::values(&kind, value)?
        };
        command.ok_or_else(|| plan_error(&format!("unknown command type `{kind}`")))
    }

    /// A command writing a container, cell, count, set or map.
    #[inline(never)]
    fn values(kind: &str, value: Json) -> Result<Option<Self>, StorageError> {
        let named: &[&str] = match kind {
            "containerCreate" => &["type", "slot", "kind"],
            "cellAssign" | "setAdd" | "setRetract" => &["type", "slot", "target", "value"],
            "countAdd" => &["type", "slot", "target", "delta"],
            "mapAssign" => &["type", "slot", "target", "key", "value"],
            "mapRetract" => &["type", "slot", "target", "key"],
            _ => return Ok(None),
        };
        let mut fields = Fields::open(value, named, plan_error)?;
        let slot = fields.u32("slot")?;
        if kind == "containerCreate" {
            return Ok(Some(Self::ContainerCreate {
                slot,
                kind: fields.kind("kind")?,
            }));
        }
        let target = MergeAuthorTarget::decode(fields.required("target")?)?;
        Ok(Some(match kind {
            "cellAssign" => Self::CellAssign {
                slot,
                target,
                value: MergeAuthorPlanValue::decode(fields.required("value")?)?,
            },
            "countAdd" => Self::CountAdd {
                slot,
                target,
                delta: fields.string("delta")?,
            },
            "setAdd" => Self::SetAdd {
                slot,
                target,
                value: MergeAuthorPlanValue::decode(fields.required("value")?)?,
            },
            "setRetract" => Self::SetRetract {
                slot,
                target,
                value: MergeAuthorPlanValue::decode(fields.required("value")?)?,
            },
            "mapAssign" => Self::MapAssign {
                slot,
                target,
                key: fields.string("key")?,
                value: MergeAuthorPlanValue::decode(fields.required("value")?)?,
            },
            _ => Self::MapRetract {
                slot,
                target,
                key: fields.string("key")?,
            },
        }))
    }

    /// A command placing or retracting in a sequence or tree.
    #[inline(never)]
    fn orders(kind: &str, value: Json) -> Result<Option<Self>, StorageError> {
        let named: &[&str] = match kind {
            "sequenceInsert" => &["type", "slot", "target", "anchor", "value"],
            "sequenceMove" => &["type", "slot", "target", "element", "anchor"],
            "sequenceRetract" => &["type", "slot", "target", "element"],
            "treeInsert" => &["type", "slot", "target", "parent", "anchor", "value"],
            "treeMove" => &["type", "slot", "target", "node", "parent", "anchor"],
            "treeRetract" => &["type", "slot", "target", "node"],
            _ => return Ok(None),
        };
        let mut fields = Fields::open(value, named, plan_error)?;
        let slot = fields.u32("slot")?;
        let target = MergeAuthorTarget::decode(fields.required("target")?)?;
        let anchor = |fields: &mut Fields| MergeAuthorAnchor::decode(fields.required("anchor")?);
        let reference =
            |fields: &mut Fields, name| MergeAuthorReference::decode(fields.required(name)?);
        let parent = |fields: &mut Fields| {
            fields
                .optional("parent")
                .map(MergeAuthorReference::decode)
                .transpose()
        };
        Ok(Some(match kind {
            "sequenceInsert" => Self::SequenceInsert {
                slot,
                target,
                anchor: anchor(&mut fields)?,
                value: MergeAuthorPlanValue::decode(fields.required("value")?)?,
            },
            "sequenceMove" => Self::SequenceMove {
                slot,
                target,
                element: reference(&mut fields, "element")?,
                anchor: anchor(&mut fields)?,
            },
            "sequenceRetract" => Self::SequenceRetract {
                slot,
                target,
                element: reference(&mut fields, "element")?,
            },
            "treeInsert" => Self::TreeInsert {
                slot,
                target,
                parent: parent(&mut fields)?,
                anchor: anchor(&mut fields)?,
                value: MergeAuthorPlanValue::decode(fields.required("value")?)?,
            },
            "treeMove" => Self::TreeMove {
                slot,
                target,
                node: reference(&mut fields, "node")?,
                parent: parent(&mut fields)?,
                anchor: anchor(&mut fields)?,
            },
            _ => Self::TreeRetract {
                slot,
                target,
                node: reference(&mut fields, "node")?,
            },
        }))
    }

    /// A command inserting, marking or retracting in a text.
    #[inline(never)]
    fn texts(kind: &str, value: Json) -> Result<Option<Self>, StorageError> {
        let named: &[&str] = match kind {
            "textInsert" => &["type", "slot", "target", "anchor", "text"],
            "textMarkAssign" => &[
                "type", "slot", "target", "scalars", "key", "value", "affinity",
            ],
            "textRetract" => &["type", "slot", "target", "scalars"],
            "textMarkRetract" => &["type", "slot", "target", "scalars", "key", "affinity"],
            _ => return Ok(None),
        };
        let mut fields = Fields::open(value, named, plan_error)?;
        let slot = fields.u32("slot")?;
        let target = MergeAuthorTarget::decode(fields.required("target")?)?;
        if kind == "textInsert" {
            return Ok(Some(Self::TextInsert {
                slot,
                target,
                anchor: MergeAuthorAnchor::decode(fields.required("anchor")?)?,
                text: fields.string("text")?,
            }));
        }
        let scalars = fields
            .array("scalars")?
            .into_iter()
            .map(MergeAuthorScalarRun::decode)
            .collect::<Result<_, _>>()?;
        Ok(Some(match kind {
            "textMarkAssign" => Self::TextMarkAssign {
                slot,
                target,
                scalars,
                key: fields.string("key")?,
                value: MergeAuthorPlanValue::decode(fields.required("value")?)?,
                affinity: fields.affinity("affinity")?,
            },
            "textRetract" => Self::TextRetract {
                slot,
                target,
                scalars,
            },
            _ => Self::TextMarkRetract {
                slot,
                target,
                scalars,
                key: fields.string("key")?,
                affinity: fields.affinity("affinity")?,
            },
        }))
    }
}

impl MergeAuthorPlanValue {
    /// A plan value as its JSON spells it, `type` naming the variant.
    fn decode(value: Json) -> Result<Self, StorageError> {
        let kind = Fields::tag(&value).to_owned();
        let named = match kind.as_str() {
            "null" => &["type"][..],
            "boolean" | "string" | "integer" => &["type", "value"][..],
            "float" => &["type", "bits"][..],
            "bytes" => &["type", "base64"][..],
            "container" => &["type", "kind", "ref"][..],
            "array" => &["type", "items"][..],
            "object" => &["type", "entries"][..],
            _ => return Err(plan_error(&format!("unknown value type `{kind}`"))),
        };
        let mut fields = Fields::open(value, named, plan_error)?;
        Ok(match kind.as_str() {
            "null" => Self::Null,
            "boolean" => Self::Boolean {
                value: fields.boolean("value")?,
            },
            "string" => Self::String {
                value: fields.string("value")?,
            },
            "integer" => Self::Integer {
                value: fields.string("value")?,
            },
            "float" => Self::Float {
                bits: fields.string("bits")?,
            },
            "bytes" => Self::Bytes {
                base64: fields.string("base64")?,
            },
            "container" => Self::Container {
                kind: fields.kind("kind")?,
                reference: MergeAuthorReference::decode(fields.required("ref")?)?,
            },
            "array" => Self::Array {
                items: fields
                    .array("items")?
                    .into_iter()
                    .map(Self::decode)
                    .collect::<Result<_, _>>()?,
            },
            _ => Self::Object {
                entries: fields
                    .array("entries")?
                    .into_iter()
                    .map(|entry| {
                        let mut entry = Fields::open(entry, &["key", "value"], plan_error)?;
                        Ok(MergeAuthorPlanObjectEntry {
                            key: entry.string("key")?,
                            value: Self::decode(entry.required("value")?)?,
                        })
                    })
                    .collect::<Result<_, StorageError>>()?,
            },
        })
    }
}

impl MergeToken {
    /// A token as its JSON spells it: its bytes as base64 text, or as an array of bytes, and its key.
    pub(crate) fn decode(
        value: Json,
        refuse: fn(&str) -> StorageError,
    ) -> Result<Self, StorageError> {
        let mut fields = Fields::open(value, &["bytes", "key"], refuse)?;
        Ok(Self {
            bytes: fields.bytes("bytes")?,
            key: fields.string("key")?,
        })
    }
}

impl MergeAuthorTarget {
    fn decode(value: Json) -> Result<Self, StorageError> {
        let kind = Fields::tag(&value).to_owned();
        Ok(match kind.as_str() {
            "root" => {
                Fields::open(value, &["type"], plan_error)?;
                Self::Root
            }
            "slot" => Self::Slot {
                slot: Fields::open(value, &["type", "slot"], plan_error)?.u32("slot")?,
            },
            "external" => Self::External {
                token: Fields::open(value, &["type", "token"], plan_error)?.token("token")?,
            },
            _ => return Err(plan_error(&format!("unknown target type `{kind}`"))),
        })
    }
}

impl MergeAuthorAnchor {
    fn decode(value: Json) -> Result<Self, StorageError> {
        let kind = Fields::tag(&value).to_owned();
        let named: &[&str] = match kind.as_str() {
            "start" | "end" => &["type"],
            "before" | "after" => &["type", "ref"],
            _ => return Err(plan_error(&format!("unknown anchor type `{kind}`"))),
        };
        let mut fields = Fields::open(value, named, plan_error)?;
        Ok(match kind.as_str() {
            "start" => Self::Start,
            "end" => Self::End,
            "before" => Self::Before {
                reference: MergeAuthorReference::decode(fields.required("ref")?)?,
            },
            _ => Self::After {
                reference: MergeAuthorReference::decode(fields.required("ref")?)?,
            },
        })
    }
}

impl MergeAuthorReference {
    fn decode(value: Json) -> Result<Self, StorageError> {
        let kind = Fields::tag(&value).to_owned();
        Ok(match kind.as_str() {
            "external" => Self::External {
                token: Fields::open(value, &["type", "token"], plan_error)?.token("token")?,
            },
            "slot" => {
                let mut fields = Fields::open(
                    value,
                    &["type", "slot", "output", "scalarOffset"],
                    plan_error,
                )?;
                Self::Slot {
                    slot: fields.u32("slot")?,
                    output: fields
                        .optional("output")
                        .as_ref()
                        .map(MergeAuthorSlotOutput::decode)
                        .transpose()?,
                    scalar_offset: fields.optional_u16("scalarOffset")?,
                }
            }
            "externalScalar" => Self::ExternalScalar {
                selector: MergeScalarSelector::decode(
                    Fields::open(value, &["type", "selector"], plan_error)?.required("selector")?,
                )?,
            },
            _ => return Err(plan_error(&format!("unknown reference type `{kind}`"))),
        })
    }
}

impl MergeAuthorSlotOutput {
    fn decode(value: &Json) -> Result<Self, StorageError> {
        Ok(match value.as_str().unwrap_or_default() {
            "container" => Self::Container,
            "scalar" => Self::Scalar,
            "position" => Self::Position,
            "node" => Self::Node,
            "element" => Self::Element,
            "operation" => Self::Operation,
            _ => return Err(plan_error("unknown slot output")),
        })
    }
}

impl MergeAuthorScalarRun {
    fn decode(value: Json) -> Result<Self, StorageError> {
        let mut fields = Fields::open(value, &["ref", "count"], plan_error)?;
        Ok(Self {
            reference: MergeAuthorReference::decode(fields.required("ref")?)?,
            count: fields.u32("count")?,
        })
    }
}

impl MergeScalarSelector {
    fn decode(value: Json) -> Result<Self, StorageError> {
        let mut fields = Fields::open(value, &["operationId", "scalarOffset"], plan_error)?;
        Ok(Self {
            operation_id: fields.token("operationId")?,
            scalar_offset: fields.u16("scalarOffset")?,
        })
    }
}

impl MergeAuthorProjection {
    /// The plan's result as its JSON spells it, `type` naming the variant.
    fn decode(value: Json) -> Result<Self, StorageError> {
        let kind = Fields::tag(&value).to_owned();
        let named = match kind.as_str() {
            "null" => &["type"][..],
            "boolean" | "string" | "integer" => &["type", "value"][..],
            "float" => &["type", "bits"][..],
            "bytes" => &["type", "base64"][..],
            "external" => &["type", "token"][..],
            "slot" => &["type", "slot", "output", "scalarOffset"][..],
            "array" => &["type", "items"][..],
            "object" => &["type", "entries"][..],
            _ => return Err(plan_error(&format!("unknown projection type `{kind}`"))),
        };
        let mut fields = Fields::open(value, named, plan_error)?;
        Ok(match kind.as_str() {
            "null" => Self::Null,
            "boolean" => Self::Boolean {
                value: fields.boolean("value")?,
            },
            "string" => Self::String {
                value: fields.string("value")?,
            },
            "integer" => Self::Integer {
                value: fields.string("value")?,
            },
            "float" => Self::Float {
                bits: fields.string("bits")?,
            },
            "bytes" => Self::Bytes {
                base64: fields.string("base64")?,
            },
            "external" => Self::External {
                token: fields.token("token")?,
            },
            "slot" => Self::Slot {
                slot: fields.u32("slot")?,
                output: MergeAuthorSlotOutput::decode(&fields.required("output")?)?,
                scalar_offset: fields.optional_u16("scalarOffset")?,
            },
            "array" => Self::Array {
                items: fields
                    .array("items")?
                    .into_iter()
                    .map(Self::decode)
                    .collect::<Result<_, _>>()?,
            },
            _ => Self::Object {
                entries: fields
                    .array("entries")?
                    .into_iter()
                    .map(|entry| {
                        let mut entry = Fields::open(entry, &["key", "value"], plan_error)?;
                        Ok(MergeAuthorProjectionObjectEntry {
                            key: entry.string("key")?,
                            value: Self::decode(entry.required("value")?)?,
                        })
                    })
                    .collect::<Result<_, StorageError>>()?,
            },
        })
    }
}

#[derive(Debug)]
enum MergeAuthorCommand {
    ContainerCreate {
        slot: u32,
        kind: ContainerKind,
    },
    CellAssign {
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
        scalars: Vec<MergeAuthorScalarRun>,
        key: String,
        value: MergeAuthorPlanValue,
        affinity: TextMarkAffinity,
    },
    TextRetract {
        slot: u32,
        target: MergeAuthorTarget,
        scalars: Vec<MergeAuthorScalarRun>,
    },
    TextMarkRetract {
        slot: u32,
        target: MergeAuthorTarget,
        scalars: Vec<MergeAuthorScalarRun>,
        key: String,
        affinity: TextMarkAffinity,
    },
}

/// `count` scalars from one insert, starting at the scalar `reference` names.
#[derive(Debug)]
struct MergeAuthorScalarRun {
    reference: MergeAuthorReference,
    count: u32,
}

#[derive(Debug)]
enum MergeAuthorTarget {
    Root,
    Slot { slot: u32 },
    External { token: MergeToken },
}

#[derive(Debug)]
enum MergeAuthorAnchor {
    Start,
    End,
    Before { reference: MergeAuthorReference },
    After { reference: MergeAuthorReference },
}

#[derive(Debug)]
enum MergeAuthorReference {
    External {
        token: MergeToken,
    },
    Slot {
        slot: u32,
        output: Option<MergeAuthorSlotOutput>,
        scalar_offset: Option<u16>,
    },
    ExternalScalar {
        selector: MergeScalarSelector,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MergeAuthorSlotOutput {
    Container,
    Scalar,
    Position,
    Node,
    Element,
    Operation,
}

#[derive(Debug)]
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
        reference: MergeAuthorReference,
    },
    Array {
        items: Vec<Self>,
    },
    Object {
        entries: Vec<MergeAuthorPlanObjectEntry>,
    },
}

#[derive(Debug)]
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
        scalar_offset: Option<u16>,
    },
    Array {
        items: Vec<Self>,
    },
    Object {
        entries: Vec<MergeAuthorProjectionObjectEntry>,
    },
}

#[derive(Debug)]
struct MergeAuthorProjectionObjectEntry {
    key: String,
    value: MergeAuthorProjection,
}

#[derive(Debug)]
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

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeScalarSelector {
    pub(crate) operation_id: MergeToken,
    pub(crate) scalar_offset: u16,
}

#[derive(Clone, Debug)]
pub(crate) struct MergeCreatedContainer {
    pub(crate) id: MergeToken,
}

/// An element or node placed by this group: its identity, the operation, and the placement.
#[derive(Clone, Debug)]
pub(crate) struct MergePlacement {
    pub(crate) id: MergeToken,
    pub(crate) position_id: MergeToken,
}

#[derive(Clone, Debug)]
pub(crate) struct MergeTextInsertion {
    pub(crate) operation_id: MergeToken,
    pub(crate) scalars: Vec<MergeScalarSelector>,
}

pub(crate) struct MergeFieldDraft {
    pub(crate) scope: CausalScope,
    pub(crate) inner: MergeGroupDraft,
    positions: HashMap<Vec<u8>, merge::GroupPosition>,
}

impl MergeFieldDraft {
    pub(crate) fn new(scope: CausalScope, inner: MergeGroupDraft) -> Self {
        Self {
            scope,
            inner,
            positions: HashMap::default(),
        }
    }

    pub(crate) fn into_parts(self) -> (CausalScope, MergeGroupDraft) {
        (self.scope, self.inner)
    }

    pub(crate) fn create_container(
        &mut self,
        kind: ContainerKind,
    ) -> Result<MergeCreatedContainer, StorageError> {
        let container = self.inner.author.container_create(kind)?;
        Ok(MergeCreatedContainer {
            id: self.token(IdentityKind::Container, container.operation())?,
        })
    }

    pub(crate) fn map_assign(
        &mut self,
        container: Option<&MergeToken>,
        key: impl Into<String>,
        value: MergeValue,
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

    pub(crate) fn cell_assign(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.author.cell_assign(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub(crate) fn count_add(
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

    pub(crate) fn set_add(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.author.set_add(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub(crate) fn set_retract(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeValue,
    ) -> Result<MergeToken, StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let operation = self.inner.author.set_retract(container.as_ref(), value)?;
        self.operation_token(&operation)
    }

    pub(crate) fn map_retract(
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

    /// The token of a position this group captured, remembered so a later command of the group
    /// may place at it.
    fn position_token(
        &mut self,
        position: merge::GroupPosition,
    ) -> Result<MergeToken, StorageError> {
        let bytes = position
            .encode_token(self.scope.lineage_key)
            .map_err(author_error)?;
        self.positions.insert(bytes.clone(), position);
        Ok(MergeToken {
            key: PositionTokenValue::key(&bytes),
            bytes,
        })
    }

    pub(crate) fn position_capture(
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
        self.position_token(position)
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
        self.position_token(position)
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
        self.position_token(position)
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
        self.position_token(position)
    }

    pub(crate) fn tree_insert_at(
        &mut self,
        container: Option<&MergeToken>,
        position: &MergeToken,
        value: MergeValue,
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

    pub(crate) fn sequence_insert_at(
        &mut self,
        container: Option<&MergeToken>,
        position: &MergeToken,
        value: MergeValue,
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

    pub(crate) fn sequence_move_at(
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

    pub(crate) fn sequence_retract(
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

    pub(crate) fn text_insert_at(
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

    pub(crate) fn text_mark_assign(
        &mut self,
        container: Option<&MergeToken>,
        scalars: &[MergeScalarSelector],
        key: impl Into<String>,
        value: MergeValue,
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

    pub(crate) fn tree_move_at(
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

    pub(crate) fn tree_retract(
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

    pub(crate) fn text_mark_retract(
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

    pub(crate) fn text_retract(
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
            MergeAuthorCommand::CellAssign {
                slot,
                target,
                value,
            } => {
                let target = Self::target(slots, &target)?;
                let operation =
                    self.cell_assign(target.as_ref(), Self::plan_value(slots, value)?)?;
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
                let scalars = self.scalar_runs(slots, &scalars)?;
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
                let scalars = self.scalar_runs(slots, &scalars)?;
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
                let scalars = self.scalar_runs(slots, &scalars)?;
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

    /// The scalars `runs` cover, each run expanded from the insert it starts in.
    fn scalar_runs(
        &self,
        slots: &[MergeAuthorSlot],
        runs: &[MergeAuthorScalarRun],
    ) -> Result<Vec<MergeScalarSelector>, StorageError> {
        let leaves = || author_error("scalar run leaves its insert");
        let mut scalars = Vec::new();
        for run in runs {
            let start = self.scalar_reference(slots, &run.reference)?;
            let end = usize::from(start.scalar_offset)
                .checked_add(usize::try_from(run.count).map_err(|_| leaves())?)
                .filter(|end| run.count > 0 && *end <= MAX_RUN_SCALARS)
                .ok_or_else(leaves)?;
            if let MergeAuthorReference::Slot { slot, .. } = run.reference {
                if let MergeAuthorSlot::Text(insertion) = Self::slot(slots, slot)? {
                    if end > insertion.scalars.len() {
                        return Err(leaves());
                    }
                }
            }
            scalars.extend(
                (start.scalar_offset..)
                    .take(end - usize::from(start.scalar_offset))
                    .map(|offset| MergeScalarSelector {
                        operation_id: start.operation_id.clone(),
                        scalar_offset: offset,
                    }),
            );
        }
        Ok(scalars)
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

    fn position_reference<'s>(
        slots: &'s [MergeAuthorSlot],
        reference: &'s MergeAuthorReference,
    ) -> Result<&'s MergeToken, StorageError> {
        match reference {
            MergeAuthorReference::External { token } => Ok(token),
            MergeAuthorReference::Slot { slot, output, .. }
                if *output == Some(MergeAuthorSlotOutput::Position) =>
            {
                match Self::slot(slots, *slot)? {
                    MergeAuthorSlot::Placement(placed) => Ok(&placed.position_id),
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
                Self::position_reference(slots, reference)?,
                PositionAffinity::Right,
            ),
            MergeAuthorAnchor::After { reference } => self.position_relative_id(
                container,
                parent,
                kind,
                Self::position_reference(slots, reference)?,
                PositionAffinity::Left,
            ),
        }
    }

    fn plan_value(
        slots: &[MergeAuthorSlot],
        value: MergeAuthorPlanValue,
    ) -> Result<MergeValue, StorageError> {
        Ok(match value {
            MergeAuthorPlanValue::Null => MergeValue::Null,
            MergeAuthorPlanValue::Boolean { value } => MergeValue::Boolean { value },
            MergeAuthorPlanValue::String { value } => MergeValue::String { value },
            MergeAuthorPlanValue::Integer { value } => MergeValue::Integer { value },
            MergeAuthorPlanValue::Float { bits } => MergeValue::Float { bits },
            MergeAuthorPlanValue::Bytes { base64 } => MergeValue::Bytes { base64 },
            MergeAuthorPlanValue::Container { kind, reference } => match reference {
                MergeAuthorReference::Slot {
                    slot,
                    output: Some(MergeAuthorSlotOutput::Container),
                    ..
                } => MergeValue::Container {
                    id: Self::container_slot(slots, slot)?,
                    kind,
                },
                MergeAuthorReference::External { token } => {
                    MergeValue::Container { id: token, kind }
                }
                _ => return Err(author_error("container value needs a container reference")),
            },
            MergeAuthorPlanValue::Array { items } => MergeValue::Array {
                items: items
                    .into_iter()
                    .map(|item| Self::plan_value(slots, item))
                    .collect::<Result<_, _>>()?,
            },
            MergeAuthorPlanValue::Object { entries } => MergeValue::Object {
                entries: entries
                    .into_iter()
                    .map(|entry| {
                        Ok(MergeObjectEntry {
                            key: entry.key,
                            value: Self::plan_value(slots, entry.value)?,
                        })
                    })
                    .collect::<Result<_, StorageError>>()?,
            },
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

    fn value(&self, value: MergeValue) -> Result<CanonicalValue, StorageError> {
        Ok(match value {
            MergeValue::Null => CanonicalValue::Null,
            MergeValue::Boolean { value } => CanonicalValue::Boolean { value },
            MergeValue::String { value } => CanonicalValue::String { value },
            MergeValue::Integer { value } => CanonicalValue::Integer { value },
            MergeValue::Float { bits } => CanonicalValue::Float { bits },
            MergeValue::Bytes { base64 } => CanonicalValue::Bytes { base64 },
            MergeValue::Container { id, kind } => {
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
            MergeValue::Array { items } => CanonicalValue::Array {
                items: items
                    .into_iter()
                    .map(|item| self.value(item))
                    .collect::<Result<_, _>>()?,
            },
            MergeValue::Object { entries } => {
                let mut entries = entries
                    .into_iter()
                    .map(|entry| {
                        Ok(ObjectEntry {
                            key: entry.key,
                            value: self.value(entry.value)?,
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
        Ok(token.identity(self.scope, kind)?)
    }

    fn group_position(
        &self,
        token: &MergeToken,
        container: &PositionContainer,
        kind: PositionKind,
    ) -> Result<merge::GroupPosition, StorageError> {
        token.position(self.scope, container, kind)?;
        self.positions
            .get(&token.bytes)
            .cloned()
            .ok_or_else(|| author_error("position token belongs to another group"))
    }

    fn position_container(
        &self,
        token: Option<&MergeToken>,
    ) -> Result<PositionContainer, StorageError> {
        Ok(MergeToken::position_container(self.scope, token)?)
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
            position_id: self.token(IdentityKind::Position, operation)?,
        })
    }
}

pub(crate) fn group_token(
    scope: CausalScope,
    group: &merge::GroupId,
) -> Result<MergeToken, StorageError> {
    let bytes = GroupTokenValue::new(scope.lineage_key, group)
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
    let bytes = IdentityTokenValue::new(scope.lineage_key, kind, operation)
        .encode()
        .map_err(author_error)?
        .to_vec();
    Ok(MergeToken {
        key: IdentityTokenValue::key(&bytes),
        bytes,
    })
}

fn author_error(error: impl std::fmt::Display) -> StorageError {
    StorageError::InvalidArgument(format!("merge field authoring refused: {error}"))
}

#[cfg(test)]
mod tests {
    use merge::protocol::MarkBoundaryAffinity;
    use serde_json::json;

    use super::*;

    fn token() -> Json {
        json!({ "bytes": "AQID", "key": "k" })
    }

    fn expected_token() -> MergeToken {
        MergeToken {
            bytes: vec![1, 2, 3],
            key: "k".to_owned(),
        }
    }

    fn command(value: Json) -> Result<MergeAuthorCommand, StorageError> {
        MergeAuthorCommand::decode(value)
    }

    /// Every command reads its own fields, and refuses a field it does not name.
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one table of every command the plan spells, each checked field by field"
    )]
    fn every_command_reads_its_variant_and_refuses_a_stranger_field() {
        use MergeAuthorAnchor::{End, Start};
        use MergeAuthorCommand as C;
        use MergeAuthorPlanValue::Null;
        use MergeAuthorTarget::Root;
        let root = json!({ "type": "root" });
        let nothing = json!({ "type": "null" });
        let reference = json!({ "type": "slot", "slot": 0 });
        let runs = json!([{ "ref": reference, "count": 2 }]);
        let affinity = json!({ "start": "fixed", "end": "expand" });
        let cases = [
            json!({ "type": "containerCreate", "slot": 4, "kind": "map" }),
            json!({ "type": "cellAssign", "slot": 4, "target": root, "value": nothing }),
            json!({ "type": "countAdd", "slot": 4, "target": root, "delta": "-3" }),
            json!({ "type": "setAdd", "slot": 4, "target": root, "value": nothing }),
            json!({ "type": "setRetract", "slot": 4, "target": root, "value": nothing }),
            json!({ "type": "mapAssign", "slot": 4, "target": root, "key": "k", "value": nothing }),
            json!({ "type": "mapRetract", "slot": 4, "target": root, "key": "k" }),
            json!({ "type": "sequenceInsert", "slot": 4, "target": root, "anchor": { "type": "start" }, "value": nothing }),
            json!({ "type": "sequenceMove", "slot": 4, "target": root, "element": reference, "anchor": { "type": "end" } }),
            json!({ "type": "sequenceRetract", "slot": 4, "target": root, "element": reference }),
            json!({ "type": "treeInsert", "slot": 4, "target": root, "parent": reference, "anchor": { "type": "start" }, "value": nothing }),
            json!({ "type": "treeMove", "slot": 4, "target": root, "node": reference, "parent": null, "anchor": { "type": "end" } }),
            json!({ "type": "treeRetract", "slot": 4, "target": root, "node": reference }),
            json!({ "type": "textInsert", "slot": 4, "target": root, "anchor": { "type": "start" }, "text": "ab" }),
            json!({ "type": "textMarkAssign", "slot": 4, "target": root, "scalars": runs, "key": "bold", "value": nothing, "affinity": affinity }),
            json!({ "type": "textRetract", "slot": 4, "target": root, "scalars": runs }),
            json!({ "type": "textMarkRetract", "slot": 4, "target": root, "scalars": runs, "key": "bold", "affinity": affinity }),
        ];
        let decoded = cases
            .iter()
            .map(|case| command(case.clone()).unwrap())
            .collect::<Vec<_>>();
        let run = |runs: &[MergeAuthorScalarRun]| {
            matches!(
                runs,
                [MergeAuthorScalarRun {
                    reference: MergeAuthorReference::Slot {
                        slot: 0,
                        output: None,
                        scalar_offset: None
                    },
                    count: 2,
                }]
            )
        };
        let fixed_expand = |affinity: &TextMarkAffinity| {
            *affinity
                == TextMarkAffinity {
                    start: MarkBoundaryAffinity::Fixed,
                    end: MarkBoundaryAffinity::Expand,
                }
        };
        let slot = |reference: &MergeAuthorReference| {
            matches!(
                reference,
                MergeAuthorReference::Slot {
                    slot: 0,
                    output: None,
                    scalar_offset: None
                }
            )
        };
        assert!(matches!(
            &decoded[0],
            C::ContainerCreate {
                slot: 4,
                kind: ContainerKind::Map
            }
        ));
        assert!(matches!(
            &decoded[1],
            C::CellAssign {
                slot: 4,
                target: Root,
                value: Null
            }
        ));
        assert!(
            matches!(&decoded[2], C::CountAdd { slot: 4, target: Root, delta } if delta == "-3")
        );
        assert!(matches!(
            &decoded[3],
            C::SetAdd {
                slot: 4,
                target: Root,
                value: Null
            }
        ));
        assert!(matches!(
            &decoded[4],
            C::SetRetract {
                slot: 4,
                target: Root,
                value: Null
            }
        ));
        assert!(
            matches!(&decoded[5], C::MapAssign { slot: 4, target: Root, key, value: Null } if key == "k")
        );
        assert!(matches!(&decoded[6], C::MapRetract { slot: 4, target: Root, key } if key == "k"));
        assert!(matches!(
            &decoded[7],
            C::SequenceInsert {
                slot: 4,
                target: Root,
                anchor: Start,
                value: Null
            }
        ));
        assert!(
            matches!(&decoded[8], C::SequenceMove { slot: 4, target: Root, element, anchor: End } if slot(element))
        );
        assert!(
            matches!(&decoded[9], C::SequenceRetract { slot: 4, target: Root, element } if slot(element))
        );
        assert!(
            matches!(&decoded[10], C::TreeInsert { slot: 4, target: Root, parent: Some(parent), anchor: Start, value: Null } if slot(parent))
        );
        assert!(
            matches!(&decoded[11], C::TreeMove { slot: 4, target: Root, node, parent: None, anchor: End } if slot(node))
        );
        assert!(
            matches!(&decoded[12], C::TreeRetract { slot: 4, target: Root, node } if slot(node))
        );
        assert!(
            matches!(&decoded[13], C::TextInsert { slot: 4, target: Root, anchor: Start, text } if text == "ab")
        );
        assert!(
            matches!(&decoded[14], C::TextMarkAssign { slot: 4, target: Root, scalars, key, value: Null, affinity } if run(scalars) && key == "bold" && fixed_expand(affinity))
        );
        assert!(
            matches!(&decoded[15], C::TextRetract { slot: 4, target: Root, scalars } if run(scalars))
        );
        assert!(
            matches!(&decoded[16], C::TextMarkRetract { slot: 4, target: Root, scalars, key, affinity } if run(scalars) && key == "bold" && fixed_expand(affinity))
        );
        for case in cases {
            let mut stranger = case.clone();
            stranger["stranger"] = json!(1);
            assert!(command(stranger).is_err(), "{case}");
        }
        assert!(command(json!({ "type": "textErase", "slot": 0, "target": root })).is_err());
        assert!(command(json!({ "type": "cellErase", "slot": 0 })).is_err());
        assert!(command(json!({ "type": "treeErase", "slot": 0 })).is_err());
        assert!(command(json!([])).is_err());
    }

    #[test]
    fn every_target_anchor_and_reference_reads_its_variant() {
        let target = MergeAuthorTarget::decode;
        assert!(matches!(
            target(json!({ "type": "root" })),
            Ok(MergeAuthorTarget::Root)
        ));
        assert!(matches!(
            target(json!({ "type": "slot", "slot": 3 })),
            Ok(MergeAuthorTarget::Slot { slot: 3 })
        ));
        assert!(
            matches!(target(json!({ "type": "external", "token": token() })), Ok(MergeAuthorTarget::External { token }) if token == expected_token())
        );
        assert!(target(json!({ "type": "root", "slot": 3 })).is_err());
        assert!(target(json!({ "type": "elsewhere" })).is_err());

        let reference = json!({ "type": "external", "token": token() });
        let anchor = MergeAuthorAnchor::decode;
        assert!(matches!(
            anchor(json!({ "type": "start" })),
            Ok(MergeAuthorAnchor::Start)
        ));
        assert!(matches!(
            anchor(json!({ "type": "end" })),
            Ok(MergeAuthorAnchor::End)
        ));
        assert!(matches!(
            anchor(json!({ "type": "before", "ref": reference })),
            Ok(MergeAuthorAnchor::Before {
                reference: MergeAuthorReference::External { .. }
            })
        ));
        assert!(matches!(
            anchor(json!({ "type": "after", "ref": reference })),
            Ok(MergeAuthorAnchor::After {
                reference: MergeAuthorReference::External { .. }
            })
        ));
        assert!(anchor(json!({ "type": "start", "ref": reference })).is_err());
        assert!(anchor(json!({ "type": "middle" })).is_err());

        let read = MergeAuthorReference::decode;
        assert!(
            matches!(read(reference.clone()), Ok(MergeAuthorReference::External { token }) if token == expected_token())
        );
        assert!(matches!(
            read(json!({ "type": "slot", "slot": 2, "output": "scalar", "scalarOffset": 5 })),
            Ok(MergeAuthorReference::Slot {
                slot: 2,
                output: Some(MergeAuthorSlotOutput::Scalar),
                scalar_offset: Some(5)
            })
        ));
        assert!(matches!(
            read(json!({ "type": "externalScalar", "selector": { "operationId": token(), "scalarOffset": 7 } })),
            Ok(MergeAuthorReference::ExternalScalar { selector }) if selector.operation_id == expected_token() && selector.scalar_offset == 7
        ));
        assert!(
            read(json!({ "type": "externalScalar", "selector": { "operationId": token() } }))
                .is_err()
        );
        assert!(read(json!({ "type": "slot", "slot": 2, "other": 1 })).is_err());
        assert!(read(json!({ "type": "nowhere" })).is_err());

        for (name, output) in [
            ("container", MergeAuthorSlotOutput::Container),
            ("scalar", MergeAuthorSlotOutput::Scalar),
            ("position", MergeAuthorSlotOutput::Position),
            ("node", MergeAuthorSlotOutput::Node),
            ("element", MergeAuthorSlotOutput::Element),
            ("operation", MergeAuthorSlotOutput::Operation),
        ] {
            assert_eq!(
                MergeAuthorSlotOutput::decode(&json!(name)).ok(),
                Some(output)
            );
        }
        assert!(MergeAuthorSlotOutput::decode(&json!("group")).is_err());

        let runs = MergeAuthorScalarRun::decode(json!({ "ref": reference, "count": 3 })).unwrap();
        assert!(matches!(
            runs,
            MergeAuthorScalarRun {
                reference: MergeAuthorReference::External { .. },
                count: 3
            }
        ));
    }

    #[test]
    fn every_value_and_projection_reads_its_variant() {
        use MergeAuthorPlanValue as V;
        use MergeAuthorProjection as P;
        let value = MergeAuthorPlanValue::decode;
        let reference = json!({ "type": "slot", "slot": 1 });
        let entry = json!({ "key": "k", "value": { "type": "null" } });
        assert!(matches!(value(json!({ "type": "null" })), Ok(V::Null)));
        assert!(matches!(
            value(json!({ "type": "boolean", "value": true })),
            Ok(V::Boolean { value: true })
        ));
        assert!(
            matches!(value(json!({ "type": "string", "value": "s" })), Ok(V::String { value }) if value == "s")
        );
        assert!(
            matches!(value(json!({ "type": "integer", "value": "12" })), Ok(V::Integer { value }) if value == "12")
        );
        assert!(
            matches!(value(json!({ "type": "float", "bits": "ff" })), Ok(V::Float { bits }) if bits == "ff")
        );
        assert!(
            matches!(value(json!({ "type": "bytes", "base64": "AQ==" })), Ok(V::Bytes { base64 }) if base64 == "AQ==")
        );
        assert!(matches!(
            value(json!({ "type": "container", "kind": "text", "ref": reference })),
            Ok(V::Container {
                kind: ContainerKind::Text,
                reference: MergeAuthorReference::Slot { slot: 1, .. }
            })
        ));
        assert!(
            matches!(value(json!({ "type": "array", "items": [{ "type": "null" }] })), Ok(V::Array { items }) if matches!(items[..], [V::Null]))
        );
        assert!(
            matches!(value(json!({ "type": "object", "entries": [entry] })), Ok(V::Object { entries }) if entries.len() == 1 && entries[0].key == "k" && matches!(entries[0].value, V::Null))
        );
        assert!(value(json!({ "type": "object", "entries": [{ "key": "k", "value": { "type": "null" }, "more": 1 }] })).is_err());
        assert!(value(json!({ "type": "null", "value": 1 })).is_err());
        assert!(value(json!({ "type": "date" })).is_err());

        let projection = MergeAuthorProjection::decode;
        assert!(matches!(projection(json!({ "type": "null" })), Ok(P::Null)));
        assert!(matches!(
            projection(json!({ "type": "boolean", "value": false })),
            Ok(P::Boolean { value: false })
        ));
        assert!(
            matches!(projection(json!({ "type": "string", "value": "s" })), Ok(P::String { value }) if value == "s")
        );
        assert!(
            matches!(projection(json!({ "type": "integer", "value": "12" })), Ok(P::Integer { value }) if value == "12")
        );
        assert!(
            matches!(projection(json!({ "type": "float", "bits": "ff" })), Ok(P::Float { bits }) if bits == "ff")
        );
        assert!(
            matches!(projection(json!({ "type": "bytes", "base64": "AQ==" })), Ok(P::Bytes { base64 }) if base64 == "AQ==")
        );
        assert!(
            matches!(projection(json!({ "type": "external", "token": token() })), Ok(P::External { token }) if token == expected_token())
        );
        assert!(matches!(
            projection(
                json!({ "type": "slot", "slot": 2, "output": "position", "scalarOffset": 1 })
            ),
            Ok(P::Slot {
                slot: 2,
                output: MergeAuthorSlotOutput::Position,
                scalar_offset: Some(1)
            })
        ));
        assert!(projection(json!({ "type": "slot", "slot": 2 })).is_err());
        assert!(
            matches!(projection(json!({ "type": "array", "items": [{ "type": "null" }] })), Ok(P::Array { items }) if matches!(items[..], [P::Null]))
        );
        assert!(
            matches!(projection(json!({ "type": "object", "entries": [entry] })), Ok(P::Object { entries }) if entries.len() == 1 && entries[0].key == "k" && matches!(entries[0].value, P::Null))
        );
        assert!(
            projection(json!({ "type": "container", "kind": "text", "ref": reference })).is_err()
        );
        assert!(projection(json!({ "type": "null", "value": 1 })).is_err());
    }

    #[test]
    fn a_plan_reads_its_commands_up_to_its_bound() {
        let plan = |commands: usize| {
            let commands = (0..commands)
                .map(|slot| json!({ "type": "containerCreate", "slot": slot, "kind": "map" }))
                .collect::<Vec<_>>();
            MergeAuthorPlan::from_json(
                &json!({ "commands": commands, "result": { "type": "null" } }).to_string(),
            )
        };
        assert_eq!(
            plan(AUTHOR_PLAN_MAX_COMMANDS).unwrap().commands.len(),
            AUTHOR_PLAN_MAX_COMMANDS
        );
        assert!(plan(AUTHOR_PLAN_MAX_COMMANDS + 1).is_err());
        assert!(MergeAuthorPlan::from_json("not json").is_err());
    }
}
