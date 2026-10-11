use super::{scoped, subviews};

use crate::store::{IdMapping, Ident, StorageError, TablePlacement};

/// The shortest hosted id, a deployment table numbered below 128.
const SHORTEST_HOSTED_ID: usize = 31;

/// The meta key a table's hosted id length is kept under, with the snapshot that showed it.
pub(crate) const HOSTED_TABLE_META: &str = "hosted_table:";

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

    /// Whether a write still pending may give `local_id` its hosted id: a file's held upload, or
    /// a row's unsettled local write. Once neither stands, the id maps as it is now or never.
    pub fn pending(&self, table: &str, local_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            if table == "_storage" {
                let identity = txn.identity_key.read();
                return Ok(txn
                    .driver
                    .keys(&mut |keys| keys.upload_read(&identity, local_id))?
                    .is_some());
            }
            txn.row_has_pending_edit(table, local_id)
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
    /// The length of the hosted ids `table`'s rows hold or will hold: every id of one deployment
    /// table has the same length, its table number's (convex-backend `crates/value/src/id_v6.rs`),
    /// so it is the length of the id of the row the deployment answered at the latest snapshot,
    /// which the first page or settlement carrying one of its rows leaves. Before that, for a
    /// table still empty, and for a device table, which the deployment never holds, it is the
    /// shortest, so a bound measured with it never refuses what the deployment accepts.
    pub fn length(&self, table: &str) -> Result<usize, StorageError> {
        let key = (self.store.identity_key.read(), table.to_owned());
        if let Some(length) = self.store.hosted_lengths.lock().get(&key) {
            return Ok(*length);
        }
        // The fill is made under the store's lock, as the write that forgets a length is
        // (`hosted_length_note`): neither can fall between the other's read and its change, so
        // a length read before a write is never kept past it.
        self.store.read(|txn| -> Result<usize, StorageError> {
            Ident::decode(table)?;
            let length = if txn.store().def(table)?.placement == TablePlacement::Replicated {
                match txn.read_meta(&format!("{HOSTED_TABLE_META}{table}"))? {
                    Some(held) => {
                        let length = held
                            .get(..4)
                            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
                            .filter(|_| held.len() == 12)
                            .ok_or_else(|| {
                                StorageError::Invariant(format!(
                                    "hosted id length of {table} is not 12 bytes"
                                ))
                            })?;
                        usize::try_from(u32::from_le_bytes(length)).unwrap_or(SHORTEST_HOSTED_ID)
                    }
                    None => SHORTEST_HOSTED_ID,
                }
            } else {
                SHORTEST_HOSTED_ID
            };
            let key = (txn.identity_key.read(), table.to_owned());
            txn.store().hosted_lengths.lock().insert(key, length);
            Ok(length)
        })
    }

    /// A hosted id of `table` some mapping names, live or deleted: every id of one deployment
    /// table carries the same table number.
    pub fn any(&self, table: &str) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.id_mapping_any(&identity, table))
        })
    }

    /// Binds the ids `table`'s validator types in `value` to the hosted ids they map to; whether
    /// any changed.
    pub fn bind(&self, table: &str, value: &mut value::Value) -> Result<bool, StorageError> {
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
