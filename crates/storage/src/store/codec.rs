//! Origin-record, hash, identity, and JSON encoding and decoding.
#![allow(clippy::wildcard_imports)]

use super::*;

/// The decoded body of an origin record: its JSON plus an optional payload reference.
type OriginDisposition = (serde_json::Value, Option<Vec<u8>>);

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
        write.data = resolve_pending_commit_ts_json(&write.data, timestamp)?;
        for (_, column) in &mut write.cols {
            if matches!(column, ColValue::PendingCommitTs) {
                *column = ColValue::Integer(timestamp);
            }
        }
    }
    for index in std::mem::take(&mut batch.commit_ts_local_field_writes) {
        let write = batch.local_field_writes.get_mut(index).ok_or_else(|| {
            StorageError::Unsatisfiable(format!(
                "commit timestamp local-field payload index {index} is out of range"
            ))
        })?;
        resolve_pending_commit_ts_value(&mut write.value, timestamp)?;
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
            push.json = resolve_push_after_images_commit_ts(&push.json, timestamp)?;
            push.after_images_commit_ts = false;
        }
    }
    options.commit_ts = false;
    Ok(())
}

fn resolve_push_after_images_commit_ts(data: &str, timestamp: i64) -> Result<String, StorageError> {
    let mut envelope =
        serde_json::from_str::<serde_json::Value>(data).map_err(|error| StorageError::Decode {
            expected: "push envelope JSON",
            index: 0,
            got: error.to_string(),
        })?;
    let after_images = envelope
        .as_object_mut()
        .and_then(|fields| fields.get_mut("afterImages"))
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| {
            StorageError::Unsatisfiable(
                "commit timestamp push flag requires an afterImages array".to_owned(),
            )
        })?;
    for image in after_images {
        let Some(fields) = image.as_object_mut() else {
            return Err(StorageError::Unsatisfiable(
                "push after-image must be an object".to_owned(),
            ));
        };
        if fields.get("content").and_then(serde_json::Value::as_str) == Some("value") {
            let value = fields.get_mut("value").ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "value push after-image is missing its value".to_owned(),
                )
            })?;
            resolve_pending_commit_ts_value(value, timestamp)?;
        }
    }
    serde_json::to_string(&envelope).map_err(|error| StorageError::Decode {
        expected: "encoded push envelope",
        index: 0,
        got: error.to_string(),
    })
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
                    "$integer": base64::encode(timestamp.to_le_bytes()),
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
    let value: serde_json::Value =
        serde_json::from_slice(&record.payload).map_err(|error| json_decode(&error.to_string()))?;
    let prior = if record.flags == ORIGIN_FLAG_QUARANTINED {
        let payload = decode_base64_field(&value, "priorPayload")?;
        let stored_hash = decode_base64_field(&value, "priorPayloadHash")?;
        let actual_hash = origin_hash(
            &record.identity_key,
            record.kind,
            &record.record_key,
            ORIGIN_FLAGS_NONE,
            &payload,
        );
        if stored_hash != actual_hash {
            return Err(StorageError::IncompatibleStore(
                "quarantined originated record prior-payload checksum mismatch".to_owned(),
            ));
        }
        Some(payload)
    } else {
        if value
            .get("priorPayload")
            .is_some_and(|payload| !payload.is_null())
        {
            return Err(StorageError::IncompatibleStore(
                "discarded originated record unexpectedly retained its payload".to_owned(),
            ));
        }
        None
    };
    Ok((value, prior))
}

pub(super) fn origin_payload_references(
    kind: i64,
    flags: i64,
    payload: &[u8],
) -> Result<Vec<Vec<u8>>, StorageError> {
    if flags == ORIGIN_FLAG_DISCARDED {
        return Ok(Vec::new());
    }
    let payload = if flags == ORIGIN_FLAG_QUARANTINED {
        let record = OriginRecord {
            identity_key: String::new(),
            kind,
            record_key: Vec::new(),
            flags,
            payload: payload.to_vec(),
            payload_hash: Vec::new(),
        };
        // Payload reachability lacks the identity/key columns needed to verify the prior semantic
        // hash. Decode the independent envelope here; full verification occurs during copy/read.
        let disposition: serde_json::Value = serde_json::from_slice(&record.payload)
            .map_err(|error| json_decode(&error.to_string()))?;
        decode_base64_field(&disposition, "priorPayload")?
    } else if flags == ORIGIN_FLAGS_NONE {
        payload.to_vec()
    } else {
        return Err(StorageError::IncompatibleStore(format!(
            "unknown originated record flags {flags}; payload cleanup was skipped"
        )));
    };
    let (kind, value) = origin_decode(kind, &payload)?;
    let mut references = match kind {
        OriginKind::Blob => vec![decode_base64_field(&value, "bytesHash")?],
        OriginKind::Revision => vec![decode_base64_field(&value, "snapshotHash")?],
        OriginKind::CrdtEffect
        | OriginKind::Identity
        | OriginKind::DeviceDocument
        | OriginKind::LocalField
        | OriginKind::Mutation
        | OriginKind::PushEnvelope
        | OriginKind::Schedule
        | OriginKind::Upload
        | OriginKind::IdMapping
        | OriginKind::RemoteProjection
        | OriginKind::RemoteMembership
        | OriginKind::RemoteResult
        | OriginKind::RemoteCursor
        | OriginKind::CandidatePolicy => Vec::new(),
    };
    if references.iter().any(|hash| hash.len() != 32) {
        return Err(StorageError::IncompatibleStore(
            "originated payload reference is not a SHA-256 digest; payload cleanup was skipped"
                .to_owned(),
        ));
    }
    references.sort();
    references.dedup();
    Ok(references)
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

/// Canonical identity of every retained-result field a cursor can depend on. Length-prefixing
/// prevents ambiguity between adjacent textual and binary fields, and hashes the floating clock by
/// its exact IEEE representation so migration checks preserve the stored value byte-for-byte.
pub(super) fn remote_result_content_hash(entry: &ResultEntry) -> Vec<u8> {
    let mut hash = Sha256::new();
    for bytes in [
        entry.key.as_bytes(),
        entry.function.as_bytes(),
        entry.args.as_bytes(),
        entry.schema_hash.as_bytes(),
        entry.module_hash.as_bytes(),
        entry.skeleton.as_slice(),
        entry.paths.as_slice(),
        entry.skeleton_hash.as_bytes(),
    ] {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    let clock = entry.clock.to_bits().to_be_bytes();
    hash.update((clock.len() as u64).to_be_bytes());
    hash.update(clock);
    hash.finalize().to_vec()
}

pub(super) fn remote_member_projection_hash(projection: &RowHead) -> [u8; 32] {
    let mut hash = Sha256::new();
    for bytes in [
        projection.table.as_bytes(),
        projection.server_document_id.as_bytes(),
        projection.local_document_id.as_bytes(),
        projection.current_rev_id.as_bytes(),
        projection.projection_hash.as_bytes(),
        projection
            .current_root_id
            .as_deref()
            .unwrap_or_default()
            .as_bytes(),
        projection
            .current_node_id
            .as_deref()
            .unwrap_or_default()
            .as_bytes(),
        projection
            .server_base
            .as_deref()
            .unwrap_or_default()
            .as_bytes(),
        projection
            .server_row
            .as_deref()
            .unwrap_or_default()
            .as_bytes(),
    ] {
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
    }
    hash.update(projection.logical_clock.to_bits().to_be_bytes());
    hash.update(projection.updated_time.to_be_bytes());
    hash.finalize().into()
}

pub(super) fn origin_record_reencode(record: &OriginRecord) -> Result<OriginRecord, StorageError> {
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
    OriginKind::try_from(record.kind).map_err(|unknown| {
        StorageError::IncompatibleStore(format!("unknown originated record kind {unknown}"))
    })?;
    let payload = match record.flags {
        ORIGIN_FLAGS_NONE => {
            let (kind, value) = origin_decode(record.kind, &record.payload)?;
            origin_encode(kind, &value)?
        }
        ORIGIN_FLAG_QUARANTINED => {
            let (mut disposition, prior) = origin_disposition_decode(record)?;
            let prior_payload = prior.ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "quarantine disposition has no retained payload; candidate copy stopped"
                        .to_owned(),
                )
            })?;
            let (kind, value) = origin_decode(record.kind, &prior_payload)?;
            let prior_payload = origin_encode(kind, &value)?;
            let prior_hash = origin_hash(
                &record.identity_key,
                record.kind,
                &record.record_key,
                ORIGIN_FLAGS_NONE,
                &prior_payload,
            );
            let object = disposition.as_object_mut().ok_or_else(|| {
                StorageError::IncompatibleStore(
                    "originated disposition is not an object; candidate copy stopped".to_owned(),
                )
            })?;
            object.insert(
                "priorPayload".to_owned(),
                base64::encode(&prior_payload).into(),
            );
            object.insert(
                "priorPayloadHash".to_owned(),
                base64::encode(prior_hash).into(),
            );
            serde_json::to_vec(&disposition)
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?
        }
        ORIGIN_FLAG_DISCARDED => {
            let (disposition, prior) = origin_disposition_decode(record)?;
            if prior.is_some() {
                return Err(StorageError::IncompatibleStore(
                    "discard disposition retained a payload; candidate copy stopped".to_owned(),
                ));
            }
            serde_json::to_vec(&disposition)
                .map_err(|error| StorageError::Unsatisfiable(error.to_string()))?
        }
        flags => {
            return Err(StorageError::IncompatibleStore(format!(
                "unknown originated record flags {flags}; candidate copy stopped"
            )));
        }
    };
    let payload_hash = origin_hash(
        &record.identity_key,
        record.kind,
        &record.record_key,
        record.flags,
        &payload,
    );
    Ok(OriginRecord {
        identity_key: record.identity_key.clone(),
        kind: record.kind,
        record_key: record.record_key.clone(),
        flags: record.flags,
        payload,
        payload_hash,
    })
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

fn crdt_effect_id(
    commit_seq: i64,
    ordinal: usize,
    table: &str,
    row_id: &str,
    field: &str,
    payload_hash: &str,
) -> String {
    let mut digest = Sha256::new();
    digest.update(b"convex-embedded-crdt-effect\0");
    digest.update(commit_seq.to_be_bytes());
    digest.update((ordinal as u64).to_be_bytes());
    for value in [table, row_id, field, payload_hash] {
        digest.update((value.len() as u64).to_be_bytes());
        digest.update(value.as_bytes());
    }
    hex(&digest.finalize())
}

pub(super) fn crdt_wire_op(
    effect: crate::types::CrdtEffectRecord,
) -> Result<crate::types::CrdtWireOp, StorageError> {
    let actor_id = effect.actor_id.ok_or_else(|| {
        StorageError::Unsatisfiable("local pending CRDT effect is missing its peer id".to_owned())
    })?;
    let intent = effect.intent.ok_or_else(|| {
        StorageError::Unsatisfiable("local pending CRDT effect is missing its intent".to_owned())
    })?;
    Ok(crate::types::CrdtWireOp {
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

pub(super) fn crdt_effect_id_for_intent(
    commit_seq: i64,
    ordinal: usize,
    table: &str,
    row_id: &str,
    field: &str,
    intent: &crate::types::CrdtRepositoryIntentKind,
) -> Result<String, StorageError> {
    let encoded = serde_json::to_vec(&crdt_repository_intent_json(intent)?).map_err(|error| {
        StorageError::Unsatisfiable(format!("CRDT effect intent JSON encode failed: {error}"))
    })?;
    Ok(crdt_effect_id(
        commit_seq,
        ordinal,
        table,
        row_id,
        field,
        &hex(&Sha256::digest(encoded)),
    ))
}

pub(super) fn direct_crdt_effect_id(
    created_time: i64,
    table: &str,
    row_id: &str,
    field: &str,
    intent: &crate::types::CrdtRepositoryIntentKind,
) -> Result<String, StorageError> {
    crdt_effect_id_for_intent(created_time, 0, table, row_id, field, intent)
}

pub(super) fn crdt_hydration_effects(
    checkpoint: Option<&crate::types::CrdtCheckpoint>,
    effects: Vec<crate::types::CrdtEffectRecord>,
) -> Result<Vec<crate::types::CrdtEffectRecord>, StorageError> {
    let checkpoint_cursor = checkpoint.and_then(|value| value.through_cursor.as_deref());
    let mut applied = Vec::new();
    let mut pending = Vec::new();
    for effect in effects {
        match effect.status {
            crate::types::CrdtEffectStatus::Applied => {
                let cursor = effect.append_cursor.as_deref().ok_or_else(|| {
                    StorageError::Unsatisfiable(
                        "applied CRDT effect has no append cursor".to_owned(),
                    )
                })?;
                if checkpoint_cursor.is_none_or(|checkpoint| cursor > checkpoint) {
                    applied.push(effect);
                }
            }
            crate::types::CrdtEffectStatus::Pending => {
                if effect.append_cursor.is_some() {
                    return Err(StorageError::Unsatisfiable(
                        "pending CRDT effect has an append cursor".to_owned(),
                    ));
                }
                pending.push(effect);
            }
            crate::types::CrdtEffectStatus::Rejected => {
                if effect.append_cursor.is_some() {
                    return Err(StorageError::Unsatisfiable(
                        "rejected CRDT effect has an append cursor".to_owned(),
                    ));
                }
            }
        }
    }
    applied.sort_by(|left, right| left.append_cursor.cmp(&right.append_cursor));
    pending.sort_by(|left, right| {
        (left.created_time, &left.effect_id).cmp(&(right.created_time, &right.effect_id))
    });
    applied.extend(pending);
    Ok(applied)
}

pub(super) fn crdt_hydrated_field_key(
    manifest: &crate::types::CrdtFieldManifest,
) -> crate::crdt::HydratedFieldKey {
    crate::crdt::HydratedFieldKey {
        table: manifest.table.clone(),
        row_id: manifest.row_id.clone(),
        field: manifest.field.clone(),
        version: manifest.version,
    }
}

pub(super) fn crdt_repository_intent_json(
    intent: &crate::types::CrdtRepositoryIntentKind,
) -> Result<serde_json::Value, StorageError> {
    match intent {
        crate::types::CrdtRepositoryIntentKind::Initializer { value } => {
            Ok(serde_json::json!({ "op": "initialize", "value": value }))
        }
        crate::types::CrdtRepositoryIntentKind::Operation(operation) => {
            crdt_intent_json(operation, None)
        }
        crate::types::CrdtRepositoryIntentKind::SeededOperation { operation, seed } => {
            crdt_intent_json(operation, Some(seed))
        }
    }
}

fn crdt_intent_json(
    operation: &CrdtOperation,
    seed: Option<&serde_json::Value>,
) -> Result<serde_json::Value, StorageError> {
    let mut intent = match operation {
        CrdtOperation::TextSplice {
            index,
            delete,
            insert,
        } => {
            serde_json::json!({ "op": "splice", "index": index, "delete": delete, "insert": insert })
        }
        CrdtOperation::CountAdd { delta } => serde_json::json!({ "op": "add", "delta": delta }),
        CrdtOperation::SetAdd { value_json } => serde_json::json!({
            "op": "add",
            "value": serde_json::from_str::<serde_json::Value>(value_json).map_err(|error| StorageError::Decode {
                expected: "set intent JSON",
                index: 0,
                got: error.to_string(),
            })?,
        }),
        CrdtOperation::SetDelete { value_json } => serde_json::json!({
            "op": "delete",
            "value": serde_json::from_str::<serde_json::Value>(value_json).map_err(|error| StorageError::Decode {
                expected: "set intent JSON",
                index: 0,
                got: error.to_string(),
            })?,
        }),
        CrdtOperation::MergeApply { update } => serde_json::json!({
            "op": "apply",
            "updateHash": hex(&Sha256::digest(update)),
        }),
    };
    if let Some(seed) = seed {
        intent
            .as_object_mut()
            .ok_or_else(|| StorageError::Unsatisfiable("CRDT intent must be an object".to_owned()))?
            .insert("seed".to_owned(), seed.clone());
    }
    Ok(intent)
}

/// `got` names the JSON field that was absent or ill-typed. This helper is shared by every JSON
/// accessor below, so the label must stay generic rather than naming one record shape.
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

pub(super) fn json_array_values<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<&'a [serde_json::Value], StorageError> {
    match value.get(field) {
        None => Ok(&[]),
        Some(value) => value
            .as_array()
            .map(Vec::as_slice)
            .ok_or_else(|| json_decode(field)),
    }
}

/// Mutable counterpart of [`json_array_values`]: an absent field is an empty array, but a field
/// that is present and not an array is still a decode failure.
pub(super) fn json_array_values_mut<'a>(
    value: &'a mut serde_json::Value,
    field: &str,
) -> Result<&'a mut [serde_json::Value], StorageError> {
    match value.get_mut(field) {
        None => Ok(&mut []),
        Some(value) => value
            .as_array_mut()
            .map(Vec::as_mut_slice)
            .ok_or_else(|| json_decode(field)),
    }
}

pub(super) fn json_map_str<'a>(
    fields: &'a serde_json::Map<String, serde_json::Value>,
    field: &str,
    expected: &str,
) -> Result<&'a str, StorageError> {
    fields
        .get(field)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| json_decode(expected))
}

pub(super) fn json_str<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<&'a str, StorageError> {
    json_value(value, field)?
        .as_str()
        .ok_or_else(|| json_decode(field))
}

pub(super) fn json_optional_str<'a>(
    value: &'a serde_json::Value,
    field: &str,
) -> Result<Option<&'a str>, StorageError> {
    match value.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => value.as_str().map(Some).ok_or_else(|| json_decode(field)),
    }
}

pub(super) fn json_i64(value: &serde_json::Value, field: &str) -> Result<i64, StorageError> {
    json_value(value, field)?
        .as_i64()
        .ok_or_else(|| json_decode(field))
}

pub(super) fn json_optional_i64(
    value: &serde_json::Value,
    field: &str,
) -> Result<Option<i64>, StorageError> {
    match value.get(field) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(value) => value.as_i64().map(Some).ok_or_else(|| json_decode(field)),
    }
}

pub(super) fn json_f64(value: &serde_json::Value, field: &str) -> Result<f64, StorageError> {
    json_value(value, field)?
        .as_f64()
        .ok_or_else(|| json_decode(field))
}

pub(super) fn json_bytes(
    value: Option<&serde_json::Value>,
    field: &str,
) -> Result<Vec<u8>, StorageError> {
    let encoded = value
        .and_then(serde_json::Value::as_object)
        .and_then(|value| value.get("$bytes"))
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| json_decode(field))?;
    base64::decode(encoded).map_err(|error| json_decode(&error.to_string()))
}

/// Encode committed CRDT effects as envelope references. The causal bytes stay owned by the effect
/// repository and are resolved again only while a push request is being prepared.
pub(super) fn crdt_effect_reference_encode(ops: &[crate::types::CrdtWireOp]) -> serde_json::Value {
    serde_json::Value::Array(
        ops.iter()
            .map(|op| {
                serde_json::json!({
                    "effectId": op.effect_id,
                    "actorId": op.actor_id,
                    "table": op.table,
                    "rowId": op.row_id,
                    "field": op.field,
                    "kind": op.kind.as_wire(),
                    "hash": op.hash,
                    "intent": op.intent,
                })
            })
            .collect(),
    )
}

pub(super) fn revision_checkpoint_blob_keys(
    envelope_json: &str,
) -> Result<Vec<String>, StorageError> {
    let envelope: serde_json::Value =
        serde_json::from_str(envelope_json).map_err(|error| json_decode(&error.to_string()))?;
    let mut keys = Vec::new();
    for checkpoint in json_array_values(&envelope, "revisionCheckpoints")? {
        for snapshot in json_array_values(checkpoint, "snapshots")? {
            if let Some(key) = snapshot.get("blobKey").and_then(serde_json::Value::as_str) {
                keys.push(key.to_owned());
            }
        }
    }
    Ok(keys)
}

pub(super) fn decode_base64_field(
    value: &serde_json::Value,
    field: &str,
) -> Result<Vec<u8>, StorageError> {
    base64::decode(json_str(value, field)?).map_err(|error| json_decode(&error.to_string()))
}

pub(super) fn origin_cursor_json(cursor: &OriginCursor) -> serde_json::Value {
    serde_json::json!({
        "identityKey": cursor.identity_key,
        "kind": cursor.kind,
        "recordKey": base64::encode(&cursor.record_key),
    })
}
