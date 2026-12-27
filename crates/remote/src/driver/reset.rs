//! docs/spec/sync/reset.md, Begin, Epoch

use storage::{CURRENT_WIRE_CONTRACT_ID, Epoch};

use super::{
    Driver,
    identity::{function_result_error, parse_deployment},
    link::Session,
    ops::Waiter,
};
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    envelope::PushRequest,
    protocol,
    store::Access::Partition,
    sync::{FunctionResult, SessionRequestSeqNumber, Value},
};

/// docs/spec/sync/driver.yaml, Reset
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reset {
    Clear,
    Answered,
    Refused,
    Contested,
}

impl Reset {
    pub(super) const fn sent(self) -> Self {
        match self {
            Self::Clear | Self::Refused => Self::Clear,
            Self::Answered | Self::Contested => Self::Answered,
        }
    }

    pub(super) const fn refused(self) -> Self {
        match self {
            Self::Clear | Self::Refused => Self::Refused,
            Self::Answered | Self::Contested => Self::Contested,
        }
    }

    pub(super) const fn owed(self) -> bool {
        matches!(self, Self::Refused | Self::Contested)
    }
}

/// docs/spec/sync/reset.md, Epoch
pub(crate) enum Stands {
    Held,
    Moved,
    /// docs/spec/sync/reset.md, Foreign
    Foreign,
}

impl Session {
    /// docs/spec/sync/remote.yaml, Resets
    pub(crate) fn reset(&mut self) -> RemoteResult<()> {
        let args = PushRequest::Reset {
            contract: &self.config.runtime.contract_id,
        }
        .args();
        self.mutation(Waiter::Reset, protocol::push_function()?, args)?;
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Resets
    pub(crate) fn resend(&mut self) -> RemoteResult<Option<SessionRequestSeqNumber>> {
        let refused = self.ops.held();
        if refused.is_empty() {
            return Ok(None);
        }
        let mut push = None;
        for (waiter, path, args) in refused {
            let request = self.base.mutation(path, args, self.clock.wall_ms());
            if matches!(waiter, Waiter::Mutation { .. }) {
                self.base.claim(request);
            }
            if matches!(waiter, Waiter::Push) {
                push = Some(request);
            }
            self.ops.mutation(request, waiter);
        }
        self.need()?;
        Ok(push)
    }

    /// docs/spec/sync/reset.md, Identity
    pub(crate) fn reset_named(result: Option<&FunctionResult>) -> bool {
        matches!(result, Some(FunctionResult::Value(value)) if value.value().is_ok_and(|value| value.get("reset").is_some_and(|reset| *reset != Value::Null)))
    }

    /// docs/spec/sync/reset.md, Begin
    pub(crate) fn stalled(result: Option<&FunctionResult>) -> bool {
        matches!(result, Some(FunctionResult::Value(value)) if value.value().is_ok_and(|value| value.get("reset").and_then(Value::as_str) == Some("stalled")))
    }

    /// docs/spec/sync/reset.md, Epoch
    pub(crate) fn epoch_stands(&self, result: Option<&FunctionResult>) -> RemoteResult<Stands> {
        let Some(FunctionResult::Value(value)) = result else {
            return Ok(Stands::Held);
        };
        let value = &value.value()?;
        if value.get("contractId").and_then(Value::as_str) != Some(CURRENT_WIRE_CONTRACT_ID) {
            return Ok(Stands::Held);
        }
        let name = parse_deployment(value)?.get("name").cloned();
        // docs/spec/sync/reset.md, Foreign
        if self.store.step(Partition, move |store| {
            let held = store.deployment().read()?;
            Ok(held.is_some_and(|held| held.get("name") != name.as_ref()))
        })? {
            return Ok(Stands::Foreign);
        }
        // docs/spec/sync/drift.yaml, Diverged
        if value.get("diverged") == Some(&Value::Boolean(true)) {
            return Ok(Stands::Moved);
        }
        let (named, first) = match value.get("epoch") {
            Some(Value::Null) => (Epoch::Before, false),
            Some(Value::Object(epoch)) => match (epoch.get("id"), epoch.get("first")) {
                (Some(Value::String(id)), Some(Value::Boolean(first))) => {
                    (Epoch::Named(id.clone()), *first)
                }
                _ => return Err(epoch_unread()),
            },
            _ => return Err(epoch_unread()),
        };
        self.store.step(Partition, move |store| {
            let deployment = store.deployment();
            match deployment.epoch()? {
                Some(held) if held == named => return Ok(Stands::Held),
                Some(Epoch::Named(_)) => return Ok(Stands::Moved),
                // docs/spec/sync/reset.md, Adopted
                Some(Epoch::Before) if !first => return Ok(Stands::Moved),
                Some(Epoch::Before) | None => {}
            }
            deployment.epoch_write(&named)?;
            Ok(Stands::Held)
        })
    }

    /// docs/spec/sync/reset.md, Pushed
    pub(crate) fn epoch(&self) -> RemoteResult<Option<Epoch>> {
        self.store
            .step(Partition, |store| Ok(store.deployment().epoch()?))
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn read_epoch(&self) -> RemoteResult<Epoch> {
        self.epoch()?
            .ok_or_else(|| RemoteError::protocol("the store has read no epoch"))
    }
}

impl Driver {
    /// docs/spec/sync/reset.md, Begin
    pub(super) fn reset_read(&mut self, parked: bool, stalled: bool) -> RemoteResult<()> {
        let send = match self.reset {
            Reset::Clear | Reset::Refused | Reset::Contested => true,
            Reset::Answered => !parked,
        };
        self.reset = Reset::Answered;
        if send || stalled {
            self.session.reset()?;
        }
        Ok(())
    }

    /// docs/spec/sync/reset.md, Begin
    pub(super) fn unreset(&mut self) -> RemoteResult<()> {
        if self.reset.owed() {
            self.session.reset()?;
        }
        self.reset = Reset::Clear;
        Ok(())
    }

    /// docs/spec/sync/reset.md, Begin
    pub(super) fn reset_answered(&mut self, result: &FunctionResult, tick: &mut RemoteTick) {
        if matches!(result, FunctionResult::Value(_)) {
            self.reset = self.reset.sent();
            return;
        }
        self.reset = self.reset.refused();
        tick.notice(function_result_error(storage::WIRE_ENDPOINT_PUSH, result).cause());
    }

    /// docs/spec/sync/reset.md, Pushed, Restamped
    pub(super) fn stamp(&mut self) -> RemoteResult<()> {
        if self.session.base.reset_refused() && !self.session.ops.reading() {
            self.session.stamp()?;
        }
        Ok(())
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn epoch_unread() -> RemoteError {
    RemoteError::protocol("embedded:pull identity epoch is neither an epoch nor null")
}
