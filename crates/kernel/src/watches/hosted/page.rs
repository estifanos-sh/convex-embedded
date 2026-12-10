//! A hosted watch's pages: their bounds, writes and settlement.

use super::super::Watches;
use super::super::scope::Watch;
use crate::client::Client;
#[cfg(feature = "counters")]
use crate::handlers::Pins;
use crate::handlers::cursor::Cursor;
use crate::handlers::tracker::{Paged, ReadEnd};
use crate::handlers::{Done, ReadSet, key_of, stood};
use crate::outbox::Outbox;
use binding::Scalar;
use std::sync::Arc;
use storage::StorageError;
use value::Value;

use super::{Last, Lens, Ran, keyed, retained};

impl Watches {
    /// docs/spec/queries/watches.yaml, Kept
    pub(super) fn landing(&mut self, watch: Watch, lens: &Lens<'_>, outbox: &mut Outbox) {
        let written = self.hosts.copied.remove(&watch);
        let kept = self
            .watched
            .get_mut(&watch)
            .and_then(|entry| entry.kept.take())
            .filter(|kept| {
                !self.queued.contains(&watch)
                    && !kept.reads.set.reaches(&self.sealing)
                    && (!written || self.whole(watch))
            });
        let Some(kept) = kept else {
            #[cfg(feature = "counters")]
            self.because(watch, super::super::Queued::Landed);
            self.again(watch);
            return;
        };
        self.finished(
            watch,
            kept.run,
            Some((Done::Returned(kept.bytes), kept.value, kept.reads)),
            true,
            lens,
            outbox,
        );
    }

    /// docs/spec/queries/pagination.yaml, Reached
    pub(in super::super) fn bound(
        &self,
        watch: Watch,
        pages: &[Paged],
        set: &mut ReadSet,
        kept: bool,
    ) -> Result<(), StorageError> {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return Ok(());
        };
        let mut unread = Vec::new();
        for read in pages.iter().filter(|read| !read.pinned) {
            let Some(((at, descending), end)) = read.window.zip(
                view.ends
                    .get(&read.key)
                    .and_then(|end| Cursor::decode(end))
                    .filter(|end| end.pin.is_none() && end.past.is_empty()),
            ) else {
                continue;
            };
            if end.is_start() {
                unread.push(at);
                continue;
            }
            let Some((table, key)) = set
                .windows
                .get(at)
                .map(|window| window.table.as_str())
                .zip(end.key())
                .filter(|_| kept)
            else {
                continue;
            };
            let key = stood(key, &read.fields, &mut |id| {
                self.image(table, id).map(|row| match row {
                    Some(Value::Object(row)) => Some(key_of(&row, &read.fields)),
                    _ => None,
                })
            })?;
            let Some(window) = set.windows.get_mut(at) else {
                continue;
            };
            let end = Some(ReadEnd {
                key: key.into_iter().map(Scalar::from).collect(),
                after: !descending,
            });
            if descending {
                window.lower = end;
            } else {
                window.upper = end;
            }
        }
        unread.sort_unstable();
        for at in unread.into_iter().rev() {
            if at < set.windows.len() {
                set.windows.remove(at);
            }
        }
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, Paged
    pub(in super::super) fn paged(&mut self, watch: Watch) -> bool {
        let Some(view) = self
            .watched
            .get(&watch)
            .map(|entry| &entry.view)
            .filter(|_| self.online() && self.hosts.scoped.contains(&watch))
        else {
            return true;
        };
        let Some(held) = view
            .described
            .as_ref()
            .and_then(|described| described.held.as_ref())
        else {
            return true;
        };
        if self.hosts.results.contains(held.key()) {
            self.hosts.copied.insert(watch);
            return false;
        }
        view.ends.is_empty()
    }

    /// Whether `watch` is answered from the result a landing rewrote (`paged`).
    pub(in super::super) fn copies(&self, watch: Watch) -> bool {
        self.hosts.copied.contains(&watch)
    }

    /// docs/spec/queries/watches.yaml, Kept
    pub(super) fn whole(&mut self, watch: Watch) -> bool {
        let store = Arc::clone(&self.store);
        let mut whole = false;
        let Some(entry) = self.watched.get_mut(&watch) else {
            return false;
        };
        let Some(key) = entry
            .view
            .described
            .as_ref()
            .and_then(|described| described.held.as_ref())
            .map(|held| held.key().to_owned())
        else {
            return false;
        };
        let view = &mut entry.view;
        #[expect(
            clippy::unused_result_ok,
            reason = "a store job that fails ends the store, whose next job reports it"
        )]
        store
            .job(&mut |store| {
                whole = retained(store, view, &key).unwrap_or(false)
                    && view.retained.as_ref().is_some_and(|kept| {
                        !kept.entry.withheld
                            && kept
                                .entry
                                .skeleton
                                .get("continueCursor")
                                .and_then(Value::as_str)
                                .is_none_or(keyed)
                    });
            })
            .ok();
        whole
    }

    /// docs/spec/queries/watches.yaml, Unsettled: whether `watch` waits on a write of this device,
    /// its last answer not a value, kept over a run that loaded, or its run answering over a
    /// refusal.
    pub(in super::super) fn waits(&self, watch: Watch) -> bool {
        self.watched.get(&watch).is_some_and(|entry| {
            !matches!(entry.view.last, Last::Value(_))
                || entry.view.ran == Ran::Held
                || entry
                    .view
                    .described
                    .as_ref()
                    .and_then(|described| described.held.as_ref())
                    .is_some_and(|held| self.hosts.refusals.contains_key(held.key()))
        })
    }

    /// docs/spec/queries/watches.yaml, Holds: whether `watch`'s last run loaded while it kept its
    /// last answer.
    pub(in super::super) fn hold(&mut self, watch: Watch, holds: bool) {
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.ran = if holds { Ran::Held } else { Ran::Answered };
        }
    }

    /// Whether a run of `watch` that answers `undefined` now is kept.
    pub(in super::super) fn loading(&self, watch: Watch) -> bool {
        self.online()
            && self.hosts.scoped.contains(&watch)
            && self.watched.get(&watch).is_some_and(|entry| {
                entry.view.offline() || matches!(entry.view.last, Last::None | Last::Unloaded)
            })
    }

    /// Hands the client what moved in the scope: everything, to a client that holds none of it.
    /// A client takes a scope write only behind its rows' pass, and lines its pages up with it
    /// on the pull that follows.
    pub(crate) fn write(&mut self, lens: &Lens<'_>, client: &mut Client) {
        if !self.hosts.scoped.is_empty() {
            self.settled(lens);
        }
        let whole = std::mem::take(&mut self.hosts.fresh);
        if !whole && !self.hosts.scope.moved() {
            return;
        }
        let scope = self.hosts.scope.write(whole);
        #[cfg(feature = "counters")]
        {
            self.hosts.written.0 += scope.release.len() as u64;
            self.hosts.written.1 += scope.leave.len() as u64;
        }
        if whole || !scope.hold.is_empty() || !scope.release.is_empty() || !scope.leave.is_empty() {
            client.scope(scope);
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn written(&self) -> (u64, u64) {
        self.hosts.written
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn owed_bounds(&self) -> u64 {
        self.hosts.bounded
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn closed_ends(&self) -> u64 {
        self.hosts.closed
    }

    #[cfg(feature = "counters")]
    pub(in super::super) fn closing(&mut self, pins: &Pins) {
        let ends = pins.from.len() + pins.bounds.len();
        self.hosts.closed += u64::try_from(ends).unwrap_or(u64::MAX);
    }

    /// Whether the client owes a scope write the watches moved.
    pub(crate) fn unwritten(&self) -> bool {
        self.hosts.scope.moved() || self.hosts.fresh
    }

    /// `settle` as one store job: a subscription that cannot be formed now waits for the event
    /// that maps a row it names.
    pub(super) fn settled(&mut self, lens: &Lens<'_>) {
        if self.hosts.pending.is_empty() && self.hosts.identity.as_deref() == Some(lens.partition) {
            return;
        }
        let store = Arc::clone(&self.store);
        #[expect(
            clippy::unused_result_ok,
            reason = "a store job that fails ends the store, whose next job reports it"
        )]
        store.job(&mut |_| self.settle(lens)).ok();
    }

    /// Forms the subscription of every scoped watch that has none kept: only the pending ones,
    /// unless the identity partition moved, which moves every subscription.
    pub(super) fn settle(&mut self, lens: &Lens<'_>) {
        if self.hosts.identity.as_deref() != Some(lens.partition) {
            self.hosts.identity = Some(lens.partition.to_owned());
            let scoped: Vec<Watch> = self.hosts.scoped.iter().copied().collect();
            for watch in scoped {
                self.keep(watch, None);
            }
        }
        for watch in std::mem::take(&mut self.hosts.pending) {
            self.scoping(watch, lens);
        }
    }
}
