use super::{MergeField, MergeToken, ScopedCursor};
use crate::{MergeFieldKind, StorageError};
use base64::Engine as _;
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
    pub value: String,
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
    /// A page of the operations the field renders nothing for, which no store answers.
    InertList(MergeReadPagination),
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
