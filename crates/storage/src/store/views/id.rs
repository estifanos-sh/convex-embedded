use super::{scoped, subviews};
use std::collections::HashMap;

use crate::store::{IdMapping, Ident, StorageError, TablePlacement};

/// The shortest hosted id, a deployment table numbered below 128.
const SHORTEST_HOSTED_ID: usize = 31;

/// The meta key a deployment table's number is kept under, once the deployment named it.
pub(crate) const HOSTED_TABLE_META: &str = "hosted_table:";

/// The length of every hosted id of deployment table `number` (convex-backend
/// `crates/value/src/id_v6.rs`): base32 of the number's varint, sixteen bytes and a two-byte
/// checksum.
fn hosted_id_length(number: u32) -> usize {
    let varint: usize = match number {
        0..0x80 => 1,
        0x80..0x4000 => 2,
        0x4000..0x20_0000 => 3,
        0x20_0000..0x1000_0000 => 4,
        _ => 5,
    };
    ((varint + 18) * 8).div_ceil(5)
}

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
    /// table has the same length, its table number's, which the deployment names when a session
    /// starts ([`Hosted::learn`]) for each table holding a row. Before that, for a table still
    /// empty, and for a device table, which the deployment never holds, it is the shortest, so a
    /// bound measured with it never refuses what the deployment accepts.
    pub fn length(&self, table: &str) -> Result<usize, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            if txn.store().def(table)?.placement != TablePlacement::Replicated {
                return Ok(SHORTEST_HOSTED_ID);
            }
            let Some(number) = txn.read_meta(&format!("{HOSTED_TABLE_META}{table}"))? else {
                return Ok(SHORTEST_HOSTED_ID);
            };
            let number = <[u8; 4]>::try_from(number.as_slice()).map_err(|_| {
                StorageError::Invariant(format!("hosted table number of {table} is not 4 bytes"))
            })?;
            Ok(hosted_id_length(u32::from_le_bytes(number)))
        })
    }

    /// Replaces the table numbers kept with those the deployment named: the whole current set,
    /// one for each replicated table holding a row, so a table it leaves out (empty, or
    /// recreated and empty again) keeps no number.
    pub fn learn(&self, tables: &[(String, u32)]) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let named: HashMap<&str, u32> = tables
                    .iter()
                    .map(|(table, number)| (table.as_str(), *number))
                    .collect();
                for def in txn.defs() {
                    if def.placement != TablePlacement::Replicated {
                        continue;
                    }
                    let key = format!("{HOSTED_TABLE_META}{}", def.name);
                    match named.get(def.name.as_str()) {
                        Some(number) => txn.write_meta(&key, &number.to_le_bytes())?,
                        None => txn.delete_meta(&key)?,
                    }
                }
                Ok(())
            })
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
