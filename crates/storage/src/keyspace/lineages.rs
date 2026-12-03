//! Row lineage (docs/spec/fields/lineage.yaml, Pair) for a row the store files under its hosted id
//! whose lineage is the id another replica minted for it offline: `[Lineages][identity][table]
//! [id]` → the other id of the pair, keyed once by the hosted id and once by the minted id, each
//! as a document key holds it ([`super::documents::id_field`]), so the two never share a key. A
//! minted id a replay renamed is keyed alone, naming the id minted for its row now
//! (docs/spec/storage/ids.md, Renamed).

use super::Keys;
use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;

impl Keys<'_> {
    /// Records that `table`'s row filed under `hosted` has the lineage `minted`.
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

    /// Records that the row this device minted `from` for is filed under `to`, minted again by a
    /// replay (docs/spec/storage/ids.md, Renamed).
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

    /// The other id of the pair `id` is one of: a hosted id's lineage, or the hosted id a lineage
    /// names.
    pub(crate) fn lineage_read(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
    ) -> Result<Option<String>, StorageError> {
        self.lineage_read_at(self.generation, identity, table, id)
    }

    /// [`Self::lineage_read`] in `generation`'s partition `identity`.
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
