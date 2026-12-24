//! docs/spec/runtime/kernel.yaml, Gauged

#[cfg(feature = "counters")]
use crate::handlers::Handlers;
#[cfg(feature = "counters")]
use crate::watches::Queued;

use super::{ClientState, Core};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/sync/sealer.yaml, Needed
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn unstood(&self) -> u64 {
        self.unstood
    }

    /// docs/spec/sync/sealer.yaml, Needed
    #[cfg(feature = "counters")]
    pub(super) fn stood(&mut self) {
        if self.outbox.sealer.online() != self.reaches() {
            self.unstood += 1;
        }
    }

    #[must_use]
    pub fn reading(&self) -> bool {
        matches!(&self.client, ClientState::Active(client) if !client.ended())
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn sleeping_visits(&self) -> u64 {
        self.handlers.as_ref().map_or_default(Handlers::visits)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn script_memory(&self) -> Option<runtime::Memory> {
        self.handlers.as_ref().map(Handlers::memory)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn script_allocated(&self) -> u64 {
        self.handlers.as_ref().map_or_default(Handlers::allocated)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn script_held(&self) -> Option<value::region::Held> {
        self.handlers.as_ref().map(Handlers::held)
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/ids.yaml, Prefix
    #[cfg(feature = "counters")]
    pub fn forge(&mut self, of: &str) {
        if let (Some(handlers), Some(minted)) = (&mut self.handlers, value::Minted::decode(of)) {
            let mut prefix = [0u8; 8];
            prefix.copy_from_slice(&minted.bits[..8]);
            handlers.forge(prefix);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/ids.yaml, Owner
    #[cfg(feature = "counters")]
    pub const fn miswrite(&mut self) {
        self.peers.rooms.miswritten = Some([0x5a; 32]);
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn follows(&self) -> usize {
        match &self.client {
            ClientState::Active(client) => client.follows(),
            ClientState::Idle(_) => 0,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/reclaim.yaml, Taken
    #[cfg(feature = "counters")]
    pub fn remint(&mut self) {
        if let ClientState::Active(client) = &mut self.client {
            client.remint();
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/fields/ids.yaml, Prefix;
    /// docs/spec/sync/reclaim.yaml, Sealed
    #[cfg(feature = "counters")]
    pub fn smuggle(&mut self, id: [u8; 16]) {
        if let (Some(handlers), ClientState::Active(client)) =
            (&mut self.handlers, &mut self.client)
        {
            handlers.forge(client.smuggle(id));
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    pub fn store_uncache(&self) {
        self.store.uncache();
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_memory(&self) -> [u64; 7] {
        self.store.maintenance().memory().unwrap_or_default()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_operations(&self) -> u64 {
        self.store.maintenance().counters().operations
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_idled(&self) -> u64 {
        self.store.maintenance().counters().idled
    }

    /// docs/spec/mutations/scheduler.yaml, Retention
    #[cfg(feature = "counters")]
    pub fn store_expiry(&self) -> Result<Option<i64>, storage::StorageError> {
        self.store.schedule().expiry()
    }

    /// docs/spec/mutations/scheduler.yaml, Retention
    #[cfg(feature = "counters")]
    pub fn store_expiries(&self) -> Result<std::collections::BTreeSet<i64>, storage::StorageError> {
        let walk = storage::Walk {
            created: true,
            order: storage::Order::Asc,
            time: None,
            id: None,
            inclusive: true,
            limit: usize::MAX,
        };
        Ok(self
            .store
            .schedule()
            .page(&walk)?
            .iter()
            .filter(|job| job.state.finished())
            .map(|job| {
                job.updated_time
                    .saturating_add(storage::SCHEDULED_JOB_RETENTION_MS)
            })
            .collect())
    }

    /// docs/spec/storage/maintenance.md, Called, Unit
    #[cfg(feature = "counters")]
    pub fn store_unpaid(&self) -> Result<bool, storage::StorageError> {
        self.store.maintenance().unpaid()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_steps(&self) -> u64 {
        self.store.maintenance().steps()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn outbox_span(&self) -> (u64, u64) {
        self.store.maintenance().outbox_span()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    pub fn outbox_anatomy(&self) -> Result<storage::outbox::Anatomy, storage::StorageError> {
        self.store.maintenance().outbox_anatomy()
    }

    /// docs/spec/sync/auth/partitions.yaml, Unpushed
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_partition(&self) -> String {
        self.store.standing().key()
    }

    /// docs/spec/sync/peers.yaml, Unmade
    #[cfg(feature = "counters")]
    pub fn room_withdrawn(&self) -> Result<Vec<usize>, storage::StorageError> {
        let rooms = self.store.rooms();
        let mut withdrawn = Vec::new();
        for room in rooms.framed()? {
            let stored = rooms.read(&room)?;
            let verdicts = stored.frames.iter().flat_map(|kept| &kept.verdicts);
            withdrawn.push(verdicts.map(|verdict| verdict.units.len()).sum());
        }
        Ok(withdrawn)
    }

    /// docs/spec/sync/peers.yaml, Forked
    #[cfg(feature = "counters")]
    pub fn room_undecided(&self) -> Result<Vec<String>, storage::StorageError> {
        let rooms = self.store.rooms();
        let mut undecided = Vec::new();
        for room in rooms.framed()? {
            for kept in &rooms.read(&room)?.frames {
                undecided.extend(kept.undecided(&room)?);
            }
        }
        Ok(undecided)
    }

    /// docs/spec/storage/outbox.md, Live, Renames
    #[cfg(feature = "counters")]
    pub fn outbox_calls(
        &self,
        visit: &mut dyn FnMut(storage::outbox::Queued),
    ) -> Result<(), storage::StorageError> {
        self.store.maintenance().outbox_calls(visit)
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn outbox_watch(&self) {
        self.store.maintenance().outbox_watch();
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn outbox_drained(&self) -> Option<storage::outbox::Changed> {
        self.store.maintenance().outbox_drained()
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn named_accounts(&self) -> Vec<(String, String)> {
        self.identity
            .named()
            .into_iter()
            .map(|(_, subject)| subject.record())
            .collect()
    }

    /// docs/spec/storage/outbox.md, Parked
    #[cfg(feature = "counters")]
    pub fn handed(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.handed)
    }

    /// docs/spec/storage/outbox.md, Live, Renames
    #[cfg(feature = "counters")]
    pub fn outbox_call(
        &self,
        id: &str,
    ) -> Result<Option<storage::outbox::Queued>, storage::StorageError> {
        self.store.maintenance().outbox_call(id)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn field_renders(&self) -> u64 {
        self.store.fields().rendered()
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    #[cfg(feature = "counters")]
    pub fn refused_all(&self) -> Result<Vec<value::Value>, storage::StorageError> {
        self.store.maintenance().refused_all()
    }

    /// docs/spec/mutations/revisions.yaml, Refused
    #[cfg(feature = "counters")]
    pub fn captured(&self) -> Result<usize, storage::StorageError> {
        self.store.maintenance().captured()
    }

    /// docs/spec/mutations/revisions.yaml, Called
    #[cfg(feature = "counters")]
    pub fn called_signed_out(
        &self,
        mutation_id: &str,
        path: &str,
    ) -> Result<Option<value::Value>, storage::StorageError> {
        self.store
            .maintenance()
            .called_in(self.identity.signed_out(), mutation_id, path)
    }

    /// docs/spec/mutations/revisions.yaml, Called
    #[cfg(feature = "counters")]
    pub fn called_in(
        &self,
        partition: &str,
        mutation_id: &str,
        path: &str,
    ) -> Result<Option<value::Value>, storage::StorageError> {
        self.store
            .maintenance()
            .called_in(partition, mutation_id, path)
    }

    /// docs/spec/storage/outbox.md, Parked, Forwarded
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn durable_of(&self, call: u32) -> Option<&str> {
        self.outbox.durable_of(crate::calls::CallId::Made(call))
    }

    /// docs/spec/runtime/kernel.yaml, Gauged, Released
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn recorded_calls(&self) -> usize {
        self.outbox.recorded_calls()
    }

    /// docs/spec/runtime/kernel.yaml, Released, Gated
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn held_answers(&self) -> std::collections::BTreeSet<u32> {
        self.outbox
            .held_calls()
            .filter_map(|call| match call {
                crate::calls::CallId::Made(call) => Some(call),
                crate::calls::CallId::Relaunched(_) => None,
            })
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged; docs/spec/fields/log.yaml, Prepared
    #[cfg(feature = "counters")]
    pub fn held_answered(&self) -> Result<(usize, usize), storage::StorageError> {
        let (counts, _) = self.store.fields().held(&[], |holds| {
            let mut counts = (0, 0);
            for record in holds.fields.values().flat_map(|field| field.recorded()) {
                if record.stage.answered() {
                    counts.0 += 1;
                    counts.1 += usize::from(record.stage.retracted());
                }
            }
            Ok(counts)
        })?;
        Ok(counts)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    pub fn store_held(
        &self,
        work: &mut dyn FnMut(&storage::EmbeddedStore) -> Result<(), storage::StorageError>,
    ) -> Result<(), storage::StorageError> {
        work(&self.store)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_spared(&self) -> (u64, u64) {
        self.store.maintenance().spared()
    }

    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn scope_written(&self) -> u64 {
        self.watches.written()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_bounded(&self) -> u64 {
        self.watches.owed_bounds()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_closed(&self) -> u64 {
        self.watches.closed_ends()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn based_runs(&self) -> u64 {
        self.watches.based_runs()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_runs(&self) -> u64 {
        self.watches.runs()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn watch_held(&self) -> u64 {
        self.watches.held()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn watch_causes(&self) -> &[(u32, Queued)] {
        self.watches.causes()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn watch_of(&self, subscriber: u32) -> Option<u32> {
        self.outbox.fan.watch_of(subscriber)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_shown_refiled(&self) -> u64 {
        self.watches.shown_refiled()
    }

    /// docs/spec/storage/outbox.md, Crossed
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn empties(&self) -> u64 {
        self.empties
    }

    /// docs/spec/mutations/online.yaml, Crossed
    #[cfg(feature = "counters")]
    pub fn replaced(&mut self) -> Vec<(Option<u32>, Option<String>)> {
        std::mem::take(&mut self.replaced)
            .into_iter()
            .map(|(call, durable)| match call {
                crate::calls::CallId::Made(call) => (Some(call), durable),
                crate::calls::CallId::Relaunched(_) => (None, durable),
            })
            .collect()
    }

    /// docs/spec/runtime/kernel.yaml, Reopened
    #[cfg(feature = "counters")]
    pub(crate) fn counted(&mut self, ended: &mut Self, emptied: bool) {
        self.empties = ended.empties + u64::from(emptied);
        self.replaced = std::mem::take(&mut ended.replaced);
        self.replays = std::mem::take(&mut ended.replays);
    }

    /// docs/spec/storage/outbox.md, Reconcile
    #[cfg(feature = "counters")]
    pub fn replays(&mut self) -> Vec<String> {
        std::mem::take(&mut self.replays)
    }

    /// docs/spec/mutations/online.yaml, Crossed; docs/spec/fields/sealed.yaml, Unkeyed
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn seals(&self, name: &str, args: &[u8]) -> bool {
        self.handlers
            .as_ref()
            .is_some_and(|handlers| handlers.seals(name, args))
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn claimant_visits(&self) -> u64 {
        self.identity.visits()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn debt_visits(&self) -> u64 {
        self.outbox.fan.visits()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn call_visits(&self) -> u64 {
        self.calls.visits()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn recall_visits(&self) -> u64 {
        self.calls.recalls()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged, Gated
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn ungranted(&self) -> u64 {
        self.calls.ungranted()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged, Gated
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn providers_examined(&self) -> u64 {
        self.calls.examined()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged, Gated
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn unordered(&self) -> u64 {
        self.calls.unordered()
    }

    /// docs/spec/sync/reset.md, Carried
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn reopen_held(&self) -> bool {
        matches!(self.reopen, crate::Reopen::Held)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn hosted_visits(&self) -> u64 {
        self.hosted.visits()
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn named(&self) -> (u64, u64) {
        let (names, misnamed) = self.watches.printed();
        match &self.client {
            ClientState::Active(_) => (0, misnamed),
            ClientState::Idle(_) => (names, misnamed),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn client_looks(&self) -> u64 {
        match &self.client {
            ClientState::Active(client) => client.looks(),
            ClientState::Idle(_) => 0,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_kept_visits(&self) -> u64 {
        self.watches.kept_visits()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_kept_rows(&self) -> u64 {
        self.watches.kept_rows()
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn sessions(&self) -> u64 {
        self.replication.sessions()
    }
}
