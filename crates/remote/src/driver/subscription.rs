//! The pull lane: the scope a host publishes, and the page writes the rows lane stages for it,
//! applied one at a time.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use storage::AuthoritativeRow;

use super::{
    dispatch::Echo,
    feeds::Feeds,
    ops::Waiter,
    scope::Scope,
    session::{contract_failure, function_result_error, Session},
    RemoteSubscription,
};
use crate::{
    codec::Object,
    fields::Fields,
    protocol, pull,
    sync::{FunctionResult, Timestamp, Value},
    ChangedRow, RemoteError, RemoteResult, RemoteTick,
};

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
    const fn page(&self) -> Option<&storage::RemotePageWrite> {
        match self {
            Self::Held(held) => Some(&held.page),
            Self::Result(page) => Some(page),
            Self::SubscriptionDelete | Self::Supersede { .. } => None,
        }
    }

    const fn page_mut(&mut self) -> Option<&mut storage::RemotePageWrite> {
        match self {
            Self::Held(held) => Some(&mut held.page),
            Self::Result(page) => Some(page),
            Self::SubscriptionDelete | Self::Supersede { .. } => None,
        }
    }
}

/// A row-sync page's write, and the record a restarted replica knows the page by.
pub(crate) struct HeldWrite {
    pub page: storage::RemotePageWrite,
    pub receipt: storage::RemotePageReceipt,
    pub record: storage::RemoteHeldPage,
    /// The records of the other pages whose parts this write lands, each at the base it holds
    /// once its part does, beside the receipt of that page's own write.
    pub carried: Vec<(storage::RemoteHeldPage, storage::RemotePageReceipt)>,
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
    /// The subscriptions of the other pages whose parts it carried, and those parts.
    pub carried: Vec<(String, Option<String>)>,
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

/// docs/spec/sync/pages.yaml, Echo
#[derive(Default)]
struct Resolve {
    asked: Option<(u64, Vec<(String, String)>)>,
    answered: Option<(u64, BTreeMap<String, String>)>,
    refused: Option<u64>,
    queued: Option<BTreeSet<(String, String)>>,
}

#[derive(Default)]
pub(crate) struct PullLane {
    pub scope: Scope,
    pub writes: WriteQueue,
    pub feeds: Feeds,
    resolve: Resolve,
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
                local_document_id: None,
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
            tails: Vec::new(),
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

    /// docs/spec/sync/pages.yaml, Echo
    fn unknown(
        resolve: &mut Resolve,
        session: &Session,
        page: &storage::RemotePageWrite,
        echo: Echo<'_>,
    ) -> RemoteResult<Vec<(String, String)>> {
        if !echo.fenced() {
            resolve.queued = None;
        } else if resolve.queued.is_none() {
            resolve.queued = Some(session.store.read(|store| {
                let queue = store.remote().envelope();
                let mut minted = BTreeSet::new();
                let mut queued = queue.after(None)?;
                while let Some(item) = queued.take() {
                    minted.extend(
                        item.push
                            .inserts
                            .iter()
                            .map(|insert| (insert.table.clone(), insert.local_id.clone())),
                    );
                    queued = queue
                        .after(Some((item.push.commit_seq, item.push.mutation_id.as_str())))?;
                }
                Ok(minted)
            })?);
        }
        let tables: BTreeSet<&str> = page
            .projections
            .iter()
            .map(|row| row.table.as_str())
            .collect();
        let minted: BTreeSet<(String, String)> = echo
            .minted()
            .chain(resolve.queued.iter().flatten())
            .filter(|(table, _)| tables.contains(table.as_str()))
            .cloned()
            .collect();
        if minted.is_empty() {
            return Ok(Vec::new());
        }
        session.store.read(|store| {
            for row in &page.projections {
                let Some(id) = value::RowId::decode(&row.server_document_id) else {
                    continue;
                };
                if store.id().mapping(&row.table, id)?.is_none() {
                    return Ok(minted.into_iter().collect());
                }
            }
            Ok(Vec::new())
        })
    }

    /// docs/spec/sync/pages.yaml, Echo
    fn resolved(
        &mut self,
        session: &mut Session,
        generation: u64,
        minted: Vec<(String, String)>,
    ) -> RemoteResult<bool> {
        if self
            .resolve
            .answered
            .as_ref()
            .is_some_and(|(through, _)| *through >= generation)
        {
            return Ok(true);
        }
        if self
            .resolve
            .refused
            .is_some_and(|through| self.writes.generation <= through)
        {
            return Ok(false);
        }
        let rows = minted
            .iter()
            .map(|(table, lineage)| {
                Object::default()
                    .text("table", table)
                    .text("lineage", lineage)
                    .finish()
            })
            .collect();
        let args = Object::default()
            .text("kind", "resolve")
            .value("runtime", session.config.runtime.value())
            .value("rows", Value::Array(rows))
            .request();
        session.query(Waiter::Resolve, protocol::pull_function()?, args)?;
        self.resolve.asked = Some((self.writes.generation, minted));
        Ok(false)
    }

    /// docs/spec/sync/pages.yaml, Echo
    pub(crate) fn answered_resolve(
        &mut self,
        result: FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let Some((through, asked)) = self.resolve.asked.take() else {
            return Ok(());
        };
        let FunctionResult::Value(value) = result else {
            if let Some(error) = contract_failure(storage::WIRE_ENDPOINT_PULL, &result) {
                return Err(error);
            }
            tick.diagnostic(function_result_error(storage::WIRE_ENDPOINT_PULL, &result).cause());
            self.resolve.refused = Some(through);
            return Ok(());
        };
        let hosted = Fields::exact(value, "resolve answer", &["named"])?.array("named")?;
        if hosted.len() != asked.len() {
            return Err(RemoteError::protocol(
                "a resolve answer names another count of ids",
            ));
        }
        let mut named = BTreeMap::new();
        for ((_, minted), hosted) in asked.into_iter().zip(hosted) {
            match hosted {
                Value::String(hosted) => {
                    named.insert(hosted, minted);
                }
                Value::Null => {}
                _ => return Err(RemoteError::protocol("a resolve answer names a non-id")),
            }
        }
        self.resolve.refused = None;
        self.resolve.answered = Some((through, named));
        Ok(())
    }

    /// Applies the next staged page write (docs/spec/sync/pages.yaml, Echo).
    pub(crate) fn write_next(
        &mut self,
        session: &mut Session,
        echo: Echo<'_>,
    ) -> RemoteResult<Option<Applied>> {
        let Some((generation, front)) = self.writes.front() else {
            return Ok(None);
        };
        if self.resolve.asked.is_some() {
            return Ok(None);
        }
        let minted = match front.write.page() {
            Some(page) => Self::unknown(&mut self.resolve, session, page, echo)?,
            None => Vec::new(),
        };
        let resolving = !minted.is_empty();
        if resolving && !self.resolved(session, generation, minted)? {
            return Ok(None);
        }
        let Some((generation, mut pending)) = self.writes.next() else {
            return Ok(None);
        };
        if let (true, Some((_, named)), Some(page)) =
            (resolving, &self.resolve.answered, pending.write.page_mut())
        {
            for row in &mut page.projections {
                row.local_document_id = named.get(&row.server_document_id).cloned();
            }
        }
        let subscription = pending.subscription.clone();
        let kept = matches!(&pending.write, RemoteWrite::Held(held) if held.page.kept);
        let carried = match &pending.write {
            RemoteWrite::Held(held) => held
                .carried
                .iter()
                .map(|(record, _)| (record.subscription.clone(), record.part.clone()))
                .collect(),
            _ => Vec::new(),
        };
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
        Ok(Some(Applied {
            result,
            pull_changes: pending.pull_changes,
            read_at: pending.read_at,
            subscription: pending.subscription,
            generation,
            kept,
            carried,
        }))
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
        tick.revisions(apply.flipped);
        tick.named.extend(apply.filed);
        for row in apply.tailed.iter().flat_map(|commit| &commit.rows) {
            tick.row(ChangedRow {
                table: row.table.clone(),
                id: row.document_id.clone(),
                fields: Vec::new(),
                paged: false,
            });
        }
        for commit in &apply.tailed {
            tick.committed(commit);
        }
        Ok(tick)
    }
}
