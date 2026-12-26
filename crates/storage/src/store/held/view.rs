use crate::held::{Flush, Stored};
use crate::keyspace::fields::Place;
use crate::store::StorageError;
use crate::store::receivers::{FieldAt, scoped};

scoped! {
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
    pub fn write(&self, at: FieldAt<'_>, flush: &Flush) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.atomic(|| {
                txn.driver
                    .keys(&mut |keys| keys.held_write(place(&identity, at), flush))
            })
        })
    }

    pub fn read(&self, at: FieldAt<'_>) -> Result<Option<Stored>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.held_read(place(&identity, at)))
        })
    }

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
