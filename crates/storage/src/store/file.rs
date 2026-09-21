use super::{text_value, FileMetadata, StorageError, Txn, Value};
use crate::sql;

impl Txn<'_> {
    pub(super) fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        self.driver.execute(
            sql::assets::WRITE_FILE,
            vec![
                text_value(self.identity_key),
                text_value(&metadata.storage_id),
                text_value(&metadata.sha256),
                Value::from_i64(metadata.size),
                metadata
                    .content_type
                    .clone()
                    .map_or(Value::Null, text_value),
                metadata.source.clone().map_or(Value::Null, text_value),
                Value::from_i64(metadata.created_time),
                Value::from_i64(metadata.updated_time),
            ],
        )
    }
}
