//! Document ids: the ones this device mints (`<table>|<36 hex>`, one random prefix a partition,
//! then a counter, then a check, [`Minted`]) and the deployment's own (base32 of a table number, sixteen bytes and a
//! checksum, convex-backend `id_v6.rs`), which a device maps to the ids it holds rows under.

use rustc_hash::FxHashMap;
use storage::{EmbeddedStore, StorageError};
use value::{Minted, Value};

/// Mints this runtime's local document ids: one random prefix, then a counter. The deployment
/// binds a prefix to the identity that first inserts under it, so each partition mints under a
/// prefix of its own.
pub(crate) struct Ids {
    prefix: u64,
    counter: u64,
}

impl Ids {
    pub(crate) const fn new(prefix: u64) -> Self {
        Self { prefix, counter: 0 }
    }

    pub(crate) fn renew(&mut self, prefix: u64) {
        self.prefix = prefix;
        self.counter = 0;
    }

    pub(crate) fn fresh(&mut self, table: &str) -> String {
        let counter = self.counter;
        self.counter += 1;
        let mut bits = [0u8; 16];
        bits[..8].copy_from_slice(&self.prefix.to_be_bytes());
        bits[8..].copy_from_slice(&counter.to_be_bytes());
        Minted { table, bits }.text()
    }
}

/// `value` with each id this device minted, at any position, for a row its settlement has since
/// filed under its hosted id, as that hosted id: an id an application kept still names its row.
pub(crate) fn filed(store: &EmbeddedStore, value: &mut Value) -> Result<(), StorageError> {
    let mut filed = FxHashMap::default();
    let mut refused = None;
    value.held_minted(&mut |text| {
        if refused.is_some() {
            return;
        }
        let Some((table, id)) = value::RowId::decode(text).and_then(|id| Some((id.table()?, id)))
        else {
            return;
        };
        match store.id().resolve(table, id) {
            Ok(filing) if filing.id() != text => {
                filed.insert(text.to_owned(), filing.into_id());
            }
            Ok(_) => {}
            Err(error) => refused = Some(error),
        }
    });
    if let Some(error) = refused {
        return Err(error);
    }
    if !filed.is_empty() {
        value.rename(&|text| filed.get(text).cloned());
    }
    Ok(())
}
