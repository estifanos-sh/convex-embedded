//! docs/spec/sync/remote.yaml, Scoped, Staged

use crate::store::Access::Partition;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use storage::AuthoritativeRow;

use super::{
    RemoteSubscription,
    dispatch::Echo,
    feeds::Feeds,
    ops::{Pair, Pairs, Waiter},
    scope::Scope,
    session::{Session, contract_failure, function_result_error},
};
use crate::{
    ChangedRow, RemoteError, RemoteResult, RemoteTick,
    codec::Object,
    fields::Spans,
    protocol, pull,
    sync::{FunctionResult, Timestamp, Value},
};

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
    SubscriptionDelete,
    /// docs/spec/sync/remote.yaml, Staged
    Supersede {
        subscription: String,
    },
}

impl RemoteWrite {
    fn each<'a>(
        &'a self,
        row: &mut dyn FnMut(&'a AuthoritativeRow) -> RemoteResult<bool>,
    ) -> RemoteResult<()> {
        let pages: &mut dyn Iterator<Item = &'a storage::RemotePageWrite> = match self {
            Self::Held { writes, .. } => &mut writes.iter().map(|held| &held.page),
            Self::Result(page) => &mut std::iter::once(&**page),
            Self::SubscriptionDelete | Self::Supersede { .. } => return Ok(()),
        };
        for projection in pages.flat_map(|page| &page.projections) {
            if !row(projection)? {
                break;
            }
        }
        Ok(())
    }

    fn name(&mut self, named: &BTreeMap<String, String>) {
        let pages: &mut dyn Iterator<Item = &mut storage::RemotePageWrite> = match self {
            Self::Held { writes, .. } => &mut writes.iter_mut().map(|held| &mut held.page),
            Self::Result(page) => &mut std::iter::once(&mut **page),
            Self::SubscriptionDelete | Self::Supersede { .. } => return,
        };
        for row in pages.flat_map(|page| &mut page.projections) {
            if let Some(lineage) = named.get(&row.server_document_id) {
                row.local_document_id = Some(lineage.clone());
            }
        }
    }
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

/// docs/spec/sync/pages.yaml, Echo
#[derive(Default)]
struct Resolve {
    asked: Option<(u64, Minted)>,
    answered: Option<(u64, BTreeMap<String, String>)>,
    refused: Option<u64>,
    queued: Option<BTreeSet<(String, String)>>,
    /// docs/spec/sync/peers.yaml, Placed
    fresh: BTreeSet<(String, String)>,
    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    sent: (u64, u64),
}

/// docs/spec/sync/pages.yaml, Echo; docs/spec/sync/peers.yaml, Placed
type Minted = BTreeMap<(String, String), bool>;

#[derive(Default)]
pub(crate) struct PullLane {
    pub scope: Scope,
    pub writes: WriteQueue,
    pub feeds: Feeds,
    resolve: Resolve,
    /// docs/spec/sync/remote.yaml, Transited
    pub paged: super::held::Paged,
}

impl PullLane {
    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) const fn resolves(&self) -> (u64, u64) {
        self.resolve.sent
    }

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/sync/peers.yaml, Placed
    pub(crate) fn place(&mut self, rows: Vec<(String, String)>) -> bool {
        let mut armed = false;
        for row in rows {
            armed |= self.resolve.fresh.insert(row);
        }
        armed
    }

    /// docs/spec/sync/pages.yaml, Echo
    pub(crate) fn leave(&mut self, rows: &[(String, String)]) {
        for row in rows {
            self.resolve.fresh.remove(row);
        }
    }

    /// docs/spec/sync/remote.yaml, Staged
    pub(crate) fn prepare_page(
        session: &Session,
        page: pull::PullPage,
        subscription: &str,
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
        // docs/spec/sync/remote.yaml, Staged
        let authoritative_at = page.read_at;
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
            landed: match page.roomed.as_deref() {
                Some(units) => crate::link::room::landed(units, authoritative_at.map(i64::from))
                    .map_err(|_| RemoteError::protocol("a page's roomed units are malformed"))?,
                None => storage::room::LandedUnits::default(),
            },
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

    /// docs/spec/sync/pages.yaml, Echo
    fn unknown(
        resolve: &mut Resolve,
        session: &Session,
        write: &RemoteWrite,
        echo: Echo<'_>,
    ) -> RemoteResult<Minted> {
        if !echo.fenced() {
            resolve.queued = None;
        } else if resolve.queued.is_none() {
            resolve.queued = Some(session.store.step(Partition, |store| {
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
                    queued = queue.after(Some(item.push.commit_seq))?;
                }
                Ok(minted)
            })?);
        }
        let mut tables = BTreeSet::new();
        write.each(&mut |row| {
            tables.insert(row.table.as_str());
            Ok(true)
        })?;
        let unmapped = session.store.step(Partition, |store| {
            let mut unmapped = false;
            write.each(&mut |row| {
                if let Some(id) = value::RowId::decode(&row.server_document_id) {
                    unmapped = store.id().mapping(&row.table, id)?.is_none();
                }
                Ok(!unmapped)
            })?;
            Ok(unmapped)
        })?;
        if !unmapped {
            return Ok(Minted::new());
        }
        let mut minted: Minted = echo
            .minted()
            .chain(resolve.queued.iter().flatten())
            .filter(|(table, _)| tables.contains(table.as_str()))
            .map(|row| (row.clone(), false))
            .collect();
        session.store.step(Partition, |store| {
            for table in &tables {
                for id in store.id().unpaired(table)? {
                    minted.insert(((*table).to_owned(), id), true);
                }
            }
            Ok(())
        })?;
        Ok(minted)
    }

    /// docs/spec/sync/pages.yaml, Echo
    fn resolved(
        &mut self,
        session: &mut Session,
        generation: u64,
        minted: Minted,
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
        self.ask(session, minted)?;
        Ok(false)
    }

    /// docs/spec/sync/pages.yaml, Echo
    fn ask(&mut self, session: &mut Session, minted: Minted) -> RemoteResult<()> {
        if minted.is_empty() {
            return Ok(());
        }
        let rows = minted
            .keys()
            .map(|(table, lineage)| {
                Object::default()
                    .text("table", table)
                    .text("lineage", lineage)
                    .finish()
            })
            .collect();
        let args = Object::default()
            .text("kind", "resolve")
            .value("rows", Value::Array(rows))
            .request();
        session.said()?;
        session.query(Waiter::Resolve, protocol::pull_function()?, args)?;
        #[cfg(feature = "counters")]
        {
            self.resolve.sent.0 += 1;
            self.resolve.sent.1 += u64::try_from(minted.len()).unwrap_or(u64::MAX);
        }
        for row in minted.keys() {
            self.resolve.fresh.remove(row);
        }
        self.resolve.asked = Some((self.writes.generation, minted));
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Echo
    pub(crate) fn answered_resolve(
        &mut self,
        session: &mut Session,
        (subscriber, waiter): (crate::sync::SubscriberId, Waiter),
        result: FunctionResult,
        tick: &mut RemoteTick,
    ) -> RemoteResult<Option<Pairs>> {
        let asking = matches!(waiter, Waiter::Resolve);
        let asked = if asking {
            self.resolve.asked.take().map(|(through, asked)| {
                let pairings = asked
                    .into_iter()
                    .map(|(row, placed)| (row, if placed { Pair::Unnamed } else { Pair::Ended }))
                    .collect();
                (through, pairings)
            })
        } else {
            session.ops.unnamed(subscriber).map(|asked| (0, asked))
        };
        let Some((through, mut asked)) = asked else {
            return Ok(None);
        };
        let FunctionResult::Value(value) = result else {
            if let Some(error) = contract_failure(storage::WIRE_ENDPOINT_PULL, &result) {
                return Err(error);
            }
            tick.diagnostic(function_result_error(storage::WIRE_ENDPOINT_PULL, &result).cause());
            if asking {
                self.resolve.refused = Some(through);
            }
            return Ok(None);
        };
        let hosted = Spans::exact(value.bytes(), "resolve answer", &["named"])?.array("named")?;
        if hosted.len() != asked.len() {
            return Err(RemoteError::protocol(
                "a resolve answer names another count of ids",
            ));
        }
        let mut named = BTreeMap::new();
        let mut paired = Vec::new();
        for ((row, pairing), hosted) in asked.iter_mut().zip(hosted) {
            match Value::decode(hosted) {
                Ok(Value::String(hosted)) => {
                    if *pairing == Pair::Unnamed {
                        paired.push(storage::RemoteIdMap {
                            table: row.0.clone(),
                            server_document_id: hosted.clone(),
                            local_document_id: row.1.clone(),
                        });
                        *pairing = Pair::Ended;
                    }
                    named.insert(hosted, row.1.clone());
                }
                Ok(Value::Null) => {}
                _ => return Err(RemoteError::protocol("a resolve answer names a non-id")),
            }
        }
        if asking {
            self.resolve.refused = None;
            self.resolve.answered = Some((through, named));
        }
        let standing = asked
            .values()
            .any(|pairing| *pairing == Pair::Unnamed)
            .then_some(asked);
        if paired.is_empty() {
            return Ok(standing);
        }
        // docs/spec/sync/peers.yaml, Placed; docs/spec/storage/ids.md, Named
        let filed = session
            .store
            .step(Partition, |store| Ok(store.id().name(&paired)?))?;
        tick.paired.extend(filed.hosted);
        let commit = filed.commit;
        for pair in paired {
            tick.row(ChangedRow {
                table: pair.table,
                id: pair.local_document_id,
                fields: Vec::new(),
                paged: false,
                deleted: false,
            });
        }
        if let Some(commit) = &commit {
            tick.committed(commit);
        }
        Ok(standing)
    }

    /// docs/spec/sync/pages.yaml, Echo, Untaken
    pub(crate) fn write_next(
        &mut self,
        session: &mut Session,
        echo: Echo<'_>,
    ) -> RemoteResult<Option<Written>> {
        if self.resolve.asked.is_some() {
            return Ok(None);
        }
        let Some((generation, front)) = self.writes.front() else {
            let alone: Minted = self
                .resolve
                .fresh
                .iter()
                .map(|row| (row.clone(), true))
                .collect();
            self.ask(session, alone)?;
            return Ok(None);
        };
        if matches!(front.write, RemoteWrite::Held { .. }) {
            return self.write_held(session, generation, echo);
        }
        let minted = Self::unknown(&mut self.resolve, session, &front.write, echo)?;
        let resolving = !minted.is_empty();
        if resolving && !self.resolved(session, generation, minted)? {
            return Ok(None);
        }
        if resolving
            && let Some((_, named)) = &self.resolve.answered
            && let Some((key, _)) = self.writes.order.front()
            && let Some((_, pending)) = self.writes.pending.get_mut(key)
        {
            pending.write.name(named);
        }
        let Some((_, pending)) = self.writes.front() else {
            return Ok(None);
        };
        let result = match &pending.write {
            RemoteWrite::Held { .. } => return Ok(None),
            RemoteWrite::Result(page) => session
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
            result => {
                self.writes.next();
                Ok(Some(Written::Other(result.map(Box::new))))
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Echo, Untaken
    fn write_held(
        &mut self,
        session: &mut Session,
        generation: u64,
        echo: Echo<'_>,
    ) -> RemoteResult<Option<Written>> {
        let mut keys = Vec::new();
        let mut through = generation;
        let mut all = Minted::new();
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
            through = through.max(*staged);
            all.extend(Self::unknown(
                &mut self.resolve,
                session,
                &pending.write,
                echo,
            )?);
            keys.push(key.clone());
        }
        if !all.is_empty() {
            if !self.resolved(session, through, all)? {
                return Ok(None);
            }
            if let Some((_, named)) = &self.resolve.answered {
                for key in &keys {
                    if let Some((_, pending)) = self.writes.pending.get_mut(key) {
                        pending.write.name(named);
                    }
                }
            }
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
