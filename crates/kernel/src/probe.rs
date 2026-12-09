//! The counters the bench reads off a running core.

#[cfg(feature = "counters")]
use crate::handlers::Handlers;
#[cfg(feature = "counters")]
use crate::watches::Queued;

use super::{ClientState, Core};

impl Core {
    #[must_use]
    pub fn reading(&self) -> bool {
        matches!(&self.client, ClientState::Active(client) if !client.ended())
    }

    /// The sleeping-action entries the core has examined, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn sleeping_visits(&self) -> u64 {
        self.handlers.as_ref().map_or_default(Handlers::visits)
    }

    /// What the installed engine's runtime holds, as QuickJS counts it, for the bench's floor.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn script_memory(&self) -> Option<runtime::Memory> {
        self.handlers.as_ref().map(Handlers::memory)
    }

    /// What the engine's region maps and lends, for the bench's floor.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn script_held(&self) -> Option<value::region::Held> {
        self.handlers.as_ref().map(Handlers::held)
    }

    /// Drops every block the store's engine caches, for the bench's probe.
    #[cfg(feature = "counters")]
    pub fn store_uncache(&self) {
        self.store.maintenance().uncache();
    }

    /// What the store's engine holds in memory: memtables, cached blocks, segment tables, its
    /// segments, the values its memtables hold, their sorted runs' share and the memtables as
    /// made, for the bench's floor.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_memory(&self) -> [u64; 7] {
        self.store.maintenance().memory().unwrap_or_default()
    }

    /// The lookups and scans the store was asked so far, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_operations(&self) -> u64 {
        self.store.maintenance().counters().operations
    }

    /// The entries the store's scans stepped onto so far, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_steps(&self) -> u64 {
        self.store.maintenance().steps()
    }

    /// How many times the store's folds rendered a field's value, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn field_renders(&self) -> u64 {
        self.store.fields().rendered()
    }

    /// Of the held records the store holds answered, as a reopen reads them in, how many and how
    /// many of them answered retracted (docs/spec/fields/log.yaml, Prepared), for the bench's gates.
    #[cfg(feature = "counters")]
    pub fn held_answered(&self) -> Result<(usize, usize), storage::StorageError> {
        let (counts, _) = self.store.fields().held(&[], |holds| {
            let mut counts = (0, 0);
            for record in holds.fields.values().flat_map(|field| field.recorded()) {
                if record.answer.answered() {
                    counts.0 += 1;
                    counts.1 += usize::from(record.answer.retracted());
                }
            }
            Ok(counts)
        })?;
        Ok(counts)
    }

    /// Hands the store to `work` between turns, for a gate that plays a session's links itself
    /// (frames sent and placed) as the link machine would.
    #[cfg(feature = "counters")]
    pub fn store_held(
        &self,
        work: &mut dyn FnMut(&storage::EmbeddedStore) -> Result<(), storage::StorageError>,
    ) -> Result<(), storage::StorageError> {
        work(&self.store)
    }

    /// The key buffers the store keeps between operations, and the bytes they hold, which the
    /// scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn store_spared(&self) -> (u64, u64) {
        self.store.maintenance().spared()
    }

    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn scope_written(&self) -> (u64, u64) {
        self.watches.written()
    }

    /// The runs a page's next page moving its end owed the page.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_bounded(&self) -> u64 {
        self.watches.owed_bounds()
    }

    /// The pinned ends the watch runs so far were handed to stand their starts and ends before.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_closed(&self) -> u64 {
        self.watches.closed_ends()
    }

    /// The watch runs the core took so far, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_runs(&self) -> u64 {
        self.watches.runs()
    }

    /// The rows the watches' hosted views keep asking the store of, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn watch_held(&self) -> u64 {
        self.watches.held()
    }

    /// Each watch run the core took so far, with what queued it.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn watch_causes(&self) -> &[(u32, Queued)] {
        self.watches.causes()
    }

    /// The watch `subscriber` shares, whose runs [`Self::watch_causes`] names.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn watch_of(&self, subscriber: u32) -> Option<u32> {
        self.outbox.fan.watch_of(subscriber)
    }

    /// The copied rows' entries the readers re-filed so far, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_shown_refiled(&self) -> u64 {
        self.watches.shown_refiled()
    }

    /// The providers the core's identity admission and its session holder have examined, which
    /// the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn claimant_visits(&self) -> u64 {
        self.identity.visits()
    }

    /// The calls judged against a gate or the partition so far, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn call_visits(&self) -> u64 {
        self.calls.visits()
    }

    /// The deferred calls the recalls examined, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn recall_visits(&self) -> u64 {
        self.calls.recalls()
    }

    /// The hosted calls `send_hosted` has examined, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn hosted_visits(&self) -> u64 {
        self.hosted.visits()
    }

    /// The in-flight lookups the session's client has made, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn client_looks(&self) -> u64 {
        match &self.client {
            ClientState::Active(client) => client.looks(),
            ClientState::Idle(_) => 0,
        }
    }

    /// The watches the release tick's own-write pass has examined, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_kept_visits(&self) -> u64 {
        self.watches.kept_visits()
    }

    /// The rows release ticks let go unchanged, which reach the watches kept rather than written:
    /// the scale gates count them.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn watch_kept_rows(&self) -> u64 {
        self.watches.kept_rows()
    }

    /// The sessions the supervisor has started, which the scale gates count.
    #[cfg(feature = "counters")]
    #[must_use]
    pub const fn sessions(&self) -> u64 {
        self.replication.sessions()
    }
}
