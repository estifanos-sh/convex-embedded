//! docs/spec/runtime/dispatch.yaml, Scoped, Formed, Pinned

use super::super::Watches;
use super::super::scope::Watch;
use crate::client::Client;
#[cfg(feature = "counters")]
use crate::handlers::Pins;
use crate::handlers::cursor::{self, Cursor};
use crate::handlers::meter::End as RangeEnd;
use crate::handlers::tracker::Paged;
use crate::handlers::{Done, Ends, ReadSet, stood, stored_key};
use crate::outbox::Outbox;
use std::sync::Arc;
use storage::StorageError;
use value::Value;

use super::{Last, Lens, Ran, keyed, retained};

impl Watches {
    /// docs/spec/queries/watches.yaml, Kept
    pub(super) fn landing(
        &mut self,
        watch: Watch,
        lens: &Lens<'_>,
        outbox: &mut Outbox,
        broken: &mut crate::broken::Broken,
    ) {
        let written = self.hosts.copied.remove(&watch);
        let kept = self
            .watched
            .get_mut(&watch)
            .and_then(|entry| entry.kept.take())
            .filter(|kept| {
                !self.queued.contains(&watch)
                    && !kept.reads.set.reaches(&self.sealing)
                    && (!written || self.whole(watch, broken))
            });
        let Some(mut kept) = kept else {
            #[cfg(feature = "counters")]
            self.because(watch, super::super::Queued::Landed);
            self.again(watch);
            return;
        };
        // docs/spec/queries/watches.yaml, Rebuilt
        kept.reads.proved = crate::handlers::Walked::default();
        // docs/spec/queries/watches.yaml, Kept
        kept.reads.foreign |= written;
        let based = self.finished(
            watch,
            kept.run,
            Some((Done::Returned(kept.bytes), kept.value, kept.reads)),
            true,
            lens,
            (outbox, broken),
        );
        if based.is_some() {
            self.again(watch);
        }
    }

    /// docs/spec/queries/pagination.yaml, Reached
    pub(in super::super) fn bound(
        &mut self,
        watch: Watch,
        pages: &[Paged],
        set: &mut ReadSet,
        kept: bool,
        broken: &mut crate::broken::Broken,
    ) -> Result<(), StorageError> {
        let store = Arc::clone(&self.store);
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return Ok(());
        };
        let mut unread = Vec::new();
        for read in pages.iter().filter(|read| !read.pinned) {
            let named_end = match &view.ends {
                Ends::Named(ends) => ends.get(&cursor::digest(&read.key)),
                Ends::Unpinned | Ends::Copied(_) => None,
            };
            let Some(((at, descending), end)) = read.window.zip(
                named_end
                    .and_then(|end| Cursor::decode(&end.text))
                    .filter(|end| end.pin.is_none() && end.past.is_empty()),
            ) else {
                continue;
            };
            if end.is_start() || end.is_unplaced() {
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
            let table = table.to_owned();
            let named = read.fields.clone();
            let budget = &mut self.budgets.bound;
            // docs/spec/queries/watches.yaml, Unreturned
            let key = stood(key, &named, &mut |id| {
                crate::broken::Broken::held(broken.own(
                    &store,
                    crate::broken::Asked::Somebody,
                    budget,
                    |step| stored_key(step.doc().row(&table, id)?, &named),
                ))
                .map_err(|error| error.unwrap_or(StorageError::Ended))
            })?;
            let Some(window) = set.windows.get_mut(at) else {
                continue;
            };
            let range = &mut Arc::make_mut(window).range;
            if descending {
                range.lower = RangeEnd { key, side: -1 };
            } else {
                range.upper = RangeEnd { key, side: 1 };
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

    /// docs/spec/queries/watches.yaml, Paged, Shown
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

    /// docs/spec/runtime/dispatch.yaml, Served
    pub(in super::super) fn copies(&self, watch: Watch) -> bool {
        self.hosts.copied.contains(&watch)
    }

    /// docs/spec/queries/watches.yaml, Kept
    pub(super) fn whole(&mut self, watch: Watch, broken: &mut crate::broken::Broken) -> bool {
        let store = Arc::clone(&self.store);
        let mut whole = false;
        let Some(entry) =
            (self.watched.get_mut(&watch)).filter(|entry| !entry.view.edits.archived())
        else {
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
        let took = crate::broken::Broken::held(broken.own(
            &store,
            crate::broken::Asked::Nobody,
            &mut self.budgets.whole,
            |step| {
                whole = retained(step, view, &key)?
                    && match view.retained.as_ref() {
                        Some(kept) => {
                            let entry = kept.held.decode()?;
                            entry.withheld.is_none()
                                && entry
                                    .skeleton
                                    .get("continueCursor")
                                    .and_then(Value::as_str)
                                    .is_none_or(keyed)
                        }
                        None => false,
                    };
                Ok(())
            },
        ));
        matches!(took, Ok(())) && whole
    }

    /// docs/spec/runtime/dispatch.yaml, Served; docs/spec/queries/watches.yaml, Unsettled
    pub(in super::super) fn waits(&self, watch: Watch) -> bool {
        self.watched.get(&watch).is_some_and(|entry| {
            !matches!(entry.view.last, Last::Value { .. })
                || entry.view.ran == Ran::Held
                || !matches!(entry.view.record, super::Record::Nothing)
                || entry
                    .view
                    .described
                    .as_ref()
                    .and_then(|described| described.held.as_ref())
                    .is_some_and(|held| self.hosts.refusals.contains_key(held.key()))
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Served; docs/spec/queries/watches.yaml, Holds
    pub(in super::super) fn hold(&mut self, watch: Watch, holds: bool) {
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.ran = if holds { Ran::Held } else { Ran::Answered };
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Served
    pub(in super::super) fn loading(&self, watch: Watch) -> bool {
        self.online()
            && self.hosts.scoped.contains(&watch)
            && self.watched.get(&watch).is_some_and(|entry| {
                entry.view.offline() || matches!(entry.view.last, Last::None | Last::Unloaded)
            })
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(crate) fn write(
        &mut self,
        lens: &Lens<'_>,
        client: &mut Client,
        broken: &mut crate::broken::Broken,
    ) {
        if !self.hosts.scoped.is_empty() {
            self.settled(lens, broken);
        }
        let whole = std::mem::take(&mut self.hosts.fresh);
        if !whole && !self.hosts.scope.moved() {
            return;
        }
        let scope = self.hosts.scope.write(whole);
        #[cfg(feature = "counters")]
        {
            self.hosts.written += scope.leave.len() as u64;
        }
        if whole || !scope.hold.is_empty() || !scope.leave.is_empty() {
            client.scope(scope);
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn written(&self) -> u64 {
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

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(crate) fn unwritten(&self) -> bool {
        self.hosts.scope.moved() || self.hosts.fresh
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn settled(&mut self, lens: &Lens<'_>, broken: &mut crate::broken::Broken) {
        if self.hosts.pending.is_empty() && self.hosts.identity.as_deref() == Some(lens.partition())
        {
            return;
        }
        let _settled = self.stepped(
            broken,
            crate::broken::Asked::Nobody,
            |budgets| &mut budgets.settled,
            |watches, step| {
                watches.settle(step, lens);
                Ok(())
            },
        );
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn settle(&mut self, step: &storage::Step<'_>, lens: &Lens<'_>) {
        if self.hosts.identity.as_deref() != Some(lens.partition()) {
            self.hosts.identity = Some(lens.partition().to_owned());
            let scoped: Vec<Watch> = self.hosts.scoped.iter().copied().collect();
            for watch in scoped {
                self.keep(watch, None);
            }
        }
        for watch in std::mem::take(&mut self.hosts.pending) {
            self.scoping(step, watch, lens);
        }
    }
}
