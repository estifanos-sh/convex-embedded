use super::{CommitMutation, CommitOptions, OriginRecord, StorageError, WriteBatch};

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
        write.data =
            std::borrow::Cow::Owned(value::Value::resolve(&write.data, timestamp).map_err(
                |refusal| StorageError::undecoded("a batch's document", refusal.to_string()),
            )?);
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

pub(super) fn origin_key(parts: &[&[u8]]) -> Vec<u8> {
    origin_spelled(Vec::new(), parts)
}

/// docs/spec/storage/layout.md, `OriginLog`
pub(super) fn origin_spelled(mut bytes: Vec<u8>, parts: &[&[u8]]) -> Vec<u8> {
    bytes.clear();
    bytes.reserve_exact(parts.iter().map(|part| 2 + part.len()).sum());
    let mut key = value::Writer::extending(bytes);
    for part in parts {
        key.bytes(part);
    }
    key.finish()
}

pub(super) fn push_record(
    record: crate::keyspace::record::Record,
    push: &crate::push::Push,
) -> crate::keyspace::record::Record {
    let mut measured = value::Writer::measure();
    push.encode(&mut measured);
    let inner = measured.size();
    let outer = value::Writer::width(inner as u64) + inner;
    record.written(&|out| {
        out.count(outer);
        out.count(inner);
        push.encode(out);
    })
}

pub(super) fn push_decode(
    mutation_id: &str,
    bytes: &[u8],
) -> Result<crate::push::Push, StorageError> {
    let mut input = value::Reader::new(bytes);
    let mut push = crate::push::Push::decode(&mut input)
        .and_then(|push| input.finish().map(|()| push))
        .map_err(|refusal| {
            StorageError::corrupt("an origin record", format!("queued push: {refusal}"))
        })?;
    mutation_id.clone_into(&mut push.mutation_id);
    Ok(push)
}

pub(super) fn push_seq(bytes: &[u8]) -> Result<i64, StorageError> {
    let mut input = value::Reader::new(bytes);
    input.str().and_then(|_| input.i64()).map_err(|refusal| {
        StorageError::corrupt("an origin record", format!("queued push: {refusal}"))
    })
}

pub(super) fn push_view(bytes: &[u8]) -> Result<crate::push::PushView<'_>, StorageError> {
    let mut input = value::Reader::new(bytes);
    crate::push::PushView::read(&mut input)
        .and_then(|push| input.finish().map(|()| push))
        .map_err(|refusal| {
            StorageError::corrupt("an origin record", format!("queued push: {refusal}"))
        })
}

pub(super) fn record_mutation(record: &OriginRecord) -> Result<&str, StorageError> {
    std::str::from_utf8(&record.record_key).map_err(|_| unnamed_push())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnamed_push() -> StorageError {
    StorageError::corrupt(
        "an origin record",
        "a queued push's record names no mutation id".to_owned(),
    )
}
