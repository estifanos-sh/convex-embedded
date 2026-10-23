use std::borrow::Cow;
use std::sync::Arc;

use rustc_hash::FxHashSet;
use value::Value;

use super::CommitOptions;
use crate::StorageError;

/// A value extracted for an indexed/queryable column or bound. User-extracted index columns are
/// stored as the order-preserving byte key produced by [`ColValue::encode_key`] (see below);
/// `Undefined` is distinct from `Null` because Convex orders a missing field before an explicit
/// null.
#[derive(Debug, Clone, PartialEq)]
pub enum ColValue {
    Undefined,
    Null,
    Text(String),
    Real(f64),
    Integer(i64),
    /// A write-only marker. `EmbeddedStore::commit` replaces it before it writes a document or
    /// index key, so it must never reach a durable key encoder.
    PendingCommitTs,
    Bool(bool),
    /// Bytes, an array or an object, keyed by Convex's sort key (`sort.rs`).
    Compound(Value),
}

impl ColValue {
    /// The column a value is. An absent field is [`ColValue::Undefined`].
    #[must_use]
    pub fn of(value: Option<&Value>) -> Self {
        match value {
            None => Self::Undefined,
            Some(Value::Null) => Self::Null,
            Some(Value::String(text)) => Self::Text(text.clone()),
            Some(Value::Float64(number)) => Self::Real(*number),
            Some(Value::Int64(number)) => Self::Integer(*number),
            Some(Value::Boolean(flag)) => Self::Bool(*flag),
            Some(Value::CommitTs) => Self::PendingCommitTs,
            Some(compound @ (Value::Bytes(_) | Value::Array(_) | Value::Object(_))) => {
                Self::Compound(compound.clone())
            }
        }
    }

    /// The value a column holds; `None` for [`ColValue::Undefined`].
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

    /// `memcmp` over the two columns' [`Self::encode_key`] keys, without building them.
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

    /// Encode this value into an order-preserving byte key: `memcmp` over two keys equals Convex
    /// `compareValues` over the two values. A leading tag byte = the Convex type ordinal
    /// (undefined < null < int64 < float64 < boolean < string), then an order-preserving payload;
    /// bytes, an array or an object is Convex's own sort key, whose tags sort above those.
    /// User-extracted index columns store this key as a byte field of the index key, so the
    /// keyspace is already in exact Convex order — no JS reorder needed.
    ///
    /// Floats use the standard IEEE-754 big-endian total-order transform: exact for every finite
    /// value, ±0 (`-0` strictly below `+0`), ±Infinity, and any NaN a JS program can produce (all
    /// JS NaNs share one bit pattern, which sorts after every non-NaN number, matching Convex).
    /// The only divergence is the relative order of *distinct* same-sign NaN payloads, which
    /// Convex tie-breaks by little-endian bits — unreachable without hand-built typed arrays.
    #[must_use]
    pub fn encode_key(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(9);
        self.write_key(&mut out);
        out
    }

    /// Appends [`Self::encode_key`]'s key to `out`.
    pub(crate) fn write_key(&self, out: &mut Vec<u8>) {
        self.write_key_in(out, None);
    }

    /// Appends the key of this value in a column whose text is keyed as `ids` says
    /// ([`Self::write_text_in`]).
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

    /// Appends the key of text whose UTF-8 is `text`.
    pub(crate) fn write_text(out: &mut Vec<u8>, text: &[u8]) {
        out.push(TEXT);
        out.extend_from_slice(text);
    }

    /// Appends the key of the id whose sixteen bytes are `bits` in a column whose values the
    /// schema types as ids of its table: what [`Self::write_text_in`] keys its text as.
    pub(crate) fn write_minted(out: &mut Vec<u8>, bits: &[u8; 16]) {
        out.push(MINTED);
        out.extend_from_slice(bits);
    }

    /// Appends the key of text whose UTF-8 is `text` in a column whose values the schema types as
    /// ids of the table `ids` names, or as [`Self::write_text`] keys it when `ids` is `None`.
    ///
    /// Every minted id of that table is `<table>|<36 lowercase hex>` ([`value::Minted`]), so the
    /// column keys one as its sixteen bytes after a tag: those texts share their prefix and their
    /// length, hex digits order as their nibbles do, and the last four digits are the first 32's
    /// check, so the bytes order as the texts. Any other text is keyed so that it sorts among them
    /// exactly where it sorts as text, whatever it holds: below every id, its text after a lower
    /// tag; above every id, after a higher one; and between two, the bytes of the id just below
    /// it, then a byte above the column's end, then the text past the prefix, which orders the
    /// texts that fall between the same two ids.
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

    /// Where the text `rest`, read after the prefix of an id of `table`, sorts among the ids'
    /// suffixes, as their 128-bit values: one of them, just after one, or `None` below every one.
    /// A suffix is 32 lowercase hex digits and then its 4 check digits, which its 32 decide, so
    /// text holding an id's 32 digits sorts below that id when what follows sorts below its check.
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
        // The suffixes that start with the digits held lie in one run: past them `rest` holds a
        // byte that is no lowercase hex digit, or ends. Below the run, it follows the suffix just
        // before the run; above it, the run's last; between its digits and its letters, the last
        // suffix whose next digit is a numeral.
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

    /// Inverse of [`ColValue::encode_key`]; reconstructs the value from a stored order key so the
    /// store can mint cursors from the last row of a page.
    #[must_use]
    pub fn decode_key(bytes: &[u8]) -> Option<ColValue> {
        Self::decode_key_in(bytes, None)
    }

    /// Inverse of `write_key_in` for a column whose text is keyed as `ids` says.
    #[must_use]
    pub fn decode_key_in(bytes: &[u8], ids: Option<&str>) -> Option<ColValue> {
        if let (Some(table), Some(&(MINTED | ABOVE))) = (ids, bytes.first()) {
            return Self::decode_id(bytes, table).map(ColValue::Text);
        }
        match bytes.first()? {
            0x00 => Some(ColValue::Undefined),
            0x01 => Some(ColValue::Null),
            0x02 => {
                let raw = u64::from_be_bytes(bytes.get(1..9)?.try_into().ok()?);
                Some(ColValue::Integer(i64::from_be_bytes(
                    (raw ^ 0x8000_0000_0000_0000).to_be_bytes(),
                )))
            }
            0x03 => {
                let key = u64::from_be_bytes(bytes.get(1..9)?.try_into().ok()?);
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

    /// The text a key [`Self::write_text_in`] wrote for an id column of `table` holds after its
    /// `MINTED` or `ABOVE` tag.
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

/// The tag of a text's key, and in an id column of a text below every id.
const TEXT: u8 = 0x05;
/// In an id column, the tag of an id's sixteen bytes, and of a text between two ids.
const MINTED: u8 = 0x06;
/// In an id column, the tag of a text above every id.
const ABOVE: u8 = 0x07;
/// In an id column, the byte between the id just below a text and the text, above the end of a
/// column's key.
const BETWEEN: u8 = 0x01;
/// The hex digits after an id's prefix.
const ID_DIGITS: usize = 32;

/// Where a text sorts among the suffixes of an id column's ids.
enum Placed {
    /// It is the suffix of this id.
    Id(u128),
    /// It sorts just after this id, before the next.
    After(u128),
}

/// A user-declared, extracted index column. Mirrors the TS `ColumnDef`. Index columns store the
/// order-preserving key from `ColValue::write_key_in` as bytes, so any value type sorts
/// correctly; the store reads from the table's validator whether a column's values are ids of one
/// table, whose minted ids its keys pack.
#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub name: String,
    pub field: Option<String>,
}

/// A secondary index over one or more extracted columns. Mirrors the TS `IndexDef`.
#[derive(Debug, Clone)]
pub struct IndexDef {
    pub name: String,
    pub fields: Vec<String>,
    pub columns: Option<Vec<String>>,
}

/// A table: its document store plus extracted columns and indexes. Mirrors the TS `TableDef`.
#[derive(Debug, Clone)]
pub struct TableDef {
    pub name: String,
    pub placement: TablePlacement,
    pub columns: Vec<ColumnDef>,
    pub merge_fields: Vec<MergeFieldDef>,
    /// The table's document validator, as the `ValidatorJSON` the application declared: a write's
    /// row is checked against it (`Doc::check`), it is part of the schema the candidate reports
    /// back, and a table the target no longer declares has no other copy of its validator to fall
    /// back on.
    pub document: Option<value::Encoded>,
    pub indexes: Vec<IndexDef>,
    /// Full-text indexes, each an [`IndexDef`] whose first field is the string field it tokenizes
    /// and whose other fields an equality filter may name.
    pub search_indexes: Vec<IndexDef>,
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
    /// Whether the schema declares the field `v.optional(…)`. Only a required field materializes
    /// its kind's empty value when no causal state exists; an optional one stays absent so an
    /// application can still tell "never initialized" from "initialized and empty".
    pub optional: bool,
    /// A `doc` field's projection validator, carried for the same reason as
    /// [`TableDef::document`].
    pub projection: Option<value::Encoded>,
    /// A `doc` field's nested kinds, key by key, as `e.doc` reads them off its projection: where
    /// a nested text reads rich.
    pub shape: Option<value::Encoded>,
    /// A `set` field's member validator, carried for the same reason as [`TableDef::document`].
    pub member: Option<value::Encoded>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeFieldKind {
    Count,
    Set,
    Doc,
    Text,
}

/// The full schema handed to `setup`. Mirrors the TS `StoreSchema`.
#[derive(Debug, Clone, Default)]
pub struct StoreSchema {
    /// Canonical SHA-256 over the complete application schema, including validators.
    pub hash: String,
    pub tables: Vec<Arc<TableDef>>,
}

/// One page of a scan. Each document crosses as the row its table stores: `rows` holds, in scan
/// order, its id, its creation time and its fields as its table's [`value::Shape`] of `shape`
/// writes them, every string's text gathered ahead of them (`data::Records`). `cursor` is `None`
/// when the scan is exhausted.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    /// The id of the shape the rows are written under, whose names `Doc::names` answers.
    pub shape: u32,
    pub rows: value::Parts,
    /// The key past which the next page starts, one value per physical order column (`index
    /// columns…, creation_time_ms, id`), when more rows follow.
    pub next: Option<Vec<ColValue>>,
}

impl Page {}

/// One document as the row its table stores, framed as [`Page::rows`] frames each of its rows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub shape: u32,
    pub row: value::Parts,
}

/// A `doc_write`. Mirrors the TS `DocWrite`.
///
/// `data` is the encoding of the document's object without the `_id`/`_creationTime` keys, which
/// the store keeps in the row's key: a write stores it without building it. `insert` names a row
/// whose id the runtime minted in this transaction, which no stored row holds.
#[derive(Debug, Clone)]
pub struct DocWrite<'a> {
    pub table: String,
    pub id: String,
    pub data: Cow<'a, [u8]>,
    pub creation_time: f64,
    pub insert: bool,
}

/// A delete by id. Mirrors the TS `DeleteIn`.
#[derive(Debug, Clone)]
pub struct DeleteIn {
    pub table: String,
    pub id: String,
}

/// The tables a file's reads watch, as the TypeScript runtime's `STORAGE_TABLES` names them.
const STORAGE_TABLES: [&str; 3] = ["_storage", "_pending_uploads", "_id_mappings"];

/// A batch of `doc_writes` and deletes applied in one transaction. Mirrors the TS `WriteBatch`.
#[derive(Debug, Clone, Default)]
pub struct WriteBatch<'a> {
    pub doc_writes: Vec<DocWrite<'a>>,
    pub deletes: Vec<DeleteIn>,
    /// The value each collaborative field this batch writes holds once the mutation ends, which
    /// the commit diffs against the field's overlay and authors as the mutation's record. A row
    /// the batch inserts names every collaborative field it holds.
    pub field_writes: Vec<FieldWrite>,
    pub fresh_ids: Vec<RowKey>,
    pub data_only_ids: Vec<RowKey>,
    pub id_mappings: Vec<IdMapping>,
    pub schedules: Vec<super::ScheduledJob>,
    /// The scheduled job this batch is the mutation of, completed in the batch's own commit.
    pub completes: Option<super::JobCompletion>,
    /// Jobs cancelled in the batch's own commit; a device commit cancels only device-only jobs.
    pub cancels: Vec<super::JobCompletion>,
    /// Files the batch deletes in its own commit, by the device's own storage id.
    pub file_deletes: Vec<String>,
    /// Whether the commit stores files beside the batch, which changes what file reads watch.
    pub files_stored: bool,
    /// Payload ordinals whose encoded document/column values require commit timestamp resolution.
    pub commit_ts_doc_writes: Vec<usize>,
}

impl WriteBatch<'_> {
    /// The tables this batch touches, each once, in first-touch order: its rows' tables, then
    /// the system tables its effects write.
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

    /// The system tables the batch's effects write: its scheduled jobs, its id mappings, and
    /// every table a file read watches when it deletes a file.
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

    pub(crate) fn changes(&self) -> Result<Vec<RowChange>, StorageError> {
        let mut changes = Vec::with_capacity(self.doc_writes.len() + self.deletes.len());
        for doc_write in &self.doc_writes {
            changes.push(RowChange {
                op: RowChangeOp::Write,
                table: doc_write.table.clone(),
                id: doc_write.id.clone(),
                row: Some(doc_write.row()?),
            });
        }
        for delete in &self.deletes {
            changes.push(RowChange {
                op: RowChangeOp::Delete,
                table: delete.table.clone(),
                id: delete.id.clone(),
                row: None,
            });
        }
        Ok(changes)
    }
}

impl DocWrite<'_> {
    /// The document as a page reader would materialize it.
    pub(crate) fn row(&self) -> Result<value::Value, StorageError> {
        let value::Value::Object(mut fields) =
            value::Value::decode(&self.data).map_err(crate::data::refused)?
        else {
            return Err(StorageError::Decode {
                expected: "document data object",
                index: 0,
                got: "another value".to_owned(),
            });
        };
        fields.insert("_id".to_owned(), value::Value::String(self.id.clone()));
        fields.insert(
            "_creationTime".to_owned(),
            value::Value::Float64(self.creation_time),
        );
        Ok(value::Value::Object(fields))
    }

    /// A row's fields as a local document write, keeping its creation time when they carry one.
    pub(crate) fn listed(
        table: &TableDef,
        local_id: &str,
        mut fields: crate::data::Fields,
        now_ms: i64,
    ) -> Self {
        let creation_time = match fields.remove("_creationTime") {
            Some(value::Value::Float64(time)) => time,
            _ => crate::clock::float(now_ms),
        };
        fields.remove("_id");
        Self {
            creation_time,
            data: Cow::Owned(value::Value::Object(fields).encode()),
            id: local_id.to_owned(),
            table: table.name.clone(),
            insert: false,
        }
    }
}

/// The value a mutation left in one collaborative field, its ids named by lineage.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldWrite {
    pub row: RowKey,
    pub field: String,
    pub value: value::Value,
}

/// One row-level change produced by a committed batch.
#[derive(Debug, Clone, PartialEq)]
pub struct RowChange {
    pub op: RowChangeOp,
    pub table: String,
    pub id: String,
    /// The written row, its id and creation time among its fields; absent for deletes.
    pub row: Option<value::Value>,
}

/// Row change operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowChangeOp {
    Write,
    Delete,
}

/// Durable mapping between a locally-created id and the eventual Convex server id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdMapping {
    pub table: String,
    pub local_id: String,
    pub mapping: IdMappingContent,
    pub created_time: i64,
    pub updated_time: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdMappingContent {
    Local,
    Mapped { convex_id: String },
    Deleted { convex_id: Option<String> },
}

impl IdMappingContent {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Mapped { .. } => "mapped",
            Self::Deleted { .. } => "deleted",
        }
    }

    #[must_use]
    pub fn decode(state: &str, convex_id: Option<String>) -> Option<Self> {
        match (state, convex_id) {
            ("local", None) => Some(Self::Local),
            ("mapped", Some(convex_id)) => Some(Self::Mapped { convex_id }),
            ("deleted", convex_id) => Some(Self::Deleted { convex_id }),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn convex_id(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Mapped { convex_id } => Some(convex_id),
            Self::Deleted { convex_id } => convex_id.as_deref(),
        }
    }

    pub(crate) fn into_convex_id(self) -> Option<String> {
        match self {
            Self::Local => None,
            Self::Mapped { convex_id } => Some(convex_id),
            Self::Deleted { convex_id } => convex_id,
        }
    }
}

impl IdMapping {
    #[must_use]
    pub fn convex_id(&self) -> Option<&str> {
        self.mapping.convex_id()
    }
}

/// Row identity for one projected Doc document.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowKey {
    pub table: String,
    pub document_id: String,
}

/// A per-column bound for a scan/count. Mirrors the TS `Bound` union.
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
    /// Whether the column `held` falls within this bound.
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

/// Scan ordering. Mirrors the TS `"asc" | "desc"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Order {
    #[default]
    Asc,
    Desc,
}

/// A paged scan request. Mirrors the TS `ReadSpec`.
///
/// Scans are total: every `(table, index, bounds, order)` compiles. Bounds a key range cannot
/// represent exactly are widened (worst case dropped), so a page may over-approximate — callers
/// re-check exact order/bounds on the decoded documents.
///
/// Pages resume after a key over the physical order columns
/// (`index columns…, creation_time_ms, id`). Cursors are stable under inserts and deletes outside
/// the visited prefix; a row whose key columns are patched mid-pagination may be seen twice or
/// skipped, matching Convex pagination semantics.
#[derive(Debug, Clone, Default)]
pub struct ReadSpec {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<Bound>>,
    pub order: Order,
    /// Max rows in this page, `1..=READ_CAP`. Defaults to `DEFAULT_READ_PAGE`.
    pub page_size: Option<usize>,
    /// Resume strictly after this key tuple, one value per physical order column (`index
    /// columns…, creation_time_ms, id`): a prior page's `next`.
    pub resume_after_key: Option<Vec<ColValue>>,
    /// merge field paths the caller discloses. When present, a document read materialises only
    /// these fields; when absent every declared merge field is materialised. Undisclosed fields are
    /// still guarded out of results, so this only decides which values are computed.
    pub merge: Option<Vec<String>>,
}

/// A search read: the rows of `index` matching `query` and every filter, in relevance order,
/// strictly past `after`, at most `limit`, with a mutation's `staged` rows laid over the store's.
#[derive(Debug, Clone, Default)]
pub struct SearchSpec<'a> {
    pub table: String,
    pub index: String,
    pub query: String,
    /// Each equality filter's field, in order.
    pub filters: Vec<String>,
    /// The encoding of an object holding the `n`th filter's value under `f<n>`, absent for a
    /// missing field.
    pub filter_values: Option<&'a [u8]>,
    pub after: Option<SearchKey>,
    /// The mutation's staged rows of the table, and the ids it staged deletes of.
    pub staged: Vec<SearchRow<'a>>,
    pub deleted: Vec<String>,
}

/// A row a mutation staged, as a search reads it: its id, creation time and its fields' encoding.
#[derive(Debug, Clone)]
pub struct SearchRow<'a> {
    pub id: String,
    pub creation_time: f64,
    pub fields: &'a [u8],
}

/// A result's place in relevance order: its score, then its creation time, then its id.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchKey {
    pub score: f64,
    pub creation_time: f64,
    pub id: String,
}

impl<'a> SearchSpec<'a> {
    /// Reads a search's `overlay`, the encoding of `{ filters, filterValues, after?, staged,
    /// deleted }` as the binding carries it: the filter fields and their values, the cursor, and
    /// the mutation's staged rows (`{ id, creationTime, fields }`) and deleted ids; `None` for any
    /// other shape.
    #[must_use]
    #[inline(never)]
    pub fn overlaid(mut self, overlay: &'a [u8]) -> Option<Self> {
        let text = |value: &[u8]| crate::data::Data::text(value).map(std::borrow::Cow::into_owned);
        let number = |value: &[u8]| {
            let mut input = value::Reader::new(value);
            (input.byte().ok()? == value::Tag::FLOAT64).then(|| input.f64().ok())?
        };
        let items = |value: &'a [u8]| -> Option<Vec<&'a [u8]>> {
            let mut input = value::Reader::new(value);
            (input.byte().ok()? == value::Tag::ARRAY).then_some(())?;
            (0..input.count().ok()?)
                .map(|_| value::Value::span(&mut input).ok())
                .collect()
        };
        let texts = |value: &'a [u8]| -> Option<Vec<String>> {
            items(value)?.into_iter().map(text).collect()
        };
        let (mut staged, mut deleted, mut filters) = (None, None, None);
        for (name, value) in value::Entries::new(overlay).ok()? {
            match name {
                "after" => {
                    let (mut score, mut creation_time, mut id) = (None, None, None);
                    for (name, value) in value::Entries::new(value).ok()? {
                        match name {
                            "score" => score = number(value),
                            "creationTime" => creation_time = number(value),
                            "id" => id = text(value),
                            _ => {}
                        }
                    }
                    self.after = Some(SearchKey {
                        score: score?,
                        creation_time: creation_time?,
                        id: id?,
                    });
                }
                "deleted" => deleted = Some(texts(value)?),
                "filters" => filters = Some(texts(value)?),
                "filterValues" => self.filter_values = Some(value),
                "staged" => staged = Some(items(value)?),
                _ => {}
            }
        }
        for row in staged? {
            let (mut id, mut creation_time, mut fields) = (None, None, None);
            for (name, value) in value::Entries::new(row).ok()? {
                match name {
                    "id" => id = text(value),
                    "creationTime" => creation_time = number(value),
                    "fields" => fields = Some(value),
                    _ => {}
                }
            }
            self.staged.push(SearchRow {
                id: id?,
                creation_time: creation_time?,
                fields: fields?,
            });
        }
        self.deleted = deleted?;
        self.filters = filters?;
        Some(self)
    }
}

/// A search read's answer: every ranked id past the cursor, each with its score and creation
/// time, and the stored rows of the leading ones, read in the transaction that ranked them.
#[derive(Debug, Clone)]
pub struct SearchRanked {
    pub ids: Vec<String>,
    pub scores: Vec<f64>,
    pub times: Vec<f64>,
    /// Whether rows past the ranked cap match too.
    pub capped: bool,
    /// The store's version the ranking read, which a later read of its rows names.
    pub version: i64,
    /// The stored rows of the first ranked ids the caller asked for, in rank order, leaving out
    /// the rows the mutation staged.
    pub rows: crate::objects::Objects,
}

impl StoreSchema {
    /// Refuses a schema whose hash, table, column, field, or index names cannot be laid out.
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

/// Columns every document table keeps, which no declared column may take.
const RESERVED: [&str; 4] = ["id", "identity_key", "creation_time_ms", "data"];

impl TableDef {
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
        let mut merge_fields = FxHashSet::default();
        for field in &self.merge_fields {
            if field.field.is_empty() || !merge_fields.insert(field.field.as_str()) {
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
        Ok(())
    }

    /// Refuses a commit whose source cannot write this table's placement.
    pub(crate) fn commit_source<'a>(
        &self,
        options: &'a CommitOptions,
    ) -> Result<&'a CommitOptions, StorageError> {
        let valid = match self.placement {
            TablePlacement::Replicated => !options.is_device(),
            TablePlacement::Device => options.is_device(),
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
    /// The columns the index keys on, as declared.
    pub(crate) fn keys(&self) -> &[String] {
        self.columns.as_ref().unwrap_or(&self.fields)
    }

    /// The `by_id` index every table declares, which its primary key serves.
    pub(crate) fn built_in(&self) -> bool {
        self.name == "by_id" && matches!(self.keys(), [id] if id == "id")
    }

    /// The physical key columns: the declared keys, then the creation time and id that make
    /// every index a total order.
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

/// A document id this device minted for a row of a table ([`value::Minted`]).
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

/// A table, column, or index name: a bare identifier that is never a keyword.
#[derive(Clone, Copy)]
pub(crate) struct Ident<'a>(&'a str);

impl std::ops::Deref for Ident<'_> {
    type Target = str;

    fn deref(&self) -> &str {
        self.0
    }
}

impl<'a> Ident<'a> {
    /// A bare identifier, and never a keyword, so every host spells it verbatim.
    pub(crate) fn decode(name: &'a str) -> Result<Self, StorageError> {
        let bytes = name.as_bytes();
        let valid = !bytes.is_empty()
            && bytes.len() <= 64
            && !bytes[0].is_ascii_digit()
            && bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
            && !KEYWORDS.contains(&name.to_ascii_lowercase().as_str());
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
