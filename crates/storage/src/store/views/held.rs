use super::{FieldAt, scoped};
use crate::held::{Flush, Stored};
use crate::keyspace::fields::Place;
use crate::store::StorageError;

scoped! {
    /// The device's held fields under hybrid H (`crate::held`) in their store: each call is one
    /// store transaction.
    Held
}

fn place<'a>(identity: &'a str, at: FieldAt<'a>) -> Place<'a> {
    Place {
        identity,
        table: at.table,
        row: at.row_id,
        field: at.field,
    }
}

impl Held<'_> {
    /// Writes what the field changed since its last flush ([`crate::held::Field::flush`]).
    pub fn write(&self, at: FieldAt<'_>, flush: &Flush) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.atomic(|| {
                txn.driver
                    .keys(&mut |keys| keys.held_write(place(&identity, at), flush))
            })
        })
    }

    /// The entries its store holds of the field, for [`crate::held::Saved::decode`] of a text or
    /// [`crate::held::Containers::open`] of any other kind; none when it holds none.
    pub fn read(&self, at: FieldAt<'_>) -> Result<Option<Stored>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.held_read(place(&identity, at)))
        })
    }

    /// Takes the field out of its store.
    pub fn clear(&self, at: FieldAt<'_>) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.atomic(|| {
                txn.driver
                    .keys(&mut |keys| keys.held_clear(place(&identity, at)))
            })
        })
    }
}
