use std::collections::BTreeSet;

use crate::keyspace::keyrings::{KeyringWrap, KeyringsHeld, SenderState};
use crate::store::StorageError;
use crate::store::receivers::scoped;

scoped! { Keyrings }

/// docs/spec/sync/keys.yaml, Held
impl Keyrings<'_> {
    pub fn held(&self, principal: &str) -> Result<KeyringsHeld, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.keyrings_held(principal)))
    }

    /// docs/spec/sync/sealer.yaml, Owes
    pub fn owed(&self, principal: &str) -> Result<Vec<crate::KeyringOwed>, StorageError> {
        self.store
            .read(|txn| txn.driver.keys(&mut |keys| keys.keyrings_owed(principal)))
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub fn rooted(&self, principal: &str, root: &[u8; 32]) -> Result<KeyringsHeld, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.keyrings_rooted(principal, root))
        })
    }

    /// docs/spec/sync/peers.yaml, Keyrings
    pub fn wrapped(
        &self,
        principal: &str,
        wrap: (&[u8; 32], &[u8; 16]),
    ) -> Result<Option<KeyringWrap>, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.keyrings_wrapped(principal, wrap))
        })
    }

    /// docs/spec/sync/keys.yaml, Withheld
    pub fn unsent_roots(
        &self,
        principal: &str,
        handle: &str,
    ) -> Result<Vec<([u8; 32], SenderState)>, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.keyrings_unsent_roots(principal, handle))
        })
    }

    /// docs/spec/sync/keys.yaml, Withheld
    pub fn pushed_handles(
        &self,
        push: &crate::push::Push,
        sealed: &[crate::types::SealedImage],
    ) -> Result<BTreeSet<[u8; seal::HANDLE]>, StorageError> {
        self.store.read(|txn| txn.pushed_handles(push, sealed))
    }

    /// docs/spec/sync/keys.yaml, Withheld
    pub fn unsent_any(&self, principal: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.driver
                .keys(&mut |keys| keys.keyrings_unsent_any(principal))
        })
    }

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
                    for owed in &kept.owed {
                        keys.keyrings_owe(principal, owed);
                    }
                    for owed in &kept.cleared {
                        keys.keyrings_clear(principal, owed);
                    }
                    for unsent in &kept.unsent {
                        keys.keyrings_unsent(principal, unsent, Some(SenderState::Unanswered))?;
                    }
                    for refused in &kept.refused {
                        keys.keyrings_unsent(principal, refused, Some(SenderState::Refused))?;
                    }
                    for sent in &kept.sent {
                        keys.keyrings_unsent(principal, sent, None)?;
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
                    for proposed in kept.proposed.values() {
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
                    for invite in &kept.unlinked {
                        keys.keyrings_unlink(principal, invite);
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
                    if let Some(attempt) = &kept.attempt {
                        keys.keyrings_attempt(principal, attempt);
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
                    keys.keyrings_conditions(principal, kept)
                })?;
                // docs/spec/storage/outbox.md, Seals
                txn.queued_bore(kept.proposed.values())?;
                txn.queued_owe(&kept.owed)
            })
        })
    }
}

/// docs/spec/fields/sealed.yaml, File
pub fn stored<'v>(values: impl Iterator<Item = &'v value::Value>) -> BTreeSet<String> {
    let mut files = BTreeSet::new();
    let mut found = |id: &str| {
        if id.starts_with("_storage|") {
            files.insert(id.to_owned());
        }
    };
    for value in values {
        value.held_minted(&mut found);
    }
    files
}

/// docs/spec/sync/keys.yaml, Withheld; docs/spec/sync/seal.yaml, Enveloped
pub fn handles(
    args: &value::Value,
    sealed: &[crate::types::SealedImage],
    heads: &[Vec<u8>],
) -> BTreeSet<[u8; seal::HANDLE]> {
    let arguments = match args {
        value::Value::Object(args) => Some(args.values()),
        _ => None,
    };
    arguments
        .into_iter()
        .flatten()
        .filter_map(|value| match value {
            value::Value::Bytes(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
        .chain(sealed.iter().map(|image| image.envelope.as_slice()))
        .chain(heads.iter().map(Vec::as_slice))
        .filter_map(|bytes| seal::sealed_under(bytes).ok())
        .map(|under| under.handle)
        .collect()
}
