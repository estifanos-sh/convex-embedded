use super::{scoped, subviews};
use crate::store::{origin_key, IdMapping, Ident, OriginKind, StorageError};

scoped! { Id, Local, Hosted }

subviews!(Id {
    local: Local,
    hosted: Hosted
});

impl Id<'_> {
    pub fn write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        self.store.read(|txn| {
            Ident::decode(&mapping.table)?;
            txn.store().validate_id_mapping_table(&mapping.table)?;
            txn.atomic(|| {
                txn.id_write(mapping)?;
                txn.origin_id_mapping_write(mapping)
            })
        })
    }

    pub fn read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.id_read(table, local_id)
        })
    }

    /// Up to `limit` of `table`'s mappings past the local id `after`, by local id.
    pub fn page(
        &self,
        table: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<IdMapping>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.id_mappings_page(&identity, table, after, limit))
        })
    }

    pub fn delete(&self, table: &str, local_id: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                txn.driver
                    .keys(&mut |keys| keys.id_mapping_delete(&identity, table, local_id))?;
                txn.origin_delete(
                    OriginKind::IdMapping,
                    &origin_key(&[table.as_bytes(), local_id.as_bytes()]),
                )
            })
        })
    }
}

impl Local<'_> {
    pub fn read(
        &self,
        table: &str,
        server_document_id: &str,
    ) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.local_id_for_server(table, server_document_id)
        })
    }
}

impl Hosted<'_> {
    /// Binds the ids `table`'s validator types in `value` to the hosted ids they map to; whether
    /// any changed.
    pub fn bind(&self, table: &str, value: &mut serde_json::Value) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.hosted_bind(table, value)
        })
    }

    pub fn read(&self, table: &str, convex_id: &str) -> Result<Option<IdMapping>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.id_mapping_hosted(&identity, table, convex_id))
        })
    }
}
