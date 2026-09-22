use super::{scoped, subviews};
use crate::store::{
    origin_hash, sql, text_value, OriginCursor, OriginPage, OriginRecord, StorageError, Value,
    READ_CAP,
};

scoped! {
    Origin,
    Pages,
}

subviews!(Origin { page: Pages });

impl Pages<'_> {
    pub fn read(
        &self,
        generation: i64,
        after: Option<&OriginCursor>,
        page_size: usize,
    ) -> Result<OriginPage, StorageError> {
        self.store.read(|txn| {
            if page_size == 0 || page_size > READ_CAP {
                return Err(StorageError::Unsatisfiable(format!(
                    "origin page size {page_size} outside 1..={READ_CAP}"
                )));
            }
            let after = after.cloned().unwrap_or_default();
            let mut records = Vec::with_capacity(page_size);
            let params = vec![
                Value::from_i64(generation),
                text_value(&after.identity_key),
                text_value(&after.identity_key),
                Value::from_i64(after.kind),
                text_value(after.identity_key),
                Value::from_i64(after.kind),
                Value::Blob(after.record_key),
                Value::from_i64(sql::page_limit(page_size)?),
            ];
            txn.driver
                .run_rows(sql::bootstrap::READ_ORIGIN, params, |row| {
                    records.push(OriginRecord {
                        identity_key: row.text(0)?,
                        kind: row.int(1)?,
                        record_key: row.blob(2)?.to_vec(),
                        flags: row.int(3)?,
                        payload: row.blob(4)?.to_vec(),
                        payload_hash: row.blob(5)?.to_vec(),
                    });
                    Ok(())
                })?;
            for record in &records {
                let expected = origin_hash(
                    &record.identity_key,
                    record.kind,
                    &record.record_key,
                    record.flags,
                    &record.payload,
                );
                if record.payload_hash != expected {
                    return Err(StorageError::IncompatibleStore(
                        "originated record checksum mismatch; the store was preserved".to_owned(),
                    ));
                }
            }
            let cursor = records.last().map(|record| OriginCursor {
                identity_key: record.identity_key.clone(),
                kind: record.kind,
                record_key: record.record_key.clone(),
            });
            Ok(OriginPage { records, cursor })
        })
    }
}
