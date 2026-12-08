use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum StorageError {
    /// The log-structured engine refused or failed an operation.
    #[error("engine: {0}")]
    Engine(lsm::Error),

    #[error("commit outcome is indeterminate; reopen before resolving its outcome: {0}")]
    CommitIndeterminate(#[source] Box<Self>),

    /// A call on a store instance a failed durable sync ended. Only a reopen serves again.
    #[error(
        "the store instance ended after a durable sync failed or a store job panicked; reopen it"
    )]
    Ended,

    /// A call on a store its host closed, in the words Convex's client refuses a call after
    /// `close` with.
    #[error("method called after shutdown began")]
    Closed,

    /// An engine or binding assumption broke (docs/spec/errors/codes.yaml, Invariant); a store
    /// job that panicked also ended the instance.
    #[error("invariant broke: {0}")]
    Invariant(String),

    #[error("invalid identifier: {0:?}")]
    InvalidIdent(String),

    #[error("reserved column name: {0}")]
    ReservedColumn(String),

    /// The store holds bytes this engine cannot read: a corrupt manifest, a missing contract or
    /// generation, a record no codec decodes. An open empties such a store and opens it afresh,
    /// its outbox kept (docs/spec/storage/layout.md, Emptied).
    #[error("incompatible store: {0}")]
    IncompatibleStore(String),

    /// The store was written under another physical layout, such as an older release's. An open
    /// empties such a store and opens it afresh, its outbox kept.
    #[error("store written under another layout: {0}")]
    Layout(String),

    /// The outbox holds what this build cannot read: the open is refused and every byte is left,
    /// the store's own too (docs/spec/storage/outbox.md, Incompatible).
    #[error("incompatible outbox: {0}")]
    Outbox(String),

    /// Input the store refuses as it stands; an assumption of its own that broke is
    /// [`Self::Invariant`].
    #[error("unsatisfiable: {0}")]
    Unsatisfiable(String),

    /// A row of a candidate generation the target schema refuses, named with its table and the
    /// remedy: the migration stops before its cutover, and the active generation is kept.
    #[error("{0}")]
    Rejected(String),

    /// What a held page disclosed or a write names that this device does not hold yet: a field held
    /// only as a manifest, a row, a file's bytes (docs/spec/errors/codes.yaml, Pending).
    #[error("{0} is not held on this device; its state has not been loaded")]
    Pending(String),

    /// Input the caller passed that the API does not accept: a plan naming an identity outside
    /// the field it edits.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// Input Convex refuses with a documented error, carried in Convex's own words: a filter's
    /// field path or evaluation.
    #[error("{0}")]
    Convex(String),

    /// An append no admitting path takes, named by the one refusal vocabulary, and the bound it
    /// crossed in the words the deployment refuses it with.
    #[error("admission refused {}: {}", .0.code(), .1)]
    Inadmissible(crate::types::Refusal, String),

    /// A bound Convex imposes, crossed, in Convex's words, which Convex raises as a plain `Error`:
    /// `limitExceeded` as any refusal of a bound (docs/spec/errors/codes.yaml, Inadmissible;
    /// docs/spec/errors/names.yaml, Convex).
    #[error("{0}")]
    Exceeded(String),

    /// A committed pull page left a row the deployment disclosed unresolvable on this replica.
    ///
    /// The invariant holds at the page-commit boundary, so this names the exact row that broke it
    /// rather than surfacing three layers later as a missing document under a server id.
    #[error(
        "the deployment's disclosed members cannot be resolved by this replica: {table} {row_id} has no {lacks}"
    )]
    Desync {
        table: String,
        row_id: String,
        lacks: &'static str,
    },

    #[error("decode: expected {expected} at column {index}, got {got}")]
    Decode {
        expected: &'static str,
        index: usize,
        got: String,
    },

    #[error("system clock is before the unix epoch")]
    Clock,

    #[error("storage owner lease: {0}")]
    Owner(#[from] std::io::Error),
}

impl StorageError {
    /// Stable cross-binding category for errors whose callers need release/repair policy.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Desync { .. } => "EMBEDDED_DESYNC",
            Self::CommitIndeterminate(_) => "EMBEDDED_COMMIT_INDETERMINATE",
            Self::Closed => "EMBEDDED_CLOSED",
            Self::Invariant(_) => "EMBEDDED_INVARIANT",
            Self::Inadmissible(..) | Self::Exceeded(_) | Self::Engine(lsm::Error::Limit { .. }) => {
                "EMBEDDED_INADMISSIBLE"
            }
            Self::InvalidArgument(_) | Self::Convex(_) => "EMBEDDED_INVALID_ARGUMENT",
            Self::Pending(_) => "EMBEDDED_PENDING",
            Self::Outbox(_) => "EMBEDDED_STORE_INCOMPATIBLE",
            Self::Ended
            | Self::IncompatibleStore(_)
            | Self::Layout(_)
            | Self::Engine(lsm::Error::Corrupt { .. }) => "EMBEDDED_STORE_ENDED",
            _ => "EMBEDDED_STORAGE",
        }
    }

    /// The refusal this error names, in the vocabulary the device and the deployment share.
    #[must_use]
    pub const fn refusal(&self) -> Option<&'static str> {
        match self {
            Self::Inadmissible(refusal, _) => Some(refusal.code()),
            Self::Exceeded(_) | Self::Engine(lsm::Error::Limit { .. }) => {
                Some(crate::types::Refusal::LimitExceeded.code())
            }
            _ => None,
        }
    }

    /// The words a caller reads: a refusal's bound in the deployment's text, a Convex refusal in
    /// Convex's, else the error's own.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Inadmissible(_, words) | Self::Convex(words) | Self::Exceeded(words) => {
                words.clone()
            }
            other => other.to_string(),
        }
    }

    /// For the bench alone: the failure of a commit the store withdrew
    /// (docs/spec/storage/outbox.md, Withdrawn).
    #[cfg(feature = "counters")]
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn withdrawn() -> Self {
        crate::keyspace::engine(lsm::Error::Withdrawn)
    }

    /// Bytes of its own the store read that `refusal` says it cannot decode as `what`.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub(crate) fn unread(what: &'static str, refusal: &value::Refusal) -> Self {
        Self::Decode {
            expected: what,
            index: 0,
            got: refusal.to_string(),
        }
    }

    /// docs/spec/runtime/limits/documents.yaml, Document: a record holds more chars than a held
    /// field's index reaches.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub(crate) fn chars() -> Self {
        Self::Inadmissible(
            crate::types::Refusal::LimitExceeded,
            "a record holds more than 268435455 chars".to_owned(),
        )
    }

    /// docs/spec/fields/kinds.yaml, Commands: a record holds more commands than a record may.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub(crate) fn crowded() -> Self {
        Self::Inadmissible(
            crate::types::Refusal::LimitExceeded,
            format!(
                "a record holds more than {} commands",
                value::Limits::RECORD_COMMANDS
            ),
        )
    }

    /// Whether the store refused what it was handed, rather than failing itself: its engine,
    /// instance, files, lease or clock, bytes of its own it cannot decode, an assumption of its
    /// own that broke, or a commit whose outcome it cannot tell.
    #[must_use]
    pub const fn refuses(&self) -> bool {
        match self {
            Self::InvalidIdent(_)
            | Self::ReservedColumn(_)
            | Self::Unsatisfiable(_)
            | Self::Rejected(_)
            | Self::Pending(_)
            | Self::InvalidArgument(_)
            | Self::Convex(_)
            | Self::Inadmissible(..)
            | Self::Exceeded(_)
            | Self::Desync { .. } => true,
            Self::Engine(_)
            | Self::Decode { .. }
            | Self::CommitIndeterminate(_)
            | Self::Ended
            | Self::Closed
            | Self::Invariant(_)
            | Self::IncompatibleStore(_)
            | Self::Layout(_)
            | Self::Outbox(_)
            | Self::Clock
            | Self::Owner(_) => false,
        }
    }

    /// This error after the rollback it forced, which either succeeded or compounds it.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn with_rollback(self, rollback: Result<(), Self>) -> Self {
        match (self, rollback) {
            (error, Ok(())) | (error @ Self::Engine(lsm::Error::Corrupt { .. }), Err(_)) => error,
            (Self::CommitIndeterminate(source), Err(rb)) => {
                Self::CommitIndeterminate(Box::new(source.with_rollback(Err(rb))))
            }
            (_, Err(Self::Ended)) | (Self::Ended, Err(_)) => Self::Ended,
            (error, Err(rb)) => Self::Invariant(format!(
                "operation failed ({error}) and ROLLBACK failed ({rb}); connection may be mid-transaction"
            )),
        }
    }
}

/// What a panic's payload says, when it carries a message: a store job's and the remote driver's
/// alike.
#[must_use]
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> Option<&str> {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
}
