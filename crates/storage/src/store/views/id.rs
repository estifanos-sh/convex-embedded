use super::{scoped, subviews};

use crate::store::{IdMapping, Ident, StorageError};
use crate::types::Filing;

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
    /// The row `id` names in `table`: the id the store files it under and what a push names it
    /// by, a minted id followed through its lineage once its settlement filed the row under its
    /// hosted id (docs/spec/storage/ids.md, Decoded). Every lookup of a row by an id a caller
    /// was handed goes through here.
    pub fn resolve<'a>(
        &self,
        table: &str,
        id: value::RowId<'a>,
    ) -> Result<Filing<'a>, StorageError> {
        self.store.snapshot(|txn| txn.id_resolve(table, id))
    }

    /// The mapping of the row `id` names in `table`, as [`Self::resolve`] finds it: a minted id's
    /// own while the row is filed under it, else the hosted id's its lineage names.
    pub fn mapping(
        &self,
        table: &str,
        id: value::RowId<'_>,
    ) -> Result<Option<IdMapping>, StorageError> {
        self.store.snapshot(|txn| txn.id_mapping(table, id))
    }

    /// The table the row id `id` belongs to: the one a minted id names, else the one a hosted
    /// id's table number names once a page or settlement carried one of its rows.
    pub fn owner(&self, id: value::RowId<'_>) -> Result<Option<String>, StorageError> {
        match id {
            value::RowId::Minted { table, .. } => Ok(Some(table.to_owned())),
            value::RowId::Hosted { number, .. } => {
                self.store.snapshot(|txn| txn.hosted_table(number))
            }
        }
    }

    /// Files each lineage pair a feed entry or snapshot introduced (docs/spec/storage/ids.md,
    /// Named): the hosted id of a row another replica minted, so a value naming it renders that
    /// id whether or not the store holds the row. A lineage this replica minted names the row it
    /// holds under it (docs/spec/fields/lineage.yaml, Pair), so its pair is never filed. Answers
    /// the lineage of each pair it filed, and the commit that wrote the rows naming one
    /// (docs/spec/storage/ids.md, Unnamed).
    pub fn name(
        &self,
        named: &[crate::types::RemoteIdMapping],
    ) -> Result<(Vec<String>, Option<crate::types::CommitResult>), StorageError> {
        if named.is_empty() {
            return Ok((Vec::new(), None));
        }
        self.store.read(|txn| {
            txn.atomic(|| {
                let mut filed = Vec::new();
                for pair in named {
                    let (table, hosted, lineage) = (
                        pair.table.as_str(),
                        pair.server_document_id.as_str(),
                        pair.local_document_id.as_str(),
                    );
                    txn.store().validate_id_mapping_table(table)?;
                    if txn.id_read(table, lineage)?.is_some()
                        || txn.lineage_read(table, hosted)?.as_deref() == Some(lineage)
                    {
                        continue;
                    }
                    let identity = txn.identity_key.read();
                    txn.driver
                        .keys(&mut |keys| keys.lineage_write(&identity, table, hosted, lineage))?;
                    filed.push(lineage.to_owned());
                }
                let commit = txn.refs_paired(&filed)?;
                Ok((filed, commit))
            })
        })
    }

    /// The id every replica names `table`'s row `id` by, its lineage id: the id another replica
    /// minted for a row it inserted offline, which the store files under its hosted id, else the
    /// id the store holds it under (docs/spec/fields/lineage.yaml, Row).
    pub fn lineage(&self, table: &str, id: value::RowId<'_>) -> Result<String, StorageError> {
        let value::RowId::Hosted { text, .. } = id else {
            return Ok(id.text().to_owned());
        };
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            Ok(txn
                .lineage_read(table, text)?
                .unwrap_or_else(|| text.to_owned()))
        })
    }

    /// Whether a write still pending may give the row `filing` resolved its hosted id: a file's
    /// held upload, or a row's unsettled local write. Once neither stands, the id maps as it is
    /// now or never.
    pub fn pending(&self, table: &str, filing: &Filing<'_>) -> Result<bool, StorageError> {
        let local_id = filing.id();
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
    /// The id the row `id` of `table` is filed under while a live mapping names `id` its hosted
    /// id, as a settlement asks it of the ids an answer carries.
    pub fn read(&self, table: &str, id: value::RowId<'_>) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.local_id_for_server(table, id.text())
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

    /// The hosted spelling of the minted id `minted` of `table`, the id the deployment answers for
    /// a row no replay inserted (docs/spec/storage/ids.md, Normalize), or `None` while `table`'s
    /// number is unlearned.
    pub fn behind(
        &self,
        table: &str,
        minted: &value::Minted<'_>,
    ) -> Result<Option<String>, StorageError> {
        Ok(self.number(table)?.map(|number| {
            crate::keyspace::hosted::Hosted {
                table: number,
                internal: minted.bits,
            }
            .text()
        }))
    }

    /// `table`'s deployment table number, once a page or settlement carried one of its rows.
    pub fn number(&self, table: &str) -> Result<Option<u32>, StorageError> {
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            txn.hosted_number(table)
        })
    }
}
