//! The driver's outstanding operations: every effect a completion answers and every round trip a
//! frame answers, each by the id its answer carries and naming what that answer continues. A
//! completion whose context is gone, or that answers nothing issued, is dropped and counted
//! (`stale`): one table decides it for every kind.

use std::collections::BTreeMap;

use crate::sync::{QueryResults, SessionRequestSeqNumber, SubscriberId};

/// An id the driver mints for a socket or a host operation: one counter per driver, never reused.
pub(crate) type OpId = u32;

/// What a round trip's answer continues: the one round trip a lane holds on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waiter {
    /// The `embedded:identity` read of the host's call `call`.
    Identity { call: u64 },
    /// The rows lane's page request.
    Page,
    /// The feed lane's snapshot install.
    Snapshot,
    /// The upload lane's reservation or binding.
    Upload,
    /// The push lane's batch.
    Push,
}

/// What a host operation's completion continues.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    /// The token the next connection authenticates with.
    Link,
    /// The token the host's identity call `call` authenticates with.
    Identity { call: u64 },
    /// The upload lane's POST.
    Post,
    /// The download lane's read.
    Fetch,
}

/// Where a lane stands with the host's reconnect clock: clear, waiting for it after a failure, or
/// trying again after it fired, until what failed succeeds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Retry {
    #[default]
    Clear,
    Waiting,
    Trying,
}

impl Retry {
    /// Whether the lane waits for the clock.
    pub(crate) fn waiting(self) -> bool {
        self == Self::Waiting
    }

    /// Whether what failed has not succeeded since.
    pub(crate) fn failing(self) -> bool {
        self != Self::Clear
    }

    /// The clock fired, or the network came up.
    pub(crate) fn fired(&mut self) {
        if *self == Self::Waiting {
            *self = Self::Trying;
        }
    }
}

#[derive(Default)]
pub(crate) struct Ops {
    minted: OpId,
    host: BTreeMap<OpId, Host>,
    /// Each lane holds at most one round trip, so this is as long as the lanes are many.
    queries: Vec<(SubscriberId, Waiter)>,
    mutations: BTreeMap<SessionRequestSeqNumber, Waiter>,
    /// Completions dropped because their context was gone or they answered nothing issued.
    pub(crate) stale: usize,
}

impl Ops {
    /// A fresh id, for a socket or a host operation.
    pub(crate) fn mint(&mut self) -> OpId {
        self.minted = self.minted.wrapping_add(1).max(1);
        self.minted
    }

    /// Issues a host operation whose completion continues `host`.
    pub(crate) fn issue(&mut self, host: Host) -> OpId {
        let op = self.mint();
        self.host.insert(op, host);
        op
    }

    /// What `op`'s completion continues, once: `None` counts it stale.
    pub(crate) fn complete(&mut self, op: OpId) -> Option<Host> {
        let host = self.host.remove(&op);
        if host.is_none() {
            self.stale += 1;
        }
        host
    }

    /// Lets go of `op`: its completion, when it comes, is stale.
    pub(crate) fn abandon(&mut self, op: OpId) {
        self.host.remove(&op);
    }

    pub(crate) fn query(&mut self, subscriber: SubscriberId, waiter: Waiter) {
        self.queries.push((subscriber, waiter));
    }

    pub(crate) fn mutation(&mut self, request: SessionRequestSeqNumber, waiter: Waiter) {
        self.mutations.insert(request, waiter);
    }

    /// What the answer to mutation `request` continues, once: `None` counts it stale.
    pub(crate) fn answered(&mut self, request: SessionRequestSeqNumber) -> Option<Waiter> {
        let waiter = self.mutations.remove(&request);
        if waiter.is_none() {
            self.stale += 1;
        }
        waiter
    }

    /// A query round trip whose result has arrived, taken off the table.
    pub(crate) fn ready(&mut self, results: &QueryResults) -> Option<(SubscriberId, Waiter)> {
        let at = self
            .queries
            .iter()
            .position(|(subscriber, _)| results.get(subscriber).is_some())?;
        Some(self.queries.swap_remove(at))
    }

    /// The host's calls still waiting on an operation, taken off the table, with the query each
    /// waits on, if one: the driver is ending, or the session they need is down.
    pub(crate) fn calls(&mut self) -> Vec<(u64, Option<SubscriberId>)> {
        let mut calls = Vec::new();
        self.host.retain(|_, host| match host {
            Host::Identity { call } => {
                calls.push((*call, None));
                false
            }
            _ => true,
        });
        self.queries.retain(|(subscriber, waiter)| match waiter {
            Waiter::Identity { call } => {
                calls.push((*call, Some(*subscriber)));
                false
            }
            _ => true,
        });
        calls
    }

    /// Entries outstanding, of every kind.
    pub(crate) fn len(&self) -> usize {
        self.host.len() + self.queries.len() + self.mutations.len()
    }
}
