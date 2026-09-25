use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum StorageError {
    #[error("turso: {0}")]
    Turso(Box<turso_core::LimboError>),

    #[error("{operation} io step failed for {sql:?}: {source}")]
    IoStep {
        operation: &'static str,
        sql: String,
        #[source]
        source: Box<turso_core::LimboError>,
    },

    /// The log-structured engine refused or failed an operation.
    #[error("engine: {0}")]
    Engine(lsm::Error),

    #[error("commit outcome is indeterminate; reopen before resolving its outcome: {0}")]
    CommitIndeterminate(#[source] Box<Self>),

    /// A call on a store instance a failed durable sync ended. Only a reopen serves again.
    #[error("the store instance ended after a durable sync failed; reopen it")]
    Ended,

    #[error("invalid identifier: {0:?}")]
    InvalidIdent(String),

    #[error("reserved column name: {0}")]
    ReservedColumn(String),

    #[error("incompatible store: {0}")]
    IncompatibleStore(String),

    #[error("unsatisfiable: {0}")]
    Unsatisfiable(String),

    /// A field this replica neither created nor has pulled: the deployment has not yet disclosed
    /// the canonical lineage its identities are scoped by, so nothing is authored into it.
    #[error("merge field {0} awaits its canonical lineage from a pull")]
    LineagePending(String),

    /// An append no admitting path takes, named by the one refusal vocabulary.
    #[error("merge admission refused {0}")]
    Inadmissible(merge::Refusal),

    /// A committed pull page left a row the deployment disclosed unresolvable on this replica.
    ///
    /// The invariant holds at the page-commit boundary, so this names the exact row that broke it
    /// rather than surfacing three layers later as a missing document under a server id.
    #[error(
        "the deployment's disclosed members cannot be resolved by this replica: {table} {row_id}"
    )]
    Desync { table: String, row_id: String },

    #[error("decode: expected {expected} at column {index}, got {got}")]
    Decode {
        expected: &'static str,
        index: usize,
        got: String,
    },

    #[error("invalid scan cursor: {0}")]
    InvalidCursor(String),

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
            Self::Ended => "EMBEDDED_STORE_ENDED",
            Self::Inadmissible(_) => "EMBEDDED_INADMISSIBLE",
            Self::LineagePending(_) => "EMBEDDED_LINEAGE_PENDING",
            _ => "EMBEDDED_STORAGE",
        }
    }

    /// True when retrying the same storage operation may succeed without changing its input.
    ///
    /// Busy/locking/schema races are ordinary concurrency outcomes, and an I/O step can fail while
    /// the browser is suspending, reclaiming OPFS handles, or under temporary resource pressure.
    /// These failures must not permanently quarantine an otherwise valid authoritative result.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::IoStep { source, .. } | Self::Turso(source) => is_transient_turso(source),
            Self::Owner(error) => matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
            ),
            Self::Clock
            | Self::CommitIndeterminate(_)
            | Self::Decode { .. }
            | Self::Ended
            | Self::Engine(_)
            | Self::Desync { .. }
            | Self::Inadmissible(_)
            | Self::IncompatibleStore(_)
            | Self::InvalidCursor(_)
            | Self::InvalidIdent(_)
            | Self::LineagePending(_)
            | Self::ReservedColumn(_)
            | Self::Unsatisfiable(_) => false,
        }
    }
}

fn is_transient_turso(error: &turso_core::LimboError) -> bool {
    matches!(
        error,
        turso_core::LimboError::Busy
            | turso_core::LimboError::BusySnapshot
            | turso_core::LimboError::CheckpointFailed(_)
            | turso_core::LimboError::CommitDependencyAborted
            | turso_core::LimboError::Conflict(_)
            | turso_core::LimboError::LockingError(_)
            | turso_core::LimboError::OutOfMemory
            | turso_core::LimboError::SchemaConflict
            | turso_core::LimboError::SchemaUpdated
            | turso_core::LimboError::TableLocked
            | turso_core::LimboError::WriteWriteConflict
    )
}

impl StorageError {
    pub(crate) fn commit(self) -> Self {
        match &self {
            Self::Turso(source) | Self::IoStep { source, .. }
                if matches!(source.as_ref(), turso_core::LimboError::CompletionError(_)) =>
            {
                Self::CommitIndeterminate(Box::new(self))
            }
            _ => self,
        }
    }

    /// This error after the rollback it forced, which either succeeded or compounds it.
    pub(crate) fn with_rollback(self, rollback: Result<(), Self>) -> Self {
        match (self, rollback) {
            (error, Ok(())) => error,
            (Self::CommitIndeterminate(source), Err(rb)) => {
                Self::CommitIndeterminate(Box::new(source.with_rollback(Err(rb))))
            }
            (_, Err(Self::Ended)) | (Self::Ended, Err(_)) => Self::Ended,
            (error, Err(rb)) => Self::Unsatisfiable(format!(
                "operation failed ({error}) and ROLLBACK failed ({rb}); connection may be mid-transaction"
            )),
        }
    }
}

/// The turso error is boxed to keep `StorageError` (and every `Result` in the crate) small.
impl From<turso_core::LimboError> for StorageError {
    fn from(source: turso_core::LimboError) -> Self {
        Self::Turso(Box::new(source))
    }
}

impl From<merge::EncodeError> for StorageError {
    fn from(source: merge::EncodeError) -> Self {
        match source {
            merge::EncodeError::RequirementNotHeld => {
                Self::Inadmissible(merge::Refusal::RequirementNotHeld)
            }
            source => Self::Unsatisfiable(format!("merge group cannot be authored: {source:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::StorageError;

    #[test]
    fn commit_io_errors_remain_indeterminate_after_rollback() {
        for rollback in [
            Ok(()),
            Err(StorageError::Unsatisfiable("rollback refused".to_owned())),
        ] {
            let error = StorageError::from(turso_core::LimboError::CompletionError(
                turso_core::CompletionError::ShortWrite,
            ))
            .commit()
            .with_rollback(rollback);
            assert_eq!(error.code(), "EMBEDDED_COMMIT_INDETERMINATE");
            assert!(!error.is_transient());
            assert!(error.to_string().contains("partial write"));
        }
        let error = StorageError::IoStep {
            operation: "execute",
            sql: "COMMIT".to_owned(),
            source: Box::new(turso_core::LimboError::CompletionError(
                turso_core::CompletionError::IOError(std::io::ErrorKind::Other, "write failed"),
            )),
        }
        .commit();
        assert_eq!(error.code(), "EMBEDDED_COMMIT_INDETERMINATE");
    }

    #[test]
    fn an_ended_store_is_its_own_permanent_category() {
        assert_eq!(StorageError::Ended.code(), "EMBEDDED_STORE_ENDED");
        assert!(!StorageError::Ended.is_transient());
        assert_eq!(StorageError::Ended.commit().code(), "EMBEDDED_STORE_ENDED");
        for (error, rollback) in [
            (StorageError::Ended, Ok(())),
            (StorageError::Ended, Err(StorageError::Ended)),
            (
                StorageError::Unsatisfiable("refused".to_owned()),
                Err(StorageError::Ended),
            ),
        ] {
            assert_eq!(error.with_rollback(rollback).code(), "EMBEDDED_STORE_ENDED");
        }
    }

    #[test]
    fn commit_rejections_and_noncommit_io_keep_their_category() {
        for source in [
            turso_core::LimboError::Busy,
            turso_core::LimboError::Constraint("constraint refused".to_owned()),
        ] {
            assert_eq!(
                StorageError::from(source).commit().code(),
                "EMBEDDED_STORAGE"
            );
        }
        assert_eq!(
            StorageError::from(turso_core::LimboError::CompletionError(
                turso_core::CompletionError::ShortWrite,
            ))
            .code(),
            "EMBEDDED_STORAGE"
        );
    }

    #[test]
    fn concurrency_and_io_failures_are_transient() {
        for source in [
            turso_core::LimboError::Busy,
            turso_core::LimboError::BusySnapshot,
            turso_core::LimboError::Conflict("retry the transaction".to_owned()),
            turso_core::LimboError::OutOfMemory,
            turso_core::LimboError::SchemaUpdated,
            turso_core::LimboError::TableLocked,
            turso_core::LimboError::WriteWriteConflict,
        ] {
            assert!(StorageError::from(source).is_transient());
        }
        assert!(StorageError::IoStep {
            operation: "read",
            sql: "SELECT 1".to_owned(),
            source: Box::new(turso_core::LimboError::Busy),
        }
        .is_transient());
        assert!(!StorageError::IoStep {
            operation: "read",
            sql: "SELECT 1".to_owned(),
            source: Box::new(turso_core::LimboError::Corrupt("bad page".to_owned())),
        }
        .is_transient());
    }

    #[test]
    fn corrupt_and_unsatisfiable_data_is_permanent() {
        assert!(
            !StorageError::from(turso_core::LimboError::Corrupt("bad page".to_owned()))
                .is_transient()
        );
        assert!(!StorageError::Decode {
            expected: "integer",
            index: 0,
            got: "text".to_owned(),
        }
        .is_transient());
        assert!(!StorageError::Unsatisfiable("bad manifest".to_owned()).is_transient());
    }
}
