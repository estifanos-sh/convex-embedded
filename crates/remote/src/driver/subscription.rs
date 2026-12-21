//! docs/spec/sync/remote.yaml, Scoped, Staged

use crate::store::Access::Partition;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use storage::AuthoritativeRow;

use super::{RemoteSubscription, feeds::Feeds, scope::Scope, session::Session};
use crate::{ChangedRow, RemoteError, RemoteResult, RemoteTick, pull, sync::Timestamp};

pub(crate) struct PendingRemoteWrite {
    pub subscription: String,
    pub write: RemoteWrite,
}

pub(crate) enum RemoteWrite {
    /// docs/spec/sync/pages.yaml, Untaken
    Held {
        writes: Vec<storage::RemoteHeldWrite>,
        pages: Vec<Settle>,
    },
    /// docs/spec/sync/remote.yaml, Staged
    Result(Box<storage::RemotePageWrite>),
    /// docs/spec/fields/feeds.yaml, Walked
    Tail {
        page_id: Arc<str>,
        write: Box<storage::RemotePageWrite>,
        again: bool,
    },
    SubscriptionDelete,
    /// docs/spec/sync/remote.yaml, Staged
    Supersede {
        subscription: String,
    },
}

pub(crate) struct Settle {
    pub page_id: Arc<str>,
    pub pull_changes: usize,
    /// docs/spec/sync/remote.yaml, Staged
    pub read_at: Option<Timestamp>,
    /// docs/spec/sync/remote.yaml, Staged
    pub kept: bool,
    /// docs/spec/sync/driver.yaml, Follow
    pub carried: Vec<storage::RemoteMember>,
}

/// docs/spec/sync/remote.yaml, Staged
pub(crate) enum Written {
    /// docs/spec/sync/pages.yaml, Untaken
    Held(Result<Vec<Unit>, storage::StorageError>),
    Other(Result<Box<storage::RemotePageWriteResult>, storage::StorageError>),
    /// docs/spec/fields/feeds.yaml, Walked
    Tail {
        page_id: Arc<str>,
        again: bool,
        written: Result<Box<storage::RemotePageWriteResult>, storage::StorageError>,
    },
}

/// docs/spec/sync/remote.yaml, Staged
pub(crate) struct Unit {
    pub generation: u64,
    pub pages: Vec<Settle>,
    pub written: storage::HeldWritten,
}

/// docs/spec/sync/remote.yaml, Staged
#[derive(Default)]
pub(crate) struct WriteQueue {
    /// docs/spec/sync/remote.yaml, Staged
    order: VecDeque<(String, u64)>,
    pub pending: BTreeMap<String, (u64, PendingRemoteWrite)>,
    generation: u64,
}

impl WriteQueue {
    /// docs/spec/sync/remote.yaml, Staged
    #[must_use]
    pub(crate) fn receipt(entropy: &mut value::Entropy) -> storage::RemotePageReceipt {
        storage::RemotePageReceipt {
            page_id: value::Hex::encode(&value::Domain::PAGE_ID.hash(&entropy.read())),
        }
    }

    /// docs/spec/sync/remote.yaml, Staged
    pub(crate) fn stage_last(
        &mut self,
        pending: PendingRemoteWrite,
    ) -> Option<(u64, PendingRemoteWrite)> {
        self.generation += 1;
        self.order
            .push_back((pending.subscription.clone(), self.generation));
        self.pending
            .insert(pending.subscription.clone(), (self.generation, pending))
    }

    #[must_use]
    pub(crate) const fn upcoming(&self) -> u64 {
        self.generation + 1
    }

    /// docs/spec/sync/remote.yaml, Staged
    #[must_use]
    pub(crate) fn holds(&self, prefix: &str) -> bool {
        self.pending
            .range::<str, _>((
                std::ops::Bound::Included(prefix),
                std::ops::Bound::Unbounded,
            ))
            .next()
            .is_some_and(|(key, _)| key.starts_with(prefix))
    }

    fn front(&mut self) -> Option<(u64, &PendingRemoteWrite)> {
        while let Some((subscription, generation)) = self.order.front() {
            if let Some((staged, pending)) = self
                .pending
                .get(subscription)
                .filter(|(staged, _)| staged == generation)
            {
                return Some((*staged, pending));
            }
            self.order.pop_front();
        }
        None
    }

    fn next(&mut self) -> Option<(u64, PendingRemoteWrite)> {
        while let Some((subscription, generation)) = self.order.pop_front() {
            if self
                .pending
                .get(&subscription)
                .is_some_and(|(staged, _)| *staged == generation)
            {
                return self.pending.remove(&subscription);
            }
        }
        None
    }
}

/// docs/spec/sync/pages.yaml, Unchanged
pub(crate) type Prints = (Arc<[storage::RemotePrint]>, Arc<[storage::RemotePrint]>);

#[derive(Default)]
pub(crate) struct PullLane {
    pub scope: Scope,
    pub writes: WriteQueue,
    pub feeds: Feeds,
    /// docs/spec/sync/remote.yaml, Transited
    pub paged: super::held::Paged,
}

impl PullLane {
    /// docs/spec/sync/remote.yaml, Staged
    pub(crate) fn prepare_page(
        session: &Session,
        page: pull::PullPage,
        subscription: &str,
        removed: Option<Prints>,
    ) -> RemoteResult<(storage::RemotePageWrite, usize)> {
        let rows = |members: &[pull::PullMember]| {
            members
                .iter()
                .map(|member| storage::RemoteMember {
                    table: member.table.to_string(),
                    server_document_id: member.id.to_string(),
                })
                .collect()
        };
        let withheld: Vec<storage::RemoteMember> = page
            .changes
            .iter()
            .filter(|change| change.withheld)
            .map(|change| storage::RemoteMember {
                table: change.row.table.clone(),
                server_document_id: change.row.id.clone(),
            })
            .collect();
        // docs/spec/sync/pages.yaml, Unchanged
        let members = if let Some((over, members)) = removed {
            storage::Membership::Changed { over, members }
        } else {
            let hidden = withheld.iter().collect::<BTreeSet<_>>();
            let mut whole: Vec<storage::RemoteMember> = rows(&page.members);
            whole.retain(|member| !hidden.contains(member));
            storage::Membership::Whole(whole)
        };
        let pulled_at = session.clock.now_ms();
        // docs/spec/sync/remote.yaml, Staged
        let authoritative_at = page.read_at;
        // docs/spec/sync/peers.yaml, Ranked
        let landed = crate::link::room::landed(
            page.changes.iter().filter_map(|change| {
                let units = change.units.as_deref()?;
                Some((change.row.table.as_str(), change.row.id.as_str(), units))
            }),
            authoritative_at.map(i64::from),
        )
        .map_err(|_| RemoteError::protocol("a page's roomed units are malformed"))?;
        // docs/spec/sync/remote.yaml, Staged
        let mut holdings = Vec::with_capacity(page.changes.len());
        let mut projections = Vec::with_capacity(page.changes.len());
        for change in page.changes {
            if change.withheld {
                continue;
            }
            holdings.push(storage::PageRow {
                member: storage::RemoteMember {
                    table: change.row.table.clone(),
                    server_document_id: change.row.id.clone(),
                },
                files: change.files,
                grants: change.caps,
            });
            projections.push(AuthoritativeRow {
                table: change.row.table,
                server_document_id: change.row.id,
                plain_hash: change.plain_hash,
                row: change.row.row,
                local_document_id: change.lineage,
                logical_clock: authoritative_at.map(i64::from),
                received_time: pulled_at,
            });
        }
        let pull_changes = projections.len();
        let write = storage::RemotePageWrite {
            subscription: subscription.to_owned(),
            members,
            withheld,
            projections,
            holdings,
            files: page.files,
            received_time: pulled_at,
            results: Vec::new(),
            kept: false,
            stands: false,
            observed: session.observed(),
            read_at: authoritative_at.map(i64::from),
            tails: Vec::new(),
            landed,
        };
        Ok((write, pull_changes))
    }

    /// docs/spec/sync/remote.yaml, Staged
    pub(crate) fn result_part(
        descriptor: &RemoteSubscription,
        position: String,
        payload: pull::PullResult,
        page: Option<String>,
    ) -> storage::ResultEntry {
        let withheld = payload.withheld;
        let rows = payload
            .rows
            .into_iter()
            .map(|row| storage::ResultRow {
                path: row.path,
                table: row.table,
                row_id: row.row_id,
                keys: row.keys,
            })
            .collect();
        storage::ResultEntry {
            withheld,
            ..storage::ResultEntry::new(
                descriptor.result_cache_key.clone().into_string(),
                position,
                payload.skeleton,
                rows,
                page,
            )
        }
    }

    /// docs/spec/sync/pages.yaml, Echo, Untaken
    pub(crate) fn write_next(&mut self, session: &mut Session) -> RemoteResult<Option<Written>> {
        let Some((_, pending)) = self.writes.front() else {
            return Ok(None);
        };
        let result = match &pending.write {
            RemoteWrite::Held { .. } => return self.write_held(session),
            RemoteWrite::Result(page) | RemoteWrite::Tail { write: page, .. } => session
                .store
                .step(Partition, |store| Ok(store.remote().page().write(&**page)))?,
            RemoteWrite::SubscriptionDelete => session.store.step(Partition, |store| {
                // docs/spec/sync/driver.yaml, Follow
                self.paged
                    .moved
                    .extend(store.fields().disclosed(&pending.subscription)?);
                Ok(store.remote().subscription().delete(&pending.subscription))
            })?,
            RemoteWrite::Supersede { subscription } => session.store.step(Partition, |store| {
                Ok(store.remote().held().supersede(subscription))
            })?,
        };
        match result {
            Err(error)
                if !error.refuses()
                    && !matches!(error, storage::StorageError::CommitIndeterminate(_)) =>
            {
                Err(error.into())
            }
            written => {
                let tail = match &pending.write {
                    RemoteWrite::Tail { page_id, again, .. } => Some((Arc::clone(page_id), *again)),
                    _ => None,
                };
                self.writes.next();
                let written = written.map(Box::new);
                Ok(Some(match tail {
                    Some((page_id, again)) => Written::Tail {
                        page_id,
                        again,
                        written,
                    },
                    None => Written::Other(written),
                }))
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Echo, Untaken
    fn write_held(&mut self, session: &mut Session) -> RemoteResult<Option<Written>> {
        let mut keys = Vec::new();
        for (key, staged) in &self.writes.order {
            let Some((_, pending)) = self
                .writes
                .pending
                .get(key)
                .filter(|(current, _)| current == staged)
            else {
                continue;
            };
            let RemoteWrite::Held { .. } = &pending.write else {
                break;
            };
            keys.push(key.clone());
        }
        let batch: Vec<&[storage::RemoteHeldWrite]> = keys
            .iter()
            .filter_map(|key| match &self.writes.pending.get(key)?.1.write {
                RemoteWrite::Held { writes, .. } => Some(writes.as_slice()),
                _ => None,
            })
            .collect();
        let carried: Vec<storage::RemoteMember> = keys
            .iter()
            .filter_map(|key| match &self.writes.pending.get(key)?.1.write {
                RemoteWrite::Held { pages, .. } => Some(pages),
                _ => None,
            })
            .flatten()
            .flat_map(|page| page.carried.iter().cloned())
            .collect();
        let (outcomes, named) = session.store.step(Partition, |store| {
            let outcomes = store.remote().held().write(&batch);
            // docs/spec/sync/driver.yaml, Follow
            let named = if outcomes.is_ok() {
                store.fields().named(&carried)?
            } else {
                Vec::new()
            };
            Ok((outcomes, named))
        })?;
        self.paged.moved.extend(named);
        let outcomes = match outcomes {
            Err(error)
                if !error.refuses()
                    && !matches!(error, storage::StorageError::CommitIndeterminate(_)) =>
            {
                return Err(error.into());
            }
            Err(error) => return Ok(Some(Written::Held(Err(error)))),
            Ok(outcomes) => outcomes,
        };
        let mut units = Vec::with_capacity(outcomes.len());
        for written in outcomes {
            let Some((
                generation,
                PendingRemoteWrite {
                    write: RemoteWrite::Held { pages, .. },
                    ..
                },
            )) = self.writes.next()
            else {
                return Err(RemoteError::protocol("held write lost its queue entry"));
            };
            units.push(Unit {
                generation,
                pages,
                written,
            });
        }
        Ok(Some(Written::Held(Ok(units))))
    }

    /// docs/spec/sync/remote.yaml, Staged
    pub(crate) fn refused(error: storage::StorageError) -> RemoteResult<RemoteTick> {
        if !error.refuses() {
            return Err(error.into());
        }
        let mut tick = RemoteTick::default();
        tick.diagnostic(RemoteError::from(error).cause());
        Ok(tick)
    }

    pub(crate) fn written(
        mut apply: storage::RemotePageWriteResult,
        pull_changes: usize,
        emit_result: bool,
    ) -> RemoteTick {
        let mut tick = RemoteTick::default();
        tick.pull_snapshots += 1;
        tick.pull_changes_applied += pull_changes;
        tick.projected(&mut apply.projection, apply.result_changed.is_some());
        tick.revisions(apply.projection.reroots, crate::Retained::Archive);
        for id in apply.files {
            tick.row(ChangedRow {
                table: "_storage".to_owned(),
                id,
                fields: Vec::new(),
                paged: false,
                deleted: false,
            });
        }
        if emit_result && let Some(key) = apply.result_changed {
            tick.result(key);
        }
        tick.revisions(apply.flipped, crate::Retained::Flip);
        tick.named.extend(apply.filed);
        tick.paired.extend(apply.paired);
        for row in apply.tailed.iter().flat_map(|commit| &commit.rows) {
            tick.row(ChangedRow {
                table: row.table.clone(),
                id: row.document_id.clone(),
                fields: Vec::new(),
                paged: false,
                deleted: false,
            });
        }
        for commit in &apply.tailed {
            tick.committed(commit);
        }
        tick
    }
}
