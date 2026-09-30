use rustc_hash::FxHashSet;
use serde::{de, Deserialize, Deserializer, Serialize};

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
}

impl ColValue {
    /// Encode this value into an order-preserving byte key: `memcmp` over two keys equals Convex
    /// `compareValues` over the two values. A leading tag byte = the Convex type ordinal
    /// (undefined < null < int64 < float64 < boolean < string), then an order-preserving payload.
    /// User-extracted index columns store this key as a byte field of the index key, so the
    /// keyspace is already in exact Convex order — no JS reorder needed.
    ///
    /// Floats use the standard IEEE-754 big-endian total-order transform: exact for every finite
    /// value, ±0 (`-0` strictly below `+0`), ±Infinity, and any NaN a JS program can produce (all
    /// JS NaNs share one bit pattern, which sorts after every non-NaN number, matching Convex).
    /// The only divergence is the relative order of *distinct* same-sign NaN payloads, which
    /// Convex tie-breaks by little-endian bits — unreachable without hand-built typed arrays.
    #[must_use]
    pub(crate) fn encode_key(&self) -> Vec<u8> {
        match self {
            ColValue::Undefined => vec![0x00],
            ColValue::Null => vec![0x01],
            ColValue::Integer(n) => {
                let mut out = Vec::with_capacity(9);
                out.push(0x02);
                let bits = u64::from_be_bytes(n.to_be_bytes());
                out.extend_from_slice(&(bits ^ 0x8000_0000_0000_0000).to_be_bytes());
                out
            }
            ColValue::PendingCommitTs => ColValue::Integer(i64::MAX).encode_key(),
            ColValue::Real(f) => {
                let bits = f.to_bits();
                let key = if bits & 0x8000_0000_0000_0000 != 0 {
                    !bits
                } else {
                    bits ^ 0x8000_0000_0000_0000
                };
                let mut out = Vec::with_capacity(9);
                out.push(0x03);
                out.extend_from_slice(&key.to_be_bytes());
                out
            }
            ColValue::Bool(b) => vec![0x04, u8::from(*b)],
            ColValue::Text(s) => {
                let mut out = Vec::with_capacity(1 + s.len());
                out.push(0x05);
                out.extend_from_slice(s.as_bytes());
                out
            }
        }
    }

    /// Inverse of [`ColValue::encode_key`]; reconstructs the value from a stored order key so the
    /// store can mint cursors from the last row of a page.
    #[must_use]
    pub fn decode_key(bytes: &[u8]) -> Option<ColValue> {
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
            _ => None,
        }
    }
}

/// The wire form of a tagged scalar. At most one of `text`/`real`/`int`/`bool`/`commitTs` may be
/// set; `undef` marks a Convex `undefined`; all absent is `null`. `crates/node` resolves the
/// identical shape out of the napi object in `to_value`, so a change here is a change there.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireScalar {
    text: Option<String>,
    #[serde(default, deserialize_with = "decode_real")]
    real: Option<f64>,
    int: Option<String>,
    #[serde(rename = "bool")]
    boolean: Option<bool>,
    undef: Option<bool>,
    commit_ts: Option<bool>,
}

impl WireScalar {
    fn into_value(self) -> Result<ColValue, String> {
        let count = usize::from(self.text.is_some())
            + usize::from(self.real.is_some())
            + usize::from(self.int.is_some())
            + usize::from(self.boolean.is_some())
            + usize::from(self.commit_ts.is_some());
        if count > 1 || (count == 1 && self.undef == Some(true)) {
            return Err("multiple scalar value tags set".to_owned());
        }
        match (
            self.text,
            self.real,
            self.int,
            self.boolean,
            self.undef,
            self.commit_ts,
        ) {
            (_, _, _, _, Some(true), _) => Ok(ColValue::Undefined),
            (Some(value), None, None, None, _, None) => Ok(ColValue::Text(value)),
            (None, Some(value), None, _, _, None) => Ok(ColValue::Real(value)),
            (None, None, Some(value), None, _, None) => value
                .parse()
                .map(ColValue::Integer)
                .map_err(|error| format!("invalid i64 value: {error}")),
            (None, None, None, Some(value), _, None) => Ok(ColValue::Bool(value)),
            (None, None, None, None, _, Some(true)) => Ok(ColValue::PendingCommitTs),
            (None, None, None, None, _, None) => Ok(ColValue::Null),
            (None, None, None, None, _, Some(false)) => {
                Err("commitTs marker must be true".to_owned())
            }
            _ => Err("invalid scalar tags".to_owned()),
        }
    }
}

/// JSON text carries no NaN, no ±Infinity, and no −0, so a transport that spells its payload as
/// JSON escapes such a double as `{"$float":"<16 hex>"}`. napi hands `crates/node` a real `f64`
/// and escapes nothing; both paths land on the same [`ColValue::Real`].
fn decode_real<'de, D>(deserializer: D) -> Result<Option<f64>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum WireReal {
        Number(f64),
        Bits {
            #[serde(rename = "$float")]
            bits: String,
        },
    }

    match Option::<WireReal>::deserialize(deserializer)? {
        None => Ok(None),
        Some(WireReal::Number(value)) => Ok(Some(value)),
        Some(WireReal::Bits { bits }) => {
            if bits.len() != 16 || !bits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(de::Error::custom(
                    "float marker must contain 16 hexadecimal digits",
                ));
            }
            u64::from_str_radix(&bits, 16)
                .map(f64::from_bits)
                .map(Some)
                .map_err(de::Error::custom)
        }
    }
}

impl<'de> Deserialize<'de> for ColValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        WireScalar::deserialize(deserializer)?
            .into_value()
            .map_err(de::Error::custom)
    }
}

fn null_value() -> ColValue {
    ColValue::Null
}

/// A user-declared, extracted index column. Mirrors the TS `ColumnDef`. Index columns store the
/// order-preserving key from [`ColValue::encode_key`] as bytes, so they carry no type —
/// any value type sorts correctly.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnDef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// A secondary index over one or more extracted columns. Mirrors the TS `IndexDef`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexDef {
    pub name: String,
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<String>>,
}

/// A table: its document store plus extracted columns and indexes. Mirrors the TS `TableDef`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableDef {
    pub name: String,
    pub placement: TablePlacement,
    pub columns: Vec<ColumnDef>,
    #[serde(default)]
    pub merge_fields: Vec<MergeFieldDef>,
    #[serde(default)]
    pub local_fields: Vec<LocalFieldDef>,
    /// The table's document validator, as the `ValidatorJSON` the application declared. The store
    /// never reads it, but it is part of the schema the candidate reports back: a setup workspace
    /// is built from the stored source schema, and a table the target no longer declares has no
    /// other copy of its validator to fall back on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<serde_json::Value>,
    pub indexes: Vec<IndexDef>,
    /// Full-text indexes, each an [`IndexDef`] whose first field is the string field it tokenizes
    /// and whose other fields an equality filter may name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub search_indexes: Vec<IndexDef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum TablePlacement {
    #[serde(rename = "replicated")]
    Replicated,
    #[serde(rename = "device")]
    Device,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalFieldDef {
    pub field: String,
    /// The field's declared validator, carried for the same reason as [`TableDef::document`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validator: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeFieldDef {
    pub field: String,
    pub kind: MergeFieldKind,
    /// Whether the schema declares the field `v.optional(…)`. Only a required field materializes
    /// its kind's empty value when no causal state exists; an optional one stays absent so an
    /// application can still tell "never initialized" from "initialized and empty".
    #[serde(default)]
    pub optional: bool,
    /// A `doc` field's projection validator, carried for the same reason as
    /// [`TableDef::document`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<serde_json::Value>,
    #[serde(default)]
    pub paged: bool,
    /// A `set` field's member validator, carried for the same reason as [`TableDef::document`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum MergeFieldKind {
    #[serde(rename = "count")]
    Count,
    #[serde(rename = "set")]
    Set,
    #[serde(rename = "doc")]
    Doc,
    #[serde(rename = "text")]
    Text,
}

/// The full schema handed to `setup`. Mirrors the TS `StoreSchema`.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreSchema {
    /// Canonical SHA-256 over the complete application schema, including validators.
    pub hash: String,
    /// Build-stamped identity of the optional setup action passed to `open()`.
    #[serde(default)]
    pub setup_hash: String,
    pub tables: Vec<TableDef>,
}

/// One read of a document batch.
#[derive(Debug, Clone)]
pub enum DocRead {
    /// One document, materialising only the merge fields named (`None` keeps every one).
    Doc {
        table: String,
        id: String,
        fields: Option<Vec<String>>,
    },
    Page(ReadSpec),
    Version {
        table: String,
        id: String,
    },
}

/// What one read of a document batch answers.
#[derive(Debug, Clone, PartialEq)]
pub enum DocAnswer {
    Doc(Option<Row>),
    Page(Page),
    Version(Option<i64>),
}

/// One page of a scan. Each document crosses as the row its table stores: `rows` holds, in scan
/// order, its id, its creation time's eight little-endian bytes, then its fields as its table's
/// [`value::Shape`] of `shape` writes them, length first. A key page's rows hold no fields.
/// `cursor` is `None` when the scan is exhausted.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Page {
    pub shape: Vec<String>,
    pub rows: Vec<u8>,
    pub cursor: Option<String>,
    /// Sidecar per-row adoption versions (`localId -> pull seq`) for a document page. It stays
    /// outside compact app-row JSON and is empty for key pages.
    pub versions: std::collections::BTreeMap<String, i64>,
    /// Device-only field overlays keyed by local row id. They never enter `text`, hashes, or wire
    /// witnesses; a device-facing runtime may merge this sidecar after the replicated read.
    pub local_fields:
        std::collections::BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
}

#[cold]
#[inline(never)]
fn unframed(refusal: value::Refusal) -> StorageError {
    StorageError::Decode {
        expected: "a page row",
        index: refusal.at,
        got: refusal.expected.to_owned(),
    }
}

impl Page {
    /// Each document's id, creation time and stored fields, borrowed from the page.
    pub fn rows(&self) -> impl Iterator<Item = Result<(&str, f64, &[u8]), StorageError>> {
        framed(&self.rows)
    }

    /// Each document as the value a reader is handed: its fields beside `_id` and `_creationTime`.
    pub fn documents(&self) -> Result<Vec<value::Value>, StorageError> {
        documents(&self.shape, &self.rows)
    }
}

/// One document as the row its table stores, framed as one of [`Page::rows`]: its id, its
/// creation time, then its fields as its table's [`value::Shape`] of `shape` writes them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub shape: Vec<String>,
    pub row: Vec<u8>,
}

impl Row {
    /// The document as the value a reader is handed: its fields beside `_id` and `_creationTime`.
    pub fn document(&self) -> Result<value::Value, StorageError> {
        documents(&self.shape, &self.row)?.pop().ok_or_else(|| {
            unframed(value::Refusal {
                at: 0,
                expected: "a document row",
            })
        })
    }
}

fn framed(rows: &[u8]) -> impl Iterator<Item = Result<(&str, f64, &[u8]), StorageError>> {
    let mut input = value::Reader::new(rows);
    let mut failed = false;
    std::iter::from_fn(move || {
        if failed || input.at() == rows.len() {
            return None;
        }
        let row = (|| Ok((input.text()?, input.f64()?, input.slice()?)))().map_err(unframed);
        failed = row.is_err();
        Some(row)
    })
}

fn documents(shape: &[String], rows: &[u8]) -> Result<Vec<value::Value>, StorageError> {
    let shape = value::Shape::new(shape.iter().cloned());
    framed(rows)
        .map(|row| {
            let (id, creation_time, data) = row?;
            let mut fields = shape.decode(data).map_err(unframed)?;
            fields.insert("_id".to_owned(), value::Value::String(id.to_owned()));
            fields.insert(
                "_creationTime".to_owned(),
                value::Value::Float64(creation_time),
            );
            Ok(value::Value::Object(fields))
        })
        .collect()
}

/// A `doc_write`: the document plus its extracted column values. Mirrors the TS `DocWrite`.
///
/// `data` is the binary value encoding of an object ([`value::Value::encode`]) without the
/// `_id`/`_creationTime` keys, which the store keeps in the row's key.
#[derive(Debug, Clone)]
pub struct DocWrite {
    pub table: String,
    pub id: String,
    pub data: Vec<u8>,
    pub cols: Vec<(String, ColValue)>,
    pub creation_time: f64,
}

impl<'de> Deserialize<'de> for DocWrite {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            table: String,
            id: String,
            data: String,
            cols: Vec<WireColumn>,
            creation_time: f64,
        }

        #[derive(Deserialize)]
        struct WireColumn {
            name: String,
            #[serde(flatten)]
            value: ColValue,
        }

        let wire = Wire::deserialize(deserializer)?;
        Ok(DocWrite {
            table: wire.table,
            id: wire.id,
            data: crate::json::parse_pending(&wire.data)
                .map_err(|error| de::Error::custom(format!("invalid document data: {error}")))?
                .encode(),
            cols: wire
                .cols
                .into_iter()
                .map(|column| (column.name, column.value))
                .collect(),
            creation_time: wire.creation_time,
        })
    }
}

/// A document write as the payload spells it. `pendingCommitTs` is not a member of the domain
/// type: [`WriteBatch`] records the ordinals it marks, so the flag lives no longer than the
/// payload does.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireDocWrite {
    #[serde(flatten)]
    write: DocWrite,
    pending_commit_ts: Option<bool>,
}

/// A delete by id. Mirrors the TS `DeleteIn`.
#[derive(Debug, Clone, Deserialize)]
pub struct DeleteIn {
    pub table: String,
    pub id: String,
}

/// A batch of `doc_writes` and deletes applied in one transaction. Mirrors the TS `WriteBatch`.
#[derive(Debug, Clone, Default)]
pub struct WriteBatch {
    pub doc_writes: Vec<DocWrite>,
    pub deletes: Vec<DeleteIn>,
    pub local_field_writes: Vec<LocalFieldWrite>,
    pub local_field_deletes: Vec<LocalFieldDelete>,
    pub merge_ops: Vec<MergeOp>,
    pub merge_restores: Vec<MergeRestore>,
    pub fresh_ids: Vec<RowKey>,
    pub data_only_ids: Vec<RowKey>,
    pub id_mappings: Vec<IdMapping>,
    pub schedules: Vec<super::ScheduledJob>,
    /// Payload ordinals whose encoded document/column values require commit timestamp resolution.
    pub commit_ts_doc_writes: Vec<usize>,
    /// Payload ordinals whose encoded local-field values require commit timestamp resolution.
    pub commit_ts_local_field_writes: Vec<usize>,
}

impl<'de> Deserialize<'de> for WriteBatch {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            doc_writes: Vec<WireDocWrite>,
            deletes: Vec<DeleteIn>,
            #[serde(default)]
            local_field_writes: Vec<WireLocalFieldWrite>,
            #[serde(default)]
            local_field_deletes: Vec<LocalFieldDelete>,
            #[serde(default)]
            merge_ops: Vec<MergeOp>,
            #[serde(default)]
            merge_restores: Vec<MergeRestore>,
            #[serde(default)]
            fresh_ids: Vec<RowKey>,
            #[serde(default)]
            data_only_ids: Vec<RowKey>,
            #[serde(default)]
            id_mappings: Vec<IdMapping>,
            #[serde(default)]
            schedules: Vec<super::ScheduledJob>,
        }

        let wire = Wire::deserialize(deserializer)?;
        Ok(WriteBatch {
            commit_ts_doc_writes: commit_ts_ordinals(
                wire.doc_writes.iter().map(|write| write.pending_commit_ts),
            ),
            commit_ts_local_field_writes: commit_ts_ordinals(
                wire.local_field_writes
                    .iter()
                    .map(|write| write.pending_commit_ts),
            ),
            doc_writes: wire
                .doc_writes
                .into_iter()
                .map(|write| write.write)
                .collect(),
            deletes: wire.deletes,
            local_field_writes: wire
                .local_field_writes
                .into_iter()
                .map(|write| write.write)
                .collect(),
            local_field_deletes: wire.local_field_deletes,
            merge_ops: wire.merge_ops,
            merge_restores: wire.merge_restores,
            fresh_ids: wire.fresh_ids,
            data_only_ids: wire.data_only_ids,
            id_mappings: wire.id_mappings,
            schedules: wire.schedules,
        })
    }
}

impl WriteBatch {
    /// The tables this batch touches, each once, in first-touch order.
    pub(crate) fn tables(&self) -> Vec<String> {
        if self.local_field_writes.is_empty()
            && self.local_field_deletes.is_empty()
            && self.deletes.is_empty()
            && self.doc_writes.len() == 1
        {
            return vec![self.doc_writes[0].table.clone()];
        }
        if self.local_field_writes.is_empty()
            && self.local_field_deletes.is_empty()
            && self.doc_writes.is_empty()
            && self.deletes.len() == 1
        {
            return vec![self.deletes[0].table.clone()];
        }
        let mut seen = FxHashSet::default();
        let mut tables = Vec::new();
        for table in self
            .doc_writes
            .iter()
            .map(|doc_write| &doc_write.table)
            .chain(self.deletes.iter().map(|delete| &delete.table))
            .chain(self.local_field_writes.iter().map(|write| &write.table))
            .chain(self.local_field_deletes.iter().map(|delete| &delete.table))
        {
            if seen.insert(table.as_str()) {
                tables.push(table.clone());
            }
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

impl DocWrite {
    /// The document as a page reader would materialize it.
    pub(crate) fn row(&self) -> Result<String, StorageError> {
        let value::Value::Object(mut fields) =
            value::Value::decode(&self.data).map_err(|refusal| StorageError::Decode {
                expected: "document data",
                index: refusal.at,
                got: refusal.expected.to_owned(),
            })?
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
        Ok(crate::json::text(&value::Value::Object(fields)))
    }

    /// A server projection row as a local document write, keeping its creation time when the
    /// projection carries one.
    pub(crate) fn decode(
        table: &TableDef,
        local_id: &str,
        row: &str,
        now_ms: i64,
    ) -> Result<Self, StorageError> {
        let value: serde_json::Value =
            serde_json::from_str(row).map_err(|e| StorageError::Decode {
                expected: "remote projection json",
                index: 0,
                got: e.to_string(),
            })?;
        let serde_json::Value::Object(mut object) = value else {
            return Err(StorageError::Decode {
                expected: "remote projection object",
                index: 0,
                got: row.chars().take(16).collect(),
            });
        };
        let creation_time = object
            .remove("_creationTime")
            .and_then(|value| value.as_f64())
            .unwrap_or(crate::clock::float(now_ms));
        object.remove("_id");
        let cols = crate::field::extract_cols(table, &object)?;
        let data = crate::json::decode(serde_json::Value::Object(object))?.encode();
        Ok(Self {
            cols,
            creation_time,
            data,
            id: local_id.to_owned(),
            table: table.name.clone(),
        })
    }
}

/// The payload ordinals whose values a commit must resolve a timestamp for. `crates/node` derives
/// the same two vectors out of its napi objects in `to_write_batch`.
fn commit_ts_ordinals(flags: impl Iterator<Item = Option<bool>>) -> Vec<usize> {
    flags
        .enumerate()
        .filter_map(|(ordinal, flag)| (flag == Some(true)).then_some(ordinal))
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct LocalFieldWrite {
    pub table: String,
    pub id: String,
    pub field: String,
    pub value: serde_json::Value,
}

impl<'de> Deserialize<'de> for LocalFieldWrite {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            table: String,
            id: String,
            field: String,
            value_json: String,
        }

        let wire = Wire::deserialize(deserializer)?;
        Ok(LocalFieldWrite {
            table: wire.table,
            id: wire.id,
            field: wire.field,
            value: serde_json::from_str(&wire.value_json).map_err(|error| {
                de::Error::custom(format!("invalid device field JSON: {error}"))
            })?,
        })
    }
}

/// A device field write as the payload spells it; `pendingCommitTs` is resolved the same way
/// [`WireDocWrite`] resolves it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireLocalFieldWrite {
    #[serde(flatten)]
    write: LocalFieldWrite,
    pending_commit_ts: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct LocalFieldDelete {
    pub table: String,
    pub id: String,
    pub field: String,
}

#[derive(Debug, Clone)]
pub struct MergeRestore {
    pub row: RowKey,
    pub field: String,
    pub kind: MergeFieldKind,
    pub clear: bool,
    pub bytes: Option<Vec<u8>>,
    pub hash: Option<String>,
}

impl MergeRestore {
    #[must_use]
    pub(crate) fn at(&self) -> crate::store::FieldAt<'_> {
        crate::store::FieldAt::new(&self.row.table, &self.row.document_id, &self.field)
    }
}

impl<'de> Deserialize<'de> for MergeRestore {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        // Stricter than every sibling shape here, and kept that way rather than resolved: the
        // bridge has always refused an unrecognized member on a restore where `crates/node`
        // ignores one, so `crates/fixtures/write.json` records the divergence instead.
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Wire {
            table: String,
            id: String,
            field: String,
            kind: MergeFieldKind,
            #[serde(default)]
            clear: bool,
            bytes: Option<Vec<u8>>,
            hash: Option<String>,
        }

        let wire = Wire::deserialize(deserializer)?;
        if wire.clear && (wire.bytes.is_some() || wire.hash.is_some()) {
            return Err(de::Error::custom(
                "cleared merge restore cannot include checkpoint bytes",
            ));
        }
        if !wire.clear && (wire.bytes.is_none() || wire.hash.is_none()) {
            return Err(de::Error::custom(
                "merge restore requires checkpoint bytes and hash",
            ));
        }
        Ok(MergeRestore {
            row: RowKey {
                table: wire.table,
                document_id: wire.id,
            },
            field: wire.field,
            kind: wire.kind,
            clear: wire.clear,
            bytes: wire.bytes,
            hash: wire.hash,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MergeOp {
    pub row: RowKey,
    pub field: String,
    pub seed: Option<serde_json::Value>,
    pub operation: MergeOperation,
}

impl<'de> Deserialize<'de> for MergeOp {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            #[serde(flatten)]
            row: RowKey,
            field: String,
            seed_json: Option<String>,
            kind: String,
            update: Option<Vec<u8>>,
            plan: Option<String>,
            group: Option<Vec<u8>>,
        }

        fn required<T, E: de::Error>(value: Option<T>, missing: &str) -> Result<T, E> {
            value.ok_or_else(|| E::custom(missing))
        }

        let wire = Wire::deserialize(deserializer)?;
        let operation = match wire.kind.as_str() {
            "field.merge" => MergeOperation::FieldMerge {
                update: required(wire.update, "field.merge missing update")?,
            },
            "field.plan" => MergeOperation::Plan {
                plan: required(wire.plan, "field.plan missing plan")?,
                group: wire.group,
            },
            other => {
                return Err(de::Error::custom(format!("invalid merge op kind {other}")));
            }
        };
        Ok(MergeOp {
            row: wire.row,
            field: wire.field,
            seed: wire
                .seed_json
                .map(|seed| serde_json::from_str(&seed))
                .transpose()
                .map_err(de::Error::custom)?,
            operation,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MergeOperation {
    /// An update authored elsewhere, admitted as it stands.
    FieldMerge { update: Vec<u8> },
    /// The edits a mutation made to the field, as a plan the commit authors into one group under
    /// the field's writer: the group `group` names, when the mutation named its identities.
    Plan {
        plan: String,
        group: Option<Vec<u8>>,
    },
}

/// One row-level change produced by a committed batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowChange {
    pub op: RowChangeOp,
    pub table: String,
    pub id: String,
    /// Materialized document JSON for `doc_writes`; absent for deletes.
    pub row: Option<String>,
}

/// Row change operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowChangeOp {
    Write,
    Delete,
}

impl RowChangeOp {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Write => "write",
            Self::Delete => "delete",
        }
    }

    #[must_use]
    pub(crate) fn decode(value: &str) -> Option<Self> {
        match value {
            "write" => Some(Self::Write),
            "delete" => Some(Self::Delete),
            _ => None,
        }
    }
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

impl<'de> Deserialize<'de> for IdMapping {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            table: String,
            local_id: String,
            convex_id: Option<String>,
            state: String,
            created_time: i64,
            updated_time: i64,
        }

        let wire = Wire::deserialize(deserializer)?;
        let mapping = IdMappingContent::decode(&wire.state, wire.convex_id)
            .ok_or_else(|| de::Error::custom(format!("invalid id mapping state {}", wire.state)))?;
        Ok(IdMapping {
            table: wire.table,
            local_id: wire.local_id,
            mapping,
            created_time: wire.created_time,
            updated_time: wire.updated_time,
        })
    }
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
}

impl IdMapping {
    #[must_use]
    pub fn convex_id(&self) -> Option<&str> {
        self.mapping.convex_id()
    }
}

/// Row identity for one projected Doc document.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
pub struct RowKey {
    pub table: String,
    #[serde(rename = "id")]
    pub document_id: String,
}

/// Internal dirty-head diagnostic row exposed to devtools and benchmarks.
#[derive(Debug, Clone, PartialEq)]
pub struct DirtyHeadDebug {
    pub row: RowKey,
    pub op: RowChangeOp,
    pub first_commit_seq: i64,
    pub updated_commit_seq: i64,
    pub created_time: i64,
    pub updated_time: i64,
    pub server_document_id: Option<String>,
    pub base_projection_hash: Option<String>,
    pub base_root_id: Option<String>,
    pub base_node_id: Option<String>,
    pub logical_clock: f64,
}

/// A per-column bound for a scan/count. Mirrors the TS `Bound` union.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "kind")]
pub enum Bound {
    #[serde(rename = "eq")]
    Eq {
        #[serde(default = "null_value")]
        value: ColValue,
    },
    #[serde(rename = "range", rename_all = "camelCase")]
    Range {
        lower: Option<ColValue>,
        #[serde(default, deserialize_with = "decode_flag")]
        lower_inclusive: bool,
        upper: Option<ColValue>,
        #[serde(default, deserialize_with = "decode_flag")]
        upper_inclusive: bool,
    },
}

/// An optional wire boolean. A JavaScript optional reaches the payload as an omitted member or as
/// `null` depending on how it was encoded, and both mean `false` to the store.
fn decode_flag<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: Deserializer<'de>,
{
    Ok(Option::<bool>::deserialize(deserializer)?.unwrap_or(false))
}

/// Scan ordering. Mirrors the TS `"asc" | "desc"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum Order {
    #[default]
    #[serde(rename = "asc")]
    Asc,
    #[serde(rename = "desc")]
    Desc,
}

/// A paged scan request. Mirrors the TS `ReadSpec`.
///
/// Scans are total: every `(table, index, bounds, order)` compiles. Bounds a key range cannot
/// represent exactly are widened (worst case dropped), so a page may over-approximate — callers
/// re-check exact order/bounds on the decoded documents.
///
/// Pages resume through keyset cursors over the physical order columns
/// (`index columns…, creation_time_ms, id`). Cursors are stable under inserts and deletes outside
/// the visited prefix; a row whose key columns are patched mid-pagination may be seen twice or
/// skipped, matching Convex pagination semantics.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadSpec {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<Bound>>,
    pub order: Order,
    /// Max rows in this page, `1..=READ_CAP`. Defaults to `DEFAULT_READ_PAGE`.
    pub page_size: Option<usize>,
    /// Opaque continuation token from a prior page of the same
    /// (table, index, bounds-shape, order). Produced and parsed only by this crate.
    pub cursor: Option<String>,
    /// Alternative to `cursor`: resume strictly after this explicit key tuple, one value per
    /// physical order column (`index columns…, creation_time_ms, id`).
    pub resume_after_key: Option<Vec<ColValue>>,
    /// merge field paths the caller discloses. When present, a document read materialises only
    /// these fields; when absent every declared merge field is materialised. Undisclosed fields are
    /// still guarded out of results, so this only decides which values are computed.
    pub merge: Option<Vec<String>>,
}

/// A search read: the rows of `index` matching `query` and every filter, in relevance order,
/// strictly past `after`, at most `limit`, with a mutation's `staged` rows laid over the store's.
#[derive(Debug, Clone, Default)]
pub struct SearchSpec {
    pub table: String,
    pub index: String,
    pub query: String,
    /// Each equality filter's field, in order.
    pub filters: Vec<String>,
    /// An object holding the `n`th filter's value under `f<n>`, absent for a missing field.
    pub filter_values: Option<value::Value>,
    pub after: Option<SearchKey>,
    pub limit: usize,
    pub merge: Option<Vec<String>>,
    /// The mutation's staged rows of the table, and the ids it staged deletes of.
    pub staged: Vec<SearchRow>,
    pub deleted: Vec<String>,
}

/// A row a mutation staged, as a search reads it: its id, creation time and fields.
#[derive(Debug, Clone)]
pub struct SearchRow {
    pub id: String,
    pub creation_time: f64,
    pub fields: value::Value,
}

/// A result's place in relevance order: its score, then its creation time, then its id.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchKey {
    pub score: f64,
    pub creation_time: f64,
    pub id: String,
}

impl SearchSpec {
    /// Reads a search's `overlay` as the binding carries it — `{ filters, filterValues, after?,
    /// merge?, staged, deleted }`: the filter fields and their values, the cursor, the disclosed
    /// merge fields, and the mutation's staged rows (`{ id, creationTime, fields }`) and deleted
    /// ids; `None` for any other shape.
    #[must_use]
    #[inline(never)]
    pub fn overlaid(mut self, overlay: value::Value) -> Option<Self> {
        let value::Value::Object(mut overlay) = overlay else {
            return None;
        };
        let text = |value: Option<value::Value>| match value {
            Some(value::Value::String(text)) => Some(text),
            _ => None,
        };
        let number = |value: Option<value::Value>| match value {
            Some(value::Value::Float64(number)) => Some(number),
            _ => None,
        };
        if let Some(value::Value::Object(mut after)) = overlay.remove("after") {
            self.after = Some(SearchKey {
                score: number(after.remove("score"))?,
                creation_time: number(after.remove("creationTime"))?,
                id: text(after.remove("id"))?,
            });
        }
        let Some(value::Value::Array(rows)) = overlay.remove("staged") else {
            return None;
        };
        for row in rows {
            let value::Value::Object(mut row) = row else {
                return None;
            };
            self.staged.push(SearchRow {
                id: text(row.remove("id"))?,
                creation_time: number(row.remove("creationTime"))?,
                fields: row.remove("fields")?,
            });
        }
        let texts = |value: Option<value::Value>| match value {
            Some(value::Value::Array(items)) => {
                items.into_iter().map(|item| text(Some(item))).collect()
            }
            _ => None,
        };
        self.deleted = texts(overlay.remove("deleted"))?;
        self.filters = texts(overlay.remove("filters"))?;
        self.filter_values = overlay.remove("filterValues");
        if let Some(merge) = overlay.remove("merge") {
            self.merge = Some(texts(Some(merge))?);
        }
        Some(self)
    }
}

/// A search read's answer: the ranked ids and each one's score, the page of the stored rows among
/// them in that order (a staged row is the caller's own), and whether more ranked rows follow.
#[derive(Debug, Clone)]
pub struct SearchPage {
    pub page: Page,
    pub ids: Vec<String>,
    pub scores: Vec<f64>,
    /// Whether ranked rows follow this page.
    pub more: bool,
    /// Whether rows past the ranked cap match too.
    pub capped: bool,
}

/// A count request. Mirrors the TS `CountSpec`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CountSpec {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<Bound>>,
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

impl TableDef {
    fn decode_layout(&self) -> Result<(), StorageError> {
        let mut columns = FxHashSet::default();
        for column in &self.columns {
            Ident::decode(&column.name)?;
            if crate::store::cursor::RESERVED.contains(&column.name.as_str()) {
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
            if field.paged && (field.kind != MergeFieldKind::Doc || field.optional) {
                return Err(StorageError::Unsatisfiable(format!(
                    "paged merge field {}.{} must be a required document",
                    self.name, field.field
                )));
            }
        }
        let mut local_fields = FxHashSet::default();
        for field in &self.local_fields {
            if self.placement != TablePlacement::Replicated
                || field.field.is_empty()
                || !local_fields.insert(field.field.as_str())
                || merge_fields.contains(field.field.as_str())
            {
                return Err(StorageError::Unsatisfiable(format!(
                    "invalid, duplicate, or conflicting device field definition {}.{}",
                    self.name, field.field
                )));
            }
        }
        if self.placement == TablePlacement::Device
            && (!self.merge_fields.is_empty() || !self.local_fields.is_empty())
        {
            return Err(StorageError::Unsatisfiable(format!(
                "device table {} cannot declare replicated merge or overlay fields",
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

    /// Refuses replicated document data that carries one of this table's device-only fields.
    pub(crate) fn replicated_data<'a>(&self, data: &'a str) -> Result<&'a str, StorageError> {
        if self.placement != TablePlacement::Replicated || self.local_fields.is_empty() {
            return Ok(data);
        }
        let object = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data)
            .map_err(|error| StorageError::Decode {
                expected: "replicated document JSON object",
                index: 0,
                got: error.to_string(),
            })?;
        if let Some(field) = self
            .local_fields
            .iter()
            .find(|field| object.contains_key(&field.field))
        {
            return Err(StorageError::Unsatisfiable(format!(
                "replicated document write contains device-only field {}.{}",
                self.name, field.field
            )));
        }
        Ok(data)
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

/// A local document id the store minted for a projected server row: the table, then 32 hex
/// characters of the server id's digest.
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
        let suffix = document_id
            .strip_prefix(table)
            .and_then(|rest| rest.strip_prefix('|'))?;
        (suffix.len() == 32
            && suffix
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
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

/// Where a manifest sweep resumes: the last field it examined, in `(table, row, field)` order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeManifestCursor {
    pub table: String,
    pub row_id: String,
    pub field: String,
}

/// One bounded slice of reclaiming deleted rows' fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeManifestClear {
    /// Fields whose epoch this slice ended and whose manifest it dropped.
    pub cleared: usize,
    /// The cursor the next slice resumes from; `None` when the sweep is done.
    pub next: Option<MergeManifestCursor>,
    pub is_done: bool,
}
