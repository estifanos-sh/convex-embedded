use storage::RetainedRevision;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemotePending {
    pub inflight: usize,
    pub mutations: usize,
    /// Subscriptions whose latest result the store refused; they are held, not owed, until the
    /// deployment publishes a different result.
    pub refused: usize,
    pub scope: usize,
    pub settlements: usize,
    pub uploads: usize,
}

/// A terminal replay meaning that is safe to surface outside the remote driver.
///
/// `Rebase` is intentionally absent: it leaves the durable envelope pending and is not a
/// settlement. A rejected verdict carries only the server's closed rejection code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteMutationOutcome {
    Applied,
    Rejected(crate::push::RejectionCode),
}

impl RemoteMutationOutcome {
    /// The terminal meaning of a hosted verdict, or `None` for a rebase, which settles nothing.
    pub(crate) fn settled(verdict: crate::push::PushVerdict) -> Option<Self> {
        match verdict {
            crate::push::PushVerdict::Applied => Some(Self::Applied),
            crate::push::PushVerdict::Rejected(code) => Some(Self::Rejected(code)),
            crate::push::PushVerdict::Rebase => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Rejected(_) => "rejected",
        }
    }

    /// The law an inadmissible append broke, apart from the code that says it was one.
    #[must_use]
    pub const fn refusal(self) -> Option<storage::Refusal> {
        match self {
            Self::Rejected(crate::push::RejectionCode::Inadmissible(refusal)) => Some(refusal),
            Self::Applied | Self::Rejected(_) => None,
        }
    }

    #[must_use]
    pub fn code(self) -> Option<&'static str> {
        match self {
            Self::Applied => None,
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
    pub code: Option<String>,
    /// Bounded by [`CAUSE_MESSAGE_MAX`] at construction.
    pub message: String,
}

impl RemoteMutationCause {
    pub(crate) fn new(code: Option<&str>, message: &str) -> Self {
        Self {
            code: code.map(str::to_owned),
            message: bounded_cause(message),
        }
    }

    /// The single-line form carried on [`TickEvent::PushError`].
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMutationSettlement {
    pub mutation_id: String,
    pub function: String,
    pub outcome: RemoteMutationOutcome,
    /// Bounded diagnostic for a rejection the server never described in a settlement.
    pub cause: Option<RemoteMutationCause>,
    pub retained_revisions: Vec<RetainedRevision>,
    /// Milliseconds between dispatching the push and observing its verdict.
    pub hosted_ms: u64,
}

/// A replicated query refused on its own, or cleared of its refusal: reported on that query's
/// watch, never as the connection's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryRefusal {
    pub result_cache_key: String,
    /// Why it is refused, or `None` once it answers again.
    pub message: Option<String>,
}

/// A row one turn changed: the whole row when `fields` is empty, else only those collaborative
/// fields of it, which moves none of its index keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedRow {
    pub table: String,
    pub id: String,
    pub fields: Vec<String>,
}

impl ChangedRow {
    /// Every row `commit` wrote or deleted, whole.
    pub(crate) fn committed(commit: &storage::CommitResult) -> impl Iterator<Item = Self> + '_ {
        commit.rows.iter().map(|row| Self {
            table: row.table.clone(),
            id: row.document_id.clone(),
            fields: Vec::new(),
        })
    }
}

/// One thing a turn did that a host acts on, in the order the turns did them: a host applies a
/// tick's events in turn, so a row's invalidation never overtakes a result rerun before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickEvent {
    /// A row the turn changed, named so a reader of others is not run again.
    Row(ChangedRow),
    /// A retained result's cache key whose entry the turn durably rewrote. These watches are
    /// table-invisible by construction (a scalar, aggregate or transformed result changed
    /// server-side with no member or projection row), so the runtime reruns them by key.
    Result(String),
    /// A replicated query whose refusal began or ended.
    Refusal(QueryRefusal),
    /// A local after-image retained because an authoritative row displaced it.
    Revision(RetainedRevision),
    /// A terminal mutation settlement, after its local durable transaction committed.
    Settlement(RemoteMutationSettlement),
    /// A subscription that failed permanently: a retained result whose checkpoint manifest is
    /// incompatible, corrupt or unsatisfiable, or a hosted cursor boundary the deployment
    /// evicted. Each is reported once and then held without re-attempt until its input changes
    /// (the remote protocol "reports a diagnostic, and does not silently choose or delete
    /// either").
    Diagnostic(String),
    /// A rejected replay's cause, as `code: message`.
    PushError(String),
}

/// What one driver turn did, reported to the host once the turn's durable work has committed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteTick {
    /// What the turns did that a host acts on, in order.
    pub events: Vec<TickEvent>,
    /// The latest connectivity transition observed by the native actor.
    pub connected: Option<bool>,
    pub rows_applied: usize,
    pub pull_attempted: usize,
    pub push_accepted: usize,
    pub push_attempted: usize,
    /// Server messages the transport delivered. It counts transport frames only: rows a page
    /// write applied are reported by `rows_applied`, `pull_changes_applied` and `pull_snapshots`,
    /// never here.
    pub received: usize,
    pub reconnected: bool,
    /// Durable replays the server applied and the local store settled. It counts the push lane's
    /// completed work only: a pull that sweeps projections out of a narrowed membership set is
    /// reported by `rows_applied` and `pull_snapshots`, never here.
    pub pushed: usize,
    /// Replays the server rejected; skipped so one poison record cannot wedge the pump.
    pub push_failed: usize,
    /// Push calls whose merge witness must be refreshed before replay can continue.
    pub push_rebases: usize,
    pub sent: usize,
    pub store_jobs: usize,
    pub store_writes: usize,
    /// Milliseconds the actor spent blocked on store jobs.
    pub store_wait_ms: u64,
    /// Wall milliseconds from the start of the actor turn to its release.
    pub turn_ms: u64,
    /// Longest hosted round trip among the settlements.
    pub push_hosted_ms_max: u64,
    /// Actor milliseconds spent receiving and decoding transport frames.
    pub receive_ms: u64,
    /// Actor milliseconds spent writing settlements.
    pub settle_ms: u64,
    /// Actor milliseconds spent arbitrating, preparing, and sending pushes.
    pub dispatch_ms: u64,
    /// Actor milliseconds spent planning changed subscription results.
    pub plan_ms: u64,
    /// Milliseconds the actor waited on page writes (the async store lane).
    pub page_write_ms: u64,
    /// Milliseconds the turn parked on the deployment: a new subscription's first result, or the
    /// upload lane's round trip. Pushes and progress reports never park a turn.
    pub hosted_wait_ms: u64,
    /// `RowChange` events applied from the remote pull stream.
    pub pull_changes_applied: usize,
    /// Complete membership snapshots committed.
    pub pull_snapshots: usize,
    /// The diagnostics the latest turn reported ([`TickEvent::Diagnostic`]): a host holds its
    /// connection in error while it is not zero, and the turn after clears it.
    pub pull_diagnostics: usize,
    /// Authoritative durable and actor-owned work remaining after the latest turn.
    pub pending: Option<RemotePending>,
}

impl RemoteTick {
    /// A row the turn changed.
    pub(crate) fn row(&mut self, row: ChangedRow) {
        self.events.push(TickEvent::Row(row));
    }

    /// Every row `commit` wrote or deleted, whole.
    pub(crate) fn committed(&mut self, commit: &storage::CommitResult) {
        self.events
            .extend(ChangedRow::committed(commit).map(TickEvent::Row));
    }

    pub(crate) fn result(&mut self, key: String) {
        self.events.push(TickEvent::Result(key));
    }

    pub(crate) fn refusals(&mut self, refusals: impl IntoIterator<Item = QueryRefusal>) {
        self.events
            .extend(refusals.into_iter().map(TickEvent::Refusal));
    }

    pub(crate) fn revisions(&mut self, revisions: impl IntoIterator<Item = RetainedRevision>) {
        self.events
            .extend(revisions.into_iter().map(TickEvent::Revision));
    }

    pub(crate) fn settlement(&mut self, settlement: RemoteMutationSettlement) {
        self.events.push(TickEvent::Settlement(settlement));
    }

    /// A permanent pull failure the turn reports.
    pub fn diagnostic(&mut self, error: String) {
        self.pull_diagnostics += 1;
        self.events.push(TickEvent::Diagnostic(error));
    }

    pub(crate) fn push_error(&mut self, cause: String) {
        self.events.push(TickEvent::PushError(cause));
    }

    pub(crate) fn settled(&self) -> bool {
        self.events
            .iter()
            .any(|event| matches!(event, TickEvent::Settlement(_)))
    }

    /// Folds a later turn's tick into this one, as a host applying the two in turn would see
    /// them: its events after this one's, its counters added, and the state it carries (its
    /// connectivity, pending snapshot and diagnostics) the latest.
    pub fn then(&mut self, later: Self) {
        let diagnostics = later.pull_diagnostics;
        self.merge(later);
        self.pull_diagnostics = diagnostics;
    }

    pub(crate) fn has_observable_progress(&self) -> bool {
        !self.events.is_empty()
            || self.connected.is_some()
            || self.rows_applied > 0
            || self.push_accepted > 0
            || self.push_failed > 0
            || self.push_rebases > 0
            || self.pushed > 0
            || self.pull_changes_applied > 0
            || self.pull_snapshots > 0
            || self.pull_diagnostics > 0
            || self.reconnected
            || self.store_writes > 0
    }

    /// Folds what the same turn did later into this tick: its events after this one's and its
    /// counters added.
    pub(crate) fn merge(&mut self, other: Self) {
        self.events.extend(other.events);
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
        self.push_rebases += other.push_rebases;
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
        if other.pending.is_some() {
            self.pending = other.pending;
        }
    }
}
