use super::{MergeField, MergeScalarSelector, MergeToken, ScopedCursor};
use crate::{MergeFieldKind, StorageError};
use merge::{
    checkpoint::CausalScope,
    engine::{ContainerActivity, Engine},
    protocol::{CanonicalValue, ContainerKind},
    token::{
        decode_identity_token, decode_position_token, encode_container_id_token,
        encode_element_id_token, encode_node_id_token, encode_operation_id_token,
        encode_position_id_token, encode_position_token, identity_token_key, position_token_key,
        scalar_identity_bytes, scalar_identity_key, validate_position_token_scope, IdentityKind,
        PositionAffinity, PositionAnchor, PositionContainer, PositionKind, PositionTokenValue,
    },
    ContainerId, ElementId, NodeId, OperationId, PositionId, ScalarId,
};
use serde::{Deserialize, Serialize};

const MAX_PAGE_ITEMS: usize = 64;
const MAX_PAGE_BYTES: usize = 262_144;
const MAX_VALUE_BYTES: usize = 196_608;
const MAX_CURSOR_BYTES: usize = 256;
const CURSOR_DOMAIN: &[u8] = b"convex-embedded/merge/materialized-read-cursor\0";

#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum MergeReadContainer {
    Root { kind: ContainerKind },
    Dynamic { id: MergeToken, kind: ContainerKind },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum MergeReadValue {
    Null,
    Boolean { value: bool },
    String { value: String },
    Integer { value: String },
    Float { bits: String },
    Bytes { base64: String },
    Container { id: MergeToken, kind: ContainerKind },
    Array { items: Vec<Self> },
    Object { entries: Vec<MergeReadObjectEntry> },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct MergeReadObjectEntry {
    pub key: String,
    pub value: MergeReadValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadMapEntry {
    key: String,
    operation_id: MergeToken,
    value: MergeReadValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadSequenceEntry {
    id: MergeToken,
    position_id: MergeToken,
    value: MergeReadValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadTreeEntry {
    id: MergeToken,
    parent_node_id: Option<MergeToken>,
    position_id: MergeToken,
    value: MergeReadValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadScalarId {
    pub(crate) bytes: Vec<u8>,
    pub(crate) key: String,
    pub(crate) operation_id: MergeToken,
    pub(crate) scalar_offset: u16,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct MergeReadTextScalar {
    id: MergeReadScalarId,
    value: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadTextRun {
    text: String,
    scalar_ids: Vec<MergeReadScalarId>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadTextMark {
    key: String,
    operation_id: MergeToken,
    value: MergeReadValue,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeReadPagination {
    pub num_items: usize,
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadPage<T> {
    pub page: Vec<T>,
    pub is_done: bool,
    pub continue_cursor: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MergeMaterializedReadRequest {
    address: MergeReadAddress,
    method: String,
    args: serde_json::Value,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MergeReadAddress {
    kind: ContainerKind,
    #[serde(rename = "ref")]
    reference: Option<MergeReadReference>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MergeReadReference {
    id: MergeToken,
    kind: ContainerKind,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EmptyArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyArgs {
    key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ValueArgs {
    value: MergeReadValue,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListArgs {
    pagination_opts: MergeReadPagination,
    #[serde(default)]
    position: Option<MergeToken>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityArgs {
    id: MergeToken,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PositionArgs {
    position: MergeToken,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PositionCaptureArgs {
    index: String,
    affinity: String,
    #[serde(default)]
    parent_node_id: Option<MergeToken>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextIdentityArgs {
    id: MergeReadScalarId,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TreeListArgs {
    parent_node_id: Option<MergeToken>,
    pagination_opts: MergeReadPagination,
    #[serde(default)]
    position: Option<MergeToken>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TextMarkArgs {
    scalar_id: MergeScalarSelector,
    key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TextMarkListArgs {
    scalar_id: MergeScalarSelector,
    pagination_opts: MergeReadPagination,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VisibilityArgs {
    id: MergeToken,
}

enum MergeMaterializedReadOutput {
    Activity(Option<String>),
    Register(Option<(MergeToken, MergeReadValue)>),
    Count(String),
    Present(bool),
    SetPage(MergeReadPage<MergeReadValue>),
    Map(Option<MergeReadMapEntry>),
    MapPage(MergeReadPage<MergeReadMapEntry>),
    Sequence(Option<MergeReadSequenceEntry>),
    SequencePage(MergeReadPage<MergeReadSequenceEntry>),
    Tree(Option<MergeReadTreeEntry>),
    TreePage(MergeReadPage<MergeReadTreeEntry>),
    Text(Option<MergeReadTextScalar>),
    TextPage(MergeReadPage<MergeReadTextRun>),
    TextMark(Option<MergeReadTextMark>),
    TextMarkPage(MergeReadPage<MergeReadTextMark>),
    Visibility(Option<MergeReadVisibility>),
    PositionCapture(MergeToken),
    PositionIndex(String),
    TreePosition(MergeReadTreePosition),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MergeReadTreePosition {
    parent_node_id: Option<MergeToken>,
    index: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MergeReadVisibility {
    id: MergeToken,
    visible: bool,
}

pub struct MergeMaterializedReadResult(String);

impl MergeMaterializedReadRequest {
    pub fn from_json(value: &str) -> Result<Self, StorageError> {
        serde_json::from_str(value)
            .map_err(|error| read_error(format!("invalid read request: {error}")))
    }

    fn into_parts(
        self,
    ) -> Result<(ContainerKind, MergeReadContainer, String, serde_json::Value), StorageError> {
        let kind = self.address.kind;
        let address = match self.address.reference {
            None => MergeReadContainer::Root { kind },
            Some(reference) if reference.kind == kind => MergeReadContainer::Dynamic {
                id: reference.id,
                kind,
            },
            Some(_) => return Err(read_error("container reference kind mismatch")),
        };
        Ok((kind, address, self.method, self.args))
    }
}

impl MergeMaterializedReadResult {
    #[must_use]
    pub fn into_json(self) -> String {
        self.0
    }
}

impl MergeMaterializedReadOutput {
    fn encode(self) -> Result<MergeMaterializedReadResult, StorageError> {
        let json = match self {
            Self::Activity(value) => serde_json::to_string(&value),
            Self::Count(value) | Self::PositionIndex(value) => serde_json::to_string(&value),
            Self::Register(value) => match value {
                None => serde_json::to_string(&Option::<()>::None),
                Some((operation_id, value)) => serde_json::to_string(&serde_json::json!({
                    "operationId": operation_id,
                    "value": value,
                })),
            },
            Self::Present(value) => serde_json::to_string(&value),
            Self::SetPage(value) => serde_json::to_string(&value),
            Self::Map(value) => serde_json::to_string(&value),
            Self::MapPage(value) => serde_json::to_string(&value),
            Self::Sequence(value) => serde_json::to_string(&value),
            Self::SequencePage(value) => serde_json::to_string(&value),
            Self::Tree(value) => serde_json::to_string(&value),
            Self::TreePage(value) => serde_json::to_string(&value),
            Self::Text(value) => serde_json::to_string(&value),
            Self::TextPage(value) => serde_json::to_string(&value),
            Self::TextMark(value) => serde_json::to_string(&value),
            Self::TextMarkPage(value) => serde_json::to_string(&value),
            Self::Visibility(value) => serde_json::to_string(&value),
            Self::PositionCapture(value) => serde_json::to_string(&value),
            Self::TreePosition(value) => serde_json::to_string(&value),
        }
        .map_err(read_error)?;
        Ok(MergeMaterializedReadResult(json))
    }
}

pub(crate) struct MergeMaterializedReader<'a> {
    field: &'a MergeField,
    root_kind: MergeFieldKind,
    scope: CausalScope,
    version: i64,
    cursor_key: [u8; 32],
}

impl<'a> MergeMaterializedReader<'a> {
    pub(crate) fn new(
        field: &'a MergeField,
        root_kind: MergeFieldKind,
        scope: CausalScope,
        version: i64,
        cursor_key: [u8; 32],
    ) -> Self {
        Self {
            field,
            root_kind,
            scope,
            version,
            cursor_key,
        }
    }

    pub(crate) fn execute(
        &self,
        request: MergeMaterializedReadRequest,
    ) -> Result<MergeMaterializedReadResult, StorageError> {
        let (kind, address, method, args) = request.into_parts()?;
        let output = match (kind, method.as_str()) {
            (_, "activity") => {
                decode_args::<EmptyArgs>(args)?;
                let activity = self.activity(&address)?.map(|activity| match activity {
                    ContainerActivity::Active => "active".to_owned(),
                    ContainerActivity::Dormant => "dormant".to_owned(),
                });
                MergeMaterializedReadOutput::Activity(activity)
            }
            (_, "visibility.get") => {
                let args = decode_args::<VisibilityArgs>(args)?;
                MergeMaterializedReadOutput::Visibility(self.group_visibility(&args.id)?)
            }
            (
                kind @ (ContainerKind::Sequence | ContainerKind::Text | ContainerKind::Tree),
                "position.capture",
            ) => MergeMaterializedReadOutput::PositionCapture(
                self.position_capture(&address, args, kind)?,
            ),
            (
                kind @ (ContainerKind::Sequence | ContainerKind::Text | ContainerKind::Tree),
                "position.locate",
            ) => self.position_output(&address, args, kind)?,
            (kind, method) => self.container(kind, &address, method, args)?,
        };
        output.encode()
    }

    fn container(
        &self,
        kind: ContainerKind,
        address: &MergeReadContainer,
        method: &str,
        args: serde_json::Value,
    ) -> Result<MergeMaterializedReadOutput, StorageError> {
        Ok(match (kind, method) {
            (ContainerKind::Register, "get") => {
                decode_args::<EmptyArgs>(args)?;
                MergeMaterializedReadOutput::Register(self.register_get(address)?)
            }
            (ContainerKind::Count, "get") => {
                decode_args::<EmptyArgs>(args)?;
                MergeMaterializedReadOutput::Count(self.count_get(address)?)
            }
            (ContainerKind::Set, "has") => {
                let args = decode_args::<ValueArgs>(args)?;
                let value = self.with_engine(|engine| self.input_value(engine, args.value, 0))?;
                MergeMaterializedReadOutput::Present(self.set_has(address, &value)?)
            }
            (ContainerKind::Set, "list") => {
                let args = decode_list_args(args)?;
                MergeMaterializedReadOutput::SetPage(self.set_list(address, args.pagination_opts)?)
            }
            (ContainerKind::Map, "get") => {
                let args = decode_args::<KeyArgs>(args)?;
                MergeMaterializedReadOutput::Map(self.map_get(address, &args.key)?)
            }
            (ContainerKind::Map, "list") => {
                let args = decode_list_args(args)?;
                MergeMaterializedReadOutput::MapPage(self.map_list(address, args.pagination_opts)?)
            }
            (ContainerKind::Sequence, "get") => {
                let args = decode_args::<IdentityArgs>(args)?;
                MergeMaterializedReadOutput::Sequence(self.sequence_get(address, &args.id)?)
            }
            (ContainerKind::Sequence, "list") => {
                let args = decode_list_args(args)?;
                MergeMaterializedReadOutput::SequencePage(self.sequence_list(
                    address,
                    args.position.as_ref(),
                    args.pagination_opts,
                )?)
            }
            (ContainerKind::Tree, "get") => {
                let args = decode_args::<IdentityArgs>(args)?;
                MergeMaterializedReadOutput::Tree(self.tree_get(address, &args.id)?)
            }
            (ContainerKind::Tree, "list") => {
                let args = decode_args::<TreeListArgs>(args)?;
                MergeMaterializedReadOutput::TreePage(self.tree_list(
                    address,
                    args.parent_node_id.as_ref(),
                    args.position.as_ref(),
                    args.pagination_opts,
                )?)
            }
            (ContainerKind::Text, "get") => {
                let args = decode_args::<TextIdentityArgs>(args)?;
                MergeMaterializedReadOutput::Text(self.text_get(address, &args.id)?)
            }
            (ContainerKind::Text, "list") => {
                let args = decode_list_args(args)?;
                MergeMaterializedReadOutput::TextPage(self.text_list(
                    address,
                    args.position.as_ref(),
                    args.pagination_opts,
                )?)
            }
            (ContainerKind::Text, "mark.get") => {
                let args = decode_args::<TextMarkArgs>(args)?;
                MergeMaterializedReadOutput::TextMark(self.text_mark_get(
                    address,
                    &args.scalar_id,
                    &args.key,
                )?)
            }
            (ContainerKind::Text, "mark.list") => {
                let args = decode_args::<TextMarkListArgs>(args)?;
                MergeMaterializedReadOutput::TextMarkPage(self.text_mark_list(
                    address,
                    &args.scalar_id,
                    args.pagination_opts,
                )?)
            }
            _ => return Err(read_error(format!("unsupported read {kind:?}.{method}"))),
        })
    }

    fn position_output(
        &self,
        address: &MergeReadContainer,
        args: serde_json::Value,
        kind: ContainerKind,
    ) -> Result<MergeMaterializedReadOutput, StorageError> {
        let args = decode_args::<PositionArgs>(args)?;
        let kind = match kind {
            ContainerKind::Sequence => PositionKind::Sequence,
            ContainerKind::Text => PositionKind::Text,
            ContainerKind::Tree => PositionKind::Tree,
            _ => unreachable!(),
        };
        let (parent_node_id, index) = self.position_locate(address, &args.position, kind)?;
        Ok(if kind == PositionKind::Tree {
            MergeMaterializedReadOutput::TreePosition(MergeReadTreePosition {
                parent_node_id,
                index: index.to_string(),
            })
        } else {
            MergeMaterializedReadOutput::PositionIndex(index.to_string())
        })
    }

    pub(crate) fn activity(
        &self,
        address: &MergeReadContainer,
    ) -> Result<Option<ContainerActivity>, StorageError> {
        self.with_engine(|engine| match address {
            MergeReadContainer::Root { kind } => {
                if engine.container_kind("") != Some(*kind) {
                    return Err(read_error("container kind mismatch"));
                }
                Ok(engine.container_activity(""))
            }
            MergeReadContainer::Dynamic { id, kind } => {
                let identity = self.checked_identity(id, IdentityKind::Container)?;
                let container = identity.container_id().map_err(read_error)?;
                let Some(name) = engine.production_container_name(&container) else {
                    return Ok(None);
                };
                if engine.container_kind(name) != Some(*kind) {
                    return Err(read_error("container kind mismatch"));
                }
                Ok(engine.container_activity(name))
            }
        })
    }

    pub(crate) fn register_get(
        &self,
        address: &MergeReadContainer,
    ) -> Result<Option<(MergeToken, MergeReadValue)>, StorageError> {
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Register)?;
            engine
                .materialized_register(container)
                .ok_or_else(|| read_error("register is not active"))?
                .map(|entry| {
                    let value = self.value(engine, entry.value)?;
                    if 25 + value.binding_bytes()?.len() > MAX_PAGE_BYTES {
                        return Err(read_error("materialized result exceeds its byte bound"));
                    }
                    Ok((
                        self.operation_token(&required(
                            entry.production_operation_id,
                            &entry.operation_id,
                        )?)?,
                        value,
                    ))
                })
                .transpose()
        })
    }

    pub(crate) fn count_get(&self, address: &MergeReadContainer) -> Result<String, StorageError> {
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Count)?;
            let value = engine
                .materialized_count(container)
                .ok_or_else(|| read_error("count is not active"))?;
            checked_count(value)
        })
    }

    pub(crate) fn set_has(
        &self,
        address: &MergeReadContainer,
        value: &CanonicalValue,
    ) -> Result<bool, StorageError> {
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Set)?;
            Ok(engine
                .materialized_set(container)
                .ok_or_else(|| read_error("set is not active"))?
                .contains(value))
        })
    }

    pub(crate) fn set_list(
        &self,
        address: &MergeReadContainer,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadValue>, StorageError> {
        self.with_engine(|engine| {
            let (container, selector) = self.resolve_kind(engine, address, ContainerKind::Set)?;
            let values = engine
                .materialized_set(container)
                .ok_or_else(|| read_error("set is not active"))?
                .into_iter()
                .map(|value| self.value(engine, value))
                .collect::<Result<Vec<_>, _>>()?;
            self.page(&format!("{selector}:set.list"), values, pagination)
        })
    }

    pub(crate) fn map_get(
        &self,
        address: &MergeReadContainer,
        key: &str,
    ) -> Result<Option<MergeReadMapEntry>, StorageError> {
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Map)?;
            engine
                .materialized_map(container)
                .ok_or_else(|| read_error("map is not active"))?
                .into_iter()
                .find(|entry| entry.key == key)
                .map(|entry| self.map_entry(engine, entry).and_then(checked_result))
                .transpose()
        })
    }

    pub(crate) fn map_list(
        &self,
        address: &MergeReadContainer,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadMapEntry>, StorageError> {
        self.with_engine(|engine| {
            let (container, selector) = self.resolve_kind(engine, address, ContainerKind::Map)?;
            let entries = engine
                .materialized_map(container)
                .ok_or_else(|| read_error("map is not active"))?
                .into_iter()
                .map(|entry| self.map_entry(engine, entry))
                .collect::<Result<Vec<_>, _>>()?;
            self.page(&format!("{selector}:map.list"), entries, pagination)
        })
    }

    pub(crate) fn sequence_get(
        &self,
        address: &MergeReadContainer,
        id: &MergeToken,
    ) -> Result<Option<MergeReadSequenceEntry>, StorageError> {
        let wanted = self
            .checked_identity(id, IdentityKind::Element)?
            .element_id();
        let wanted = wanted.map_err(read_error)?;
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Sequence)?;
            engine
                .materialized_sequence(container)
                .ok_or_else(|| read_error("sequence is not active"))?
                .into_iter()
                .find(|entry| entry.production_element_id.as_ref() == Some(&wanted))
                .map(|entry| self.sequence_entry(engine, entry).and_then(checked_result))
                .transpose()
        })
    }

    pub(crate) fn sequence_list(
        &self,
        address: &MergeReadContainer,
        position: Option<&MergeToken>,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadSequenceEntry>, StorageError> {
        self.with_engine(|engine| {
            let (container, selector) =
                self.resolve_kind(engine, address, ContainerKind::Sequence)?;
            let position_selector = position.map_or("start", |value| value.key.as_str());
            let start = self.position_start(
                engine,
                address,
                container,
                (None, None),
                PositionKind::Sequence,
                position,
            )?;
            let entries = engine
                .materialized_sequence(container)
                .ok_or_else(|| read_error("sequence is not active"))?
                .into_iter()
                .skip(start)
                .map(|entry| self.sequence_entry(engine, entry))
                .collect::<Result<Vec<_>, _>>()?;
            self.page(
                &format!("{selector}:sequence.list:{position_selector}"),
                entries,
                pagination,
            )
        })
    }

    pub(crate) fn tree_get(
        &self,
        address: &MergeReadContainer,
        id: &MergeToken,
    ) -> Result<Option<MergeReadTreeEntry>, StorageError> {
        let wanted = self.checked_identity(id, IdentityKind::Node)?.node_id();
        let wanted = wanted.map_err(read_error)?;
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Tree)?;
            engine
                .materialized_tree(container)
                .map_err(engine_error)?
                .ok_or_else(|| read_error("tree is not active"))?
                .into_iter()
                .find(|entry| entry.production_node_id.as_ref() == Some(&wanted))
                .map(|entry| self.tree_entry(engine, entry).and_then(checked_result))
                .transpose()
        })
    }

    pub(crate) fn tree_list(
        &self,
        address: &MergeReadContainer,
        parent: Option<&MergeToken>,
        position: Option<&MergeToken>,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadTreeEntry>, StorageError> {
        let parent_selector = parent.map_or_else(|| "root".to_owned(), |value| value.key.clone());
        let (parent, parent_raw) = parent
            .map(|value| {
                let identity = self.checked_identity(value, IdentityKind::Node)?;
                Ok::<_, StorageError>((
                    identity.node_id().map_err(read_error)?,
                    identity.raw_identity,
                ))
            })
            .transpose()?
            .map_or((None, None), |(id, raw)| (Some(id), Some(raw)));
        self.with_engine(|engine| {
            let (container, selector) = self.resolve_kind(engine, address, ContainerKind::Tree)?;
            let parent_name = parent
                .as_ref()
                .map(|parent| {
                    engine
                        .production_node_name(parent)
                        .map(str::to_owned)
                        .ok_or_else(|| read_error("unknown tree parent"))
                })
                .transpose()?;
            let position_selector = position.map_or("start", |value| value.key.as_str());
            let start = self.position_start(
                engine,
                address,
                container,
                (parent_name.as_deref(), parent_raw),
                PositionKind::Tree,
                position,
            )?;
            let entries = engine
                .materialized_tree(container)
                .map_err(engine_error)?
                .ok_or_else(|| read_error("tree is not active"))?
                .into_iter()
                .filter(|entry| entry.production_parent_node_id.as_ref() == parent.as_ref())
                .skip(start)
                .map(|entry| self.tree_entry(engine, entry))
                .collect::<Result<Vec<_>, _>>()?;
            self.page(
                &format!("{selector}:tree.list:{parent_selector}:{position_selector}"),
                entries,
                pagination,
            )
        })
    }

    pub(crate) fn text_get(
        &self,
        address: &MergeReadContainer,
        id: &MergeReadScalarId,
    ) -> Result<Option<MergeReadTextScalar>, StorageError> {
        let id = self.checked_scalar_id(id)?;
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Text)?;
            engine
                .materialized_plain_text(container)
                .ok_or_else(|| read_error("text is not active"))?
                .into_iter()
                .find(|scalar| scalar.production_scalar_id.as_ref() == Some(&id))
                .map(|scalar| self.text_scalar(&scalar).and_then(checked_result))
                .transpose()
        })
    }

    pub(crate) fn text_list(
        &self,
        address: &MergeReadContainer,
        position: Option<&MergeToken>,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadTextRun>, StorageError> {
        self.with_engine(|engine| {
            let (container, selector) = self.resolve_kind(engine, address, ContainerKind::Text)?;
            let position_selector = position.map_or("start", |value| value.key.as_str());
            let start = self.position_start(
                engine,
                address,
                container,
                (None, None),
                PositionKind::Text,
                position,
            )?;
            let scalars = engine
                .materialized_plain_text(container)
                .ok_or_else(|| read_error("text is not active"))?
                .into_iter()
                .skip(start)
                .collect::<Vec<_>>();
            if pagination.num_items == 0 || pagination.num_items > MAX_PAGE_ITEMS {
                return Err(read_error("page item bound is invalid"));
            }
            let selector = format!("{selector}:text.list:{position_selector}");
            let length = scalars.len();
            let offset = self.page_offset(&selector, pagination.cursor, length)?;
            let mut run = MergeReadTextRun {
                text: String::new(),
                scalar_ids: Vec::new(),
            };
            let mut next = offset;
            for scalar in scalars.into_iter().skip(offset).take(pagination.num_items) {
                let scalar = self.text_scalar(&scalar)?;
                run.text.push_str(&scalar.value);
                run.scalar_ids.push(scalar.id);
                if run.binding_bytes()?.len() > MAX_PAGE_BYTES {
                    run.text.pop();
                    run.scalar_ids.pop();
                    break;
                }
                next += 1;
            }
            let is_done = next == length;
            if !is_done && run.scalar_ids.is_empty() {
                return Err(read_error("one text scalar exceeds the page byte bound"));
            }
            Ok(MergeReadPage {
                page: (!run.scalar_ids.is_empty())
                    .then_some(run)
                    .into_iter()
                    .collect(),
                is_done,
                continue_cursor: if is_done {
                    String::new()
                } else {
                    self.encode_cursor(&selector, next)?
                },
            })
        })
    }

    fn position_capture(
        &self,
        address: &MergeReadContainer,
        args: serde_json::Value,
        container_kind: ContainerKind,
    ) -> Result<MergeToken, StorageError> {
        let parent_supplied = args
            .as_object()
            .is_some_and(|object| object.contains_key("parentNodeId"));
        let args = decode_args::<PositionCaptureArgs>(args)?;
        let index = capture_index(&args.index)?;
        let affinity = capture_affinity(&args.affinity)?;
        let position_kind = match container_kind {
            ContainerKind::Sequence => PositionKind::Sequence,
            ContainerKind::Text => PositionKind::Text,
            ContainerKind::Tree => PositionKind::Tree,
            _ => unreachable!(),
        };
        if position_kind != PositionKind::Tree && parent_supplied {
            return Err(read_error("non-tree position capture carries a parent"));
        }
        if position_kind == PositionKind::Tree && !parent_supplied {
            return Err(read_error("tree position capture requires parentNodeId"));
        }
        let (parent, parent_id) = args
            .parent_node_id
            .as_ref()
            .map(|token| {
                let identity = self.checked_identity(token, IdentityKind::Node)?;
                Ok::<_, StorageError>((
                    Some(identity.raw_identity),
                    Some(identity.node_id().map_err(read_error)?),
                ))
            })
            .transpose()?
            .unwrap_or((None, None));
        let anchor = self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, container_kind)?;
            self.capture_anchor(
                engine,
                container,
                position_kind,
                parent_id.as_ref(),
                index,
                affinity,
            )
        })?;
        let container = self.position_container(address)?;
        let bytes = encode_position_token(&PositionTokenValue {
            field_lineage_key: self.scope.lineage_key,
            epoch: self.scope.epoch,
            container,
            kind: position_kind,
            parent,
            affinity,
            anchor,
        })
        .map_err(read_error)?;
        Ok(MergeToken {
            key: position_token_key(&bytes),
            bytes,
        })
    }

    fn position_container(
        &self,
        address: &MergeReadContainer,
    ) -> Result<PositionContainer, StorageError> {
        Ok(match address {
            MergeReadContainer::Root { .. } => PositionContainer::Root,
            MergeReadContainer::Dynamic { id, .. } => PositionContainer::Dynamic(
                self.checked_identity(id, IdentityKind::Container)?
                    .raw_identity,
            ),
        })
    }

    fn capture_anchor(
        &self,
        engine: &Engine,
        container: &str,
        position_kind: PositionKind,
        parent_id: Option<&NodeId>,
        index: u64,
        affinity: PositionAffinity,
    ) -> Result<PositionAnchor, StorageError> {
        match position_kind {
            PositionKind::Sequence => {
                let entries = engine
                    .materialized_sequence(container)
                    .ok_or_else(|| read_error("sequence is not active"))?;
                capture_anchor(&entries, index, affinity, |entry| {
                    let id = required(entry.production_position_id, &entry.position_id)?;
                    self.position_capture_anchor(&id)
                })
            }
            PositionKind::Text => {
                let entries = engine
                    .materialized_plain_text(container)
                    .ok_or_else(|| read_error("text is not active"))?;
                capture_anchor(&entries, index, affinity, |entry| {
                    let id = required(entry.production_scalar_id, &entry.scalar_id)?;
                    self.scalar_capture_anchor(&id)
                })
            }
            PositionKind::Tree => {
                let _parent_name = parent_id
                    .as_ref()
                    .map(|parent| {
                        engine
                            .production_node_name(parent)
                            .ok_or_else(|| read_error("unknown tree parent"))
                    })
                    .transpose()?;
                let entries = engine
                    .materialized_tree(container)
                    .map_err(engine_error)?
                    .ok_or_else(|| read_error("tree is not active"))?
                    .into_iter()
                    .filter(|entry| entry.production_parent_node_id.as_ref() == parent_id)
                    .collect::<Vec<_>>();
                capture_anchor(&entries, index, affinity, |entry| {
                    let id = required(entry.production_position_id, &entry.position_id)?;
                    self.position_capture_anchor(&id)
                })
            }
        }
    }

    fn position_capture_anchor(&self, id: &PositionId) -> Result<PositionAnchor, StorageError> {
        let token = self.position_token(id)?;
        Ok(PositionAnchor::Position(
            self.checked_identity(&token, IdentityKind::Position)?
                .raw_identity,
        ))
    }

    fn scalar_capture_anchor(&self, id: &ScalarId) -> Result<PositionAnchor, StorageError> {
        let operation = self.operation_token(&id.operation_id)?;
        let identity = self.checked_identity(&operation, IdentityKind::Operation)?;
        let mut bytes = [0; 27];
        bytes[..25].copy_from_slice(&identity.raw_identity);
        bytes[25..].copy_from_slice(&id.scalar_offset.to_be_bytes());
        Ok(PositionAnchor::Scalar(bytes))
    }

    fn position_start(
        &self,
        engine: &Engine,
        address: &MergeReadContainer,
        container: &str,
        parent: (Option<&str>, Option<[u8; 25]>),
        kind: PositionKind,
        token: Option<&MergeToken>,
    ) -> Result<usize, StorageError> {
        let Some(token) = token else {
            return Ok(0);
        };
        if position_token_key(&token.bytes) != token.key {
            return Err(read_error("forged position token"));
        }
        let value = decode_position_token(&token.bytes).map_err(read_error)?;
        let expected_container = self.position_container(address)?;
        validate_position_token_scope(
            &value,
            &self.scope.lineage_key,
            self.scope.epoch,
            &expected_container,
            kind,
            parent.1,
        )
        .map_err(read_error)?;
        engine
            .materialized_position_token_index(container, parent.0, &value)
            .map_err(engine_error)?
            .ok_or_else(|| read_error("ordered container is not active"))
    }

    fn position_locate(
        &self,
        address: &MergeReadContainer,
        token: &MergeToken,
        kind: PositionKind,
    ) -> Result<(Option<MergeToken>, u64), StorageError> {
        if position_token_key(&token.bytes) != token.key {
            return Err(read_error("forged position token"));
        }
        let value = decode_position_token(&token.bytes).map_err(read_error)?;
        let expected_container = self.position_container(address)?;
        validate_position_token_scope(
            &value,
            &self.scope.lineage_key,
            self.scope.epoch,
            &expected_container,
            kind,
            value.parent,
        )
        .map_err(read_error)?;
        let parent = value.parent_node_id().map_err(read_error)?;
        self.with_engine(|engine| {
            let expected_kind = match kind {
                PositionKind::Sequence => ContainerKind::Sequence,
                PositionKind::Text => ContainerKind::Text,
                PositionKind::Tree => ContainerKind::Tree,
            };
            let (container, _) = self.resolve_kind(engine, address, expected_kind)?;
            let parent_name = parent
                .as_ref()
                .map(|parent| {
                    engine
                        .production_node_name(parent)
                        .ok_or_else(|| read_error("unknown tree parent"))
                })
                .transpose()?;
            let index = engine
                .materialized_position_token_index(container, parent_name, &value)
                .map_err(engine_error)?
                .ok_or_else(|| read_error("ordered container is not active"))?;
            Ok((
                parent
                    .as_ref()
                    .map(|parent| self.node_token(parent))
                    .transpose()?,
                u64::try_from(index).map_err(read_error)?,
            ))
        })
    }

    pub(crate) fn text_mark_list(
        &self,
        address: &MergeReadContainer,
        scalar: &MergeScalarSelector,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadTextMark>, StorageError> {
        let scalar = self.checked_scalar_selector(scalar)?;
        self.with_engine(|engine| {
            let (container, selector) = self.resolve_kind(engine, address, ContainerKind::Text)?;
            let marks = engine
                .materialized_text(container)
                .ok_or_else(|| read_error("text is not active"))?
                .into_iter()
                .find(|entry| entry.production_scalar_id.as_ref() == Some(&scalar))
                .map_or_else(Vec::new, |entry| entry.marks)
                .into_iter()
                .map(|mark| {
                    Ok(MergeReadTextMark {
                        key: mark.key,
                        operation_id: self.operation_token(&required(
                            mark.production_operation_id,
                            &mark.operation_id,
                        )?)?,
                        value: self.value(engine, mark.value)?,
                    })
                })
                .collect::<Result<Vec<_>, StorageError>>()?;
            self.page(&format!("{selector}:text.mark.list"), marks, pagination)
        })
    }

    pub(crate) fn text_mark_get(
        &self,
        address: &MergeReadContainer,
        scalar: &MergeScalarSelector,
        key: &str,
    ) -> Result<Option<MergeReadTextMark>, StorageError> {
        let scalar = self.checked_scalar_selector(scalar)?;
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Text)?;
            engine
                .materialized_text(container)
                .ok_or_else(|| read_error("text is not active"))?
                .into_iter()
                .find(|entry| entry.production_scalar_id.as_ref() == Some(&scalar))
                .and_then(|entry| entry.marks.into_iter().find(|mark| mark.key == key))
                .map(|mark| {
                    checked_result(MergeReadTextMark {
                        key: mark.key,
                        operation_id: self.operation_token(&required(
                            mark.production_operation_id,
                            &mark.operation_id,
                        )?)?,
                        value: self.value(engine, mark.value)?,
                    })
                })
                .transpose()
        })
    }

    fn with_engine<T>(
        &self,
        read: impl FnOnce(&Engine) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.field.with_materialized_engine(self.root_kind, read)
    }

    fn group_visibility(
        &self,
        token: &MergeToken,
    ) -> Result<Option<MergeReadVisibility>, StorageError> {
        let group = super::decode_group_token(self.scope, token)?;
        self.with_engine(|engine| {
            engine
                .ordinary_group_visibility(&group)
                .map(|visible| {
                    Ok(MergeReadVisibility {
                        id: super::group_token(self.scope, &group)?,
                        visible,
                    })
                })
                .transpose()
        })
    }

    fn resolve<'engine>(
        &self,
        engine: &'engine Engine,
        address: &MergeReadContainer,
    ) -> Result<(&'engine str, String), StorageError> {
        match address {
            MergeReadContainer::Root { kind } => {
                if engine.container_kind("") != Some(*kind) {
                    return Err(read_error("container kind mismatch"));
                }
                Ok(("", "root".to_owned()))
            }
            MergeReadContainer::Dynamic { id, kind } => {
                let identity = self.checked_identity(id, IdentityKind::Container)?;
                let container = identity.container_id().map_err(read_error)?;
                let name = engine
                    .production_container_name(&container)
                    .ok_or_else(|| read_error("unknown container"))?;
                if engine.container_kind(name) != Some(*kind) {
                    return Err(read_error("container kind mismatch"));
                }
                Ok((name, id.key.clone()))
            }
        }
    }

    fn resolve_kind<'engine>(
        &self,
        engine: &'engine Engine,
        address: &MergeReadContainer,
        expected: ContainerKind,
    ) -> Result<(&'engine str, String), StorageError> {
        let (container, selector) = self.resolve(engine, address)?;
        if engine.container_kind(container) != Some(expected) {
            return Err(read_error("container kind mismatch"));
        }
        Ok((container, selector))
    }

    fn checked_identity(
        &self,
        token: &MergeToken,
        kind: IdentityKind,
    ) -> Result<merge::token::IdentityTokenValue, StorageError> {
        if identity_token_key(&token.bytes) != token.key {
            return Err(read_error("forged identity token"));
        }
        let value = decode_identity_token(&token.bytes).map_err(read_error)?;
        if value.field_lineage_key != self.scope.lineage_key {
            return Err(read_error("scopeMismatch"));
        }
        if value.epoch != self.scope.epoch {
            return Err(read_error("staleEpoch"));
        }
        if value.kind != kind {
            return Err(read_error("wrongIdentityKind"));
        }
        Ok(value)
    }

    fn checked_scalar_id(&self, scalar: &MergeReadScalarId) -> Result<ScalarId, StorageError> {
        let result = self.checked_scalar_selector(&MergeScalarSelector {
            operation_id: scalar.operation_id.clone(),
            scalar_offset: scalar.scalar_offset,
        })?;
        let expected_bytes =
            scalar_identity_bytes(&scalar.operation_id.bytes, scalar.scalar_offset)
                .map_err(read_error)?;
        let expected_key = scalar_identity_key(&scalar.operation_id.bytes, scalar.scalar_offset)
            .map_err(read_error)?;
        if scalar.bytes != expected_bytes || scalar.key != expected_key {
            return Err(read_error("forged scalar identity"));
        }
        Ok(result)
    }

    fn checked_scalar_selector(
        &self,
        scalar: &MergeScalarSelector,
    ) -> Result<ScalarId, StorageError> {
        let operation = self.checked_identity(&scalar.operation_id, IdentityKind::Operation)?;
        Ok(ScalarId {
            operation_id: operation.operation_id().map_err(read_error)?,
            scalar_offset: scalar.scalar_offset,
        })
    }

    fn value(
        &self,
        engine: &Engine,
        value: CanonicalValue,
    ) -> Result<MergeReadValue, StorageError> {
        let value = match value {
            CanonicalValue::Null => MergeReadValue::Null,
            CanonicalValue::Boolean { value } => MergeReadValue::Boolean { value },
            CanonicalValue::String { value } => MergeReadValue::String { value },
            CanonicalValue::Integer { value } => MergeReadValue::Integer { value },
            CanonicalValue::Float { bits } => MergeReadValue::Float { bits },
            CanonicalValue::Bytes { base64 } => MergeReadValue::Bytes { base64 },
            CanonicalValue::Container { container_id, kind } => {
                let id = engine
                    .production_container_id(&container_id)
                    .map_err(engine_error)?;
                MergeReadValue::Container {
                    id: self.container_token(&id)?,
                    kind,
                }
            }
            CanonicalValue::Array { items } => MergeReadValue::Array {
                items: items
                    .into_iter()
                    .map(|item| self.value(engine, item))
                    .collect::<Result<_, _>>()?,
            },
            CanonicalValue::Object { entries } => MergeReadValue::Object {
                entries: entries
                    .into_iter()
                    .map(|entry| {
                        Ok(MergeReadObjectEntry {
                            key: entry.key,
                            value: self.value(engine, entry.value)?,
                        })
                    })
                    .collect::<Result<_, StorageError>>()?,
            },
        };
        if value.binding_bytes()?.len() > MAX_VALUE_BYTES {
            return Err(read_error("one materialized value exceeds its byte bound"));
        }
        Ok(value)
    }

    fn input_value(
        &self,
        engine: &Engine,
        value: MergeReadValue,
        depth: usize,
    ) -> Result<CanonicalValue, StorageError> {
        if depth > 16 {
            return Err(read_error("value nesting exceeds limit"));
        }
        Ok(match value {
            MergeReadValue::Null => CanonicalValue::Null,
            MergeReadValue::Boolean { value } => CanonicalValue::Boolean { value },
            MergeReadValue::String { value } => CanonicalValue::String { value },
            MergeReadValue::Integer { value } if canonical_integer(&value) => {
                CanonicalValue::Integer { value }
            }
            MergeReadValue::Integer { .. } => return Err(read_error("integer is not canonical")),
            MergeReadValue::Float { bits } => {
                let raw = canonical_float(&bits)?;
                let nan = raw & 0x7ff0_0000_0000_0000 == 0x7ff0_0000_0000_0000
                    && raw & 0x000f_ffff_ffff_ffff != 0;
                if nan && raw != 0x7ff8_0000_0000_0000 {
                    return Err(read_error("float does not use canonical NaN"));
                }
                CanonicalValue::Float { bits }
            }
            MergeReadValue::Bytes { base64 } => {
                let decoded = base64::decode(&base64).map_err(read_error)?;
                if base64::encode(decoded) != base64 {
                    return Err(read_error("bytes are not canonical base64"));
                }
                CanonicalValue::Bytes { base64 }
            }
            MergeReadValue::Container { id, kind } => {
                let identity = self.checked_identity(&id, IdentityKind::Container)?;
                let container = identity.container_id().map_err(read_error)?;
                let container_id = engine
                    .production_container_name(&container)
                    .ok_or_else(|| read_error("unknown container"))?;
                if engine.container_kind(container_id) != Some(kind) {
                    return Err(read_error("container kind mismatch"));
                }
                CanonicalValue::Container {
                    container_id: container_id.to_owned(),
                    kind,
                }
            }
            MergeReadValue::Array { items } => CanonicalValue::Array {
                items: items
                    .into_iter()
                    .map(|item| self.input_value(engine, item, depth + 1))
                    .collect::<Result<_, _>>()?,
            },
            MergeReadValue::Object { entries } => {
                for pair in entries.windows(2) {
                    if pair[0].key.as_bytes() >= pair[1].key.as_bytes() {
                        return Err(read_error("object keys are not in canonical order"));
                    }
                }
                CanonicalValue::Object {
                    entries: entries
                        .into_iter()
                        .map(|entry| {
                            Ok(merge::protocol::ObjectEntry {
                                key: entry.key,
                                value: self.input_value(engine, entry.value, depth + 1)?,
                            })
                        })
                        .collect::<Result<_, StorageError>>()?,
                }
            }
        })
    }

    fn map_entry(
        &self,
        engine: &Engine,
        entry: merge::engine::MaterializedMapEntry,
    ) -> Result<MergeReadMapEntry, StorageError> {
        Ok(MergeReadMapEntry {
            key: entry.key,
            operation_id: self.operation_token(&required(
                entry.production_operation_id,
                &entry.operation_id,
            )?)?,
            value: self.value(engine, entry.value)?,
        })
    }

    fn sequence_entry(
        &self,
        engine: &Engine,
        entry: merge::engine::MaterializedSequenceEntry,
    ) -> Result<MergeReadSequenceEntry, StorageError> {
        Ok(MergeReadSequenceEntry {
            id: self.element_token(&required(entry.production_element_id, &entry.element_id)?)?,
            position_id: self
                .position_token(&required(entry.production_position_id, &entry.position_id)?)?,
            value: self.value(engine, entry.value)?,
        })
    }

    fn tree_entry(
        &self,
        engine: &Engine,
        entry: merge::engine::MaterializedTreeEntry,
    ) -> Result<MergeReadTreeEntry, StorageError> {
        let parent_node_id = match (entry.parent_node_id, entry.production_parent_node_id) {
            (None, None) => None,
            (Some(_), Some(parent)) => Some(self.node_token(&parent)?),
            (raw, _) => return Err(read_error(format!("missing production identity {raw:?}"))),
        };
        Ok(MergeReadTreeEntry {
            id: self.node_token(&required(entry.production_node_id, &entry.node_id)?)?,
            parent_node_id,
            position_id: self
                .position_token(&required(entry.production_position_id, &entry.position_id)?)?,
            value: self.value(engine, entry.value)?,
        })
    }

    fn text_scalar(
        &self,
        scalar: &merge::engine::MaterializedTextScalar,
    ) -> Result<MergeReadTextScalar, StorageError> {
        Ok(MergeReadTextScalar {
            id: self.scalar_id(required(scalar.production_scalar_id, &scalar.scalar_id)?)?,
            value: scalar.value.to_string(),
        })
    }

    fn page<T: BindingResult>(
        &self,
        selector: &str,
        values: Vec<T>,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<T>, StorageError> {
        if pagination.num_items == 0 || pagination.num_items > MAX_PAGE_ITEMS {
            return Err(read_error("page item bound is invalid"));
        }
        let length = values.len();
        let offset = self.page_offset(selector, pagination.cursor, length)?;
        let mut page = Vec::new();
        let mut encoded_bytes = 0_usize;
        let mut next = offset;
        for value in values.into_iter().skip(offset).take(pagination.num_items) {
            let item_bytes = value.binding_bytes()?.len();
            if encoded_bytes.saturating_add(item_bytes) > MAX_PAGE_BYTES {
                break;
            }
            encoded_bytes += item_bytes;
            page.push(value);
            next += 1;
        }
        let is_done = next == length;
        if !is_done && page.is_empty() {
            return Err(read_error(
                "one materialized item exceeds the page byte bound",
            ));
        }
        Ok(MergeReadPage {
            page,
            is_done,
            continue_cursor: if is_done {
                String::new()
            } else {
                self.encode_cursor(selector, next)?
            },
        })
    }

    fn page_offset(
        &self,
        selector: &str,
        cursor: Option<String>,
        length: usize,
    ) -> Result<usize, StorageError> {
        let offset = match cursor {
            None => 0,
            Some(cursor) => self.decode_cursor(selector, &cursor)?,
        };
        if offset > length {
            return Err(read_error("cursor offset is invalid"));
        }
        Ok(offset)
    }

    fn encode_cursor(&self, selector: &str, offset: usize) -> Result<String, StorageError> {
        self.cursor_codec()
            .encode(
                selector.as_bytes(),
                u64::try_from(offset).map_err(read_error)?,
            )
            .map_err(read_error)
    }

    fn decode_cursor(&self, selector: &str, encoded: &str) -> Result<usize, StorageError> {
        usize::try_from(
            self.cursor_codec()
                .decode(selector.as_bytes(), encoded)
                .map_err(read_error)?,
        )
        .map_err(read_error)
    }

    fn cursor_codec(&self) -> ScopedCursor<'_> {
        ScopedCursor {
            domain: CURSOR_DOMAIN,
            key: self.cursor_key,
            scope: &self.scope,
            version: self.version,
            max_encoded_bytes: MAX_CURSOR_BYTES,
        }
    }

    fn operation_token(&self, id: &OperationId) -> Result<MergeToken, StorageError> {
        Self::token(encode_operation_id_token(
            self.scope.lineage_key,
            self.scope.epoch,
            IdentityKind::Operation,
            id,
        ))
    }

    fn container_token(&self, id: &ContainerId) -> Result<MergeToken, StorageError> {
        Self::token(encode_container_id_token(
            self.scope.lineage_key,
            self.scope.epoch,
            id,
        ))
    }

    fn element_token(&self, id: &ElementId) -> Result<MergeToken, StorageError> {
        Self::token(encode_element_id_token(
            self.scope.lineage_key,
            self.scope.epoch,
            id,
        ))
    }

    fn node_token(&self, id: &NodeId) -> Result<MergeToken, StorageError> {
        Self::token(encode_node_id_token(
            self.scope.lineage_key,
            self.scope.epoch,
            id,
        ))
    }

    fn position_token(&self, id: &PositionId) -> Result<MergeToken, StorageError> {
        Self::token(encode_position_id_token(
            self.scope.lineage_key,
            self.scope.epoch,
            id,
        ))
    }

    fn scalar_id(&self, id: ScalarId) -> Result<MergeReadScalarId, StorageError> {
        let ScalarId {
            operation_id,
            scalar_offset,
        } = id;
        let operation_id = self.operation_token(&operation_id)?;
        Ok(MergeReadScalarId {
            bytes: scalar_identity_bytes(&operation_id.bytes, scalar_offset).map_err(read_error)?,
            key: scalar_identity_key(&operation_id.bytes, scalar_offset).map_err(read_error)?,
            operation_id,
            scalar_offset,
        })
    }

    fn token(bytes: Result<[u8; 66], String>) -> Result<MergeToken, StorageError> {
        let bytes = bytes.map_err(read_error)?.to_vec();
        Ok(MergeToken {
            key: identity_token_key(&bytes),
            bytes,
        })
    }
}

trait BindingResult {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError>;

    fn binding_bytes(&self) -> Result<Vec<u8>, StorageError> {
        let mut output = Vec::new();
        self.encode_binding(&mut output)?;
        Ok(output)
    }
}

impl BindingResult for MergeReadValue {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        match self {
            Self::Null => output.push(0),
            Self::Boolean { value } => output.push(if *value { 2 } else { 1 }),
            Self::String { value } => {
                output.push(3);
                push_string(output, value)?;
            }
            Self::Integer { value } => {
                output.push(4);
                push_integer(output, value)?;
            }
            Self::Float { bits } => {
                output.push(5);
                let value = u64::from_str_radix(bits, 16).map_err(read_error)?;
                output.extend_from_slice(&value.to_be_bytes());
            }
            Self::Bytes { base64 } => {
                output.push(6);
                let bytes = base64::decode(base64).map_err(read_error)?;
                push_framed(output, &bytes)?;
            }
            Self::Container { id, .. } => {
                output.push(7);
                push_identity(output, id, 25)?;
            }
            Self::Array { items } => {
                output.push(8);
                push_vu32(output, items.len())?;
                for item in items {
                    item.encode_binding(output)?;
                }
            }
            Self::Object { entries } => {
                output.push(9);
                push_vu32(output, entries.len())?;
                for entry in entries {
                    push_string(output, &entry.key)?;
                    entry.value.encode_binding(output)?;
                }
            }
        }
        Ok(())
    }
}

impl BindingResult for MergeReadMapEntry {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_string(output, &self.key)?;
        push_identity(output, &self.operation_id, 25)?;
        self.value.encode_binding(output)
    }
}

impl BindingResult for MergeReadSequenceEntry {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_identity(output, &self.id, 25)?;
        push_identity(output, &self.position_id, 25)?;
        self.value.encode_binding(output)
    }
}

impl BindingResult for MergeReadTreeEntry {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_identity(output, &self.id, 25)?;
        match &self.parent_node_id {
            None => output.push(0),
            Some(parent) => {
                output.push(1);
                push_identity(output, parent, 25)?;
            }
        }
        push_identity(output, &self.position_id, 25)?;
        self.value.encode_binding(output)
    }
}

impl BindingResult for MergeReadTextScalar {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_scalar_identity(output, &self.id)?;
        push_string(output, &self.value)
    }
}

impl BindingResult for MergeReadTextRun {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_string(output, &self.text)?;
        push_vu32(output, self.scalar_ids.len())?;
        for scalar in &self.scalar_ids {
            push_scalar_identity(output, scalar)?;
        }
        Ok(())
    }
}

impl BindingResult for MergeReadTextMark {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_string(output, &self.key)?;
        push_identity(output, &self.operation_id, 25)?;
        self.value.encode_binding(output)
    }
}

fn checked_result<T: BindingResult>(value: T) -> Result<T, StorageError> {
    if value.binding_bytes()?.len() > MAX_PAGE_BYTES {
        return Err(read_error("materialized result exceeds its byte bound"));
    }
    Ok(value)
}

fn push_vu32(output: &mut Vec<u8>, value: usize) -> Result<(), StorageError> {
    let mut value = u32::try_from(value).map_err(read_error)?;
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        output.push(byte | if value == 0 { 0 } else { 0x80 });
        if value == 0 {
            return Ok(());
        }
    }
}

fn push_framed(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), StorageError> {
    push_vu32(output, bytes.len())?;
    output.extend_from_slice(bytes);
    Ok(())
}

fn push_string(output: &mut Vec<u8>, value: &str) -> Result<(), StorageError> {
    push_framed(output, value.as_bytes())
}

fn push_identity(
    output: &mut Vec<u8>,
    value: &MergeToken,
    width: usize,
) -> Result<(), StorageError> {
    let bytes = value
        .bytes
        .get(value.bytes.len().saturating_sub(width)..)
        .filter(|bytes| bytes.len() == width)
        .ok_or_else(|| read_error("identity has an invalid width"))?;
    output.extend_from_slice(bytes);
    Ok(())
}

fn push_scalar_identity(
    output: &mut Vec<u8>,
    scalar: &MergeReadScalarId,
) -> Result<(), StorageError> {
    if scalar.bytes.len() < 27 {
        return Err(read_error("scalar identity has an invalid width"));
    }
    output.extend_from_slice(&scalar.bytes[scalar.bytes.len() - 27..]);
    Ok(())
}

fn push_integer(output: &mut Vec<u8>, value: &str) -> Result<(), StorageError> {
    let (negative, digits) = value
        .strip_prefix('-')
        .map_or((false, value), |digits| (true, digits));
    if digits == "0" {
        output.push(0);
        return Ok(());
    }
    let magnitude = integer_magnitude(digits)?;
    let width = u8::try_from(magnitude.len())
        .ok()
        .filter(|width| *width <= 0x7f)
        .ok_or_else(|| read_error("integer exceeds the binding value bound"))?;
    output.push((if negative { 0x80 } else { 0 }) | width);
    output.extend_from_slice(&magnitude);
    Ok(())
}

fn integer_magnitude(digits: &str) -> Result<Vec<u8>, StorageError> {
    let mut magnitude = Vec::<u8>::new();
    for digit in digits.bytes() {
        let digit = digit
            .checked_sub(b'0')
            .filter(|digit| *digit <= 9)
            .ok_or_else(|| read_error("integer is not canonical decimal"))?;
        let mut carry = digit;
        for byte in magnitude.iter_mut().rev() {
            let [low, high] = (u16::from(*byte) * 10 + u16::from(carry)).to_le_bytes();
            *byte = low;
            carry = high;
        }
        if carry != 0 {
            magnitude.insert(0, carry);
        }
    }
    Ok(magnitude)
}

fn checked_count(value: String) -> Result<String, StorageError> {
    let digits = value.strip_prefix('-').unwrap_or(&value);
    if digits.len() > MAX_PAGE_BYTES.saturating_mul(3) {
        return Err(read_error("count result exceeds its byte bound"));
    }
    let magnitude = integer_magnitude(digits)?;
    let mut length = Vec::new();
    push_vu32(&mut length, magnitude.len())?;
    if 1 + length.len() + magnitude.len() > MAX_PAGE_BYTES {
        return Err(read_error("count result exceeds its byte bound"));
    }
    Ok(value)
}

fn canonical_integer(value: &str) -> bool {
    value == "0"
        || value
            .strip_prefix('-')
            .unwrap_or(value)
            .as_bytes()
            .first()
            .is_some_and(|first| *first >= b'1' && *first <= b'9')
            && value
                .strip_prefix('-')
                .unwrap_or(value)
                .bytes()
                .all(|byte| byte.is_ascii_digit())
}

fn canonical_float(bits: &str) -> Result<u64, StorageError> {
    if bits.len() != 16
        || bits
            .bytes()
            .any(|byte| !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte))
    {
        return Err(read_error("float bits are not canonical"));
    }
    u64::from_str_radix(bits, 16).map_err(read_error)
}

fn decode_args<T: for<'de> Deserialize<'de>>(value: serde_json::Value) -> Result<T, StorageError> {
    serde_json::from_value(value)
        .map_err(|error| read_error(format!("invalid read arguments: {error}")))
}

fn decode_list_args(value: serde_json::Value) -> Result<ListArgs, StorageError> {
    decode_args::<ListArgs>(value)
}

fn required<T>(value: Option<T>, raw: &str) -> Result<T, StorageError> {
    value.ok_or_else(|| read_error(format!("missing production identity {raw}")))
}

fn capture_index(value: &str) -> Result<u64, StorageError> {
    if value.is_empty()
        || (value.len() > 1 && value.starts_with('0'))
        || value.bytes().any(|byte| !byte.is_ascii_digit())
    {
        return Err(read_error(
            "position capture index is not canonical unsigned decimal",
        ));
    }
    value
        .parse::<u64>()
        .map_err(|_| read_error("position capture index is invalid"))
}

fn capture_affinity(value: &str) -> Result<PositionAffinity, StorageError> {
    match value {
        "left" => Ok(PositionAffinity::Left),
        "right" => Ok(PositionAffinity::Right),
        _ => Err(read_error("position capture affinity is invalid")),
    }
}

fn capture_anchor<T>(
    entries: &[T],
    index: u64,
    affinity: PositionAffinity,
    anchor: impl FnOnce(&T) -> Result<PositionAnchor, StorageError>,
) -> Result<PositionAnchor, StorageError> {
    let index =
        usize::try_from(index).map_err(|_| read_error("position capture index is invalid"))?;
    if index > entries.len() {
        return Err(read_error("position capture index is invalid"));
    }
    match affinity {
        PositionAffinity::Left if index == 0 => Ok(PositionAnchor::Start),
        PositionAffinity::Left => anchor(&entries[index - 1]),
        PositionAffinity::Right if index == entries.len() => Ok(PositionAnchor::End),
        PositionAffinity::Right => anchor(&entries[index]),
    }
}

fn read_error(error: impl std::fmt::Display) -> StorageError {
    StorageError::Unsatisfiable(format!("merge materialized read refused: {error}"))
}

fn engine_error(error: merge::EngineError) -> StorageError {
    read_error(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use merge::{
        protocol::{CanonicalValue, ObjectEntry, TextMarkAffinity},
        token::{encode_position_token, PositionAffinity, PositionAnchor, PositionTokenValue},
        AuthoredOperation,
    };
    use serde_json::Value;

    fn scope() -> CausalScope {
        CausalScope {
            lineage_key: [0xed; 32],
            epoch: 7,
        }
    }

    fn operation(actor: [u8; 16], counter: u64, ordinal: u8) -> [u8; 25] {
        let mut bytes = [0; 25];
        bytes[..16].copy_from_slice(&actor);
        bytes[16..24].copy_from_slice(&counter.to_be_bytes());
        bytes[24] = ordinal;
        bytes
    }

    fn operation_name(actor: [u8; 16], counter: u64, ordinal: u8) -> String {
        format!("{}:{counter}:{ordinal}", merge::bytes::hex(&actor))
    }

    fn bytes_value(encoded_length: usize) -> MergeReadValue {
        let payload_length = (0..encoded_length)
            .find(|payload| {
                let mut prefix = Vec::new();
                push_vu32(&mut prefix, *payload).unwrap();
                1 + prefix.len() + payload == encoded_length
            })
            .expect("fixture length has a bytes-value spelling");
        MergeReadValue::Bytes {
            base64: base64::encode(vec![0x61; payload_length]),
        }
    }

    fn size(value: &serde_json::Value) -> usize {
        usize::try_from(value.as_u64().unwrap()).unwrap()
    }

    fn scoped_position(value: &PositionTokenValue) -> MergeToken {
        let bytes = encode_position_token(value).expect("position token encodes");
        MergeToken {
            key: position_token_key(&bytes),
            bytes,
        }
    }

    #[test]
    fn page_accounting_uses_the_registered_binding_result_codec() {
        let behavior: Value = serde_json::from_str(include_str!(
            "../../../../protocol/merge/binding/behavior.json"
        ))
        .expect("binding behavior fixture");
        let cases = behavior["pageEncoding"]["cases"]
            .as_array()
            .expect("page encoding cases");
        let field = MergeField::default();
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 9, [0x55; 32]);
        for case in cases {
            let item_count = size(&case["itemCount"]);
            let item_bytes = size(&case["itemBytes"]);
            let last_item_bytes = case["lastItemBytes"]
                .as_u64()
                .map_or(item_bytes, |value| usize::try_from(value).unwrap());
            let values = (0..item_count)
                .map(|index| {
                    bytes_value(if index + 1 == item_count {
                        last_item_bytes
                    } else {
                        item_bytes
                    })
                })
                .collect();
            let page = reader
                .page(
                    case["name"].as_str().unwrap(),
                    values,
                    MergeReadPagination {
                        num_items: MAX_PAGE_ITEMS,
                        cursor: None,
                    },
                )
                .expect("registered page is admitted");
            assert_eq!(page.page.len(), size(&case["expectedItems"]));
            assert_eq!(
                page.page
                    .iter()
                    .map(|item| item.binding_bytes().unwrap().len())
                    .sum::<usize>(),
                size(&case["expectedBytes"])
            );
            assert_eq!(
                !page.continue_cursor.is_empty(),
                case["continuation"].as_bool().unwrap()
            );
        }
    }

    #[test]
    fn count_result_is_checked_before_crossing_the_storage_boundary() {
        assert_eq!(checked_count("-1".to_owned()).unwrap(), "-1");
        assert!(checked_count("9".repeat(MAX_PAGE_BYTES * 3 + 1)).is_err());
    }

    #[test]
    fn materialized_position_capture_uses_canonical_u64_indexes_and_round_trips() {
        let mut field = MergeField::default();
        field
            .author(
                MergeFieldKind::Text,
                [1; 16],
                7,
                &[AuthoredOperation::TextInsert {
                    container: None,
                    after: None,
                    text: "ab".to_owned(),
                }],
            )
            .expect("author root text");
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Text, scope(), 9, [0x55; 32]);
        let capture = |index: &str, affinity: &str| {
            MergeMaterializedReadRequest::from_json(
                &serde_json::json!({
                    "address": { "kind": "text", "ref": null },
                    "method": "position.capture",
                    "args": { "index": index, "affinity": affinity },
                })
                .to_string(),
            )
            .expect("capture request")
        };
        for (index, affinity) in [("0", "left"), ("1", "right"), ("2", "right")] {
            let token: MergeToken = serde_json::from_str(
                &reader
                    .execute(capture(index, affinity))
                    .expect("capture position")
                    .into_json(),
            )
            .expect("captured token");
            let locate = MergeMaterializedReadRequest::from_json(
                &serde_json::json!({
                    "address": { "kind": "text", "ref": null },
                    "method": "position.locate",
                    "args": { "position": token },
                })
                .to_string(),
            )
            .expect("locate request");
            assert_eq!(
                reader.execute(locate).expect("locate position").into_json(),
                format!("\"{index}\"")
            );
        }
        for index in ["-1", "01", "18446744073709551616"] {
            assert!(reader.execute(capture(index, "left")).is_err(), "{index}");
        }
        assert!(reader.execute(capture("9007199254740993", "left")).is_err());
        assert!(reader.execute(capture("0", "middle")).is_err());
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "the mark, hidden-anchor, pagination, and locate assertions share one materialized field"
    )]
    fn plain_text_reads_ignore_marks_and_keep_hidden_anchor_pagination() {
        let actor = [3; 16];
        let mut insertion = [0; 27];
        insertion[..25].copy_from_slice(&operation(actor, 0, 0));
        let mut retracted = insertion;
        retracted[25..].copy_from_slice(&1_u16.to_be_bytes());
        let mut field = MergeField::default();
        field
            .author(
                MergeFieldKind::Text,
                actor,
                7,
                &[
                    AuthoredOperation::TextInsert {
                        container: None,
                        after: None,
                        text: "a😀c".to_owned(),
                    },
                    AuthoredOperation::TextMarkAssign {
                        container: None,
                        scalars: vec![
                            insertion,
                            {
                                let mut value = insertion;
                                value[25..].copy_from_slice(&1_u16.to_be_bytes());
                                value
                            },
                            {
                                let mut value = insertion;
                                value[25..].copy_from_slice(&2_u16.to_be_bytes());
                                value
                            },
                        ],
                        key: "bold".to_owned(),
                        value: CanonicalValue::Boolean { value: true },
                        affinity: TextMarkAffinity {
                            start: merge::protocol::MarkBoundaryAffinity::Fixed,
                            end: merge::protocol::MarkBoundaryAffinity::Fixed,
                        },
                    },
                ],
            )
            .expect("author marked text");
        let address = MergeReadContainer::Root {
            kind: ContainerKind::Text,
        };
        let captured_hidden_position: MergeToken = serde_json::from_str(
            &MergeMaterializedReader::new(&field, MergeFieldKind::Text, scope(), 9, [0x55; 32])
                .execute(
                    MergeMaterializedReadRequest::from_json(
                        &serde_json::json!({
                            "address": { "kind": "text", "ref": null },
                            "method": "position.capture",
                            "args": { "index": "2", "affinity": "left" },
                        })
                        .to_string(),
                    )
                    .expect("capture request"),
                )
                .expect("capture visible scalar")
                .into_json(),
        )
        .expect("captured token");
        field
            .author(
                MergeFieldKind::Text,
                actor,
                7,
                &[AuthoredOperation::TextRetract {
                    container: None,
                    scalars: vec![retracted],
                }],
            )
            .expect("author text retraction");
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Text, scope(), 9, [0x55; 32]);
        let first = reader
            .text_list(
                &address,
                None,
                MergeReadPagination {
                    num_items: 1,
                    cursor: None,
                },
            )
            .expect("first plain text page");
        assert_eq!(first.page[0].text, "a");
        assert!(!first.is_done);
        let second = reader
            .text_list(
                &address,
                None,
                MergeReadPagination {
                    num_items: 1,
                    cursor: Some(first.continue_cursor.clone()),
                },
            )
            .expect("second plain text page");
        assert_eq!(second.page[0].text, "c");
        assert!(second.is_done);

        let mut hidden = first.page[0].scalar_ids[0].clone();
        hidden.scalar_offset = 1;
        hidden.bytes = scalar_identity_bytes(&hidden.operation_id.bytes, 1).expect("hidden bytes");
        hidden.key = scalar_identity_key(&hidden.operation_id.bytes, 1).expect("hidden key");
        assert!(reader
            .text_get(&address, &hidden)
            .expect("read hidden scalar")
            .is_none());
        let hidden_selector = MergeScalarSelector {
            operation_id: hidden.operation_id.clone(),
            scalar_offset: 1,
        };
        assert!(reader
            .text_mark_get(&address, &hidden_selector, "bold")
            .expect("read hidden mark")
            .is_none());
        let visible_selector = MergeScalarSelector {
            operation_id: second.page[0].scalar_ids[0].operation_id.clone(),
            scalar_offset: 2,
        };
        assert_eq!(
            reader
                .text_mark_get(&address, &visible_selector, "bold")
                .expect("read visible mark")
                .expect("visible mark")
                .key,
            "bold"
        );

        assert_eq!(
            reader
                .position_locate(&address, &captured_hidden_position, PositionKind::Text)
                .expect("locate hidden scalar anchor"),
            (None, 1)
        );
        let after_hidden = reader
            .text_list(
                &address,
                Some(&captured_hidden_position),
                MergeReadPagination {
                    num_items: 1,
                    cursor: None,
                },
            )
            .expect("list after hidden scalar anchor");
        assert_eq!(after_hidden.page[0].text, "c");
    }

    #[test]
    fn text_list_preserves_scalar_id_pages_and_continuations() {
        let mut field = MergeField::default();
        field
            .author(
                MergeFieldKind::Text,
                [4; 16],
                7,
                &[AuthoredOperation::TextInsert {
                    container: None,
                    after: None,
                    text: "a".repeat(130),
                }],
            )
            .expect("author text");
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Text, scope(), 9, [0x55; 32]);
        let address = MergeReadContainer::Root {
            kind: ContainerKind::Text,
        };
        let first = reader
            .text_list(
                &address,
                None,
                MergeReadPagination {
                    num_items: 64,
                    cursor: None,
                },
            )
            .expect("first text page");
        let second = reader
            .text_list(
                &address,
                None,
                MergeReadPagination {
                    num_items: 64,
                    cursor: Some(first.continue_cursor.clone()),
                },
            )
            .expect("second text page");
        let third = reader
            .text_list(
                &address,
                None,
                MergeReadPagination {
                    num_items: 64,
                    cursor: Some(second.continue_cursor.clone()),
                },
            )
            .expect("third text page");

        assert_eq!(first.page[0].text.len(), 64);
        assert_eq!(second.page[0].text.len(), 64);
        assert_eq!(third.page[0].text, "aa");
        assert!(!first.is_done);
        assert!(!second.is_done);
        assert!(third.is_done);
        assert!(third.continue_cursor.is_empty());
        let offsets = first
            .page
            .into_iter()
            .chain(second.page)
            .chain(third.page)
            .flat_map(|run| run.scalar_ids)
            .map(|id| id.scalar_offset)
            .collect::<Vec<_>>();
        assert_eq!(offsets, (0..130).collect::<Vec<_>>());
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "the complete document reader exercise keeps every cross-container identity in one fixture"
    )]
    fn doc_reader_wraps_map_tree_text_identities_and_splits_unicode_runs() {
        let actor = [1; 16];
        let tree = operation(actor, 0, 0);
        let text = operation(actor, 0, 2);
        let text_name = operation_name(actor, 0, 2);
        let mut field = MergeField::default();
        field
            .author(
                MergeFieldKind::Doc,
                actor,
                7,
                &[
                    AuthoredOperation::ContainerCreate { kind: 6 },
                    AuthoredOperation::MapAssign {
                        container: None,
                        key: "outline".to_owned(),
                        value: CanonicalValue::Container {
                            container_id: operation_name(actor, 0, 0),
                            kind: ContainerKind::Tree,
                        },
                    },
                    AuthoredOperation::ContainerCreate { kind: 5 },
                    AuthoredOperation::TreeInsert {
                        container: Some(tree),
                        parent: None,
                        after: None,
                        value: CanonicalValue::Object {
                            entries: vec![ObjectEntry {
                                key: "title".to_owned(),
                                value: CanonicalValue::Container {
                                    container_id: text_name,
                                    kind: ContainerKind::Text,
                                },
                            }],
                        },
                    },
                    AuthoredOperation::TextInsert {
                        container: Some(text),
                        after: None,
                        text: "A😀é".to_owned(),
                    },
                    AuthoredOperation::TextMarkAssign {
                        container: Some(text),
                        scalars: vec![{
                            let mut scalar = [0; 27];
                            scalar[..25].copy_from_slice(&operation(actor, 0, 4));
                            scalar
                        }],
                        key: "bold".to_owned(),
                        value: CanonicalValue::Boolean { value: true },
                        affinity: TextMarkAffinity {
                            start: merge::protocol::MarkBoundaryAffinity::Fixed,
                            end: merge::protocol::MarkBoundaryAffinity::Fixed,
                        },
                    },
                ],
            )
            .expect("producer authors editor group");
        field
            .author(
                MergeFieldKind::Doc,
                actor,
                7,
                &[
                    AuthoredOperation::ContainerCreate { kind: 5 },
                    AuthoredOperation::MapAssign {
                        container: None,
                        key: "discarded".to_owned(),
                        value: CanonicalValue::Container {
                            container_id: operation_name(actor, 1, 0),
                            kind: ContainerKind::Text,
                        },
                    },
                    AuthoredOperation::MapRetract {
                        container: None,
                        key: "discarded".to_owned(),
                    },
                ],
            )
            .expect("producer authors dormant container group");
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 11, [0x55; 32]);
        let map = reader
            .map_get(
                &MergeReadContainer::Root {
                    kind: ContainerKind::Map,
                },
                "outline",
            )
            .expect("root map read")
            .expect("outline entry");
        let MergeReadValue::Container {
            id: tree_id,
            kind: ContainerKind::Tree,
        } = map.value
        else {
            panic!("outline is a tree reference")
        };
        let tree_address = MergeReadContainer::Dynamic {
            id: tree_id,
            kind: ContainerKind::Tree,
        };
        assert_eq!(
            reader.activity(&tree_address).expect("tree activity"),
            Some(ContainerActivity::Active)
        );
        let dormant_address = MergeReadContainer::Dynamic {
            id: reader
                .container_token(
                    &reader
                        .with_engine(|engine| {
                            engine
                                .production_container_id(&operation_name(actor, 1, 0))
                                .map_err(engine_error)
                        })
                        .expect("dormant container identity"),
                )
                .expect("dormant container token"),
            kind: ContainerKind::Text,
        };
        assert_eq!(
            reader.activity(&dormant_address).expect("dormant activity"),
            Some(ContainerActivity::Dormant)
        );
        let mut unknown_id = match &dormant_address {
            MergeReadContainer::Dynamic { id, .. } => id.clone(),
            MergeReadContainer::Root { .. } => unreachable!(),
        };
        *unknown_id.bytes.last_mut().expect("identity ordinal") ^= 0x40;
        unknown_id.key = identity_token_key(&unknown_id.bytes);
        let unknown_address = MergeReadContainer::Dynamic {
            id: unknown_id,
            kind: ContainerKind::Text,
        };
        assert_eq!(reader.activity(&unknown_address).unwrap(), None);
        let tree_page = reader
            .tree_list(
                &tree_address,
                None,
                None,
                MergeReadPagination {
                    num_items: 64,
                    cursor: None,
                },
            )
            .expect("tree list");
        assert!(tree_page.is_done);
        let MergeReadValue::Object { entries } = &tree_page.page[0].value else {
            panic!("tree value is an object")
        };
        let MergeReadValue::Container {
            id: text_id,
            kind: ContainerKind::Text,
        } = &entries[0].value
        else {
            panic!("title is a text reference")
        };
        let text_address = MergeReadContainer::Dynamic {
            id: text_id.clone(),
            kind: ContainerKind::Text,
        };
        let first = reader
            .text_list(
                &text_address,
                None,
                MergeReadPagination {
                    num_items: 2,
                    cursor: None,
                },
            )
            .expect("first text page");
        assert_eq!(first.page[0].text, "A😀");
        assert_eq!(first.page[0].scalar_ids.len(), 2);
        assert!(!first.is_done);

        let mut scalar_anchor = [0; 27];
        scalar_anchor[..25].copy_from_slice(&operation(actor, 0, 4));
        scalar_anchor[25..].copy_from_slice(&1_u16.to_be_bytes());
        let position_value = PositionTokenValue {
            field_lineage_key: scope().lineage_key,
            epoch: scope().epoch,
            container: PositionContainer::Dynamic(text),
            kind: PositionKind::Text,
            parent: None,
            affinity: PositionAffinity::Right,
            anchor: PositionAnchor::Scalar(scalar_anchor),
        };
        let position = scoped_position(&position_value);
        let positioned = reader
            .text_list(
                &text_address,
                Some(&position),
                MergeReadPagination {
                    num_items: 2,
                    cursor: None,
                },
            )
            .expect("positioned text page");
        assert_eq!(positioned.page[0].text, "😀é");
        assert_eq!(
            reader
                .position_locate(&text_address, &position, PositionKind::Text)
                .expect("visible text position locates"),
            (None, 1)
        );
        let scalar_selector = MergeScalarSelector {
            operation_id: first.page[0].scalar_ids[0].operation_id.clone(),
            scalar_offset: 0,
        };
        assert_eq!(
            reader
                .text_mark_get(&text_address, &scalar_selector, "bold")
                .expect("structural scalar selector is accepted")
                .expect("bold mark")
                .key,
            "bold"
        );

        let tree_position_value = PositionTokenValue {
            field_lineage_key: scope().lineage_key,
            epoch: scope().epoch,
            container: PositionContainer::Dynamic(tree),
            kind: PositionKind::Tree,
            parent: None,
            affinity: PositionAffinity::Left,
            anchor: PositionAnchor::Position(operation(actor, 0, 3)),
        };
        assert_eq!(
            reader
                .position_locate(
                    &tree_address,
                    &scoped_position(&tree_position_value),
                    PositionKind::Tree,
                )
                .expect("visible tree position locates")
                .1,
            1
        );

        let mut field_lineage_mismatch = position_value.clone();
        field_lineage_mismatch.field_lineage_key[0] ^= 1;
        let mut stale_epoch = position_value.clone();
        stale_epoch.epoch += 1;
        let mut container_mismatch = position_value.clone();
        container_mismatch.container = PositionContainer::Root;
        let kind_mismatch = PositionTokenValue {
            kind: PositionKind::Sequence,
            affinity: PositionAffinity::Left,
            anchor: PositionAnchor::Position(operation(actor, 0, 3)),
            ..position_value.clone()
        };
        let tree_parent_mismatch = PositionTokenValue {
            parent: Some(operation(actor, 0, 3)),
            ..tree_position_value
        };
        let mut unknown_scalar = [0; 27];
        unknown_scalar[..25].copy_from_slice(&operation(actor, 9, 1));
        let unknown_anchor = PositionTokenValue {
            anchor: PositionAnchor::Scalar(unknown_scalar),
            ..position_value
        };
        let refusals = [
            (
                "field-lineage-mismatch",
                &text_address,
                PositionKind::Text,
                field_lineage_mismatch,
            ),
            (
                "stale-epoch",
                &text_address,
                PositionKind::Text,
                stale_epoch,
            ),
            (
                "container-mismatch",
                &text_address,
                PositionKind::Text,
                container_mismatch,
            ),
            (
                "kind-mismatch",
                &text_address,
                PositionKind::Text,
                kind_mismatch,
            ),
            (
                "tree-parent-mismatch",
                &tree_address,
                PositionKind::Tree,
                tree_parent_mismatch,
            ),
            (
                "unknown-anchor",
                &text_address,
                PositionKind::Text,
                unknown_anchor,
            ),
        ];
        let fixture: Value = serde_json::from_str(include_str!(
            "../../../../protocol/merge/binding/materialized-read.json"
        ))
        .expect("materialized read fixture");
        let expected = fixture["positionRefusals"]
            .as_array()
            .expect("position refusals")
            .iter()
            .map(|value| value.as_str().expect("refusal name"))
            .collect::<std::collections::BTreeSet<_>>();
        let actual = refusals
            .iter()
            .map(|(name, _, _, _)| *name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(actual, expected);
        for (name, address, kind, value) in refusals {
            reader
                .position_locate(address, &scoped_position(&value), kind)
                .expect_err(name);
        }
        let mut wrong_scope_position = position.clone();
        wrong_scope_position.bytes[24] ^= 1;
        wrong_scope_position.key = position_token_key(&wrong_scope_position.bytes);
        assert!(reader
            .text_list(
                &text_address,
                Some(&wrong_scope_position),
                MergeReadPagination {
                    num_items: 2,
                    cursor: None,
                },
            )
            .is_err());
        let sealed_cursor = first.continue_cursor.clone();
        let second = reader
            .text_list(
                &text_address,
                None,
                MergeReadPagination {
                    num_items: 2,
                    cursor: Some(sealed_cursor.clone()),
                },
            )
            .expect("second text page");
        assert_eq!(second.page[0].text, "é");
        assert_eq!(second.page[0].scalar_ids.len(), 1);
        assert!(second.is_done);
        let scalar = second.page[0].scalar_ids[0].clone();
        assert_eq!(
            reader
                .text_get(&text_address, &scalar)
                .expect("scoped scalar get")
                .expect("visible scalar")
                .value,
            "é"
        );
        let mut forged = scalar;
        forged.key.push('x');
        assert!(reader.text_get(&text_address, &forged).is_err());
        let mut forged_cursor = sealed_cursor.clone().into_bytes();
        forged_cursor[8] ^= 1;
        let forged_cursor = String::from_utf8(forged_cursor).unwrap();
        assert!(reader
            .text_list(
                &text_address,
                None,
                MergeReadPagination {
                    num_items: 2,
                    cursor: Some(forged_cursor),
                },
            )
            .is_err());
        let public_lineage_reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 11, [0xed; 32]);
        assert!(public_lineage_reader
            .text_list(
                &text_address,
                None,
                MergeReadPagination {
                    num_items: 2,
                    cursor: Some(sealed_cursor),
                },
            )
            .is_err());
    }
}
