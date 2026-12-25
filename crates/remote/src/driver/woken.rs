//! docs/spec/mutations/online.yaml, Roused

use std::collections::BTreeMap;

use super::scope::Key;
use super::session::{FailureParts, failure_parts, read_failure};
use crate::{RemoteResult, sync::FunctionResult};

/// docs/spec/mutations/online.yaml, Roused
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holder {
    Wait,
    App,
}

/// docs/spec/mutations/online.yaml, Roused
#[derive(Default)]
pub(crate) struct Woken {
    scopes: BTreeMap<Key, Holder>,
    moved: bool,
}

impl Woken {
    pub(crate) fn rouse(&mut self, scope: &Key, app: bool) -> bool {
        let holder = if app { Holder::App } else { Holder::Wait };
        self.scopes.insert(scope.clone(), holder).is_none()
    }

    pub(crate) fn alone(&self, scope: &Key) -> bool {
        self.scopes.get(scope) == Some(&Holder::Wait)
    }

    pub(crate) fn leaves(&mut self, scope: &Key) -> bool {
        match self.scopes.get_mut(scope) {
            Some(holder) => {
                *holder = Holder::Wait;
                false
            }
            None => true,
        }
    }

    pub(crate) fn joined(&mut self, scope: &Key) {
        if let Some(holder) = self.scopes.get_mut(scope) {
            *holder = Holder::App;
        }
    }

    pub(crate) fn stir(&mut self) {
        self.moved = true;
    }

    pub(crate) fn take(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// docs/spec/mutations/online.yaml, Retired
    pub(crate) fn read_failure(
        &self,
        scope: Option<&Key>,
        result: &FunctionResult,
    ) -> RemoteResult<FailureParts> {
        let alone = scope.is_some_and(|scope| self.alone(scope));
        match result {
            FunctionResult::ErrorMessage(message)
                if alone
                    && (message.contains("Could not find public function")
                        || message.contains("ArgumentValidationError")
                        || message.contains("ReturnsValidationError")) =>
            {
                Ok(failure_parts(result))
            }
            _ => read_failure(result),
        }
    }
}
