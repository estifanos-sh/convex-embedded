use super::{
    hex, ColValue, CommitMutation, CommitOptions, Digest, FieldAt, MergeOperation, OriginCursor,
    OriginKind, OriginRecord, Sha256, StorageError, WriteBatch, ORIGIN_FLAGS_NONE,
    ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
};
use crate::types::{Origin, OriginDisposition};
use base64::Engine as _;

pub(super) fn resolve_pending_commit_ts(
    batch: &mut WriteBatch,
    options: &mut CommitOptions,
    timestamp: i64,
) -> Result<(), StorageError> {
    for index in std::mem::take(&mut batch.commit_ts_doc_writes) {
        let write = batch.doc_writes.get_mut(index).ok_or_else(|| {
            StorageError::Unsatisfiable(format!(
                "commit timestamp document payload index {index} is out of range"
            ))
        })?;
        crate::data::Data::resolve_commit_ts(&mut write.data, timestamp);
        for (_, column) in &mut write.cols {
            if matches!(column, ColValue::PendingCommitTs) {
                *column = ColValue::Integer(timestamp);
            }
        }
    }
    if options.mutation_result_commit_ts {
        match &mut options.mutation {
            CommitMutation::Existing {
                result: Some(result),
                ..
            } => *result = resolve_pending_commit_ts_json(result, timestamp)?,
            CommitMutation::Terminal { result, .. } => {
                *result = resolve_pending_commit_ts_json(result, timestamp)?;
            }
            CommitMutation::None | CommitMutation::Existing { result: None, .. } => {
                return Err(StorageError::Unsatisfiable(
                    "commit timestamp result flag requires an encoded mutation result".to_owned(),
                ));
            }
        }
        options.mutation_result_commit_ts = false;
    }
    if let Some(push) = &mut options.push {
        if push.after_images_commit_ts {
            for image in &mut push.record.after_images {
                if let crate::push::Image::Value { value, .. } = image {
                    crate::data::Data::resolve_commit_ts(value, timestamp);
                }
            }
            push.after_images_commit_ts = false;
        }
    }
    options.commit_ts = false;
    Ok(())
}

fn resolve_pending_commit_ts_json(data: &str, timestamp: i64) -> Result<String, StorageError> {
    let mut value =
        serde_json::from_str::<serde_json::Value>(data).map_err(|error| StorageError::Decode {
            expected: "commit timestamp JSON",
            index: 0,
            got: error.to_string(),
        })?;
    resolve_pending_commit_ts_value(&mut value, timestamp)?;
    serde_json::to_string(&value).map_err(|error| StorageError::Decode {
        expected: "encoded commit timestamp JSON",
        index: 0,
        got: error.to_string(),
    })
}

fn resolve_pending_commit_ts_value(
    value: &mut serde_json::Value,
    timestamp: i64,
) -> Result<(), StorageError> {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                resolve_pending_commit_ts_value(item, timestamp)?;
            }
        }
        serde_json::Value::Object(fields) => {
            if fields.len() == 1 && fields.contains_key("$commitTs") {
                if fields.get("$commitTs") != Some(&serde_json::Value::Null) {
                    return Err(StorageError::Unsatisfiable(
                        "malformed $commitTs marker in commit timestamp write".to_owned(),
                    ));
                }
                *value = serde_json::json!({
                    "$integer": base64::engine::general_purpose::STANDARD.encode(timestamp.to_le_bytes()),
                });
                return Ok(());
            }
            for item in fields.values_mut() {
                resolve_pending_commit_ts_value(item, timestamp)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn origin_disposition_decode(
    record: &OriginRecord,
) -> Result<OriginDisposition, StorageError> {
    if !matches!(
        record.flags,
        ORIGIN_FLAG_QUARANTINED | ORIGIN_FLAG_DISCARDED
    ) {
        return Err(StorageError::IncompatibleStore(
            "originated disposition has unsupported flags".to_owned(),
        ));
    }
    let disposition = OriginDisposition::decode(&record.payload)?;
    if record.flags == ORIGIN_FLAG_QUARANTINED {
        let payload = disposition.prior_payload.as_deref().ok_or_else(|| {
            StorageError::IncompatibleStore(
                "quarantine disposition has no retained payload".to_owned(),
            )
        })?;
        let actual_hash = origin_hash(
            &record.identity_key,
            record.kind,
            &record.record_key,
            ORIGIN_FLAGS_NONE,
            payload,
        );
        if disposition.prior_payload_hash != actual_hash {
            return Err(StorageError::IncompatibleStore(
                "quarantined originated record prior-payload checksum mismatch".to_owned(),
            ));
        }
    } else if disposition.prior_payload.is_some() {
        return Err(StorageError::IncompatibleStore(
            "discarded originated record unexpectedly retained its payload".to_owned(),
        ));
    }
    Ok(disposition)
}

pub(super) fn origin_payload_references(
    kind: i64,
    flags: i64,
    payload: &[u8],
) -> Result<Vec<Vec<u8>>, StorageError> {
    let disposition;
    let payload = match flags {
        ORIGIN_FLAG_DISCARDED => return Ok(Vec::new()),
        ORIGIN_FLAG_QUARANTINED => {
            disposition = OriginDisposition::decode(payload)?;
            disposition.prior_payload.as_deref().ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "quarantine disposition has no retained payload; payload cleanup was skipped"
                        .to_owned(),
                )
            })?
        }
        ORIGIN_FLAGS_NONE => payload,
        flags => {
            return Err(StorageError::IncompatibleStore(format!(
                "unknown originated record flags {flags}; payload cleanup was skipped"
            )));
        }
    };
    let Some(reference) = Origin::decode(kind, payload)?
        .references()
        .map(<[u8]>::to_vec)
    else {
        return Ok(Vec::new());
    };
    if reference.len() != 32 {
        return Err(StorageError::IncompatibleStore(
            "originated payload reference is not a SHA-256 digest; payload cleanup was skipped"
                .to_owned(),
        ));
    }
    Ok(vec![reference])
}

pub(super) fn origin_hash(
    identity_key: &str,
    kind: i64,
    record_key: &[u8],
    flags: i64,
    payload: &[u8],
) -> Vec<u8> {
    let mut hash = Sha256::new();
    for bytes in [
        identity_key.as_bytes(),
        &kind.to_be_bytes(),
        record_key,
        &flags.to_be_bytes(),
        payload,
    ] {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    hash.finalize().to_vec()
}

/// The record as a candidate copies it: its checksum and every payload it holds are checked, so
/// a copy never carries bytes the target could not read.
pub(super) fn origin_record_check(record: &OriginRecord) -> Result<(), StorageError> {
    let expected = origin_hash(
        &record.identity_key,
        record.kind,
        &record.record_key,
        record.flags,
        &record.payload,
    );
    if expected != record.payload_hash {
        return Err(StorageError::IncompatibleStore(
            "originated record checksum mismatch; candidate copy stopped".to_owned(),
        ));
    }
    match record.flags {
        ORIGIN_FLAGS_NONE => Origin::decode(record.kind, &record.payload).map(|_| ()),
        ORIGIN_FLAG_QUARANTINED | ORIGIN_FLAG_DISCARDED => {
            let disposition = origin_disposition_decode(record)?;
            OriginKind::decode(record.kind)?;
            disposition.prior_payload.map_or(Ok(()), |prior| {
                Origin::decode(record.kind, &prior).map(|_| ())
            })
        }
        flags => Err(StorageError::IncompatibleStore(format!(
            "unknown originated record flags {flags}; candidate copy stopped"
        ))),
    }
}

pub(super) fn origin_key(parts: &[&[u8]]) -> Vec<u8> {
    let capacity = parts
        .iter()
        .map(|part| std::mem::size_of::<u64>() + part.len())
        .sum();
    let mut key = Vec::with_capacity(capacity);
    for part in parts {
        key.extend_from_slice(&(part.len() as u64).to_be_bytes());
        key.extend_from_slice(part);
    }
    key
}

fn merge_effect_id(
    commit_seq: i64,
    ordinal: usize,
    at: &FieldAt<'_>,
    payload_hash: &str,
) -> String {
    let mut digest = Sha256::new();
    digest.update(b"convex-embedded-merge-effect\0");
    digest.update(commit_seq.to_be_bytes());
    digest.update((ordinal as u64).to_be_bytes());
    for value in [at.table, at.row_id, at.field, payload_hash] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    hex(&digest.finalize())
}

pub(super) fn merge_wire_op(
    effect: crate::types::MergeEffectRecord,
) -> Result<crate::types::MergeWireOp, StorageError> {
    let actor_id = effect.actor_id.ok_or_else(|| {
        StorageError::Unsatisfiable("local pending merge effect is missing its peer id".to_owned())
    })?;
    let intent = effect.intent.ok_or_else(|| {
        StorageError::Unsatisfiable("local pending merge effect is missing its intent".to_owned())
    })?;
    Ok(crate::types::MergeWireOp {
        effect_id: effect.effect_id,
        actor_id,
        table: effect.table,
        row_id: effect.row_id,
        field: effect.field,
        kind: effect.kind,
        payload: effect.payload,
        hash: effect.hash,
        intent,
    })
}

pub(crate) fn merge_effect_id_for_intent(
    commit_seq: i64,
    ordinal: usize,
    at: &FieldAt<'_>,
    intent: &crate::types::MergeRepositoryIntentKind,
) -> String {
    merge_effect_id(
        commit_seq,
        ordinal,
        at,
        &hex(&Sha256::digest(merge_repository_intent(intent).encode())),
    )
}

pub(super) fn merge_hydrated_field_key(
    manifest: &crate::types::MergeFieldManifest,
) -> crate::field::HydratedFieldKey {
    crate::field::HydratedFieldKey {
        table: manifest.table.clone(),
        row_id: manifest.row_id.clone(),
        field: manifest.field.clone(),
        version: manifest.version,
    }
}

/// What an effect records of the intent that authored it, as the push carries it.
pub(super) fn merge_repository_intent(
    intent: &crate::types::MergeRepositoryIntentKind,
) -> value::Value {
    let text = |text: &str| value::Value::String(text.to_owned());
    let mut fields = crate::data::Fields::new();
    match intent {
        crate::types::MergeRepositoryIntentKind::Initializer { value, .. } => {
            fields.insert("op".to_owned(), text("initialize"));
            fields.insert("value".to_owned(), value.clone());
        }
        crate::types::MergeRepositoryIntentKind::Operation(MergeOperation::Plan {
            plan, ..
        }) => {
            fields.insert("op".to_owned(), text("plan"));
            fields.insert("plan".to_owned(), value::Value::Bytes(plan.clone()));
        }
        crate::types::MergeRepositoryIntentKind::SeededOperation {
            operation: MergeOperation::Plan { plan, .. },
            seed,
        } => {
            fields.insert("op".to_owned(), text("plan"));
            fields.insert("plan".to_owned(), value::Value::Bytes(plan.clone()));
            fields.insert("seed".to_owned(), seed.clone());
        }
    }
    value::Value::Object(fields)
}

/// The intent an effect records once its group is authored: the update it carries, by hash.
pub(super) fn merge_update_intent(hash: &str) -> value::Value {
    value::Value::Object(crate::data::Fields::from([
        ("op".to_owned(), value::Value::String("merge".to_owned())),
        (
            "updateHash".to_owned(),
            value::Value::String(hash.to_owned()),
        ),
    ]))
}

pub(super) fn json_decode(got: &str) -> StorageError {
    StorageError::Decode {
        expected: "decodable JSON field",
        index: 0,
        got: got.to_owned(),
    }
}

pub(super) fn json_value<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<&'a serde_json::Value, StorageError> {
    value.get(field).ok_or_else(|| json_decode(field))
}

pub(super) fn json_str<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<&'a str, StorageError> {
    json_value(value, field)?
        .as_str()
        .ok_or_else(|| json_decode(field))
}

pub(super) fn json_i64(value: &serde_json::Value, field: &str) -> Result<i64, StorageError> {
    json_value(value, field)?
        .as_i64()
        .ok_or_else(|| json_decode(field))
}

/// The queued references to a commit's effects.
pub(super) fn decode_base64_field(
    value: &serde_json::Value,
    field: &str,
) -> Result<Vec<u8>, StorageError> {
    base64::engine::general_purpose::STANDARD
        .decode(json_str(value, field)?)
        .map_err(|error| json_decode(&error.to_string()))
}

pub(super) fn origin_cursor_json(
    cursor: &OriginCursor,
) -> serde_json::Map<String, serde_json::Value> {
    serde_json::Map::from_iter([
        (
            "identityKey".to_owned(),
            serde_json::json!(cursor.identity_key),
        ),
        ("kind".to_owned(), serde_json::json!(cursor.kind)),
        (
            "recordKey".to_owned(),
            serde_json::json!(base64::engine::general_purpose::STANDARD.encode(&cursor.record_key)),
        ),
    ])
}

/// A queued push record's bytes.
pub(super) fn push_encode(push: &crate::push::Push) -> Vec<u8> {
    let mut out = value::Writer::new();
    push.encode(&mut out);
    out.finish()
}

/// The queued push record `bytes` hold.
pub(super) fn push_decode(bytes: &[u8]) -> Result<crate::push::Push, StorageError> {
    let mut input = value::Reader::new(bytes);
    crate::push::Push::decode(&mut input)
        .and_then(|push| input.finish().map(|()| push))
        .map_err(|refusal| StorageError::IncompatibleStore(format!("queued push: {refusal}")))
}
