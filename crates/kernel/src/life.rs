//! docs/spec/storage/lifecycle.yaml, Core, Stop; docs/spec/storage/end.md, Reopen

use storage::StorageError;

/// docs/spec/storage/lifecycle.yaml, Core
#[derive(Default)]
pub(crate) enum Life {
    #[default]
    Open,
    Halted {
        stop: Stop,
    },
    Fenced {
        stop: Stop,
    },
    Closed {
        stop: Stop,
    },
}

/// docs/spec/storage/lifecycle.yaml, Stop
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    Close { ended: bool },
    Reopen { emptied: bool },
}

impl Stop {
    const fn closed(self) -> Self {
        match self {
            Self::Close { ended } => Self::Close { ended },
            Self::Reopen { .. } => Self::Close { ended: true },
        }
    }

    const fn ended(self) -> bool {
        match self {
            Self::Close { ended } => ended,
            Self::Reopen { .. } => true,
        }
    }
}

impl Life {
    pub(crate) fn ends(&mut self, emptied: bool) {
        if matches!(self, Self::Open) {
            *self = Self::Halted {
                stop: Stop::Reopen { emptied },
            };
        }
    }

    pub(crate) fn closes(&mut self) {
        match self {
            Self::Open => {
                *self = Self::Halted {
                    stop: Stop::Close { ended: false },
                };
            }
            Self::Halted { stop, .. } | Self::Fenced { stop, .. } => *stop = stop.closed(),
            Self::Closed { .. } => {}
        }
    }

    pub(crate) fn drained(&mut self) {
        *self = match std::mem::take(self) {
            Self::Halted { stop } => Self::Fenced { stop },
            life @ (Self::Open | Self::Fenced { .. } | Self::Closed { .. }) => life,
        };
    }

    pub(crate) fn stepped(&mut self) -> Option<Stop> {
        match std::mem::take(self) {
            Self::Fenced { stop } => {
                *self = Self::Closed { stop };
                Some(stop)
            }
            life @ (Self::Open | Self::Halted { .. } | Self::Closed { .. }) => {
                *self = life;
                None
            }
        }
    }

    pub(crate) const fn stop(&self) -> Option<Stop> {
        match self {
            Self::Open => None,
            Self::Halted { stop, .. } | Self::Fenced { stop, .. } | Self::Closed { stop } => {
                Some(*stop)
            }
        }
    }

    pub(crate) const fn is_open(&self) -> bool {
        matches!(self, Self::Open)
    }

    pub(crate) const fn ending(&self) -> bool {
        match self.stop() {
            Some(stop) => stop.ended(),
            None => false,
        }
    }

    pub(crate) const fn reopening(&self) -> bool {
        matches!(
            self,
            Self::Halted {
                stop: Stop::Reopen { .. },
                ..
            } | Self::Fenced {
                stop: Stop::Reopen { .. },
                ..
            }
        )
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/sync/reset.md, Epoch
    pub(crate) const fn carrying(&self) -> bool {
        matches!(
            self,
            Self::Halted {
                stop: Stop::Reopen { emptied: true },
                ..
            } | Self::Fenced {
                stop: Stop::Reopen { emptied: true },
                ..
            }
        )
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/storage/end.md, Stopped
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) const fn refused(&self) -> StorageError {
        match self.stop() {
            Some(Stop::Close { .. }) => StorageError::Closed,
            Some(Stop::Reopen { .. }) | None => StorageError::Ended,
        }
    }
}
