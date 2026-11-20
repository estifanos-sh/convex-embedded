use super::scoped;
use crate::keyspace::keyrings::KeyringsHeld;
use crate::store::StorageError;

scoped! { Keyrings }

/// docs/spec/sync/keys.yaml, Held
impl Keyrings<'_> {
    /// Everything `principal`'s partition holds of its keyrings.
    pub fn held(&self, principal: &str) -> Result<KeyringsHeld, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.keyrings_held(principal)))
    }

    /// Keeps what the device verified or signed since, in one commit: each log's entries after
    /// those the partition holds of it, and every wrap and sender record.
    pub fn keep(&self, principal: &str, kept: &KeyringsHeld) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                txn.driver.keys(&mut |keys| {
                    for (root, entries) in &kept.logs {
                        let from = keys.keyrings_length(principal, root)?;
                        keys.keyrings_entries(principal, root, from, entries);
                    }
                    for wrap in &kept.wraps {
                        keys.keyrings_wrap(principal, wrap);
                    }
                    for sender in &kept.senders {
                        keys.keyrings_sender(principal, sender);
                    }
                    Ok(())
                })
            })
        })
    }
}
