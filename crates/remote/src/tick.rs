#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemotePending {
    pub inflight: usize,
    pub mutations: usize,
    pub scope: usize,
    pub settlements: usize,
    pub uploads: usize,
}

impl RemotePending {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inflight == 0
            && self.mutations == 0
            && self.scope == 0
            && self.settlements == 0
            && self.uploads == 0
    }
}

/// A terminal replay meaning that is safe to surface outside the remote driver.
///
/// `Rebase` is intentionally absent: it leaves the durable envelope pending and is not a
/// settlement. A rejected verdict carries only the server's closed rejection code, while
/// conflict derives its one permitted code from the variant itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteMutationOutcome {
    Applied,
    Conflict,
    Rejected(storage::RejectionCode),
}

impl RemoteMutationOutcome {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Conflict => "conflict",
            Self::Rejected(_) => "rejected",
        }
    }

    #[must_use]
    pub fn code(self) -> Option<&'static str> {
        match self {
            Self::Applied => None,
            Self::Conflict => Some("EMBEDDED_CONFLICT"),
            Self::Rejected(code) => Some(code.as_str()),
        }
    }
}

/// Longest cause message that may leave the driver. A hosted application error is untrusted text
/// of unbounded length; a device diagnostic must stay small enough to carry on every tick.
const CAUSE_MESSAGE_MAX: usize = 512;

/// Why one replay was rejected before an `embedded:push` settlement.
///
/// This is a bounded, live-only diagnostic. It is deliberately not persisted and never enters the
/// settlement wire shape, which stays closed to `code` alone (see `push::decode_push_failure`) —
/// the durable disposition remains `EMBEDDED_REJECTED`. Without it a thrown hosted error is
/// indistinguishable from every other rejection once it reaches the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMutationCause {
    code: Option<String>,
    message: String,
}

impl RemoteMutationCause {
    pub(crate) fn new(code: Option<&str>, message: &str) -> Self {
        Self {
            code: code.map(str::to_owned),
            message: bounded_cause(message),
        }
    }

    #[must_use]
    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Move the bounded value across an FFI boundary without making it constructible there.
    #[must_use]
    pub fn into_parts(self) -> (Option<String>, String) {
        (self.code, self.message)
    }

    /// The single-line form carried on [`RemoteTick::push_error`].
    #[must_use]
    pub fn describe(&self) -> String {
        match &self.code {
            Some(code) => format!("{code}: {}", self.message),
            None => self.message.clone(),
        }
    }
}

/// Bound one untrusted single-line failure message before it rides on a tick.
pub(crate) fn bounded_cause(message: &str) -> String {
    if message.len() <= CAUSE_MESSAGE_MAX {
        return message.to_owned();
    }
    let mut end = CAUSE_MESSAGE_MAX;
    while end > 0 && !message.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &message[..end])
}

/// One terminal mutation settlement produced after its local durable transaction commits.
///
/// Its fields remain private so an application-facing transport cannot pair an arbitrary code
/// with an outcome or report revisions from another settlement. Construct it through the private
/// producer below, after [`storage::EmbeddedStore::remote_settlement_write`] succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMutationSettlement {
    mutation_id: String,
    function: String,
    outcome: RemoteMutationOutcome,
    cause: Option<RemoteMutationCause>,
    retained_revisions: Vec<storage::RetainedRevision>,
    /// Milliseconds between dispatching the push and observing its verdict.
    hosted_ms: u64,
}

impl RemoteMutationSettlement {
    #[must_use]
    pub fn mutation_id(&self) -> &str {
        &self.mutation_id
    }

    #[must_use]
    pub fn function(&self) -> &str {
        &self.function
    }

    #[must_use]
    pub fn hosted_ms(&self) -> u64 {
        self.hosted_ms
    }

    #[must_use]
    pub fn outcome(&self) -> RemoteMutationOutcome {
        self.outcome
    }

    #[must_use]
    pub fn retained_revisions(&self) -> &[storage::RetainedRevision] {
        &self.retained_revisions
    }

    /// Bounded diagnostic for a rejection the server never described in a settlement.
    #[must_use]
    pub fn cause(&self) -> Option<&RemoteMutationCause> {
        self.cause.as_ref()
    }

    /// Move the closed value across an FFI boundary without making it constructible there.
    #[must_use]
    pub fn into_parts(
        self,
    ) -> (
        String,
        String,
        RemoteMutationOutcome,
        Option<RemoteMutationCause>,
        Vec<storage::RetainedRevision>,
    ) {
        (
            self.mutation_id,
            self.function,
            self.outcome,
            self.cause,
            self.retained_revisions,
        )
    }
}

/// Captures the validated response plus envelope identity before the store commits. Calling
/// [`Self::complete`] is deliberately deferred until that commit succeeds.
#[derive(Debug)]
pub(crate) struct RemoteMutationSettlementProducer {
    mutation_id: String,
    function: String,
    outcome: RemoteMutationOutcome,
    cause: Option<RemoteMutationCause>,
    hosted_ms: u64,
}

impl RemoteMutationSettlementProducer {
    pub(crate) fn new(
        mutation_id: &str,
        function: &str,
        verdict: storage::PushVerdict,
    ) -> Option<Self> {
        let outcome = match verdict {
            storage::PushVerdict::Applied => RemoteMutationOutcome::Applied,
            storage::PushVerdict::Conflict => RemoteMutationOutcome::Conflict,
            storage::PushVerdict::Rejected(code) => RemoteMutationOutcome::Rejected(code),
            storage::PushVerdict::Rebase => return None,
        };
        Some(Self {
            mutation_id: mutation_id.to_owned(),
            function: function.to_owned(),
            outcome,
            cause: None,
            hosted_ms: 0,
        })
    }

    #[must_use]
    pub(crate) fn hosted_ms(mut self, hosted_ms: u64) -> Self {
        self.hosted_ms = hosted_ms;
        self
    }

    #[must_use]
    pub(crate) fn cause(mut self, cause: Option<RemoteMutationCause>) -> Self {
        self.cause = cause;
        self
    }

    #[must_use]
    pub(crate) fn complete(
        self,
        retained_revisions: Vec<storage::RetainedRevision>,
    ) -> RemoteMutationSettlement {
        RemoteMutationSettlement {
            mutation_id: self.mutation_id,
            function: self.function,
            outcome: self.outcome,
            cause: self.cause,
            retained_revisions,
            hosted_ms: self.hosted_ms,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteTick {
    /// Transport connectivity transition observed by the native actor.
    pub connected: Option<bool>,
    pub changed_tables: Vec<String>,
    pub rows_applied: usize,
    pub pull_attempted: usize,
    pub push_accepted: usize,
    pub push_attempted: usize,
    /// Server messages the transport delivered this tick. It counts transport frames only: rows a
    /// page write applied are reported by `rows_applied`, `pull_changes_applied` and
    /// `pull_snapshots`, never here.
    pub received: usize,
    pub reconnected: bool,
    /// Durable replays the server applied and the local store settled this tick. It counts the
    /// push lane's completed work only: a pull that sweeps projections out of a narrowed
    /// membership set is reported by `rows_applied` and `pull_snapshots`, never here.
    pub pushed: usize,
    /// Replays the server rejected this tick; skipped so one poison record cannot wedge the pump.
    pub push_failed: usize,
    /// Push calls the server re-run reported as a conflict this tick (§2 `outcome=conflict`).
    pub push_conflicts: usize,
    /// Push calls whose merge witness must be refreshed before replay can continue.
    pub push_rebases: usize,
    /// Local after-images retained because an authoritative row displaced them.
    pub retained_revisions: Vec<storage::RetainedRevision>,
    /// Ordered terminal mutation settlements produced by durable local transactions this tick.
    pub settlements: Vec<RemoteMutationSettlement>,
    pub sent: usize,
    pub store_jobs: usize,
    pub store_writes: usize,
    /// Milliseconds the actor spent blocked on store jobs this tick.
    pub store_wait_ms: u64,
    /// Wall milliseconds from the start of the actor turn to its release.
    pub turn_ms: u64,
    /// Longest hosted round trip among the settlements this tick.
    pub push_hosted_ms_max: u64,
    /// Actor milliseconds spent receiving and decoding transport frames this tick.
    pub receive_ms: u64,
    /// Actor milliseconds spent writing settlements this tick.
    pub settle_ms: u64,
    /// Actor milliseconds spent arbitrating, preparing, and sending pushes this tick.
    pub dispatch_ms: u64,
    /// Actor milliseconds spent planning changed subscription results this tick.
    pub plan_ms: u64,
    /// Milliseconds the actor waited on page writes (the async store lane) this tick.
    pub page_write_ms: u64,
    /// Milliseconds the turn parked on the deployment this tick: a new subscription's first
    /// result, or the upload lane's round trip. Pushes and progress reports never park a turn.
    pub hosted_wait_ms: u64,
    /// `RowChange` events applied from the remote pull stream this tick.
    pub pull_changes_applied: usize,
    /// Complete membership snapshots committed this tick.
    pub pull_snapshots: usize,
    /// Subscriptions this tick that failed permanently (non-transiently) — a retained result whose
    /// checkpoint manifest is incompatible, corrupt, or unsatisfiable, or a hosted cursor boundary
    /// the deployment has evicted. Each is reported once and then held without re-attempt until the
    /// input that produced it changes, so one bad subscription cannot hot-loop the one-shot pull lane
    /// (the remote protocol "reports a diagnostic, and does not silently choose or delete either").
    pub pull_diagnostics: usize,
    /// First permanent pull-application failure observed in this merged tick.
    pub pull_error: Option<String>,
    /// First rejected replay cause observed in this merged tick, as `code: message`.
    pub push_error: Option<String>,
    /// Retained-result cache keys whose entry this tick durably rewrote (Cut 7 §5). These watches
    /// are table-invisible by construction — a scalar/aggregate/transformed result changed server-side
    /// with no member/projection row — so the runtime reruns them by key, bypassing table invalidation.
    pub changed_results: Vec<String>,
    /// Authoritative durable and actor-owned work remaining after this turn.
    pub pending: Option<RemotePending>,
}

impl RemoteTick {
    pub(crate) fn has_observable_progress(&self) -> bool {
        !self.changed_tables.is_empty()
            || self.connected.is_some()
            || self.rows_applied > 0
            || self.push_accepted > 0
            || self.push_failed > 0
            || self.push_conflicts > 0
            || self.push_rebases > 0
            || self.pushed > 0
            || !self.retained_revisions.is_empty()
            || !self.settlements.is_empty()
            || self.pull_changes_applied > 0
            || self.pull_snapshots > 0
            || self.pull_diagnostics > 0
            || !self.changed_results.is_empty()
            || self.reconnected
            || self.store_writes > 0
    }

    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub(crate) fn merge(&mut self, other: Self) {
        for table in other.changed_tables {
            if !self.changed_tables.contains(&table) {
                self.changed_tables.push(table);
            }
        }
        for key in other.changed_results {
            if !self.changed_results.contains(&key) {
                self.changed_results.push(key);
            }
        }
        self.rows_applied += other.rows_applied;
        if other.connected.is_some() {
            self.connected = other.connected;
        }
        self.pull_attempted += other.pull_attempted;
        self.push_accepted += other.push_accepted;
        self.push_attempted += other.push_attempted;
        self.received += other.received;
        self.reconnected |= other.reconnected;
        self.pushed += other.pushed;
        self.push_failed += other.push_failed;
        self.push_conflicts += other.push_conflicts;
        self.push_rebases += other.push_rebases;
        self.retained_revisions.extend(other.retained_revisions);
        self.settlements.extend(other.settlements);
        self.sent += other.sent;
        self.store_jobs += other.store_jobs;
        self.store_writes += other.store_writes;
        self.store_wait_ms += other.store_wait_ms;
        self.turn_ms += other.turn_ms;
        self.push_hosted_ms_max = self.push_hosted_ms_max.max(other.push_hosted_ms_max);
        self.receive_ms += other.receive_ms;
        self.settle_ms += other.settle_ms;
        self.dispatch_ms += other.dispatch_ms;
        self.plan_ms += other.plan_ms;
        self.page_write_ms += other.page_write_ms;
        self.hosted_wait_ms += other.hosted_wait_ms;
        self.pull_changes_applied += other.pull_changes_applied;
        self.pull_snapshots += other.pull_snapshots;
        self.pull_diagnostics += other.pull_diagnostics;
        if self.pull_error.is_none() {
            self.pull_error = other.pull_error;
        }
        if self.push_error.is_none() {
            self.push_error = other.push_error;
        }
        if other.pending.is_some() {
            self.pending = other.pending;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RemoteMutationSettlement, RemoteMutationSettlementProducer, RemotePending, RemoteTick,
    };

    #[test]
    fn pending_is_empty_only_when_every_lane_is_clear() {
        assert!(RemotePending::default().is_empty());
        assert!(!RemotePending {
            mutations: 1,
            ..RemotePending::default()
        }
        .is_empty());
        assert!(!RemotePending {
            inflight: 1,
            ..RemotePending::default()
        }
        .is_empty());
        assert!(!RemotePending {
            scope: 1,
            ..RemotePending::default()
        }
        .is_empty());
        assert!(!RemotePending {
            settlements: 1,
            ..RemotePending::default()
        }
        .is_empty());
        assert!(!RemotePending {
            uploads: 1,
            ..RemotePending::default()
        }
        .is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn result_only_settlement_is_observable_without_network_chatter() {
        assert!(RemoteTick {
            push_accepted: 1,
            ..RemoteTick::default()
        }
        .has_observable_progress());
        assert!(!RemoteTick {
            received: 1,
            sent: 1,
            ..RemoteTick::default()
        }
        .has_observable_progress());
        assert!(RemoteTick {
            pushed: 1,
            ..RemoteTick::default()
        }
        .has_observable_progress());
    }

    #[test]
    fn store_write_only_ticks_are_observable_and_additive() {
        assert_eq!(RemoteTick::default().store_writes, 0);
        assert_eq!(
            RemoteTick {
                store_writes: 2,
                ..RemoteTick::default()
            },
            RemoteTick {
                store_writes: 2,
                ..RemoteTick::default()
            }
        );
        let mut tick = RemoteTick {
            store_writes: 2,
            ..RemoteTick::default()
        };
        assert!(tick.has_observable_progress());
        tick.merge(RemoteTick {
            store_writes: 3,
            ..RemoteTick::default()
        });
        assert_eq!(tick.store_writes, 5);
    }

    #[test]
    fn settlements_merge_in_completion_order() {
        let first = RemoteMutationSettlementProducer::new(
            "first",
            "documents:write",
            storage::PushVerdict::Applied,
        )
        .expect("applied is terminal")
        .complete(Vec::new());
        let second = RemoteMutationSettlementProducer::new(
            "second",
            "documents:write",
            storage::PushVerdict::Conflict,
        )
        .expect("conflict is terminal")
        .complete(Vec::new());

        let mut tick = RemoteTick {
            settlements: vec![first],
            ..RemoteTick::default()
        };
        tick.merge(RemoteTick {
            settlements: vec![second],
            ..RemoteTick::default()
        });

        assert_eq!(
            tick.settlements
                .iter()
                .map(RemoteMutationSettlement::mutation_id)
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
    }

    #[test]
    fn the_latest_explicit_connectivity_transition_wins_a_merge() {
        let mut tick = RemoteTick {
            connected: Some(true),
            ..RemoteTick::default()
        };
        tick.merge(RemoteTick {
            connected: Some(false),
            ..RemoteTick::default()
        });
        assert_eq!(tick.connected, Some(false));

        // A default tick carries `None`, which is the absence of a transition rather than a
        // transition to unknown: it must not erase the one already recorded.
        tick.merge(RemoteTick::default());
        assert_eq!(tick.connected, Some(false));
    }

    #[test]
    fn terminal_settlement_keeps_its_own_retained_revisions() {
        let revision = storage::RetainedRevision {
            table: "documents".to_owned(),
            local_document_id: "documents|local".to_owned(),
            archived_rev_id: "rev:archived".to_owned(),
            server_rev_id: Some("rev:server".to_owned()),
        };
        let settlement = RemoteMutationSettlementProducer::new(
            "mutation",
            "documents:write",
            storage::PushVerdict::Conflict,
        )
        .expect("conflict is terminal")
        .complete(vec![revision.clone()]);

        assert_eq!(settlement.retained_revisions(), [revision]);
    }
}
