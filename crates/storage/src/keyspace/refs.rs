//! What holds an id this device minted for a row whose insert has not settled (docs/laws/identity.md,
//! References): `[Refs][identity][table][id][ROW][holder table][holder id]` or
//! `[Refs][identity][table][id][PUSH][mutation id]` → empty, each id as a document key holds it
//! ([`super::documents::id_field`]). A local write keeps one for each such id its row, and its
//! queued push, holds, so the settlement that answers the row's hosted id rewrites exactly what
//! names it, never scanning a table or the queue.

use super::table::Table;
use super::Keys;
use crate::error::StorageError;

const ROW: u8 = 0;
const PUSH: u8 = 1;

/// What holds a minted id.
#[derive(Debug, PartialEq, Eq, Hash)]
pub(crate) enum Holder {
    /// A row, by table and id.
    Row(String, String),
    /// A queued push, by mutation id.
    Push(String),
}

#[cold]
#[inline(never)]
fn unknown() -> StorageError {
    StorageError::Decode {
        expected: "a reference's holder",
        index: 0,
        got: "an unknown holder".to_owned(),
    }
}

impl Keys<'_> {
    /// Records that `holder` holds the id `id` of `table`'s unsettled row.
    pub(crate) fn ref_write(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
        holder: &Holder,
    ) -> Result<(), StorageError> {
        let key = self.rowed(Table::Refs, identity, table, id)?;
        let key = match holder {
            Holder::Row(table, row) => self.row_named(key.tag(ROW), table, row)?,
            Holder::Push(mutation) => key.tag(PUSH).packed(mutation),
        };
        self.write(key.into_bytes(), Vec::new());
        Ok(())
    }

    /// Everything recorded as holding `table`'s id `id`, the records deleted.
    pub(crate) fn refs_take(
        &mut self,
        identity: &str,
        table: &str,
        id: &str,
    ) -> Result<Vec<Holder>, StorageError> {
        let prefix = self.rowed(Table::Refs, identity, table, id)?;
        let keys = &*self;
        let mut out = Vec::new();
        self.range(
            &prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                out.push(match fields.tag()? {
                    ROW => {
                        let (table, row) = keys.row_of(&mut fields)?;
                        Holder::Row(table, row)
                    }
                    PUSH => Holder::Push(fields.packed()?),
                    _ => return Err(unknown()),
                });
                Ok(true)
            },
        )?;
        if !out.is_empty() {
            self.delete_range(prefix.as_bytes().to_vec(), prefix.end());
        }
        Ok(out)
    }
}
