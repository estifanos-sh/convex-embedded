//! docs/spec/sync/driver.yaml, Operations

use std::collections::BTreeMap;
use std::sync::Arc;

use storage::UploadClaims;

use super::clock::{Close, Reconnect};
use super::scope::Key;
use super::uploads::Posted;
use crate::sync::{
    QueryId, QueryResults, SerializedArgs, SessionRequestSeqNumber, SubscriberId, UdfPath,
};
use crate::{RemoteError, RemoteResult};

/// docs/spec/sync/remote.yaml, Tabled
pub(crate) type OpId = u32;

/// docs/spec/sync/remote.yaml, Tabled
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waiter {
    /// docs/spec/sync/remote.yaml, Identified
    Identity { call: u64 },
    /// docs/spec/sync/remote.yaml, Tabled
    Page,
    /// docs/spec/sync/remote.yaml, Tabled
    Open { open: u64 },
    /// docs/spec/fields/log.yaml, Seeded
    Seed { open: u32 },
    /// docs/spec/sync/remote.yaml, Tabled
    Upload,
    /// docs/spec/sync/remote.yaml, Tabled
    Push,
    /// docs/spec/sync/remote.yaml, Tabled
    Action { call: u64 },
    /// docs/spec/sync/remote.yaml, Tabled
    Mutation { call: u64 },
    /// docs/spec/sync/remote.yaml, Resets
    Reset,
    /// docs/spec/sync/remote.yaml, Resets
    Stamp,
    /// docs/spec/sync/reset.md, Adopted
    Epoch,
    /// docs/spec/fields/sealed.yaml, Looked
    Lookup { call: u64, count: u32 },
    /// docs/spec/sync/peers.yaml, Members
    Directory,
    /// docs/spec/sync/keys.yaml, Held
    Keyring { id: u64 },
    /// docs/spec/mutations/admission.yaml, Carried
    Carry,
}

impl Waiter {
    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) const fn front(self) -> Option<u64> {
        match self {
            Self::Open { open } => Some(open),
            _ => None,
        }
    }
}

/// docs/spec/sync/remote.yaml, Tabled
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    Socket,
    /// docs/spec/sync/remote.yaml, Tokens
    Link,
    /// docs/spec/sync/remote.yaml, Tokens
    Identity {
        call: u64,
        /// docs/spec/runtime/kernel.yaml, Admitted
        forced: bool,
    },
    /// docs/spec/sync/auth/switch.yaml, Refetch
    Refetch,
    /// docs/spec/sync/remote.yaml, Tabled
    Admission {
        provider: u32,
    },
    /// docs/spec/sync/remote.yaml, Tabled
    Fetch {
        stage: u64,
    },
    /// docs/spec/sync/remote.yaml, Tabled
    Lent(Lent),
}

/// docs/spec/sync/remote.yaml, Tabled
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lent {
    /// docs/spec/sync/remote.yaml, Tabled
    Stage(u64),
    /// docs/spec/sync/remote.yaml, Tabled
    Body(u64),
    /// docs/spec/sync/remote.yaml, Tabled
    Place,
}

#[derive(Clone, Copy)]
pub(crate) enum Completion {
    Token,
    Download,
}

/// docs/spec/sync/remote.yaml, Retried
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Retry {
    #[default]
    Clear,
    Backoff,
    Retried,
}

impl Retry {
    /// docs/spec/sync/remote.yaml, Retried
    pub(crate) fn waiting(self) -> bool {
        self == Self::Backoff
    }

    /// docs/spec/sync/remote.yaml, Retried
    pub(crate) fn failing(self) -> bool {
        self != Self::Clear
    }

    /// docs/spec/sync/remote.yaml, Retried
    pub(crate) fn fired(&mut self) {
        if *self == Self::Backoff {
            *self = Self::Retried;
        }
    }
}

/// docs/spec/queries/pagination.yaml, Journal; docs/spec/sync/pages.yaml, Unreturned
#[derive(Default)]
struct Named {
    journal: Option<Box<str>>,
    unreturned: Option<value::Digest>,
}

/// docs/spec/sync/remote.yaml, Tabled
#[derive(Default)]
pub struct Operations {
    minted: OpId,
    host: BTreeMap<OpId, Host>,
    /// docs/spec/sync/remote.yaml, Tabled
    queries: BTreeMap<SubscriberId, Waiter>,
    /// docs/spec/sync/pages.yaml, Cost
    opens: BTreeMap<QueryId, (SubscriberId, Waiter)>,
    answered: u64,
    parked: Vec<(SubscriberId, Waiter, u64)>,
    /// docs/spec/sync/remote.yaml, Resets
    held: Vec<(Waiter, UdfPath, SerializedArgs)>,
    mutations: BTreeMap<SessionRequestSeqNumber, Waiter>,
    /// docs/spec/sync/remote.yaml, Tabled
    posts: BTreeMap<OpId, Posted>,
    /// docs/spec/sync/remote.yaml, Tabled
    claims: Arc<UploadClaims>,
    /// docs/spec/files/upload.yaml, Answer; docs/spec/runtime/kernel.yaml, Reopened
    answers: BTreeMap<OpId, Result<crate::upload::RemoteUploadReply, String>>,
    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) stale: usize,
    /// docs/spec/sync/remote.yaml, Retried
    pub(crate) reconnect: Reconnect,
    /// docs/spec/queries/pagination.yaml, Journal; docs/spec/sync/pages.yaml, Unreturned
    named: BTreeMap<Key, Named>,
    /// docs/spec/sync/pages.yaml, Unreturned; docs/spec/sync/auth/partitions.yaml, Session
    partition: Option<String>,
}

impl Operations {
    /// docs/spec/queries/pagination.yaml, Journal
    pub(crate) fn journal(&self, key: &Key) -> Option<&str> {
        self.named.get(key)?.journal.as_deref()
    }

    /// docs/spec/queries/pagination.yaml, Journal
    pub(crate) fn journaled(&mut self, key: &Key, journal: Option<&str>) {
        if let Some(named) = self.named.get_mut(key) {
            named.journal = journal.map(Box::from);
        } else if let Some(journal) = journal {
            self.named.entry(key.clone()).or_default().journal = Some(Box::from(journal));
        }
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    pub(crate) fn unreturned(&self, key: &Key) -> Option<value::Digest> {
        self.named.get(key)?.unreturned
    }

    /// docs/spec/sync/pages.yaml, Unreturned
    pub(crate) fn withheld(&mut self, key: &Key, digest: value::Digest) -> bool {
        let named = self.named.entry(key.clone()).or_default();
        named.unreturned.replace(digest) != Some(digest)
    }

    /// docs/spec/queries/pagination.yaml, Journal; docs/spec/sync/pages.yaml, Unreturned
    pub(crate) fn unnamed(&mut self, key: &Key) {
        self.named.remove(key);
    }

    /// docs/spec/queries/pagination.yaml, Journal; docs/spec/sync/pages.yaml, Unreturned
    pub(crate) fn scoped(&mut self, partition: String, holds: &dyn Fn(&Key) -> bool) {
        let moved = self.partition.as_ref() != Some(&partition);
        self.named.retain(|key, named| {
            if moved {
                named.unreturned = None;
            }
            holds(key)
        });
        self.partition = Some(partition);
    }

    /// docs/spec/sync/reset.md, Foreign
    pub(crate) fn foreign(&mut self) {
        self.named.clear();
    }

    /// docs/spec/sync/remote.yaml, Retried
    pub fn network(&mut self, online: bool) {
        self.reconnect.network(online);
        if online {
            self.reconnect.fired();
        }
    }

    /// docs/spec/sync/remote.yaml, Retried
    #[must_use]
    pub const fn online(&self) -> bool {
        self.reconnect.online()
    }

    /// docs/spec/sync/remote.yaml, Retried
    #[must_use]
    pub const fn retries(&self) -> u32 {
        self.reconnect.failures()
    }

    /// docs/spec/sync/remote.yaml, Retried
    pub fn startable(&mut self, now: value::Time) -> bool {
        self.reconnect.online() && (!self.reconnect.armed() || self.reconnect.due(now))
    }

    /// docs/spec/sync/remote.yaml, Retried
    pub fn refused(&mut self, now: value::Time, entropy: &mut value::Entropy) {
        self.reconnect.arm(now, Close::Unknown, entropy);
    }

    /// docs/spec/sync/remote.yaml, Retried
    #[must_use]
    pub const fn resumes(&self) -> Option<f64> {
        self.reconnect.at()
    }

    pub fn discard(&mut self) {
        self.stale = self.stale.saturating_add(1);
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn retire(&mut self) {
        self.host
            .retain(|_, host| matches!(host, Host::Lent(_) | Host::Admission { .. }));
        self.queries.clear();
        self.opens.clear();
        self.answered = 0;
        self.parked.clear();
        self.held.clear();
        self.mutations.clear();
    }

    /// docs/spec/sync/remote.yaml, Tabled
    #[must_use]
    pub fn posting(&self) -> bool {
        !self.posts.is_empty()
    }

    /// docs/spec/sync/remote.yaml, Tabled
    #[must_use]
    pub fn content(&self, op: OpId) -> Option<u64> {
        if let Some(posted) = self.posts.get(&op) {
            return Some(posted.content);
        }
        match self.host.get(&op) {
            Some(Host::Lent(Lent::Body(content))) => Some(*content),
            _ => None,
        }
    }

    /// docs/spec/sync/remote.yaml, Tabled
    #[must_use]
    pub fn stage(&self, op: OpId) -> Option<u64> {
        match self.host.get(&op) {
            Some(Host::Fetch { stage } | Host::Lent(Lent::Stage(stage))) => Some(*stage),
            _ => None,
        }
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub fn lend(&mut self, lent: Lent) -> RemoteResult<OpId> {
        self.issue(Host::Lent(lent))
    }

    /// docs/spec/sync/remote.yaml, Tabled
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

    /// docs/spec/sync/remote.yaml, Tabled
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

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn posts(&self) -> Arc<UploadClaims> {
        Arc::clone(&self.claims)
    }

    fn claims(&mut self) -> &mut UploadClaims {
        #[cfg(feature = "counters")]
        if Arc::strong_count(&self.claims) > 1 {
            crate::POSTS_VISITED.fetch_add(
                self.claims.len() as u64,
                std::sync::atomic::Ordering::Relaxed,
            );
        }
        Arc::make_mut(&mut self.claims)
    }

    /// docs/spec/files/upload.yaml, Answer; docs/spec/runtime/kernel.yaml, Reopened
    pub fn answer(&mut self, op: OpId, answer: &Result<crate::upload::RemoteUploadReply, String>) {
        if self.posts.contains_key(&op) {
            self.answers.insert(op, answer.clone());
        }
    }

    /// docs/spec/files/upload.yaml, Answer; docs/spec/runtime/kernel.yaml, Reopened
    #[must_use]
    pub fn answers(&self) -> Vec<(OpId, Result<crate::upload::RemoteUploadReply, String>)> {
        self.answers
            .iter()
            .inspect(|_| {
                #[cfg(feature = "counters")]
                crate::ANSWERS_VISITED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            })
            .map(|(op, answer)| (*op, answer.clone()))
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub fn admission(&mut self, provider: u32) -> RemoteResult<OpId> {
        self.issue(Host::Admission { provider })
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub fn admitted(&mut self, op: OpId) -> Option<u32> {
        let Some(Host::Admission { provider }) = self.host.get(&op) else {
            return None;
        };
        let provider = *provider;
        self.host.remove(&op);
        Some(provider)
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub fn uploaded(
        &mut self,
        store: &storage::Step<'_>,
        now: value::Time,
        op: OpId,
        reply: Result<(u32, &str), &str>,
    ) -> RemoteResult<()> {
        let Some(posted) = self.post(op)? else {
            return Ok(());
        };
        store.step(&mut |store| posted.settle(store, reply, false, now.now_ms()).map(drop))?;
        self.posted(op);
        Ok(())
    }

    pub(super) fn post(&mut self, op: OpId) -> RemoteResult<Option<&Posted>> {
        if self.host.contains_key(&op) {
            return Err(wrong_kind());
        }
        let post = self.posts.get(&op);
        if post.is_none() {
            self.stale = self.stale.saturating_add(1);
        }
        Ok(post)
    }

    pub(super) fn posted(&mut self, op: OpId) {
        if let Some(posted) = self.posts.remove(&op) {
            self.claims().remove(&posted.claim);
        }
        self.answers.remove(&op);
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn upload(&mut self, posted: Posted) -> RemoteResult<OpId> {
        let op = self.mint()?;
        self.claims().insert(&posted.claim);
        self.posts.insert(op, posted);
        Ok(op)
    }

    /// docs/spec/sync/remote.yaml, Tabled
    fn mint(&mut self) -> RemoteResult<OpId> {
        self.minted = self.minted.checked_add(1).ok_or_else(exhausted)?;
        Ok(self.minted)
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn issue(&mut self, host: Host) -> RemoteResult<OpId> {
        let op = self.mint()?;
        self.host.insert(op, host);
        Ok(op)
    }

    pub(crate) fn socket(&mut self, op: OpId) -> RemoteResult<bool> {
        match self.host.get(&op) {
            Some(Host::Socket) => Ok(true),
            Some(_) => Err(wrong_kind()),
            None if self.posts.contains_key(&op) => Err(wrong_kind()),
            None => {
                self.stale = self.stale.saturating_add(1);
                Ok(false)
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn complete(
        &mut self,
        op: OpId,
        completion: Completion,
    ) -> RemoteResult<Option<Host>> {
        let Some(host) = self.host.get(&op) else {
            if self.posts.contains_key(&op) {
                return Err(wrong_kind());
            }
            self.stale = self.stale.saturating_add(1);
            return Ok(None);
        };
        if !matches!(
            (completion, host),
            (
                Completion::Token,
                Host::Link | Host::Identity { .. } | Host::Refetch | Host::Admission { .. }
            ) | (Completion::Download, Host::Fetch { .. })
        ) {
            return Err(wrong_kind());
        }
        Ok(self.host.remove(&op))
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn abandon(&mut self, op: OpId) {
        self.host.remove(&op);
    }

    pub(crate) fn query(&mut self, subscriber: SubscriberId, waiter: Waiter) {
        if matches!(waiter, Waiter::Open { .. }) {
            self.opens.insert(subscriber.query(), (subscriber, waiter));
        } else {
            self.queries.insert(subscriber, waiter);
        }
    }

    pub(crate) fn mutation(&mut self, request: SessionRequestSeqNumber, waiter: Waiter) {
        self.mutations.insert(request, waiter);
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn lanes(&self) -> impl Iterator<Item = (SessionRequestSeqNumber, &Waiter)> + '_ {
        self.mutations
            .iter()
            .filter(|(_, waiter)| {
                matches!(waiter, Waiter::Push | Waiter::Upload | Waiter::Seed { .. })
            })
            .map(|(request, waiter)| (*request, waiter))
    }

    /// docs/spec/sync/remote.yaml, Tabled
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

    /// docs/spec/sync/remote.yaml, Ended
    pub(crate) fn keyrings(&mut self) -> Vec<u64> {
        let mut ids = Vec::new();
        self.mutations.retain(|_, waiter| match waiter {
            Waiter::Keyring { id } => {
                ids.push(*id);
                false
            }
            _ => true,
        });
        self.held.retain(|(waiter, _, _)| match waiter {
            Waiter::Keyring { id } => {
                ids.push(*id);
                false
            }
            _ => true,
        });
        ids
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn answered(&mut self, request: SessionRequestSeqNumber) -> Option<Waiter> {
        let waiter = self.mutations.remove(&request);
        if waiter.is_none() {
            self.stale = self.stale.saturating_add(1);
        }
        waiter
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn waiting(&self, request: SessionRequestSeqNumber) -> Option<Waiter> {
        self.mutations.get(&request).copied()
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn park(&mut self, subscriber: SubscriberId, waiter: Waiter, stamp: u64) {
        self.parked.push((subscriber, waiter, stamp));
    }

    /// docs/spec/sync/remote.yaml, Resets; docs/spec/sync/reset.md, Held
    pub(crate) fn hold(&mut self, waiter: Waiter, path: UdfPath, args: SerializedArgs) {
        self.held.push((waiter, path, args));
    }

    /// docs/spec/sync/reset.md, Restamped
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
                .values()
                .any(|waiter| matches!(waiter, Waiter::Identity { .. } | Waiter::Stamp))
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn asking(&self) -> bool {
        self.host
            .values()
            .any(|host| matches!(host, Host::Identity { .. }))
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn identifying(&self) -> bool {
        self.host
            .values()
            .any(|host| matches!(host, Host::Identity { .. }))
            || self
                .queries
                .values()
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

    /// docs/spec/sync/remote.yaml, Resets
    pub(crate) fn held(&mut self) -> Vec<(Waiter, UdfPath, SerializedArgs)> {
        std::mem::take(&mut self.held)
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn unparked(&mut self, results: &QueryResults) -> Option<(SubscriberId, Waiter)> {
        let at = self.parked.iter().position(|(subscriber, _, stamp)| {
            results
                .stamp(subscriber)
                .is_some_and(|newer| newer > *stamp)
        })?;
        let (subscriber, waiter, _) = self.parked.swap_remove(at);
        Some((subscriber, waiter))
    }

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn ready(
        &mut self,
        results: &QueryResults,
        pages: bool,
    ) -> Option<(SubscriberId, Waiter)> {
        if let Some(subscriber) = self.queries.iter().find_map(|(subscriber, waiter)| {
            ((pages || !matches!(waiter, Waiter::Page)) && results.get(subscriber).is_some())
                .then_some(*subscriber)
        }) {
            return self
                .queries
                .remove(&subscriber)
                .map(|waiter| (subscriber, waiter));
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

    /// docs/spec/sync/remote.yaml, Tabled
    pub(crate) fn calls(&mut self) -> Vec<(u64, Option<SubscriberId>)> {
        let mut calls = Vec::new();
        self.host.retain(|_, host| match host {
            Host::Identity { call, .. } => {
                calls.push((*call, None));
                false
            }
            _ => true,
        });
        self.queries.retain(|subscriber, waiter| match waiter {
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

    /// docs/spec/sync/remote.yaml, Tabled
    #[cfg(feature = "counters")]
    pub(crate) fn len(&self) -> usize {
        self.host.len()
            + self.posts.len()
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
