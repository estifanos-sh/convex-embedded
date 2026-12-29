//! docs/spec/runtime/kernel.yaml, Gated, Loaded

use std::collections::{BTreeMap, HashMap};

use binding::{CallRequest, CoreAnswer};

use super::{Account, Arrival, Gate, Tenure};
use crate::handlers::{Parked, Unready};
use crate::identity::Subject;

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
pub(super) struct Call {
    pub(super) request: CallRequest,
    pub(super) arrival: Arrival,
    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(super) by: Option<Box<Parked>>,
    /// docs/spec/runtime/kernel.yaml, Gated
    pub(super) subject: Option<Account>,
    /// docs/spec/runtime/kernel.yaml, Gated
    pub(super) replicated: bool,
    pub(super) stage: Stage,
}

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
pub(super) enum Stage {
    Waits(Until),
    /// docs/spec/mutations/online.yaml, Barrier
    Goes,
}

impl Stage {
    /// docs/spec/runtime/calls.yaml, Took
    pub(super) const fn stands(&self) -> bool {
        !matches!(self, Self::Waits(Until::Turn | Until::Account))
    }
}

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
pub(crate) enum Until {
    Turn,
    /// docs/spec/runtime/kernel.yaml, Gated
    Source,
    /// docs/spec/runtime/kernel.yaml, Admitted
    Gate,
    /// docs/spec/runtime/kernel.yaml, Gated
    Account,
    /// docs/spec/runtime/kernel.yaml, Loaded
    Loaded(Met),
    /// docs/spec/storage/end.md, Failed
    Store,
}

/// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/mutations/online.yaml, Unheld, Woken
pub(crate) enum Met {
    Behind,
    Read(Unready),
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(super) struct Facts<'a> {
    pub(super) stand: &'a Tenure,
    pub(super) gates: &'a BTreeMap<u32, Gate>,
    pub(super) naming: &'a HashMap<&'a Subject, u32>,
    /// docs/spec/storage/outbox.md, Parked
    pub(super) laid: bool,
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(super) enum Does {
    Nothing,
    Lay,
    Regate,
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(super) struct Next {
    pub(super) call: Option<Call>,
    pub(super) told: Option<CoreAnswer>,
    pub(super) does: Does,
}
