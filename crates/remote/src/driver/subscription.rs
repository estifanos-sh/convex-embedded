//! The pull lane: the scope a host publishes, and the page writes the rows lane stages for it,
//! applied one at a time.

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
    /// The deployment time the page was read at.
    pub read_at: Option<Timestamp>,
    /// The write keeps what its page holds (`storage::RemotePageWrite::kept`).
    pub kept: bool,
}

/// A staged write the store applied.
pub(crate) enum Written {
    /// docs/spec/sync/pages.yaml, Untaken: the held writes one commit took up, each answered what
    /// it came to.
    Held {
        units: Units,
        result: Result<(), storage::StorageError>,
    },
    Other(Result<storage::RemotePageWriteResult, storage::StorageError>),
}

/// The held writes one commit takes up: the first queued, and those folded in behind it, so a turn
/// of one entry builds no list of them.
pub(crate) struct Units {
    first: Unit,
    rest: Vec<Unit>,
}

/// One entry's held write: the generation it was staged as, its pages, and the store's unit.
pub(crate) struct Unit {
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
        generation: u64,
        pages: Vec<Settle>,
        writes: Vec<storage::RemoteHeldWrite>,
    ) -> Self {
        Self {
            generation,
            pages,
            held: storage::RemoteHeldUnit {
                pages: writes,
                written: None,
            },
        }
    }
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

    /// Stages `pending` behind every write already queued, so writes staged in turn are applied
    /// in that order; answers the write under its key it replaces, with its generation.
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
    /// Rows of other members a link's verdict named, `(table, minted)`, each asked once in the
    /// lane's next resolve, so verdicts naming them cost one ask between them.
    peered: BTreeSet<(String, String)>,
    /// The resolves the lane sent and the rows they named, for the gates.
    #[cfg(feature = "counters")]
    sent: (u64, u64),
}

#[derive(Default)]
pub(crate) struct PullLane {
    pub scope: Scope,
    pub writes: WriteQueue,
    pub feeds: Feeds,
    resolve: Resolve,
    /// The held fields' pairs the pages carry (`super::held`).
    pub paged: super::held::Paged,
}

impl PullLane {
    /// docs/spec/sync/pages.yaml, Echo: queues rows a link's verdict named for the next resolve;
    /// whether any is new.
    pub(crate) fn peered(&mut self, inserts: Vec<(String, String)>) -> bool {
        let before = self.resolve.peered.len();
        self.resolve.peered.extend(inserts);
        self.resolve.peered.len() != before
    }

    /// The resolves the lane sent and the rows they named.
    #[cfg(feature = "counters")]
    pub(crate) const fn resolves(&self) -> (u64, u64) {
        self.resolve.sent
    }

    /// The store write a pulled page becomes under `subscription` and how many rows it changes.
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
        let mut minted: BTreeSet<(String, String)> = echo
            .minted()
            .chain(resolve.queued.iter().flatten())
            .filter(|(table, _)| tables.contains(table.as_str()))
            .cloned()
            .collect();
        session.store.read(|store| {
            for table in &tables {
                minted.extend(store.session().unfiled_in(table)?);
            }
            Ok(())
        })?;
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

    /// Asks the deployment the hosted id of each of `minted` and every row links' verdicts named.
    fn ask(&mut self, session: &mut Session, minted: Vec<(String, String)>) -> RemoteResult<()> {
        let minted = self.peer(session, minted)?;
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

    /// `minted` with the rows links' verdicts named that this member still places unfiled, each
    /// asked once: a row a forged verdict names that the member does not place costs nothing.
    fn peer(
        &mut self,
        session: &Session,
        mut minted: Vec<(String, String)>,
    ) -> RemoteResult<Vec<(String, String)>> {
        if self.resolve.peered.is_empty() {
            return Ok(minted);
        }
        let peered: Vec<(String, String)> = std::mem::take(&mut self.resolve.peered)
            .into_iter()
            .filter(|row| !minted.contains(row))
            .collect();
        minted.extend(
            session
                .store
                .read(|store| Ok(store.session().unfiled(&peered)?))?,
        );
        Ok(minted)
    }

    /// docs/spec/sync/pages.yaml, Echo
    pub(crate) fn answered_resolve(
        &mut self,
        session: &Session,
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
        let mut pairs = Vec::new();
        for ((table, minted), hosted) in asked.into_iter().zip(hosted) {
            match Value::decode(hosted) {
                Ok(Value::String(hosted)) => {
                    pairs.push((table, minted.clone(), hosted.clone()));
                    named.insert(hosted, minted);
                }
                Ok(Value::Null) => {}
                _ => return Err(RemoteError::protocol("a resolve answer names a non-id")),
            }
        }
        // docs/spec/sync/peers.yaml, Placed: the deployment's own answer files other members'
        // placed inserts; `adopt` passes over every row this member does not place.
        if !pairs.is_empty()
            && let Some(commit) = session
                .store
                .apply(move |store| store.session().adopt(&pairs))?
        {
            tick.committed(&commit);
        }
        self.resolve.refused = None;
        self.resolve.answered = Some((through, named));
        Ok(())
    }

    /// Applies the next staged page write (docs/spec/sync/pages.yaml, Echo), and every held write
    /// queued behind it that names no row the deployment must name first, in one commit
    /// (docs/spec/sync/pages.yaml, Untaken).
    pub(crate) fn write_next(
        &mut self,
        session: &mut Session,
        echo: Echo<'_>,
    ) -> RemoteResult<Option<Written>> {
        if self.resolve.asked.is_some() {
            return Ok(None);
        }
        let Some((generation, front)) = self.writes.front() else {
            if !self.resolve.peered.is_empty() {
                self.ask(session, Vec::new())?;
            }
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
        let subscription = pending.subscription;
        let written = match pending.write {
            RemoteWrite::Held { writes, pages } => {
                let mut units = Units {
                    first: Unit::new(generation, pages, writes),
                    rest: Vec::new(),
                };
                while let Some((_, next)) = self.writes.front()
                    && matches!(next.write, RemoteWrite::Held { .. })
                    && Self::unknown(&mut self.resolve, session, &next.write, echo)?.is_empty()
                    && let Some((
                        generation,
                        PendingRemoteWrite {
                            write: RemoteWrite::Held { writes, pages },
                            ..
                        },
                    )) = self.writes.next()
                {
                    units.rest.push(Unit::new(generation, pages, writes));
                }
                let result = session
                    .store
                    .apply(|store| store.remote().held().write(&mut units));
                Written::Held { units, result }
            }
            RemoteWrite::Result(page) => Written::Other(
                session
                    .store
                    .apply(move |store| store.remote().page().write(*page)),
            ),
            RemoteWrite::SubscriptionDelete => Written::Other(
                session
                    .store
                    .apply(move |store| store.remote().subscription().delete(&subscription)),
            ),
            RemoteWrite::Supersede { subscription } => Written::Other(
                session
                    .store
                    .apply(move |store| store.remote().held().supersede(&subscription)),
            ),
        };
        Ok(Some(written))
    }

    /// The tick of a write, no held page's, that failed: one the store refused rolled back and is
    /// a diagnostic, so the pages, the settlements and the push lane keep their turn.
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
