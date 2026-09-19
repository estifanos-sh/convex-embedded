#![allow(unreachable_pub)]

use std::collections::BTreeMap;

use convex::Value;
use storage::{
    AuthoritativeChange, BaseVersion, MergeEffect, MergeFieldKind, MergeReadWitness, InsertRef, Order,
    PushEnvelope, PushOutcome, PushResponse, PushVerdict, RangeVersion, ReadBound, ReadEquality,
    RejectionCode, RevisionCandidate, RevisionCheckpoint, RevisionCheckpointOperation,
    RevisionContent, RuntimeWireIdentity, ScheduleRef, SettledInsert, SettledSchedule,
    SettledUpload, UploadRef,
};

use crate::{codec, ConvexArgs, RemoteError, RemoteResult};

#[allow(clippy::too_many_lines)]
pub fn mutation_args(
    envelope: &PushEnvelope,
    replica_id: &str,
    consumed_seq: i64,
) -> RemoteResult<ConvexArgs> {
    let replica_id = exact_replica_id(replica_id)?;
    if envelope.commit_seq <= 0 || consumed_seq < 0 || consumed_seq >= envelope.commit_seq {
        return Err(RemoteError::Protocol(
            "replica progress does not precede the mutation commit sequence".to_owned(),
        ));
    }
    let args = json_to_convex(envelope.args.clone())?;
    if !matches!(args, Value::Object(_)) {
        return Err(RemoteError::Protocol(
            "Embedded mutation arguments must be an object".to_owned(),
        ));
    }
    let request = BTreeMap::from([
        ("kind".to_owned(), Value::String("mutation".to_owned())),
        ("replicaId".to_owned(), Value::String(replica_id)),
        ("commitSeq".to_owned(), Value::Int64(envelope.commit_seq)),
        ("consumedSeq".to_owned(), Value::Int64(consumed_seq)),
        (
            "functionName".to_owned(),
            Value::String(envelope.function.clone()),
        ),
        ("args".to_owned(), args),
        (
            "mutationId".to_owned(),
            Value::String(envelope.mutation_id.clone()),
        ),
        (
            "replayId".to_owned(),
            Value::String(envelope.replay_id.clone()),
        ),
        (
            "logicalFingerprint".to_owned(),
            Value::String(envelope.logical_fingerprint.clone()),
        ),
        ("runtime".to_owned(), encode_runtime(&envelope.runtime)),
        (
            "resultHash".to_owned(),
            Value::String(envelope.result_hash.clone()),
        ),
        (
            "inserts".to_owned(),
            Value::Array(envelope.inserts.iter().map(encode_insert_ref).collect()),
        ),
        (
            "reads".to_owned(),
            Value::Array(
                envelope
                    .read_set
                    .iter()
                    .map(encode_read_witness)
                    .collect::<RemoteResult<Vec<_>>>()?,
            ),
        ),
        (
            "mutationTime".to_owned(),
            Value::Float64(envelope.mutation_time_hlc),
        ),
        (
            "randomSeed".to_owned(),
            Value::String(envelope.rng_seed.clone()),
        ),
        (
            "schedules".to_owned(),
            Value::Array(envelope.schedules.iter().map(encode_schedule_ref).collect()),
        ),
        (
            "uploads".to_owned(),
            Value::Array(envelope.uploads.iter().map(encode_upload_ref).collect()),
        ),
        (
            "merge".to_owned(),
            Value::Array(
                envelope
                    .merge
                    .iter()
                    .map(encode_merge_effect)
                    .collect::<RemoteResult<Vec<_>>>()?,
            ),
        ),
        (
            "revisionCheckpoints".to_owned(),
            Value::Array(
                envelope
                    .revision_checkpoints
                    .iter()
                    .map(encode_revision_checkpoint)
                    .collect(),
            ),
        ),
        (
            "afterImages".to_owned(),
            Value::Array(
                envelope
                    .after_images
                    .iter()
                    .map(encode_revision_candidate)
                    .collect::<RemoteResult<Vec<_>>>()?,
            ),
        ),
    ]);
    Ok(BTreeMap::from([(
        "request".to_owned(),
        Value::Object(request),
    )]))
}

pub(crate) fn progress_args(
    replica_id: &str,
    consumed_seq: i64,
    runtime: &RuntimeWireIdentity,
) -> RemoteResult<ConvexArgs> {
    let replica_id = exact_replica_id(replica_id)?;
    if consumed_seq < 0 {
        return Err(RemoteError::Protocol(
            "replica consumed sequence must be non-negative".to_owned(),
        ));
    }
    let request = BTreeMap::from([
        ("kind".to_owned(), Value::String("progress".to_owned())),
        ("replicaId".to_owned(), Value::String(replica_id)),
        ("consumedSeq".to_owned(), Value::Int64(consumed_seq)),
        ("runtime".to_owned(), encode_runtime(runtime)),
    ]);
    Ok(BTreeMap::from([(
        "request".to_owned(),
        Value::Object(request),
    )]))
}

pub(crate) fn replica_id_hex(replica_id: [u8; 16]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(32);
    for byte in replica_id {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

fn exact_replica_id(value: &str) -> RemoteResult<String> {
    let replica = value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && value.bytes().any(|byte| byte != b'0');
    if !replica {
        return Err(RemoteError::Protocol(
            "replicaId must be a nonzero lowercase 32-hex value".to_owned(),
        ));
    }
    Ok(value.to_owned())
}

fn encode_revision_candidate(candidate: &RevisionCandidate) -> RemoteResult<Value> {
    let mut fields = BTreeMap::from([
        ("table".to_owned(), Value::String(candidate.table.clone())),
        ("rowId".to_owned(), Value::String(candidate.row_id.clone())),
    ]);
    match &candidate.content {
        RevisionContent::Value(value) => {
            fields.insert("content".to_owned(), Value::String("value".to_owned()));
            fields.insert("value".to_owned(), json_to_convex(value.clone())?);
        }
        RevisionContent::Deleted => {
            fields.insert("content".to_owned(), Value::String("deleted".to_owned()));
        }
    }
    Ok(Value::Object(fields))
}

fn encode_revision_checkpoint(checkpoint: &RevisionCheckpoint) -> Value {
    Value::Object(BTreeMap::from([
        (
            "ordinal".to_owned(),
            Value::Float64(checkpoint.ordinal as f64),
        ),
        (
            "operation".to_owned(),
            Value::String(
                match checkpoint.operation {
                    RevisionCheckpointOperation::Create => "create",
                    RevisionCheckpointOperation::Retain => "retain",
                }
                .to_owned(),
            ),
        ),
        ("table".to_owned(), Value::String(checkpoint.table.clone())),
        ("rowId".to_owned(), Value::String(checkpoint.row_id.clone())),
        (
            "snapshots".to_owned(),
            Value::Array(
                checkpoint
                    .snapshots
                    .iter()
                    .map(|snapshot| {
                        Value::Object(BTreeMap::from([
                            ("field".to_owned(), Value::String(snapshot.field.clone())),
                            (
                                "kind".to_owned(),
                                Value::String(
                                    match snapshot.kind {
                                        MergeFieldKind::Text => "text",
                                        MergeFieldKind::Count => "count",
                                        MergeFieldKind::Doc => "doc",
                                        MergeFieldKind::Set => "set",
                                    }
                                    .to_owned(),
                                ),
                            ),
                            ("bytes".to_owned(), Value::Bytes(snapshot.bytes.clone())),
                            ("hash".to_owned(), Value::String(snapshot.hash.clone())),
                        ]))
                    })
                    .collect(),
            ),
        ),
    ]))
}

fn encode_runtime(runtime: &RuntimeWireIdentity) -> Value {
    Value::Object(BTreeMap::from([
        (
            "schemaHash".to_owned(),
            Value::String(runtime.schema_hash.clone()),
        ),
        (
            "moduleGraphHash".to_owned(),
            Value::String(runtime.module_graph_hash.clone()),
        ),
        (
            "contractId".to_owned(),
            Value::String(runtime.contract_id.clone()),
        ),
    ]))
}

fn encode_insert_ref(insert: &InsertRef) -> Value {
    Value::Object(BTreeMap::from([
        (
            "mutationId".to_owned(),
            Value::String(insert.mutation_id.clone()),
        ),
        ("ordinal".to_owned(), Value::Float64(insert.ordinal as f64)),
        ("table".to_owned(), Value::String(insert.table.clone())),
    ]))
}

fn encode_schedule_ref(reference: &ScheduleRef) -> Value {
    Value::Object(BTreeMap::from([
        (
            "mutationId".to_owned(),
            Value::String(reference.mutation_id.clone()),
        ),
        (
            "ordinal".to_owned(),
            Value::Float64(reference.ordinal as f64),
        ),
    ]))
}

fn encode_upload_ref(reference: &UploadRef) -> Value {
    Value::Object(BTreeMap::from([
        (
            "mutationId".to_owned(),
            Value::String(reference.mutation_id.clone()),
        ),
        (
            "ordinal".to_owned(),
            Value::Float64(reference.ordinal as f64),
        ),
    ]))
}

fn encode_read_witness(witness: &BaseVersion) -> RemoteResult<Value> {
    let fields = match witness {
        BaseVersion::Point {
            table,
            id,
            version: _,
            content_hash,
            merge,
        } => BTreeMap::from([
            ("kind".to_owned(), Value::String("point".to_owned())),
            ("table".to_owned(), Value::String(table.clone())),
            ("rowId".to_owned(), Value::String(id.clone())),
            ("plainHash".to_owned(), Value::String(content_hash.clone())),
            (
                "merge".to_owned(),
                Value::Array(merge.iter().map(encode_merge_read_witness).collect()),
            ),
        ]),
        BaseVersion::Range(range) => {
            let mut fields = BTreeMap::from([
                ("kind".to_owned(), Value::String("range".to_owned())),
                ("table".to_owned(), Value::String(range.table.clone())),
                ("index".to_owned(), Value::String(range.index.clone())),
                (
                    "equality".to_owned(),
                    Value::Array(
                        range
                            .equality
                            .iter()
                            .map(encode_read_equality)
                            .collect::<RemoteResult<Vec<_>>>()?,
                    ),
                ),
                (
                    "order".to_owned(),
                    Value::String(
                        match range.order {
                            Order::Asc => "asc",
                            Order::Desc => "desc",
                        }
                        .to_owned(),
                    ),
                ),
                (
                    "membersHash".to_owned(),
                    Value::String(range.members_hash.clone()),
                ),
            ]);
            if let Some(lower) = &range.lower {
                fields.insert("lower".to_owned(), encode_bound(lower)?);
            }
            if let Some(upper) = &range.upper {
                fields.insert("upper".to_owned(), encode_bound(upper)?);
            }
            if let Some(limit) = range.limit {
                fields.insert("limit".to_owned(), Value::Float64(limit as f64));
            }
            fields
        }
    };
    Ok(Value::Object(fields))
}

/// The hosted point witness validator accepts exactly `{ field, epoch }` or
/// `{ field, epoch, cursor }`; an explicit null `cursor` is rejected.
fn encode_merge_read_witness(witness: &MergeReadWitness) -> Value {
    let mut fields = BTreeMap::from([
        ("field".to_owned(), Value::String(witness.field.clone())),
        ("epoch".to_owned(), Value::Float64(witness.epoch as f64)),
    ]);
    if let Some(cursor) = &witness.cursor {
        fields.insert("cursor".to_owned(), Value::String(cursor.clone()));
    }
    Value::Object(fields)
}

fn encode_read_equality(equality: &ReadEquality) -> RemoteResult<Value> {
    let mut fields = BTreeMap::from([
        ("field".to_owned(), Value::String(equality.field.clone())),
        ("value".to_owned(), json_to_convex(equality.value.clone())?),
    ]);
    if equality.commit_ts {
        fields.insert("commitTs".to_owned(), Value::Boolean(true));
    }
    Ok(Value::Object(fields))
}

fn encode_bound(bound: &ReadBound) -> RemoteResult<Value> {
    let mut fields = BTreeMap::from([
        ("value".to_owned(), json_to_convex(bound.value.clone())?),
        ("field".to_owned(), Value::String(bound.field.clone())),
        ("inclusive".to_owned(), Value::Boolean(bound.inclusive)),
    ]);
    if bound.commit_ts {
        fields.insert("commitTs".to_owned(), Value::Boolean(true));
    }
    Ok(Value::Object(fields))
}

fn encode_merge_effect(effect: &MergeEffect) -> RemoteResult<Value> {
    let fields = BTreeMap::from([
        (
            "effectId".to_owned(),
            Value::String(effect.effect_id.clone()),
        ),
        ("actorId".to_owned(), Value::String(effect.actor_id.clone())),
        ("table".to_owned(), Value::String(effect.table.clone())),
        ("rowId".to_owned(), Value::String(effect.row_id.clone())),
        ("field".to_owned(), Value::String(effect.field.clone())),
        (
            "kind".to_owned(),
            Value::String(
                match effect.kind {
                    MergeFieldKind::Text => "text",
                    MergeFieldKind::Count => "count",
                    MergeFieldKind::Doc => "doc",
                    MergeFieldKind::Set => "set",
                }
                .to_owned(),
            ),
        ),
        ("payload".to_owned(), Value::Bytes(effect.payload.clone())),
        ("hash".to_owned(), Value::String(effect.hash.clone())),
        ("intent".to_owned(), json_to_convex(effect.intent.clone())?),
    ]);
    Ok(Value::Object(fields))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(bytes);
    codec::hex(&hash.finalize())
}

pub fn decode_envelope(json: &str) -> RemoteResult<PushEnvelope> {
    let value: serde_json::Value = serde_json::from_str(json)
        .map_err(|error| RemoteError::Protocol(format!("push envelope was not JSON: {error}")))?;
    let fields = json_object(&value, "push envelope")?;
    exact_json_fields(
        fields,
        &[
            "mutationId",
            "commitSeq",
            "clientRuntime",
            "functionName",
            "resultHash",
            "idPaths",
            "mutationTime",
            "randomSeed",
            "localInserts",
            "localSchedules",
            "inserts",
            "reads",
            "schedules",
            "uploads",
            "afterImages",
            "merge",
            "revisionCheckpoints",
        ],
        &["args", "replayId", "logicalFingerprint"],
        "push envelope",
    )?;
    let local_inserts = json_string_array(fields.get("localInserts"), "localInserts")?;
    let runtime =
        decode_runtime(fields.get("clientRuntime").ok_or_else(|| {
            RemoteError::Protocol("push envelope missing clientRuntime".to_owned())
        })?)?;
    let mutation_id = json_string(fields, "mutationId")?;
    let replay_id = fields
        .get("replayId")
        .map(|_| json_string(fields, "replayId"))
        .transpose()?
        .unwrap_or_else(|| mutation_id.clone());
    let stored_fingerprint = fields
        .get("logicalFingerprint")
        .map(|_| json_string(fields, "logicalFingerprint"))
        .transpose()?
        .unwrap_or(logical_envelope_fingerprint(&value)?);
    Ok(PushEnvelope {
        mutation_id,
        replay_id,
        logical_fingerprint: stored_fingerprint,
        commit_seq: json_i64(fields, "commitSeq")?,
        runtime,
        function: json_string(fields, "functionName")?,
        args: fields
            .get("args")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        result_hash: json_string(fields, "resultHash")?,
        id_paths: json_string_array(fields.get("idPaths"), "idPaths")?,
        mutation_time_hlc: json_number(fields, "mutationTime")?,
        rng_seed: json_string(fields, "randomSeed")?,
        id_allocations: local_inserts,
        local_schedule_ids: json_string_array(fields.get("localSchedules"), "localSchedules")?,
        inserts: json_array(fields, "inserts")?
            .iter()
            .map(decode_insert_ref)
            .collect::<RemoteResult<Vec<_>>>()?,
        read_set: json_array(fields, "reads")?
            .iter()
            .map(decode_read_witness)
            .collect::<RemoteResult<Vec<_>>>()?,
        schedules: json_array(fields, "schedules")?
            .iter()
            .map(decode_schedule_ref)
            .collect::<RemoteResult<Vec<_>>>()?,
        uploads: json_array(fields, "uploads")?
            .iter()
            .map(decode_upload_ref)
            .collect::<RemoteResult<Vec<_>>>()?,
        after_images: json_array(fields, "afterImages")?
            .iter()
            .map(decode_revision_candidate)
            .collect::<RemoteResult<Vec<_>>>()?,
        merge: json_array(fields, "merge")?
            .iter()
            .map(decode_merge_effect)
            .collect::<RemoteResult<Vec<_>>>()?,
        revision_checkpoints: json_array(fields, "revisionCheckpoints")?
            .iter()
            .map(decode_revision_checkpoint)
            .collect::<RemoteResult<Vec<_>>>()?,
    })
}

fn logical_envelope_fingerprint(value: &serde_json::Value) -> RemoteResult<String> {
    let mut logical = value.clone();
    let fields = logical
        .as_object_mut()
        .ok_or_else(|| RemoteError::Protocol("push envelope was not an object".to_owned()))?;
    fields.remove("replayId");
    fields.remove("logicalFingerprint");
    let encoded = serde_json::to_vec(&logical).map_err(|error| {
        RemoteError::Protocol(format!(
            "logical push envelope could not be encoded: {error}"
        ))
    })?;
    Ok(sha256_hex(&encoded))
}

fn decode_revision_checkpoint(value: &serde_json::Value) -> RemoteResult<RevisionCheckpoint> {
    let fields = json_object(value, "revision checkpoint")?;
    exact_json_fields(
        fields,
        &["ordinal", "operation", "rowId", "table", "snapshots"],
        &[],
        "revision checkpoint",
    )?;
    Ok(RevisionCheckpoint {
        ordinal: json_usize(fields, "ordinal")?,
        operation: match json_string(fields, "operation")?.as_str() {
            "create" => RevisionCheckpointOperation::Create,
            "retain" => RevisionCheckpointOperation::Retain,
            _ => {
                return Err(RemoteError::Protocol(
                    "invalid revision checkpoint operation".to_owned(),
                ));
            }
        },
        row_id: json_string(fields, "rowId")?,
        table: json_string(fields, "table")?,
        snapshots: json_array(fields, "snapshots")?
            .iter()
            .map(|value| {
                let snapshot = json_object(value, "revision merge snapshot")?;
                exact_json_fields(
                    snapshot,
                    &["field", "kind", "bytes", "hash"],
                    &[],
                    "revision merge snapshot",
                )?;
                let kind = MergeFieldKind::parse_wire(&json_string(snapshot, "kind")?).ok_or_else(
                    || RemoteError::Protocol("invalid revision merge snapshot kind".to_owned()),
                )?;
                Ok(storage::MergeMaterialization {
                    field: json_string(snapshot, "field")?,
                    kind,
                    bytes: json_bytes(snapshot.get("bytes"), "bytes")?,
                    hash: json_string(snapshot, "hash")?,
                })
            })
            .collect::<RemoteResult<Vec<_>>>()?,
    })
}

fn decode_runtime(value: &serde_json::Value) -> RemoteResult<RuntimeWireIdentity> {
    let fields = json_object(value, "runtime identity")?;
    let schema_hash = json_string(fields, "schemaHash")?;
    let module_graph_hash = json_string(fields, "moduleGraphHash")?;
    Ok(RuntimeWireIdentity {
        schema_hash,
        module_graph_hash,
        contract_id: fields
            .get("contractId")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                RemoteError::Protocol("runtime identity contractId must be a string".to_owned())
            })?,
    })
}

fn decode_revision_candidate(value: &serde_json::Value) -> RemoteResult<RevisionCandidate> {
    let fields = json_object(value, "revision candidate")?;
    let content = match json_string(fields, "content")?.as_str() {
        "value" => RevisionContent::Value(fields.get("value").cloned().ok_or_else(|| {
            RemoteError::Protocol("value revision candidate missing value".to_owned())
        })?),
        "deleted" if fields.contains_key("value") => {
            return Err(RemoteError::Protocol(
                "deleted revision candidate cannot contain value".to_owned(),
            ));
        }
        "deleted" => RevisionContent::Deleted,
        other => {
            return Err(RemoteError::Protocol(format!(
                "unknown revision candidate content: {other}"
            )));
        }
    };
    let expected = match &content {
        // Device runtime has always recorded the local creation time in its durable after-image.
        // It is provenance, not a hosted document field; validate and deliberately omit it from
        // the typed request that is sent to the current server contract.
        RevisionContent::Value(_) => {
            ["content", "creationTime", "rowId", "table", "value"].as_slice()
        }
        RevisionContent::Deleted => ["content", "rowId", "table"].as_slice(),
    };
    if fields.len() != expected.len() || fields.keys().any(|key| !expected.contains(&key.as_str()))
    {
        return Err(RemoteError::Protocol(
            "revision candidate contains unknown fields".to_owned(),
        ));
    }
    if matches!(content, RevisionContent::Value(_)) {
        let creation_time = json_number(fields, "creationTime")?;
        if !creation_time.is_finite() || creation_time < 0.0 {
            return Err(RemoteError::Protocol(
                "revision candidate creationTime must be a finite nonnegative number".to_owned(),
            ));
        }
    }
    Ok(RevisionCandidate {
        table: json_string(fields, "table")?,
        row_id: json_string(fields, "rowId")?,
        content,
    })
}

fn decode_insert_ref(value: &serde_json::Value) -> RemoteResult<InsertRef> {
    let fields = json_object(value, "insert reference")?;
    exact_json_fields(
        fields,
        &["mutationId", "ordinal", "table"],
        &[],
        "insert reference",
    )?;
    Ok(InsertRef {
        mutation_id: json_string(fields, "mutationId")?,
        ordinal: json_usize(fields, "ordinal")?,
        table: json_string(fields, "table")?,
    })
}

fn decode_schedule_ref(value: &serde_json::Value) -> RemoteResult<ScheduleRef> {
    let fields = json_object(value, "schedule reference")?;
    exact_json_fields(
        fields,
        &["mutationId", "ordinal"],
        &[],
        "schedule reference",
    )?;
    Ok(ScheduleRef {
        mutation_id: json_string(fields, "mutationId")?,
        ordinal: json_usize(fields, "ordinal")?,
    })
}

fn decode_upload_ref(value: &serde_json::Value) -> RemoteResult<UploadRef> {
    let fields = json_object(value, "upload reference")?;
    exact_json_fields(fields, &["mutationId", "ordinal"], &[], "upload reference")?;
    Ok(UploadRef {
        mutation_id: json_string(fields, "mutationId")?,
        ordinal: json_usize(fields, "ordinal")?,
    })
}

fn decode_read_witness(value: &serde_json::Value) -> RemoteResult<BaseVersion> {
    let fields = json_object(value, "read witness")?;
    match json_string(fields, "kind")?.as_str() {
        "point" => {
            exact_json_fields(
                fields,
                &["kind", "table", "rowId", "plainHash", "merge"],
                &[],
                "point read witness",
            )?;
            Ok(BaseVersion::Point {
                table: json_string(fields, "table")?,
                id: json_string(fields, "rowId")?,
                version: 0.0,
                content_hash: json_string(fields, "plainHash")?,
                merge: json_array(fields, "merge")?
                    .iter()
                    .map(decode_merge_read_witness)
                    .collect::<RemoteResult<Vec<_>>>()?,
            })
        }
        "range" => {
            exact_json_fields(
                fields,
                &[
                    "kind",
                    "table",
                    "index",
                    "equality",
                    "order",
                    "membersHash",
                    "members",
                    "memberHashes",
                ],
                &["limit", "lower", "upper"],
                "range read witness",
            )?;
            Ok(BaseVersion::Range(Box::new(RangeVersion {
                table: json_string(fields, "table")?,
                index: json_string(fields, "index")?,
                equality: json_array(fields, "equality")?
                    .iter()
                    .map(decode_read_equality)
                    .collect::<RemoteResult<Vec<_>>>()?,
                limit: fields
                    .get("limit")
                    .map(|_| json_usize(fields, "limit"))
                    .transpose()?,
                lower: decode_bound(fields.get("lower"))?,
                upper: decode_bound(fields.get("upper"))?,
                order: match json_string(fields, "order")?.as_str() {
                    "asc" => Order::Asc,
                    "desc" => Order::Desc,
                    _ => {
                        return Err(RemoteError::Protocol(
                            "invalid range witness order".to_owned(),
                        ));
                    }
                },
                members_hash: json_string(fields, "membersHash")?,
                members: required_json_string_array(fields, "members")?,
                member_hashes: required_json_string_array(fields, "memberHashes")?,
            })))
        }
        kind => Err(RemoteError::Protocol(format!(
            "invalid read witness kind {kind}"
        ))),
    }
}

fn decode_merge_read_witness(value: &serde_json::Value) -> RemoteResult<MergeReadWitness> {
    let fields = json_object(value, "merge read witness")?;
    exact_json_fields(
        fields,
        &["field", "epoch"],
        &["cursor"],
        "merge read witness",
    )?;
    Ok(MergeReadWitness {
        field: json_string(fields, "field")?,
        epoch: json_i64(fields, "epoch")?,
        cursor: fields
            .get("cursor")
            .map(|_| json_string(fields, "cursor"))
            .transpose()?,
    })
}

fn decode_read_equality(value: &serde_json::Value) -> RemoteResult<ReadEquality> {
    let fields = json_object(value, "read equality")?;
    exact_json_fields(fields, &["field", "value"], &["commitTs"], "read equality")?;
    Ok(ReadEquality {
        field: json_string(fields, "field")?,
        value: fields
            .get("value")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        commit_ts: optional_true(fields, "commitTs", "read equality")?,
    })
}

fn decode_bound(value: Option<&serde_json::Value>) -> RemoteResult<Option<ReadBound>> {
    let Some(value) = value else { return Ok(None) };
    let fields = json_object(value, "read bound")?;
    exact_json_fields(
        fields,
        &["field", "value", "inclusive"],
        &["commitTs"],
        "read bound",
    )?;
    Ok(Some(ReadBound {
        field: json_string(fields, "field")?,
        value: fields
            .get("value")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
        inclusive: fields
            .get("inclusive")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| RemoteError::Protocol("read bound missing inclusive".to_owned()))?,
        commit_ts: optional_true(fields, "commitTs", "read bound")?,
    }))
}

fn optional_true(
    fields: &serde_json::Map<String, serde_json::Value>,
    field: &str,
    context: &str,
) -> RemoteResult<bool> {
    match fields.get(field) {
        None => Ok(false),
        Some(serde_json::Value::Bool(true)) => Ok(true),
        Some(_) => Err(RemoteError::Protocol(format!(
            "{context} {field} must be a boolean"
        ))),
    }
}

fn decode_merge_effect(value: &serde_json::Value) -> RemoteResult<MergeEffect> {
    let fields = json_object(value, "merge effect")?;
    let kind = MergeFieldKind::parse_wire(&json_string(fields, "kind")?)
        .ok_or_else(|| RemoteError::Protocol("invalid merge effect kind".to_owned()))?;
    let payload = json_bytes(fields.get("payload"), "payload")?;
    let hash = json_string(fields, "hash")?;
    let actual = sha256_hex(&payload);
    if hash != actual {
        return Err(RemoteError::Protocol(
            "merge effect payload hash does not match its causal bytes".to_owned(),
        ));
    }
    Ok(MergeEffect {
        effect_id: json_string(fields, "effectId")?,
        actor_id: exact_actor_id(json_string(fields, "actorId")?)?,
        table: json_string(fields, "table")?,
        row_id: json_string(fields, "rowId")?,
        field: json_string(fields, "field")?,
        kind,
        payload,
        hash,
        intent: fields
            .get("intent")
            .cloned()
            .ok_or_else(|| RemoteError::Protocol("merge effect missing intent".to_owned()))?,
        base_seq: 0,
        projection: serde_json::Value::Null,
        projection_hash: String::new(),
    })
}

fn exact_actor_id(value: String) -> RemoteResult<String> {
    let actor = value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && value.bytes().any(|byte| byte != b'0');
    if !actor {
        return Err(RemoteError::Protocol(
            "merge effect actorId must be a nonzero lowercase 32-hex actor".to_owned(),
        ));
    }
    Ok(value)
}

pub fn decode_push_response(value: &Value) -> RemoteResult<PushResponse> {
    let Value::Object(fields) = value else {
        return Err(RemoteError::Protocol(
            "embedded:push result must be an object".to_owned(),
        ));
    };
    let field = |name: &'static str| {
        fields
            .get(name)
            .ok_or_else(|| RemoteError::Protocol(format!("embedded:push result missing {name}")))
    };
    let outcome_raw = codec::expect_string(field("outcome")?, "outcome")?;
    let outcome = PushOutcome::parse(&outcome_raw).ok_or_else(|| {
        RemoteError::Protocol(format!(
            "embedded:push returned invalid outcome {outcome_raw}"
        ))
    })?;
    let (required_payload, forbidden_payload) = match outcome {
        PushOutcome::Applied => ("result", "error"),
        PushOutcome::Conflict | PushOutcome::Rejected | PushOutcome::Rebase => ("error", "result"),
    };
    if !fields.contains_key(required_payload) || fields.contains_key(forbidden_payload) {
        return Err(RemoteError::Protocol(format!(
            "embedded:push {outcome_raw} settlement requires {required_payload} and forbids {forbidden_payload}"
        )));
    }
    let allowed = [
        "authoritative",
        "merge",
        "error",
        "inserts",
        "mutationId",
        "outcome",
        "result",
        "revisions",
        "schedules",
        "uploads",
    ];
    if fields.keys().any(|key| !allowed.contains(&key.as_str())) {
        return Err(RemoteError::Protocol(
            "embedded:push settlement contains unknown fields".to_owned(),
        ));
    }
    let inserts = decode_push_array(fields, "inserts", decode_settled_insert)?;
    let schedules = decode_push_array(fields, "schedules", decode_settled_schedule)?;
    let uploads = decode_push_array(fields, "uploads", decode_settled_upload)?;
    let revisions = decode_push_array(fields, "revisions", decode_settled_revision)?;
    let merge = decode_push_array(fields, "merge", decode_settled_merge)?;
    let authoritative = decode_push_array(fields, "authoritative", decode_authoritative_change)?;
    let (verdict, reason) = match outcome {
        PushOutcome::Applied => (PushVerdict::Applied, None),
        PushOutcome::Conflict | PushOutcome::Rejected | PushOutcome::Rebase => {
            decode_push_failure(outcome, field("error")?)?
        }
    };
    Ok(PushResponse {
        mutation_id: codec::expect_string(field("mutationId")?, "mutationId")?,
        verdict,
        reason,
        inserts,
        schedules,
        uploads,
        revisions,
        merge,
        authoritative,
    })
}

/// Longest rejection reason accepted from the deployment; the rest is dropped on decode.
const PUSH_REASON_MAX: usize = 512;

/// Decode the closed replay failure shape. The only fields are `code` and, for a rejection, a
/// bounded `reason`, so arbitrary application text enters the native/public transport only as
/// that one truncated diagnostic and never as part of the durable disposition.
fn decode_push_failure(
    outcome: PushOutcome,
    value: &Value,
) -> RemoteResult<(PushVerdict, Option<String>)> {
    let Value::Object(fields) = value else {
        return Err(RemoteError::Protocol(
            "embedded:push settlement error must be an object".to_owned(),
        ));
    };
    let reason_allowed = matches!(outcome, PushOutcome::Rejected | PushOutcome::Conflict);
    if fields
        .keys()
        .any(|key| key != "code" && !(reason_allowed && key == "reason"))
    {
        return Err(RemoteError::Protocol(
            "embedded:push settlement error contains unknown fields".to_owned(),
        ));
    }
    let code = fields
        .get("code")
        .ok_or_else(|| {
            RemoteError::Protocol("embedded:push settlement error missing code".to_owned())
        })
        .and_then(|value| codec::expect_string(value, "error.code"))?;
    let reason = fields
        .get("reason")
        .map(|value| codec::expect_string(value, "error.reason"))
        .transpose()?
        .map(|reason| reason.chars().take(PUSH_REASON_MAX).collect::<String>());
    match outcome {
        PushOutcome::Conflict if code == "EMBEDDED_CONFLICT" => Ok((PushVerdict::Conflict, reason)),
        PushOutcome::Rejected => RejectionCode::parse(&code)
            .map(|code| (PushVerdict::Rejected(code), reason))
            .ok_or_else(|| {
                RemoteError::Protocol(
                    "embedded:push rejected settlement has invalid error code".to_owned(),
                )
            }),
        PushOutcome::Rebase if code == "EMBEDDED_REBASE" => Ok((PushVerdict::Rebase, None)),
        PushOutcome::Applied => Err(RemoteError::Protocol(
            "embedded:push applied settlement cannot carry an error".to_owned(),
        )),
        PushOutcome::Conflict | PushOutcome::Rebase => Err(RemoteError::Protocol(
            "embedded:push settlement error code does not match its outcome".to_owned(),
        )),
    }
}

fn decode_settled_revision(value: &Value) -> RemoteResult<storage::SettledRevision> {
    let Value::Object(fields) = value else {
        return Err(RemoteError::Protocol(
            "embedded:push revision settlement must be an object".to_owned(),
        ));
    };
    let field = |name: &'static str| {
        fields.get(name).ok_or_else(|| {
            RemoteError::Protocol(format!("embedded:push revision settlement missing {name}"))
        })
    };
    if fields
        .keys()
        .any(|key| !["revId", "rowId", "table"].contains(&key.as_str()))
    {
        return Err(RemoteError::Protocol(
            "embedded:push revision settlement contains unknown fields".to_owned(),
        ));
    }
    Ok(storage::SettledRevision {
        table: codec::expect_string(field("table")?, "table")?,
        row_id: codec::expect_string(field("rowId")?, "rowId")?,
        rev_id: codec::expect_string(field("revId")?, "revId")?,
    })
}

fn decode_settled_merge(value: &Value) -> RemoteResult<storage::SettledMerge> {
    let Value::Object(fields) = value else {
        return Err(RemoteError::Protocol(
            "embedded:push merge settlement must be an object".to_owned(),
        ));
    };
    let field = |name: &'static str| {
        fields.get(name).ok_or_else(|| {
            RemoteError::Protocol(format!("embedded:push merge settlement missing {name}"))
        })
    };
    let kind = codec::expect_string(field("kind")?, "kind")?;
    Ok(storage::SettledMerge {
        effect_id: codec::expect_string(field("effectId")?, "effectId")?,
        table: codec::expect_string(field("table")?, "table")?,
        row_id: codec::expect_string(field("rowId")?, "rowId")?,
        field: codec::expect_string(field("field")?, "field")?,
        kind: storage::MergeFieldKind::parse_wire(&kind).ok_or_else(|| {
            RemoteError::Protocol(format!(
                "embedded:push merge settlement has invalid kind {kind}"
            ))
        })?,
        hash: codec::expect_string(field("hash")?, "hash")?,
    })
}

fn decode_push_array<T>(
    fields: &std::collections::BTreeMap<String, Value>,
    name: &str,
    decode: impl Fn(&Value) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    let Some(Value::Array(values)) = fields.get(name) else {
        return Err(RemoteError::Protocol(format!(
            "embedded:push {name} must be an array"
        )));
    };
    values.iter().map(decode).collect()
}

fn decode_authoritative_change(value: &Value) -> RemoteResult<AuthoritativeChange> {
    let Value::Object(fields) = value else {
        return Err(RemoteError::Protocol(
            "authoritative change must be an object".to_owned(),
        ));
    };
    let field = |name: &'static str| {
        fields
            .get(name)
            .ok_or_else(|| RemoteError::Protocol(format!("authoritative change missing {name}")))
    };
    let table = codec::expect_string(field("table")?, "table")?;
    let row_id = codec::expect_string(field("rowId")?, "rowId")?;
    let plain_hash = codec::expect_string(field("plainHash")?, "plainHash")?;
    match codec::expect_string(field("op")?, "op")?.as_str() {
        "put" => Ok(AuthoritativeChange::Put {
            table,
            row_id,
            fields: serde_json::Value::from(field("fields")?.clone()),
            plain_hash,
        }),
        "del" => Ok(AuthoritativeChange::Delete {
            table,
            row_id,
            plain_hash,
        }),
        operation => Err(RemoteError::Protocol(format!(
            "invalid authoritative operation {operation}"
        ))),
    }
}

fn decode_settled_insert(value: &Value) -> RemoteResult<SettledInsert> {
    let Value::Object(fields) = value else {
        return Err(RemoteError::Protocol(
            "settled insert must be an object".to_owned(),
        ));
    };
    Ok(SettledInsert {
        ordinal: codec::expect_integral_number(
            fields.get("ordinal").ok_or_else(|| {
                RemoteError::Protocol("settled insert missing ordinal".to_owned())
            })?,
            "ordinal",
        )? as usize,
        table: codec::expect_string(
            fields
                .get("table")
                .ok_or_else(|| RemoteError::Protocol("settled insert missing table".to_owned()))?,
            "table",
        )?,
        id: codec::expect_string(
            fields
                .get("id")
                .ok_or_else(|| RemoteError::Protocol("settled insert missing id".to_owned()))?,
            "id",
        )?,
    })
}

fn decode_settled_schedule(value: &Value) -> RemoteResult<SettledSchedule> {
    let Value::Object(fields) = value else {
        return Err(RemoteError::Protocol(
            "settled schedule must be an object".to_owned(),
        ));
    };
    Ok(SettledSchedule {
        ordinal: codec::expect_integral_number(
            fields.get("ordinal").ok_or_else(|| {
                RemoteError::Protocol("settled schedule missing ordinal".to_owned())
            })?,
            "ordinal",
        )? as usize,
        id: codec::expect_string(
            fields
                .get("id")
                .ok_or_else(|| RemoteError::Protocol("settled schedule missing id".to_owned()))?,
            "id",
        )?,
    })
}

fn decode_settled_upload(value: &Value) -> RemoteResult<SettledUpload> {
    let Value::Object(fields) = value else {
        return Err(RemoteError::Protocol(
            "settled upload must be an object".to_owned(),
        ));
    };
    Ok(SettledUpload {
        ordinal: codec::expect_integral_number(
            fields.get("ordinal").ok_or_else(|| {
                RemoteError::Protocol("settled upload missing ordinal".to_owned())
            })?,
            "ordinal",
        )? as usize,
        url: codec::expect_string(
            fields
                .get("url")
                .ok_or_else(|| RemoteError::Protocol("settled upload missing url".to_owned()))?,
            "url",
        )?,
    })
}

fn json_object<'a>(
    value: &'a serde_json::Value,
    name: &str,
) -> RemoteResult<&'a serde_json::Map<String, serde_json::Value>> {
    value
        .as_object()
        .ok_or_else(|| RemoteError::Protocol(format!("{name} must be an object")))
}

fn exact_json_fields(
    fields: &serde_json::Map<String, serde_json::Value>,
    required: &[&str],
    optional: &[&str],
    name: &str,
) -> RemoteResult<()> {
    if required.iter().any(|field| !fields.contains_key(*field)) {
        return Err(RemoteError::Protocol(format!(
            "{name} is missing required fields"
        )));
    }
    if fields
        .keys()
        .any(|field| !required.contains(&field.as_str()) && !optional.contains(&field.as_str()))
    {
        return Err(RemoteError::Protocol(format!(
            "{name} contains unknown fields"
        )));
    }
    Ok(())
}

fn required_json_string_array(
    fields: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> RemoteResult<Vec<String>> {
    json_array(fields, name)?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| RemoteError::Protocol(format!("{name} entries must be strings")))
        })
        .collect()
}

fn json_array<'a>(
    fields: &'a serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> RemoteResult<&'a Vec<serde_json::Value>> {
    fields
        .get(name)
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| RemoteError::Protocol(format!("{name} must be an array")))
}

fn json_string(
    fields: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> RemoteResult<String> {
    fields
        .get(name)
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| RemoteError::Protocol(format!("{name} must be a string")))
}

fn json_number(
    fields: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> RemoteResult<f64> {
    fields
        .get(name)
        .and_then(serde_json::Value::as_f64)
        .ok_or_else(|| RemoteError::Protocol(format!("{name} must be a number")))
}

fn json_i64(fields: &serde_json::Map<String, serde_json::Value>, name: &str) -> RemoteResult<i64> {
    let value = json_number(fields, name)?;
    if !value.is_finite()
        || value.fract() != 0.0
        || value < i64::MIN as f64
        || value > i64::MAX as f64
    {
        return Err(RemoteError::Protocol(format!("{name} must be an integer")));
    }
    Ok(value as i64)
}

fn json_usize(
    fields: &serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> RemoteResult<usize> {
    let value = json_i64(fields, name)?;
    usize::try_from(value).map_err(|_| RemoteError::Protocol(format!("{name} must be nonnegative")))
}

fn json_string_array(value: Option<&serde_json::Value>, name: &str) -> RemoteResult<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    value
        .as_array()
        .ok_or_else(|| RemoteError::Protocol(format!("{name} must be an array")))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| RemoteError::Protocol(format!("{name} entries must be strings")))
        })
        .collect()
}

fn json_bytes(value: Option<&serde_json::Value>, name: &str) -> RemoteResult<Vec<u8>> {
    match Value::try_from(value.cloned().unwrap_or(serde_json::Value::Null)) {
        Ok(Value::Bytes(bytes)) => Ok(bytes),
        _ => Err(RemoteError::Protocol(format!(
            "{name} must be Convex bytes"
        ))),
    }
}

fn json_to_convex(value: serde_json::Value) -> RemoteResult<Value> {
    Value::try_from(value)
        .map_err(|error| RemoteError::Protocol(format!("invalid push value: {error}")))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use convex::Value;
    use storage::{BaseVersion, MergeReadWitness, PushVerdict, RejectionCode, RuntimeWireIdentity};

    use super::{decode_envelope, decode_push_response, mutation_args, progress_args, RemoteError};

    fn envelope_with_after_images(after_images: &serde_json::Value) -> String {
        serde_json::json!({
            "mutationId": "m1",
            "commitSeq": 1,
            "clientRuntime": {
                "schemaHash": "local",
                "moduleGraphHash": "local",
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            },
            "functionName": "documents:write",
            "args": {},
            "resultHash": "result",
            "idPaths": [],
            "mutationTime": 1,
            "randomSeed": "seed",
            "localInserts": [],
            "localSchedules": [],
            "inserts": [],
            "reads": [],
            "schedules": [],
            "uploads": [],
            "afterImages": after_images,
            "merge": [],
            "revisionCheckpoints": [],
        })
        .to_string()
    }

    fn envelope_with_merge(actor_id: &str) -> String {
        // Empty payload bytes, so the hash is the SHA-256 of nothing and the fixture needs no
        // crypto of its own; the peer id is the only thing under test here.
        let base = envelope_with_after_images(&serde_json::json!([]));
        let mut value: serde_json::Value = serde_json::from_str(&base).expect("parse envelope");
        value["merge"] = serde_json::json!([{
            "effectId": "e1",
            "actorId": actor_id,
            "table": "documents",
            "rowId": "documents|1",
            "field": "body",
            "kind": "text",
            "epoch": 0,
            "hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "payload": { "$bytes": "" },
            "intent": { "type": "operation" },
        }]);
        value.to_string()
    }

    #[test]
    fn canonical_actor_id_survives_a_push_envelope() {
        decode_envelope(&envelope_with_merge(storage::field::SEED_ACTOR_ID))
            .expect("the reserved seed actor decodes");
    }

    #[test]
    fn numeric_actor_id_is_rejected() {
        assert!(decode_envelope(&envelope_with_merge("7")).is_err());
    }

    #[test]
    fn uppercase_actor_id_is_rejected() {
        assert!(decode_envelope(&envelope_with_merge("AABBCCDDEEFF00112233445566778899")).is_err());
    }

    #[test]
    fn zero_actor_id_is_rejected() {
        assert!(decode_envelope(&envelope_with_merge("00000000000000000000000000000000")).is_err());
    }

    #[test]
    fn retired_peer_id_field_is_rejected() {
        let mut envelope: serde_json::Value =
            serde_json::from_str(&envelope_with_merge("00000000000000000000000000000001"))
                .expect("parse envelope");
        let effect = envelope["merge"][0]
            .as_object_mut()
            .expect("merge effect object");
        let actor = effect.remove("actorId").expect("actor id");
        effect.insert("peerId".to_owned(), actor);
        assert!(decode_envelope(&envelope.to_string()).is_err());
    }

    #[test]
    fn present_after_images_array_decodes() {
        let json = envelope_with_after_images(&serde_json::json!([]));
        assert!(decode_envelope(&json).is_ok());
    }

    #[test]
    fn unknown_argument_reference_field_is_rejected() {
        let mut value: serde_json::Value =
            serde_json::from_str(&envelope_with_after_images(&serde_json::json!([]))).unwrap();
        value["argRefs"] = serde_json::json!([]);
        let error = decode_envelope(&value.to_string()).unwrap_err();
        assert!(matches!(error, RemoteError::Protocol(_)), "{error:?}");
    }

    #[test]
    fn populated_after_image_is_validated_then_omitted_from_dispatch() {
        let json = envelope_with_after_images(&serde_json::json!([{
            "content": "value",
            "table": "documents",
            "rowId": "local",
            "value": { "title": "draft" },
            "creationTime": 1,
        }]));
        let envelope = decode_envelope(&json).unwrap();
        let args = mutation_args(&envelope, "00000000000000000000000000000001", 0).unwrap();
        let Value::Object(request) = &args["request"] else {
            panic!("request must be an object");
        };
        let Value::Array(after_images) = &request["afterImages"] else {
            panic!("afterImages must be an array");
        };
        let Value::Object(after_image) = &after_images[0] else {
            panic!("after image must be an object");
        };
        assert!(!after_image.contains_key("creationTime"));
    }

    #[test]
    fn mutation_request_carries_only_replica_progress_identity() {
        let envelope =
            decode_envelope(&envelope_with_after_images(&serde_json::json!([]))).unwrap();
        let args = mutation_args(&envelope, "00000000000000000000000000000001", 0).unwrap();
        let Value::Object(request) = &args["request"] else {
            panic!("request must be an object");
        };
        assert_eq!(
            request.get("replicaId"),
            Some(&Value::String(
                "00000000000000000000000000000001".to_owned()
            ))
        );
        assert_eq!(
            request.get("commitSeq"),
            Some(&Value::Int64(envelope.commit_seq))
        );
        assert_eq!(request.get("consumedSeq"), Some(&Value::Int64(0)));
        assert!(!request.contains_key("clientId"));
        assert!(!request.contains_key("acknowledgeReplayId"));
    }

    #[test]
    fn mutation_request_refuses_noncanonical_replica_progress() {
        let envelope =
            decode_envelope(&envelope_with_after_images(&serde_json::json!([]))).unwrap();
        assert!(mutation_args(&envelope, "01", 0).is_err());
        assert!(mutation_args(&envelope, "00000000000000000000000000000001", -1).is_err());
        assert!(mutation_args(
            &envelope,
            "00000000000000000000000000000001",
            envelope.commit_seq,
        )
        .is_err());
    }

    #[test]
    fn progress_request_carries_the_current_runtime_contract() {
        let runtime = RuntimeWireIdentity {
            schema_hash: "local".to_owned(),
            module_graph_hash: "local".to_owned(),
            contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
        };
        let args = progress_args("00000000000000000000000000000001", 7, &runtime).unwrap();
        let Value::Object(request) = &args["request"] else {
            panic!("request must be an object");
        };
        assert_eq!(
            request.get("kind"),
            Some(&Value::String("progress".to_owned()))
        );
        assert_eq!(request.get("consumedSeq"), Some(&Value::Int64(7)));
        assert!(!request.contains_key("replayId"));
        assert_eq!(
            request.get("runtime"),
            Some(&Value::Object(BTreeMap::from([
                ("schemaHash".to_owned(), Value::String("local".to_owned())),
                (
                    "moduleGraphHash".to_owned(),
                    Value::String("local".to_owned()),
                ),
                (
                    "contractId".to_owned(),
                    Value::String(storage::CURRENT_WIRE_CONTRACT_ID.to_owned()),
                ),
            ])))
        );
    }

    #[test]
    fn missing_after_images_is_rejected() {
        let mut value: serde_json::Value =
            serde_json::from_str(&envelope_with_after_images(&serde_json::json!([]))).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .remove("afterImages")
            .unwrap();
        let error = decode_envelope(&value.to_string()).unwrap_err();
        assert!(matches!(error, RemoteError::Protocol(_)), "{error:?}");
    }

    #[test]
    fn mistyped_after_images_is_rejected() {
        let json = envelope_with_after_images(&serde_json::json!(7));
        let error = decode_envelope(&json).unwrap_err();
        assert!(matches!(error, RemoteError::Protocol(_)), "{error:?}");
    }

    #[test]
    fn commit_timestamp_witness_flag_round_trips_as_ordinary_convex_values() {
        let mut value: serde_json::Value =
            serde_json::from_str(&envelope_with_after_images(&serde_json::json!([]))).unwrap();
        value["reads"] = serde_json::json!([{
            "kind": "range",
            "table": "issues",
            "index": "by_stamp",
            "equality": [{
                "field": "stamp",
                "value": { "$integer": "/////////38=" },
                "commitTs": true,
            }],
            "lower": {
                "field": "stamp",
                "value": { "$integer": "/////////38=" },
                "inclusive": true,
                "commitTs": true,
            },
            "order": "asc",
            "membersHash": "members",
            "members": [],
            "memberHashes": [],
        }]);

        let envelope = decode_envelope(&value.to_string()).unwrap();
        let BaseVersion::Range(range) = &envelope.read_set[0] else {
            panic!("expected range witness");
        };
        assert!(range.equality[0].commit_ts);
        assert!(range.lower.as_ref().unwrap().commit_ts);

        let encoded = mutation_args(&envelope, "00000000000000000000000000000001", 0).unwrap();
        let Value::Object(request) = &encoded["request"] else {
            panic!("request must be an object");
        };
        let Value::Array(reads) = &request["reads"] else {
            panic!("reads must be an array");
        };
        let Value::Object(range) = &reads[0] else {
            panic!("range must be an object");
        };
        let Value::Array(equality) = &range["equality"] else {
            panic!("equality must be an array");
        };
        let Value::Object(equality) = &equality[0] else {
            panic!("equality must be an object");
        };
        assert_eq!(equality["commitTs"], Value::Boolean(true));
        assert_eq!(equality["value"], Value::Int64(i64::MAX));
    }

    #[test]
    fn point_witness_carries_declared_merge_fields_and_omits_an_unknown_cursor() {
        let mut value: serde_json::Value =
            serde_json::from_str(&envelope_with_after_images(&serde_json::json!([]))).unwrap();
        value["reads"] = serde_json::json!([
            {
                "kind": "point",
                "table": "documents",
                "rowId": "documents|1",
                "plainHash": "plain:documents",
                "merge": [
                    { "field": "body", "epoch": 3, "cursor": "cursor:9" },
                    { "field": "votes", "epoch": 0 },
                ],
            },
            {
                "kind": "point",
                "table": "plain",
                "rowId": "plain|1",
                "plainHash": "plain:plain",
                "merge": [],
            },
        ]);

        let envelope = decode_envelope(&value.to_string()).unwrap();
        let BaseVersion::Point { merge, .. } = &envelope.read_set[0] else {
            panic!("expected point witness");
        };
        assert_eq!(
            merge,
            &[
                MergeReadWitness {
                    field: "body".to_owned(),
                    epoch: 3,
                    cursor: Some("cursor:9".to_owned()),
                },
                MergeReadWitness {
                    field: "votes".to_owned(),
                    epoch: 0,
                    cursor: None,
                },
            ]
        );

        let encoded = mutation_args(&envelope, "00000000000000000000000000000001", 0).unwrap();
        let Value::Object(request) = &encoded["request"] else {
            panic!("request must be an object");
        };
        let Value::Array(reads) = &request["reads"] else {
            panic!("reads must be an array");
        };
        let Value::Object(document) = &reads[0] else {
            panic!("point witness must be an object");
        };
        assert_eq!(
            document["merge"],
            Value::Array(vec![
                Value::Object(BTreeMap::from([
                    ("field".to_owned(), Value::String("body".to_owned())),
                    ("epoch".to_owned(), Value::Float64(3.0)),
                    ("cursor".to_owned(), Value::String("cursor:9".to_owned())),
                ])),
                Value::Object(BTreeMap::from([
                    ("field".to_owned(), Value::String("votes".to_owned())),
                    ("epoch".to_owned(), Value::Float64(0.0)),
                ])),
            ])
        );
        let Value::Object(plain) = &reads[1] else {
            panic!("point witness must be an object");
        };
        assert_eq!(plain["merge"], Value::Array(Vec::new()));
    }

    #[test]
    fn point_witness_rejects_a_null_merge_cursor() {
        let mut value: serde_json::Value =
            serde_json::from_str(&envelope_with_after_images(&serde_json::json!([]))).unwrap();
        value["reads"] = serde_json::json!([{
            "kind": "point",
            "table": "documents",
            "rowId": "documents|1",
            "plainHash": "plain:documents",
            "merge": [{ "field": "body", "epoch": 1, "cursor": null }],
        }]);
        let error = decode_envelope(&value.to_string()).unwrap_err();
        assert!(matches!(error, RemoteError::Protocol(_)), "{error:?}");
    }

    fn failure_response(outcome: &str, error: &serde_json::Value) -> Value {
        Value::try_from(serde_json::json!({
            "mutationId": "m1",
            "outcome": outcome,
            "error": error,
            "inserts": [],
            "schedules": [],
            "uploads": [],
            "revisions": [],
            "merge": [],
            "authoritative": [],
        }))
        .expect("test response is a Convex value")
    }

    #[test]
    fn structured_push_failure_codes_decode_to_closed_verdicts() {
        let cases = [
            (
                "conflict",
                serde_json::json!({ "code": "EMBEDDED_CONFLICT" }),
                PushVerdict::Conflict,
            ),
            (
                "rejected",
                serde_json::json!({ "code": "EMBEDDED_REJECTED" }),
                PushVerdict::Rejected(RejectionCode::Rejected),
            ),
            (
                "rejected",
                serde_json::json!({ "code": "EMBEDDED_DIVERGENCE" }),
                PushVerdict::Rejected(RejectionCode::Divergence),
            ),
            (
                "rebase",
                serde_json::json!({ "code": "EMBEDDED_REBASE" }),
                PushVerdict::Rebase,
            ),
        ];

        for (outcome, error, expected) in cases {
            let decoded = decode_push_response(&failure_response(outcome, &error))
                .expect("closed error code should decode");
            assert_eq!(decoded.verdict, expected);
        }
    }

    #[test]
    fn a_rejection_reason_is_carried_bounded_and_only_for_rejections() {
        let long = "x".repeat(2_000);
        let decoded = decode_push_response(&failure_response(
            "rejected",
            &serde_json::json!({ "code": "EMBEDDED_REJECTED", "reason": long }),
        ))
        .expect("a rejection reason decodes");
        assert_eq!(
            decoded.verdict,
            PushVerdict::Rejected(RejectionCode::Rejected)
        );
        assert_eq!(
            decoded.reason.as_deref().map(str::len),
            Some(super::PUSH_REASON_MAX)
        );

        let decoded = decode_push_response(&failure_response(
            "rejected",
            &serde_json::json!({ "code": "EMBEDDED_DIVERGENCE" }),
        ))
        .expect("a reason is optional");
        assert_eq!(decoded.reason, None);
    }

    #[test]
    fn malformed_or_unknown_push_failure_codes_are_rejected() {
        let cases = [
            ("conflict", serde_json::json!("not an object")),
            ("conflict", serde_json::json!({})),
            ("conflict", serde_json::json!({ "code": 7 })),
            (
                "conflict",
                serde_json::json!({ "code": "EMBEDDED_REJECTED" }),
            ),
            (
                "rejected",
                serde_json::json!({ "code": "EMBEDDED_CONFLICT" }),
            ),
            ("rebase", serde_json::json!({ "code": "EMBEDDED_CONFLICT" })),
            ("rejected", serde_json::json!({ "code": "CUT4_SEED" })),
            (
                "rejected",
                serde_json::json!({ "code": "EMBEDDED_REJECTED", "reason": 7 }),
            ),
            (
                "conflict",
                serde_json::json!({ "code": "EMBEDDED_CONFLICT", "reason": 7 }),
            ),
            (
                "rebase",
                serde_json::json!({ "code": "EMBEDDED_REBASE", "reason": "not for rebases" }),
            ),
            (
                "rejected",
                serde_json::json!({ "code": "EMBEDDED_REJECTED", "detail": "nope" }),
            ),
        ];

        for (outcome, error) in cases {
            assert!(
                matches!(
                    decode_push_response(&failure_response(outcome, &error)),
                    Err(RemoteError::Protocol(_))
                ),
                "{outcome} failure must fail closed"
            );
        }
    }
}
