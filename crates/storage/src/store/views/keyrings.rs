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

    /// docs/spec/sync/keys.yaml, Ordered: whether `principal`'s partition holds a sender record of
    /// this device's the deployment has not answered.
    pub fn unsent(&self, principal: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.keyrings_unsent_held(principal))
        })
    }

    /// Keeps what the device verified or signed since, in one commit: each log's entries after
    /// those the partition holds of it, every wrap and sender record, and the owes and unsent
    /// marks begun and ended, each pin taken, the pending deletes and membership rows begun and
    /// ended, the unanswered appends begun and answered, the joins, mints, link pins and owed
    /// anchors begun and ended, and the device the keys are held under.
    pub fn keep(&self, principal: &str, kept: &KeyringsHeld) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let fresh = txn.atomic(|| {
                let found = txn.replica_found(principal, &kept.predecessors)?;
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
                    for owed in &kept.owed {
                        keys.keyrings_owe(principal, owed);
                    }
                    for owed in &kept.cleared {
                        keys.keyrings_clear(principal, owed);
                    }
                    for unsent in &kept.unsent {
                        keys.keyrings_unsent(principal, unsent, true);
                    }
                    for sent in &kept.sent {
                        keys.keyrings_unsent(principal, sent, false);
                    }
                    for pin in &kept.pins {
                        keys.keyrings_pin(principal, pin);
                    }
                    for deleted in &kept.deleted {
                        keys.keyrings_deleted(principal, deleted, true);
                    }
                    for deleted in &kept.undeleted {
                        keys.keyrings_deleted(principal, deleted, false);
                    }
                    for member in &kept.members {
                        keys.keyrings_member(principal, member, true);
                    }
                    for member in &kept.unmembered {
                        keys.keyrings_member(principal, member, false);
                    }
                    for root in &kept.answered {
                        keys.keyrings_answered(principal, root);
                    }
                    for proposed in &kept.proposed {
                        keys.keyrings_proposed(principal, proposed);
                    }
                    for join in &kept.joins {
                        keys.keyrings_join(principal, join);
                    }
                    for token in &kept.unjoined {
                        keys.keyrings_unjoin(principal, token);
                    }
                    for mint in &kept.minted {
                        keys.keyrings_mint(principal, mint);
                    }
                    for token in &kept.unminted {
                        keys.keyrings_unmint(principal, token);
                    }
                    for link in &kept.links {
                        keys.keyrings_link(principal, link);
                    }
                    for anchor in &kept.anchors {
                        keys.keyrings_anchor(principal, anchor, true);
                    }
                    for anchor in &kept.anchored {
                        keys.keyrings_anchor(principal, anchor, false);
                    }
                    if let Some(device) = &kept.device {
                        keys.keyrings_device(principal, device);
                    }
                    if let Some(root) = &kept.confirmed {
                        keys.keyrings_confirmed(principal, root);
                    }
                    for heal in &kept.heals {
                        keys.keyrings_heal(principal, heal);
                    }
                    for healed in &kept.healed {
                        keys.keyrings_healed(principal, healed);
                    }
                    for predecessor in &kept.predecessors {
                        keys.keyrings_predecessor(principal, predecessor);
                    }
                    for device in &kept.unpredecessors {
                        keys.keyrings_unpredecessor(principal, device);
                    }
                    Ok(())
                })?;
                if found {
                    txn.replica_restored()
                } else {
                    Ok(None)
                }
            })?;
            if let Some(id) = fresh {
                *txn.store().replica_id.lock() = Some(id);
            }
            Ok(())
        })
    }
}
