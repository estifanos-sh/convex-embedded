use super::{scoped, subviews};

use crate::store::{IdMap, Ident, StorageError};
use crate::types::Locus;

pub(crate) const HOSTED_TABLE_META: &str = "hosted_table:";

pub(crate) const HOSTED_NUMBER_META: &str = "hosted_number:";

scoped! { Id, Local, Hosted }

subviews!(Id {
    local: Local,
    hosted: Hosted
});

impl Id<'_> {
    /// docs/spec/storage/ids.md, Decoded
    pub fn resolve<'a>(
        &self,
        table: &str,
        id: value::RowId<'a>,
    ) -> Result<Locus<'a>, StorageError> {
        self.store.snapshot(|txn| txn.id_resolve(table, id))
    }

    pub fn mapping(
        &self,
        table: &str,
        id: value::RowId<'_>,
    ) -> Result<Option<IdMap>, StorageError> {
        self.store.snapshot(|txn| txn.id_mapping(table, id))
    }

    pub fn owner(&self, id: value::RowId<'_>) -> Result<Option<String>, StorageError> {
        match id {
            value::RowId::Minted { table, .. } => Ok(Some(table.to_owned())),
            value::RowId::Hosted { number, .. } => {
                self.store.snapshot(|txn| txn.hosted_table(number))
            }
        }
    }

    /// docs/spec/storage/ids.md, Named; docs/spec/fields/lineage.yaml, Pair;
    /// docs/spec/storage/ids.md, Unnamed
    pub fn name(
        &self,
        named: &[crate::types::RemoteIdMap],
    ) -> Result<crate::types::Pairs, StorageError> {
        if named.is_empty() {
            return Ok(crate::types::Pairs::default());
        }
        self.store.read(|txn| txn.atomic(|| txn.id_name(named)))
    }

    /// docs/spec/fields/lineage.yaml, Row
    pub fn lineage(&self, table: &str, id: value::RowId<'_>) -> Result<String, StorageError> {
        let value::RowId::Hosted { text, .. } = id else {
            return Ok(id.text().to_owned());
        };
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            Ok(txn
                .pair_read(table, text)?
                .unwrap_or_else(|| text.to_owned()))
        })
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub fn made(&self, table: &str, id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.remote_made(table, id))
    }

    /// docs/spec/queries/watches.yaml, Named
    pub fn foreign(&self, id: &str) -> Result<bool, StorageError> {
        let Some(minted) = value::Minted::decode(id) else {
            return Ok(false);
        };
        self.store.read(|txn| {
            Ok(!txn
                .replica_writers()?
                .iter()
                .any(|writer| minted.bits[..8] == writer.prefix()))
        })
    }

    pub fn pending(&self, table: &str, filing: &Locus<'_>) -> Result<bool, StorageError> {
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

    pub fn page(
        &self,
        table: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<IdMap>, StorageError> {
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
    pub fn read(&self, table: &str, id: value::RowId<'_>) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| {
            Ident::decode(table)?;
            txn.store().validate_id_mapping_table(table)?;
            txn.local_id_for_server(table, id.text())
        })
    }
}

impl Hosted<'_> {
    pub fn length(&self, table: &str) -> Result<usize, StorageError> {
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            txn.hosted_length(table)
        })
    }

    /// docs/spec/runtime/limits/documents.yaml, Measured
    pub fn excess(&self, table: &str, document: &value::Object) -> Result<usize, StorageError> {
        self.store.snapshot(|txn| {
            let runtime = txn.store().runtime(table)?;
            let mut measure = crate::store::walk::Measure::new(runtime.walk.as_deref());
            let ids = measure.object(document);
            txn.weigh(&mut measure, &ids)
        })
    }

    /// docs/spec/storage/ids.md, Normalize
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

    /// docs/spec/runtime/schema.yaml, Checked
    pub fn refusal(
        &self,
        validator: &value::Validator,
        value: &value::Value,
    ) -> Result<Option<value::Mismatch>, StorageError> {
        validator.refusal(value, &|table, number| {
            self.store.snapshot(|txn| txn.owned()(table, number))
        })
    }

    pub fn number(&self, table: &str) -> Result<Option<u32>, StorageError> {
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            txn.hosted_number(table)
        })
    }
}
