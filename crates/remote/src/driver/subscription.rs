//! The pull lane: the scope a host publishes, and the page writes the rows lane stages for it,
//! applied one at a time.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use storage::AuthoritativeRow;

use super::{dispatch::Echo, feeds::Feeds, scope::Scope, session::Session, RemoteSubscription};
use crate::{pull, sync::Timestamp, ChangedRow, RemoteError, RemoteResult, RemoteTick};

pub(crate) struct PendingRemoteWrite {
    pub pull_changes: usize,
    /// The deployment time the page it writes was read at, when it writes an answered page.
    pub read_at: Option<Timestamp>,
    pub subscription: String,
    pub write: RemoteWrite,
}

pub(crate) enum RemoteWrite {
    Held(Box<HeldWrite>),
    /// A retained result written with no page behind it: rows it no longer names leave the store
    /// unless a page or another retained result still names them.
    Result(Box<storage::RemotePageWrite>),
    SubscriptionDelete,
    /// The record of a page another takes the place of (`HeldPage::supersede`), staged under a
    /// key of its own so it neither replaces nor is replaced by the page's other writes.
    Supersede {
        subscription: String,
    },
}

impl RemoteWrite {
    /// docs/spec/sync/pages.yaml, Echo
    fn echoes(&self, echo: Echo<'_>) -> bool {
        let page = match self {
            Self::Held(held) => &held.page,
            Self::Result(page) => page,
            Self::SubscriptionDelete | Self::Supersede { .. } => return false,
        };
        let members = match &page.members {
            storage::Membership::Whole(members) => members.as_slice(),
            storage::Membership::Changed { .. } => &[],
        };
        page.projections
            .iter()
            .map(|row| row.table.as_str())
            .chain(members.iter().map(|member| member.table.as_str()))
            .chain(page.withheld.iter().map(|member| member.table.as_str()))
            .chain(
                page.results
                    .iter()
                    .flat_map(|part| &part.rows)
                    .map(|row| row.table.as_str()),
            )
            .any(|table| echo.holds(table))
    }
}

/// A row-sync page's write, and the record a restarted replica knows the page by.
pub(crate) struct HeldWrite {
    pub page: storage::RemotePageWrite,
    pub receipt: storage::RemotePageReceipt,
    pub record: storage::RemoteHeldPage,
    /// The records of the other pages whose parts this write lands, each at the base it holds
    /// once its part does.
    pub carried: Vec<storage::RemoteHeldPage>,
}

/// A page write the store applied: what it answered, and what its completion settles on the
/// driver.
pub(crate) struct Applied {
    pub result: Result<storage::RemotePageWriteResult, storage::StorageError>,
    pub pull_changes: usize,
    pub read_at: Option<Timestamp>,
    pub subscription: String,
    /// The generation it was staged as.
    pub generation: u64,
    /// The write keeps what its page holds (`storage::RemotePageWrite::kept`).
    pub kept: bool,
}

/// The page writes a turn owes the store, queued per subscription and applied one at a time.
#[derive(Default)]
pub(crate) struct WriteQueue {
    /// Each staging's subscription and generation; one whose generation `pending` no longer holds
    /// was restaged behind it and is skipped.
    order: VecDeque<(String, u64)>,
    pub pending: BTreeMap<String, (u64, PendingRemoteWrite)>,
    generation: u64,
}

impl WriteQueue {
    /// A receipt no other write of the page has carried: a page write that may not have committed
    /// resolves as applied only when the page holds this receipt. Nothing reads what a receipt
    /// spells, so it names the write and hashes none of its content.
    #[must_use]
    pub(crate) fn receipt(entropy: &mut value::Entropy) -> storage::RemotePageReceipt {
        storage::RemotePageReceipt {
            page_id: value::Hex::encode(&value::Domain::PAGE_ID.hash(&entropy.read())),
        }
    }

    /// Stages `pending` behind every write already queued, its own earlier one included, so writes
    /// staged in turn are applied in that order; answers the generation it is staged as.
    pub(crate) fn stage_last(&mut self, pending: PendingRemoteWrite) -> u64 {
        self.generation += 1;
        self.order
            .push_back((pending.subscription.clone(), self.generation));
        // A write this one supersedes is dropped.
        self.pending
            .insert(pending.subscription.clone(), (self.generation, pending));
        self.generation
    }

    /// Whether a write under a key starting with `prefix` is queued: one ordered lookup, however
    /// many writes are queued.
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

    fn front(&mut self) -> Option<&PendingRemoteWrite> {
        while let Some((subscription, generation)) = self.order.front() {
            if let Some((_, pending)) = self
                .pending
                .get(subscription)
                .filter(|(staged, _)| staged == generation)
            {
                return Some(pending);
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

#[derive(Default)]
pub(crate) struct PullLane {
    pub scope: Scope,
    pub writes: WriteQueue,
    pub feeds: Feeds,
}

impl PullLane {
    /// The store write a pulled page becomes under `subscription` and how many rows it changes,
    /// landing the result parts `results`.
    pub(crate) fn prepare_page(
        session: &Session,
        page: pull::PullPage,
        subscription: &str,
        results: Vec<storage::ResultEntry>,
    ) -> (storage::RemotePageWrite, usize) {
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
        let members = if let Some((removed, over)) = &page.removed {
            storage::Membership::Changed {
                removed: rows(removed),
                over: std::sync::Arc::clone(over),
            }
        } else {
            let hidden = withheld.iter().collect::<BTreeSet<_>>();
            let mut whole: Vec<storage::RemoteMember> = rows(&page.members);
            whole.retain(|member| !hidden.contains(member));
            storage::Membership::Whole(whole)
        };
        let pulled_at = session.clock.now_ms();
        // Every row in this result is authoritative as of the snapshot it was read at; a
        // settlement that committed later carries a later clock and wins in the store.
        let authoritative_at = page.read_at;
        // Every delivered row is carried to the write: the page's transaction skips a row the store
        // holds then. Judged here, a row a write staged ahead of this one releases would be
        // dropped from the page that discloses it.
        let mut holdings = Vec::with_capacity(page.changes.len());
        let mut projections = Vec::with_capacity(page.changes.len());
        for change in page.changes {
            if change.withheld {
                continue;
            }
            holdings.push(storage::Holding {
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
            results,
            kept: false,
            stands: false,
            observed: session.observed(),
            read_at: authoritative_at.map(i64::from),
        };
        (write, pull_changes)
    }

    /// One page's part of the retained result `descriptor` names, at `position` among its
    /// query's pages: its skeleton, the rows it splices in, and the page whose membership holds
    /// its rows (`page`, its subscription). The result is moved into the part.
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
                descriptor.result_cache_key.clone(),
                position,
                payload.skeleton,
                rows,
                page,
            )
        }
    }

    /// Applies the next staged page write (docs/spec/sync/pages.yaml, Echo).
    pub(crate) fn write_next(&mut self, session: &Session, echo: Echo<'_>) -> Option<Applied> {
        if self.writes.front()?.write.echoes(echo) {
            return None;
        }
        let (generation, pending) = self.writes.next()?;
        let subscription = pending.subscription.clone();
        let kept = matches!(&pending.write, RemoteWrite::Held(held) if held.page.kept);
        let result = match pending.write {
            RemoteWrite::Held(held) => session.store.apply(move |store| {
                let HeldWrite {
                    page,
                    receipt,
                    record,
                    carried,
                } = *held;
                let key = page.subscription.clone();
                store
                    .remote()
                    .page()
                    .attempt()
                    .write(&key, &receipt.page_id)?;
                let written = store
                    .remote()
                    .held()
                    .write(page, &receipt, &record, &carried);
                // A write the store refused rolled back whole, so its attempt is known not
                // applied: left unresolved, it would refuse every later write of the page.
                if written.as_ref().is_err_and(storage::StorageError::refuses) {
                    store.remote().page().attempt().resolve(&key)?;
                }
                written
            }),
            RemoteWrite::Result(page) => session
                .store
                .apply(move |store| store.remote().page().write(*page)),
            RemoteWrite::SubscriptionDelete => session
                .store
                .apply(move |store| store.remote().subscription().delete(&subscription)),
            RemoteWrite::Supersede { subscription } => session
                .store
                .apply(move |store| store.remote().held().supersede(&subscription)),
        };
        Some(Applied {
            result,
            pull_changes: pending.pull_changes,
            read_at: pending.read_at,
            subscription: pending.subscription,
            generation,
            kept,
        })
    }

    /// The tick a page write's completion reports.
    pub(crate) fn complete_write(applied: Applied) -> RemoteResult<RemoteTick> {
        let active = applied;
        let apply = match active.result {
            Ok(apply) => apply,
            // The store refused this write and rolled it back: a diagnostic on this tick, so the
            // other pages, the settlements, and the push lane keep their turn.
            Err(error) if error.refuses() => {
                let mut tick = RemoteTick::default();
                tick.diagnostic(RemoteError::from(error).cause());
                return Ok(tick);
            }
            Err(error) => return Err(error.into()),
        };
        let mut tick = RemoteTick::default();
        tick.pull_snapshots += 1;
        tick.pull_changes_applied += active.pull_changes;
        tick.projected(&apply.projection, apply.result_changed.is_some());
        tick.revisions(apply.projection.reroots);
        for id in apply.files {
            tick.row(ChangedRow {
                table: "_storage".to_owned(),
                id,
                fields: Vec::new(),
                paged: false,
            });
        }
        if let Some(key) = apply.result_changed {
            tick.result(key);
        }
        Ok(tick)
    }
}
