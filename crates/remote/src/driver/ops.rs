//! The core's operation state, lent to its driver: every effect a completion answers and every
//! round trip a frame answers, each by the id its answer carries and naming what that answer
//! continues. A completion whose context is gone, or that answers nothing issued, is dropped and
//! counted (`stale`): one table decides it for every kind
//! (docs/spec/sync/driver.yaml, Operations).

use std::collections::BTreeMap;
use std::sync::Arc;

use storage::{EmbeddedStore, UploadClaim};

use super::clock::{Close, Reconnect};
use super::uploads::Posted;
use crate::sync::{
    QueryId, QueryResults, SerializedArgs, SessionRequestSeqNumber, SubscriberId, UdfPath,
};
use crate::upload::RemoteUploadReply;
use crate::{RemoteError, RemoteResult};

/// An id for a socket or host operation in the core's lifetime table.
pub(crate) type OpId = u32;

/// What a round trip's answer continues: the one round trip a lane holds on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waiter {
    /// The `embedded:pull identity` read of the host's call `call`.
    Identity { call: u64 },
    /// The rows lane's page request.
    Page,
    /// One of the rows lane's interactive reads, beside its page request, by the
    /// number it went under.
    Open { open: u64 },
    /// docs/spec/fields/log.yaml, Seeded: the feed lane's `open`, by the number it went under.
    Seed { open: u32 },
    /// The upload lane's reservation or binding.
    Upload,
    /// The push lane's batch.
    Push,
    /// The action the host's call `call` runs on the deployment.
    Action { call: u64 },
    /// The mutation the host's call `call` runs on the deployment.
    Mutation { call: u64 },
    /// The reset an identity read answered `resetting` begins, whose answer moves nothing: the
    /// identity read answering again is what ends the wait.
    Reset,
    /// The `embedded:pull identity` read a refusal of a reset makes when no identity read is
    /// outstanding: the stamp may have moved since the last answer, which said no reset runs. The
    /// standing read subscribed again as what it names moved goes as one too.
    Stamp,
    /// docs/spec/sync/reset.md, Adopted
    Epoch,
    /// docs/spec/sync/pages.yaml, Echo
    Resolve,
    /// docs/spec/sync/peers.yaml, Members: the device's directory row.
    Directory,
    /// docs/spec/sync/keys.yaml, Held: the keyring append the core signed, by its number.
    Keyring { id: u64 },
    /// docs/spec/mutations/admission.yaml, Carried: the carried lane's batch.
    Carry,
}

impl Waiter {
    /// The number of the rows lane's interactive read this answers, if one.
    pub(crate) const fn front(self) -> Option<u64> {
        match self {
            Self::Open { open } => Some(open),
            _ => None,
        }
    }
}

/// What a host operation's completion continues.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    Socket,
    /// The token the next connection authenticates with.
    Link,
    /// The token the host's identity call `call` authenticates with.
    Identity {
        call: u64,
    },
    /// The token the core reads from `provider` to admit the identity it names, outside any
    /// session. It belongs to the core, so a driver ending leaves it.
    Admission {
        provider: u32,
    },
    /// The upload lane's POST, holding all its answer may settle. It outlives the driver that
    /// issued it: only its answer ends it.
    Post(Posted),
    /// The download lane's read, appending to `stage`.
    Fetch {
        stage: u64,
    },
    /// A transfer the host asked for: it holds what the host moves bytes of until it lets go.
    Lent(Lent),
}

/// What a transfer the host asked for names in the store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lent {
    /// A stage the host appends to.
    Stage(u64),
    /// A content the host reads.
    Body(u64),
    /// A file of the device pack the core places from a development server.
    Place,
}

#[derive(Clone, Copy)]
pub(crate) enum Completion {
    Token,
    Upload,
    Download,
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

/// Identity and waits move together when the core replaces its replication client.
#[derive(Default)]
pub struct Operations {
    minted: OpId,
    host: BTreeMap<OpId, Host>,
    /// Each lane holds at most one round trip, so this is as long as the lanes are many.
    queries: Vec<(SubscriberId, Waiter)>,
    /// docs/spec/sync/pages.yaml, Cost: found by the stamps of what answered.
    opens: BTreeMap<QueryId, (SubscriberId, Waiter)>,
    answered: u64,
    parked: Vec<(SubscriberId, Waiter, u64)>,
    /// The round trips the deployment refused while its state is reset to this build's contract,
    /// in request order, each sent again once an identity read answers that no reset runs.
    held: Vec<(Waiter, UdfPath, SerializedArgs)>,
    mutations: BTreeMap<SessionRequestSeqNumber, Waiter>,
    /// The claims of the POSTs unanswered, kept whole so a walk's step shares them.
    posts: Arc<[UploadClaim]>,
    /// Completions dropped because their context was gone or they answered nothing issued.
    pub(crate) stale: usize,
    /// The reconnect clock, which outlives the client that armed it.
    pub(crate) reconnect: Reconnect,
    /// docs/spec/sync/replication.yaml, Mismatch
    pub(crate) mismatched: bool,
}

impl Operations {
    /// The host's network went up or down while no client runs; up ends a wait for it at once.
    pub fn network(&mut self, online: bool) {
        self.reconnect.network(online);
        if online {
            self.reconnect.fired();
        }
    }

    /// Whether the host last reported its network up.
    #[must_use]
    pub const fn online(&self) -> bool {
        self.reconnect.online()
    }

    /// The reconnect failures in a row the session has not yet synced past: Convex's
    /// `connectionRetries`.
    #[must_use]
    pub const fn retries(&self) -> u32 {
        self.reconnect.failures()
    }

    /// Whether a client may start now: the network is up and no reconnect backoff a failure armed
    /// is still running, so a client started again after a failure waits its turn as a reconnect
    /// does. The backoff whose instant came fires.
    pub fn startable(&mut self, now: value::Time) -> bool {
        self.reconnect.online() && (!self.reconnect.armed() || self.reconnect.due(now))
    }

    /// A client's start failed: the next waits for the reconnect backoff.
    pub fn refused(&mut self, now: value::Time, entropy: &mut value::Entropy) {
        self.reconnect.arm(now, Close::Unknown, entropy);
    }

    /// The monotonic instant a start held for the reconnect backoff may go at.
    #[must_use]
    pub const fn resumes(&self) -> Option<f64> {
        self.reconnect.at()
    }

    pub fn discard(&mut self) {
        self.stale = self.stale.saturating_add(1);
    }

    /// Lets go of every wait of the driver that ended but its POSTs, whose answers settle their
    /// uploads whichever driver, if any, takes them.
    pub(crate) fn retire(&mut self) {
        self.host.retain(|_, host| {
            matches!(host, Host::Post(_) | Host::Lent(_) | Host::Admission { .. })
        });
        self.queries.clear();
        self.opens.clear();
        self.answered = 0;
        self.parked.clear();
        self.held.clear();
        self.mutations.clear();
    }

    /// Whether a POST is unanswered.
    #[must_use]
    pub fn posting(&self) -> bool {
        !self.posts.is_empty()
    }

    /// The content the unanswered POST `op` sends, or the body the host asked to read, which the
    /// host reads it from.
    #[must_use]
    pub fn content(&self, op: OpId) -> Option<u64> {
        match self.host.get(&op) {
            Some(Host::Post(posted)) => Some(posted.content),
            Some(Host::Lent(Lent::Body(content))) => Some(*content),
            _ => None,
        }
    }

    /// The stage the unanswered read `op` appends to, or the stage the host asked for.
    #[must_use]
    pub fn stage(&self, op: OpId) -> Option<u64> {
        match self.host.get(&op) {
            Some(Host::Fetch { stage } | Host::Lent(Lent::Stage(stage))) => Some(*stage),
            _ => None,
        }
    }

    /// Issues the transfer the host asked for, which only [`Operations::release`] ends.
    pub fn lend(&mut self, lent: Lent) -> RemoteResult<OpId> {
        self.issue(Host::Lent(lent))
    }

    /// Ends every stage lent to the host, answering them for the store to drop.
    pub fn release_stages(&mut self) -> Vec<u64> {
        let mut stages = Vec::new();
        self.host.retain(|_, host| match host {
            Host::Lent(Lent::Stage(stage)) => {
                stages.push(*stage);
                false
            }
            _ => true,
        });
        stages
    }

    /// Ends the transfer `op` the host was lent; one the host no longer holds answers `None`.
    pub fn release(&mut self, op: OpId) -> Option<Lent> {
        match self.host.get(&op) {
            Some(Host::Lent(lent)) => {
                let lent = *lent;
                self.host.remove(&op);
                Some(lent)
            }
            _ => None,
        }
    }

    /// The claims of the POSTs unanswered, which no walk claims again until their answers come.
    pub(crate) fn posts(&self) -> Arc<[UploadClaim]> {
        Arc::clone(&self.posts)
    }

    fn sync_posts(&mut self) {
        self.posts = self
            .host
            .values()
            .filter_map(|host| match host {
                Host::Post(posted) => Some(posted.claim.clone()),
                _ => None,
            })
            .collect();
    }

    /// Issues the read of the token `provider` gives, which no session asks for.
    pub fn admission(&mut self, provider: u32) -> RemoteResult<OpId> {
        self.issue(Host::Admission { provider })
    }

    /// The provider whose token read `op` was, once; `None` when `op` is no read of the core's.
    pub fn admitted(&mut self, op: OpId) -> Option<u32> {
        let Some(Host::Admission { provider }) = self.host.get(&op) else {
            return None;
        };
        let provider = *provider;
        self.host.remove(&op);
        Some(provider)
    }

    /// The answer to a POST no driver holds a lane for: its receipt kept on its upload in the
    /// partition the upload was claimed in, and the claim let go for that partition's next walk.
    /// An answer to nothing outstanding is stale.
    pub fn uploaded(
        &mut self,
        store: &EmbeddedStore,
        now: value::Time,
        op: OpId,
        reply: Result<RemoteUploadReply, String>,
    ) -> RemoteResult<()> {
        let Some(Host::Post(posted)) = self.complete(op, Completion::Upload)? else {
            return Ok(());
        };
        let mut reply = Some(reply);
        let mut settled = Ok(());
        let kept = posted.clone();
        let ran = store.job(&mut |store| {
            if let Some(reply) = reply.take() {
                settled = posted.settle(store, reply, false, now.now_ms()).map(drop);
            }
        });
        let failure = ran
            .map_err(RemoteError::from)
            .and_then(|()| settled.map_err(RemoteError::from));
        if failure.as_ref().is_err_and(RemoteError::is_transient) {
            self.host.insert(op, Host::Post(kept));
            self.sync_posts();
        }
        failure
    }

    /// A fresh id, for a socket or a host operation.
    fn mint(&mut self) -> RemoteResult<OpId> {
        self.minted = self.minted.checked_add(1).ok_or_else(exhausted)?;
        Ok(self.minted)
    }

    /// Issues a host operation whose completion continues `host`.
    pub(crate) fn issue(&mut self, host: Host) -> RemoteResult<OpId> {
        let op = self.mint()?;
        let post = matches!(host, Host::Post(_));
        self.host.insert(op, host);
        if post {
            self.sync_posts();
        }
        Ok(op)
    }

    pub(crate) fn socket(&mut self, op: OpId) -> RemoteResult<bool> {
        match self.host.get(&op) {
            Some(Host::Socket) => Ok(true),
            Some(_) => Err(wrong_kind()),
            None => {
                self.stale = self.stale.saturating_add(1);
                Ok(false)
            }
        }
    }

    /// What `op`'s completion continues, once: `None` counts it stale.
    pub(crate) fn complete(
        &mut self,
        op: OpId,
        completion: Completion,
    ) -> RemoteResult<Option<Host>> {
        let Some(host) = self.host.get(&op) else {
            self.stale = self.stale.saturating_add(1);
            return Ok(None);
        };
        if !matches!(
            (completion, host),
            (
                Completion::Token,
                Host::Link | Host::Identity { .. } | Host::Admission { .. }
            ) | (Completion::Upload, Host::Post(_))
                | (Completion::Download, Host::Fetch { .. })
        ) {
            return Err(wrong_kind());
        }
        let host = self.host.remove(&op);
        if matches!(host, Some(Host::Post(_))) {
            self.sync_posts();
        }
        Ok(host)
    }

    /// Lets go of `op`: its completion, when it comes, is stale.
    pub(crate) fn abandon(&mut self, op: OpId) {
        self.host.remove(&op);
    }

    pub(crate) fn query(&mut self, subscriber: SubscriberId, waiter: Waiter) {
        if matches!(waiter, Waiter::Open { .. }) {
            self.opens.insert(subscriber.query(), (subscriber, waiter));
        } else {
            self.queries.push((subscriber, waiter));
        }
    }

    pub(crate) fn mutation(&mut self, request: SessionRequestSeqNumber, waiter: Waiter) {
        self.mutations.insert(request, waiter);
    }

    /// The lanes' mutations unanswered: pushes, field opens, and uploads' reservations and bindings.
    pub(crate) fn lanes(&self) -> impl Iterator<Item = SessionRequestSeqNumber> + '_ {
        self.mutations
            .iter()
            .filter(|(_, waiter)| {
                matches!(waiter, Waiter::Push | Waiter::Upload | Waiter::Seed { .. })
            })
            .map(|(request, _)| *request)
    }

    /// The host's mutations unanswered, taken off the table, by request: the driver is ending.
    pub(crate) fn hosted_mutations(&mut self) -> Vec<(SessionRequestSeqNumber, u64)> {
        let mut hosted = Vec::new();
        self.mutations.retain(|request, waiter| match waiter {
            Waiter::Mutation { call } => {
                hosted.push((*request, *call));
                false
            }
            _ => true,
        });
        hosted
    }

    /// What the answer to mutation `request` continues, once: `None` counts it stale.
    pub(crate) fn answered(&mut self, request: SessionRequestSeqNumber) -> Option<Waiter> {
        let waiter = self.mutations.remove(&request);
        if waiter.is_none() {
            self.stale = self.stale.saturating_add(1);
        }
        waiter
    }

    /// What the answer to mutation `request` continues, left in place.
    pub(crate) fn waiting(&self, request: SessionRequestSeqNumber) -> Option<Waiter> {
        self.mutations.get(&request).copied()
    }

    /// Holds `waiter` on its query until `subscriber`'s result is newer than `stamp`.
    pub(crate) fn park(&mut self, subscriber: SubscriberId, waiter: Waiter, stamp: u64) {
        self.parked.push((subscriber, waiter, stamp));
    }

    /// Holds a round trip the deployment refused while its state is reset, to send again once an
    /// identity read answers that no reset runs.
    pub(crate) fn hold(&mut self, waiter: Waiter, path: UdfPath, args: SerializedArgs) {
        self.held.push((waiter, path, args));
    }

    /// Whether an identity read is outstanding: its token asked for, its query unanswered, or
    /// parked until a reset ends. The standing read (`Waiter::Epoch`) is not: it answered that no
    /// reset runs, and answers again only once its answer moves (docs/spec/sync/reset.md,
    /// Restamped).
    pub(crate) fn reading(&self) -> bool {
        self.parked
            .iter()
            .any(|(_, waiter, _)| !matches!(waiter, Waiter::Epoch))
            || self
                .host
                .values()
                .any(|host| matches!(host, Host::Identity { .. }))
            || self
                .queries
                .iter()
                .any(|(_, waiter)| matches!(waiter, Waiter::Identity { .. } | Waiter::Stamp))
    }

    /// Whether an identity read that answers the host is outstanding.
    pub(crate) fn identifying(&self) -> bool {
        self.host
            .values()
            .any(|host| matches!(host, Host::Identity { .. }))
            || self
                .queries
                .iter()
                .map(|(_, waiter)| waiter)
                .chain(self.parked.iter().map(|(_, waiter, _)| waiter))
                .any(|waiter| matches!(waiter, Waiter::Identity { .. }))
    }

    pub(crate) fn watching(&self) -> bool {
        self.parked
            .iter()
            .any(|(_, waiter, _)| matches!(waiter, Waiter::Epoch))
    }

    pub(crate) fn unwatch(&mut self) -> Option<SubscriberId> {
        let at = self
            .parked
            .iter()
            .position(|(_, waiter, _)| matches!(waiter, Waiter::Epoch))?;
        Some(self.parked.swap_remove(at).0)
    }

    /// The held round trips, taken off the table in request order: an identity read answered that
    /// no reset runs.
    pub(crate) fn held(&mut self) -> Vec<(Waiter, UdfPath, SerializedArgs)> {
        std::mem::take(&mut self.held)
    }

    /// A parked round trip whose query answered anew, taken off the table.
    pub(crate) fn unparked(&mut self, results: &QueryResults) -> Option<(SubscriberId, Waiter)> {
        let at = self.parked.iter().position(|(subscriber, _, stamp)| {
            results
                .stamp(subscriber)
                .is_some_and(|newer| newer > *stamp)
        })?;
        let (subscriber, waiter, _) = self.parked.swap_remove(at);
        Some((subscriber, waiter))
    }

    /// A query round trip whose result has arrived, taken off the table. A page read waits while
    /// `pages` is false.
    pub(crate) fn ready(
        &mut self,
        results: &QueryResults,
        pages: bool,
    ) -> Option<(SubscriberId, Waiter)> {
        if let Some(at) = self.queries.iter().position(|(subscriber, waiter)| {
            (pages || !matches!(waiter, Waiter::Page)) && results.get(subscriber).is_some()
        }) {
            return Some(self.queries.swap_remove(at));
        }
        if !pages {
            return None;
        }
        for (stamp, query) in results.after(self.answered) {
            self.answered = stamp;
            if self
                .opens
                .get(&query)
                .is_some_and(|(subscriber, _)| results.get(subscriber).is_some())
            {
                return self.opens.remove(&query);
            }
        }
        None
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
        self.parked.retain(|(subscriber, waiter, _)| match waiter {
            Waiter::Identity { call } => {
                calls.push((*call, Some(*subscriber)));
                false
            }
            _ => true,
        });
        calls
    }

    /// Entries outstanding, of every kind.
    #[cfg(feature = "counters")]
    pub(crate) fn len(&self) -> usize {
        self.host.len()
            + self.queries.len()
            + self.opens.len()
            + self.parked.len()
            + self.held.len()
            + self.mutations.len()
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn exhausted() -> RemoteError {
    storage::StorageError::Invariant("the core's host operation id space is exhausted".to_owned())
        .into()
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn wrong_kind() -> RemoteError {
    storage::StorageError::Invariant("a host completion has the wrong operation kind".to_owned())
        .into()
}
