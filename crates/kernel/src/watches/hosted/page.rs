//! docs/spec/runtime/dispatch.yaml, Scoped, Formed, Pinned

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
        &mut self,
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
            let table = table.to_owned();
            let named = read.fields.clone();
            let image = |id: &str| {
                let mut found = Err(StorageError::Ended);
                let mut broken = crate::broken::Broken::default();
                let mut slot = storage::Owed::Fresh(());
                let took = broken.own(
                    &self.store,
                    crate::broken::Asked::Nobody,
                    &mut slot,
                    |step| {
                        found = step.doc().image(&table, id);
                        Ok(())
                    },
                );
                took.ok()
                    .and_then(|_| found.ok())
                    .flatten()
                    .and_then(|row| match row {
                        Value::Object(row) => Some(key_of(&row, &named)),
                        _ => None,
                    })
            };
            let key = stood(key, &named, &mut |id| Ok::<_, StorageError>(image(id)))?;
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

    /// docs/spec/runtime/dispatch.yaml, Served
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
        let mut broken = crate::broken::Broken::default();
        let mut slot = storage::Owed::Fresh(());
        let took = crate::broken::Broken::held(broken.own(
            &store,
            crate::broken::Asked::Nobody,
            &mut slot,
            |step| {
                whole = retained(step, view, &key)?
                    && view.retained.as_ref().is_some_and(|kept| {
                        !kept.entry.withheld
                            && kept
                                .entry
                                .skeleton
                                .get("continueCursor")
                                .and_then(Value::as_str)
                                .is_none_or(keyed)
                    });
                Ok(())
            },
        ));
        matches!(took, Ok(())) && whole
    }

    /// docs/spec/runtime/dispatch.yaml, Served; docs/spec/queries/watches.yaml, Unsettled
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
    pub(super) fn settled(&mut self, lens: &Lens<'_>) {
        if self.hosts.pending.is_empty() && self.hosts.identity.as_deref() == Some(lens.partition) {
            return;
        }
        let store = Arc::clone(&self.store);
        let mut broken = crate::broken::Broken::default();
        let mut slot = storage::Owed::Fresh(());
        let _took = crate::broken::Broken::held(broken.own(
            &store,
            crate::broken::Asked::Nobody,
            &mut slot,
            |_| {
                self.settle(lens);
                Ok(())
            },
        ));
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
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
