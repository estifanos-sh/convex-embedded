use super::fields::Fields;
#[cfg(feature = "testkit")]
use super::project::InertReason;
use super::{MergeField, MergeToken, ScopedCursor};
use crate::{MergeFieldKind, StorageError};
use base64::Engine as _;
use merge::{
    checkpoint::CausalScope,
    engine::Engine,
    protocol::{CanonicalValue, ContainerKind},
    token::{IdentityKind, IdentityTokenValue},
    ContainerId, OperationId, ScalarId,
};
use serde::Serialize;

const MAX_PAGE_ITEMS: usize = 64;
pub(crate) const MAX_PAGE_BYTES: usize = 262_144;
const MAX_CURSOR_BYTES: usize = 256;
const CURSOR_DOMAIN: &[u8] = b"convex-embedded/merge/materialized-read-cursor\0";

#[derive(Clone)]
pub(crate) enum MergeReadContainer {
    Root { kind: ContainerKind },
    Dynamic { id: MergeToken, kind: ContainerKind },
}

#[derive(Clone, Debug, Serialize)]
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

#[derive(Clone, Debug, Serialize)]
pub(crate) struct MergeObjectEntry {
    pub(crate) key: String,
    pub(crate) value: MergeValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadMapEntry {
    key: String,
    operation_id: MergeToken,
    value: MergeValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadSequenceEntry {
    id: MergeToken,
    position_id: MergeToken,
    value: MergeValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadTreeEntry {
    id: MergeToken,
    parent_node_id: Option<MergeToken>,
    position_id: MergeToken,
    value: MergeValue,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadScalarId {
    #[serde(with = "super::author::token_bytes")]
    pub(crate) bytes: Vec<u8>,
    pub(crate) key: String,
    pub(crate) operation_id: MergeToken,
    pub(crate) scalar_offset: u16,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct MergeReadTextScalar {
    id: MergeReadScalarId,
    value: String,
}

#[derive(Clone, Debug)]
pub(crate) struct MergeReadPagination {
    pub(crate) num_items: usize,
    pub(crate) cursor: Option<String>,
}

impl MergeReadPagination {
    /// The items one page answers: what was asked, at most a page's worth; the rest follow from
    /// its cursor, as a Convex page does.
    fn items(&self) -> Result<usize, StorageError> {
        if self.num_items == 0 {
            return Err(read_error("page item bound is invalid"));
        }
        Ok(self.num_items.min(MAX_PAGE_ITEMS))
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadPage<T> {
    pub(crate) page: Vec<T>,
    pub(crate) is_done: bool,
    pub(crate) continue_cursor: String,
}

#[derive(Clone, Debug)]
pub struct MergeMaterializedReadRequest {
    address: MergeReadAddress,
    method: String,
    args: serde_json::Value,
}

#[derive(Clone, Debug)]
struct MergeReadAddress {
    kind: ContainerKind,
    reference: Option<MergeReadReference>,
}

#[derive(Clone, Debug)]
struct MergeReadReference {
    id: MergeToken,
    kind: ContainerKind,
}

struct ListArgs {
    pagination_opts: MergeReadPagination,
}

struct LocateArgs {
    index: String,
}

struct TreeListArgs {
    parent_node_id: Option<MergeToken>,
    pagination_opts: MergeReadPagination,
}

pub struct MergeMaterializedReadResult(String);

impl MergeMaterializedReadRequest {
    pub fn from_json(value: &str) -> Result<Self, StorageError> {
        let value = serde_json::from_str(value)
            .map_err(|error| read_error(format!("invalid read request: {error}")))?;
        let mut request = Fields::open(value, &["address", "method", "args"], request_error)?;
        let mut address = Fields::open(
            request.required("address")?,
            &["kind", "ref"],
            request_error,
        )?;
        Ok(Self {
            address: MergeReadAddress {
                kind: address.kind("kind")?,
                reference: address
                    .optional("ref")
                    .map(|reference| {
                        let mut reference =
                            Fields::open(reference, &["id", "kind"], request_error)?;
                        Ok::<_, StorageError>(MergeReadReference {
                            id: reference.token("id")?,
                            kind: reference.kind("kind")?,
                        })
                    })
                    .transpose()?,
            },
            method: request.string("method")?,
            args: request.required("args")?,
        })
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
    field: &'a MergeField,
    root_kind: MergeFieldKind,
    scope: CausalScope,
    version: i64,
    cursor_key: [u8; 32],
}

/// One operation of the field that renders nothing, and why: the parity oracle's listing.
#[cfg(feature = "testkit")]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MergeReadInertEntry {
    operation_id: MergeToken,
    reason: InertReason,
}

#[cfg(feature = "testkit")]
impl BindingResult for MergeReadInertEntry {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_identity(output, &self.operation_id, 26)?;
        output.push(self.reason as u8);
        Ok(())
    }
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

    #[cfg(feature = "testkit")]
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
        let listed = self.field.inert(self.root_kind)?;
        self.window(
            "root:inert.list",
            listed.len(),
            pagination,
            |offset, limit| {
                Ok(listed
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|(raw_identity, reason)| {
                        let bytes = IdentityTokenValue {
                            kind: IdentityKind::Operation,
                            field_lineage_key: self.scope.lineage_key,
                            raw_identity: *raw_identity,
                        }
                        .encode()
                        .map_err(read_error)?
                        .to_vec();
                        Ok(MergeReadInertEntry {
                            operation_id: MergeToken {
                                key: IdentityTokenValue::key(&bytes),
                                bytes,
                            },
                            reason: *reason,
                        })
                    })
                    .collect())
            },
        )
    }

    pub(crate) fn execute(
        &self,
        request: MergeMaterializedReadRequest,
    ) -> Result<MergeMaterializedReadResult, StorageError> {
        let (kind, address, method, args) = request.into_parts()?;
        match (kind, method.as_str()) {
            #[cfg(feature = "testkit")]
            (_, "inert.list") => MergeMaterializedReadResult::encode(
                &self.inert_list(&address, decode_args::<ListArgs>(args)?.pagination_opts)?,
            ),
            (ContainerKind::Map, "list") => {
                let args = decode_args::<ListArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.map_list(&address, args.pagination_opts)?)
            }
            (ContainerKind::Sequence, "list") => {
                let args = decode_args::<ListArgs>(args)?;
                MergeMaterializedReadResult::encode(
                    &self.sequence_list(&address, args.pagination_opts)?,
                )
            }
            (ContainerKind::Tree, "list") => {
                let args = decode_args::<TreeListArgs>(args)?;
                MergeMaterializedReadResult::encode(&self.tree_list(
                    &address,
                    args.parent_node_id.as_ref(),
                    args.pagination_opts,
                )?)
            }
            (ContainerKind::Text, "locate") => {
                let index = locate_index(args)?;
                MergeMaterializedReadResult::encode(&self.text_locate(&address, index)?)
            }
            _ => Err(read_error(format!("unsupported read {kind:?}.{method}"))),
        }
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

    pub(crate) fn sequence_list(
        &self,
        address: &MergeReadContainer,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadSequenceEntry>, StorageError> {
        self.with_engine(|engine| {
            let (container, selector) =
                self.resolve_kind(engine, address, ContainerKind::Sequence)?;
            let materialized = engine.materialized();
            let (total, _) = materialized
                .sequence_page(container, 0, 0)
                .ok_or_else(|| read_error("sequence is not active"))?;
            self.window(
                &format!("{selector}:sequence.list"),
                total,
                pagination,
                |offset, limit| {
                    let (_, entries) = materialized
                        .sequence_page(container, offset, limit)
                        .ok_or_else(|| read_error("sequence is not active"))?;
                    Ok(entries
                        .into_iter()
                        .map(|entry| self.sequence_entry(engine, entry))
                        .collect())
                },
            )
        })
    }

    pub(crate) fn tree_list(
        &self,
        address: &MergeReadContainer,
        parent: Option<&MergeToken>,
        pagination: MergeReadPagination,
    ) -> Result<MergeReadPage<MergeReadTreeEntry>, StorageError> {
        let parent_selector = parent.map_or("root", |value| value.key.as_str());
        let parent = parent
            .map(|value| {
                self.checked_identity(value, IdentityKind::Node)?
                    .node_id()
                    .map_err(read_error)
            })
            .transpose()?;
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
            let tree = engine
                .materialized()
                .tree_read(container)
                .ok_or_else(|| read_error("tree is not active"))?;
            let length = tree.list(parent_name.as_deref(), 0).len();
            let selector = format!("{selector}:tree.list:{parent_selector}");
            let num_items = pagination.items()?;
            let offset = self.page_offset(&selector, pagination.cursor, length)?;
            self.page_from(
                &selector,
                length,
                offset,
                num_items,
                tree.list(parent_name.as_deref(), offset)
                    .map(|entry| self.tree_entry(engine, entry.into_owned())),
            )
        })
    }

    /// The scalar the text renders at `index`: what an edit anchors before or after to write
    /// there, whatever its indexes read by the time it lands.
    fn text_locate(
        &self,
        address: &MergeReadContainer,
        index: usize,
    ) -> Result<Option<MergeReadTextScalar>, StorageError> {
        let scalar = self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Text)?;
            engine
                .materialized()
                .text_scalar_at(container, index)
                .ok_or_else(|| read_error("text is not active"))
        })?;
        scalar.map(|scalar| self.text_scalar(&scalar)).transpose()
    }

    fn with_engine<T>(
        &self,
        read: impl FnOnce(&Engine) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.field.with_materialized_engine(self.root_kind, read)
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
        Ok(token.identity(self.scope, kind)?)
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
        Ok(value)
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

    fn text_scalar(
        &self,
        scalar: &merge::engine::MaterializedTextScalar,
    ) -> Result<MergeReadTextScalar, StorageError> {
        Ok(MergeReadTextScalar {
            id: self.scalar_id(required(scalar.production_scalar_id, &scalar.scalar_id)?)?,
            value: scalar.value.to_string(),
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
        let num_items = pagination.items()?;
        let offset = self.page_offset(selector, pagination.cursor, length)?;
        let items = fetch(offset, num_items)?;
        self.page_from(selector, length, offset, num_items, items.into_iter())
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
            // A page always holds its first item, however large: an item is bounded by the row
            // it lives in, never by a page.
            if !page.is_empty() && encoded_bytes.saturating_add(item_bytes) > MAX_PAGE_BYTES {
                break;
            }
            encoded_bytes += item_bytes;
            page.push(value);
            next += 1;
        }
        let is_done = next == length;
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
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(base64)
                    .map_err(read_error)?;
                push_framed(output, &bytes)?;
            }
            Self::Container { id, .. } => {
                output.push(7);
                push_identity(output, id, 26)?;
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
        push_identity(output, &self.operation_id, 26)?;
        self.value.encode_binding(output)
    }
}

impl BindingResult for MergeReadSequenceEntry {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_identity(output, &self.id, 26)?;
        push_identity(output, &self.position_id, 26)?;
        self.value.encode_binding(output)
    }
}

impl BindingResult for MergeReadTreeEntry {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_identity(output, &self.id, 26)?;
        match &self.parent_node_id {
            None => output.push(0),
            Some(parent) => {
                output.push(1);
                push_identity(output, parent, 26)?;
            }
        }
        push_identity(output, &self.position_id, 26)?;
        self.value.encode_binding(output)
    }
}

impl BindingResult for MergeReadTextScalar {
    fn encode_binding(&self, output: &mut Vec<u8>) -> Result<(), StorageError> {
        push_scalar_identity(output, &self.id)?;
        push_string(output, &self.value)
    }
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
    if scalar.bytes.len() < 28 {
        return Err(read_error("scalar identity has an invalid width"));
    }
    output.extend_from_slice(&scalar.bytes[scalar.bytes.len() - 28..]);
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

fn decode_args<T: Arguments>(value: serde_json::Value) -> Result<T, StorageError> {
    T::take(&mut Fields::open(value, T::FIELDS, arguments_error)?)
}

#[cold]
#[inline(never)]
fn request_error(message: &str) -> StorageError {
    read_error(format!("invalid read request: {message}"))
}

#[cold]
#[inline(never)]
fn arguments_error(message: &str) -> StorageError {
    read_error(format!("invalid read arguments: {message}"))
}

impl MergeReadPagination {
    fn decode(value: serde_json::Value) -> Result<Self, StorageError> {
        let mut fields = Fields::open(value, &["numItems", "cursor"], arguments_error)?;
        Ok(Self {
            num_items: fields.usize("numItems")?,
            cursor: fields.optional_string("cursor")?,
        })
    }
}

/// A read's arguments as one type: the fields it names and how it takes them.
trait Arguments: Sized {
    const FIELDS: &'static [&'static str];
    fn take(args: &mut Fields) -> Result<Self, StorageError>;
}

impl Arguments for ListArgs {
    const FIELDS: &'static [&'static str] = &["paginationOpts"];
    fn take(args: &mut Fields) -> Result<Self, StorageError> {
        Ok(Self {
            pagination_opts: MergeReadPagination::decode(args.required("paginationOpts")?)?,
        })
    }
}

impl Arguments for LocateArgs {
    const FIELDS: &'static [&'static str] = &["index"];
    fn take(args: &mut Fields) -> Result<Self, StorageError> {
        Ok(Self {
            index: args.string("index")?,
        })
    }
}

impl Arguments for TreeListArgs {
    const FIELDS: &'static [&'static str] = &["parentNodeId", "paginationOpts"];
    fn take(args: &mut Fields) -> Result<Self, StorageError> {
        Ok(Self {
            parent_node_id: args.optional_token("parentNodeId")?,
            pagination_opts: MergeReadPagination::decode(args.required("paginationOpts")?)?,
        })
    }
}

fn required<T>(value: Option<T>, raw: &str) -> Result<T, StorageError> {
    value.ok_or_else(|| read_error(format!("missing production identity {raw}")))
}

/// The index a `locate` reads at: a nonnegative integer, spelled as the bigint's text.
fn locate_index(args: serde_json::Value) -> Result<usize, StorageError> {
    let args = decode_args::<LocateArgs>(args)?;
    usize::try_from(capture_index(&args.index)?).map_err(|_| read_error("locate index is invalid"))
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

fn read_error(error: impl std::fmt::Display) -> StorageError {
    StorageError::Unsatisfiable(format!("merge materialized read refused: {error}"))
}

fn engine_error(error: merge::EngineError) -> StorageError {
    read_error(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use merge::{protocol::CanonicalValue, AuthoredOperation};

    fn scope() -> CausalScope {
        CausalScope {
            lineage_key: [0xed; 32],
        }
    }

    fn operation(actor: [u8; 16], counter: u64, ordinal: u16) -> [u8; 26] {
        let mut bytes = [0; 26];
        bytes[..16].copy_from_slice(&actor);
        bytes[16..24].copy_from_slice(&counter.to_be_bytes());
        bytes[24..].copy_from_slice(&ordinal.to_be_bytes());
        bytes
    }

    fn operation_name(actor: [u8; 16], counter: u64, ordinal: u16) -> String {
        format!("{}:{counter}:{ordinal}", merge::bytes::hex(&actor))
    }

    /// A read request names its address, method and arguments and nothing else, and each
    /// method's arguments name only their own fields.
    #[test]
    fn a_read_request_reads_its_address_and_arguments_exactly() {
        use serde_json::json;
        let request =
            |value: serde_json::Value| MergeMaterializedReadRequest::from_json(&value.to_string());
        let token = json!({ "bytes": "AQID", "key": "k" });
        let read = request(json!({ "address": { "kind": "text" }, "method": "value", "args": {} }))
            .unwrap();
        assert!(matches!(
            read.address,
            MergeReadAddress {
                kind: ContainerKind::Text,
                reference: None
            }
        ));
        assert_eq!(read.method, "value");
        let read = request(json!({
            "address": { "kind": "map", "ref": { "id": token, "kind": "map" } },
            "method": "list",
            "args": { "paginationOpts": { "numItems": 3, "cursor": "c" } },
        }))
        .unwrap();
        assert!(matches!(
            &read.address.reference,
            Some(MergeReadReference { id, kind: ContainerKind::Map }) if id.key == "k"
        ));
        let list = decode_args::<ListArgs>(read.args).unwrap();
        assert_eq!(list.pagination_opts.num_items, 3);
        assert_eq!(list.pagination_opts.cursor.as_deref(), Some("c"));
        for refused in [
            json!({ "address": { "kind": "text" }, "method": "value", "args": {}, "more": 1 }),
            json!({ "address": { "kind": "text", "more": 1 }, "method": "value", "args": {} }),
            json!({ "address": { "kind": "map", "ref": { "id": token, "kind": "map", "more": 1 } }, "method": "value", "args": {} }),
            json!({ "address": { "kind": "text" }, "args": {} }),
            json!({ "address": { "kind": "text" }, "method": "value" }),
        ] {
            assert!(request(refused.clone()).is_err(), "{refused}");
        }
        let tree = decode_args::<TreeListArgs>(json!({
            "parentNodeId": token,
            "paginationOpts": { "numItems": 2, "cursor": null },
        }))
        .unwrap();
        assert_eq!(tree.parent_node_id.map(|id| id.key).as_deref(), Some("k"));
        assert_eq!(tree.pagination_opts.num_items, 2);
        assert!(tree.pagination_opts.cursor.is_none());
        assert!(
            decode_args::<TreeListArgs>(json!({ "paginationOpts": { "numItems": 2 } }))
                .unwrap()
                .parent_node_id
                .is_none()
        );
        assert_eq!(
            decode_args::<LocateArgs>(json!({ "index": "4" }))
                .unwrap()
                .index,
            "4"
        );
        assert!(decode_args::<LocateArgs>(json!({ "index": "4", "more": 1 })).is_err());
        assert!(
            decode_args::<ListArgs>(json!({ "paginationOpts": { "numItems": 2, "more": 1 } }))
                .is_err()
        );
    }

    /// A sequence lists past a page's 64 items a page at a time, in order, each page at most 64.
    #[test]
    fn a_sequence_lists_every_item_a_page_at_a_time() {
        let actor = [2; 16];
        let mut operations = vec![
            AuthoredOperation::ContainerCreate { kind: 4 },
            AuthoredOperation::MapAssign {
                container: None,
                key: "items".into(),
                value: CanonicalValue::Container {
                    container_id: operation_name(actor, 0, 0),
                    kind: ContainerKind::Sequence,
                },
            },
        ];
        operations.extend((0..70_u16).map(|index| AuthoredOperation::SequenceInsert {
            container: Some(operation(actor, 0, 0)),
            after: (index > 0).then(|| operation(actor, 0, index + 1)),
            value: CanonicalValue::String {
                value: index.to_string(),
            },
        }));
        let mut field = MergeField::default();
        field
            .author(MergeFieldKind::Doc, actor, &operations)
            .unwrap();
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 13, [0x55; 32]);
        let id = reader
            .with_engine(|engine| {
                reader.container_token(
                    &engine
                        .container(&operation_name(actor, 0, 0))
                        .identity()
                        .unwrap(),
                )
            })
            .unwrap();
        let mut listed = Vec::new();
        let mut cursor = serde_json::Value::Null;
        loop {
            let request = MergeMaterializedReadRequest::from_json(
                &serde_json::json!({
                    "address": {"kind": "sequence", "ref": {"id": id, "kind": "sequence"}},
                    "method": "list",
                    "args": {"paginationOpts": {"numItems": 200, "cursor": cursor}},
                })
                .to_string(),
            )
            .unwrap();
            let page: serde_json::Value =
                serde_json::from_str(&reader.execute(request).unwrap().into_json()).unwrap();
            let items = page["page"].as_array().unwrap();
            assert!(items.len() <= MAX_PAGE_ITEMS);
            listed.extend(items.iter().map(|item| item["value"]["value"].clone()));
            if page["isDone"] == serde_json::json!(true) {
                break;
            }
            cursor = page["continueCursor"].clone();
        }
        assert_eq!(
            listed,
            (0..70)
                .map(|index: u16| serde_json::json!(index.to_string()))
                .collect::<Vec<_>>()
        );
    }

    /// A tree lists a parent's children past a page's 64 a page at a time, in order.
    #[test]
    fn a_tree_lists_every_child_a_page_at_a_time() {
        let actor = [1; 16];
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
        operations.extend((0..70_u16).map(|index| AuthoredOperation::TreeInsert {
            container: Some(operation(actor, 0, 0)),
            parent: None,
            after: (index > 0).then(|| operation(actor, 0, index + 1)),
            value: CanonicalValue::String {
                value: index.to_string(),
            },
        }));
        let mut field = MergeField::default();
        field
            .author(MergeFieldKind::Doc, actor, &operations)
            .unwrap();
        let reader =
            MergeMaterializedReader::new(&field, MergeFieldKind::Doc, scope(), 11, [0x55; 32]);
        let id = reader
            .with_engine(|engine| {
                reader.container_token(
                    &engine
                        .container(&operation_name(actor, 0, 0))
                        .identity()
                        .unwrap(),
                )
            })
            .unwrap();
        let mut listed = Vec::new();
        let mut cursor = serde_json::Value::Null;
        loop {
            let request = MergeMaterializedReadRequest::from_json(
                &serde_json::json!({
                    "address": {"kind": "tree", "ref": {"id": id, "kind": "tree"}},
                    "method": "list",
                    "args": {"paginationOpts": {"numItems": 200, "cursor": cursor}},
                })
                .to_string(),
            )
            .unwrap();
            let page: serde_json::Value =
                serde_json::from_str(&reader.execute(request).unwrap().into_json()).unwrap();
            let items = page["page"].as_array().unwrap();
            assert!(items.len() <= MAX_PAGE_ITEMS);
            listed.extend(items.iter().map(|item| item["value"]["value"].clone()));
            if page["isDone"] == serde_json::json!(true) {
                break;
            }
            cursor = page["continueCursor"].clone();
        }
        assert_eq!(
            listed,
            (0..70)
                .map(|index: u16| serde_json::json!(index.to_string()))
                .collect::<Vec<_>>()
        );
    }
}
