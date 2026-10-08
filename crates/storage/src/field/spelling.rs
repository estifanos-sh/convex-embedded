//! Plans spelled as the JSON tests write them, read into the binary plan the store executes, and
//! the receipt a test asks of the commands it executed.

use base64::Engine as _;
use serde_json::Value as Json;
use value::Writer;

use super::author::{MergeAuthorSlot, MergeFieldDraft};
use super::commands::{
    Affinity, Anchor, Boundary, Command, Commands, Entry, Item, Kind, Output, Reference, Run,
    Target, Token,
};
use super::fields::Fields;
use super::{MergeAuthorPlan, MergeToken};
use crate::StorageError;

/// What a test asks the executed commands to answer: values, and the identities slots produced.
#[derive(Debug)]
pub(crate) enum Projection {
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
        output: Produced,
        offset: Option<u16>,
    },
    Array {
        items: Vec<Self>,
    },
    Object {
        entries: Vec<(String, Self)>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Produced {
    Container,
    Scalar,
    Position,
    Node,
    Element,
    Operation,
}

/// A group drafted from a plan without committing it, with the receipt its plan asked for.
pub struct MergeAuthorExecution {
    pub group_id: MergeToken,
    pub result: Json,
    pub update: Vec<u8>,
}

impl MergeAuthorPlan {
    /// The plan `json` spells, `{ commands, result }`, read through its binary encoding.
    pub fn from_json(json: &str) -> Result<Self, StorageError> {
        let (commands, result) = spelled(json)?;
        let mut plan = Self::decode(&encoded(&commands))?;
        plan.result = Some(result);
        Ok(plan)
    }
}

/// The binary plan `json` spells, as a batch carries it.
pub fn plan(json: &str) -> Result<Vec<u8>, StorageError> {
    Ok(encoded(&spelled(json)?.0))
}

fn encoded(commands: &Commands) -> Vec<u8> {
    let mut out = Writer::new();
    commands.encode(&mut out);
    out.finish()
}

fn spelled(json: &str) -> Result<(Commands, Projection), StorageError> {
    let value = serde_json::from_str(json).map_err(|error| refused(&error.to_string()))?;
    let mut fields = Fields::open(value, &["commands", "result"], refused)?;
    let commands = fields
        .array("commands")?
        .into_iter()
        .map(command)
        .collect::<Result<_, _>>()?;
    let result = projection(fields.required("result")?)?;
    Ok((Commands { commands }, result))
}

/// The receipt `result` asks of what `slots` produced.
pub(crate) fn receipt(
    slots: &[MergeAuthorSlot],
    result: Option<Projection>,
) -> Result<Json, StorageError> {
    result.map_or(Ok(Json::Null), |result| project(slots, result))
}

#[cold]
#[inline(never)]
fn refused(message: &str) -> StorageError {
    StorageError::InvalidArgument(format!("invalid author plan: {message}"))
}

#[expect(
    clippy::too_many_lines,
    reason = "one arm per command the plan spells, each reading its own fields"
)]
fn command(value: Json) -> Result<Command, StorageError> {
    let tag = Fields::tag(&value).to_owned();
    let named: &[&str] = match tag.as_str() {
        "containerCreate" => &["type", "slot", "kind"],
        "cellAssign" | "setAdd" | "setRetract" => &["type", "slot", "target", "value"],
        "countAdd" => &["type", "slot", "target", "delta"],
        "mapAssign" => &["type", "slot", "target", "key", "value"],
        "mapRetract" => &["type", "slot", "target", "key"],
        "sequenceInsert" => &["type", "slot", "target", "anchor", "value"],
        "sequenceMove" => &["type", "slot", "target", "element", "anchor"],
        "sequenceRetract" => &["type", "slot", "target", "element"],
        "treeInsert" => &["type", "slot", "target", "parent", "anchor", "value"],
        "treeMove" => &["type", "slot", "target", "node", "parent", "anchor"],
        "treeRetract" => &["type", "slot", "target", "node"],
        "textInsert" => &["type", "slot", "target", "anchor", "text"],
        "textMarkAssign" => &[
            "type", "slot", "target", "scalars", "key", "value", "affinity",
        ],
        "textRetract" => &["type", "slot", "target", "scalars"],
        "textMarkRetract" => &["type", "slot", "target", "scalars", "key", "affinity"],
        _ => return Err(refused(&format!("unknown command type `{tag}`"))),
    };
    let mut fields = Fields::open(value, named, refused)?;
    fields.u32("slot")?;
    if tag == "containerCreate" {
        return Ok(Command::ContainerCreate {
            kind: kind(&fields.string("kind")?)?,
        });
    }
    let target = target(fields.required("target")?)?;
    let value = |fields: &mut Fields| item(fields.required("value")?);
    let anchored = |fields: &mut Fields| anchor(fields.required("anchor")?);
    let named = |fields: &mut Fields, name| reference(fields.required(name)?);
    let parent = |fields: &mut Fields| fields.optional("parent").map(reference).transpose();
    let scalars = |fields: &mut Fields| {
        fields
            .array("scalars")?
            .into_iter()
            .map(run)
            .collect::<Result<Vec<_>, _>>()
    };
    let affinity = |fields: &mut Fields| affinity(fields.required("affinity")?);
    Ok(match tag.as_str() {
        "cellAssign" => Command::CellAssign {
            target,
            value: value(&mut fields)?,
        },
        "setAdd" => Command::SetAdd {
            target,
            value: value(&mut fields)?,
        },
        "setRetract" => Command::SetRetract {
            target,
            value: value(&mut fields)?,
        },
        "countAdd" => Command::CountAdd {
            target,
            delta: fields.string("delta")?,
        },
        "mapAssign" => Command::MapAssign {
            target,
            key: fields.string("key")?,
            value: value(&mut fields)?,
        },
        "mapRetract" => Command::MapRetract {
            target,
            key: fields.string("key")?,
        },
        "sequenceInsert" => Command::SequenceInsert {
            target,
            anchor: anchored(&mut fields)?,
            value: value(&mut fields)?,
        },
        "sequenceMove" => Command::SequenceMove {
            target,
            element: named(&mut fields, "element")?,
            anchor: anchored(&mut fields)?,
        },
        "sequenceRetract" => Command::SequenceRetract {
            target,
            element: named(&mut fields, "element")?,
        },
        "treeInsert" => Command::TreeInsert {
            target,
            parent: parent(&mut fields)?,
            anchor: anchored(&mut fields)?,
            value: value(&mut fields)?,
        },
        "treeMove" => Command::TreeMove {
            target,
            node: named(&mut fields, "node")?,
            parent: parent(&mut fields)?,
            anchor: anchored(&mut fields)?,
        },
        "treeRetract" => Command::TreeRetract {
            target,
            node: named(&mut fields, "node")?,
        },
        "textInsert" => Command::TextInsert {
            target,
            anchor: anchored(&mut fields)?,
            text: fields.string("text")?,
        },
        "textMarkAssign" => Command::TextMarkAssign {
            target,
            scalars: scalars(&mut fields)?,
            key: fields.string("key")?,
            value: value(&mut fields)?,
            affinity: affinity(&mut fields)?,
        },
        "textRetract" => Command::TextRetract {
            target,
            scalars: scalars(&mut fields)?,
        },
        _ => Command::TextMarkRetract {
            target,
            scalars: scalars(&mut fields)?,
            key: fields.string("key")?,
            affinity: affinity(&mut fields)?,
        },
    })
}

fn kind(text: &str) -> Result<Kind, StorageError> {
    Ok(match text {
        "cell" => Kind::Cell,
        "count" => Kind::Count,
        "set" => Kind::Set,
        "map" => Kind::Map,
        "sequence" => Kind::Sequence,
        "text" => Kind::Text,
        "tree" => Kind::Tree,
        _ => return Err(refused(&format!("unknown container kind `{text}`"))),
    })
}

fn token(value: Json) -> Result<Token, StorageError> {
    let token = Fields::merge_token(value, refused)?;
    Ok(Token {
        bytes: token.bytes,
        key: token.key,
    })
}

fn target(value: Json) -> Result<Target, StorageError> {
    let tag = Fields::tag(&value).to_owned();
    Ok(match tag.as_str() {
        "root" => {
            Fields::open(value, &["type"], refused)?;
            Target::Root
        }
        "slot" => Target::Slot {
            slot: Fields::open(value, &["type", "slot"], refused)?.u32("slot")?,
        },
        "external" => Target::External {
            token: token(Fields::open(value, &["type", "token"], refused)?.required("token")?)?,
        },
        _ => return Err(refused(&format!("unknown target type `{tag}`"))),
    })
}

fn anchor(value: Json) -> Result<Anchor, StorageError> {
    let tag = Fields::tag(&value).to_owned();
    let named: &[&str] = match tag.as_str() {
        "start" | "end" => &["type"],
        "before" | "after" => &["type", "ref"],
        _ => return Err(refused(&format!("unknown anchor type `{tag}`"))),
    };
    let mut fields = Fields::open(value, named, refused)?;
    Ok(match tag.as_str() {
        "start" => Anchor::Start,
        "end" => Anchor::End,
        "before" => Anchor::Before {
            r#ref: reference(fields.required("ref")?)?,
        },
        _ => Anchor::After {
            r#ref: reference(fields.required("ref")?)?,
        },
    })
}

fn reference(value: Json) -> Result<Reference, StorageError> {
    let tag = Fields::tag(&value).to_owned();
    Ok(match tag.as_str() {
        "external" => Reference::External {
            token: token(Fields::open(value, &["type", "token"], refused)?.required("token")?)?,
        },
        "slot" => {
            let mut fields =
                Fields::open(value, &["type", "slot", "output", "scalarOffset"], refused)?;
            let slot = fields.u32("slot")?;
            let output = fields.string("output")?;
            let offset = fields.optional_u16("scalarOffset")?;
            match (produced(&output)?, offset) {
                (Produced::Scalar, Some(offset)) => Reference::Scalar {
                    slot,
                    offset: u32::from(offset),
                },
                (Produced::Scalar, None) => return Err(refused("scalar slot needs an offset")),
                (produced, _) => Reference::Slot {
                    slot,
                    output: match produced {
                        Produced::Container => Output::Container,
                        Produced::Operation => Output::Operation,
                        Produced::Element => Output::Element,
                        Produced::Node => Output::Node,
                        Produced::Position | Produced::Scalar => Output::Position,
                    },
                },
            }
        }
        "externalScalar" => {
            let mut selector = Fields::open(
                Fields::open(value, &["type", "selector"], refused)?.required("selector")?,
                &["operationId", "scalarOffset"],
                refused,
            )?;
            Reference::ExternalScalar {
                operation: token(selector.required("operationId")?)?,
                offset: u32::from(selector.u16("scalarOffset")?),
            }
        }
        _ => return Err(refused(&format!("unknown reference type `{tag}`"))),
    })
}

fn produced(text: &str) -> Result<Produced, StorageError> {
    Ok(match text {
        "container" => Produced::Container,
        "scalar" => Produced::Scalar,
        "position" => Produced::Position,
        "node" => Produced::Node,
        "element" => Produced::Element,
        "operation" => Produced::Operation,
        _ => return Err(refused("unknown slot output")),
    })
}

fn run(value: Json) -> Result<Run, StorageError> {
    let mut fields = Fields::open(value, &["ref", "count"], refused)?;
    Ok(Run {
        r#ref: reference(fields.required("ref")?)?,
        count: fields.u32("count")?,
    })
}

fn affinity(value: Json) -> Result<Affinity, StorageError> {
    let mut fields = Fields::open(value, &["start", "end"], refused)?;
    let mut boundary = |name| match fields.string(name)?.as_str() {
        "fixed" => Ok(Boundary::Fixed),
        "expand" => Ok(Boundary::Expand),
        _ => Err(refused(&format!("{name}: expected `fixed` or `expand`"))),
    };
    Ok(Affinity {
        start: boundary("start")?,
        end: boundary("end")?,
    })
}

fn item(value: Json) -> Result<Item, StorageError> {
    let tag = Fields::tag(&value).to_owned();
    let named = match tag.as_str() {
        "null" => &["type"][..],
        "boolean" | "string" | "integer" => &["type", "value"][..],
        "float" => &["type", "bits"][..],
        "bytes" => &["type", "base64"][..],
        "container" => &["type", "kind", "ref"][..],
        "array" => &["type", "items"][..],
        "object" => &["type", "entries"][..],
        _ => return Err(refused(&format!("unknown value type `{tag}`"))),
    };
    let mut fields = Fields::open(value, named, refused)?;
    Ok(match tag.as_str() {
        "null" => Item::Null,
        "boolean" => Item::Boolean {
            value: fields.boolean("value")?,
        },
        "string" => Item::String {
            value: fields.string("value")?,
        },
        "integer" => Item::Integer {
            value: fields
                .string("value")?
                .parse()
                .map_err(|_| refused("integer: expected a 64-bit integer"))?,
        },
        "float" => Item::Float {
            value: u64::from_str_radix(&fields.string("bits")?, 16)
                .map(f64::from_bits)
                .map_err(|_| refused("float: expected hex bits"))?,
        },
        "bytes" => Item::Bytes {
            value: base64::engine::general_purpose::STANDARD
                .decode(fields.string("base64")?)
                .map_err(|_| refused("bytes: expected base64"))?,
        },
        "container" => Item::Container {
            kind: kind(&fields.string("kind")?)?,
            r#ref: reference(fields.required("ref")?)?,
        },
        "array" => Item::Array {
            items: fields
                .array("items")?
                .into_iter()
                .map(item)
                .collect::<Result<_, _>>()?,
        },
        _ => Item::Object {
            entries: fields
                .array("entries")?
                .into_iter()
                .map(|entry| {
                    let mut entry = Fields::open(entry, &["key", "value"], refused)?;
                    Ok(Entry {
                        key: entry.string("key")?,
                        value: item(entry.required("value")?)?,
                    })
                })
                .collect::<Result<_, StorageError>>()?,
        },
    })
}

fn projection(value: Json) -> Result<Projection, StorageError> {
    let tag = Fields::tag(&value).to_owned();
    let named = match tag.as_str() {
        "null" => &["type"][..],
        "boolean" | "string" | "integer" => &["type", "value"][..],
        "float" => &["type", "bits"][..],
        "bytes" => &["type", "base64"][..],
        "external" => &["type", "token"][..],
        "slot" => &["type", "slot", "output", "scalarOffset"][..],
        "array" => &["type", "items"][..],
        "object" => &["type", "entries"][..],
        _ => return Err(refused(&format!("unknown projection type `{tag}`"))),
    };
    let mut fields = Fields::open(value, named, refused)?;
    Ok(match tag.as_str() {
        "null" => Projection::Null,
        "boolean" => Projection::Boolean {
            value: fields.boolean("value")?,
        },
        "string" => Projection::String {
            value: fields.string("value")?,
        },
        "integer" => Projection::Integer {
            value: fields.string("value")?,
        },
        "float" => Projection::Float {
            bits: fields.string("bits")?,
        },
        "bytes" => Projection::Bytes {
            base64: fields.string("base64")?,
        },
        "external" => Projection::External {
            token: fields.token("token")?,
        },
        "slot" => Projection::Slot {
            slot: fields.u32("slot")?,
            output: produced(&fields.string("output")?)?,
            offset: fields.optional_u16("scalarOffset")?,
        },
        "array" => Projection::Array {
            items: fields
                .array("items")?
                .into_iter()
                .map(projection)
                .collect::<Result<_, _>>()?,
        },
        _ => Projection::Object {
            entries: fields
                .array("entries")?
                .into_iter()
                .map(|entry| {
                    let mut entry = Fields::open(entry, &["key", "value"], refused)?;
                    Ok((entry.string("key")?, projection(entry.required("value")?)?))
                })
                .collect::<Result<_, StorageError>>()?,
        },
    })
}

fn project(slots: &[MergeAuthorSlot], projection: Projection) -> Result<Json, StorageError> {
    let token = |token: &MergeToken| {
        serde_json::to_value(token).map_err(|error| refused(&error.to_string()))
    };
    Ok(match projection {
        Projection::Null => Json::Null,
        Projection::Boolean { value } => serde_json::json!({"type": "boolean", "value": value}),
        Projection::String { value } => serde_json::json!({"type": "string", "value": value}),
        Projection::Integer { value } => serde_json::json!({"type": "integer", "value": value}),
        Projection::Float { bits } => serde_json::json!({"type": "float", "bits": bits}),
        Projection::Bytes { base64 } => serde_json::json!({"type": "bytes", "base64": base64}),
        Projection::External { token: external } => token(&external)?,
        Projection::Slot {
            slot,
            output,
            offset,
        } => match (MergeFieldDraft::slot(slots, slot)?, output) {
            (MergeAuthorSlot::Container(value), Produced::Container) => token(&value.id)?,
            (MergeAuthorSlot::Operation(value), Produced::Operation) => token(value)?,
            (MergeAuthorSlot::Text(value), Produced::Operation) => token(&value.operation_id)?,
            (MergeAuthorSlot::Text(value), Produced::Scalar) => {
                let scalar = value
                    .scalars
                    .get(usize::from(offset.ok_or_else(|| {
                        refused("scalar projection needs an offset")
                    })?))
                    .ok_or_else(|| refused("scalar projection offset is unknown"))?;
                serde_json::to_value(scalar).map_err(|error| refused(&error.to_string()))?
            }
            (MergeAuthorSlot::Placement(value), Produced::Element | Produced::Node) => {
                token(&value.id)?
            }
            (MergeAuthorSlot::Placement(value), Produced::Position) => token(&value.position_id)?,
            _ => return Err(refused("projection output does not match its slot")),
        },
        Projection::Array { items } => Json::Array(
            items
                .into_iter()
                .map(|item| project(slots, item))
                .collect::<Result<_, _>>()?,
        ),
        Projection::Object { entries } => Json::Object(
            entries
                .into_iter()
                .map(|(key, value)| Ok((key, project(slots, value)?)))
                .collect::<Result<_, StorageError>>()?,
        ),
    })
}
