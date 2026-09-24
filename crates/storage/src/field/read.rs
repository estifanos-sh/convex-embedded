use super::project::InertReason;
use super::{MergeField, MergeScalarSelector, MergeToken, ScopedCursor};
use crate::field::{PageStore, TextRoot};
use crate::{MergeFieldKind, StorageError};
use merge::{
    checkpoint::CausalScope,
    engine::{ContainerActivity, Engine, SlotKind, SlotName},
    protocol::{CanonicalValue, ContainerKind},
    token::{
        IdentityKind, IdentityTokenValue, PositionAffinity, PositionAnchor, PositionContainer,
        PositionKind, PositionTokenValue,
    },
    ContainerId, NodeId, OperationId, ScalarId,
};
use serde::{Deserialize, Serialize};

const MAX_PAGE_ITEMS: usize = 64;
pub(crate) const MAX_PAGE_BYTES: usize = 262_144;
const MAX_VALUE_BYTES: usize = 196_608;
const MAX_CURSOR_BYTES: usize = 256;
const CURSOR_DOMAIN: &[u8] = b"convex-embedded/merge/materialized-read-cursor\0";
const BASIS_DOMAIN: &[u8] = b"convex-embedded/merge/contribution-basis\0";

#[derive(Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum MergeReadContainer {
    Root { kind: ContainerKind },
    Dynamic { id: MergeToken, kind: ContainerKind },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum MergeValue {
    Null,
    Boolean { value: bool },
    String { value: String },
    Integer { value: String },
    Float { bits: String },
    Bytes { base64: String },
    Container { id: MergeToken, kind: ContainerKind },
    Array { items: Vec<Self> },
    Object { entries: Vec<MergeObjectEntry> },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct MergeObjectEntry {
    pub(crate) key: String,
    pub(crate) value: MergeValue,
}

/// One operation of the field that renders nothing, and why.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadInertEntry {
    operation_id: MergeToken,
    reason: InertReason,
}

/// One contribution to a cell or map key: its identity, group, payload, and disposition.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadOperationEntry {
    operation_id: MergeToken,
    group_id: MergeToken,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    value: Option<MergeValue>,
    disposition: &'static str,
}

/// A page of a slot's contributions. `basis` seals the snapshot and the whole listing's size, so
/// no page of it can stand for another listing or cut; `total` is that size.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadOperationPage {
    #[serde(flatten)]
    page: MergeReadPage<MergeReadOperationEntry>,
    basis: String,
    total: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadMapEntry {
    key: String,
    operation_id: MergeToken,
    value: MergeValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadSequenceEntry {
    id: MergeToken,
    position_id: MergeToken,
    value: MergeValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadTreeEntry {
    id: MergeToken,
    parent_node_id: Option<MergeToken>,
    position_id: MergeToken,
    value: MergeValue,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadScalarId {
    #[serde(with = "super::author::token_bytes")]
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
/// A maximal span of consecutive scalars carrying the same marks, its scalars named as the runs
/// their insertions wrote them in. A page holds as many runs as its scalars' marks change, so a
/// reader renders styled text from one listing, and a pasted paragraph is one run rather than
/// one identity per character.
pub(crate) struct MergeReadTextRun {
    text: String,
    scalars: Vec<MergeReadScalarRun>,
    marks: Vec<MergeReadTextMark>,
}

/// Consecutive scalars one insertion wrote: `count` of them from `scalar_offset`.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadScalarRun {
    operation_id: MergeToken,
    scalar_offset: u16,
    count: u32,
}

impl MergeReadScalarRun {
    /// The encoded width of one run: its operation, offset, and count.
    const BINDING_BYTES: usize = 25 + 2 + 5;
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadTextMark {
    key: String,
    operation_id: MergeToken,
    value: MergeValue,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MergeReadPagination {
    pub(crate) num_items: usize,
    pub(crate) cursor: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadPage<T> {
    pub(crate) page: Vec<T>,
    pub(crate) is_done: bool,
    pub(crate) continue_cursor: String,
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
    value: MergeValue,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ListArgs {
    pagination_opts: MergeReadPagination,
    #[serde(default)]
    position: Option<MergeToken>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OperationListArgs {
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    id: Option<MergeToken>,
    #[serde(default)]
    scalar_id: Option<MergeScalarSelector>,
    #[serde(default)]
    maximal: bool,
    pagination_opts: MergeReadPagination,
}

/// One operation of the field; a mark names the scalar its disposition is decided on.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OperationArgs {
    id: MergeToken,
    #[serde(default)]
    scalar_id: Option<MergeScalarSelector>,
}

/// The slot a resolving assignment's basis observes: a cell's own, a map key, or one key's marks
/// on every scalar a mark names.
pub(crate) enum BasisSlot {
    Cell,
    Key(String),
    Marks {
        key: String,
        scalars: Vec<MergeScalarSelector>,
    },
}

/// The element or node whose placements a sequence or tree listing names.
enum Placed {
    Element(OperationId),
    Node(NodeId),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReplacementListArgs {
    id: MergeToken,
    #[serde(default)]
    scalar_id: Option<MergeScalarSelector>,
    pagination_opts: MergeReadPagination,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityArgs {
    id: MergeToken,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RangeArgs {
    from: MergeToken,
    to: MergeToken,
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
struct TextMarkListArgs {
    scalar_id: MergeScalarSelector,
    pagination_opts: MergeReadPagination,
}

pub struct MergeMaterializedReadResult(String);

impl MergeMaterializedReadRequest {
    /// Whether a paged text projection answers this request: a root text listed from its start,
    /// or one of its scalars read by identity.
    pub(crate) fn projectable(&self) -> bool {
        self.address.kind == ContainerKind::Text
            && self.address.reference.is_none()
            && (self.method == "get"
                || self.method == "list"
                    && self
                        .args
                        .get("position")
                        .is_none_or(serde_json::Value::is_null))
    }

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

    fn encode<T: serde::Serialize>(value: &T) -> Result<Self, StorageError> {
        serde_json::to_string(value).map(Self).map_err(read_error)
    }
}

pub(crate) struct MergeMaterializedReader<'a> {
    field: Option<&'a MergeField>,
    /// A root text's paged projection, which answers [`projectable`] requests without the field.
    ///
    /// [`projectable`]: MergeMaterializedReadRequest::projectable
    pages: Option<(&'a TextRoot, &'a dyn PageStore)>,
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
            field: Some(field),
            pages: None,
            root_kind,
            scope,
            version,
            cursor_key,
        }
    }

    /// A reader answering from a root text's paged projection alone; any request that needs the
    /// field refuses, and the caller hydrates instead.
    pub(crate) fn paged(
        root: &'a TextRoot,
        store: &'a dyn PageStore,
        scope: CausalScope,
        version: i64,
        cursor_key: [u8; 32],
    ) -> Self {
        Self {
            field: None,
            pages: Some((root, store)),
            root_kind: MergeFieldKind::Text,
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
        match (kind, method.as_str()) {
            (_, "inert.list" | "operation.get" | "operation.replacement.list" | "activity") => {
                self.field_read(&address, &method, args)
            }
            (ContainerKind::Sequence | ContainerKind::Text | ContainerKind::Tree, _) => {
                self.ordered_read(kind, &address, &method, args)
            }
            _ => self.unordered_read(kind, &address, &method, args),
        }
    }

    /// Reads of the field as a whole, or of any container regardless of its kind.
    fn field_read(
        &self,
        address: &MergeReadContainer,
        method: &str,
        args: serde_json::Value,
    ) -> Result<MergeMaterializedReadResult, StorageError> {
        match method {
            "inert.list" => {
                let args = decode_args::<ListArgs>(args)?;
                MergeMaterializedReadResult::encode(
                    &self.inert_list(address, args.pagination_opts)?,
                )
            }
            "operation.get" => {
                let args = decode_args::<OperationArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.operation_get(
                    address,
                    &args.id,
                    args.scalar_id.as_ref(),
                )?)
            }
            "activity" => {
                decode_args::<EmptyArgs>(args)?;
                let activity = self.activity(address)?.map(|activity| match activity {
                    ContainerActivity::Active => "active",
                    ContainerActivity::Dormant => "dormant",
                });
                MergeMaterializedReadResult::encode(&activity)
            }
            "operation.replacement.list" => {
                let args = decode_args::<ReplacementListArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.operation_replacement_list(
                    address,
                    &args.id,
                    args.scalar_id.as_ref(),
                    args.pagination_opts,
                )?)
            }
            _ => Err(read_error(format!("unsupported read {method}"))),
        }
    }

    /// Reads of a cell, count, set, or map.
    fn unordered_read(
        &self,
        kind: ContainerKind,
        address: &MergeReadContainer,
        method: &str,
        args: serde_json::Value,
    ) -> Result<MergeMaterializedReadResult, StorageError> {
        match (kind, method) {
            (kind @ (ContainerKind::Cell | ContainerKind::Map), "operation.list") => {
                MergeMaterializedReadResult::encode(&self.operation_list(
                    address,
                    kind,
                    decode_args::<OperationListArgs>(args)?,
                )?)
            }
            (ContainerKind::Cell, "get") => {
                decode_args::<EmptyArgs>(args)?;
                let value = self.cell_get(address)?.map(|(operation_id, value)| {
                    serde_json::json!({ "operationId": operation_id, "value": value })
                });
                MergeMaterializedReadResult::encode(&value)
            }
            (ContainerKind::Count, "get") => {
                decode_args::<EmptyArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.count_get(address)?)
            }
            (ContainerKind::Set, "has") => {
                let args = decode_args::<ValueArgs>(args)?;
                let value = self.with_engine(|engine| self.input_value(engine, args.value))?;
                MergeMaterializedReadResult::encode(&self.set_has(address, &value)?)
            }
            (ContainerKind::Set, "get") => {
                let args = decode_args::<ValueArgs>(args)?;
                let value = self.with_engine(|engine| self.input_value(engine, args.value))?;
                let entry = self.set_get(address, &value)?.map(|(operation_id, value)| {
                    serde_json::json!({ "operationId": operation_id, "value": value })
                });
                MergeMaterializedReadResult::encode(&entry)
            }
            (ContainerKind::Set, "list") => {
                let args = decode_args::<ListArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.set_list(address, args.pagination_opts)?)
            }
            (ContainerKind::Map, "get") => {
                let args = decode_args::<KeyArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.map_get(address, &args.key)?)
            }
            (ContainerKind::Map, "list") => {
                let args = decode_args::<ListArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.map_list(address, args.pagination_opts)?)
            }
            _ => Err(read_error(format!("unsupported read {kind:?}.{method}"))),
        }
    }

    /// Reads of a sequence, text, or tree.
    fn ordered_read(
        &self,
        kind: ContainerKind,
        address: &MergeReadContainer,
        method: &str,
        args: serde_json::Value,
    ) -> Result<MergeMaterializedReadResult, StorageError> {
        match (kind, method) {
            (
                kind @ (ContainerKind::Sequence | ContainerKind::Text | ContainerKind::Tree),
                "operation.list",
            ) => MergeMaterializedReadResult::encode(&self.operation_list(
                address,
                kind,
                decode_args::<OperationListArgs>(args)?,
            )?),
            (
                kind @ (ContainerKind::Sequence | ContainerKind::Text | ContainerKind::Tree),
                "position.capture",
            ) => MergeMaterializedReadResult::encode(&self.position_capture(address, args, kind)?),
            (ContainerKind::Sequence, "get") => {
                let args = decode_args::<IdentityArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.sequence_get(address, &args.id)?)
            }
            (ContainerKind::Sequence, "list") => {
                let args = decode_args::<ListArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.sequence_list(
                    address,
                    args.position.as_ref(),
                    args.pagination_opts,
                )?)
            }
            (ContainerKind::Sequence, "range") => {
                let args = decode_args::<RangeArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.sequence_range(address, &args)?)
            }
            (ContainerKind::Text, "range") => {
                let args = decode_args::<RangeArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.text_range(address, &args)?)
            }
            (ContainerKind::Tree, "get") => {
                let args = decode_args::<IdentityArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.tree_get(address, &args.id)?)
            }
            (ContainerKind::Tree, "list") => {
                let args = decode_args::<TreeListArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.tree_list(
                    address,
                    args.parent_node_id.as_ref(),
                    args.position.as_ref(),
                    args.pagination_opts,
                )?)
            }
            (ContainerKind::Text, "get") => {
                let args = decode_args::<TextIdentityArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.text_get(address, &args.id)?)
            }
            (ContainerKind::Text, "list") => {
                let args = decode_args::<ListArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.text_list(
                    address,
                    args.position.as_ref(),
                    args.pagination_opts,
                )?)
            }
            (ContainerKind::Text, "mark.list") => {
                let args = decode_args::<TextMarkListArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.text_mark_list(
                    address,
                    &args.scalar_id,
                    args.pagination_opts,
                )?)
            }
            _ => Err(read_error(format!("unsupported read {kind:?}.{method}"))),
        }
    }

    pub(crate) fn activity(
        &self,
        address: &MergeReadContainer,
    ) -> Result<Option<ContainerActivity>, StorageError> {
        self.with_engine(|engine| match address {
            MergeReadContainer::Root { kind } => {
                if engine.container("").kind() != Some(*kind) {
                    return Err(read_error("container kind mismatch"));
                }
                Ok(engine.container("").activity())
            }
            MergeReadContainer::Dynamic { id, kind } => {
                let identity = self.checked_identity(id, IdentityKind::Container)?;
                let container = identity.container_id().map_err(read_error)?;
                let Some(name) = engine.names().container(&container) else {
                    return Ok(None);
                };
                if engine.container(name).kind() != Some(*kind) {
                    return Err(read_error("container kind mismatch"));
                }
                Ok(engine.container(name).activity())
            }
        })
    }

    pub(crate) fn cell_get(
        &self,
        address: &MergeReadContainer,
    ) -> Result<Option<(MergeToken, MergeValue)>, StorageError> {
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Cell)?;
            engine
                .materialized()
                .cell(container)
                .ok_or_else(|| read_error("cell is not active"))?
                .map(|entry| {
                    let value = self.value(Some(engine), entry.value)?;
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
                .materialized()
                .count(container)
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
            engine
                .materialized()
                .set_contains(container, value)
                .ok_or_else(|| read_error("set is not active"))
        })
    }

    /// The member with the live add a requirement names it by, or `None` when no add is live.
    pub(crate) fn set_get(
        &self,
        address: &MergeReadContainer,
        member: &CanonicalValue,
    ) -> Result<Option<(MergeToken, MergeValue)>, StorageError> {
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Set)?;
            engine
                .materialized()
                .set_entry(container, member)
                .ok_or_else(|| read_error("set is not active"))?
                .map(|entry| {
                    Ok((
                        self.operation_token(&required(
                            entry.production_operation_id,
                            &entry.operation_id,
                        )?)?,
                        self.value(Some(engine), member.clone())?,
                    ))
                })
                .transpose()
        })
    }

    pub(crate) fn set_list(
        &self,
        address: &MergeReadContainer,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeValue>, StorageError> {
        self.with_engine(|engine| {
            let (container, selector) = self.resolve_kind(engine, address, ContainerKind::Set)?;
            let materialized = engine.materialized();
            let (length, _) = materialized
                .set_page(container, 0, 0)
                .ok_or_else(|| read_error("set is not active"))?;
            self.window(
                &format!("{selector}:set.list"),
                length,
                pagination,
                |offset, limit| {
                    let (_, values) = materialized
                        .set_page(container, offset, limit)
                        .ok_or_else(|| read_error("set is not active"))?;
                    Ok(values
                        .into_iter()
                        .map(|value| self.value(Some(engine), value))
                        .collect())
                },
            )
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
                .materialized()
                .map_entry(container, key)
                .ok_or_else(|| read_error("map is not active"))?
                .map(|entry| self.map_entry(engine, entry).and_then(checked_result))
                .transpose()
        })
    }

    /// Every inert operation of the field, a page at a time. Only the root names the field.
    pub(crate) fn inert_list(
        &self,
        address: &MergeReadContainer,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadInertEntry>, StorageError> {
        let MergeReadContainer::Root { .. } = address else {
            return Err(read_error(
                "inert operations are listed for the field's root",
            ));
        };
        let entries = self
            .field
            .ok_or_else(|| read_error("a paged projection answers only a root text list"))?
            .inert(self.root_kind)?
            .into_iter()
            .map(|(raw_identity, reason)| {
                let bytes = IdentityTokenValue {
                    kind: IdentityKind::Operation,
                    field_lineage_key: self.scope.lineage_key,
                    epoch: self.scope.epoch,
                    raw_identity,
                }
                .encode()
                .map_err(read_error)?
                .to_vec();
                Ok(MergeReadInertEntry {
                    operation_id: MergeToken {
                        key: IdentityTokenValue::key(&bytes),
                        bytes,
                    },
                    reason,
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        self.page("root:inert.list", entries, pagination)
    }

    /// One operation of the field, when it is a contribution a slot holds now; a mark is read on
    /// the one scalar `scalar` names. Only the root names the field.
    fn operation_get(
        &self,
        address: &MergeReadContainer,
        id: &MergeToken,
        scalar: Option<&MergeScalarSelector>,
    ) -> Result<Option<MergeReadOperationEntry>, StorageError> {
        let (operation, scalar) = self.operation_slot(address, id, scalar)?;
        self.with_engine(|engine| {
            let materialized = engine.materialized();
            Self::slotted(materialized.slot_kind(&operation), scalar.as_deref())?;
            materialized
                .contribution(&operation, scalar.as_deref())
                .map(|entry| self.operation_entry(engine, entry).and_then(checked_result))
                .transpose()
        })
    }

    /// The operation a root read names, and the engine's name for the scalar a mark is read on.
    fn operation_slot(
        &self,
        address: &MergeReadContainer,
        id: &MergeToken,
        scalar: Option<&MergeScalarSelector>,
    ) -> Result<(OperationId, Option<String>), StorageError> {
        let MergeReadContainer::Root { .. } = address else {
            return Err(read_error("operations are read through the field's root"));
        };
        let operation = self
            .checked_identity(id, IdentityKind::Operation)?
            .operation_id()
            .map_err(read_error)?;
        let scalar = scalar
            .map(|scalar| scalar_name(&self.checked_scalar_selector(scalar)?))
            .transpose()?;
        Ok((operation, scalar))
    }

    /// A mark has no disposition apart from a scalar, and nothing else is read on one.
    fn slotted(kind: Option<SlotKind>, scalar: Option<&str>) -> Result<(), StorageError> {
        match (kind, scalar) {
            (Some(SlotKind::Unslotted), _) => Err(read_error(
                "operation contributes to no cell, map key, placement, or mark",
            )),
            (Some(SlotKind::Mark), None) => Err(read_error(
                "a mark's disposition is decided per scalar: name the scalar",
            )),
            (Some(SlotKind::Slot), Some(_)) => Err(read_error("only a mark is read on a scalar")),
            _ => Ok(()),
        }
    }

    /// The contributions that directly replaced one, a page at a time; a mark's are those on the
    /// one scalar `scalar` names. Only the root names the field.
    fn operation_replacement_list(
        &self,
        address: &MergeReadContainer,
        id: &MergeToken,
        scalar: Option<&MergeScalarSelector>,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadOperationEntry>, StorageError> {
        let (operation, scalar) = self.operation_slot(address, id, scalar)?;
        let selector = match &scalar {
            Some(scalar) => format!(
                "root:operation.replacement.list:{}:{}:{scalar}",
                id.key,
                scalar.len()
            ),
            None => format!("root:operation.replacement.list:{}", id.key),
        };
        self.with_engine(|engine| {
            let materialized = engine.materialized();
            Self::slotted(materialized.slot_kind(&operation), scalar.as_deref())?;
            let (total, _) = materialized
                .replacers(&operation, scalar.as_deref(), 0, 0)
                .ok_or_else(|| read_error("operation is no contribution a slot holds"))?;
            self.window(&selector, total, pagination, |offset, limit| {
                let (_, entries) = materialized
                    .replacers(&operation, scalar.as_deref(), offset, limit)
                    .ok_or_else(|| read_error("operation is no contribution a slot holds"))?;
                Ok(entries
                    .into_iter()
                    .map(|entry| self.operation_entry(engine, entry))
                    .collect())
            })
        })
    }

    /// The contributions to one slot, or only the maximal ones, a page at a time: a cell's own, a
    /// map key's, an element's or node's placements, or one text scalar's marks on a key.
    fn operation_list(
        &self,
        address: &MergeReadContainer,
        kind: ContainerKind,
        args: OperationListArgs,
    ) -> Result<MergeReadOperationPage, StorageError> {
        let OperationListArgs {
            key,
            id,
            scalar_id,
            maximal,
            pagination_opts,
        } = args;
        if key.is_some() != matches!(kind, ContainerKind::Map | ContainerKind::Text)
            || id.is_some() != matches!(kind, ContainerKind::Sequence | ContainerKind::Tree)
            || scalar_id.is_some() != (kind == ContainerKind::Text)
        {
            return Err(read_error(
                "a map lists one key's contributions, a sequence or tree one element's or node's \
                 placements, a text one scalar's marks on one key, and a cell its own",
            ));
        }
        let placed = id.as_ref().map(|id| self.placed(kind, id)).transpose()?;
        let scalar = scalar_id
            .as_ref()
            .map(|scalar| scalar_name(&self.checked_scalar_selector(scalar)?))
            .transpose()?;
        self.with_engine(|engine| {
            let (container, selector) = self.resolve_kind(engine, address, kind)?;
            let materialized = engine.materialized();
            let named = match &placed {
                Some(Placed::Element(element)) => Some(
                    engine
                        .names()
                        .operation(element.as_bytes())
                        .ok_or_else(|| read_error("unknown element"))?
                        .to_owned(),
                ),
                Some(Placed::Node(node)) => Some(
                    engine
                        .names()
                        .node(node)
                        .ok_or_else(|| read_error("unknown node"))?
                        .to_owned(),
                ),
                None => key,
            };
            let slot = match (&scalar, named.as_deref()) {
                (Some(scalar), Some(key)) => SlotName::Mark { scalar, key },
                (None, Some(key)) => SlotName::Key(key),
                _ => SlotName::Cell,
            };
            let (total, _) = materialized
                .contributions(container, slot, maximal, 0, 0)
                .ok_or_else(|| read_error("container is not active"))?;
            let (sealed, count) = Self::basis_parts(engine, container, &selector, slot)?;
            let listed = match slot {
                SlotName::Cell => "0:".to_owned(),
                SlotName::Key(key) => format!("{}:{key}", key.len()),
                SlotName::Mark { scalar, key } => format!("{}:{scalar}:{key}", scalar.len()),
            };
            let selector = format!("{selector}:operation.list:{maximal}:{listed}");
            let page = self.window(&selector, total, pagination_opts, |offset, limit| {
                let (_, entries) = materialized
                    .contributions(container, slot, maximal, offset, limit)
                    .ok_or_else(|| read_error("container is not active"))?;
                Ok(entries
                    .into_iter()
                    .map(|entry| self.operation_entry(engine, entry))
                    .collect())
            })?;
            Ok(MergeReadOperationPage {
                page,
                basis: self
                    .basis_codec()
                    .encode(&sealed, count)
                    .map_err(read_error)?,
                total: total.to_string(),
            })
        })
    }

    fn placed(&self, kind: ContainerKind, id: &MergeToken) -> Result<Placed, StorageError> {
        Ok(if kind == ContainerKind::Tree {
            Placed::Node(
                self.checked_identity(id, IdentityKind::Node)?
                    .node_id()
                    .map_err(read_error)?,
            )
        } else {
            Placed::Element(
                *self
                    .checked_identity(id, IdentityKind::Element)?
                    .element_id()
                    .map_err(read_error)?
                    .operation(),
            )
        })
    }

    fn operation_entry(
        &self,
        engine: &Engine,
        entry: merge::engine::MaterializedContribution,
    ) -> Result<MergeReadOperationEntry, StorageError> {
        let operation = required(entry.production_operation_id, &entry.operation_id)?;
        Ok(MergeReadOperationEntry {
            operation_id: self.operation_token(&operation)?,
            group_id: super::group_token(self.scope, &operation.group())?,
            key: entry.key,
            value: entry
                .value
                .map(|value| self.value(Some(engine), value))
                .transpose()?,
            disposition: entry.disposition.name(),
        })
    }

    pub(crate) fn map_list(
        &self,
        address: &MergeReadContainer,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadMapEntry>, StorageError> {
        self.with_engine(|engine| {
            let (container, selector) = self.resolve_kind(engine, address, ContainerKind::Map)?;
            let materialized = engine.materialized();
            let (length, _) = materialized
                .map_page(container, 0, 0)
                .ok_or_else(|| read_error("map is not active"))?;
            self.window(
                &format!("{selector}:map.list"),
                length,
                pagination,
                |offset, limit| {
                    let (_, entries) = materialized
                        .map_page(container, offset, limit)
                        .ok_or_else(|| read_error("map is not active"))?;
                    Ok(entries
                        .into_iter()
                        .map(|entry| self.map_entry(engine, entry))
                        .collect())
                },
            )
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
            let element = engine
                .names()
                .operation(wanted.operation().as_bytes())
                .unwrap_or_default();
            engine
                .materialized()
                .sequence_entry(container, element)
                .ok_or_else(|| read_error("sequence is not active"))?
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
            let materialized = engine.materialized();
            let (total, _) = materialized
                .sequence_page(container, 0, 0)
                .ok_or_else(|| read_error("sequence is not active"))?;
            self.window(
                &format!("{selector}:sequence.list:{position_selector}"),
                total.saturating_sub(start),
                pagination,
                |offset, limit| {
                    let (_, entries) = materialized
                        .sequence_page(container, start + offset, limit)
                        .ok_or_else(|| read_error("sequence is not active"))?;
                    Ok(entries
                        .into_iter()
                        .map(|entry| self.sequence_entry(engine, entry))
                        .collect())
                },
            )
        })
    }

    /// The placements of the elements between two captured positions, in order: what a range
    /// requirement observes. More than a page of members is refused rather than cut short.
    fn sequence_range(
        &self,
        address: &MergeReadContainer,
        range: &RangeArgs,
    ) -> Result<Vec<MergeToken>, StorageError> {
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Sequence)?;
            let (start, end) =
                self.range_bounds(engine, address, container, PositionKind::Sequence, range)?;
            engine
                .materialized()
                .sequence_page(container, start, end - start)
                .ok_or_else(|| read_error("sequence is not active"))?
                .1
                .into_iter()
                .map(|entry| {
                    self.token(
                        IdentityKind::Position,
                        required(entry.production_position_id, &entry.position_id)?.operation(),
                    )
                })
                .collect()
        })
    }

    /// The scalars shown between two captured positions, in order.
    fn text_range(
        &self,
        address: &MergeReadContainer,
        range: &RangeArgs,
    ) -> Result<Vec<MergeReadScalarId>, StorageError> {
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Text)?;
            let (start, end) =
                self.range_bounds(engine, address, container, PositionKind::Text, range)?;
            engine
                .materialized()
                .text_scalars(container, start)
                .ok_or_else(|| read_error("text is not active"))?
                .take(end - start)
                .map(|scalar| {
                    self.scalar_id(required(scalar.production_scalar_id, &scalar.scalar_id)?)
                })
                .collect()
        })
    }

    fn range_bounds(
        &self,
        engine: &Engine,
        address: &MergeReadContainer,
        container: &str,
        kind: PositionKind,
        range: &RangeArgs,
    ) -> Result<(usize, usize), StorageError> {
        let at = |token| {
            self.position_start(engine, address, container, (None, None), kind, Some(token))
        };
        let (start, end) = (at(&range.from)?, at(&range.to)?);
        if start > end {
            return Err(read_error("range boundaries are reversed"));
        }
        if end - start > merge::MAX_RANGE_MEMBERS {
            return Err(read_error("range exceeds its member bound"));
        }
        Ok((start, end))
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
            let tree = engine
                .materialized()
                .tree_read(container)
                .ok_or_else(|| read_error("tree is not active"))?;
            tree.get(&wanted)
                .map(|entry| {
                    self.tree_entry(engine, entry.into_owned())
                        .and_then(checked_result)
                })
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
        let parent_selector = parent.map_or("root", |value| value.key.as_str());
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
                        .names()
                        .node(parent)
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
            let tree = engine
                .materialized()
                .tree_read(container)
                .ok_or_else(|| read_error("tree is not active"))?;
            let length = tree.list(parent_name.as_deref(), start).len();
            let selector = format!("{selector}:tree.list:{parent_selector}:{position_selector}");
            if pagination.num_items == 0 || pagination.num_items > MAX_PAGE_ITEMS {
                return Err(read_error("page item bound is invalid"));
            }
            let offset = self.page_offset(&selector, pagination.cursor, length)?;
            self.page_from(
                &selector,
                length,
                offset,
                pagination.num_items,
                tree.list(parent_name.as_deref(), start.saturating_add(offset))
                    .map(|entry| self.tree_entry(engine, entry.into_owned())),
            )
        })
    }

    pub(crate) fn text_get(
        &self,
        address: &MergeReadContainer,
        id: &MergeReadScalarId,
    ) -> Result<Option<MergeReadTextScalar>, StorageError> {
        let id = self.checked_scalar_id(id)?;
        let scalar = match (self.pages, address) {
            (Some((root, store)), MergeReadContainer::Root { .. }) => {
                root.scalar(store, &scalar_name(&id)?)?
            }
            _ => self.with_engine(|engine| {
                let (container, _) = self.resolve_kind(engine, address, ContainerKind::Text)?;
                engine
                    .materialized()
                    .text_scalar(container, &scalar_name(&id)?)
                    .ok_or_else(|| read_error("text is not active"))
            })?,
        };
        scalar
            .map(|scalar| self.text_scalar(&scalar).and_then(checked_result))
            .transpose()
    }

    pub(crate) fn text_list(
        &self,
        address: &MergeReadContainer,
        position: Option<&MergeToken>,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadTextRun>, StorageError> {
        if pagination.num_items == 0 || pagination.num_items > MAX_PAGE_ITEMS {
            return Err(read_error("page item bound is invalid"));
        }
        if let (Some((root, store)), MergeReadContainer::Root { .. }, None) =
            (self.pages, address, position)
        {
            let selector = "root:text.list:start";
            let length = root.length();
            let offset = self.page_offset(selector, pagination.cursor, length)?;
            return self.text_page(
                selector,
                length,
                offset,
                pagination.num_items,
                root.scalars(store, offset),
                |marks| self.text_marks(None, marks),
            );
        }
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
            let materialized = engine.materialized();
            let length = materialized
                .text_length(container)
                .ok_or_else(|| read_error("text is not active"))?
                .saturating_sub(start);
            let selector = format!("{selector}:text.list:{position_selector}");
            let offset = self.page_offset(&selector, pagination.cursor, length)?;
            let scalars = materialized
                .text_scalars(container, start + offset)
                .ok_or_else(|| read_error("text is not active"))?;
            self.text_page(
                &selector,
                length,
                offset,
                pagination.num_items,
                scalars.map(Ok),
                |marks| self.text_marks(Some(engine), marks),
            )
        })
    }

    /// One page of text runs from the scalars at `offset` onward, whether the materialized engine
    /// or a paged projection streams them: one loop, so both answer byte for byte alike.
    fn text_page(
        &self,
        selector: &str,
        length: usize,
        offset: usize,
        num_items: usize,
        scalars: impl Iterator<Item = Result<merge::engine::MaterializedTextScalar, StorageError>>,
        marks: impl Fn(
            &[merge::engine::MaterializedTextMark],
        ) -> Result<Vec<MergeReadTextMark>, StorageError>,
    ) -> Result<MergeReadPage<MergeReadTextRun>, StorageError> {
        // A page holds `num_items` runs within the byte bound. The bound is kept with a running
        // estimate that never undercounts the encoding — the text as UTF-8, a fixed width per
        // scalar run, the marks once per run — so a long run costs its length once, not once per
        // scalar it grows by.
        let mut runs: Vec<MergeReadTextRun> = Vec::new();
        let mut open: Option<MergeReadTextRun> = None;
        let mut run_marks: Option<Vec<merge::engine::MaterializedTextMark>> = None;
        let mut span: Option<(OperationId, u16, u32)> = None;
        let mut bytes = 0;
        let mut next = offset;
        for scalar in scalars {
            let scalar = scalar?;
            let run = match &mut open {
                Some(run) if run_marks.as_deref() == Some(scalar.marks.as_slice()) => run,
                slot => {
                    if let Some(closed) = slot.take() {
                        runs.push(closed);
                    }
                    if runs.len() == num_items {
                        break;
                    }
                    span = None;
                    let mut opened = MergeReadTextRun {
                        text: String::new(),
                        scalars: Vec::new(),
                        marks: marks(&scalar.marks)?,
                    };
                    bytes += opened.binding_bytes()?.len();
                    opened.text.reserve(64);
                    run_marks = Some(scalar.marks.clone());
                    slot.insert(opened)
                }
            };
            // A scalar that continues the span before it costs its character alone; only a span's
            // first scalar has its operation encoded as a token.
            let id = required(scalar.production_scalar_id, &scalar.scalar_id)?;
            let extends = span.as_ref().is_some_and(|(operation, offset, count)| {
                *operation == id.operation_id
                    && u32::from(*offset) + *count == u32::from(id.scalar_offset)
            });
            let cost = scalar.value.len_utf8()
                + if extends {
                    0
                } else {
                    MergeReadScalarRun::BINDING_BYTES
                };
            if bytes + cost > MAX_PAGE_BYTES {
                break;
            }
            bytes += cost;
            run.text.push(scalar.value);
            match (&mut span, run.scalars.last_mut()) {
                (Some((_, _, count)), Some(last)) if extends => {
                    *count += 1;
                    last.count += 1;
                }
                _ => {
                    run.scalars.push(MergeReadScalarRun {
                        operation_id: self.operation_token(&id.operation_id)?,
                        scalar_offset: id.scalar_offset,
                        count: 1,
                    });
                    span = Some((id.operation_id, id.scalar_offset, 1));
                }
            }
            next += 1;
        }
        runs.extend(open.filter(|run| !run.scalars.is_empty()));
        let is_done = next == length;
        if !is_done && runs.is_empty() {
            return Err(read_error("one text scalar exceeds the page byte bound"));
        }
        Ok(MergeReadPage {
            page: runs,
            is_done,
            continue_cursor: if is_done {
                String::new()
            } else {
                self.encode_cursor(selector, next)?
            },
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
            Self::capture_anchor(
                engine,
                container,
                position_kind,
                parent_id.as_ref(),
                index,
                affinity,
            )
        })?;
        let container = self.position_container(address)?;
        let bytes = PositionTokenValue {
            field_lineage_key: self.scope.lineage_key,
            epoch: self.scope.epoch,
            container,
            kind: position_kind,
            parent,
            affinity,
            anchor,
        }
        .encode()
        .map_err(read_error)?;
        Ok(MergeToken {
            key: PositionTokenValue::key(&bytes),
            bytes,
        })
    }

    fn position_container(
        &self,
        address: &MergeReadContainer,
    ) -> Result<PositionContainer, StorageError> {
        let token = match address {
            MergeReadContainer::Root { .. } => None,
            MergeReadContainer::Dynamic { id, .. } => Some(id),
        };
        MergeToken::position_container(self.scope, token).map_err(read_error)
    }

    fn capture_anchor(
        engine: &Engine,
        container: &str,
        position_kind: PositionKind,
        parent_id: Option<&NodeId>,
        index: u64,
        affinity: PositionAffinity,
    ) -> Result<PositionAnchor, StorageError> {
        match position_kind {
            PositionKind::Sequence => {
                let materialized = engine.materialized();
                let (length, _) = materialized
                    .sequence_page(container, 0, 0)
                    .ok_or_else(|| read_error("sequence is not active"))?;
                capture_anchor(length, index, affinity, |at| {
                    let (_, page) = materialized
                        .sequence_page(container, at, 1)
                        .ok_or_else(|| read_error("sequence is not active"))?;
                    let entry = page
                        .first()
                        .ok_or_else(|| read_error("position capture index is invalid"))?;
                    let id = required(entry.production_position_id, &entry.position_id)?;
                    Ok(PositionAnchor::Position(*id.operation().as_bytes()))
                })
            }
            PositionKind::Text => {
                let materialized = engine.materialized();
                let length = materialized
                    .text_length(container)
                    .ok_or_else(|| read_error("text is not active"))?;
                capture_anchor(length, index, affinity, |at| {
                    let entry = materialized
                        .text_scalar_at(container, at)
                        .flatten()
                        .ok_or_else(|| read_error("position capture index is invalid"))?;
                    let id = required(entry.production_scalar_id, &entry.scalar_id)?;
                    let mut bytes = [0; 27];
                    bytes[..25].copy_from_slice(id.operation_id.as_bytes());
                    bytes[25..].copy_from_slice(&id.scalar_offset.to_be_bytes());
                    Ok(PositionAnchor::Scalar(bytes))
                })
            }
            PositionKind::Tree => {
                let _parent_name = parent_id
                    .as_ref()
                    .map(|parent| {
                        engine
                            .names()
                            .node(parent)
                            .ok_or_else(|| read_error("unknown tree parent"))
                    })
                    .transpose()?;
                let entries = engine
                    .materialized()
                    .tree(container)
                    .ok_or_else(|| read_error("tree is not active"))?
                    .into_iter()
                    .filter(|entry| entry.production_parent_node_id.as_ref() == parent_id)
                    .collect::<Vec<_>>();
                capture_anchor(entries.len(), index, affinity, |at| {
                    let entry = &entries[at];
                    let id = required(entry.production_position_id, &entry.position_id)?;
                    Ok(PositionAnchor::Position(*id.operation().as_bytes()))
                })
            }
        }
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
        let value = token
            .position(self.scope, &self.position_container(address)?, kind)
            .map_err(read_error)?;
        if value.parent != parent.1 {
            return Err(read_error("position tree parent differs"));
        }
        engine
            .materialized()
            .position_token_index(container, parent.0, &value)
            .map_err(engine_error)?
            .ok_or_else(|| read_error("ordered container is not active"))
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
            let marked = engine
                .materialized()
                .text_marked_scalar(container, &scalar_name(&scalar)?)
                .ok_or_else(|| read_error("text is not active"))?;
            let marks = self.text_marks(
                Some(engine),
                marked
                    .as_ref()
                    .map_or(&[][..], |entry| entry.marks.as_slice()),
            )?;
            self.page(&format!("{selector}:text.mark.list"), marks, pagination)
        })
    }

    fn with_engine<T>(
        &self,
        read: impl FnOnce(&Engine) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.field
            .ok_or_else(|| read_error("a paged projection answers only a root text list"))?
            .with_materialized_engine(self.root_kind, read)
    }

    fn resolve<'engine>(
        &self,
        engine: &'engine Engine,
        address: &MergeReadContainer,
    ) -> Result<(&'engine str, String), StorageError> {
        match address {
            MergeReadContainer::Root { kind } => {
                if engine.container("").kind() != Some(*kind) {
                    return Err(read_error("container kind mismatch"));
                }
                Ok(("", "root".to_owned()))
            }
            MergeReadContainer::Dynamic { id, kind } => {
                let identity = self.checked_identity(id, IdentityKind::Container)?;
                let container = identity.container_id().map_err(read_error)?;
                let name = engine
                    .names()
                    .container(&container)
                    .ok_or_else(|| read_error("unknown container"))?;
                if engine.container(name).kind() != Some(*kind) {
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
        if engine.container(container).kind() != Some(expected) {
            return Err(read_error("container kind mismatch"));
        }
        Ok((container, selector))
    }

    fn checked_identity(
        &self,
        token: &MergeToken,
        kind: IdentityKind,
    ) -> Result<IdentityTokenValue, StorageError> {
        token.identity(self.scope, kind).map_err(read_error)
    }

    fn checked_scalar_id(&self, scalar: &MergeReadScalarId) -> Result<ScalarId, StorageError> {
        let result = self.checked_scalar_selector(&MergeScalarSelector {
            operation_id: scalar.operation_id.clone(),
            scalar_offset: scalar.scalar_offset,
        })?;
        let expected_bytes =
            IdentityTokenValue::scalar(&scalar.operation_id.bytes, scalar.scalar_offset)
                .map_err(read_error)?;
        let expected_key =
            IdentityTokenValue::scalar_key(&scalar.operation_id.bytes, scalar.scalar_offset)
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

    /// A materialized value for the binding. A container reference needs the engine that names
    /// it; without one the read refuses, and a projection-backed read falls back to hydrating.
    fn value(
        &self,
        engine: Option<&Engine>,
        value: CanonicalValue,
    ) -> Result<MergeValue, StorageError> {
        let value = match value {
            CanonicalValue::Null => MergeValue::Null,
            CanonicalValue::Boolean { value } => MergeValue::Boolean { value },
            CanonicalValue::String { value } => MergeValue::String { value },
            CanonicalValue::Integer { value } => MergeValue::Integer { value },
            CanonicalValue::Float { bits } => MergeValue::Float { bits },
            CanonicalValue::Bytes { base64 } => MergeValue::Bytes { base64 },
            CanonicalValue::Container { container_id, kind } => {
                let id = engine
                    .ok_or_else(|| {
                        read_error("a container reference needs the materialized field")
                    })?
                    .container(&container_id)
                    .identity()
                    .map_err(engine_error)?;
                MergeValue::Container {
                    id: self.container_token(&id)?,
                    kind,
                }
            }
            CanonicalValue::Array { items } => MergeValue::Array {
                items: items
                    .into_iter()
                    .map(|item| self.value(engine, item))
                    .collect::<Result<_, _>>()?,
            },
            CanonicalValue::Object { entries } => MergeValue::Object {
                entries: entries
                    .into_iter()
                    .map(|entry| {
                        Ok(MergeObjectEntry {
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
        value: MergeValue,
    ) -> Result<CanonicalValue, StorageError> {
        let value = self.input_value_at(engine, value, 0)?;
        value.validate().map_err(read_error)?;
        Ok(value)
    }

    fn input_value_at(
        &self,
        engine: &Engine,
        value: MergeValue,
        depth: usize,
    ) -> Result<CanonicalValue, StorageError> {
        if depth > 16 {
            return Err(read_error("value nesting exceeds limit"));
        }
        Ok(match value {
            MergeValue::Null => CanonicalValue::Null,
            MergeValue::Boolean { value } => CanonicalValue::Boolean { value },
            MergeValue::String { value } => CanonicalValue::String { value },
            MergeValue::Integer { value } => CanonicalValue::Integer { value },
            MergeValue::Float { bits } => CanonicalValue::Float { bits },
            MergeValue::Bytes { base64 } => CanonicalValue::Bytes { base64 },
            MergeValue::Container { id, kind } => {
                let identity = self.checked_identity(&id, IdentityKind::Container)?;
                let container = identity.container_id().map_err(read_error)?;
                let container_id = engine
                    .names()
                    .container(&container)
                    .ok_or_else(|| read_error("unknown container"))?;
                if engine.container(container_id).kind() != Some(kind) {
                    return Err(read_error("container kind mismatch"));
                }
                CanonicalValue::Container {
                    container_id: container_id.to_owned(),
                    kind,
                }
            }
            MergeValue::Array { items } => CanonicalValue::Array {
                items: items
                    .into_iter()
                    .map(|item| self.input_value_at(engine, item, depth + 1))
                    .collect::<Result<_, _>>()?,
            },
            MergeValue::Object { entries } => CanonicalValue::Object {
                entries: entries
                    .into_iter()
                    .map(|entry| {
                        Ok(merge::protocol::ObjectEntry {
                            key: entry.key,
                            value: self.input_value_at(engine, entry.value, depth + 1)?,
                        })
                    })
                    .collect::<Result<_, StorageError>>()?,
            },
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
            value: self.value(Some(engine), entry.value)?,
        })
    }

    fn sequence_entry(
        &self,
        engine: &Engine,
        entry: merge::engine::MaterializedSequenceEntry,
    ) -> Result<MergeReadSequenceEntry, StorageError> {
        Ok(MergeReadSequenceEntry {
            id: self.token(
                IdentityKind::Element,
                required(entry.production_element_id, &entry.element_id)?.operation(),
            )?,
            position_id: self.token(
                IdentityKind::Position,
                required(entry.production_position_id, &entry.position_id)?.operation(),
            )?,
            value: self.value(Some(engine), entry.value)?,
        })
    }

    fn tree_entry(
        &self,
        engine: &Engine,
        entry: merge::engine::MaterializedTreeEntry,
    ) -> Result<MergeReadTreeEntry, StorageError> {
        let parent_node_id = match (entry.parent_node_id, entry.production_parent_node_id) {
            (None, None) => None,
            (Some(_), Some(parent)) => Some(self.token(IdentityKind::Node, parent.operation())?),
            (raw, _) => return Err(read_error(format!("missing production identity {raw:?}"))),
        };
        Ok(MergeReadTreeEntry {
            id: self.token(
                IdentityKind::Node,
                required(entry.production_node_id, &entry.node_id)?.operation(),
            )?,
            parent_node_id,
            position_id: self.token(
                IdentityKind::Position,
                required(entry.production_position_id, &entry.position_id)?.operation(),
            )?,
            value: self.value(Some(engine), entry.value)?,
        })
    }

    fn text_marks(
        &self,
        engine: Option<&Engine>,
        marks: &[merge::engine::MaterializedTextMark],
    ) -> Result<Vec<MergeReadTextMark>, StorageError> {
        marks
            .iter()
            .map(|mark| {
                Ok(MergeReadTextMark {
                    key: mark.key.clone(),
                    operation_id: self.operation_token(&required(
                        mark.production_operation_id,
                        &mark.operation_id,
                    )?)?,
                    value: self.value(engine, mark.value.clone())?,
                })
            })
            .collect()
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
        self.window(selector, values.len(), pagination, |offset, _| {
            Ok(values.into_iter().skip(offset).map(Ok).collect())
        })
    }

    /// A page over `length` items where `fetch` yields only the `limit` items from `offset`, so a
    /// container is never cloned whole to return one page of it.
    fn window<T: BindingResult>(
        &self,
        selector: &str,
        length: usize,
        pagination: MergeReadPagination,
        fetch: impl FnOnce(usize, usize) -> Result<Vec<Result<T, StorageError>>, StorageError>,
    ) -> Result<MergeReadPage<T>, StorageError> {
        if pagination.num_items == 0 || pagination.num_items > MAX_PAGE_ITEMS {
            return Err(read_error("page item bound is invalid"));
        }
        let offset = self.page_offset(selector, pagination.cursor, length)?;
        let items = fetch(offset, pagination.num_items)?;
        self.page_from(
            selector,
            length,
            offset,
            pagination.num_items,
            items.into_iter(),
        )
    }

    fn page_from<T: BindingResult>(
        &self,
        selector: &str,
        length: usize,
        offset: usize,
        num_items: usize,
        values: impl Iterator<Item = Result<T, StorageError>>,
    ) -> Result<MergeReadPage<T>, StorageError> {
        let mut page = Vec::new();
        let mut encoded_bytes = 0_usize;
        let mut next = offset;
        for value in values.take(num_items) {
            let value = value?;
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

    /// Whether `basis` still names the slot's maximal set: the same contributions, in order. A
    /// mark basis seals no scalar, so it holds for a run only when it holds on every scalar of it.
    pub(crate) fn basis_holds(
        &self,
        address: &MergeReadContainer,
        kind: ContainerKind,
        slot: &BasisSlot,
        basis: &str,
    ) -> Result<(), StorageError> {
        let stale = || read_error("basis no longer names the slot's maximal contributions");
        let scalars = match slot {
            BasisSlot::Marks { scalars, .. } => scalars
                .iter()
                .map(|scalar| scalar_name(&self.checked_scalar_selector(scalar)?))
                .collect::<Result<Vec<_>, _>>()?,
            BasisSlot::Cell | BasisSlot::Key(_) => Vec::new(),
        };
        self.with_engine(|engine| {
            let (container, selector) = self.resolve_kind(engine, address, kind)?;
            let slots: Vec<SlotName<'_>> = match slot {
                BasisSlot::Cell => vec![SlotName::Cell],
                BasisSlot::Key(key) => vec![SlotName::Key(key)],
                BasisSlot::Marks { key, .. } => scalars
                    .iter()
                    .map(|scalar| SlotName::Mark { scalar, key })
                    .collect(),
            };
            if slots.is_empty() {
                return Err(stale());
            }
            slots.into_iter().try_for_each(|slot| {
                let (sealed, count) = Self::basis_parts(engine, container, &selector, slot)?;
                let held = self
                    .basis_codec()
                    .decode(&sealed, basis)
                    .map_err(|_| stale())?;
                if held != count {
                    return Err(stale());
                }
                Ok(())
            })
        })
    }

    /// What a basis seals: the slot, and its maximal contributions in order. A mark slot's seals
    /// its key and not its scalar, so every scalar with the same conflict shares one basis.
    fn basis_parts(
        engine: &Engine,
        container: &str,
        selector: &str,
        slot: SlotName<'_>,
    ) -> Result<(Vec<u8>, u64), StorageError> {
        let maximal = engine
            .materialized()
            .maximal(container, slot)
            .ok_or_else(|| read_error("container is not active"))?;
        let count = u64::try_from(maximal.len()).map_err(read_error)?;
        let mut sealed = match slot {
            SlotName::Cell => format!("{selector}:false:0:"),
            SlotName::Key(key) => format!("{selector}:true:{}:{key}", key.len()),
            SlotName::Mark { key, .. } => format!("{selector}:mark:{}:{key}", key.len()),
        }
        .into_bytes();
        for operation in maximal {
            let operation =
                operation.ok_or_else(|| read_error("a contribution has no production identity"))?;
            sealed.extend_from_slice(operation.as_bytes());
        }
        Ok((sealed, count))
    }

    /// A basis outlives writes to other slots, so it binds no materialized version.
    fn basis_codec(&self) -> ScopedCursor<'_> {
        ScopedCursor {
            domain: BASIS_DOMAIN,
            key: self.cursor_key,
            scope: &self.scope,
            version: 0,
            max_encoded_bytes: MAX_CURSOR_BYTES,
        }
    }

    fn operation_token(&self, id: &OperationId) -> Result<MergeToken, StorageError> {
        self.token(IdentityKind::Operation, id)
    }

    fn container_token(&self, id: &ContainerId) -> Result<MergeToken, StorageError> {
        self.token(IdentityKind::Container, id.operation())
    }

    fn token(&self, kind: IdentityKind, id: &OperationId) -> Result<MergeToken, StorageError> {
        super::identity_token(self.scope, kind, id)
    }

    fn scalar_id(&self, id: ScalarId) -> Result<MergeReadScalarId, StorageError> {
        let ScalarId {
            operation_id,
            scalar_offset,
        } = id;
        let operation_id = self.operation_token(&operation_id)?;
        Ok(MergeReadScalarId {
            bytes: IdentityTokenValue::scalar(&operation_id.bytes, scalar_offset)
                .map_err(read_error)?,
            key: IdentityTokenValue::scalar_key(&operation_id.bytes, scalar_offset)
                .map_err(read_error)?,
            operation_id,
            scalar_offset,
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

impl BindingResult for MergeValue {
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

impl BindingResult for MergeReadInertEntry {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_identity(output, &self.operation_id, 25)?;
        output.push(self.reason as u8);
        Ok(())
    }
}

impl BindingResult for MergeReadOperationEntry {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_identity(output, &self.operation_id, 25)?;
        push_identity(output, &self.group_id, 24)?;
        push_string(output, self.key.as_deref().unwrap_or_default())?;
        match &self.value {
            None => output.push(0),
            Some(value) => value.encode_binding(output)?,
        }
        push_string(output, self.disposition)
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
        push_vu32(output, self.scalars.len())?;
        for run in &self.scalars {
            push_identity(output, &run.operation_id, 25)?;
            output.extend_from_slice(&run.scalar_offset.to_be_bytes());
            push_vu32(output, usize::try_from(run.count).map_err(read_error)?)?;
        }
        push_vu32(output, self.marks.len())?;
        for mark in &self.marks {
            mark.encode_binding(output)?;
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

fn decode_args<T: for<'de> Deserialize<'de>>(value: serde_json::Value) -> Result<T, StorageError> {
    serde_json::from_value(value)
        .map_err(|error| read_error(format!("invalid read arguments: {error}")))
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

/// The anchor a capture at `index` names in an order of `length` entries, reading only the one
/// entry beside the gap.
fn capture_anchor(
    length: usize,
    index: u64,
    affinity: PositionAffinity,
    anchor: impl FnOnce(usize) -> Result<PositionAnchor, StorageError>,
) -> Result<PositionAnchor, StorageError> {
    let index =
        usize::try_from(index).map_err(|_| read_error("position capture index is invalid"))?;
    if index > length {
        return Err(read_error("position capture index is invalid"));
    }
    match affinity {
        PositionAffinity::Left if index == 0 => Ok(PositionAnchor::Start),
        PositionAffinity::Left => anchor(index - 1),
        PositionAffinity::Right if index == length => Ok(PositionAnchor::End),
        PositionAffinity::Right => anchor(index),
    }
}

/// The engine's name for a production scalar.
fn scalar_name(id: &merge::ScalarId) -> Result<String, StorageError> {
    let mut raw = [0; 27];
    raw[..25].copy_from_slice(id.operation_id.as_bytes());
    raw[25..].copy_from_slice(&id.scalar_offset.to_be_bytes());
    merge::scalar_text(&raw).ok_or_else(|| read_error("scalar identity is invalid"))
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
        token::{PositionAffinity, PositionAnchor, PositionTokenValue},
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

    fn bytes_value(encoded_length: usize) -> MergeValue {
        let payload_length = (0..encoded_length)
            .find(|payload| {
                let mut prefix = Vec::new();
                push_vu32(&mut prefix, *payload).unwrap();
                1 + prefix.len() + payload == encoded_length
            })
            .expect("fixture length has a bytes-value spelling");
        MergeValue::Bytes {
            base64: base64::encode(vec![0x61; payload_length]),
        }
    }

    fn size(value: &serde_json::Value) -> usize {
        usize::try_from(value.as_u64().unwrap()).unwrap()
    }

    fn scoped_position(value: &PositionTokenValue) -> MergeToken {
        let bytes = value.encode().expect("position token encodes");
        MergeToken {
            key: PositionTokenValue::key(&bytes),
            bytes,
        }
    }

    fn title(value: &str) -> [AuthoredOperation; 1] {
        [AuthoredOperation::MapAssign {
            container: None,
            key: "title".to_owned(),
            value: CanonicalValue::String {
                value: value.to_owned(),
            },
        }]
    }

    /// A doc whose `title` key holds `writers` concurrent assignments over one each had seen.
    fn contested(writers: u8) -> MergeField {
        let mut field = MergeField::default();
        field
            .author(MergeFieldKind::Doc, [200; 16], 7, &title("base"))
            .expect("author the base title");
        let groups: Vec<Vec<u8>> = (0..writers)
            .map(|writer| {
                field
                    .fork()
                    .author(
                        MergeFieldKind::Doc,
                        [writer + 1; 16],
                        7,
                        &title(&writer.to_string()),
                    )
                    .expect("author a concurrent title")
            })
            .collect();
        for group in &groups {
            field
                .admit(MergeFieldKind::Doc, group)
                .expect("admit a concurrent title");
        }
        field
    }

    fn root_map() -> MergeReadContainer {
        MergeReadContainer::Root {
            kind: ContainerKind::Map,
        }
    }

    fn contributions(
        reader: &MergeMaterializedReader<'_>,
        maximal: bool,
    ) -> (Vec<MergeReadOperationEntry>, Vec<MergeReadOperationPage>) {
        let mut entries = Vec::new();
        let mut pages = Vec::new();
        let mut cursor = None;
        loop {
            let page = reader
                .operation_list(
                    &root_map(),
                    ContainerKind::Map,
                    OperationListArgs {
                        key: Some("title".to_owned()),
                        id: None,
                        scalar_id: None,
                        maximal,
                        pagination_opts: MergeReadPagination {
                            num_items: MAX_PAGE_ITEMS,
                            cursor: cursor.take(),
                        },
                    },
                )
                .expect("list contributions");
            entries.extend(page.page.page.iter().cloned());
            let done = page.page.is_done;
            cursor = Some(page.page.continue_cursor.clone());
            pages.push(page);
            if done {
                return (entries, pages);
            }
        }
    }

    #[test]
    fn more_than_a_page_of_concurrent_contributions_lists_exactly_with_independent_dispositions() {
        let field = contested(70);
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 3, [0x55; 32]);
        let (maximal, pages) = contributions(&reader, true);
        assert_eq!(pages.len(), 2);
        assert!(
            !pages[0].page.is_done,
            "a first page never claims the whole listing"
        );
        assert_eq!(pages[0].page.page.len(), 64);
        assert!(pages.iter().all(|page| page.total == "70"));
        assert_eq!(
            pages[0].basis, pages[1].basis,
            "the basis names the listing, not a page"
        );
        assert_eq!(maximal.len(), 70);
        assert_eq!(maximal[0].disposition, "current");
        assert!(maximal[1..]
            .iter()
            .all(|entry| entry.disposition == "concurrent"));
        let groups: std::collections::HashSet<_> = maximal
            .iter()
            .map(|entry| entry.group_id.key.clone())
            .collect();
        assert_eq!(groups.len(), 70);
        for entry in &maximal {
            let alone = reader
                .operation_get(&root_map(), &entry.operation_id, None)
                .expect("get a listed contribution")
                .expect("a listed contribution is held");
            assert_eq!(alone.disposition, entry.disposition);
            assert_eq!(alone.group_id.key, entry.group_id.key);
        }
        let (all, pages) = contributions(&reader, false);
        assert_eq!(all.len(), 71);
        assert_eq!(all[70].disposition, "replaced");
        assert_eq!(
            pages[0].basis,
            reader_basis(&reader, true),
            "every listing of a slot names its one maximal set"
        );
    }

    fn reader_basis(reader: &MergeMaterializedReader<'_>, maximal: bool) -> String {
        contributions(reader, maximal).1[0].basis.clone()
    }

    #[test]
    fn a_later_group_resolves_what_its_author_saw_and_an_unseen_third_stays_concurrent() {
        let mut field = contested(3);
        let before_resolution = field.fork();
        field
            .author(MergeFieldKind::Doc, [100; 16], 7, &title("resolved"))
            .expect("author the resolution");
        let unseen = before_resolution
            .fork()
            .author(MergeFieldKind::Doc, [101; 16], 7, &title("late"))
            .expect("author a contribution the resolver never saw");
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 4, [0x55; 32]);
        let (maximal, _) = contributions(&reader, true);
        assert_eq!(maximal.len(), 1);
        assert_eq!(maximal[0].disposition, "current");
        field
            .admit(MergeFieldKind::Doc, &unseen)
            .expect("admit the unseen contribution");
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 5, [0x55; 32]);
        let (maximal, _) = contributions(&reader, true);
        assert_eq!(
            maximal.len(),
            2,
            "the resolution did not see the late contribution"
        );
        let (all, _) = contributions(&reader, false);
        assert_eq!(
            all.iter()
                .filter(|entry| entry.disposition == "replaced")
                .count(),
            4
        );
    }

    #[test]
    fn forged_cross_field_wrong_epoch_and_wrong_selector_tokens_reject() {
        let field = contested(2);
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 3, [0x55; 32]);
        let (entries, _) = contributions(&reader, false);
        let id = entries[0].operation_id.clone();
        let mut forged = id;
        let last = forged.bytes.len() - 1;
        forged.bytes[last] ^= 1;
        assert!(
            reader.operation_get(&root_map(), &forged, None).is_err(),
            "forged"
        );
        for other in [
            CausalScope {
                lineage_key: [0xee; 32],
                epoch: 7,
            },
            CausalScope {
                lineage_key: [0xed; 32],
                epoch: 8,
            },
        ] {
            let foreign =
                MergeMaterializedReader::new(&field, MergeFieldKind::Doc, other, 3, [0x55; 32]);
            let (foreign_entries, _) = contributions(&foreign, false);
            assert!(
                reader
                    .operation_get(&root_map(), &foreign_entries[0].operation_id, None)
                    .is_err(),
                "a token of another field or epoch"
            );
        }
        let one = |maximal: bool, key: &str, cursor: Option<String>| {
            reader.operation_list(
                &root_map(),
                ContainerKind::Map,
                OperationListArgs {
                    key: Some(key.to_owned()),
                    id: None,
                    scalar_id: None,
                    maximal,
                    pagination_opts: MergeReadPagination {
                        num_items: 1,
                        cursor,
                    },
                },
            )
        };
        let cursor = one(true, "title", None)
            .expect("first page")
            .page
            .continue_cursor;
        assert!(one(true, "title", Some(cursor.clone())).is_ok());
        assert!(
            one(false, "title", Some(cursor.clone())).is_err(),
            "maximal cursor on retained"
        );
        assert!(
            one(true, "other", Some(cursor)).is_err(),
            "another key's cursor"
        );
        let later =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 4, [0x55; 32]);
        let (_, pages) = contributions(&later, false);
        let (_, earlier) = contributions(&reader, false);
        assert_eq!(
            pages[0].basis, earlier[0].basis,
            "a basis names the slot's maximal set, not the field's cut"
        );
    }

    fn basis_holds(field: &MergeField, version: i64, basis: &str) -> Result<(), StorageError> {
        MergeMaterializedReader::new(field, MergeFieldKind::Doc, scope(), version, [0x55; 32])
            .basis_holds(
                &root_map(),
                ContainerKind::Map,
                &BasisSlot::Key("title".to_owned()),
                basis,
            )
    }

    #[test]
    fn a_basis_holds_until_the_slots_maximal_set_changes() {
        let mut field = contested(2);
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 3, [0x55; 32]);
        let basis = reader_basis(&reader, true);
        assert!(basis_holds(&field, 3, &basis).is_ok());
        let mut forged = basis.clone().into_bytes();
        forged[0] = if forged[0] == b'A' { b'B' } else { b'A' };
        assert!(basis_holds(&field, 3, &String::from_utf8(forged).unwrap()).is_err());
        assert!(
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 3, [0x55; 32])
                .basis_holds(
                    &root_map(),
                    ContainerKind::Map,
                    &BasisSlot::Key("other".to_owned()),
                    &basis,
                )
                .is_err(),
            "another key's basis"
        );

        let unseen = field
            .fork()
            .author(MergeFieldKind::Doc, [150; 16], 7, &title("late"))
            .expect("a contribution concurrent with the read");
        field
            .author(
                MergeFieldKind::Doc,
                [151; 16],
                7,
                &[AuthoredOperation::MapAssign {
                    container: None,
                    key: "elsewhere".to_owned(),
                    value: CanonicalValue::Null,
                }],
            )
            .expect("an unrelated write");
        assert!(
            basis_holds(&field, 4, &basis).is_ok(),
            "a write to another slot leaves the basis holding"
        );
        field
            .admit(MergeFieldKind::Doc, &unseen)
            .expect("admit the concurrent contribution");
        assert!(
            basis_holds(&field, 5, &basis).is_err(),
            "a contribution the reader never saw makes the basis stale"
        );
    }

    fn bold(scalars: Vec<[u8; 27]>, value: Option<bool>) -> [AuthoredOperation; 1] {
        let affinity = TextMarkAffinity {
            start: merge::protocol::MarkBoundaryAffinity::Fixed,
            end: merge::protocol::MarkBoundaryAffinity::Fixed,
        };
        [match value {
            Some(value) => AuthoredOperation::TextMarkAssign {
                container: None,
                scalars,
                key: "bold".to_owned(),
                value: CanonicalValue::Boolean { value },
                affinity,
            },
            None => AuthoredOperation::TextMarkRetract {
                container: None,
                scalars,
                key: "bold".to_owned(),
                affinity,
            },
        }]
    }

    /// A four-scalar text whose middle two scalars hold two concurrent `bold` marks: one over
    /// every scalar, one over the middle two. Answers the field and the scalar selectors.
    fn contested_marks() -> (MergeField, Vec<MergeScalarSelector>) {
        let actor = [3; 16];
        let raw = |offset: u16| {
            let mut scalar = [0; 27];
            scalar[..25].copy_from_slice(&operation(actor, 0, 0));
            scalar[25..].copy_from_slice(&offset.to_be_bytes());
            scalar
        };
        let mut field = MergeField::default();
        field
            .author(
                MergeFieldKind::Text,
                actor,
                7,
                &[AuthoredOperation::TextInsert {
                    container: None,
                    after: None,
                    text: "abcd".to_owned(),
                }],
            )
            .expect("author the text");
        let groups = [
            field
                .fork()
                .author(
                    MergeFieldKind::Text,
                    [4; 16],
                    7,
                    &bold((0..4).map(raw).collect(), Some(true)),
                )
                .expect("author the wide mark"),
            field
                .fork()
                .author(
                    MergeFieldKind::Text,
                    [5; 16],
                    7,
                    &bold((1..3).map(raw).collect(), Some(false)),
                )
                .expect("author the narrow mark"),
        ];
        for group in &groups {
            field
                .admit(MergeFieldKind::Text, group)
                .expect("admit a concurrent mark");
        }
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Text, scope(), 3, [0x55; 32]);
        let operation_id = reader
            .text_list(
                &root_text(),
                None,
                MergeReadPagination {
                    num_items: 1,
                    cursor: None,
                },
            )
            .expect("text page")
            .page[0]
            .scalars[0]
            .operation_id
            .clone();
        let selectors = (0..4)
            .map(|scalar_offset| MergeScalarSelector {
                operation_id: operation_id.clone(),
                scalar_offset,
            })
            .collect();
        (field, selectors)
    }

    fn root_text() -> MergeReadContainer {
        MergeReadContainer::Root {
            kind: ContainerKind::Text,
        }
    }

    fn marks(
        reader: &MergeMaterializedReader<'_>,
        scalar: &MergeScalarSelector,
        maximal: bool,
    ) -> MergeReadOperationPage {
        reader
            .operation_list(
                &root_text(),
                ContainerKind::Text,
                OperationListArgs {
                    key: Some("bold".to_owned()),
                    id: None,
                    scalar_id: Some(scalar.clone()),
                    maximal,
                    pagination_opts: MergeReadPagination {
                        num_items: MAX_PAGE_ITEMS,
                        cursor: None,
                    },
                },
            )
            .expect("list a scalar's marks")
    }

    #[test]
    fn a_mark_slot_lists_per_scalar_and_its_basis_holds_on_every_scalar_with_the_same_conflict() {
        let (field, scalars) = contested_marks();
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Text, scope(), 3, [0x55; 32]);
        let middle = marks(&reader, &scalars[1], false);
        assert_eq!(middle.total, "2");
        assert_eq!(
            middle
                .page
                .page
                .iter()
                .map(|entry| entry.disposition)
                .collect::<Vec<_>>(),
            ["current", "concurrent"]
        );
        assert_eq!(middle.page.page[1].key.as_deref(), Some("bold"));
        assert_eq!(
            middle.basis,
            marks(&reader, &scalars[1], true).basis,
            "the basis names the slot, not the listing"
        );
        assert_eq!(
            middle.basis,
            marks(&reader, &scalars[2], false).basis,
            "a mark basis seals the conflict, not the scalar"
        );
        let edge = marks(&reader, &scalars[0], false);
        assert_eq!(edge.total, "1");
        assert_ne!(edge.basis, middle.basis);

        let holds = |scalars: &[MergeScalarSelector], key: &str| {
            reader.basis_holds(
                &root_text(),
                ContainerKind::Text,
                &BasisSlot::Marks {
                    key: key.to_owned(),
                    scalars: scalars.to_vec(),
                },
                &middle.basis,
            )
        };
        assert!(holds(&scalars[1..3], "bold").is_ok());
        assert!(
            holds(&scalars[0..2], "bold").is_err(),
            "a scalar with another conflict refuses the basis"
        );
        assert!(holds(&scalars[1..3], "italic").is_err(), "another key");
        assert!(holds(&[], "bold").is_err(), "a basis names some scalar");

        let wide = &middle.page.page[1].operation_id;
        let get = |scalar: Option<&MergeScalarSelector>| {
            reader
                .operation_get(&root_text(), wide, scalar)
                .map(|entry| entry.map(|entry| entry.disposition))
        };
        assert_eq!(
            get(Some(&scalars[1])).expect("read on a scalar"),
            Some("concurrent")
        );
        assert_eq!(
            get(Some(&scalars[0])).expect("read on a scalar"),
            Some("current")
        );
        assert!(
            get(None).is_err(),
            "a mark has no disposition apart from a scalar"
        );
        let replaced = reader
            .operation_replacement_list(
                &root_text(),
                wide,
                Some(&scalars[1]),
                MergeReadPagination {
                    num_items: MAX_PAGE_ITEMS,
                    cursor: None,
                },
            )
            .expect("replacements on a scalar");
        assert!(
            replaced.page.is_empty(),
            "a concurrent mark replaced nothing"
        );
    }

    #[test]
    fn a_mark_basis_goes_stale_when_one_of_its_scalars_gains_a_mark_the_reader_never_saw() {
        let (mut field, scalars) = contested_marks();
        let basis = marks(
            &MergeMaterializedReader::new(&field, MergeFieldKind::Text, scope(), 3, [0x55; 32]),
            &scalars[1],
            true,
        )
        .basis;
        let holds = |field: &MergeField, version| {
            MergeMaterializedReader::new(field, MergeFieldKind::Text, scope(), version, [0x55; 32])
                .basis_holds(
                    &root_text(),
                    ContainerKind::Text,
                    &BasisSlot::Marks {
                        key: "bold".to_owned(),
                        scalars: scalars[1..3].to_vec(),
                    },
                    &basis,
                )
        };
        let raw = {
            let mut scalar = [0; 27];
            scalar[..25].copy_from_slice(&operation([3; 16], 0, 0));
            scalar[25..].copy_from_slice(&2_u16.to_be_bytes());
            scalar
        };
        let unseen = field
            .fork()
            .author(MergeFieldKind::Text, [6; 16], 7, &bold(vec![raw], None))
            .expect("a mark concurrent with the read");
        assert!(holds(&field, 3).is_ok());
        field
            .admit(MergeFieldKind::Text, &unseen)
            .expect("admit the concurrent mark retraction");
        assert!(
            holds(&field, 4).is_err(),
            "a mark on one scalar of the run the reader never saw makes the basis stale"
        );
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
    #[expect(
        clippy::too_many_lines,
        reason = "one fixture compares paged and complete reads before and after an anchor is retracted"
    )]
    fn tree_pages_match_full_materialization_with_old_positions_and_byte_limits() {
        let actor = [1; 16];
        let tree = operation(actor, 0, 0);
        let mut field = MergeField::default();
        let mut operations = vec![
            AuthoredOperation::ContainerCreate { kind: 6 },
            AuthoredOperation::MapAssign {
                container: None,
                key: "tree".into(),
                value: CanonicalValue::Container {
                    container_id: operation_name(actor, 0, 0),
                    kind: ContainerKind::Tree,
                },
            },
        ];
        operations.extend((0..8).map(|index| AuthoredOperation::TreeInsert {
            container: Some(tree),
            parent: None,
            after: None,
            value: CanonicalValue::String {
                value: format!("{index}{}", "x".repeat(12_000)),
            },
        }));
        field
            .author(MergeFieldKind::Doc, actor, 7, &operations)
            .unwrap();
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 11, [0x55; 32]);
        let address = MergeReadContainer::Dynamic {
            id: reader
                .with_engine(|engine| {
                    reader.container_token(
                        &engine
                            .container(&operation_name(actor, 0, 0))
                            .identity()
                            .unwrap(),
                    )
                })
                .unwrap(),
            kind: ContainerKind::Tree,
        };
        let position = reader
            .position_capture(
                &address,
                serde_json::json!({
                    "parentNodeId": null, "index": "3", "affinity": "left",
                }),
                ContainerKind::Tree,
            )
            .unwrap();
        field
            .author(
                MergeFieldKind::Doc,
                actor,
                7,
                &[AuthoredOperation::TreeRetract {
                    container: Some(tree),
                    node: operation(actor, 0, 7),
                }],
            )
            .unwrap();
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 12, [0x55; 32]);
        for position in [None, Some(&position)] {
            let (selector, values) = reader
                .with_engine(|engine| {
                    let (container, selector) =
                        reader.resolve_kind(engine, &address, ContainerKind::Tree)?;
                    let start = reader.position_start(
                        engine,
                        &address,
                        container,
                        (None, None),
                        PositionKind::Tree,
                        position,
                    )?;
                    let selector = format!(
                        "{selector}:tree.list:root:{}",
                        position.map_or("start", |position| position.key.as_str())
                    );
                    let values = engine
                        .materialized()
                        .tree(container)
                        .unwrap()
                        .into_iter()
                        .filter(|entry| entry.parent_node_id.is_none())
                        .skip(start)
                        .map(|entry| reader.tree_entry(engine, entry))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok((selector, values))
                })
                .unwrap();
            for num_items in [1, 3, 64] {
                let mut cursor = None;
                loop {
                    let actual = reader
                        .tree_list(
                            &address,
                            None,
                            position,
                            MergeReadPagination {
                                num_items,
                                cursor: cursor.clone(),
                            },
                        )
                        .unwrap();
                    let expected = reader
                        .page(
                            &selector,
                            values.clone(),
                            MergeReadPagination { num_items, cursor },
                        )
                        .unwrap();
                    assert_eq!(
                        serde_json::to_value(&actual).unwrap(),
                        serde_json::to_value(&expected).unwrap()
                    );
                    for entry in &actual.page {
                        assert_eq!(
                            serde_json::to_value(
                                reader.tree_get(&address, &entry.id).unwrap().unwrap()
                            )
                            .unwrap(),
                            serde_json::to_value(entry).unwrap()
                        );
                    }
                    if actual.is_done {
                        break;
                    }
                    cursor = Some(actual.continue_cursor);
                }
            }
        }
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
            let list = MergeMaterializedReadRequest::from_json(
                &serde_json::json!({
                    "address": { "kind": "text", "ref": null },
                    "method": "list",
                    "args": {
                        "position": token,
                        "paginationOpts": { "numItems": 8, "cursor": null },
                    },
                })
                .to_string(),
            )
            .expect("list request");
            let page: serde_json::Value = serde_json::from_str(
                &reader
                    .execute(list)
                    .expect("list from position")
                    .into_json(),
            )
            .expect("text page");
            let text = page["page"]
                .as_array()
                .expect("text runs")
                .iter()
                .map(|run| run["text"].as_str().expect("run text"))
                .collect::<String>();
            assert_eq!(text, &"ab"[index.parse::<usize>().expect("index")..]);
        }
        for index in ["-1", "01", "18446744073709551616"] {
            assert!(reader.execute(capture(index, "left")).is_err(), "{index}");
        }
        assert!(reader.execute(capture("9007199254740993", "left")).is_err());
        assert!(reader.execute(capture("0", "middle")).is_err());
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "the mark, hidden-anchor, and pagination assertions share one materialized field"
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
        // The two visible scalars carry the same marks, so they are one run; the hidden scalar
        // between them splits the run's scalars into two spans of the one insertion.
        let first = reader
            .text_list(
                &address,
                None,
                MergeReadPagination {
                    num_items: 1,
                    cursor: None,
                },
            )
            .expect("plain text page");
        assert_eq!(first.page[0].text, "ac");
        assert!(first.is_done);
        assert_eq!(
            first.page[0]
                .scalars
                .iter()
                .map(|run| (run.scalar_offset, run.count))
                .collect::<Vec<_>>(),
            [(0, 1), (2, 1)]
        );

        let operation_id = first.page[0].scalars[0].operation_id.clone();
        let hidden = MergeReadScalarId {
            bytes: IdentityTokenValue::scalar(&operation_id.bytes, 1).expect("hidden bytes"),
            key: IdentityTokenValue::scalar_key(&operation_id.bytes, 1).expect("hidden key"),
            operation_id: operation_id.clone(),
            scalar_offset: 1,
        };
        assert!(reader
            .text_get(&address, &hidden)
            .expect("read hidden scalar")
            .is_none());
        let hidden_selector = MergeScalarSelector {
            operation_id: operation_id.clone(),
            scalar_offset: 1,
        };
        let marks = |selector: &MergeScalarSelector| {
            reader
                .text_mark_list(
                    &address,
                    selector,
                    MergeReadPagination {
                        num_items: 8,
                        cursor: None,
                    },
                )
                .expect("read marks")
                .page
        };
        assert!(marks(&hidden_selector).is_empty());
        let visible_selector = MergeScalarSelector {
            operation_id,
            scalar_offset: 2,
        };
        assert_eq!(marks(&visible_selector)[0].key, "bold");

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
    fn text_list_names_a_long_insertion_as_one_run_and_pages_by_runs() {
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
        // Each later insertion at the start is its own scalar run; every run of the page is
        // bounded by the page's items, not its scalars.
        for index in 0..3 {
            field
                .author(
                    MergeFieldKind::Text,
                    [4; 16],
                    7,
                    &[AuthoredOperation::TextInsert {
                        container: None,
                        after: None,
                        text: format!("{index}"),
                    }],
                )
                .expect("author more text");
        }
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Text, scope(), 9, [0x55; 32]);
        let address = MergeReadContainer::Root {
            kind: ContainerKind::Text,
        };
        let whole = reader
            .text_list(
                &address,
                None,
                MergeReadPagination {
                    num_items: 64,
                    cursor: None,
                },
            )
            .expect("whole text page");
        assert!(whole.is_done);
        assert!(whole.continue_cursor.is_empty());
        assert_eq!(whole.page.len(), 1, "unmarked scalars are one run");
        assert_eq!(whole.page[0].text.len(), 133);
        assert_eq!(
            whole.page[0]
                .scalars
                .iter()
                .map(|run| run.count)
                .collect::<Vec<_>>(),
            [1, 1, 1, 130],
            "each insertion at the start is its own scalar run, before the ones it preceded"
        );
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
        let MergeValue::Container {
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
                                .container(&operation_name(actor, 1, 0))
                                .identity()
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
        unknown_id.key = IdentityTokenValue::key(&unknown_id.bytes);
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
        let MergeValue::Object { entries } = &tree_page.page[0].value else {
            panic!("tree value is an object")
        };
        let MergeValue::Container {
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
        // The marks change after the first scalar, so the text is two runs; a page of one run
        // stops there and continues from the cursor it seals.
        let first = reader
            .text_list(
                &text_address,
                None,
                MergeReadPagination {
                    num_items: 1,
                    cursor: None,
                },
            )
            .expect("first text page");
        assert_eq!(
            first
                .page
                .iter()
                .map(|run| (run.text.as_str(), run.scalars.len(), run.marks.len()))
                .collect::<Vec<_>>(),
            [("A", 1, 1)],
            "a page splits into runs where the marks change"
        );
        assert_eq!(first.page[0].marks[0].key, "bold");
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
        let scalar_selector = MergeScalarSelector {
            operation_id: first.page[0].scalars[0].operation_id.clone(),
            scalar_offset: 0,
        };
        assert_eq!(
            reader
                .text_mark_list(
                    &text_address,
                    &scalar_selector,
                    MergeReadPagination {
                        num_items: 8,
                        cursor: None,
                    },
                )
                .expect("structural scalar selector is accepted")
                .page[0]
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
        let tree_page = |position: &MergeToken| {
            reader.tree_list(
                &tree_address,
                None,
                Some(position),
                MergeReadPagination {
                    num_items: 8,
                    cursor: None,
                },
            )
        };
        let after_node =
            tree_page(&scoped_position(&tree_position_value)).expect("visible tree position lists");
        assert!(after_node.page.is_empty() && after_node.is_done);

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
            ..position_value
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
            let position = scoped_position(&value);
            let page = MergeReadPagination {
                num_items: 2,
                cursor: None,
            };
            match kind {
                PositionKind::Tree => {
                    tree_page(&position).expect_err(name);
                }
                _ => {
                    reader
                        .text_list(address, Some(&position), page)
                        .expect_err(name);
                }
            }
        }
        let mut wrong_scope_position = position;
        wrong_scope_position.bytes[24] ^= 1;
        wrong_scope_position.key = PositionTokenValue::key(&wrong_scope_position.bytes);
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
        let sealed_cursor = first.continue_cursor;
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
        assert_eq!(second.page[0].text, "😀é");
        assert_eq!(second.page[0].scalars.len(), 1);
        assert_eq!(second.page[0].scalars[0].count, 2);
        assert!(second.is_done);
        let run = &second.page[0].scalars[0];
        let offset = run.scalar_offset + 1;
        let scalar = MergeReadScalarId {
            bytes: IdentityTokenValue::scalar(&run.operation_id.bytes, offset)
                .expect("scalar bytes"),
            key: IdentityTokenValue::scalar_key(&run.operation_id.bytes, offset)
                .expect("scalar key"),
            operation_id: run.operation_id.clone(),
            scalar_offset: offset,
        };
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
