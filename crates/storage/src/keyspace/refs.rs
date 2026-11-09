//! What holds an id this device minted for a row or file whose insert or upload has not settled
//! (docs/spec/storage/ids.md, Settled), or another replica minted for a row whose pair is not
//! filed (Unnamed): `[Refs][identity][table][id][holder table][holder id]` →
//! empty, each id as a document key holds it ([`super::documents::id_field`]). A write keeps
//! one for each such id its row holds, so the settlement that answers the hosted id rewrites
//! exactly the rows that name it, never scanning a table. A queued push names its ids as its
//! mutation ran and is read through their lineage, so it keeps none. A row's plain
//! fields name their ids again as `[RefsByHolder][identity][holder table][holder id][table][id]`.

use super::table::Table;
use super::Keys;
use crate::error::StorageError;

impl Keys<'_> {
    /// Records that `holder`'s row `row` holds the id `id` of `table`'s unsettled or unpaired row
    /// or file; `plain` when its plain fields name it.
    pub(crate) fn ref_write(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
        holder: &str,
        row: &str,
        plain: bool,
    ) -> Result<(), StorageError> {
        let key = self.rowed(Table::Refs, identity, table, id)?;
        let key = self.row_named(key, holder, row)?;
        self.write(key, Vec::new());
        if plain {
            let key = self.rowed(Table::RefsByHolder, identity, holder, row)?;
            let key = self.row_named(key, table, id)?;
            self.write(key, Vec::new());
        }
        Ok(())
    }

    pub(crate) fn ref_delete(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
        holder: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        let key = self.rowed(Table::Refs, identity, table, id)?;
        let key = self.row_named(key, holder, row)?;
        self.delete(key);
        let key = self.rowed(Table::RefsByHolder, identity, holder, row)?;
        let key = self.row_named(key, table, id)?;
        self.delete(key);
        Ok(())
    }

    pub(crate) fn refs_held(
        &mut self,
        identity: &str,
        holder: &str,
        row: &str,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let prefix = self.rowed(Table::RefsByHolder, identity, holder, row)?;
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
        Ok(out)
    }

    pub(crate) fn refs_rehold(
        &mut self,
        identity: &str,
        holder: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        for (table, id) in self.refs_held(identity, holder, from)? {
            self.ref_delete(identity, &table, &id, holder, from)?;
            self.ref_write(identity, &table, &id, holder, to, true)?;
        }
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
            for (holder, row) in &out {
                let key = self.rowed(Table::RefsByHolder, identity, holder, row)?;
                let key = self.row_named(key, table, id)?;
                self.delete(key);
            }
        }
        Ok(out)
    }
}
