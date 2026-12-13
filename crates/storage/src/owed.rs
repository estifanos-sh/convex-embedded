use crate::StorageError;

/// docs/spec/storage/lifecycle.yaml, Owed
#[derive(Debug)]
pub enum Owed<I> {
    Fresh(I),
    Again { input: I, first: StorageError },
}

impl<I: Default> Default for Owed<I> {
    fn default() -> Self {
        Self::Fresh(I::default())
    }
}

impl<I> Owed<I> {
    #[must_use]
    pub const fn input(&self) -> &I {
        match self {
            Self::Fresh(input) | Self::Again { input, .. } => input,
        }
    }

    pub fn into_input(self) -> I {
        match self {
            Self::Fresh(input) | Self::Again { input, .. } => input,
        }
    }

    /// docs/spec/storage/end.md, Failed
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub fn unread(self, error: StorageError) -> Result<Self, StorageError> {
        match self {
            Self::Fresh(input) if error.rereads() => Ok(Self::Again {
                input,
                first: error,
            }),
            Self::Fresh(_) => Err(error),
            Self::Again { first, .. } => Err(first),
        }
    }
}
