use super::{scoped, subviews};

use crate::store::{IdMapping, Ident, StorageError};

/// The meta key a table's deployment table number is kept under, with the snapshot that showed
/// it.
pub(crate) const HOSTED_TABLE_META: &str = "hosted_table:";

/// The meta key the table a deployment table number names is kept under.
pub(crate) const HOSTED_NUMBER_META: &str = "hosted_number:";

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
            txn.atomic(|| txn.id_write(mapping))
        })
    }

    pub fn read(&self, table: &str, local_id: &str) -> Result<Option<IdMapping>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.id_read(table, local_id)
        })
    }

    /// What a push names `id` by: the hosted id of the row this device minted it for once its
    /// settlement answered one, whether it still awaits that, or neither, for any other id.
    pub fn bound(&self, id: &str) -> Result<crate::types::Binding, StorageError> {
        self.store.snapshot(|txn| txn.id_bound(id))
    }

    /// The id the row this device minted `id` for is filed under: its hosted id once its
    /// settlement filed it there, its minted id kept as its lineage, else `id` itself.
    pub fn filed(&self, id: &str) -> Result<String, StorageError> {
        let Some(minted) = value::Minted::decode(id) else {
            return Ok(id.to_owned());
        };
        self.store.snapshot(|txn| {
            if txn.store().validate_id_mapping_table(minted.table).is_err()
                || txn.id_read(minted.table, id)?.is_some()
            {
                return Ok(id.to_owned());
            }
            Ok(txn
                .lineage_read(minted.table, id)?
                .unwrap_or_else(|| id.to_owned()))
        })
    }

    /// The table the row id `id` belongs to: the one a minted id names, else the one a hosted
    /// id's table number names once a page or settlement carried one of its rows.
    pub fn owner(&self, id: &str) -> Result<Option<String>, StorageError> {
        if let Some(minted) = value::Minted::decode(id) {
            return Ok(Some(minted.table.to_owned()));
        }
        let Some(hosted) = value::Hosted::decode(id) else {
            return Ok(None);
        };
        self.store.snapshot(|txn| txn.hosted_table(hosted.table))
    }

    /// The id every replica names `table`'s row `id` by, its lineage id: the id another replica
    /// minted for a row it inserted offline, which the store files under its hosted id, else the
    /// id the store holds it under (docs/laws/identity.md, Row lineage).
    pub fn lineage(&self, table: &str, id: &str) -> Result<String, StorageError> {
        if value::Hosted::decode(id).is_none() {
            return Ok(id.to_owned());
        }
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            Ok(txn
                .lineage_read(table, id)?
                .unwrap_or_else(|| id.to_owned()))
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
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            txn.hosted_length(table)
        })
    }

    /// The table the deployment's table number `number` names, once a page or settlement carried
    /// one of its rows.
    pub fn table(&self, number: u32) -> Result<Option<String>, StorageError> {
        self.store.snapshot(|txn| txn.hosted_table(number))
    }

    /// `table`'s deployment table number, once a page or settlement carried one of its rows.
    pub fn number(&self, table: &str) -> Result<Option<u32>, StorageError> {
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            txn.hosted_number(table)
        })
    }

    /// The mapping hosted id `convex_id` of `table` resolves to: its live mapping, else the
    /// deleted one created last.
    pub fn read(&self, table: &str, convex_id: &str) -> Result<Option<IdMapping>, StorageError> {
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.id_hosted(table, convex_id)
        })
    }
}
