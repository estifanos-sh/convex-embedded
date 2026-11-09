//! What holds an id this device minted for a row or file whose insert or upload has not settled
//! (docs/spec/storage/ids.md, Settled), or another replica minted for a row whose pair is not
//! filed (Unnamed): `[Refs][identity][table][id][holder table][holder id]` →
//! empty, each id as a document key holds it ([`super::documents::id_field`]). A write keeps
//! one for each such id its row holds, so the settlement that answers the hosted id rewrites
//! exactly the rows that name it, never scanning a table. A queued push names its ids as its
//! mutation ran and is read through their lineage, so it keeps none.

use super::table::Table;
use super::Keys;
use crate::error::StorageError;

impl Keys<'_> {
    /// Records that `holder`'s row `row` holds the id `id` of `table`'s unsettled or unpaired row
    /// or file.
    pub(crate) fn ref_write(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
        holder: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let key = self.rowed(Table::Refs, identity, table, id)?;
        let key = self.row_named(key, holder, row)?;
        self.write(key, Vec::new());
        Ok(())
    }

    /// Every row recorded as holding `table`'s id `id`, by table and id, the records deleted.
    pub(crate) fn refs_take(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let prefix = self.rowed(Table::Refs, identity, table, id)?;
        let keys = &*self;
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                out.push(keys.row_of(&mut fields)?);
                Ok(true)
            },
        )?;
        if !out.is_empty() {
            self.delete_range(prefix.as_bytes().to_vec(), prefix.end());
        }
        Ok(out)
    }
}
