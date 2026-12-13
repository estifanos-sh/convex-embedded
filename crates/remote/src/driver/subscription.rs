//! docs/spec/sync/remote.yaml, Scoped, Staged

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use storage::AuthoritativeRow;

use super::{
    RemoteSubscription,
    dispatch::Echo,
    feeds::Feeds,
    ops::Waiter,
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
            row.local_document_id = named.get(&row.server_document_id).cloned();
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
}

/// docs/spec/sync/remote.yaml, Staged
pub(crate) enum Written {
    /// docs/spec/sync/pages.yaml, Untaken
    Held {
        units: Units,
        result: Result<(), storage::StorageError>,
    },
    Other(Result<storage::RemotePageWriteResult, storage::StorageError>),
}

/// docs/spec/sync/remote.yaml, Staged
pub(crate) struct Units {
    first: Unit,
    rest: Vec<Unit>,
}

/// docs/spec/sync/remote.yaml, Staged
pub(crate) struct Unit {
    subscription: String,
    pub generation: u64,
    pub pages: Vec<Settle>,
    pub held: storage::RemoteHeldUnit,
}

impl storage::RemoteHeldUnits for Units {
    fn unit(&mut self, at: usize) -> Option<&mut storage::RemoteHeldUnit> {
        match at.checked_sub(1) {
            None => Some(&mut self.first.held),
            Some(at) => self.rest.get_mut(at).map(|unit| &mut unit.held),
        }
    }
}

impl IntoIterator for Units {
    type Item = Unit;
    type IntoIter = std::iter::Chain<std::iter::Once<Unit>, std::vec::IntoIter<Unit>>;

    fn into_iter(self) -> Self::IntoIter {
        std::iter::once(self.first).chain(self.rest)
    }
}

impl Unit {
    const fn new(
        subscription: String,
        generation: u64,
        pages: Vec<Settle>,
        writes: Vec<storage::RemoteHeldWrite>,
    ) -> Self {
        Self {
            subscription,
            generation,
            pages,
            held: storage::RemoteHeldUnit {
                pages: writes,
                written: None,
            },
        }
    }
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
    fn restore(&mut self, generation: u64, pending: PendingRemoteWrite) {
        self.order
            .push_front((pending.subscription.clone(), generation));
        self.pending
            .insert(pending.subscription.clone(), (generation, pending));
    }

    fn restore_units(&mut self, units: Units) {
        for unit in units.into_iter().rev() {
            self.restore(
                unit.generation,
                PendingRemoteWrite {
                    subscription: unit.subscription,
                    write: RemoteWrite::Held {
                        writes: unit.held.pages,
                        pages: unit.pages,
                    },
                },
            );
        }
    }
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
    asked: Option<(u64, Vec<(String, String)>)>,
    answered: Option<(u64, BTreeMap<String, String>)>,
    refused: Option<u64>,
    queued: Option<BTreeSet<(String, String)>>,
    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    sent: (u64, u64),
}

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
        let mut tables = BTreeSet::new();
        write.each(&mut |row| {
            tables.insert(row.table.as_str());
            Ok(true)
        })?;
        let unmapped = session.store.read(|store| {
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
            return Ok(Vec::new());
        }
        let minted: BTreeSet<(String, String)> = echo
            .minted()
            .chain(resolve.queued.iter().flatten())
            .filter(|(table, _)| tables.contains(table.as_str()))
            .cloned()
            .collect();
        Ok(minted.into_iter().collect())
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
        self.ask(session, minted)?;
        Ok(false)
    }

    /// docs/spec/sync/pages.yaml, Echo
    fn ask(&mut self, session: &mut Session, minted: Vec<(String, String)>) -> RemoteResult<()> {
        if minted.is_empty() {
            return Ok(());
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
            .value("rows", Value::Array(rows))
            .request();
        session.said()?;
        session.query(Waiter::Resolve, protocol::pull_function()?, args)?;
        #[cfg(feature = "counters")]
        {
            self.resolve.sent.0 += 1;
            self.resolve.sent.1 += u64::try_from(minted.len()).unwrap_or(u64::MAX);
        }
        self.resolve.asked = Some((self.writes.generation, minted));
        Ok(())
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
        let hosted = Spans::exact(value.bytes(), "resolve answer", &["named"])?.array("named")?;
        if hosted.len() != asked.len() {
            return Err(RemoteError::protocol(
                "a resolve answer names another count of ids",
            ));
        }
        let mut named = BTreeMap::new();
        for ((_, minted), hosted) in asked.into_iter().zip(hosted) {
            match Value::decode(hosted) {
                Ok(Value::String(hosted)) => {
                    named.insert(hosted, minted);
                }
                Ok(Value::Null) => {}
                _ => return Err(RemoteError::protocol("a resolve answer names a non-id")),
            }
        }
        self.resolve.refused = None;
        self.resolve.answered = Some((through, named));
        Ok(())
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
            return Ok(None);
        };
        let minted = Self::unknown(&mut self.resolve, session, &front.write, echo)?;
        let resolving = !minted.is_empty();
        if resolving && !self.resolved(session, generation, minted)? {
            return Ok(None);
        }
        let Some((generation, mut pending)) = self.writes.next() else {
            return Ok(None);
        };
        if let (true, Some((_, named))) = (resolving, &self.resolve.answered) {
            pending.write.name(named);
        }
        let result = match pending.write {
            RemoteWrite::Held { writes, pages } => {
                let mut units = Units {
                    first: Unit::new(pending.subscription, generation, pages, writes),
                    rest: Vec::new(),
                };
                while let Some((_, next)) = self.writes.front()
                    && matches!(next.write, RemoteWrite::Held { .. })
                {
                    match Self::unknown(&mut self.resolve, session, &next.write, echo) {
                        Ok(minted) if !minted.is_empty() => break,
                        Ok(_) => {}
                        Err(error) => {
                            self.writes.restore_units(units);
                            return Err(error);
                        }
                    }
                    let Some((
                        generation,
                        PendingRemoteWrite {
                            write: RemoteWrite::Held { writes, pages },
                            subscription,
                        },
                    )) = self.writes.next()
                    else {
                        break;
                    };
                    units
                        .rest
                        .push(Unit::new(subscription, generation, pages, writes));
                }
                let result = session
                    .store
                    .apply(|store| store.remote().held().write(&mut units));
                return match result {
                    Err(error) if error.rereads() => {
                        self.writes.restore_units(units);
                        Err(error.into())
                    }
                    result => Ok(Some(Written::Held { units, result })),
                };
            }
            RemoteWrite::Result(ref page) => session
                .store
                .apply(|store| store.remote().page().write(&**page)),
            RemoteWrite::SubscriptionDelete => session
                .store
                .apply(|store| store.remote().subscription().delete(&pending.subscription)),
            RemoteWrite::Supersede { ref subscription } => session
                .store
                .apply(|store| store.remote().held().supersede(subscription)),
        };
        match result {
            Err(error) if error.rereads() => {
                self.writes.restore(generation, pending);
                Err(error.into())
            }
            result => Ok(Some(Written::Other(result))),
        }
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
    ) -> RemoteTick {
        let mut tick = RemoteTick::default();
        tick.pull_snapshots += 1;
        tick.pull_changes_applied += pull_changes;
        tick.projected(&mut apply.projection, apply.result_changed.is_some());
        tick.revisions(apply.projection.reroots);
        for id in apply.files {
            tick.row(ChangedRow {
                table: "_storage".to_owned(),
                id,
                fields: Vec::new(),
                paged: false,
                deleted: false,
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
                deleted: false,
            });
        }
        for commit in &apply.tailed {
            tick.committed(commit);
        }
        tick
    }
}
