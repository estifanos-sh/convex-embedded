//! docs/spec/runtime/kernel.yaml, Gauged

#[cfg(feature = "counters")]
use storage::StorageError;

use crate::Core;
use crate::client::ClientState;
#[cfg(feature = "counters")]
use crate::open::Open;

/// docs/spec/runtime/kernel.yaml, Gauged
#[cfg(feature = "counters")]
#[derive(Default)]
pub(crate) struct Counters {
    /// docs/spec/storage/outbox.md, Crossed
    pub(crate) empties: u64,
    /// docs/spec/mutations/online.yaml, Crossed
    pub(crate) replaced: Vec<(crate::calls::CallId, Option<String>)>,
    /// docs/spec/storage/outbox.md, Reconcile
    pub(crate) replays: Vec<String>,
    panics: bool,
    pub(crate) unstood: u64,
    /// docs/spec/storage/outbox.md, Parked
    pub(crate) handed: Vec<(String, String)>,
}

#[cfg(feature = "counters")]
impl Counters {
    /// docs/spec/runtime/kernel.yaml, Reopened
    pub(crate) fn follow(&mut self, ended: &mut Self, emptied: bool) {
        self.empties = ended.empties + u64::from(emptied);
        self.replaced = std::mem::take(&mut ended.replaced);
        self.replays = std::mem::take(&mut ended.replays);
    }

    /// docs/spec/storage/end.md, Unwind
    pub(crate) fn panicked(&mut self) {
        assert!(
            !std::mem::take(&mut self.panics),
            "the bench's panic outside a store job"
        );
    }
}

#[cfg(feature = "counters")]
impl Open {
    /// docs/spec/sync/sealer.yaml, Needed
    pub(crate) fn stood(&mut self) {
        if self.sealer.online() != self.reaches() {
            self.counters.unstood += 1;
        }
    }
}

impl Core {
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn stall(&self) -> Option<String> {
        match &self.open.client {
            ClientState::Active(client) => Some(client.stall()),
            ClientState::Idle(_) => None,
        }
    }

    /// docs/spec/queries/watches.yaml, Connected
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn connected(&self) -> bool {
        self.open.replication.online()
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[cfg(feature = "counters")]
    pub fn crash(&self) {
        drop(
            self.open
                .store
                .panicked(&"the reopen gate ended the instance"),
        );
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[cfg(feature = "counters")]
    pub fn corrupted(&self) {
        self.open.store.corrupted();
    }

    /// docs/spec/storage/outbox.md, Rot
    #[cfg(feature = "counters")]
    pub fn rotted(&self) -> Result<bool, StorageError> {
        self.open.store.rotted()
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn live(&self) -> Result<usize, StorageError> {
        self.open.store.live()
    }

    /// docs/spec/storage/outbox.md, Recovery
    #[cfg(feature = "counters")]
    pub fn unlaid(&self) -> Result<(), StorageError> {
        self.open.store.unlaid()
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[cfg(feature = "counters")]
    pub fn unsynced(&self) {
        self.open.store.unsynced();
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub fn fail_sync(&self, fault: storage::outbox::Fault) {
        self.open.store.fail_sync(fault);
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn fault(&self) -> storage::outbox::Fault {
        self.open.store.fault()
    }

    /// docs/spec/storage/end.md, Unwind
    #[cfg(feature = "counters")]
    pub const fn panic_next(&mut self) {
        self.open.counters.panics = true;
    }

    #[must_use]
    pub fn reading(&self) -> bool {
        matches!(&self.open.client, ClientState::Active(client) if !client.ended())
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/ids.yaml, Prefix
    #[cfg(feature = "counters")]
    pub fn forge(&mut self, of: &str) {
        if let (Some(handlers), Some(minted)) = (&mut self.open.handlers, value::Minted::decode(of))
        {
            let mut prefix = [0u8; 8];
            prefix.copy_from_slice(&minted.bits[..8]);
            handlers.forge(prefix);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/ids.yaml, Owner
    #[cfg(feature = "counters")]
    pub const fn miswrite(&mut self) {
        self.open.peers.rooms.miswritten = Some([0x5a; 32]);
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Taken
    #[cfg(feature = "counters")]
    pub fn remint(&mut self) {
        if let ClientState::Active(client) = &mut self.open.client {
            client.remint();
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/ids.yaml, Prefix;
    /// docs/spec/sync/reclaim.yaml, Sealed
    #[cfg(feature = "counters")]
    pub fn smuggle(&mut self, id: [u8; 16]) {
        if let (Some(handlers), ClientState::Active(client)) =
            (&mut self.open.handlers, &mut self.open.client)
        {
            handlers.forge(client.smuggle(id));
        }
    }

    /// docs/spec/storage/maintenance.md, Called, Unit
    #[cfg(feature = "counters")]
    pub fn store_unpaid(&self) -> Result<bool, storage::StorageError> {
        self.open.store.maintenance().unpaid()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    pub fn outbox_anatomy(&self) -> Result<storage::outbox::Anatomy, storage::StorageError> {
        self.open.store.maintenance().outbox_anatomy()
    }

    /// docs/spec/sync/auth/partitions.yaml, Unpushed
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_partition(&self) -> String {
        self.open.store.standing().key()
    }

    /// docs/spec/storage/outbox.md, Live, Renames
    #[cfg(feature = "counters")]
    pub fn outbox_calls(
        &self,
        visit: &mut dyn FnMut(storage::outbox::Queued),
    ) -> Result<(), storage::StorageError> {
        self.open.store.maintenance().outbox_calls(visit)
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn outbox_watch(&self) {
        self.open.store.maintenance().outbox_watch();
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn outbox_drained(&self) -> Option<storage::outbox::Changed> {
        self.open.store.maintenance().outbox_drained()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn named_accounts(&self) -> Vec<(String, String)> {
        self.open
            .identity
            .named()
            .into_iter()
            .map(|(_, subject)| subject.record())
            .collect()
    }

    /// docs/spec/storage/outbox.md, Parked
    #[cfg(feature = "counters")]
    pub fn handed(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.open.counters.handed)
    }

    /// docs/spec/runtime/kernel.yaml, Loaded, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn waits_on(&self, mutation: &str) -> Option<crate::calls::Blocker> {
        self.open.calls.waits_on(
            &|call| self.host.out.waited(call) == Some(mutation),
            self.open.slot.unanswered(&self.open.store),
        )
    }

    /// docs/spec/storage/outbox.md, Live, Renames
    #[cfg(feature = "counters")]
    pub fn outbox_call(
        &self,
        id: &str,
    ) -> Result<Option<storage::outbox::Queued>, storage::StorageError> {
        self.open.store.maintenance().outbox_call(id)
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    #[cfg(feature = "counters")]
    pub fn refused_all(&self) -> Result<Vec<value::Value>, storage::StorageError> {
        self.open.store.maintenance().refused_all()
    }

    /// docs/spec/mutations/revisions.yaml, Called
    #[cfg(feature = "counters")]
    pub fn called_signed_out(
        &self,
        mutation_id: &str,
        path: &str,
    ) -> Result<Option<value::Value>, storage::StorageError> {
        self.open
            .store
            .maintenance()
            .called_in(self.open.identity.signed_out(), mutation_id, path)
    }

    /// docs/spec/mutations/revisions.yaml, Called
    #[cfg(feature = "counters")]
    pub fn called_in(
        &self,
        partition: &str,
        mutation_id: &str,
        path: &str,
    ) -> Result<Option<value::Value>, storage::StorageError> {
        self.open
            .store
            .maintenance()
            .called_in(partition, mutation_id, path)
    }

    /// docs/spec/storage/outbox.md, Parked, Forwarded
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn durable_of(&self, call: u32) -> Option<&str> {
        self.host.out.durable_of(crate::calls::CallId::Made(call))
    }

    /// docs/spec/runtime/kernel.yaml, Released, Gated
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn held_answers(&self) -> std::collections::BTreeSet<u32> {
        self.host
            .out
            .held_calls()
            .filter_map(|call| match call {
                crate::calls::CallId::Made(call) => Some(call),
                crate::calls::CallId::Relaunched(_) => None,
            })
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_shown_refiled(&self) -> u64 {
        self.open.watches.shown_refiled()
    }

    /// docs/spec/storage/outbox.md, Crossed
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn empties(&self) -> u64 {
        self.open.counters.empties
    }

    /// docs/spec/mutations/online.yaml, Crossed
    #[cfg(feature = "counters")]
    pub fn replaced(&mut self) -> Vec<(Option<u32>, Option<String>)> {
        std::mem::take(&mut self.open.counters.replaced)
            .into_iter()
            .map(|(call, durable)| match call {
                crate::calls::CallId::Made(call) => (Some(call), durable),
                crate::calls::CallId::Relaunched(_) => (None, durable),
            })
            .collect()
    }

    /// docs/spec/storage/outbox.md, Reconcile
    #[cfg(feature = "counters")]
    pub fn replays(&mut self) -> Vec<String> {
        std::mem::take(&mut self.open.counters.replays)
    }

    /// docs/spec/mutations/online.yaml, Crossed; docs/spec/fields/sealed.yaml, Unkeyed
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn seals(&self, name: &str, args: &[u8]) -> bool {
        self.open
            .handlers
            .as_ref()
            .is_some_and(|handlers| handlers.seals(name, args))
    }

    /// docs/spec/runtime/kernel.yaml, Gauged, Gated
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn ungranted(&self) -> u64 {
        self.open.calls.ungranted()
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn named(&self) -> (u64, u64) {
        let (names, misnamed) = self.open.watches.printed();
        match &self.open.client {
            ClientState::Active(_) => (0, misnamed),
            ClientState::Idle(_) => (names, misnamed),
        }
    }
}
