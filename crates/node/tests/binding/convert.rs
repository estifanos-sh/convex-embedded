use base64::Engine as _;
use napi::bindgen_prelude::Uint8Array;
use node::batch::{
    JsBound, JsColValue, JsCountSpec, JsDelete, JsDocWrite, JsLocalFieldDelete, JsLocalFieldWrite,
    JsMergeOp, JsMergeRestore, JsReadSpec, JsScalar, JsWriteBatch,
};
use node::id::JsIdMapping;
use node::schedule::JsScheduledJob;
use node::schema::{JsColumn, JsIndex, JsLocalField, JsMergeField, JsSchema, JsTable};

pub(crate) fn js_scalar(value: &serde_json::Value) -> JsScalar {
    JsScalar {
        text: optional_text(value, "text"),
        real: optional_real(value, "real"),
        int: optional_text(value, "int"),
        r#bool: optional_bool(value, "bool"),
        undef: optional_bool(value, "undef"),
        commit_ts: optional_bool(value, "commitTs"),
    }
}

fn js_bound(value: &serde_json::Value) -> JsBound {
    JsBound {
        kind: value
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .expect("bound declares a kind")
            .to_owned(),
        value: value.get("value").map(js_scalar),
        lower: value.get("lower").map(js_scalar),
        lower_inclusive: optional_bool(value, "lowerInclusive"),
        upper: value.get("upper").map(js_scalar),
        upper_inclusive: optional_bool(value, "upperInclusive"),
    }
}

fn js_bounds(value: &serde_json::Value) -> Option<Vec<JsBound>> {
    optional_list(value, "bounds").map(|bounds| bounds.iter().map(js_bound).collect::<Vec<_>>())
}

pub(crate) fn js_read_spec(value: &serde_json::Value) -> napi::Result<JsReadSpec> {
    Ok(JsReadSpec {
        table: text(value, "table")?,
        index: optional_text(value, "index"),
        bounds: js_bounds(value),
        order: text(value, "order")?,
        page_size: value
            .get("pageSize")
            .and_then(serde_json::Value::as_u64)
            .map(|size| u32::try_from(size).unwrap()),
        cursor: optional_text(value, "cursor"),
        resume_after_key: optional_list(value, "resumeAfterKey")
            .map(|values| values.iter().map(js_scalar).collect()),
        merge: optional_list(value, "merge").map(|values| {
            values
                .iter()
                .filter_map(|entry| entry.as_str().map(str::to_owned))
                .collect()
        }),
    })
}

pub(crate) fn js_count_spec(value: &serde_json::Value) -> napi::Result<JsCountSpec> {
    Ok(JsCountSpec {
        table: text(value, "table")?,
        index: optional_text(value, "index"),
        bounds: js_bounds(value),
    })
}

pub(crate) fn js_write_batch(value: &serde_json::Value) -> napi::Result<JsWriteBatch> {
    Ok(JsWriteBatch {
        doc_writes: map(list(value, "docWrites")?, js_doc_write)?,
        deletes: map(list(value, "deletes")?, js_delete)?,
        local_field_writes: optional_map(value, "localFieldWrites", js_local_field_write)?,
        local_field_deletes: optional_map(value, "localFieldDeletes", js_local_field_delete)?,
        merge_ops: optional_map(value, "mergeOps", js_merge_op)?,
        merge_restores: optional_map(value, "mergeRestores", js_merge_restore)?,
        fresh_ids: optional_map(value, "freshIds", js_delete)?,
        data_only_ids: optional_map(value, "dataOnlyIds", js_delete)?,
        id_mappings: optional_map(value, "idMappings", js_id_mapping)?,
        schedules: optional_map(value, "schedules", js_scheduled_job)?,
    })
}

fn js_doc_write(value: &serde_json::Value) -> napi::Result<JsDocWrite> {
    Ok(JsDocWrite {
        table: text(value, "table")?,
        id: text(value, "id")?,
        data: text(value, "data")?,
        cols: map(list(value, "cols")?, js_col_value)?,
        creation_time: real(value, "creationTime")?,
        pending_commit_ts: optional_bool(value, "pendingCommitTs"),
    })
}

fn js_col_value(value: &serde_json::Value) -> napi::Result<JsColValue> {
    Ok(JsColValue {
        name: text(value, "name")?,
        text: optional_text(value, "text"),
        real: optional_real(value, "real"),
        int: optional_text(value, "int"),
        r#bool: optional_bool(value, "bool"),
        undef: optional_bool(value, "undef"),
        commit_ts: optional_bool(value, "commitTs"),
    })
}

fn js_delete(value: &serde_json::Value) -> napi::Result<JsDelete> {
    Ok(JsDelete {
        table: text(value, "table")?,
        id: text(value, "id")?,
    })
}

fn js_local_field_write(value: &serde_json::Value) -> napi::Result<JsLocalFieldWrite> {
    Ok(JsLocalFieldWrite {
        table: text(value, "table")?,
        id: text(value, "id")?,
        field: text(value, "field")?,
        value_json: text(value, "valueJson")?,
        pending_commit_ts: optional_bool(value, "pendingCommitTs"),
    })
}

fn js_local_field_delete(value: &serde_json::Value) -> napi::Result<JsLocalFieldDelete> {
    Ok(JsLocalFieldDelete {
        table: text(value, "table")?,
        id: text(value, "id")?,
        field: text(value, "field")?,
    })
}

fn js_merge_op(value: &serde_json::Value) -> napi::Result<JsMergeOp> {
    Ok(JsMergeOp {
        table: text(value, "table")?,
        id: text(value, "id")?,
        field: text(value, "field")?,
        seed_json: optional_text(value, "seedJson"),
        kind: text(value, "kind")?,
        delta: optional_real(value, "delta"),
        update: optional_bytes(value, "update"),
        value_json: optional_text(value, "valueJson"),
        index: optional_integer(value, "index"),
        delete: optional_integer(value, "delete"),
        insert: optional_text(value, "insert"),
    })
}

fn js_merge_restore(value: &serde_json::Value) -> napi::Result<JsMergeRestore> {
    Ok(JsMergeRestore {
        table: text(value, "table")?,
        id: text(value, "id")?,
        field: text(value, "field")?,
        kind: text(value, "kind")?,
        clear: optional_bool(value, "clear"),
        bytes: optional_bytes(value, "bytes"),
        hash: optional_text(value, "hash"),
    })
}

fn js_id_mapping(value: &serde_json::Value) -> napi::Result<JsIdMapping> {
    Ok(JsIdMapping {
        table: text(value, "table")?,
        local_id: text(value, "localId")?,
        convex_id: optional_text(value, "convexId"),
        state: text(value, "state")?,
        created_time: integer(value, "createdTime")?,
        updated_time: integer(value, "updatedTime")?,
    })
}

fn js_scheduled_job(value: &serde_json::Value) -> napi::Result<JsScheduledJob> {
    Ok(JsScheduledJob {
        job_id: text(value, "jobId")?,
        kind: text(value, "kind")?,
        name: text(value, "name")?,
        args: text(value, "args")?,
        due_time: integer(value, "dueTime")?,
        state: text(value, "state")?,
        lease_until: optional_integer(value, "leaseUntil"),
        created_time: integer(value, "createdTime")?,
        updated_time: integer(value, "updatedTime")?,
    })
}

pub(crate) fn js_schema(value: &serde_json::Value) -> napi::Result<JsSchema> {
    Ok(JsSchema {
        hash: text(value, "hash")?,
        setup_hash: optional_text(value, "setupHash"),
        tables: map(list(value, "tables")?, js_table)?,
    })
}

fn js_table(value: &serde_json::Value) -> napi::Result<JsTable> {
    Ok(JsTable {
        name: text(value, "name")?,
        placement: text(value, "placement")?,
        columns: map(list(value, "columns")?, js_column)?,
        merge_fields: optional_list(value, "mergeFields")
            .map(|values| map(values, js_merge_field))
            .transpose()?,
        local_fields: optional_list(value, "localFields")
            .map(|values| map(values, js_local_field))
            .transpose()?,
        document: optional_json(value, "document"),
        indexes: map(list(value, "indexes")?, js_index)?,
    })
}

fn js_column(value: &serde_json::Value) -> napi::Result<JsColumn> {
    Ok(JsColumn {
        name: text(value, "name")?,
        field: optional_text(value, "field"),
    })
}

fn js_local_field(value: &serde_json::Value) -> napi::Result<JsLocalField> {
    Ok(JsLocalField {
        field: text(value, "field")?,
        validator: optional_json(value, "validator"),
    })
}

fn js_merge_field(value: &serde_json::Value) -> napi::Result<JsMergeField> {
    Ok(JsMergeField {
        field: text(value, "field")?,
        kind: text(value, "kind")?,
        optional: value.get("optional").and_then(serde_json::Value::as_bool),
        paged: value.get("paged").and_then(serde_json::Value::as_bool),
        projection: value.get("projection").cloned(),
        member: value.get("member").cloned(),
    })
}

fn js_index(value: &serde_json::Value) -> napi::Result<JsIndex> {
    Ok(JsIndex {
        name: text(value, "name")?,
        fields: list(value, "fields")?.iter().map(as_text).collect(),
        columns: optional_list(value, "columns").map(|values| values.iter().map(as_text).collect()),
    })
}

fn map<T>(
    values: &[serde_json::Value],
    build: fn(&serde_json::Value) -> napi::Result<T>,
) -> napi::Result<Vec<T>> {
    values.iter().map(build).collect()
}

fn as_text(value: &serde_json::Value) -> String {
    value.as_str().expect("string element").to_owned()
}

/// A required napi property. An absent one is the refusal `#[napi(object)]` generates rather
/// than a fixture-authoring mistake, so it is returned instead of panicking: it is the only
/// way the node side can record what it does with a payload that omits a required field.
fn text(value: &serde_json::Value, key: &str) -> napi::Result<String> {
    match value.get(key) {
        Some(found) => Ok(found.as_str().expect("string field").to_owned()),
        None => Err(napi::Error::from_reason(format!("Missing field `{key}`"))),
    }
}

fn optional_text(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// napi resolves an absent property and an explicit `null` alike to `None`.
fn optional_json(value: &serde_json::Value, key: &str) -> Option<serde_json::Value> {
    value.get(key).filter(|value| !value.is_null()).cloned()
}

fn list<'a>(value: &'a serde_json::Value, key: &str) -> napi::Result<&'a [serde_json::Value]> {
    match value.get(key) {
        Some(found) => Ok(found.as_array().expect("array field").as_slice()),
        None => Err(napi::Error::from_reason(format!("Missing field `{key}`"))),
    }
}

fn optional_list<'a>(value: &'a serde_json::Value, key: &str) -> Option<&'a [serde_json::Value]> {
    value
        .get(key)
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
}

fn optional_map<T>(
    value: &serde_json::Value,
    key: &str,
    build: fn(&serde_json::Value) -> napi::Result<T>,
) -> napi::Result<Option<Vec<T>>> {
    optional_list(value, key)
        .map(|values| map(values, build))
        .transpose()
}

fn optional_bool(value: &serde_json::Value, key: &str) -> Option<bool> {
    value.get(key).and_then(serde_json::Value::as_bool)
}

fn optional_integer(value: &serde_json::Value, key: &str) -> Option<i64> {
    value.get(key).and_then(serde_json::Value::as_i64)
}

fn integer(value: &serde_json::Value, key: &str) -> napi::Result<i64> {
    optional_integer(value, key)
        .ok_or_else(|| napi::Error::from_reason(format!("Missing field `{key}`")))
}

fn real(value: &serde_json::Value, key: &str) -> napi::Result<f64> {
    optional_real(value, key)
        .ok_or_else(|| napi::Error::from_reason(format!("Missing field `{key}`")))
}

/// JSON text cannot spell NaN, ±Infinity, or −0, so the fixture escapes such a double as
/// `{"$float":"<16 hex>"}` — the same escape the mobile transport carries, because both sides
/// read the file as JSON. The difference the fixture exists to hold is which side unescapes:
/// `crates/mobile` deserializes the marker in product code, while napi hands this binding a
/// real `f64`, so the harness resolves it here. Both must land on the same `ColValue::Real`.
fn optional_real(value: &serde_json::Value, key: &str) -> Option<f64> {
    match value.get(key)? {
        serde_json::Value::Number(number) => number.as_f64(),
        serde_json::Value::Object(marker) => {
            let bits = marker
                .get("$float")
                .and_then(serde_json::Value::as_str)
                .expect("float marker");
            Some(f64::from_bits(
                u64::from_str_radix(bits, 16).expect("16 hexadecimal digits"),
            ))
        }
        _ => None,
    }
}

fn optional_bytes(value: &serde_json::Value, key: &str) -> Option<Uint8Array> {
    match value.get(key)? {
        serde_json::Value::Array(bytes) => Some(Uint8Array::new(
            bytes
                .iter()
                .map(|byte| u8::try_from(byte.as_u64().expect("byte")).unwrap())
                .collect(),
        )),
        serde_json::Value::Object(marker) => marker
            .get("$bytes")
            .and_then(serde_json::Value::as_str)
            .map(|text| base64::engine::general_purpose::STANDARD.decode(text))
            .transpose()
            .expect("base64 bytes marker")
            .map(Uint8Array::new),
        _ => None,
    }
}
