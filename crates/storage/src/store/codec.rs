use super::{CommitMutation, CommitOptions, StorageError, WriteBatch};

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
