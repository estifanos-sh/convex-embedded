use storage::RetainedRevision;
use storage::surface::{Changed as _, ChangedRow as _};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RemoteWork {
    pub inflight: usize,
    pub mutations: usize,
    pub scope: usize,
    pub settlements: usize,
    pub uploads: usize,
    /// docs/spec/sync/status.yaml, Paused
    pub paused: Option<Paused>,
}

/// docs/spec/sync/status.yaml, Paused
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paused {
    /// docs/spec/sync/link.yaml, Ticked
    Token,
    /// docs/spec/sync/auth/switch.yaml, Paused
    Identity,
}

/// docs/spec/sync/link.yaml, Failed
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

    /// docs/spec/errors/codes.yaml, Inadmissible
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

/// docs/spec/sync/link.yaml, Failed
const CAUSE_MESSAGE_MAX: usize = 512;

/// docs/spec/sync/link.yaml, Failed
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMutationCause {
    pub code: Option<String>,
    /// docs/spec/sync/link.yaml, Failed
    pub message: String,
}

impl RemoteMutationCause {
    pub(crate) fn new(code: Option<&str>, message: &str) -> Self {
        Self {
            code: code.map(str::to_owned),
            message: bounded_cause(message),
        }
    }
}

impl From<String> for RemoteMutationCause {
    fn from(message: String) -> Self {
        Self::new(None, &message)
    }
}

/// docs/spec/sync/link.yaml, Failed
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

/// docs/spec/sync/link.yaml, Ticked; docs/spec/sync/push.yaml, Settles
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMutationSettlement {
    pub mutation_id: String,
    /// docs/spec/storage/outbox.md, Hidden
    pub committed_at: Option<i64>,
    /// docs/spec/sync/keys.yaml, Borne
    pub commit_seq: i64,
    pub function: String,
    pub outcome: RemoteMutationOutcome,
    /// docs/spec/sync/link.yaml, Failed
    pub cause: Option<RemoteMutationCause>,
    pub retained_revisions: Vec<RetainedRevision>,
    /// docs/spec/sync/link.yaml, Ticked
    pub hosted_ms: u64,
    /// docs/spec/sync/link.yaml, Ticked
    pub rows: usize,
    /// docs/spec/sync/link.yaml, Ticked
    pub mapped: Vec<(String, String, String)>,
    /// docs/spec/sync/peers.yaml, Released
    pub framed: Option<crate::link::room::Principal>,
    /// docs/spec/sync/peers.yaml, Released, Unsigned
    pub rooms: Vec<(String, Vec<u32>)>,
}

/// docs/spec/sync/link.yaml, Ticked
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedRow {
    pub table: String,
    pub id: String,
    pub fields: Vec<String>,
    /// docs/spec/sync/keys.yaml, Deleted
    pub deleted: bool,
}

impl ChangedRow {
    /// docs/spec/sync/link.yaml, Ticked
    fn committed(commit: &storage::CommitResult) -> impl Iterator<Item = Self> + '_ {
        commit.changed.rows().map(|row| {
            let (table, id) = row.name();
            Self {
                table: table.to_owned(),
                id: id.to_owned(),
                fields: Vec::new(),
                deleted: false,
            }
        })
    }
}

/// docs/spec/mutations/revisions.yaml, Archive; docs/spec/fields/log.yaml, Flipped
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retained {
    Archive,
    Flip,
}

impl Retained {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Archive => "archive",
            Self::Flip => "flip",
        }
    }
}

/// docs/spec/sync/link.yaml, Ticked
#[derive(Debug, Clone, PartialEq)]
pub enum TickEvent {
    /// docs/spec/sync/link.yaml, Ticked
    Row(ChangedRow),
    /// docs/spec/queries/watches.yaml, `OwnWrites`, Unsettled
    Kept(storage::RowKey),
    /// docs/spec/sync/pages.yaml, Applied
    Landed(storage::RowKey),
    /// docs/spec/sync/peers.yaml, Switched, Frame
    Paged(storage::RowKey),
    /// docs/spec/sync/link.yaml, Ticked
    Revision(RetainedRevision, Retained),
    /// docs/spec/sync/link.yaml, Ticked; docs/spec/sync/push.yaml, Settles
    Settlement(Box<RemoteMutationSettlement>),
    /// docs/spec/sync/link.yaml, Ticked
    Diagnostic(RemoteMutationCause),
    /// docs/spec/sync/link.yaml, Failed
    PushError(String),
}

/// docs/spec/sync/link.yaml, Ticked
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteTick {
    /// docs/spec/sync/link.yaml, Ticked
    pub events: Vec<TickEvent>,
    /// docs/spec/sync/link.yaml, Ticked
    pub connected: Option<bool>,
    pub rows_applied: usize,
    pub pull_attempted: usize,
    pub push_accepted: usize,
    pub push_attempted: usize,
    /// docs/spec/sync/link.yaml, Ticked
    pub received: usize,
    pub reconnected: bool,
    /// docs/spec/sync/link.yaml, Ticked
    pub pushed: usize,
    /// docs/spec/sync/link.yaml, Ticked
    pub push_failed: usize,
    /// docs/spec/sync/link.yaml, Ticked
    pub push_rebases: usize,
    /// docs/spec/mutations/online.yaml, Barrier
    pub placed: usize,
    /// docs/spec/storage/ids.md, Unnamed
    pub named: Vec<String>,
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub paired: Vec<String>,
    pub sent: usize,
    pub store_jobs: usize,
    /// docs/spec/sync/link.yaml, Ticked
    pub push_hosted_ms_max: u64,
    /// docs/spec/sync/status.yaml, Hosted
    pub hosted: Vec<crate::push::Hosted>,
    /// docs/spec/sync/link.yaml, Ticked
    pub stale: usize,
    /// docs/spec/sync/link.yaml, Ticked
    pub pull_changes_applied: usize,
    /// docs/spec/sync/link.yaml, Ticked
    pub pull_snapshots: usize,
    /// docs/spec/sync/link.yaml, Ticked
    pub pull_diagnostics: usize,
    /// docs/spec/sync/link.yaml, Ticked
    pub pending: Option<RemoteWork>,
}

impl RemoteTick {
    /// docs/spec/sync/link.yaml, Ticked
    pub(crate) fn row(&mut self, row: ChangedRow) {
        self.events.push(TickEvent::Row(row));
    }

    /// docs/spec/files/hosted.yaml, Leaves
    pub(crate) fn stored(&mut self, files: Vec<String>) {
        for id in files {
            self.row(ChangedRow {
                table: "_storage".to_owned(),
                id,
                fields: Vec::new(),
                deleted: false,
            });
        }
    }

    /// docs/spec/queries/watches.yaml, Unsettled
    pub(crate) fn ended(&mut self, table: &str, id: String) {
        self.events.push(TickEvent::Row(ChangedRow {
            table: table.to_owned(),
            id,
            fields: Vec::new(),
            deleted: false,
        }));
    }

    /// docs/spec/sync/link.yaml, Ticked
    pub(crate) fn committed(&mut self, commit: &storage::CommitResult) {
        self.events
            .extend(ChangedRow::committed(commit).map(TickEvent::Row));
    }

    pub(crate) fn revisions(
        &mut self,
        revisions: impl IntoIterator<Item = RetainedRevision>,
        cause: Retained,
    ) {
        self.events.extend(
            revisions
                .into_iter()
                .map(|revision| TickEvent::Revision(revision, cause)),
        );
    }

    pub(crate) fn settlement(&mut self, settlement: RemoteMutationSettlement) {
        self.events
            .push(TickEvent::Settlement(Box::new(settlement)));
    }

    /// docs/spec/sync/link.yaml, Ticked
    pub fn diagnostic(&mut self, cause: impl Into<RemoteMutationCause>) {
        self.pull_diagnostics += 1;
        self.events.push(TickEvent::Diagnostic(cause.into()));
    }

    /// docs/spec/sync/link.yaml, Ticked
    pub(crate) fn notice(&mut self, cause: impl Into<RemoteMutationCause>) {
        self.events.push(TickEvent::Diagnostic(cause.into()));
    }

    pub(crate) fn push_error(&mut self, cause: String) {
        self.events.push(TickEvent::PushError(cause));
    }

    /// docs/spec/sync/link.yaml, Ticked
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

    /// docs/spec/sync/link.yaml, Ticked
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
        self.paired.extend(other.paired);
        self.sent += other.sent;
        self.store_jobs += other.store_jobs;
        self.push_hosted_ms_max = self.push_hosted_ms_max.max(other.push_hosted_ms_max);
        if self.hosted.is_empty() {
            self.hosted = other.hosted;
        } else {
            self.hosted.extend(other.hosted);
        }
        self.stale = self.stale.max(other.stale);
        self.pull_changes_applied += other.pull_changes_applied;
        self.pull_snapshots += other.pull_snapshots;
        self.pull_diagnostics += other.pull_diagnostics;
        if other.pending.is_some() {
            self.pending = other.pending;
        }
    }
}
