use thiserror::Error as ThisError;

#[derive(Debug, ThisError, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("file {file}: {detail}")]
    Io { file: String, detail: String },
    #[error("{what} is corrupt: {detail}")]
    Corrupt { what: &'static str, detail: String },
    /// A bound of the engine's format crossed: nothing was written.
    #[error("{what} exceeds {bound}")]
    Limit {
        what: &'static str,
        bound: &'static str,
    },
    /// A durable sync failed: what it covered may or may not be durable.
    #[error("a durable sync failed; what it covered is indeterminate")]
    Indeterminate,
    /// A commit's log write failed and the engine cut its frame from the log: the commit is not
    /// applied, though a crash before the next sync may still keep it.
    #[error(
        "a commit's log write failed; its frame was cut, and only a crash before the next sync keeps it"
    )]
    Withdrawn,
    /// A durable sync failed on this instance earlier; the owner reopens the same files.
    #[error("the engine ended after a failed durable sync")]
    Ended,
    /// The engine is closing or closed: its close captured the log's end, and it takes no
    /// commit past it; once closed, it answers no read.
    #[error("the engine is closing and takes no more commits")]
    Closing,
}

impl Error {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn limit(what: &'static str, bound: &'static str) -> Self {
        Self::Limit { what, bound }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn corrupt(what: &'static str, detail: impl Into<String>) -> Self {
        Self::Corrupt {
            what,
            detail: detail.into(),
        }
    }
}
