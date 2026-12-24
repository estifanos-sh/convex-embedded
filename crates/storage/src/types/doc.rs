use std::borrow::Cow;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use value::Value;

use super::{CommitOptions, CommitSource};
use crate::StorageError;
use crate::keyspace::documents::Layout;
use crate::store::walk::Walk;

/// docs/spec/storage/layout.md, Tagged
#[derive(Debug, Clone, PartialEq)]
pub enum ColValue {
    Undefined,
    Null,
    Text(String),
    Real(f64),
    Integer(i64),
    /// docs/spec/mutations/commit/timestamps.yaml, Written
    PendingCommitTs,
    Bool(bool),
    // docs/spec/storage/layout.md, SortKey
    Compound(Value),
}

impl ColValue {
    #[must_use]
    pub fn of(value: Option<&Value>) -> Self {
        Self::from(value.cloned())
    }

    #[must_use]
    pub fn value(&self) -> Option<Value> {
        Some(match self {
            Self::Undefined => return None,
            Self::Null => Value::Null,
            Self::Text(text) => Value::String(text.clone()),
            Self::Real(number) => Value::Float64(*number),
            Self::Integer(number) => Value::Int64(*number),
            Self::Bool(flag) => Value::Boolean(*flag),
            Self::PendingCommitTs => Value::CommitTs,
            Self::Compound(value) => value.clone(),
        })
    }

    fn rank(&self) -> u8 {
        match self {
            Self::Undefined => 0,
            Self::Null => 1,
            Self::Integer(_) | Self::PendingCommitTs => 2,
            Self::Real(_) => 3,
            Self::Bool(_) => 4,
            Self::Text(_) => 5,
            Self::Compound(_) => 6,
        }
    }

    #[must_use]
    pub fn compare(&self, other: &Self) -> std::cmp::Ordering {
        match (self, other) {
            (Self::Integer(left), Self::Integer(right)) => left.cmp(right),
            (Self::PendingCommitTs, Self::PendingCommitTs) => std::cmp::Ordering::Equal,
            (Self::PendingCommitTs, Self::Integer(right)) => i64::MAX.cmp(right),
            (Self::Integer(left), Self::PendingCommitTs) => left.cmp(&i64::MAX),
            (Self::Real(left), Self::Real(right)) => left.total_cmp(right),
            (Self::Bool(left), Self::Bool(right)) => left.cmp(right),
            (Self::Text(left), Self::Text(right)) => left.cmp(right),
            (Self::Compound(left), Self::Compound(right)) => {
                crate::query::compare(Some(left), Some(right))
            }
            (left, right) => left.rank().cmp(&right.rank()),
        }
    }

    /// docs/spec/storage/layout.md, Tagged
    #[must_use]
    pub fn encode_key(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(9);
        self.write_key(&mut out);
        out
    }

    /// docs/spec/storage/layout.md, Tagged
    pub fn write_key(&self, out: &mut Vec<u8>) {
        self.write_key_in(out, None);
    }

    pub(crate) fn write_key_in(&self, out: &mut Vec<u8>, ids: Option<&str>) {
        match self {
            ColValue::Undefined => out.push(0x00),
            ColValue::Null => out.push(0x01),
            ColValue::Integer(n) => {
                out.push(0x02);
                let bits = u64::from_be_bytes(n.to_be_bytes());
                out.extend_from_slice(&(bits ^ 0x8000_0000_0000_0000).to_be_bytes());
            }
            ColValue::PendingCommitTs => ColValue::Integer(i64::MAX).write_key(out),
            ColValue::Real(f) => {
                let bits = f.to_bits();
                let key = if bits & 0x8000_0000_0000_0000 != 0 {
                    !bits
                } else {
                    bits ^ 0x8000_0000_0000_0000
                };
                out.push(0x03);
                out.extend_from_slice(&key.to_be_bytes());
            }
            ColValue::Bool(b) => out.extend_from_slice(&[0x04, u8::from(*b)]),
            ColValue::Text(s) => Self::write_text_in(out, s.as_bytes(), ids),
            ColValue::Compound(value) => sequence::Key::write(value, out),
        }
    }

    pub(crate) fn write_text(out: &mut Vec<u8>, text: &[u8]) {
        out.push(TEXT);
        out.extend_from_slice(text);
    }

    pub(crate) fn write_minted(out: &mut Vec<u8>, bits: &[u8; 16]) {
        out.push(MINTED);
        out.extend_from_slice(bits);
    }

    /// docs/spec/storage/layout.md, Documents
    pub(crate) fn write_text_in(out: &mut Vec<u8>, text: &[u8], ids: Option<&str>) {
        let Some(table) = ids else {
            return Self::write_text(out, text);
        };
        let prefix = table.bytes().chain(std::iter::once(b'|'));
        let Some(rest) = text
            .strip_prefix(table.as_bytes())
            .and_then(|rest| rest.strip_prefix(b"|"))
        else {
            let below = text.iter().copied().cmp(prefix).is_lt();
            out.push(if below { TEXT } else { ABOVE });
            out.extend_from_slice(text);
            return;
        };
        match Self::below_id(table, rest) {
            Some(Placed::Id(bits)) => Self::write_minted(out, &bits.to_be_bytes()),
            Some(Placed::After(bits)) => {
                out.push(MINTED);
                out.extend_from_slice(&bits.to_be_bytes());
                out.push(BETWEEN);
                out.extend_from_slice(rest);
            }
            None => {
                out.push(TEXT);
                out.extend_from_slice(text);
            }
        }
    }

    /// docs/spec/storage/layout.md, Documents
    fn below_id(table: &str, rest: &[u8]) -> Option<Placed> {
        let digits = rest
            .iter()
            .take(ID_DIGITS + 1)
            .take_while(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
            .count();
        let held = digits.min(ID_DIGITS);
        let value = rest[..held].iter().fold(0u128, |value, &byte| {
            let nibble = match byte {
                b'0'..=b'9' => byte - b'0',
                _ => byte - b'a' + 10,
            };
            value << 4 | u128::from(nibble)
        });
        if held == ID_DIGITS {
            let id = value::Minted {
                table,
                bits: value.to_be_bytes(),
            };
            return match rest[ID_DIGITS..].cmp(&id.check_digits()) {
                std::cmp::Ordering::Equal => Some(Placed::Id(value)),
                std::cmp::Ordering::Greater => Some(Placed::After(value)),
                std::cmp::Ordering::Less => value.checked_sub(1).map(Placed::After),
            };
        }
        // docs/spec/storage/layout.md, Documents
        let free = 4 * (ID_DIGITS - held);
        let low = value
            .checked_shl(u32::try_from(free).unwrap_or(u32::MAX))
            .unwrap_or(0);
        let fill = |bits: usize| {
            u128::MAX
                .checked_shr(u32::try_from(128 - bits).unwrap_or(u32::MAX))
                .unwrap_or(0)
        };
        match rest.get(held) {
            None => low.checked_sub(1).map(Placed::After),
            Some(&byte) if byte < b'0' => low.checked_sub(1).map(Placed::After),
            Some(&byte) if byte < b'a' => {
                Some(Placed::After(low | 9 << (free - 4) | fill(free - 4)))
            }
            Some(_) => Some(Placed::After(low | fill(free))),
        }
    }

    #[must_use]
    pub fn decode_key(bytes: &[u8]) -> Option<ColValue> {
        Self::decode_key_in(bytes, None)
    }

    #[must_use]
    pub fn decode_key_in(bytes: &[u8], ids: Option<&str>) -> Option<ColValue> {
        if let (Some(table), Some(&(MINTED | ABOVE))) = (ids, bytes.first()) {
            return Self::decode_id(bytes, table).map(ColValue::Text);
        }
        match bytes.first()? {
            0x00 => Some(ColValue::Undefined),
            0x01 => Some(ColValue::Null),
            0x02 => {
                let raw = u64::from_be_bytes(*bytes.get(1..)?.first_chunk()?);
                Some(ColValue::Integer(i64::from_be_bytes(
                    (raw ^ 0x8000_0000_0000_0000).to_be_bytes(),
                )))
            }
            0x03 => {
                let key = u64::from_be_bytes(*bytes.get(1..)?.first_chunk()?);
                let bits = if key & 0x8000_0000_0000_0000 != 0 {
                    key ^ 0x8000_0000_0000_0000
                } else {
                    !key
                };
                Some(ColValue::Real(f64::from_bits(bits)))
            }
            0x04 => Some(ColValue::Bool(bytes.get(1)? != &0)),
            0x05 => Some(ColValue::Text(
                std::str::from_utf8(bytes.get(1..)?).ok()?.to_owned(),
            )),
            &(super::sort::BYTES | super::sort::ARRAY | super::sort::OBJECT) => {
                let mut input = bytes;
                let value = super::sort::read(&mut input)?;
                input.is_empty().then_some(ColValue::Compound(value))
            }
            _ => None,
        }
    }

    /// docs/spec/storage/layout.md, Documents
    pub(crate) fn rekey(key: &mut Vec<u8>, ids: Option<&str>) -> Option<()> {
        match (ids, *key.first()?) {
            (_, 0x00..=TEXT) => Some(()),
            (None, MINTED | ABOVE) => None,
            _ => {
                let value = Self::decode_key_in(key, ids)?;
                key.clear();
                value.write_key(key);
                Some(())
            }
        }
    }

    fn decode_id(bytes: &[u8], table: &str) -> Option<String> {
        let (&tag, rest) = bytes.split_first()?;
        if tag == ABOVE {
            return std::str::from_utf8(rest).ok().map(str::to_owned);
        }
        let (&bits, past) = rest.split_first_chunk::<16>()?;
        match past.split_first() {
            None => Some(value::Minted { table, bits }.text()),
            Some((&BETWEEN, tail)) => {
                let tail = std::str::from_utf8(tail).ok()?;
                let mut text = String::with_capacity(table.len() + 1 + tail.len());
                text.push_str(table);
                text.push('|');
                text.push_str(tail);
                Some(text)
            }
            Some(_) => None,
        }
    }
}

const TEXT: u8 = 0x05;
const MINTED: u8 = 0x06;
const ABOVE: u8 = 0x07;
const BETWEEN: u8 = 0x01;
const ID_DIGITS: usize = 32;

enum Placed {
    Id(u128),
    After(u128),
}

/// docs/spec/storage/layout.md, Documents
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnDef {
    pub name: String,
    pub field: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexDef {
    pub name: String,
    pub fields: Vec<String>,
    pub columns: Option<Vec<String>>,
}

/// docs/spec/search/vector.yaml, Defined
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorIndexDef {
    pub name: String,
    pub field: String,
    pub dimensions: usize,
    pub filters: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TableDef {
    pub name: String,
    pub placement: TablePlacement,
    pub columns: Vec<ColumnDef>,
    pub merge_fields: Vec<MergeFieldDef>,
    // docs/spec/storage/layout.md, SchemaMeta
    pub document: Option<String>,
    pub indexes: Vec<IndexDef>,
    pub search_indexes: Vec<IndexDef>,
    pub vector_indexes: Vec<VectorIndexDef>,
    /// docs/spec/runtime/schema.yaml, Stored
    pub staged_vectors: Vec<String>,
    /// docs/spec/mutations/revisions.yaml, Scope
    pub scope: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TablePlacement {
    Replicated,
    Device,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MergeFieldDef {
    pub field: String,
    pub kind: MergeFieldKind,
    /// docs/spec/fields/disclosure.yaml, Absent
    pub optional: bool,
    pub validator: Option<value::Encoded>,
    pub shape: Option<value::Encoded>,
    pub member: Option<value::Encoded>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeFieldKind {
    Count,
    Set,
    Object,
    Text,
    Rich,
    List,
    Tree,
}

#[derive(Debug, Clone, Default)]
pub struct StoreSchema {
    pub hash: String,
    pub tables: Vec<Arc<TableDef>>,
}

impl StoreSchema {
    /// docs/spec/storage/migration.md, Widened
    pub(crate) fn widens(&self, earlier: &Self, refused: bool) -> Result<bool, StorageError> {
        if self.tables.len() != earlier.tables.len() {
            return Ok(false);
        }
        let held: rustc_hash::FxHashMap<&str, &TableDef> = (earlier.tables.iter())
            .map(|table| (table.name.as_str(), &**table))
            .collect();
        for table in &self.tables {
            let Some(before) = held.get(table.name.as_str()) else {
                return Ok(false);
            };
            if !table.widens(before, refused)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// docs/spec/storage/layout.md, Objects
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub shape: u32,
    pub rows: value::Parts,
    pub next: Option<Vec<ColValue>>,
}

/// docs/spec/storage/layout.md, Documents
#[derive(Debug, Clone)]
pub struct DocWrite<'a> {
    pub table: String,
    pub id: String,
    pub data: Cow<'a, [u8]>,
    pub creation_time: f64,
    pub insert: bool,
}

#[derive(Debug, Clone)]
pub struct DeleteIn {
    pub table: String,
    pub id: String,
}

const STORAGE_TABLES: [&str; 3] = ["_storage", "_pending_uploads", "_id_mappings"];

#[derive(Debug, Clone, Default)]
pub struct WriteBatch<'a> {
    pub doc_writes: Vec<DocWrite<'a>>,
    pub deletes: Vec<DeleteIn>,
    pub field_writes: Vec<FieldWrite>,
    pub fresh_ids: Vec<RowKey>,
    /// docs/spec/storage/layout.md, Documents
    pub(crate) data_only: Vec<(RowKey, std::sync::Arc<crate::keyspace::documents::Doc>)>,
    pub id_mappings: Vec<IdMap>,
    pub schedules: Vec<super::ScheduledJob>,
    pub completes: Option<super::JobCompletion>,
    pub cancels: Vec<super::JobCompletion>,
    pub file_deletes: Vec<String>,
    pub files_stored: bool,
    pub commit_ts_doc_writes: Vec<usize>,
    pub(crate) bound: BoundIds,
}

/// docs/spec/storage/ids.md, Cost, Unnamed
#[derive(Debug, Clone)]
pub(crate) enum BoundIds {
    Row(KeptIds),
    Part(KeptIds),
}

impl BoundIds {
    pub(crate) const fn of(kept: KeptIds, overlaid: bool) -> Self {
        if overlaid {
            Self::Part(kept)
        } else {
            Self::Row(kept)
        }
    }
}

impl Default for BoundIds {
    fn default() -> Self {
        Self::Part(KeptIds::default())
    }
}

/// docs/spec/storage/ids.md, Cost, Unnamed
#[derive(Debug, Clone, Default)]
pub(crate) struct KeptIds(FxHashMap<String, Vec<KeptId>>);

/// docs/spec/storage/ids.md, Unnamed
#[derive(Debug, Clone)]
struct KeptId {
    sought: Vec<String>,
    unnamed: Vec<String>,
}

impl KeptIds {
    pub(crate) fn keep(&mut self, id: &str, sought: &[String], unnamed: Vec<String>) {
        if self.unnamed(id, sought).is_none() {
            let sought = sought.to_vec();
            (self.0.entry(id.to_owned()).or_default()).push(KeptId { sought, unnamed });
        }
    }

    pub(crate) fn unnamed(&self, id: &str, sought: &[String]) -> Option<&[String]> {
        (self.0.get(id)?.iter())
            .find(|kept| kept.sought == sought)
            .map(|kept| kept.unnamed.as_slice())
    }

    pub(crate) fn notes(&self) -> Vec<(String, String)> {
        (self.0.iter())
            .flat_map(|(id, kept)| kept.iter().map(move |kept| (id, kept)))
            .flat_map(|(id, kept)| kept.unnamed.iter().map(|table| (table.clone(), id.clone())))
            .collect()
    }
}

impl WriteBatch<'_> {
    pub(crate) fn tables(&self) -> Vec<String> {
        let effects = self.effects();
        if effects.is_empty() && self.deletes.is_empty() && self.doc_writes.len() == 1 {
            return vec![self.doc_writes[0].table.clone()];
        }
        if effects.is_empty() && self.doc_writes.is_empty() && self.deletes.len() == 1 {
            return vec![self.deletes[0].table.clone()];
        }
        let mut seen = FxHashSet::default();
        let mut tables = Vec::new();
        for table in self
            .doc_writes
            .iter()
            .map(|doc_write| doc_write.table.as_str())
            .chain(self.deletes.iter().map(|delete| delete.table.as_str()))
            .chain(effects)
        {
            if seen.insert(table) {
                tables.push(table.to_owned());
            }
        }
        tables
    }

    fn effects(&self) -> Vec<&'static str> {
        let mut tables = Vec::new();
        if !self.file_deletes.is_empty() || self.files_stored {
            tables.extend(STORAGE_TABLES);
        }
        if !self.schedules.is_empty() || !self.cancels.is_empty() || self.completes.is_some() {
            tables.push("_scheduled_jobs");
        }
        if !self.id_mappings.is_empty() {
            tables.push("_id_mappings");
        }
        tables
    }
}

impl DocWrite<'_> {
    /// docs/spec/principles.yaml, Cost
    pub(crate) fn encoded(
        table: &TableDef,
        local_id: &str,
        row: Cow<'_, [u8]>,
        now_ms: i64,
    ) -> Result<Self, StorageError> {
        let (mut created, mut system) = (None, false);
        for (name, value) in value::Entries::new(&row).map_err(unbatched)? {
            system |= name == "_creationTime" || name == "_id";
            if name == "_creationTime"
                && let Ok(value::Value::Float64(time)) = value::Value::decode(value)
            {
                created = Some(time);
            }
        }
        let data = if system {
            value::Entries::patched(&row, &mut [("_creationTime", None), ("_id", None)])
                .map_err(unbatched)?
        } else {
            row.into_owned()
        };
        Ok(Self {
            creation_time: created.unwrap_or_else(|| crate::clock::float(now_ms)),
            data: Cow::Owned(data),
            id: local_id.to_owned(),
            table: table.name.clone(),
            insert: false,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldWrite {
    pub row: RowKey,
    pub field: String,
    pub value: value::Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowChangeOp {
    Write,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdMap {
    pub table: String,
    pub local_id: String,
    pub mapping: IdMappingContent,
    pub created_time: i64,
    pub updated_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdMappingContent {
    Local,
    Mapped {
        convex_id: String,
    },
    /// docs/spec/storage/ids.md, Settled
    Placed {
        convex_id: String,
    },
    Deleted {
        convex_id: Option<String>,
    },
}

impl IdMappingContent {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Mapped { .. } => "mapped",
            Self::Placed { .. } => "placed",
            Self::Deleted { .. } => "deleted",
        }
    }

    #[must_use]
    pub fn decode(state: &str, convex_id: Option<String>) -> Option<Self> {
        match (state, convex_id) {
            ("local", None) => Some(Self::Local),
            ("mapped", Some(convex_id)) => Some(Self::Mapped { convex_id }),
            ("placed", Some(convex_id)) => Some(Self::Placed { convex_id }),
            ("deleted", convex_id) => Some(Self::Deleted { convex_id }),
            _ => None,
        }
    }

    #[must_use]
    pub fn hosted(&self) -> Option<&str> {
        match self {
            Self::Mapped { convex_id } | Self::Placed { convex_id } => Some(convex_id),
            Self::Local | Self::Deleted { .. } => None,
        }
    }

    #[must_use]
    pub(crate) fn convex_id(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Mapped { convex_id } | Self::Placed { convex_id } => Some(convex_id),
            Self::Deleted { convex_id } => convex_id.as_deref(),
        }
    }

    pub(crate) fn into_convex_id(self) -> Option<String> {
        match self {
            Self::Local => None,
            Self::Mapped { convex_id } | Self::Placed { convex_id } => Some(convex_id),
            Self::Deleted { convex_id } => convex_id,
        }
    }
}

impl IdMap {
    #[must_use]
    pub fn convex_id(&self) -> Option<&str> {
        self.mapping.convex_id()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowKey {
    pub table: String,
    pub document_id: String,
}

impl super::push::Image {
    #[must_use]
    pub fn row(&self) -> (&str, &str) {
        match self {
            Self::Value { table, row_id, .. } | Self::Deleted { table, row_id } => (table, row_id),
        }
    }
}

impl super::push::ImageView<'_> {
    #[must_use]
    pub fn row(&self) -> (&str, &str) {
        match self {
            Self::Value { table, row_id, .. } | Self::Deleted { table, row_id } => (table, row_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Bound {
    Eq {
        value: ColValue,
    },
    Range {
        lower: Option<ColValue>,
        lower_inclusive: bool,
        upper: Option<ColValue>,
        upper_inclusive: bool,
    },
}

impl Bound {
    #[must_use]
    pub fn holds(&self, held: &ColValue) -> bool {
        use std::cmp::Ordering;
        match self {
            Self::Eq { value } => held.compare(value) == Ordering::Equal,
            Self::Range {
                lower,
                lower_inclusive,
                upper,
                upper_inclusive,
            } => {
                lower
                    .as_ref()
                    .is_none_or(|lower| match held.compare(lower) {
                        Ordering::Less => false,
                        Ordering::Equal => *lower_inclusive,
                        Ordering::Greater => true,
                    })
                    && upper
                        .as_ref()
                        .is_none_or(|upper| match held.compare(upper) {
                            Ordering::Greater => false,
                            Ordering::Equal => *upper_inclusive,
                            Ordering::Less => true,
                        })
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    #[default]
    Asc,
    Desc,
}

/// docs/spec/queries/pagination.yaml, Resumed
#[derive(Debug, Clone, Default)]
pub struct ReadSpec {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<Bound>>,
    pub order: Order,
    pub page_size: Option<usize>,
    pub resume_after_key: Option<Vec<ColValue>>,
}

/// docs/spec/search/consistency.yaml, Staged
#[derive(Debug, Clone, Default)]
pub struct SearchSpec<'a> {
    pub table: String,
    pub index: String,
    pub query: String,
    pub filters: Vec<String>,
    pub filter_values: Option<&'a [u8]>,
    /// docs/spec/search/consistency.yaml, Staged
    pub staged: Vec<SearchRow<'a>>,
    pub deleted: Vec<String>,
    /// docs/spec/search/rank.yaml, Cursor
    pub after: Option<SearchHit>,
    /// docs/spec/search/rank.yaml, Cursor; docs/spec/queries/pagination.yaml, Pass
    pub until: Option<SearchHit>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub id: String,
    pub score: f32,
    pub creation_time: f64,
}

#[derive(Debug, Clone)]
pub struct SearchRow<'a> {
    pub id: String,
    pub creation_time: f64,
    pub fields: &'a [u8],
}

/// docs/spec/search/vector.yaml, Surface
#[derive(Debug, Clone, Default)]
pub struct VectorSpec {
    pub table: String,
    pub index: String,
    pub vector: Vec<f32>,
    pub limit: usize,
    /// docs/spec/search/vector.yaml, Filter
    pub filter: Vec<(String, Option<Vec<u8>>)>,
}

/// docs/spec/search/vector.yaml, Surface
#[derive(Debug, Clone, PartialEq)]
pub struct VectorHit {
    pub id: String,
    pub score: f32,
}

#[derive(Debug, Clone)]
pub struct SearchRanked {
    pub hits: Vec<SearchHit>,
    pub capped: bool,
    pub rows: crate::objects::Objects,
}

impl StoreSchema {
    pub(crate) fn decode(schema: &Self) -> Result<&Self, StorageError> {
        if schema.hash.len() != 64 || !schema.hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(StorageError::Unsatisfiable(
                "store schema hash must be a 64-character hexadecimal SHA-256 digest".to_owned(),
            ));
        }
        let mut tables = FxHashSet::default();
        for table in &schema.tables {
            Ident::decode(&table.name)?;
            if !tables.insert(table.name.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "duplicate table definition {}",
                    table.name
                )));
            }
            table.decode_layout()?;
        }
        Ok(schema)
    }
}

const RESERVED: [&str; 4] = ["id", "identity_key", "creation_time_ms", "data"];

/// docs/spec/runtime/schema.yaml, Reserved
pub(crate) const EMBEDDED: &str = "embedded";

impl TableDef {
    /// docs/spec/runtime/schema.yaml, Reserved
    pub fn validator(&self) -> Result<Option<Value>, StorageError> {
        let mut document = self
            .document
            .as_deref()
            .map(Value::parse)
            .transpose()
            .map_err(|error| StorageError::corrupt("a table's validator", error))?;
        if self.placement == TablePlacement::Replicated
            && let Some(Value::Object(fields)) = document
                .as_mut()
                .and_then(|document| document.get_mut("value"))
        {
            fields.remove(EMBEDDED);
        }
        Ok(document)
    }

    /// docs/spec/storage/migration.md, Widened
    fn widens(&self, earlier: &Self, refused: bool) -> Result<bool, StorageError> {
        let kept = self.placement == earlier.placement
            && self.columns == earlier.columns
            && self.merge_fields == earlier.merge_fields
            && self.indexes == earlier.indexes
            && self.search_indexes == earlier.search_indexes
            && self.vector_indexes == earlier.vector_indexes
            && self.staged_vectors == earlier.staged_vectors
            && self.scope == earlier.scope;
        if !kept || self.document == earlier.document {
            return Ok(kept);
        }
        // docs/spec/storage/outbox.md, Restored
        if self.placement == TablePlacement::Device && refused {
            return Ok(false);
        }
        let (document, held) = (self.validator()?, earlier.validator()?);
        // docs/spec/storage/migration.md, Widened
        let walk = |document: Option<&Value>| document.and_then(|held| Walk::compile(held, None));
        if walk(document.as_ref()) != walk(held.as_ref())
            || !Layout::new(self, document.as_ref()).reads_as(&Layout::new(earlier, held.as_ref()))
        {
            return Ok(false);
        }
        let compiled = |document: Option<Value>| {
            document.map(|document| value::Validator::compile(&document, &[]))
        };
        Ok(match (compiled(document), compiled(held)) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(target), Some(held)) => target.covers(&held),
        })
    }

    fn decode_layout(&self) -> Result<(), StorageError> {
        let mut columns = FxHashSet::default();
        for column in &self.columns {
            Ident::decode(&column.name)?;
            if RESERVED.contains(&column.name.as_str()) {
                return Err(StorageError::ReservedColumn(column.name.clone()));
            }
            if !columns.insert(column.name.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "duplicate column definition {}.{}",
                    self.name, column.name
                )));
            }
        }
        // docs/spec/principles.yaml, Typed
        if let Some(document) = self.document.as_deref() {
            Value::parse(document).map_err(|error| unparsed(&error))?;
        }
        let mut merge_fields = FxHashSet::default();
        for field in &self.merge_fields {
            if field.field.is_empty()
                || field.field.contains('.')
                || !merge_fields.insert(field.field.as_str())
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid or duplicate merge field definition {}.{}",
                    self.name, field.field
                )));
            }
        }
        if self.placement == TablePlacement::Device && !self.merge_fields.is_empty() {
            return Err(StorageError::Unsatisfiable(format!(
                "device table {} cannot declare replicated merge fields",
                self.name
            )));
        }
        let mut indexes = FxHashSet::default();
        for index in &self.indexes {
            Ident::decode(&index.name)?;
            if !indexes.insert(index.name.as_str()) {
                return Err(StorageError::Unsatisfiable(format!(
                    "duplicate index definition {}.{}",
                    self.name, index.name
                )));
            }
            let keys = index.keys();
            if keys.is_empty() {
                return Err(StorageError::Unsatisfiable(format!(
                    "index {}.{} has no columns",
                    self.name, index.name
                )));
            }
            if index.name == "by_id" && !index.built_in() {
                return Err(StorageError::Unsatisfiable(format!(
                    "index {}.by_id must target only id",
                    self.name
                )));
            }
            for column in keys {
                Ident::decode(column)?;
                if !matches!(column.as_str(), "id" | "creation_time_ms")
                    && !columns.contains(column.as_str())
                {
                    return Err(StorageError::Unsatisfiable(format!(
                        "index {}.{} references unknown column {column}",
                        self.name, index.name
                    )));
                }
            }
        }
        for index in &self.search_indexes {
            Ident::decode(&index.name)?;
            if !indexes.insert(index.name.as_str())
                || index.fields.is_empty()
                || index.fields.iter().any(String::is_empty)
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid or duplicate search index definition {}.{}",
                    self.name, index.name
                )));
            }
        }
        // docs/spec/search/vector.yaml, Defined
        for index in &self.vector_indexes {
            Ident::decode(&index.name)?;
            if !indexes.insert(index.name.as_str())
                || index.field.is_empty()
                || !(value::Limits::VECTOR_DIMENSIONS_MIN..=value::Limits::VECTOR_DIMENSIONS_MAX)
                    .contains(&index.dimensions)
                || index.filters.len() > value::Limits::VECTOR_FILTER_FIELDS
                || index.filters.iter().any(String::is_empty)
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid or duplicate vector index definition {}.{}",
                    self.name, index.name
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn commit_source<'a>(
        &self,
        options: &'a CommitOptions,
    ) -> Result<&'a CommitOptions, StorageError> {
        let valid = match self.placement {
            TablePlacement::Replicated => options.source != CommitSource::Device,
            TablePlacement::Device => options.source == CommitSource::Device,
        };
        if valid {
            Ok(options)
        } else {
            Err(StorageError::Unsatisfiable(format!(
                "{:?} commit cannot write {:?} table {}",
                options.source, self.placement, self.name
            )))
        }
    }
}

impl IndexDef {
    pub(crate) fn keys(&self) -> &[String] {
        self.columns.as_ref().unwrap_or(&self.fields)
    }

    pub(crate) fn built_in(&self) -> bool {
        self.name == "by_id" && matches!(self.keys(), [id] if id == "id")
    }

    /// docs/spec/storage/layout.md, Documents
    pub(crate) fn physical(&self) -> Vec<String> {
        let mut out = self.keys().to_vec();
        for column in ["creation_time_ms", "id"] {
            if !out.iter().any(|candidate| candidate == column) {
                out.push(column.to_owned());
            }
        }
        out
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LocalDocumentId<'a>(&'a str);

impl std::ops::Deref for LocalDocumentId<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl<'a> LocalDocumentId<'a> {
    pub(crate) fn decode(table: &str, document_id: &'a str) -> Option<Self> {
        value::Minted::decode(document_id)
            .is_some_and(|id| id.table == table)
            .then_some(Self(document_id))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Ident<'a>(&'a str);

impl std::ops::Deref for Ident<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl<'a> Ident<'a> {
    pub(crate) fn decode(name: &'a str) -> Result<Self, StorageError> {
        let bytes = name.as_bytes();
        let valid = !bytes.is_empty()
            && bytes.len() <= 64
            && !bytes[0].is_ascii_digit()
            && bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
            && !KEYWORDS
                .iter()
                .any(|keyword| keyword.eq_ignore_ascii_case(name));
        valid
            .then_some(Self(name))
            .ok_or_else(|| StorageError::InvalidIdent(name.to_owned()))
    }
}

const KEYWORDS: [&str; 30] = [
    "all", "and", "as", "by", "create", "delete", "drop", "exists", "from", "group", "if", "in",
    "index", "insert", "into", "is", "key", "limit", "not", "null", "on", "or", "order", "primary",
    "select", "table", "unique", "update", "values", "where",
];

#[cold]
#[optimize(size)]
#[inline(never)]
fn unparsed(error: &str) -> StorageError {
    StorageError::InvalidArgument(format!(
        "Invalid JSON in a table's document validator: {error}"
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unbatched(refusal: value::Refusal) -> StorageError {
    StorageError::undecoded("a batch's document", refusal.to_string())
}

impl From<Option<Value>> for ColValue {
    /// docs/spec/storage/layout.md, Tagged
    fn from(value: Option<Value>) -> Self {
        match value {
            None => Self::Undefined,
            Some(Value::Null) => Self::Null,
            Some(Value::String(text)) => Self::Text(text),
            Some(Value::Float64(number)) => Self::Real(number),
            Some(Value::Int64(number)) => Self::Integer(number),
            Some(Value::Boolean(flag)) => Self::Bool(flag),
            Some(Value::CommitTs) => Self::PendingCommitTs,
            Some(compound @ (Value::Bytes(_) | Value::Array(_) | Value::Object(_))) => {
                Self::Compound(compound)
            }
        }
    }
}
