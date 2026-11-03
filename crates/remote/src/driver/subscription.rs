//! The pull lane: the scope a host publishes, and the page writes the rows lane stages for it,
//! applied one at a time.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use storage::AuthoritativeRow;

use super::{dispatch::PushLane, feeds::Feeds, scope::Scope, session::Session, RemoteSubscription};
use crate::{
    codec, pull,
    sync::{Timestamp, Value},
    ChangedRow, RemoteError, RemoteResult, RemoteTick,
};

pub(crate) struct PendingRemoteWrite {
    pub pull_changes: usize,
    /// The deployment time the page it writes was read at, when it writes an answered page.
    pub read_at: Option<Timestamp>,
    pub subscription: String,
    pub write: RemoteWrite,
    /// What the write changes of the collaborative fields the page discloses, which the device
    /// holds and follows once the page lands; `None` for a write that leaves them as they stand.
    pub fields: Option<Disclosure>,
}

/// A row by its table and hosted id.
pub(crate) type Row = (String, String);

/// docs/spec/fields/feeds.yaml, `HeldFields`
#[derive(Default)]
pub(crate) struct Disclosure {
    pub rows: Vec<(Row, Vec<pull::PullMerge>)>,
    /// docs/spec/fields/disclosure.yaml, Absent
    pub absent: BTreeSet<String>,
}

impl Disclosure {
    /// A page that holds nothing any longer.
    pub(crate) fn cleared() -> Self {
        Self::default()
    }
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
    /// A staged read's hold, kept until its answer names the pages the read staged.
    Hold(storage::RemoteHold),
    /// The pages a staged read's hold named, each moved from the subscription it was staged under
    /// to its page's, and the hold `token` forgotten (docs/spec/sync/pages.yaml, Staged).
    Name {
        token: String,
        named: Vec<(String, String)>,
    },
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
    /// What the write changes of the fields the page discloses, unless it leaves them.
    pub fields: Option<Disclosure>,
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
    /// The store write a pulled page becomes under `subscription`, how many rows it changes, and
    /// what it changes of the fields the page discloses, landing the result parts `results`.
    pub(crate) fn prepare_page(
        session: &Session,
        page: pull::PullPage,
        subscription: &str,
        results: Vec<storage::ResultEntry>,
    ) -> (storage::RemotePageWrite, usize, Disclosure) {
        let mut disclosure = Disclosure::default();
        let rows = |members: &[pull::PullMember]| {
            members
                .iter()
                .map(|member| storage::RemoteMember {
                    table: member.table.to_string(),
                    server_document_id: member.id.to_string(),
                })
                .collect()
        };
        let members = match &page.removed {
            Some((removed, over)) => storage::Membership::Changed {
                removed: rows(removed),
                over: std::sync::Arc::clone(over),
            },
            None => storage::Membership::Whole(rows(&page.members)),
        };
        let mut manifests = BTreeMap::<Row, Vec<pull::PullMerge>>::new();
        for merge in page.merge {
            manifests
                .entry((merge.table.clone(), merge.id.clone()))
                .or_default()
                .push(merge);
        }
        let mut holdings = Vec::with_capacity(page.changes.len());
        for change in &page.changes {
            let row = (change.row.table.clone(), change.row.id.clone());
            let merges = manifests.remove(&row).unwrap_or_default();
            holdings.push(storage::Holding {
                member: storage::RemoteMember {
                    table: row.0.clone(),
                    server_document_id: row.1.clone(),
                },
                fields: merges
                    .iter()
                    .filter(|merge| !matches!(merge.disclosed, pull::Disclosed::Lazy))
                    .map(|merge| merge.reference.clone())
                    .collect(),
                lazy: merges
                    .iter()
                    .filter(|merge| matches!(merge.disclosed, pull::Disclosed::Lazy))
                    .map(|merge| merge.reference.clone())
                    .collect(),
                files: change.files.clone(),
            });
            disclosure.rows.push((row, merges));
        }
        let pulled_at = session.clock.now_ms();
        // Every row in this result is authoritative as of the snapshot it was read at; a
        // settlement that committed later carries a later clock and wins in the store.
        let authoritative_at = page.read_at;
        // Every delivered row is carried to the write: the page's transaction skips a row the store
        // holds then. Judged here, a row a write staged ahead of this one releases would be
        // dropped from the page that discloses it.
        let projections = page
            .changes
            .into_iter()
            .map(|change| AuthoritativeRow {
                table: change.row.table,
                server_document_id: change.row.id,
                plain_hash: change.plain_hash,
                row: change.row.row,
                local_document_id: change.lineage,
                logical_clock: authoritative_at.map(i64::from),
                received_time: pulled_at,
            })
            .collect::<Vec<_>>();
        let pull_changes = projections.len();
        let write = storage::RemotePageWrite {
            subscription: subscription.to_owned(),
            members,
            projections,
            holdings,
            files: page.files,
            received_time: pulled_at,
            results,
            kept: false,
            stands: false,
            observed: session.observed(),
        };
        (write, pull_changes, disclosure)
    }

    /// `value`'s encoding as a length-prefixed part of `hash`, streamed rather than built.
    fn frame(hash: &mut value::Hasher, value: &Value) {
        let mut size = value::Writer::measure();
        value.write(&mut size);
        let length = u32::try_from(size.size()).unwrap_or(u32::MAX);
        hash.fixed(&length.to_be_bytes()).value(value);
    }

    /// One page's part of the retained result `descriptor` names, at `position` among its
    /// query's pages: its skeleton, the rows it splices in, and the page whose membership holds
    /// its rows (`page`, its subscription), with
    /// `skeleton_hash` covering the skeleton and its rows so a change to the rows alone still
    /// writes. The result is moved into the part, and the hash takes each encoding as it is made.
    pub(crate) fn result_part(
        descriptor: &RemoteSubscription,
        position: String,
        payload: pull::PullResult,
        page: Option<String>,
    ) -> storage::ResultEntry {
        let mut hash = value::Hasher::new(value::Domain::SKELETON);
        Self::frame(&mut hash, &payload.skeleton);
        let addresses = Value::Array(
            payload
                .rows
                .iter()
                .map(|row| {
                    let address = codec::Object::default()
                        .text("path", &row.path)
                        .text("table", &row.table)
                        .text("rowId", &row.row_id);
                    if row.keys.is_empty() {
                        address.finish()
                    } else {
                        address
                            .value(
                                "keys",
                                Value::Array(row.keys.iter().cloned().map(Value::String).collect()),
                            )
                            .finish()
                    }
                })
                .collect(),
        );
        Self::frame(&mut hash, &addresses);
        drop(addresses);
        for field in &payload.fields {
            for text in [
                &field.path,
                &field.table,
                &field.row_id,
                &field.field,
                &field.at,
            ] {
                hash.bytes(text.as_bytes());
            }
            hash.fixed(&field.seq.to_be_bytes());
        }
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
            key: descriptor.result_cache_key.clone(),
            position,
            skeleton: payload.skeleton,
            rows,
            fields: payload.fields,
            page,
            skeleton_hash: hash.finish(),
        }
    }

    /// Applies the next staged page write, unless a push is on the wire: a page write lands only
    /// once the in-flight window is empty, so an echo can never displace a head whose verdict is
    /// pending.
    pub(crate) fn write_next(&mut self, session: &Session, pushes: &PushLane) -> Option<Applied> {
        if pushes.inflight() > 0 {
            return None;
        }
        let (generation, mut pending) = self.writes.next()?;
        let subscription = pending.subscription.clone();
        let feeds = &self.feeds;
        let absent = pending.fields.as_mut().map_or(Ok(()), |disclosure| {
            session.store.apply(|store| feeds.absent(store, disclosure))
        });
        let result = absent.and_then(|()| match pending.write {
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
                if written.as_ref().is_err_and(|error| {
                    !error.is_transient()
                        && !matches!(error, storage::StorageError::CommitIndeterminate(_))
                }) {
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
            RemoteWrite::Hold(hold) => session
                .store
                .apply(move |store| store.remote().hold().write(&hold)),
            RemoteWrite::Name { token, named } => session
                .store
                .apply(move |store| store.remote().held().name(&token, &named)),
        });
        Some(Applied {
            result,
            pull_changes: pending.pull_changes,
            read_at: pending.read_at,
            subscription: pending.subscription,
            generation,
            fields: pending.fields,
        })
    }

    /// The tick a page write's completion reports, and, when the write landed and changed them,
    /// the fields its page discloses: none for a page that left, or holds no rows.
    pub(crate) fn complete_write(
        applied: Applied,
    ) -> RemoteResult<(RemoteTick, Option<Disclosure>)> {
        let active = applied;
        let apply = match active.result {
            Ok(apply) => apply,
            // The store refused this write and rolled it back: a diagnostic on this tick, so the
            // other pages, the settlements, and the push lane keep their turn.
            Err(error)
                if !error.is_transient()
                    && !matches!(error, storage::StorageError::CommitIndeterminate(_)) =>
            {
                let mut tick = RemoteTick::default();
                tick.diagnostic(RemoteError::from(error).cause());
                return Ok((tick, None));
            }
            Err(error) => return Err(error.into()),
        };
        let mut tick = RemoteTick::default();
        tick.pull_snapshots += 1;
        tick.pull_changes_applied += active.pull_changes;
        tick.projected(&apply.projection);
        tick.revisions(apply.projection.reroots);
        for id in apply.files {
            tick.row(ChangedRow {
                table: "_storage".to_owned(),
                id,
                fields: Vec::new(),
            });
        }
        if let Some(key) = apply.result_changed {
            tick.result(key);
        }
        Ok((tick, active.fields.filter(|_| !apply.stale)))
    }
}
