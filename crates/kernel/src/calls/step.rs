//! docs/spec/runtime/kernel.yaml, Gated, Loaded

use super::Account;
use super::call::{Call, Does, Facts, Next};
use super::door::{Door, door, judge};

/// docs/spec/runtime/kernel.yaml, Gated
#[derive(Clone, Copy)]
pub(super) enum Event<'a> {
    Judge,
    Door(Door<'a>),
}

/// docs/spec/runtime/kernel.yaml, Gated
pub(super) fn step(call: Call, event: Event<'_>, facts: &Facts<'_>) -> Next {
    let unbound = !matches!(call.subject, Some(Account::Named(_) | Account::Nobody));
    let mut next = match event {
        Event::Judge => judge(call, facts),
        Event::Door(event) => door(call, event, facts),
    };
    // docs/spec/runtime/kernel.yaml, Gated
    if unbound
        && facts.laid
        && next
            .call
            .as_ref()
            .is_some_and(|call| matches!(call.subject, Some(Account::Named(_))))
    {
        next.does = Does::Regate;
    }
    next
}
