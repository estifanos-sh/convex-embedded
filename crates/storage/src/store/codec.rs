use super::{
    CommitMutation, CommitOptions, ORIGIN_FLAG_DISCARDED, ORIGIN_FLAG_QUARANTINED,
    ORIGIN_FLAGS_NONE, OriginKind, OriginRecord, StorageError, WriteBatch,
};
use crate::types::{Origin, OriginDisposition};

pub(super) fn resolve_pending_commit_ts(
    batch: &mut WriteBatch<'_>,
    options: &mut CommitOptions,
    timestamp: i64,
) -> Result<(), StorageError> {
    for index in std::mem::take(&mut batch.commit_ts_doc_writes) {
        let write = batch.doc_writes.get_mut(index).ok_or_else(|| {
            StorageError::Invariant(format!(
                "commit timestamp document payload index {index} is out of range"
            ))
        })?;
        write.data = std::borrow::Cow::Owned(
            value::Value::resolve(&write.data, timestamp).map_err(crate::data::refused)?,
        );
    }
    if options.mutation_result_commit_ts {
        match &mut options.mutation {
            CommitMutation::Terminal { result, .. } => {
                crate::data::Data::resolve_commit_ts(result, timestamp);
            }
            CommitMutation::None => {
                return Err(StorageError::Invariant(
                    "commit timestamp result flag requires an encoded mutation result".to_owned(),
                ));
            }
        }
        options.mutation_result_commit_ts = false;
    }
    if let Some(push) = &mut options.push
        && push.after_images_commit_ts
    {
        for image in &mut push.record.after_images {
            if let crate::push::Image::Value { value, .. } = image {
                crate::data::Data::resolve_commit_ts(value, timestamp);
            }
        }
        push.after_images_commit_ts = false;
    }
    options.commit_ts = false;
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

pub(super) fn origin_hash(
    identity_key: &str,
    kind: i64,
    record_key: &[u8],
    flags: i64,
    payload: &[u8],
) -> Vec<u8> {
    let mut hash = value::Hasher::new(value::Domain::ORIGIN);
    hash.bytes(identity_key.as_bytes())
        .fixed(&kind.to_be_bytes())
        .bytes(record_key)
        .fixed(&flags.to_be_bytes())
        .bytes(payload);
    hash.finish().to_vec()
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
    let capacity = parts.iter().map(|part| 2 + part.len()).sum();
    let mut key = value::Writer::with_capacity(capacity);
    for part in parts {
        key.bytes(part);
    }
    key.finish()
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn json_decode(got: &str) -> StorageError {
    StorageError::Decode {
        expected: "decodable JSON field",
        index: 0,
        got: got.to_owned(),
    }
}

/// A queued push record's bytes.
pub(super) fn push_encode(push: &crate::push::Push) -> Vec<u8> {
    let mut out = value::Writer::with_capacity(push.args.size() + 1024);
    push.encode(&mut out);
    out.finish()
}

/// The queued push record `bytes` hold under `mutation_id`, which the record leaves unnamed.
pub(super) fn push_decode(
    mutation_id: &str,
    bytes: &[u8],
) -> Result<crate::push::Push, StorageError> {
    let mut input = value::Reader::new(bytes);
    let mut push = crate::push::Push::decode(&mut input)
        .and_then(|push| input.finish().map(|()| push))
        .map_err(|refusal| StorageError::IncompatibleStore(format!("queued push: {refusal}")))?;
    mutation_id.clone_into(&mut push.mutation_id);
    Ok(push)
}

/// The mutation id a queued push's origin record is keyed by.
pub(super) fn record_mutation(record: &OriginRecord) -> Result<&str, StorageError> {
    std::str::from_utf8(&record.record_key).map_err(|_| unnamed_push())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnamed_push() -> StorageError {
    StorageError::IncompatibleStore("a queued push's record names no mutation id".to_owned())
}
