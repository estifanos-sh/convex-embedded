use thiserror::Error as ThisError;

#[derive(Debug, ThisError, Clone, PartialEq, Eq)]
pub enum Error {
    #[error("file {file}: {detail}")]
    Io { file: String, detail: String },
    /// docs/spec/errors/codes.yaml, Storage
    #[error("file {file}: {detail}")]
    Full { file: String, detail: String },
    #[error("{what} is corrupt: {detail}")]
    Corrupt { what: &'static str, detail: String },
    /// docs/spec/storage/lsm.yaml, Failures
    #[error("{what} exceeds {bound}")]
    Limit {
        what: &'static str,
        bound: &'static str,
    },
    /// docs/spec/storage/lsm.yaml, Failures
    #[error("a durable sync failed; what it covered is indeterminate")]
    Indeterminate,
    /// docs/spec/storage/lsm.yaml, Failures
    #[error(
        "a commit's log write failed; its frame was cut, and only a crash before the next sync keeps it"
    )]
    Withdrawn,
    /// docs/spec/storage/lsm.yaml, Failures
    #[error("the engine ended after a failed durable sync")]
    Ended,
    /// docs/spec/storage/lsm.yaml, Failures
    #[error("the engine is closing and takes no more commits")]
    Fenced,
}

impl Error {
    /// docs/spec/errors/codes.yaml, Storage
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn io(file: &str, error: &std::io::Error) -> Self {
        let file = file.to_owned();
        let detail = error.to_string();
        match error.kind() {
            std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => {
                Self::Full { file, detail }
            }
            _ => Self::Io { file, detail },
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn limit(what: &'static str, bound: &'static str) -> Self {
        Self::Limit { what, bound }
    }

    /// docs/spec/storage/lsm.yaml, Failures
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub(crate) fn sorted(self) -> Self {
        match self {
            Self::Corrupt { .. } => self,
            _ => Self::Indeterminate,
        }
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
