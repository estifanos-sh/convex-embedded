//! Row lineage (docs/spec/fields/lineage.yaml, Pair) for a row the store files under its hosted id
//! whose lineage is the id another replica minted for it offline: `[Lineages][identity][table]
//! [id]` → the other id of the pair, keyed once by the hosted id and once by the minted id, each
//! as a document key holds it ([`super::documents::id_field`]), so the two never share a key.

use super::names::Kind;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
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
            self.write(
                key.into_bytes(),
                Record::default().packed(other).into_bytes(),
            );
        }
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
        let scoped = Self::table_at(Table::Lineages, generation)
            .ordinal(self.ordinal(Kind::Identity, identity)?);
        let key = self.row_named(scoped, table, id)?;
        self.read(key.as_bytes())?
            .map(|bytes| Values::new(&bytes).packed())
            .transpose()
    }

    /// Deletes the pair `table`'s row `id` is one of, if any, as the row's mapping leaves.
    pub(crate) fn lineage_delete(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
    ) -> Result<(), StorageError> {
        let Some(other) = self.lineage_read(identity, table, id)? else {
            return Ok(());
        };
        for id in [id, other.as_str()] {
            let key = self.rowed(Table::Lineages, identity, table, id)?;
            self.delete(key.into_bytes());
        }
        Ok(())
    }
}
