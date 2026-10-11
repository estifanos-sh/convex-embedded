use super::{MergeField, MergeToken, ScopedCursor};
use crate::{MergeFieldKind, StorageError};
use merge::{
    checkpoint::CausalScope,
    engine::Engine,
    protocol::{Address, CanonicalValue, ContainerKind},
    token::{IdentityKind, IdentityTokenValue},
    OperationId, ScalarId,
};

const MAX_PAGE_ITEMS: usize = 64;
pub(crate) const MAX_PAGE_BYTES: usize = 262_144;
const MAX_CURSOR_BYTES: usize = 256;
const CURSOR_DOMAIN: &[u8] = b"convex-embedded/merge/materialized-read-cursor\0";

#[derive(Clone)]
pub(crate) enum MergeReadContainer {
    Root { kind: ContainerKind },
    Dynamic { id: MergeToken, kind: ContainerKind },
}

/// A collaborative value as a read answers it: exact integers and float bits, and each published
/// container as the token a later read addresses it by.
#[derive(Clone, Debug, PartialEq)]
pub enum MergeValue {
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

#[derive(Clone, Debug, PartialEq)]
pub struct MergeObjectEntry {
    pub key: String,
    pub value: MergeValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeReadMapEntry {
    pub key: String,
    pub operation_id: MergeToken,
    pub value: MergeValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeReadSequenceEntry {
    pub id: MergeToken,
    pub position_id: MergeToken,
    pub value: MergeValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeReadTreeEntry {
    pub id: MergeToken,
    pub parent_node_id: Option<MergeToken>,
    pub position_id: MergeToken,
    pub value: MergeValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeReadScalarId {
    pub bytes: Vec<u8>,
    pub key: String,
    pub operation_id: MergeToken,
    pub scalar_offset: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MergeReadTextScalar {
    pub id: MergeReadScalarId,
    pub value: char,
}

/// Which page of a container a read answers: at most `num_items` items from `cursor`.
#[derive(Clone, Debug)]
pub struct MergeReadPagination {
    pub num_items: usize,
    pub cursor: Option<String>,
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

#[derive(Clone, Debug, PartialEq)]
pub struct MergeReadPage<T> {
    pub page: Vec<T>,
    pub is_done: bool,
    pub continue_cursor: String,
}

/// One read of a collaborative field: the container it addresses and what it asks of it.
#[derive(Clone, Debug)]
pub struct MergeRead {
    pub kind: ContainerKind,
    /// The dynamic container read, by its token and the kind the token was minted for; `None`
    /// reads the field's root.
    pub reference: Option<(MergeToken, ContainerKind)>,
    pub method: MergeReadMethod,
}

/// What a read asks of its container.
#[derive(Clone, Debug)]
pub enum MergeReadMethod {
    /// A page of a map's entries or a sequence's elements.
    List(MergeReadPagination),
    /// A page of a tree's children under `parent`, its roots for `None`.
    TreeList {
        parent: Option<MergeToken>,
        pagination: MergeReadPagination,
    },
    /// The text scalar at a rank, spelled as unsigned decimal text.
    Locate(String),
    /// The mark keys a scalar inserted at a rank renders before any mark names it.
    Carried(String),
}

/// What one read answers.
#[derive(Clone, Debug, PartialEq)]
pub enum MergeReadAnswer {
    Map(MergeReadPage<MergeReadMapEntry>),
    Sequence(MergeReadPage<MergeReadSequenceEntry>),
    Tree(MergeReadPage<MergeReadTreeEntry>),
    Scalar(Option<MergeReadTextScalar>),
    Keys(Vec<String>),
}

impl MergeRead {
    fn address(&self) -> Result<MergeReadContainer, StorageError> {
        Ok(match &self.reference {
            None => MergeReadContainer::Root { kind: self.kind },
            Some((id, kind)) if *kind == self.kind => MergeReadContainer::Dynamic {
                id: id.clone(),
                kind: self.kind,
            },
            Some(_) => return Err(read_error("container reference kind mismatch")),
        })
    }
}

/// What one item of a merge read's page costs as the encoder that ships it writes it. The binding
/// measures with its generated codec, so a page's bytes are the bytes it answers.
pub trait PageBytes {
    fn map(&self, entry: &MergeReadMapEntry) -> usize;
    fn sequence(&self, entry: &MergeReadSequenceEntry) -> usize;
    fn tree(&self, entry: &MergeReadTreeEntry) -> usize;
}

pub(crate) struct MergeMaterializedReader<'a> {
    field: &'a MergeField,
    bytes: &'a dyn PageBytes,
    root_kind: MergeFieldKind,
    scope: CausalScope,
    version: i64,
    cursor_key: [u8; 32],
}

impl<'a> MergeMaterializedReader<'a> {
    pub(crate) fn new(
        field: &'a MergeField,
        bytes: &'a dyn PageBytes,
        root_kind: MergeFieldKind,
        scope: CausalScope,
        version: i64,
        cursor_key: [u8; 32],
    ) -> Self {
        Self {
            field,
            bytes,
            root_kind,
            scope,
            version,
            cursor_key,
        }
    }

    pub(crate) fn execute(&self, request: MergeRead) -> Result<MergeReadAnswer, StorageError> {
        let address = request.address()?;
        Ok(match (request.kind, request.method) {
            (ContainerKind::Map, MergeReadMethod::List(pagination)) => {
                MergeReadAnswer::Map(self.map_list(&address, pagination)?)
            }
            (ContainerKind::Sequence, MergeReadMethod::List(pagination)) => {
                MergeReadAnswer::Sequence(self.sequence_list(&address, pagination)?)
            }
            (ContainerKind::Tree, MergeReadMethod::TreeList { parent, pagination }) => {
                MergeReadAnswer::Tree(self.tree_list(&address, parent.as_ref(), pagination)?)
            }
            (ContainerKind::Text, MergeReadMethod::Locate(index)) => {
                let index = usize::try_from(capture_index(&index)?)
                    .map_err(|_| read_error("locate index is invalid"))?;
                MergeReadAnswer::Scalar(self.text_locate(&address, index)?)
            }
            (ContainerKind::Text, MergeReadMethod::Carried(index)) => {
                let index = usize::try_from(capture_index(&index)?)
                    .map_err(|_| read_error("carried index is invalid"))?;
                MergeReadAnswer::Keys(self.text_carried(&address, index)?)
            }
            (kind, method) => {
                return Err(read_error(format!("unsupported read {kind:?}.{method:?}")))
            }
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
                        .map(|entry| self.map_entry(entry))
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
                        .map(|entry| self.sequence_entry(entry))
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
            let tree = engine
                .materialized()
                .tree_read(container)
                .ok_or_else(|| read_error("tree is not active"))?;
            let length = tree.list(parent, 0).len();
            let selector = format!("{selector}:tree.list:{parent_selector}");
            let num_items = pagination.items()?;
            let offset = self.page_offset(&selector, pagination.cursor, length)?;
            self.page_from(
                &selector,
                length,
                offset,
                num_items,
                tree.list(parent, offset)
                    .map(|entry| self.tree_entry(entry.into_owned())),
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

    fn text_carried(
        &self,
        address: &MergeReadContainer,
        index: usize,
    ) -> Result<Vec<String>, StorageError> {
        self.with_engine(|engine| {
            let (container, _) = self.resolve_kind(engine, address, ContainerKind::Text)?;
            engine
                .materialized()
                .text_carried(container, index)
                .ok_or_else(|| read_error("text is not active"))
        })
    }

    fn with_engine<T>(
        &self,
        read: impl FnOnce(&Engine) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        self.field.with_materialized_engine(self.root_kind, read)
    }

    fn resolve<'address>(
        &self,
        engine: &Engine,
        address: &'address MergeReadContainer,
    ) -> Result<(Address, &'address str), StorageError> {
        let (container, kind, selector) = match address {
            MergeReadContainer::Root { kind } => (Address::Root, *kind, "root"),
            MergeReadContainer::Dynamic { id, kind } => {
                let identity = self.checked_identity(id, IdentityKind::Container)?;
                let container = identity.container_id().map_err(read_error)?;
                (
                    Address::Created(*container.operation()),
                    *kind,
                    id.key.as_str(),
                )
            }
        };
        match engine.container(container).kind() {
            None => Err(read_error("unknown container")),
            Some(found) if found != kind => Err(read_error("container kind mismatch")),
            Some(_) => Ok((container, selector)),
        }
    }

    fn resolve_kind<'address>(
        &self,
        engine: &Engine,
        address: &'address MergeReadContainer,
        expected: ContainerKind,
    ) -> Result<(Address, &'address str), StorageError> {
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

    /// A materialized value for the binding.
    fn value(&self, value: CanonicalValue) -> Result<MergeValue, StorageError> {
        let value = match value {
            CanonicalValue::Null => MergeValue::Null,
            CanonicalValue::Boolean { value } => MergeValue::Boolean { value },
            CanonicalValue::String { value } => MergeValue::String { value },
            CanonicalValue::Integer { value } => MergeValue::Integer { value },
            CanonicalValue::Float { bits } => MergeValue::Float { bits },
            CanonicalValue::Bytes { base64 } => MergeValue::Bytes { base64 },
            CanonicalValue::Container { container_id, kind } => MergeValue::Container {
                id: self.token(IdentityKind::Container, &container_id)?,
                kind,
            },
            CanonicalValue::Array { items } => MergeValue::Array {
                items: items
                    .into_iter()
                    .map(|item| self.value(item))
                    .collect::<Result<_, _>>()?,
            },
            CanonicalValue::Object { entries } => MergeValue::Object {
                entries: entries
                    .into_iter()
                    .map(|entry| {
                        Ok(MergeObjectEntry {
                            key: entry.key,
                            value: self.value(entry.value)?,
                        })
                    })
                    .collect::<Result<_, StorageError>>()?,
            },
        };
        Ok(value)
    }

    fn map_entry(
        &self,
        entry: merge::engine::MaterializedMapEntry,
    ) -> Result<MergeReadMapEntry, StorageError> {
        Ok(MergeReadMapEntry {
            key: entry.key,
            operation_id: self.operation_token(&entry.operation_id)?,
            value: self.value(entry.value)?,
        })
    }

    fn sequence_entry(
        &self,
        entry: merge::engine::MaterializedSequenceEntry,
    ) -> Result<MergeReadSequenceEntry, StorageError> {
        Ok(MergeReadSequenceEntry {
            id: self.token(IdentityKind::Element, entry.element_id.operation())?,
            position_id: self.token(IdentityKind::Position, entry.position_id.operation())?,
            value: self.value(entry.value)?,
        })
    }

    fn tree_entry(
        &self,
        entry: merge::engine::MaterializedTreeEntry,
    ) -> Result<MergeReadTreeEntry, StorageError> {
        let parent_node_id = entry
            .parent_node_id
            .map(|parent| self.token(IdentityKind::Node, parent.operation()))
            .transpose()?;
        Ok(MergeReadTreeEntry {
            id: self.token(IdentityKind::Node, entry.node_id.operation())?,
            parent_node_id,
            position_id: self.token(IdentityKind::Position, entry.position_id.operation())?,
            value: self.value(entry.value)?,
        })
    }

    fn text_scalar(
        &self,
        scalar: &merge::engine::MaterializedTextScalar,
    ) -> Result<MergeReadTextScalar, StorageError> {
        Ok(MergeReadTextScalar {
            id: self.scalar_id(scalar.scalar_id)?,
            value: scalar.value,
        })
    }

    /// A page over `length` items where `fetch` yields only the `limit` items from `offset`, so a
    /// container is never cloned whole to return one page of it.
    fn window<T: Paged>(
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

    fn page_from<T: Paged>(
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
            let item_bytes = value.bytes(self.bytes);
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

trait Paged {
    fn bytes(&self, measure: &dyn PageBytes) -> usize;
}

impl Paged for MergeReadMapEntry {
    fn bytes(&self, measure: &dyn PageBytes) -> usize {
        measure.map(self)
    }
}

impl Paged for MergeReadSequenceEntry {
    fn bytes(&self, measure: &dyn PageBytes) -> usize {
        measure.sequence(self)
    }
}

impl Paged for MergeReadTreeEntry {
    fn bytes(&self, measure: &dyn PageBytes) -> usize {
        measure.tree(self)
    }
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
