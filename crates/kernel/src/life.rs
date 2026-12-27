//! docs/spec/storage/lifecycle.yaml, Core, Stop; docs/spec/storage/end.md, Reopen

use binding::CoreInput;
use storage::StorageError;

use crate::calls::Bound;

/// docs/spec/storage/lifecycle.yaml, Core
#[derive(Default)]
pub(crate) enum Life {
    #[default]
    Open,
    Halted {
        stop: Stop,
        held: Held,
    },
    Fenced {
        stop: Stop,
        held: Held,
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

/// docs/spec/runtime/kernel.yaml, Loaded, Reopened; docs/spec/storage/outbox.md, Parked
#[derive(Default)]
pub(crate) struct Held {
    pub(crate) inputs: Vec<CoreInput<'static>>,
    pub(crate) reloaded: Vec<Bound>,
    pub(crate) deferred: Vec<Bound>,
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
                held: Held::default(),
            };
        }
    }

    pub(crate) fn closes(&mut self) {
        match self {
            Self::Open => {
                *self = Self::Halted {
                    stop: Stop::Close { ended: false },
                    held: Held::default(),
                };
            }
            Self::Halted { stop, .. } | Self::Fenced { stop, .. } => *stop = stop.closed(),
            Self::Closed { .. } => {}
        }
    }

    pub(crate) fn drained(&mut self) {
        *self = match std::mem::take(self) {
            Self::Halted { stop, held } => Self::Fenced { stop, held },
            life @ (Self::Open | Self::Fenced { .. } | Self::Closed { .. }) => life,
        };
    }

    pub(crate) fn stepped(&mut self) -> Option<(Stop, Held)> {
        match std::mem::take(self) {
            Self::Fenced { stop, held } => {
                *self = Self::Closed { stop };
                Some((stop, held))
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

    pub(crate) const fn held(&mut self) -> Option<&mut Held> {
        match self {
            Self::Halted { held, .. } | Self::Fenced { held, .. } => Some(held),
            Self::Open | Self::Closed { .. } => None,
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
