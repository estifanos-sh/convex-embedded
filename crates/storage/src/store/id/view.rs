use std::borrow::Cow;
use std::sync::Arc;

use value::{DocId, RowId, TableId};

use crate::store::pages::row_key;
use crate::store::receivers::scoped;

use crate::store::{IdMap, Ident, StorageError, Txn};
use crate::types::Locus;

pub(crate) const HOSTED_TABLE_META: &str = "hosted_table:";

pub(crate) const HOSTED_NUMBER_META: &str = "hosted_number:";

scoped! { Names, Ids }

impl Names<'_> {
    /// docs/spec/storage/layout.md, Names
    pub fn table(&self, name: &str) -> Result<Option<TableId>, StorageError> {
        Ident::decode(name)?;
        self.store
            .snapshot(|txn| txn.driver.keys(&mut |keys| keys.table_id(name)))
    }

    pub fn spell(&self, table: TableId) -> Result<Arc<str>, StorageError> {
        self.store
            .snapshot(|txn| txn.table_name(table).map(Arc::from))
    }
}

impl Txn<'_> {
    fn owner<'a>(&self, id: RowId<'a>) -> Result<Option<Cow<'a, str>>, StorageError> {
        match id {
            RowId::Minted { table, .. } => Ok(Some(Cow::Borrowed(table))),
            RowId::Hosted { number, .. } => Ok(self.hosted_table(number)?.map(Cow::Owned)),
        }
    }
}

impl Ids<'_> {
    /// docs/spec/storage/ids.md, Spelled
    pub fn within(&self, table: &str, text: &str) -> Result<Option<DocId>, StorageError> {
        Ident::decode(table)?;
        self.store.snapshot(|txn| {
            txn.driver.keys(&mut |keys| {
                Ok((keys.table_id(table)?.zip(row_key(table, text)))
                    .map(|(table, row)| DocId { table, row }))
            })
        })
    }

    /// docs/spec/storage/ids.md, Decoded, Spelled
    pub fn pack(&self, id: RowId<'_>) -> Result<Option<DocId>, StorageError> {
        self.store.snapshot(|txn| {
            let table = txn.owner(id)?;
            txn.driver.keys(&mut |keys| {
                table.as_deref().map_or(Ok(None), |table| {
                    Ok((keys.table_id(table)?.zip(row_key(table, id.text())))
                        .map(|(table, row)| DocId { table, row }))
                })
            })
        })
    }

    /// docs/spec/storage/ids.md, Spelled
    pub fn spell(&self, doc: DocId, out: &mut String) -> Result<(), StorageError> {
        self.store.snapshot(|txn| {
            txn.driver
                .keys(&mut |keys| keys.doc_spell(doc, out).map(drop))
        })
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

    /// docs/spec/storage/ids.md, Decoded, Absent
    pub fn resolve<'a>(&self, table: &str, id: RowId<'a>) -> Result<Locus<'a>, StorageError> {
        self.store.snapshot(|txn| txn.id_resolve(table, id))
    }

    pub fn mapping(&self, table: &str, id: RowId<'_>) -> Result<Option<IdMap>, StorageError> {
        self.store.snapshot(|txn| txn.id_mapping(table, id))
    }

    pub fn owner(&self, id: RowId<'_>) -> Result<Option<String>, StorageError> {
        self.store
            .snapshot(|txn| Ok(txn.owner(id)?.map(Cow::into_owned)))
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
    pub fn lineage(&self, table: &str, id: RowId<'_>) -> Result<String, StorageError> {
        let RowId::Hosted { text, .. } = id else {
            return Ok(id.text().to_owned());
        };
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            Ok(txn
                .pair_read(table, text)?
                .unwrap_or_else(|| text.to_owned()))
        })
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

    /// docs/spec/queries/watches.yaml, Named; docs/spec/fields/disclosure.yaml, Withheld
    pub fn unstored(&self, table: &str, local_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.room_withheld(table, local_id))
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

    pub fn hosted_number(&self, table: &str) -> Result<Option<u32>, StorageError> {
        self.store.snapshot(|txn| {
            Ident::decode(table)?;
            txn.hosted_number(table)
        })
    }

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
            let mut measure = crate::walk::Measure::new(runtime.walk.as_deref());
            let ids = measure.object(document);
            txn.weigh(&mut measure, &ids)
        })
    }
}
