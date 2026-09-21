use super::Scope;
use crate::store::{
    blob_at, int_at, origin_hash, sql, text_at, text_value, OriginCursor, OriginPage, OriginRecord,
    StorageError, Value, READ_CAP,
};

#[cfg(any(test, feature = "testkit"))]
use crate::store::origin_payload_references;
#[cfg(any(test, feature = "testkit"))]
use crate::store::FxHashSet;

#[derive(Clone, Copy)]
pub struct Origin<'a> {
    pub(super) scope: Scope<'a>,
}

impl<'a> Origin<'a> {
    #[must_use]
    pub fn page(&self) -> Pages<'a> {
        Pages { scope: self.scope }
    }

    #[cfg(any(test, feature = "testkit"))]
    #[must_use]
    pub fn payload(&self) -> Payload<'a> {
        Payload { scope: self.scope }
    }
}

#[derive(Clone, Copy)]
pub struct Pages<'a> {
    pub(super) scope: Scope<'a>,
}

impl Pages<'_> {
    pub fn read(
        &self,
        generation: i64,
        after: Option<&OriginCursor>,
        page_size: usize,
    ) -> Result<OriginPage, StorageError> {
        self.scope.run(|txn| {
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
                        identity_key: text_at(row, 0)?,
                        kind: int_at(row, 1)?,
                        record_key: blob_at(row, 2)?,
                        flags: int_at(row, 3)?,
                        payload: blob_at(row, 4)?,
                        payload_hash: blob_at(row, 5)?,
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

#[cfg(any(test, feature = "testkit"))]
#[derive(Clone, Copy)]
pub struct Payload<'a> {
    pub(super) scope: Scope<'a>,
}

#[cfg(any(test, feature = "testkit"))]
impl Payload<'_> {
    #[cfg(any(test, feature = "testkit"))]
    pub fn count(&self) -> Result<i64, StorageError> {
        self.scope.run(|txn| {
            Ok(txn
                .driver
                .run_row(
                    "SELECT COUNT(*) FROM __embedded_origin_payload",
                    Vec::new(),
                    |row| int_at(row, 0),
                )?
                .unwrap_or(0))
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn validate(&self) -> Result<usize, StorageError> {
        self.scope.run(|txn| {
            let generation = txn.driver.generation();
            let mut cursor = OriginCursor::default();
            let mut references = FxHashSet::default();
            loop {
                let page = txn.origin_page_read(generation, &cursor, 512)?;
                if page.is_empty() {
                    break;
                }
                for record in &page {
                    for hash in
                        origin_payload_references(record.kind, record.flags, &record.payload)?
                    {
                        txn.origin_payload_read(&hash)?.ok_or_else(|| {
                            StorageError::IncompatibleStore(
                                "originated payload reference is missing".to_owned(),
                            )
                        })?;
                        references.insert(hash);
                    }
                }
                cursor = page
                    .last()
                    .map_or_else(OriginCursor::default, |record| OriginCursor {
                        identity_key: record.identity_key.clone(),
                        kind: record.kind,
                        record_key: record.record_key.clone(),
                    });
            }
            Ok(references.len())
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn corrupt(&self) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.driver.execute(
                "UPDATE __embedded_origin_payload SET bytes = X'00' \
             WHERE rowid = (SELECT rowid FROM __embedded_origin_payload LIMIT 1)",
                Vec::new(),
            )
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    pub fn write(
        &self,
        generation: i64,
        identity_key: &str,
        kind: i64,
        record_key: &[u8],
        payload: &[u8],
    ) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let record = txn
                .origin_record_read(generation, identity_key, kind, record_key)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("originated record is missing".to_owned())
                })?;
            let payload_hash = origin_hash(identity_key, kind, record_key, record.flags, payload);
            txn.driver.execute(
                "UPDATE __embedded_origin SET payload = ?, payload_hash = ? \
             WHERE generation = ? AND identity_key = ? AND kind = ? AND record_key = ?",
                vec![
                    Value::Blob(payload.to_vec()),
                    Value::Blob(payload_hash),
                    Value::from_i64(generation),
                    text_value(identity_key),
                    Value::from_i64(kind),
                    Value::Blob(record_key.to_vec()),
                ],
            )
        })
    }
}
