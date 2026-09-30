use std::collections::HashMap;

use merge::checkpoint::CausalScope;
use merge::protocol::{CanonicalValue, ContainerKind, ObjectEntry, TextMarkAffinity};
use merge::token::{
    GroupTokenValue, IdentityKind, IdentityTokenValue, PositionAffinity, PositionContainer,
    PositionKind, PositionTokenValue,
};
use serde::{Deserialize, Serialize};

use super::{MergeObjectEntry, MergeValue};
use crate::store::MergeGroupDraft;
use crate::{MergeFieldKind, StorageError};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MergeToken {
    #[serde(with = "token_bytes")]
    pub bytes: Vec<u8>,
    pub key: String,
}

/// Identity bytes on the wire as base64 text: a page of a document names thousands of
/// identities, and an array of numbers costs three characters a byte and a number parse each.
/// A request may still spell them as an array.
pub(crate) mod token_bytes {
    use base64::Engine as _;
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Spelling {
            Text(String),
            Bytes(Vec<u8>),
        }
        match Spelling::deserialize(deserializer)? {
            Spelling::Text(text) => base64::engine::general_purpose::STANDARD
                .decode(text)
                .map_err(serde::de::Error::custom),
            Spelling::Bytes(bytes) => Ok(bytes),
        }
    }
}

impl MergeToken {
    /// The identity of `kind` this token names at `scope`.
    pub(crate) fn identity(
        &self,
        scope: CausalScope,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, String> {
        if IdentityTokenValue::key(&self.bytes) != self.key {
            return Err("unknownIdentity".to_owned());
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

    /// The group this token names at `scope`. A key that does not seal its bytes names a group
    /// this scope never issued.
    pub(crate) fn group(&self, scope: CausalScope) -> Result<GroupTokenValue, String> {
        if GroupTokenValue::key(&self.bytes) != self.key {
            return Err("unknownGroup".to_owned());
        }
        let value = GroupTokenValue::decode(&self.bytes)?;
        if value.field_lineage_key != scope.lineage_key {
            return Err("scopeMismatch".to_owned());
        }
        if value.epoch != scope.epoch {
            return Err("staleEpoch".to_owned());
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

const AUTHOR_PLAN_MAX_BYTES: usize = 262_144;
const AUTHOR_PLAN_MAX_COMMANDS: usize = 256;
/// The scalars one insert may write, and so the furthest a run into it may reach.
const MAX_RUN_SCALARS: usize = 32_768;

#[derive(Debug)]
pub struct MergeAuthorPlan {
    commands: Vec<MergeAuthorCommand>,
    result: MergeAuthorProjection,
    /// A visibility plan's one assignment, `{ target, visible }`: read from the JSON value the
    /// commands' values already parse as, since a derived struct here costs the shipped binary a
    /// deserializer of its own.
    visibility: Option<serde_json::Value>,
}

/// A resolving assignment's basis, checked against the field before the group is authored.
pub(crate) struct MergeAuthorBasis {
    pub(crate) address: super::read::MergeReadContainer,
    pub(crate) kind: ContainerKind,
    pub(crate) slot: super::read::BasisSlot,
    pub(crate) basis: String,
}

impl MergeAuthorPlan {
    /// Every basis the plan's assignments name. A basis observes an existing slot, so one naming
    /// a container this plan creates, or a scalar it inserts, is refused.
    pub(crate) fn bases(&self, root: ContainerKind) -> Result<Vec<MergeAuthorBasis>, StorageError> {
        use super::read::BasisSlot;
        self.commands
            .iter()
            .filter_map(|command| match command {
                MergeAuthorCommand::CellAssign {
                    target,
                    basis: Some(basis),
                    ..
                } => Some(Ok((target, ContainerKind::Cell, BasisSlot::Cell, basis))),
                MergeAuthorCommand::MapAssign {
                    target,
                    key,
                    basis: Some(basis),
                    ..
                } => Some(Ok((
                    target,
                    ContainerKind::Map,
                    BasisSlot::Key(key.clone()),
                    basis,
                ))),
                MergeAuthorCommand::TextMarkAssign {
                    target,
                    scalars,
                    key,
                    basis: Some(basis),
                    ..
                } => Some(Self::observed(scalars).map(|scalars| {
                    (
                        target,
                        ContainerKind::Text,
                        BasisSlot::Marks {
                            key: key.clone(),
                            scalars,
                        },
                        basis,
                    )
                })),
                _ => None,
            })
            .map(|observed| {
                let (target, kind, slot, basis) = observed?;
                let address = match target {
                    MergeAuthorTarget::Root if kind == root => {
                        super::read::MergeReadContainer::Root { kind }
                    }
                    MergeAuthorTarget::External { token } => {
                        super::read::MergeReadContainer::Dynamic {
                            id: token.clone(),
                            kind,
                        }
                    }
                    MergeAuthorTarget::Root | MergeAuthorTarget::Slot { .. } => {
                        return Err(author_error(
                            "a basis observes an existing cell, map key, or mark",
                        ))
                    }
                };
                Ok(MergeAuthorBasis {
                    address,
                    kind,
                    slot,
                    basis: basis.clone(),
                })
            })
            .collect()
    }

    /// Every scalar a mark's runs name, each an existing one: a basis read no scalar this plan
    /// inserts.
    fn observed(runs: &[MergeAuthorScalarRun]) -> Result<Vec<MergeScalarSelector>, StorageError> {
        let leaves = || author_error("scalar run leaves its insert");
        let mut scalars = Vec::new();
        for run in runs {
            let MergeAuthorReference::ExternalScalar { selector } = &run.reference else {
                return Err(author_error(
                    "a basis observes existing scalars, never ones this plan inserts",
                ));
            };
            let end = usize::from(selector.scalar_offset)
                .checked_add(usize::try_from(run.count).map_err(|_| leaves())?)
                .filter(|end| run.count > 0 && *end <= MAX_RUN_SCALARS)
                .ok_or_else(leaves)?;
            scalars.extend(
                (selector.scalar_offset..)
                    .take(end - usize::from(selector.scalar_offset))
                    .map(|offset| MergeScalarSelector {
                        operation_id: selector.operation_id.clone(),
                        scalar_offset: offset,
                    }),
            );
        }
        Ok(scalars)
    }

    /// The group a visibility plan names at `scope` and whether it renders; `None` for any other
    /// plan. A visibility assignment is a group of its own.
    pub(crate) fn visibility(
        &self,
        scope: CausalScope,
    ) -> Result<Option<(merge::GroupId, bool)>, StorageError> {
        let Some(visibility) = &self.visibility else {
            return Ok(None);
        };
        if !self.commands.is_empty() {
            return Err(author_error("a visibility edit is a group of its own"));
        }
        let malformed = || author_error("a visibility edit names a group token and a boolean");
        let target = &visibility["target"];
        let (Some(key), Some(visible)) = (target["key"].as_str(), visibility["visible"].as_bool())
        else {
            return Err(malformed());
        };
        // Spelled as `token_bytes` reads identity bytes: base64 text, or an array of bytes.
        let bytes = match &target["bytes"] {
            serde_json::Value::String(text) => {
                base64::Engine::decode(&base64::engine::general_purpose::STANDARD, text)
                    .map_err(|_| malformed())?
            }
            serde_json::Value::Array(items) => items
                .iter()
                .map(|item| item.as_u64().and_then(|byte| u8::try_from(byte).ok()))
                .collect::<Option<Vec<u8>>>()
                .ok_or_else(malformed)?,
            _ => return Err(malformed()),
        };
        let token = MergeToken {
            bytes,
            key: key.to_owned(),
        };
        let group = token
            .group(scope)
            .map_err(author_error)?
            .group_id()
            .map_err(author_error)?;
        Ok(Some((group, visible)))
    }

    pub fn from_json(json: &str) -> Result<Self, StorageError> {
        if json.len() > AUTHOR_PLAN_MAX_BYTES {
            return Err(author_error("plan exceeds its byte limit"));
        }
        let value = serde_json::from_str::<serde_json::Value>(json)
            .map_err(|error| author_error(format!("invalid author plan: {error}")))?;
        let serde_json::Value::Object(map) = value else {
            return Err(author_error("invalid author plan: not an object"));
        };
        let mut fields = Fields::open(map, &["commands", "result", "visibility"])?;
        let commands: Vec<serde_json::Value> = fields.take("commands")?;
        let plan = Self {
            commands: commands
                .into_iter()
                .map(MergeAuthorCommand::decode)
                .collect::<Result<_, _>>()?,
            result: fields.take("result")?,
            visibility: fields.maybe("visibility")?,
        };
        if plan.commands.len() > AUTHOR_PLAN_MAX_COMMANDS {
            return Err(author_error("plan exceeds its command limit"));
        }
        Ok(plan)
    }
}

impl MergeAuthorCommand {
    /// A command as the plan's JSON spells it, `type` naming the variant; a field the variant does
    /// not name refuses.
    fn decode(value: serde_json::Value) -> Result<Self, StorageError> {
        let serde_json::Value::Object(map) = value else {
            return Err(author_error(
                "invalid author plan: a command is not an object",
            ));
        };
        let kind = map
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let command = if kind.ends_with("Require") {
            Self::requirements(&kind, map)?
        } else if kind.starts_with("text") {
            Self::texts(&kind, map)?
        } else if kind.starts_with("sequence") || kind.starts_with("tree") {
            Self::orders(&kind, map)?
        } else {
            Self::values(&kind, map)?
        };
        command.ok_or_else(|| {
            author_error(format!(
                "invalid author plan: unknown command type `{kind}`"
            ))
        })
    }

    /// A command writing a container, cell, count, set or map.
    #[inline(never)]
    fn values(
        kind: &str,
        map: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Option<Self>, StorageError> {
        Ok(Some(match kind {
            "containerCreate" => {
                let mut fields = Fields::open(map, &["type", "slot", "kind"])?;
                Self::ContainerCreate {
                    slot: fields.take("slot")?,
                    kind: fields.take("kind")?,
                }
            }
            "cellAssign" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "value", "basis"])?;
                Self::CellAssign {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    value: MergeAuthorPlanValue::decode(fields.take("value")?)?,
                    basis: fields.maybe("basis")?,
                }
            }
            "countAdd" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "delta"])?;
                Self::CountAdd {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    delta: fields.take("delta")?,
                }
            }
            "setAdd" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "value"])?;
                Self::SetAdd {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    value: MergeAuthorPlanValue::decode(fields.take("value")?)?,
                }
            }
            "setRetract" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "value"])?;
                Self::SetRetract {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    value: MergeAuthorPlanValue::decode(fields.take("value")?)?,
                }
            }
            "mapAssign" => {
                let mut fields =
                    Fields::open(map, &["type", "slot", "target", "key", "value", "basis"])?;
                Self::MapAssign {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    key: fields.take("key")?,
                    value: MergeAuthorPlanValue::decode(fields.take("value")?)?,
                    basis: fields.maybe("basis")?,
                }
            }
            "mapRetract" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "key"])?;
                Self::MapRetract {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    key: fields.take("key")?,
                }
            }
            _ => return Ok(None),
        }))
    }

    /// A command requiring what a container holds.
    #[inline(never)]
    fn requirements(
        kind: &str,
        map: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Option<Self>, StorageError> {
        Ok(Some(match kind {
            "cellRequire" => {
                let mut fields =
                    Fields::open(map, &["type", "slot", "target", "holds", "evidence"])?;
                Self::CellRequire {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    holds: fields.take("holds")?,
                    evidence: fields.maybe("evidence")?,
                }
            }
            "mapRequire" => {
                let mut fields =
                    Fields::open(map, &["type", "slot", "target", "key", "holds", "evidence"])?;
                Self::MapRequire {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    key: fields.take("key")?,
                    holds: fields.take("holds")?,
                    evidence: fields.maybe("evidence")?,
                }
            }
            "setRequire" => {
                let mut fields = Fields::open(
                    map,
                    &["type", "slot", "target", "value", "holds", "evidence"],
                )?;
                Self::SetRequire {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    value: MergeAuthorPlanValue::decode(fields.take("value")?)?,
                    holds: fields.take("holds")?,
                    evidence: fields.maybe("evidence")?,
                }
            }
            "treeRequire" => {
                let mut fields = Fields::open(
                    map,
                    &["type", "slot", "target", "node", "holds", "evidence"],
                )?;
                Self::TreeRequire {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    node: fields.take("node")?,
                    holds: fields.take("holds")?,
                    evidence: fields.maybe("evidence")?,
                }
            }
            "sequenceRequire" => {
                let mut fields = Fields::open(
                    map,
                    &["type", "slot", "target", "element", "holds", "evidence"],
                )?;
                Self::SequenceRequire {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    element: fields.take("element")?,
                    holds: fields.take("holds")?,
                    evidence: fields.maybe("evidence")?,
                }
            }
            "sequenceRangeRequire" => {
                let mut fields = Fields::open(
                    map,
                    &["type", "slot", "target", "from", "to", "holds", "members"],
                )?;
                Self::SequenceRangeRequire {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    from: fields.take("from")?,
                    to: fields.take("to")?,
                    holds: fields.take("holds")?,
                    members: fields.take("members")?,
                }
            }
            "textRangeRequire" => {
                let mut fields = Fields::open(
                    map,
                    &["type", "slot", "target", "from", "to", "holds", "members"],
                )?;
                Self::TextRangeRequire {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    from: fields.take("from")?,
                    to: fields.take("to")?,
                    holds: fields.take("holds")?,
                    members: fields.take("members")?,
                }
            }
            _ => return Ok(None),
        }))
    }

    /// A command placing or retracting in a sequence or tree.
    #[inline(never)]
    fn orders(
        kind: &str,
        map: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Option<Self>, StorageError> {
        Ok(Some(match kind {
            "sequenceInsert" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "anchor", "value"])?;
                Self::SequenceInsert {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    anchor: fields.take("anchor")?,
                    value: MergeAuthorPlanValue::decode(fields.take("value")?)?,
                }
            }
            "sequenceMove" => {
                let mut fields =
                    Fields::open(map, &["type", "slot", "target", "element", "anchor"])?;
                Self::SequenceMove {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    element: fields.take("element")?,
                    anchor: fields.take("anchor")?,
                }
            }
            "sequenceRetract" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "element"])?;
                Self::SequenceRetract {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    element: fields.take("element")?,
                }
            }
            "treeInsert" => {
                let mut fields = Fields::open(
                    map,
                    &["type", "slot", "target", "parent", "anchor", "value"],
                )?;
                Self::TreeInsert {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    parent: fields.maybe("parent")?,
                    anchor: fields.take("anchor")?,
                    value: MergeAuthorPlanValue::decode(fields.take("value")?)?,
                }
            }
            "treeMove" => {
                let mut fields =
                    Fields::open(map, &["type", "slot", "target", "node", "parent", "anchor"])?;
                Self::TreeMove {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    node: fields.take("node")?,
                    parent: fields.maybe("parent")?,
                    anchor: fields.take("anchor")?,
                }
            }
            "treeRetract" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "node"])?;
                Self::TreeRetract {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    node: fields.take("node")?,
                }
            }
            _ => return Ok(None),
        }))
    }

    /// A command inserting, marking or retracting in a text.
    #[inline(never)]
    fn texts(
        kind: &str,
        map: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Option<Self>, StorageError> {
        Ok(Some(match kind {
            "textInsert" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "anchor", "text"])?;
                Self::TextInsert {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    anchor: fields.take("anchor")?,
                    text: fields.take("text")?,
                }
            }
            "textMarkAssign" => {
                let mut fields = Fields::open(
                    map,
                    &[
                        "type", "slot", "target", "scalars", "key", "value", "affinity", "basis",
                    ],
                )?;
                Self::TextMarkAssign {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    scalars: fields.take("scalars")?,
                    key: fields.take("key")?,
                    value: MergeAuthorPlanValue::decode(fields.take("value")?)?,
                    affinity: fields.take("affinity")?,
                    basis: fields.maybe("basis")?,
                }
            }
            "textRetract" => {
                let mut fields = Fields::open(map, &["type", "slot", "target", "scalars"])?;
                Self::TextRetract {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    scalars: fields.take("scalars")?,
                }
            }
            "textMarkRetract" => {
                let mut fields = Fields::open(
                    map,
                    &["type", "slot", "target", "scalars", "key", "affinity"],
                )?;
                Self::TextMarkRetract {
                    slot: fields.take("slot")?,
                    target: fields.take("target")?,
                    scalars: fields.take("scalars")?,
                    key: fields.take("key")?,
                    affinity: fields.take("affinity")?,
                }
            }
            _ => return Ok(None),
        }))
    }
}

impl MergeAuthorPlanValue {
    /// A plan value as its JSON spells it, `type` naming the variant.
    fn decode(value: serde_json::Value) -> Result<Self, StorageError> {
        let serde_json::Value::Object(map) = value else {
            return Err(author_error(
                "invalid author plan: a value is not an object",
            ));
        };
        let kind = map
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let named = match kind.as_str() {
            "null" => &["type"][..],
            "boolean" | "string" | "integer" => &["type", "value"][..],
            "float" => &["type", "bits"][..],
            "bytes" => &["type", "base64"][..],
            "container" => &["type", "kind", "ref"][..],
            "array" => &["type", "items"][..],
            "object" => &["type", "entries"][..],
            _ => {
                return Err(author_error(format!(
                    "invalid author plan: unknown value type `{kind}`"
                )))
            }
        };
        let mut fields = Fields::open(map, named)?;
        Ok(match kind.as_str() {
            "null" => Self::Null,
            "boolean" => Self::Boolean {
                value: fields.take("value")?,
            },
            "string" => Self::String {
                value: fields.take("value")?,
            },
            "integer" => Self::Integer {
                value: fields.take("value")?,
            },
            "float" => Self::Float {
                bits: fields.take("bits")?,
            },
            "bytes" => Self::Bytes {
                base64: fields.take("base64")?,
            },
            "container" => Self::Container {
                kind: fields.take("kind")?,
                reference: fields.take("ref")?,
            },
            "array" => Self::Array {
                items: fields
                    .take::<Vec<serde_json::Value>>("items")?
                    .into_iter()
                    .map(Self::decode)
                    .collect::<Result<_, _>>()?,
            },
            _ => {
                let mut entries = Vec::new();
                for entry in fields.take::<Vec<serde_json::Value>>("entries")? {
                    let serde_json::Value::Object(entry) = entry else {
                        return Err(author_error(
                            "invalid author plan: an entry is not an object",
                        ));
                    };
                    let mut entry = Fields::open(entry, &["key", "value"])?;
                    entries.push(MergeAuthorPlanObjectEntry {
                        key: entry.take("key")?,
                        value: Self::decode(entry.take("value")?)?,
                    });
                }
                Self::Object { entries }
            }
        })
    }
}

/// A JSON object's fields, taken one by one; it names no field outside the ones allowed.
struct Fields(serde_json::Map<String, serde_json::Value>);

impl Fields {
    fn open(
        map: serde_json::Map<String, serde_json::Value>,
        allowed: &[&str],
    ) -> Result<Self, StorageError> {
        if let Some(unknown) = map.keys().find(|key| !allowed.contains(&key.as_str())) {
            return Err(author_error(format!(
                "invalid author plan: unknown field `{unknown}`"
            )));
        }
        Ok(Self(map))
    }

    /// The field `name`, `None` when it is absent or null.
    fn maybe<T: for<'de> Deserialize<'de>>(
        &mut self,
        name: &str,
    ) -> Result<Option<T>, StorageError> {
        match self.0.remove(name) {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(value) => serde_json::from_value(value)
                .map(Some)
                .map_err(|error| author_error(format!("invalid author plan: {name}: {error}"))),
        }
    }

    fn take<T: for<'de> Deserialize<'de>>(&mut self, name: &str) -> Result<T, StorageError> {
        self.maybe(name)?
            .ok_or_else(|| author_error(format!("invalid author plan: missing field `{name}`")))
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
        basis: Option<String>,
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
        basis: Option<String>,
    },
    MapRetract {
        slot: u32,
        target: MergeAuthorTarget,
        key: String,
    },
    CellRequire {
        slot: u32,
        target: MergeAuthorTarget,
        holds: MergeAuthorHolds,
        evidence: Option<MergeToken>,
    },
    MapRequire {
        slot: u32,
        target: MergeAuthorTarget,
        key: String,
        holds: MergeAuthorHolds,
        evidence: Option<MergeToken>,
    },
    SetRequire {
        slot: u32,
        target: MergeAuthorTarget,
        value: MergeAuthorPlanValue,
        holds: MergeAuthorHolds,
        evidence: Option<MergeToken>,
    },
    TreeRequire {
        slot: u32,
        target: MergeAuthorTarget,
        node: MergeToken,
        holds: MergeAuthorHolds,
        evidence: Option<MergeToken>,
    },
    SequenceRequire {
        slot: u32,
        target: MergeAuthorTarget,
        element: MergeToken,
        holds: MergeAuthorHolds,
        evidence: Option<MergeToken>,
    },
    SequenceRangeRequire {
        slot: u32,
        target: MergeAuthorTarget,
        from: MergeToken,
        to: MergeToken,
        holds: MergeAuthorRangeHolds,
        members: Vec<MergeToken>,
    },
    TextRangeRequire {
        slot: u32,
        target: MergeAuthorTarget,
        from: MergeToken,
        to: MergeToken,
        holds: MergeAuthorRangeHolds,
        members: Vec<MergeScalarSelector>,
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
        basis: Option<String>,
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum MergeAuthorHolds {
    Operation,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum MergeAuthorRangeHolds {
    Members,
}

/// `count` scalars from one insert, starting at the scalar `reference` names.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MergeAuthorScalarRun {
    #[serde(rename = "ref")]
    reference: MergeAuthorReference,
    count: u32,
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
    /// A requirement names nothing a later command or the result can refer to.
    Requirement,
}

pub struct MergeAuthorExecution {
    pub group_id: MergeToken,
    pub result: serde_json::Value,
    pub update: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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

    pub(crate) fn cell_require(
        &mut self,
        container: Option<&MergeToken>,
        evidence: Option<&MergeToken>,
    ) -> Result<(), StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let evidence = evidence.map(|token| self.operation_id(token)).transpose()?;
        Ok(self
            .inner
            .author
            .cell_require(container.as_ref(), evidence.as_ref())?)
    }

    pub(crate) fn map_require(
        &mut self,
        container: Option<&MergeToken>,
        key: String,
        evidence: Option<&MergeToken>,
    ) -> Result<(), StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let evidence = evidence.map(|token| self.operation_id(token)).transpose()?;
        Ok(self
            .inner
            .author
            .map_require(container.as_ref(), key, evidence.as_ref())?)
    }

    pub(crate) fn set_require(
        &mut self,
        container: Option<&MergeToken>,
        value: MergeValue,
        evidence: Option<&MergeToken>,
    ) -> Result<(), StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let value = self.value(value)?;
        let evidence = evidence.map(|token| self.operation_id(token)).transpose()?;
        Ok(self
            .inner
            .author
            .set_require(container.as_ref(), value, evidence.as_ref())?)
    }

    pub(crate) fn tree_require(
        &mut self,
        container: Option<&MergeToken>,
        node: &MergeToken,
        evidence: Option<&MergeToken>,
    ) -> Result<(), StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let node = self.node_id(node)?;
        let evidence = evidence.map(|token| self.position_id(token)).transpose()?;
        Ok(self
            .inner
            .author
            .tree_require(container.as_ref(), &node, evidence.as_ref())?)
    }

    pub(crate) fn sequence_require(
        &mut self,
        container: Option<&MergeToken>,
        element: &MergeToken,
        evidence: Option<&MergeToken>,
    ) -> Result<(), StorageError> {
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        let element = self.element_id(element)?;
        let evidence = evidence.map(|token| self.position_id(token)).transpose()?;
        Ok(self
            .inner
            .author
            .sequence_require(container.as_ref(), &element, evidence.as_ref())?)
    }

    pub(crate) fn sequence_range_require(
        &mut self,
        container: Option<&MergeToken>,
        (from, to): (&MergeToken, &MergeToken),
        members: &[MergeToken],
    ) -> Result<(), StorageError> {
        let from = self.boundary(container, from, PositionKind::Sequence)?;
        let to = self.boundary(container, to, PositionKind::Sequence)?;
        let members = members
            .iter()
            .map(|token| self.position_id(token))
            .collect::<Result<Vec<_>, _>>()?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        Ok(self
            .inner
            .author
            .sequence_range_require(container.as_ref(), from, to, &members)?)
    }

    pub(crate) fn text_range_require(
        &mut self,
        container: Option<&MergeToken>,
        (from, to): (&MergeToken, &MergeToken),
        members: &[MergeScalarSelector],
    ) -> Result<(), StorageError> {
        let from = self.boundary(container, from, PositionKind::Text)?;
        let to = self.boundary(container, to, PositionKind::Text)?;
        let members = members
            .iter()
            .map(|selector| self.scalar(selector))
            .collect::<Result<Vec<_>, _>>()?;
        let container = container
            .map(|token| self.container_id(token))
            .transpose()?;
        Ok(self
            .inner
            .author
            .text_range_require(container.as_ref(), from, to, &members)?)
    }

    /// A captured position of `container`, checked for this field, epoch, container, and kind.
    fn boundary(
        &self,
        container: Option<&MergeToken>,
        token: &MergeToken,
        kind: PositionKind,
    ) -> Result<merge::Boundary, StorageError> {
        let value = token
            .position(self.scope, &self.position_container(container)?, kind)
            .map_err(author_error)?;
        Ok(merge::Boundary {
            affinity: value.affinity,
            anchor: value.anchor,
        })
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
            .encode_token(self.scope.lineage_key, self.scope.epoch)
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
                basis: _,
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
                basis: _,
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
            MergeAuthorCommand::CellRequire {
                slot,
                target,
                holds: MergeAuthorHolds::Operation,
                evidence,
            } => {
                let target = Self::target(slots, &target)?;
                self.cell_require(target.as_ref(), evidence.as_ref())?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Requirement)
            }
            MergeAuthorCommand::MapRequire {
                slot,
                target,
                key,
                holds: MergeAuthorHolds::Operation,
                evidence,
            } => {
                let target = Self::target(slots, &target)?;
                self.map_require(target.as_ref(), key, evidence.as_ref())?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Requirement)
            }
            MergeAuthorCommand::SetRequire {
                slot,
                target,
                value,
                holds: MergeAuthorHolds::Operation,
                evidence,
            } => {
                let target = Self::target(slots, &target)?;
                let value = Self::plan_value(slots, value)?;
                self.set_require(target.as_ref(), value, evidence.as_ref())?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Requirement)
            }
            MergeAuthorCommand::TreeRequire {
                slot,
                target,
                node,
                holds: MergeAuthorHolds::Operation,
                evidence,
            } => {
                let target = Self::target(slots, &target)?;
                self.tree_require(target.as_ref(), &node, evidence.as_ref())?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Requirement)
            }
            MergeAuthorCommand::SequenceRequire {
                slot,
                target,
                element,
                holds: MergeAuthorHolds::Operation,
                evidence,
            } => {
                let target = Self::target(slots, &target)?;
                self.sequence_require(target.as_ref(), &element, evidence.as_ref())?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Requirement)
            }
            MergeAuthorCommand::SequenceRangeRequire {
                slot,
                target,
                from,
                to,
                holds: MergeAuthorRangeHolds::Members,
                members,
            } => {
                let target = Self::target(slots, &target)?;
                self.sequence_range_require(target.as_ref(), (&from, &to), &members)?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Requirement)
            }
            MergeAuthorCommand::TextRangeRequire {
                slot,
                target,
                from,
                to,
                holds: MergeAuthorRangeHolds::Members,
                members,
            } => {
                let target = Self::target(slots, &target)?;
                self.text_range_require(target.as_ref(), (&from, &to), &members)?;
                Self::insert_slot(slots, slot, MergeAuthorSlot::Requirement)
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
                basis: _,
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

    fn operation_id(&self, token: &MergeToken) -> Result<merge::OperationId, StorageError> {
        self.checked_identity(token, IdentityKind::Operation)?
            .operation_id()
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
    StorageError::InvalidArgument(format!("merge field authoring refused: {error}"))
}
