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

    /// An engine or binding assumption broke: a store job panicked, and the instance ended.
    #[error("invariant broke: {0}")]
    Invariant(String),

    #[error("invalid identifier: {0:?}")]
    InvalidIdent(String),

    #[error("reserved column name: {0}")]
    ReservedColumn(String),

    #[error("incompatible store: {0}")]
    IncompatibleStore(String),

    /// The store was written under another physical layout, such as an older release's; it is
    /// preserved, and only a reset opens a store here again.
    #[error("store written under another layout: {0}")]
    Layout(String),

    #[error("unsatisfiable: {0}")]
    Unsatisfiable(String),

    /// A field this replica neither created nor has pulled: the deployment has not yet disclosed
    /// the canonical lineage its identities are scoped by, so nothing is authored into it.
    #[error("merge field {0} awaits its canonical lineage from a pull")]
    LineagePending(String),

    /// A field whose row this replica holds while it holds only the manifest a pull disclosed,
    /// not the field's state: a read or a write of it would see the empty field, never its value.
    #[error("merge field {0} is held as a manifest; its state has not been loaded")]
    FieldPending(String),

    /// Input the caller passed that the API does not accept: a plan naming an identity outside
    /// the field it edits.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// A token the caller passed that names nothing in the scope it was spent in.
    #[error("invalid argument: token refused {}", .0.code())]
    Token(merge::token::TokenRefusal),

    /// An append no admitting path takes, named by the one refusal vocabulary.
    #[error("merge admission refused {0}")]
    Inadmissible(merge::Refusal),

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
            Self::Invariant(_) => "EMBEDDED_INVARIANT",
            Self::Inadmissible(_) => "EMBEDDED_INADMISSIBLE",
            Self::InvalidArgument(_) | Self::Token(_) => "EMBEDDED_INVALID_ARGUMENT",
            Self::LineagePending(_) => "EMBEDDED_LINEAGE_PENDING",
            Self::FieldPending(_) => "EMBEDDED_FIELD_PENDING",
            Self::Layout(_) => "EMBEDDED_STORE_INCOMPATIBLE",
            _ => "EMBEDDED_STORAGE",
        }
    }

    /// True when retrying the same storage operation may succeed without changing its input, so
    /// the failure must not permanently quarantine an otherwise valid authoritative result.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        match self {
            Self::Owner(error) => matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
            ),
            Self::Clock
            | Self::CommitIndeterminate(_)
            | Self::Decode { .. }
            | Self::Ended
            | Self::Invariant(_)
            | Self::Engine(_)
            | Self::Desync { .. }
            | Self::Inadmissible(_)
            | Self::InvalidArgument(_)
            | Self::Token(_)
            | Self::IncompatibleStore(_)
            | Self::Layout(_)
            | Self::InvalidCursor(_)
            | Self::InvalidIdent(_)
            | Self::LineagePending(_)
            | Self::FieldPending(_)
            | Self::ReservedColumn(_)
            | Self::Unsatisfiable(_) => false,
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

impl From<merge::token::TokenRefusal> for StorageError {
    fn from(refusal: merge::token::TokenRefusal) -> Self {
        Self::Token(refusal)
    }
}

/// An authoring refusal is the one an admitting path gives the group's frame, so a caller sees
/// the same `EMBEDDED_INADMISSIBLE` refusal on the device and the deployment; a plan no frame
/// could spell (a forged or misplaced identity, a visible tree cycle, an empty insertion, a
/// command past the group's 256) is the caller's own malformed input.
impl From<merge::EncodeError> for StorageError {
    fn from(source: merge::EncodeError) -> Self {
        use merge::{EncodeError, Refusal};
        let refusal = match source {
            EncodeError::EmptyGroup => Refusal::EmptyGroup,
            EncodeError::TooManyScalars | EncodeError::TooManyChanges => Refusal::LimitExceeded,
            EncodeError::InvalidOwnership => Refusal::OwnerNotUnique,
            EncodeError::OwnershipCycle => Refusal::OwnershipCycle,
            EncodeError::TooManyOperations
            | EncodeError::EmptyText
            | EncodeError::NonCanonicalScalars
            | EncodeError::InvalidReference
            | EncodeError::TreeCycle => {
                return Self::InvalidArgument(format!(
                    "merge group cannot be authored: {source:?}"
                ));
            }
        };
        Self::Inadmissible(refusal)
    }
}

#[cfg(test)]
mod tests {
    use super::StorageError;

    #[test]
    fn an_indeterminate_commit_stays_indeterminate_after_rollback() {
        for rollback in [
            Ok(()),
            Err(StorageError::Unsatisfiable("rollback refused".to_owned())),
        ] {
            let error = StorageError::CommitIndeterminate(Box::new(StorageError::Engine(
                lsm::Error::Indeterminate,
            )))
            .with_rollback(rollback);
            assert_eq!(error.code(), "EMBEDDED_COMMIT_INDETERMINATE");
            assert!(!error.is_transient());
        }
    }

    #[test]
    fn an_ended_store_is_its_own_permanent_category() {
        assert_eq!(StorageError::Ended.code(), "EMBEDDED_STORE_ENDED");
        assert!(!StorageError::Ended.is_transient());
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
    fn an_authoring_refusal_is_typed_by_the_shared_vocabulary() {
        use merge::{EncodeError, Refusal};
        for (source, refusal) in [
            (EncodeError::EmptyGroup, Some(Refusal::EmptyGroup)),
            (EncodeError::TooManyScalars, Some(Refusal::LimitExceeded)),
            (EncodeError::TooManyChanges, Some(Refusal::LimitExceeded)),
            (EncodeError::InvalidOwnership, Some(Refusal::OwnerNotUnique)),
            (EncodeError::OwnershipCycle, Some(Refusal::OwnershipCycle)),
            (EncodeError::TooManyOperations, None),
            (EncodeError::EmptyText, None),
            (EncodeError::NonCanonicalScalars, None),
            (EncodeError::InvalidReference, None),
            (EncodeError::TreeCycle, None),
        ] {
            let error = StorageError::from(source.clone());
            match refusal {
                Some(refusal) => {
                    assert_eq!(error.code(), "EMBEDDED_INADMISSIBLE", "{source:?}");
                    assert_eq!(
                        error.to_string(),
                        format!("merge admission refused {}", refusal.code())
                    );
                }
                None => assert_eq!(error.code(), "EMBEDDED_INVALID_ARGUMENT", "{source:?}"),
            }
        }
    }

    #[test]
    fn a_contended_owner_lease_is_transient() {
        for kind in [
            std::io::ErrorKind::WouldBlock,
            std::io::ErrorKind::Interrupted,
        ] {
            assert!(StorageError::Owner(kind.into()).is_transient());
        }
        assert!(!StorageError::Owner(std::io::ErrorKind::PermissionDenied.into()).is_transient());
    }

    #[test]
    fn engine_and_unsatisfiable_failures_are_permanent() {
        assert!(!StorageError::Engine(lsm::Error::Ended).is_transient());
        assert!(!StorageError::Decode {
            expected: "integer",
            index: 0,
            got: "text".to_owned(),
        }
        .is_transient());
        assert!(!StorageError::Unsatisfiable("bad manifest".to_owned()).is_transient());
    }
}
