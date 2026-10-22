//! Document ids: the ones this device mints (`<table>|<32 hex>`, one random prefix a partition and
//! then a counter) and the deployment's own (base32 of a table number, sixteen bytes and a
//! checksum, convex-backend `id_v6.rs`), which a device maps to the ids it holds rows under.

use value::Minted;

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
        format!("{table}|{:016x}{counter:016x}", self.prefix)
    }
}

/// The table a local id was minted for, or `None` for anything that is not a local id.
pub(crate) fn owner(id: &str) -> Option<&str> {
    Minted::decode(id).map(|minted| minted.table)
}
