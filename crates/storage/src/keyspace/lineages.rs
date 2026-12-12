//! docs/spec/fields/lineage.yaml, Pair; docs/spec/storage/ids.md, Renamed
//! docs/spec/storage/layout.md, Lineages

use super::Keys;
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;

impl Keys<'_> {
    pub(crate) fn lineage_write(
        &mut self,
        identity: &str,
        table: &str,
        hosted: &str,
        minted: &str,
    ) -> Result<(), StorageError> {
        for (key, other) in [(hosted, minted), (minted, hosted)] {
            let key = self.rowed(Table::Lineages, identity, table, key)?;
            self.write(key, Record::default().packed(other).into_bytes());
        }
        Ok(())
    }

    /// docs/spec/storage/ids.md, Renamed
    pub(crate) fn lineage_rename(
        &mut self,
        identity: &str,
        table: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        let key = self.rowed(Table::Lineages, identity, table, from)?;
        self.write(key, Record::default().packed(to).into_bytes());
        Ok(())
    }

    pub(crate) fn lineage_read(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
    ) -> Result<Option<String>, StorageError> {
        self.lineage_read_at(self.generation, identity, table, id)
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn lineage_minted(
        &self,
        identity: &str,
        after: Option<&[u8]>,
        limit: usize,
        out: &mut Vec<(String, String, String)>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let prefix = self.scoped(Table::Lineages, identity)?;
        let mut last = None;
        let mut read = 0;
        self.range(
            prefix,
            after,
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                read += 1;
                let (table, id) = self.row_of(&mut fields)?;
                if matches!(value::RowId::decode(&id), Some(value::RowId::Minted { .. })) {
                    let other = Values::new(value).packed()?;
                    out.push((table.clone(), id.clone(), other));
                }
                last = Some((table, id));
                Ok(true)
            },
        )?;
        if read < limit {
            return Ok(None);
        }
        last.map(|(table, id)| {
            self.rowed(Table::Lineages, identity, &table, &id)
                .map(super::key::Key::into_bytes)
        })
        .transpose()
    }

    pub(crate) fn lineage_read_at(
        &mut self,
        generation: i64,
        identity: &str,
        table: &str,
        id: &str,
    ) -> Result<Option<String>, StorageError> {
        let scoped = self
            .table_in_generation(Table::Lineages, generation)
            .ordinal(self.ordinal(Kind::Identity, identity)?);
        let key = self.row_named(scoped, table, id)?;
        self.decoded(key, |bytes| Values::new(bytes).packed())
    }
}
