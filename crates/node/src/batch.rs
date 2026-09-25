//! Reads and writes as JavaScript hands them over, and a commit as it comes back.

use base64::Engine as _;
use napi::bindgen_prelude::Uint8Array;
use napi_derive::napi;
use storage::{
    Bound, ColValue, CommitOptions, CommitResult, CountSpec, DeleteIn, DocWrite, LocalFieldDelete,
    LocalFieldWrite, MergeFieldKind, MergeOp, MergeOperation, MergeRestore, MergeWireOp, ReadSpec,
    RowChange, RowKey, WriteBatch,
};

use crate::id::JsIdMapping;
use crate::remote::integral_ms;
use crate::schedule::JsScheduledJob;
use crate::schema::parse_order;

/// An extracted column value, tagged by which field is set. At most one of
/// `text`/`real`/`int`/`bool`/`commitTs` may be present; `undef = true` means the field was absent
/// (Convex `undefined`); all absent means SQL `null`.
#[napi(object)]
pub struct JsColValue {
    pub name: String,
    pub text: Option<String>,
    pub real: Option<f64>,
    pub int: Option<String>,
    pub r#bool: Option<bool>,
    pub undef: Option<bool>,
    pub commit_ts: Option<bool>,
}

/// A tagged scalar value for bounds and cursor keys. At most one of `text`/`real`/`int`/`bool`
/// /`commitTs` may be present; `undef = true` means Convex `undefined`; all absent means `null`.
#[napi(object)]
pub struct JsScalar {
    pub text: Option<String>,
    pub real: Option<f64>,
    pub int: Option<String>,
    pub r#bool: Option<bool>,
    pub undef: Option<bool>,
    pub commit_ts: Option<bool>,
}

#[napi(object)]
pub struct JsBound {
    pub kind: String,
    pub value: Option<JsScalar>,
    pub lower: Option<JsScalar>,
    pub lower_inclusive: Option<bool>,
    pub upper: Option<JsScalar>,
    pub upper_inclusive: Option<bool>,
}

#[napi(object)]
pub struct JsReadSpec {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<JsBound>>,
    pub order: String,
    /// Max rows in this page, `1..=READ_CAP`. Defaults to `DEFAULT_READ_PAGE`.
    pub page_size: Option<u32>,
    /// Opaque continuation token from a prior page of the same plan shape.
    pub cursor: Option<String>,
    /// Alternative to `cursor`: resume strictly after this explicit key tuple, one value per
    /// physical order column (`index columns…, creationTimeMs, id`).
    pub resume_after_key: Option<Vec<JsScalar>>,
    /// merge field paths the caller discloses; absent materialises every declared field.
    pub merge: Option<Vec<String>>,
}

#[napi(object)]
pub struct JsCountSpec {
    pub table: String,
    pub index: Option<String>,
    pub bounds: Option<Vec<JsBound>>,
}

#[napi(object)]
pub struct JsDocWrite {
    pub table: String,
    pub id: String,
    pub data: String,
    pub cols: Vec<JsColValue>,
    pub creation_time: f64,
    pub pending_commit_ts: Option<bool>,
}

#[napi(object)]
pub struct JsDelete {
    pub table: String,
    pub id: String,
}

#[napi(object)]
pub struct JsWriteBatch {
    pub doc_writes: Vec<JsDocWrite>,
    pub deletes: Vec<JsDelete>,
    pub local_field_writes: Option<Vec<JsLocalFieldWrite>>,
    pub local_field_deletes: Option<Vec<JsLocalFieldDelete>>,
    pub merge_ops: Option<Vec<JsMergeOp>>,
    pub merge_restores: Option<Vec<JsMergeRestore>>,
    pub fresh_ids: Option<Vec<JsDelete>>,
    pub data_only_ids: Option<Vec<JsDelete>>,
    pub id_mappings: Option<Vec<JsIdMapping>>,
    pub schedules: Option<Vec<JsScheduledJob>>,
}

#[napi(object)]
pub struct JsLocalFieldWrite {
    pub table: String,
    pub id: String,
    pub field: String,
    pub value_json: String,
    pub pending_commit_ts: Option<bool>,
}

#[napi(object)]
pub struct JsLocalFieldDelete {
    pub table: String,
    pub id: String,
    pub field: String,
}

#[napi(object)]
pub struct JsMergeRestore {
    pub table: String,
    pub id: String,
    pub field: String,
    pub kind: String,
    pub clear: Option<bool>,
    pub bytes: Option<Uint8Array>,
    pub hash: Option<String>,
}

#[napi(object)]
pub struct JsMergeOp {
    pub table: String,
    pub id: String,
    pub field: String,
    pub seed_json: Option<String>,
    pub kind: String,
    pub delta: Option<f64>,
    pub update: Option<Uint8Array>,
    pub value_json: Option<String>,
    pub index: Option<i64>,
    pub delete: Option<i64>,
    pub insert: Option<String>,
}

#[napi(object)]
pub struct JsCommitOptions {
    pub commit_ts: Option<bool>,
    pub source: Option<String>,
    pub mutation_id: Option<String>,
    pub mutation_name: Option<String>,
    pub mutation_args: Option<String>,
    pub mutation_result: Option<String>,
    pub mutation_result_commit_ts: Option<bool>,
    pub push_envelope_json: Option<String>,
    pub push_envelope_now_ms: Option<f64>,
    pub push_after_images_commit_ts: Option<bool>,
    pub mutation_is_fresh: Option<bool>,
    pub include_changes: Option<bool>,
}

#[napi(object)]
pub struct JsCommitResult {
    pub changed_tables: Vec<String>,
    pub changes: Vec<JsRowChange>,
    pub commit_seq: i64,
    /// The store asks the host to run `walWrite` as its next store job.
    pub wal_checkpoint_due: bool,
    /// Decimal signed int64 allocated atomically for a commit that used `db.vars.commitTs`.
    pub commit_ts: Option<String>,
    /// merge-field edits this commit produced (§1/§8-A). `update` is base64 Doc bytes; the client
    /// carries them on the one push (`mergeOps`) — a pure-merge commit forms a `fn:""` push call.
    pub merge_ops: Vec<JsMergeWireOp>,
}

#[napi(object)]
pub struct JsMergeWireOp {
    pub effect_id: String,
    pub actor_id: String,
    pub table: String,
    pub row_id: String,
    pub field: String,
    pub kind: String,
    pub paged: bool,
    pub payload: String,
    pub hash: String,
    pub intent_json: String,
}

#[napi(object)]
pub struct JsRowChange {
    pub op: String,
    pub table: String,
    pub id: String,
    pub row: Option<String>,
}

impl JsReadSpec {
    pub(crate) fn decode(self) -> napi::Result<ReadSpec> {
        Ok(ReadSpec {
            table: self.table,
            index: self.index,
            bounds: self.bounds.map(bounds).transpose()?,
            order: parse_order(&self.order)?,
            page_size: self.page_size.map(platform_size).transpose()?,
            cursor: self.cursor,
            resume_after_key: self
                .resume_after_key
                .map(|values| values.into_iter().map(JsScalar::decode).collect())
                .transpose()?,
            merge: self.merge,
        })
    }
}

impl JsCountSpec {
    pub(crate) fn decode(self) -> napi::Result<CountSpec> {
        Ok(CountSpec {
            table: self.table,
            index: self.index,
            bounds: self.bounds.map(bounds).transpose()?,
        })
    }
}

fn bounds(bounds: Vec<JsBound>) -> napi::Result<Vec<Bound>> {
    bounds.into_iter().map(JsBound::decode).collect()
}

impl JsBound {
    pub(crate) fn decode(self) -> napi::Result<Bound> {
        match self.kind.as_str() {
            "eq" => Ok(Bound::Eq {
                value: self
                    .value
                    .map(JsScalar::decode)
                    .transpose()?
                    .unwrap_or(ColValue::Null),
            }),
            "range" => Ok(Bound::Range {
                lower: self.lower.map(JsScalar::decode).transpose()?,
                lower_inclusive: self.lower_inclusive.unwrap_or(false),
                upper: self.upper.map(JsScalar::decode).transpose()?,
                upper_inclusive: self.upper_inclusive.unwrap_or(false),
            }),
            other => Err(napi::Error::from_reason(format!(
                "invalid bound kind: {other}"
            ))),
        }
    }
}

impl JsWriteBatch {
    pub(crate) fn decode(self) -> napi::Result<WriteBatch> {
        let JsWriteBatch {
            merge_ops,
            merge_restores,
            data_only_ids,
            deletes,
            local_field_writes,
            local_field_deletes,
            fresh_ids,
            id_mappings,
            schedules,
            doc_writes,
        } = self;

        let commit_ts_doc_writes = doc_writes
            .iter()
            .enumerate()
            .filter_map(|(index, write)| (write.pending_commit_ts == Some(true)).then_some(index))
            .collect();
        let local_field_writes = local_field_writes.unwrap_or_default();
        let commit_ts_local_field_writes = local_field_writes
            .iter()
            .enumerate()
            .filter_map(|(index, write)| (write.pending_commit_ts == Some(true)).then_some(index))
            .collect();

        Ok(WriteBatch {
            doc_writes: doc_writes
                .into_iter()
                .map(JsDocWrite::decode)
                .collect::<napi::Result<Vec<_>>>()?,
            deletes: deletes
                .into_iter()
                .map(|delete| DeleteIn {
                    id: delete.id,
                    table: delete.table,
                })
                .collect(),
            local_field_writes: local_field_writes
                .into_iter()
                .map(|write| {
                    Ok(LocalFieldWrite {
                        table: write.table,
                        id: write.id,
                        field: write.field,
                        value: serde_json::from_str(&write.value_json).map_err(|error| {
                            napi::Error::from_reason(format!("invalid device field JSON: {error}"))
                        })?,
                    })
                })
                .collect::<napi::Result<Vec<_>>>()?,
            local_field_deletes: local_field_deletes
                .unwrap_or_default()
                .into_iter()
                .map(|delete| LocalFieldDelete {
                    table: delete.table,
                    id: delete.id,
                    field: delete.field,
                })
                .collect(),
            merge_ops: merge_ops
                .unwrap_or_default()
                .into_iter()
                .map(JsMergeOp::decode)
                .collect::<napi::Result<Vec<_>>>()?,
            merge_restores: merge_restores
                .unwrap_or_default()
                .into_iter()
                .map(JsMergeRestore::decode)
                .collect::<napi::Result<Vec<_>>>()?,
            fresh_ids: fresh_ids
                .unwrap_or_default()
                .into_iter()
                .map(|fresh| storage::RowKey {
                    table: fresh.table,
                    document_id: fresh.id,
                })
                .collect(),
            data_only_ids: data_only_ids
                .unwrap_or_default()
                .into_iter()
                .map(|row| storage::RowKey {
                    table: row.table,
                    document_id: row.id,
                })
                .collect(),
            id_mappings: id_mappings
                .unwrap_or_default()
                .into_iter()
                .map(JsIdMapping::decode)
                .collect::<napi::Result<Vec<_>>>()?,
            schedules: schedules
                .unwrap_or_default()
                .into_iter()
                .map(JsScheduledJob::decode)
                .collect::<napi::Result<Vec<_>>>()?,
            commit_ts_doc_writes,
            commit_ts_local_field_writes,
        })
    }
}

impl JsMergeOp {
    pub(crate) fn decode(self) -> napi::Result<MergeOp> {
        let operation = match self.kind.as_str() {
            "count.add" => MergeOperation::CountAdd {
                delta: self
                    .delta
                    .ok_or_else(|| napi::Error::from_reason("count.add merge op missing delta"))?,
            },
            "field.merge" => MergeOperation::FieldMerge {
                update: self
                    .update
                    .ok_or_else(|| napi::Error::from_reason("field.merge merge op missing update"))?
                    .to_vec(),
            },
            "set.add" => MergeOperation::SetAdd {
                value_json: self.value_json.ok_or_else(|| {
                    napi::Error::from_reason("set.add merge op missing valueJson")
                })?,
            },
            "set.delete" => MergeOperation::SetDelete {
                value_json: self.value_json.ok_or_else(|| {
                    napi::Error::from_reason("set.delete merge op missing valueJson")
                })?,
            },
            "text.splice" => MergeOperation::TextSplice {
                index: self.index.ok_or_else(|| {
                    napi::Error::from_reason("text.splice merge op missing index")
                })?,
                delete: self.delete.ok_or_else(|| {
                    napi::Error::from_reason("text.splice merge op missing delete")
                })?,
                insert: self.insert.ok_or_else(|| {
                    napi::Error::from_reason("text.splice merge op missing insert")
                })?,
            },
            other => {
                return Err(napi::Error::from_reason(format!(
                    "invalid merge op kind: {other}"
                )));
            }
        };
        Ok(MergeOp {
            field: self.field,
            seed: self
                .seed_json
                .map(|seed| serde_json::from_str(&seed))
                .transpose()
                .map_err(|error| {
                    napi::Error::from_reason(format!("invalid merge seed JSON: {error}"))
                })?,
            operation,
            row: RowKey {
                document_id: self.id,
                table: self.table,
            },
        })
    }
}

impl JsMergeRestore {
    pub(crate) fn decode(self) -> napi::Result<MergeRestore> {
        let kind = MergeFieldKind::decode(&self.kind).ok_or_else(|| {
            napi::Error::from_reason(format!("invalid merge restore kind: {}", self.kind))
        })?;
        let clear = self.clear.unwrap_or(false);
        if clear && (self.bytes.is_some() || self.hash.is_some()) {
            return Err(napi::Error::from_reason(
                "cleared merge restore cannot include checkpoint bytes",
            ));
        }
        if !clear && (self.bytes.is_none() || self.hash.is_none()) {
            return Err(napi::Error::from_reason(
                "merge restore requires checkpoint bytes and hash",
            ));
        }
        Ok(MergeRestore {
            row: RowKey {
                table: self.table,
                document_id: self.id,
            },
            field: self.field,
            kind,
            clear,
            bytes: self.bytes.map(|bytes| bytes.to_vec()),
            hash: self.hash,
            recovery: false,
        })
    }
}

impl JsCommitOptions {
    pub(crate) fn decode(options: Option<JsCommitOptions>) -> napi::Result<CommitOptions> {
        match options {
            Some(options) => {
                let commit_ts = options.commit_ts.unwrap_or(false);
                let mutation_result_commit_ts = options.mutation_result_commit_ts.unwrap_or(false);
                let push_after_images_commit_ts =
                    options.push_after_images_commit_ts.unwrap_or(false);
                let mut decoded = commit_options(
                    options.source.as_deref(),
                    options.mutation_id,
                    options.mutation_name,
                    options.mutation_args,
                    options.mutation_result,
                    options.push_envelope_json,
                    options.push_envelope_now_ms.map(integral_ms).transpose()?,
                    options.mutation_is_fresh,
                    options.include_changes,
                )?;
                decoded.commit_ts = commit_ts;
                decoded.mutation_result_commit_ts = mutation_result_commit_ts;
                if let Some(push) = &mut decoded.push {
                    push.after_images_commit_ts = push_after_images_commit_ts;
                }
                Ok(decoded)
            }
            None => Ok(CommitOptions::default()),
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "one argument per field of the flat record the caller passes"
)]
pub(crate) fn commit_options(
    source: Option<&str>,
    mutation_id: Option<String>,
    mutation_name: Option<String>,
    mutation_args: Option<String>,
    mutation_result: Option<String>,
    push_json: Option<String>,
    push_now_ms: Option<i64>,
    mutation_is_fresh: Option<bool>,
    include_changes: Option<bool>,
) -> napi::Result<CommitOptions> {
    CommitOptions::decode(
        source,
        mutation_id,
        mutation_name,
        mutation_args,
        mutation_result,
        push_json,
        push_now_ms,
        mutation_is_fresh.unwrap_or(false),
        include_changes.unwrap_or(true),
    )
    .ok_or_else(|| napi::Error::from_reason("invalid exact commit metadata"))
}

impl JsCommitOptions {
    pub(crate) fn include_changes(options: Option<&Self>) -> bool {
        options
            .and_then(|options| options.include_changes)
            .unwrap_or(true)
    }
}

impl JsDocWrite {
    pub(crate) fn decode(self) -> napi::Result<DocWrite> {
        Ok(DocWrite {
            table: self.table,
            id: self.id,
            data: self.data,
            cols: self
                .cols
                .into_iter()
                .map(JsColValue::decode)
                .collect::<napi::Result<Vec<_>>>()?,
            creation_time: self.creation_time,
        })
    }
}

impl JsColValue {
    pub(crate) fn decode(self) -> napi::Result<(String, ColValue)> {
        let name = self.name;
        let value = JsScalar::decode(JsScalar {
            text: self.text,
            real: self.real,
            int: self.int,
            r#bool: self.r#bool,
            undef: self.undef,
            commit_ts: self.commit_ts,
        })
        .map_err(|e| napi::Error::from_reason(format!("column value {name}: {e}")))?;
        Ok((name, value))
    }
}

pub(crate) fn decode_encoded_col_keys(bytes: &Uint8Array) -> napi::Result<Vec<Vec<u8>>> {
    let bytes = bytes.to_vec();
    if bytes.len() < 4 {
        return Err(napi::Error::from_reason(
            "encoded column key payload missing count",
        ));
    }
    let mut cursor = 0usize;
    let count = platform_size(read_u32_le(
        &bytes,
        &mut cursor,
        "encoded column key count",
    )?)?;
    let mut cols = Vec::with_capacity(count);
    for index in 0..count {
        let len = platform_size(read_u32_le(
            &bytes,
            &mut cursor,
            "encoded column key length",
        )?)?;
        let end = cursor.checked_add(len).ok_or_else(|| {
            napi::Error::from_reason(format!("encoded column key {index} length overflow"))
        })?;
        let value = bytes.get(cursor..end).ok_or_else(|| {
            napi::Error::from_reason(format!("encoded column key {index} truncated"))
        })?;
        cols.push(value.to_vec());
        cursor = end;
    }
    if cursor != bytes.len() {
        return Err(napi::Error::from_reason(format!(
            "encoded column key payload has {} trailing bytes",
            bytes.len() - cursor
        )));
    }
    Ok(cols)
}

fn platform_size(value: u32) -> napi::Result<usize> {
    usize::try_from(value).map_err(|_| napi::Error::from_reason("size exceeds the platform word"))
}

fn read_u32_le(bytes: &[u8], cursor: &mut usize, label: &str) -> napi::Result<u32> {
    let end = cursor
        .checked_add(4)
        .ok_or_else(|| napi::Error::from_reason(format!("{label} overflow")))?;
    let chunk = bytes
        .get(*cursor..end)
        .ok_or_else(|| napi::Error::from_reason(format!("{label} truncated")))?;
    *cursor = end;
    Ok(u32::from_le_bytes(chunk.try_into().map_err(|_| {
        napi::Error::from_reason(format!("{label} truncated"))
    })?))
}

impl JsScalar {
    pub(crate) fn decode(self) -> napi::Result<ColValue> {
        let set = usize::from(self.text.is_some())
            + usize::from(self.real.is_some())
            + usize::from(self.int.is_some())
            + usize::from(self.r#bool.is_some())
            + usize::from(self.commit_ts.is_some());
        if set > 1 || (set == 1 && self.undef == Some(true)) {
            return Err(napi::Error::from_reason("multiple value tags set"));
        }
        if self.undef == Some(true) {
            return Ok(ColValue::Undefined);
        }
        let value = match (self.text, self.real, self.int, self.r#bool, self.commit_ts) {
            (Some(t), None, None, None, None) => ColValue::Text(t),
            (None, Some(r), None, None, None) => ColValue::Real(r),
            (None, None, Some(i), None, None) => ColValue::Integer(
                i.parse()
                    .map_err(|_| napi::Error::from_reason(format!("invalid i64 value: {i}")))?,
            ),
            (None, None, None, Some(b), None) => ColValue::Bool(b),
            (None, None, None, None, Some(true)) => ColValue::PendingCommitTs,
            (None, None, None, None, None) => ColValue::Null,
            (None, None, None, None, Some(false)) => {
                return Err(napi::Error::from_reason("commitTs marker must be true"));
            }
            _ => unreachable!("multiple JsColValue tags already rejected"),
        };
        Ok(value)
    }
}

impl JsCommitResult {
    pub(crate) fn encode(result: CommitResult, include_changes: bool) -> Self {
        JsCommitResult {
            changed_tables: result.changed_tables,
            changes: if include_changes {
                result
                    .changes
                    .into_iter()
                    .map(JsRowChange::encode)
                    .collect()
            } else {
                Vec::new()
            },
            commit_seq: result.commit_seq,
            wal_checkpoint_due: result.wal_checkpoint_due,
            commit_ts: result.commit_ts.map(|timestamp| timestamp.to_string()),
            merge_ops: result
                .merge_ops
                .into_iter()
                .map(JsMergeWireOp::encode)
                .collect(),
        }
    }
}

impl JsMergeWireOp {
    pub(crate) fn encode(op: MergeWireOp) -> Self {
        JsMergeWireOp {
            effect_id: op.effect_id,
            actor_id: op.actor_id,
            table: op.table,
            row_id: op.row_id,
            field: op.field,
            kind: op.kind.as_wire().to_owned(),
            paged: op.paged,
            payload: base64::engine::general_purpose::STANDARD.encode(&op.payload),
            hash: op.hash,
            intent_json: op.intent.to_string(),
        }
    }
}

impl JsRowChange {
    pub(crate) fn encode(change: RowChange) -> Self {
        JsRowChange {
            op: change.op.as_str().to_owned(),
            table: change.table,
            id: change.id,
            row: change.row,
        }
    }
}
