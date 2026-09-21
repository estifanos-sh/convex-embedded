use super::{
    row_to_id_mapping, sql, text_value, EmbeddedStore, IdMapping, StorageError, Txn, Value,
};

impl EmbeddedStore {
    pub(super) fn validate_id_mapping_table(&self, table: &str) -> Result<(), StorageError> {
        if matches!(table, "_storage" | "_scheduled_functions") {
            return Ok(());
        }
        self.replicated_def(table).map(|_| ())
    }
}

impl Txn<'_> {
    pub(super) fn id_write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        self.driver.execute(
            sql::replication::write_id_mapping(),
            vec![
                text_value(&self.identity_key),
                text_value(&mapping.table),
                text_value(&mapping.local_id),
                mapping.convex_id().map_or(Value::Null, text_value),
                text_value(mapping.mapping.as_str()),
                Value::from_i64(mapping.created_time),
                Value::from_i64(mapping.updated_time),
            ],
        )
    }

    pub(super) fn id_read(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        self.driver.run_row(
            sql::replication::read_id_mapping(),
            vec![
                text_value(&self.identity_key),
                text_value(table),
                text_value(local_id),
            ],
            row_to_id_mapping,
        )
    }
}
