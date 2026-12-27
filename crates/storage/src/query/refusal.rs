//! docs/engineering/shape.yaml, Filter

use std::fmt;

use crate::StorageError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub message: String,
    pub exceeded: bool,
}

impl Refused {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn new(message: String) -> Self {
        Self {
            message,
            exceeded: false,
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn limit(message: String) -> Self {
        Self {
            message,
            exceeded: true,
        }
    }
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<Refused> for StorageError {
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn from(refused: Refused) -> Self {
        let code = [Self::Convex, Self::Exceeded][usize::from(refused.exceeded)];
        code(refused.message)
    }
}
