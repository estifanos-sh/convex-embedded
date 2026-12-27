//! docs/spec/sync/driver.yaml, Operations; docs/spec/sync/remote.yaml, Tabled

use std::collections::BTreeMap;
use std::sync::Arc;

use storage::UploadClaims;

use super::clock::{Close, Reconnect};
use super::uploads::Posted;
use crate::sync::{QueryResults, SerializedArgs, SessionRequestSeqNumber, SubscriberId, UdfPath};
use crate::upload::RemoteUploadReply;
use crate::{RemoteError, RemoteResult};

pub(crate) type OpId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Waiter {
    /// docs/spec/sync/remote.yaml, Identified
    Identity {
        call: u64,
    },
    Upload,
    Push,
    Action {
        call: u64,
    },
    Mutation {
        call: u64,
    },
    /// docs/spec/sync/remote.yaml, Resets
    Reset,
    Stamp,
    /// docs/spec/sync/reset.md, Adopted
    Epoch,
    /// docs/spec/fields/sealed.yaml, Looked
    Lookup {
        call: u64,
        count: u32,
    },
    /// docs/spec/sync/peers.yaml, Members
    Directory,
    /// docs/spec/sync/keys.yaml, Held
    Keyring {
        id: u64,
    },
    /// docs/spec/mutations/admission.yaml, Carried
    Carry,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Host {
    Socket,
    /// docs/spec/sync/remote.yaml, Tokens
    Link,
    Identity {
        call: u64,
        /// docs/spec/runtime/kernel.yaml, Admitted
        forced: bool,
    },
    /// docs/spec/sync/auth/switch.yaml, Refetch
    Refetch,
    Admission {
        provider: u32,
    },
    Fetch {
        stage: u64,
    },
    Lent(Lent),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lent {
    Stage(u64),
    /// docs/spec/files/storage.yaml, Local
    Local(u64),
    Body(u64),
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
    pub(crate) fn waiting(self) -> bool {
        self == Self::Backoff
    }

    pub(crate) fn failing(self) -> bool {
        self != Self::Clear
    }

    pub(crate) fn fired(&mut self) {
        if *self == Self::Backoff {
            *self = Self::Retried;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Read(SubscriberId),
    Op(OpId),
    Request(SessionRequestSeqNumber),
}

enum Entry {
    Read {
        waiter: Waiter,
        until: Until,
    },
    Host(Host),
    /// docs/spec/files/upload.yaml, Answer; docs/spec/runtime/kernel.yaml, Reopened
    Post {
        posted: Posted,
        answer: Option<Result<RemoteUploadReply, String>>,
    },
    Mutation(Waiter),
    /// docs/spec/sync/remote.yaml, Resets; docs/spec/sync/reset.md, Held
    Refused {
        waiter: Waiter,
        path: UdfPath,
        args: SerializedArgs,
    },
}

#[derive(Clone, Copy)]
enum Until {
    Answered,
    Newer(u64),
}

#[derive(Default)]
pub struct Operations {
    minted: OpId,
    table: BTreeMap<Key, Entry>,
    claims: Arc<UploadClaims>,
    pub(crate) stale: usize,
    /// docs/spec/sync/remote.yaml, Retried
    pub(crate) reconnect: Reconnect,
}

impl Operations {
    pub fn network(&mut self, online: bool) {
        self.reconnect.network(online);
        if online {
            self.reconnect.fired();
        }
    }

    #[must_use]
    pub const fn online(&self) -> bool {
        self.reconnect.online()
    }

    #[must_use]
    pub const fn retries(&self) -> u32 {
        self.reconnect.failures()
    }

    pub fn startable(&mut self, now: value::Time) -> bool {
        self.reconnect.online() && (!self.reconnect.armed() || self.reconnect.due(now))
    }

    pub fn refused(&mut self, now: value::Time, entropy: &mut value::Entropy) {
        self.reconnect.arm(now, Close::Unknown, entropy);
    }

    #[must_use]
    pub const fn resumes(&self) -> Option<f64> {
        self.reconnect.at()
    }

    pub fn discard(&mut self) {
        self.stale = self.stale.saturating_add(1);
    }

    pub(crate) fn retire(&mut self) {
        self.table.retain(|_, entry| {
            matches!(
                entry,
                Entry::Host(Host::Lent(_) | Host::Admission { .. }) | Entry::Post { .. }
            )
        });
    }

    fn reads(&self) -> impl Iterator<Item = (SubscriberId, Waiter, Until)> + '_ {
        self.table
            .range(..Key::Op(0))
            .filter_map(|(key, entry)| match (key, entry) {
                (Key::Read(subscriber), Entry::Read { waiter, until }) => {
                    Some((*subscriber, *waiter, *until))
                }
                _ => None,
            })
    }

    fn effects(&self) -> impl Iterator<Item = (OpId, &Entry)> + '_ {
        self.table
            .range(Key::Op(0)..=Key::Op(OpId::MAX))
            .filter_map(|(key, entry)| match key {
                Key::Op(op) => Some((*op, entry)),
                Key::Read(_) | Key::Request(_) => None,
            })
    }

    fn requests(&self) -> impl Iterator<Item = (SessionRequestSeqNumber, &Entry)> + '_ {
        self.table
            .range(Key::Request(0)..)
            .filter_map(|(key, entry)| match key {
                Key::Request(request) => Some((*request, entry)),
                Key::Read(_) | Key::Op(_) => None,
            })
    }

    fn hosted(&self, op: OpId) -> Option<&Host> {
        match self.table.get(&Key::Op(op)) {
            Some(Entry::Host(host)) => Some(host),
            _ => None,
        }
    }

    #[must_use]
    pub fn posting(&self) -> bool {
        self.effects()
            .any(|(_, entry)| matches!(entry, Entry::Post { .. }))
    }

    #[must_use]
    pub fn content(&self, op: OpId) -> Option<u64> {
        match self.table.get(&Key::Op(op))? {
            Entry::Post { posted, .. } => Some(posted.content),
            Entry::Host(Host::Lent(Lent::Body(content))) => Some(*content),
            _ => None,
        }
    }

    #[must_use]
    pub fn stage(&self, op: OpId) -> Option<u64> {
        match self.hosted(op)? {
            Host::Fetch { stage } | Host::Lent(Lent::Stage(stage) | Lent::Local(stage)) => {
                Some(*stage)
            }
            _ => None,
        }
    }

    pub fn lend(&mut self, lent: Lent) -> RemoteResult<OpId> {
        self.issue(Host::Lent(lent))
    }

    pub fn release_stages(&mut self) -> Vec<u64> {
        let mut stages = Vec::new();
        self.table.retain(|_, entry| match entry {
            Entry::Host(Host::Lent(Lent::Stage(stage) | Lent::Local(stage))) => {
                stages.push(*stage);
                false
            }
            _ => true,
        });
        stages
    }

    pub fn release(&mut self, op: OpId) -> Option<Lent> {
        let Host::Lent(lent) = *self.hosted(op)? else {
            return None;
        };
        self.abandon(op);
        Some(lent)
    }

    pub(crate) fn posts(&self) -> Arc<UploadClaims> {
        Arc::clone(&self.claims)
    }

    pub fn answer(&mut self, op: OpId, reply: &Result<RemoteUploadReply, String>) {
        if let Some(Entry::Post { answer, .. }) = self.table.get_mut(&Key::Op(op)) {
            *answer = Some(reply.clone());
        }
    }

    #[must_use]
    pub fn answers(&self) -> Vec<(OpId, Result<RemoteUploadReply, String>)> {
        self.effects()
            .filter_map(|(op, entry)| match entry {
                Entry::Post {
                    answer: Some(answer),
                    ..
                } => Some((op, answer.clone())),
                _ => None,
            })
            .collect()
    }

    pub fn admission(&mut self, provider: u32) -> RemoteResult<OpId> {
        self.issue(Host::Admission { provider })
    }

    pub fn admitted(&mut self, op: OpId) -> Option<u32> {
        let Host::Admission { provider } = *self.hosted(op)? else {
            return None;
        };
        self.abandon(op);
        Some(provider)
    }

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
        store
            .embedded()
            .step(&mut |store| posted.settle(store, reply, false, now.now_ms()).map(drop))?;
        self.posted(op);
        Ok(())
    }

    pub(super) fn post(&mut self, op: OpId) -> RemoteResult<Option<&Posted>> {
        match self.table.get(&Key::Op(op)) {
            Some(Entry::Post { posted, .. }) => Ok(Some(posted)),
            Some(_) => Err(wrong_kind()),
            None => {
                self.stale = self.stale.saturating_add(1);
                Ok(None)
            }
        }
    }

    pub(super) fn posted(&mut self, op: OpId) {
        if let Some(Entry::Post { posted, .. }) = self.table.remove(&Key::Op(op)) {
            Arc::make_mut(&mut self.claims).remove(&posted.claim);
        }
    }

    pub(crate) fn upload(&mut self, posted: Posted) -> RemoteResult<OpId> {
        let op = self.mint()?;
        Arc::make_mut(&mut self.claims).insert(&posted.claim);
        let answer = None;
        self.table
            .insert(Key::Op(op), Entry::Post { posted, answer });
        Ok(op)
    }

    /// docs/spec/sync/driver.yaml, Operations
    pub(crate) fn mint(&mut self) -> RemoteResult<OpId> {
        self.minted = self.minted.checked_add(1).ok_or_else(exhausted)?;
        Ok(self.minted)
    }

    pub(crate) fn issue(&mut self, host: Host) -> RemoteResult<OpId> {
        let op = self.mint()?;
        self.table.insert(Key::Op(op), Entry::Host(host));
        Ok(op)
    }

    pub(crate) fn socket(&mut self, op: OpId) -> RemoteResult<bool> {
        match self.table.get(&Key::Op(op)) {
            Some(Entry::Host(Host::Socket)) => Ok(true),
            Some(_) => Err(wrong_kind()),
            None => {
                self.stale = self.stale.saturating_add(1);
                Ok(false)
            }
        }
    }

    pub(crate) fn complete(
        &mut self,
        op: OpId,
        completion: Completion,
    ) -> RemoteResult<Option<Host>> {
        let host = match self.table.get(&Key::Op(op)) {
            Some(Entry::Host(host)) => host,
            Some(_) => return Err(wrong_kind()),
            None => {
                self.stale = self.stale.saturating_add(1);
                return Ok(None);
            }
        };
        match (completion, host) {
            (
                Completion::Token,
                Host::Link | Host::Identity { .. } | Host::Refetch | Host::Admission { .. },
            )
            | (Completion::Download, Host::Fetch { .. }) => {}
            _ => return Err(wrong_kind()),
        }
        let host = host.clone();
        self.abandon(op);
        Ok(Some(host))
    }

    pub(crate) fn abandon(&mut self, op: OpId) {
        self.table.remove(&Key::Op(op));
    }

    pub(crate) fn query(&mut self, subscriber: SubscriberId, waiter: Waiter) {
        self.read(subscriber, waiter, Until::Answered);
    }

    pub(crate) fn park(&mut self, subscriber: SubscriberId, waiter: Waiter, stamp: u64) {
        self.read(subscriber, waiter, Until::Newer(stamp));
    }

    fn read(&mut self, subscriber: SubscriberId, waiter: Waiter, until: Until) {
        self.table
            .insert(Key::Read(subscriber), Entry::Read { waiter, until });
    }

    pub(crate) fn mutation(&mut self, request: SessionRequestSeqNumber, waiter: Waiter) {
        self.table
            .insert(Key::Request(request), Entry::Mutation(waiter));
    }

    pub(crate) fn lanes(&self) -> impl Iterator<Item = (SessionRequestSeqNumber, &Waiter)> + '_ {
        self.requests().filter_map(|(request, entry)| match entry {
            Entry::Mutation(waiter @ (Waiter::Push | Waiter::Upload)) => Some((request, waiter)),
            _ => None,
        })
    }

    pub(crate) fn hosted_mutations(&mut self) -> Vec<(SessionRequestSeqNumber, u64)> {
        let mut hosted = Vec::new();
        self.table.retain(|key, entry| match (key, entry) {
            (Key::Request(request), Entry::Mutation(Waiter::Mutation { call })) => {
                hosted.push((*request, *call));
                false
            }
            _ => true,
        });
        hosted
    }

    /// docs/spec/sync/remote.yaml, Ended
    pub(crate) fn keyrings(&mut self) -> Vec<u64> {
        let (mut sent, mut held) = (Vec::new(), Vec::new());
        self.table.retain(|_, entry| match entry {
            Entry::Mutation(Waiter::Keyring { id }) => {
                sent.push(*id);
                false
            }
            Entry::Refused {
                waiter: Waiter::Keyring { id },
                ..
            } => {
                held.push(*id);
                false
            }
            _ => true,
        });
        sent.append(&mut held);
        sent
    }

    pub(crate) fn answered(&mut self, request: SessionRequestSeqNumber) -> Option<Waiter> {
        let waiter = self.waiting(request);
        if waiter.is_some() {
            self.table.remove(&Key::Request(request));
        } else {
            self.stale = self.stale.saturating_add(1);
        }
        waiter
    }

    pub(crate) fn waiting(&self, request: SessionRequestSeqNumber) -> Option<Waiter> {
        match self.table.get(&Key::Request(request))? {
            Entry::Mutation(waiter) => Some(*waiter),
            _ => None,
        }
    }

    /// docs/spec/sync/remote.yaml, Resets; docs/spec/sync/reset.md, Held
    pub(crate) fn hold(
        &mut self,
        waiter: Waiter,
        path: UdfPath,
        args: SerializedArgs,
    ) -> RemoteResult<()> {
        let key = Key::Op(self.mint()?);
        self.table
            .insert(key, Entry::Refused { waiter, path, args });
        Ok(())
    }

    /// docs/spec/sync/reset.md, Restamped, Late
    pub(crate) fn reading(&self) -> bool {
        self.asking()
            || self.reads().any(|(_, waiter, until)| match until {
                Until::Answered => matches!(waiter, Waiter::Identity { .. } | Waiter::Stamp),
                Until::Newer(_) => waiter != Waiter::Epoch,
            })
    }

    /// docs/spec/sync/remote.yaml, Identified
    pub(crate) fn asking(&self) -> bool {
        self.effects()
            .any(|(_, entry)| matches!(entry, Entry::Host(Host::Identity { .. })))
    }

    fn watch(&self) -> Option<SubscriberId> {
        self.reads()
            .find(|(_, waiter, until)| matches!((waiter, until), (Waiter::Epoch, Until::Newer(_))))
            .map(|(subscriber, ..)| subscriber)
    }

    pub(crate) fn watching(&self) -> bool {
        self.watch().is_some()
    }

    pub(crate) fn unwatch(&mut self) -> Option<SubscriberId> {
        let subscriber = self.watch()?;
        self.table.remove(&Key::Read(subscriber));
        Some(subscriber)
    }

    /// docs/spec/sync/push.yaml, Lost
    pub(crate) fn unhold_push(&mut self) {
        self.table.retain(|_, entry| {
            !matches!(
                entry,
                Entry::Refused {
                    waiter: Waiter::Push,
                    ..
                }
            )
        });
    }

    pub(crate) fn held(&mut self) -> Vec<(Waiter, UdfPath, SerializedArgs)> {
        self.table
            .extract_if(Key::Op(0)..Key::Request(0), |_, entry| {
                matches!(entry, Entry::Refused { .. })
            })
            .filter_map(|(_, entry)| match entry {
                Entry::Refused { waiter, path, args } => Some((waiter, path, args)),
                _ => None,
            })
            .collect()
    }

    fn take_read(
        &mut self,
        due: impl Fn(SubscriberId, Until) -> bool,
    ) -> Option<(SubscriberId, Waiter)> {
        let (subscriber, waiter, _) = self
            .reads()
            .find(|(subscriber, _, until)| due(*subscriber, *until))?;
        self.table.remove(&Key::Read(subscriber));
        Some((subscriber, waiter))
    }

    pub(crate) fn unparked(&mut self, results: &QueryResults) -> Option<(SubscriberId, Waiter)> {
        self.take_read(|subscriber, until| match until {
            Until::Newer(stamp) => results
                .stamp(&subscriber)
                .is_some_and(|newer| newer > stamp),
            Until::Answered => false,
        })
    }

    pub(crate) fn ready(&mut self, results: &QueryResults) -> Option<(SubscriberId, Waiter)> {
        self.take_read(|subscriber, until| {
            matches!(until, Until::Answered) && results.get(&subscriber).is_some()
        })
    }

    pub(crate) fn calls(&mut self) -> Vec<(u64, Option<SubscriberId>)> {
        let asking = self.effects().filter_map(|(_, entry)| match entry {
            Entry::Host(Host::Identity { call, .. }) => Some((*call, None)),
            _ => None,
        });
        let reading = |parked: bool| {
            self.reads()
                .filter_map(move |(subscriber, waiter, until)| match waiter {
                    Waiter::Identity { call } if matches!(until, Until::Newer(_)) == parked => {
                        Some((call, Some(subscriber)))
                    }
                    _ => None,
                })
        };
        let calls = asking.chain(reading(false)).chain(reading(true)).collect();
        self.table.retain(|_, entry| {
            !matches!(
                entry,
                Entry::Host(Host::Identity { .. })
                    | Entry::Read {
                        waiter: Waiter::Identity { .. },
                        ..
                    }
            )
        });
        calls
    }

    #[cfg(feature = "counters")]
    pub(crate) fn len(&self) -> usize {
        self.table.len()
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
