use super::Scope;
use crate::store::{
    origin_key, row_to_id_mapping, sql, text_value, IdMapping, Ident, OriginKind, StorageError,
};

#[derive(Clone, Copy)]
pub struct Id<'a> {
    pub(super) scope: Scope<'a>,
}

impl<'a> Id<'a> {
    #[must_use]
    pub fn local(&self) -> Local<'a> {
        Local { scope: self.scope }
    }

    pub fn write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            Ident::decode(&mapping.table)?;
            txn.store().validate_id_mapping_table(&mapping.table)?;
            txn.atomic(|| {
                txn.id_write(mapping)?;
                txn.origin_id_mapping_write(mapping)
            })
        })
    }

    pub fn read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        self.scope.run(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.id_read(table, local_id)
        })
    }

    pub fn list(&self, table: &str) -> Result<Vec<IdMapping>, StorageError> {
        self.scope.run(|txn| {
            Ident::decode(table)?;
            let mut out = Vec::new();
            txn.store().validate_id_mapping_table(table)?;
            txn.driver.run_rows(
                sql::replication::read_id_mappings(),
                vec![text_value(txn.identity_key), text_value(table)],
                |row| {
                    out.push(row_to_id_mapping(row)?);
                    Ok(())
                },
            )?;
            Ok(out)
        })
    }

    pub fn delete(&self, table: &str, local_id: &str) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.atomic(|| {
                txn.driver.execute(
                    sql::replication::delete_id_mapping(),
                    vec![
                        text_value(txn.identity_key),
                        text_value(table),
                        text_value(local_id),
                    ],
                )?;
                txn.origin_delete(
                    OriginKind::IdMapping,
                    &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
                )
            })
        })
    }
}

#[derive(Clone, Copy)]
pub struct Local<'a> {
    pub(super) scope: Scope<'a>,
}

impl Local<'_> {
    pub fn read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        self.scope.run(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.local_id_for_server(table, server_document_id)
        })
    }
}
