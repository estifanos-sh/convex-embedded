use std::fmt;

use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum StorageError {
    /// The log-structured engine refused or failed an operation.
    Engine(lsm::Error),

    CommitIndeterminate(#[source] Box<Self>),

    /// A call on a store instance a failed durable sync ended. Only a reopen serves again.
    Ended,

    /// A call on a store its host closed, in the words Convex's client refuses a call after
    /// `close` with.
    Closed,

    /// An engine or binding assumption broke (docs/spec/errors/codes.yaml, Invariant); a store
    /// job that panicked also ended the instance.
    Invariant(String),

    InvalidIdent(String),

    ReservedColumn(String),

    /// The store holds bytes this engine cannot read: a corrupt manifest, a missing contract or
    /// generation, a record no codec decodes. An open empties such a store and opens it afresh,
    /// its outbox kept (docs/spec/storage/layout.md, Emptied).
    IncompatibleStore(String),

    /// The store was written under another physical layout, such as an older release's. An open
    /// empties such a store and opens it afresh, its outbox kept.
    Layout(String),

    /// The outbox holds what this build cannot read: the open is refused and every byte is left,
    /// the store's own too (docs/spec/storage/outbox.md, Incompatible).
    Outbox(String),

    /// Input the store refuses as it stands; an assumption of its own that broke is
    /// [`Self::Invariant`].
    Unsatisfiable(String),

    /// A row of a candidate generation the target schema refuses, named with its table and the
    /// remedy: the migration stops before its cutover, and the active generation is kept.
    Rejected(String),

    /// What a held page disclosed or a write names that this device does not hold yet: a field held
    /// only as a manifest, a row, a file's bytes (docs/spec/errors/codes.yaml, Unheld).
    Unheld(String),

    /// Input the caller passed that the API does not accept: a plan naming an identity outside
    /// the field it edits.
    InvalidArgument(String),

    /// Input Convex refuses with a documented error, carried in Convex's own words: a filter's
    /// field path or evaluation.
    Convex(String),

    /// An append no admitting path takes, named by the one refusal vocabulary, and the bound it
    /// crossed in the words the deployment refuses it with.
    Inadmissible(crate::types::Refusal, String),

    /// A bound Convex imposes, crossed, in Convex's words, which Convex raises as a plain `Error`:
    /// `limitExceeded` as any refusal of a bound (docs/spec/errors/codes.yaml, Inadmissible;
    /// docs/spec/errors/names.yaml, Convex).
    Exceeded(String),

    /// docs/spec/errors/codes.yaml, Desync
    Desync {
        table: String,
        row_id: String,
        lacks: &'static str,
    },

    Decode {
        expected: &'static str,
        index: usize,
        got: String,
    },

    Clock,

    Owner(#[from] std::io::Error),
}

/// docs/spec/sync/contracts.yaml, Derived
impl fmt::Display for StorageError {
    #[expect(
        clippy::use_debug,
        reason = "docs/engineering/size.yaml, Errors; docs/spec/sync/contracts.yaml, Derived"
    )]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Engine(error) => write!(f, "engine: {error}"),
            Self::CommitIndeterminate(error) => write!(
                f,
                "commit outcome is indeterminate; reopen before resolving its outcome: {error}"
            ),
            Self::Ended => f.write_str(
                "the store instance ended after a durable sync failed or a store job panicked; reopen it",
            ),
            Self::Closed => f.write_str(value::Codes::embedded_closed()),
            Self::Invariant(what) => write!(f, "invariant broke: {what}"),
            Self::InvalidIdent(name) => write!(f, "invalid identifier: {name:?}"),
            Self::ReservedColumn(name) => write!(f, "reserved column name: {name}"),
            Self::IncompatibleStore(what) => write!(f, "incompatible store: {what}"),
            Self::Layout(what) => write!(f, "store written under another layout: {what}"),
            Self::Outbox(what) => write!(f, "incompatible outbox: {what}"),
            Self::Unsatisfiable(what) => write!(f, "unsatisfiable: {what}"),
            Self::Rejected(words) | Self::Convex(words) | Self::Exceeded(words) => {
                f.write_str(words)
            }
            Self::Unheld(what) => write!(
                f,
                "{what} is not held on this device; its state has not been loaded"
            ),
            Self::InvalidArgument(what) => write!(f, "invalid argument: {what}"),
            Self::Inadmissible(refusal, words) => {
                write!(f, "admission refused {}: {words}", refusal.code())
            }
            Self::Desync {
                table,
                row_id,
                lacks,
            } => write!(
                f,
                "{}: {table} {row_id} has no {lacks}",
                value::Codes::embedded_desync()
            ),
            Self::Decode {
                expected,
                index,
                got,
            } => write!(f, "decode: expected {expected} at column {index}, got {got}"),
            Self::Clock => f.write_str("system clock is before the unix epoch"),
            Self::Owner(error) => write!(f, "storage owner lease: {error}"),
        }
    }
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
            Self::Unheld(_) => "EMBEDDED_UNHELD",
            Self::Outbox(_) => "EMBEDDED_STORE_INCOMPATIBLE",
            Self::Ended
            | Self::IncompatibleStore(_)
            | Self::Layout(_)
            | Self::Engine(lsm::Error::Corrupt { .. }) => "EMBEDDED_STORE_ENDED",
            _ => "EMBEDDED_STORAGE",
        }
    }

    /// docs/spec/storage/end.md, Failed
    #[must_use]
    pub const fn rereads(&self) -> bool {
        matches!(self, Self::Engine(lsm::Error::Io { .. }))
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

    /// docs/spec/runtime/limits/documents.yaml, Document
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
            | Self::Unheld(_)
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
