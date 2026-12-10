use storage::RetainedRevision;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteWork {
    pub inflight: usize,
    pub mutations: usize,
    /// Subscriptions whose latest result the store refused; they are held, not owed, until the
    /// deployment publishes a different result.
    pub refused: usize,
    pub scope: usize,
    pub settlements: usize,
    /// docs/spec/mutations/online.yaml, Barrier
    pub owed: bool,
    /// docs/spec/fields/log.yaml, Wedged
    pub wedged: Option<Box<Wedged>>,
    pub uploads: usize,
    /// docs/spec/sync/status.yaml, Paused
    pub paused: Option<Paused>,
}

/// What the session waits on to sign in (docs/spec/sync/status.yaml, Paused).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paused {
    /// A token it asked of its holder: for its next connection, or for an identity read.
    Token,
    /// The deployment's answer of whom its token names (docs/spec/sync/auth/switch.yaml, Paused).
    Identity,
}

impl RemoteWork {
    /// docs/spec/mutations/online.yaml, Barrier
    #[must_use]
    pub const fn holds(&self) -> bool {
        self.owed && self.wedged.is_none()
    }
}

/// docs/spec/fields/log.yaml, Wedged: the typed failure a call waiting at the barrier is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wedged {
    pub code: String,
    pub refusal: Option<String>,
    pub message: String,
}

/// A record's terminal meaning that is safe to surface outside the remote driver: a rejected one
/// carries only the deployment's closed rejection code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteMutationOutcome {
    Applied,
    Rejected(crate::push::RejectionCode),
}

impl RemoteMutationOutcome {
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
/// settlement wire shape — the durable disposition remains `EMBEDDED_REJECTED`. Without it a thrown hosted error is
/// indistinguishable from every other rejection once it reaches the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMutationCause {
    pub code: Option<String>,
    /// Bounded by `CAUSE_MESSAGE_MAX` at construction.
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

impl From<String> for RemoteMutationCause {
    fn from(message: String) -> Self {
        Self::new(None, &message)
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
    /// The rows the deployment's answer carried, each as its run left it.
    pub rows: usize,
    /// Each row this mutation inserted that the settlement mapped to its hosted id, by table, local
    /// id and hosted id: the event a reader waiting for that row's hosted id waits on.
    pub mapped: Vec<(String, String, String)>,
    /// docs/spec/sync/peers.yaml, Released: the principal record its room frames project, as
    /// their signed headers state it, none for a record its commit framed in no room.
    pub framed: Option<crate::link::room::Principal>,
}

/// A replicated query refused on its own, or cleared of its refusal: reported on that query's
/// watch, never as the connection's state.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryRefusal {
    pub result_cache_key: String,
    /// Why it is refused, or `None` once it answers again.
    pub message: Option<String>,
    /// The Embedded code and refusal the deployment refused it with, when it typed the refusal.
    pub code: Option<String>,
    pub refusal: Option<String>,
    /// The `ConvexError` data the application's handler threw, which its watch's error carries.
    pub data: Option<crate::sync::Value>,
    /// The deployment time the refusal was taken up at; a refusal the device makes itself carries
    /// none, and answers at once.
    pub at: Option<i64>,
}

/// A row one turn changed: the whole row when `fields` is empty, else only those collaborative
/// fields of it, which moves none of its index keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedRow {
    pub table: String,
    pub id: String,
    pub fields: Vec<String>,
    /// docs/spec/queries/watches.yaml, Paged
    pub paged: bool,
    /// A deployment's record delivered the row deleted (docs/spec/sync/keys.yaml, Added).
    pub deleted: bool,
}

impl ChangedRow {
    /// Every row `commit` wrote or deleted, whole.
    fn committed(commit: &storage::CommitResult) -> impl Iterator<Item = Self> + '_ {
        commit.rows.iter().map(|row| Self {
            table: row.table.clone(),
            id: row.document_id.clone(),
            fields: Vec::new(),
            paged: false,
            deleted: false,
        })
    }
}

/// One thing a turn did that a host acts on, in the order the turns did them: a host applies a
/// tick's events in turn, so a row's invalidation never overtakes a result rerun before it.
#[derive(Debug, Clone, PartialEq)]
pub enum TickEvent {
    /// A row the turn changed, named so a reader of others is not run again.
    Row(ChangedRow),
    /// A row a release kept unchanged: its applied write holds it no longer, so a run that holds
    /// it withheld runs again, as does a refused run reading its table by a range
    /// (docs/spec/queries/watches.yaml, `OwnWrites`, Unsettled).
    Kept(storage::RowKey),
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
    /// either"); or a refusal the driver heals itself ([`RemoteTick::notice`]), which
    /// `pull_diagnostics` does not count.
    Diagnostic(RemoteMutationCause),
    /// A rejected replay's cause, as `code: message`.
    PushError(String),
}

/// What one driver turn did, reported to the host once the turn's durable work has committed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteTick {
    /// What the turns did that a host acts on, in order.
    pub events: Vec<TickEvent>,
    /// The latest connectivity transition observed by the native host.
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
    /// Records of this replica a push answered whose entries a feed page or a snapshot placed:
    /// each may end the wait of a deferred mutation (docs/spec/mutations/online.yaml, Barrier).
    pub placed: usize,
    /// The lineage of each pair a feed page, a snapshot or a row filed (docs/spec/storage/ids.md,
    /// Unnamed): a value rendered before it named the row by the id another replica minted.
    pub named: Vec<String>,
    pub sent: usize,
    pub store_jobs: usize,
    /// Longest hosted round trip among the settlements.
    pub push_hosted_ms_max: u64,
    /// docs/spec/sync/status.yaml, Hosted: what each push call answered this turn spent on the
    /// deployment.
    pub hosted: Vec<crate::push::Hosted>,
    /// Completions the core dropped as stale across drivers: a socket's events after it was
    /// superseded, a token for a link that moved on, an answer to nothing issued.
    pub stale: usize,
    /// `RowChange` events applied from the remote pull stream.
    pub pull_changes_applied: usize,
    /// Complete membership snapshots committed.
    pub pull_snapshots: usize,
    /// The diagnostics the latest turn reported ([`TickEvent::Diagnostic`]): a host holds its
    /// connection in error while it is not zero, and the turn after clears it.
    pub pull_diagnostics: usize,
    /// Authoritative durable and driver-owned work remaining after the latest turn.
    pub pending: Option<RemoteWork>,
}

impl RemoteTick {
    pub(crate) fn kept(&mut self, row: storage::RowKey) {
        self.events.push(TickEvent::Kept(row));
    }

    /// A row the turn changed.
    pub(crate) fn row(&mut self, row: ChangedRow) {
        self.events.push(TickEvent::Row(row));
    }

    /// What a page or settlement wrote: its commits' rows, taken from it, each `paged` where a
    /// page's `projection` disclosed it and `deleted` where its record delivered it deleted.
    pub(crate) fn projected(
        &mut self,
        projection: &mut storage::AuthoritativeApplyResult,
        paged: bool,
    ) {
        let committed = std::mem::take(&mut projection.committed);
        self.rows_applied += committed.len();
        for commit in committed {
            self.events.extend(commit.rows.into_iter().map(|row| {
                let paged = paged && projection.disclosed.contains(&row);
                let deleted = projection.deleted.contains(&row);
                TickEvent::Row(ChangedRow {
                    table: row.table,
                    id: row.document_id,
                    fields: Vec::new(),
                    paged,
                    deleted,
                })
            }));
        }
    }

    /// A row a settled record wrote, by the id the store files it under now: its pending write
    /// ended, a change whatever value the settlement left it, so a watch waiting on that write
    /// runs again though no commit moved it (docs/spec/queries/watches.yaml, Unsettled).
    pub(crate) fn ended(&mut self, table: &str, id: String) {
        self.events.push(TickEvent::Row(ChangedRow {
            table: table.to_owned(),
            id,
            fields: Vec::new(),
            paged: false,
            deleted: false,
        }));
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
    pub fn diagnostic(&mut self, cause: impl Into<RemoteMutationCause>) {
        self.pull_diagnostics += 1;
        self.events.push(TickEvent::Diagnostic(cause.into()));
    }

    /// A refusal the driver heals itself (a field's capability the deployment refused, which a
    /// page discloses again): reported, but never holding the session in error, so no watch
    /// answers from the store for it while the deployment is reachable.
    pub(crate) fn notice(&mut self, cause: impl Into<RemoteMutationCause>) {
        self.events.push(TickEvent::Diagnostic(cause.into()));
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
            || self.placed > 0
            || self.pushed > 0
            || self.pull_changes_applied > 0
            || self.pull_snapshots > 0
            || self.pull_diagnostics > 0
            || self.reconnected
    }

    /// Folds what the same turn did later into this tick: its events after this one's and its
    /// counters added.
    pub(crate) fn merge(&mut self, other: Self) {
        if self.events.is_empty() {
            self.events = other.events;
        } else {
            self.events.extend(other.events);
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
        self.push_rebases += other.push_rebases;
        self.placed += other.placed;
        if self.named.is_empty() {
            self.named = other.named;
        } else {
            self.named.extend(other.named);
        }
        self.sent += other.sent;
        self.store_jobs += other.store_jobs;
        self.push_hosted_ms_max = self.push_hosted_ms_max.max(other.push_hosted_ms_max);
        self.hosted.extend(other.hosted);
        self.stale = self.stale.max(other.stale);
        self.pull_changes_applied += other.pull_changes_applied;
        self.pull_snapshots += other.pull_snapshots;
        self.pull_diagnostics += other.pull_diagnostics;
        if other.pending.is_some() {
            self.pending = other.pending;
        }
    }
}
