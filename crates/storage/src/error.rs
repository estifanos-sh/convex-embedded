use std::fmt;

use thiserror::Error;

#[derive(Clone, Debug, Error)]
#[non_exhaustive]
pub enum StorageError {
    Engine(lsm::Error),

    CommitIndeterminate(#[source] Box<Self>),

    /// docs/spec/storage/end.md, Sync
    Ended,

    Closed,

    /// docs/spec/errors/codes.yaml, Invariant
    Invariant(String),

    InvalidIdent(String),

    ReservedColumn(String),

    /// docs/spec/storage/layout.md, Emptied
    IncompatibleStore(String),

    /// docs/spec/storage/layout.md, Emptied
    Layout(String),

    /// docs/spec/storage/outbox.md, Incompatible
    Outbox(String),

    Unsatisfiable(String),

    Rejected(String),

    /// docs/spec/errors/codes.yaml, Unheld
    Unheld(String),

    /// docs/spec/fields/base.yaml, Restart
    Rewound(String),

    /// docs/spec/errors/codes.yaml, Argument
    InvalidArgument(String),

    Convex(String),

    /// docs/spec/errors/codes.yaml, Inadmissible
    Inadmissible(crate::types::Refusal, String),

    /// docs/spec/errors/codes.yaml, Inadmissible; docs/spec/errors/names.yaml, Convex
    Exceeded(String),

    /// docs/spec/errors/codes.yaml, Desync
    Desync {
        table: String,
        row_id: String,
        lacks: &'static str,
    },

    /// docs/spec/storage/end.md, Failed; docs/spec/errors/codes.yaml, Argument
    Decode {
        expected: &'static str,
        index: usize,
        got: String,
    },

    Clock,

    Owner(#[source] std::sync::Arc<std::io::Error>),
}

impl From<std::io::Error> for StorageError {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(error: std::io::Error) -> Self {
        Self::Owner(std::sync::Arc::new(error))
    }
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
            Self::Rewound(what) => write!(
                f,
                "{what} was written from a state this device no longer holds, past which another writer's change landed"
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
    /// docs/spec/errors/codes.yaml, Stable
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
            Self::InvalidArgument(_) | Self::Convex(_) | Self::Decode { .. } => {
                "EMBEDDED_INVALID_ARGUMENT"
            }
            // docs/spec/storage/migration.md, Failure
            Self::Rejected(_) => "EMBEDDED_DEFINITION",
            Self::Unheld(_) => "EMBEDDED_UNHELD",
            Self::Rewound(_) => "EMBEDDED_REJECTED",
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
        matches!(
            self,
            Self::Engine(lsm::Error::Io { .. } | lsm::Error::Full { .. })
        )
    }

    /// docs/spec/errors/codes.yaml, Inadmissible; docs/spec/errors/codes.yaml, Storage
    #[must_use]
    pub const fn refusal(&self) -> Option<&'static str> {
        match self {
            Self::Inadmissible(refusal, _) => Some(refusal.code()),
            Self::Exceeded(_) | Self::Engine(lsm::Error::Limit { .. }) => {
                Some(crate::types::Refusal::LimitExceeded.code())
            }
            Self::Engine(lsm::Error::Full { .. }) => Some("full"),
            _ => None,
        }
    }

    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Inadmissible(_, words)
            | Self::InvalidArgument(words)
            | Self::Convex(words)
            | Self::Exceeded(words) => words.clone(),
            other => other.to_string(),
        }
    }

    /// docs/spec/storage/outbox.md, Withdrawn
    #[cfg(feature = "counters")]
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn withdrawn() -> Self {
        Self::CommitIndeterminate(Box::new(Self::Engine(lsm::Error::Withdrawn)))
    }

    /// docs/spec/storage/end.md, Sync
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn unlaid() -> Self {
        Self::Engine(lsm::Error::Io {
            file: "outbox".to_owned(),
            detail: "a durable sync failed and the disk lost the writes it covered; none of them was applied".to_owned(),
        })
    }

    /// docs/spec/storage/end.md, Sync
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn unsure() -> Self {
        Self::CommitIndeterminate(Box::new(Self::Engine(lsm::Error::Io {
            file: "outbox".to_owned(),
            detail: "a durable sync failed and the disk kept some of the writes it covered and lost others".to_owned(),
        })))
    }

    /// docs/spec/storage/end.md, Corrupt; docs/spec/storage/layout.md, Emptied
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn corrupt(what: &'static str, detail: String) -> Self {
        Self::Engine(lsm::Error::Corrupt { what, detail })
    }

    /// docs/spec/storage/end.md, Corrupt, Failed
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub(crate) fn unread(what: &'static str, refusal: &value::Refusal) -> Self {
        Self::corrupt(what, refusal.to_string())
    }

    /// docs/spec/storage/end.md, Failed
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub(crate) fn undecoded(what: &'static str, got: String) -> Self {
        Self::Decode {
            expected: what,
            index: 0,
            got,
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

    /// docs/spec/fields/kinds.yaml, Commands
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

    #[must_use]
    pub const fn refuses(&self) -> bool {
        match self {
            Self::InvalidIdent(_)
            | Self::ReservedColumn(_)
            | Self::Unsatisfiable(_)
            | Self::Rejected(_)
            | Self::Unheld(_)
            | Self::Rewound(_)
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

#[must_use]
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> Option<&str> {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
}
