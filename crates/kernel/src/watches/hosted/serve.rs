//! docs/spec/runtime/dispatch.yaml, Served

use super::super::Watches;
use super::super::retained::{Edits, Readback};
use super::super::scope::Watch;
use crate::handlers::cursor::Cursor;
use crate::handlers::{Ends, Reads};
use crate::outbox::Outbox;
use storage::StorageError;
use value::Value;

use super::{
    Cover, Kept, Landed, Last, Lens, Run, SPAN, Served, Shown, kept, refused, retained, unheld,
    untouched,
};

/// docs/spec/queries/pagination.yaml, Halves
fn ordered(before: &Cursor, after: &Cursor, descending: bool) -> bool {
    let (Some(left), Some(right)) = (before.key(), after.key()) else {
        return false;
    };
    if before.scope.is_none() || before.scope != after.scope || left.len() != right.len() {
        return false;
    }
    let order = left
        .iter()
        .zip(&right)
        .map(|(left, right)| left.compare(right))
        .find(|order| order.is_ne())
        .unwrap_or(std::cmp::Ordering::Equal);
    if descending {
        order.is_ge()
    } else {
        order.is_le()
    }
}

impl Watches {
    /// docs/spec/queries/pagination.yaml, Halves
    pub(super) fn split_from(&self, watch: Watch, key: Option<&str>, reads: &Reads) -> bool {
        if !self.online()
            || reads.foreign
            || reads.unreached
            || reads.unreturned
            || !reads.misses.is_empty()
        {
            return false;
        }
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return false;
        };
        let (Some(end), Ok(start), [read]) = (&view.end, &view.cursor, reads.pages.as_slice())
        else {
            return false;
        };
        let (Some(key), Some((_, descending))) = (key, read.window) else {
            return false;
        };
        if self.hosts.scope.landed(key) {
            return false;
        }
        let start = start.as_deref().map(|(_, cursor)| cursor);
        let ending = view
            .half
            .as_ref()
            .and_then(|(seam, _)| self.hosts.seams.get(seam))
            .into_iter()
            .flat_map(|seam| seam.before.keys().copied());
        self.hosts
            .scope
            .spanning(key, SPAN)
            .filter(|(held, _)| *held != key)
            .map(|(_, parent)| parent)
            .chain(ending)
            .any(|parent| parent != watch && self.covers(parent, (start, &end.1), descending))
    }

    /// docs/spec/queries/pagination.yaml, Halves
    fn covers(
        &self,
        parent: Watch,
        (start, end): (Option<&Cursor>, &Cursor),
        descending: bool,
    ) -> bool {
        let Some(view) = self.watched.get(&parent).map(|entry| &entry.view) else {
            return false;
        };
        let Ok(from) = &view.cursor else {
            return false;
        };
        if !view
            .held_key()
            .is_some_and(|held| self.hosts.scope.landed(held))
        {
            return false;
        }
        let to = match (&view.end, &view.ends) {
            (Some(end), _) => Some(end.1.clone()),
            (None, Ends::Copied(text)) => Cursor::decode(text),
            (None, Ends::Named(ends)) if ends.len() == 1 => {
                ends.values().next().and_then(|text| Cursor::decode(text))
            }
            _ => None,
        };
        let Some(to) = to else {
            return false;
        };
        let starts = match (from.as_deref().map(|(_, cursor)| cursor), start) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(from), Some(start)) => ordered(from, start, descending),
        };
        starts && (to.is_end() || ordered(end, &to, descending))
    }

    pub(super) fn prune(&mut self, watch: Watch) {
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.edits.forget();
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned, Upgraded; docs/spec/mutations/revisions.yaml, Own
    pub(super) fn unreturned(
        &mut self,
        step: &storage::Step<'_>,
        (watch, reads): (Watch, &Reads),
        (key, lens): (&str, &Lens<'_>),
        (own, archived): (bool, bool),
    ) -> Result<bool, StorageError> {
        let online = self.online();
        let spans = (!online).then_some(self.hosts.turns);
        let awake = |page: &str| lens.client.is_some_and(|client| client.awake(page));
        let live: Option<&dyn Fn(&str) -> bool> = (online && !archived).then_some(&awake);
        let read: Vec<(&str, &str)> = if live.is_some() && lens.client.is_some() {
            reads
                .set
                .docs
                .iter()
                .flat_map(|(table, ids)| ids.iter().map(move |id| (table.as_str(), &**id)))
                .collect()
        } else {
            Vec::new()
        };
        let unreturned = !read.is_empty() && step.result().withheld(None, &read, live)?;
        let kept = match self.watched.get_mut(&watch) {
            Some(entry) if self.hosts.scope.landed(key) || !online => {
                if kept(step, &mut entry.view, key, spans)? {
                    entry.view.retained.as_ref()
                } else {
                    None
                }
            }
            _ => None,
        };
        let withheld = match kept {
            Some(kept) => unreturned || step.result().withheld(Some(&kept.entry.key), &[], live)?,
            None => unreturned,
        };
        let copied = kept.is_some();
        if withheld {
            self.hosts.withheld.insert(watch);
        } else {
            self.hosts.withheld.remove(&watch);
        }
        if !withheld || !copied {
            return Ok(withheld);
        }
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(true);
        };
        let view = &mut entry.view;
        let Some(kept) = view.retained.as_mut() else {
            return Ok(true);
        };
        view.cover = Cover::Uncovered;
        if !online {
            return Ok(true);
        }
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Readback::new(&kept.entry, step)?),
        };
        if own || reading.moved(step)? {
            return Err(StorageError::Unheld(entry.request.name.clone()));
        }
        Ok(true)
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(super) fn scoping(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        lens: &Lens<'_>,
    ) -> Option<String> {
        let described = self.describe(step, watch, lens);
        let entry = self.watched.get_mut(&watch)?;
        match described {
            Ok(key) => {
                entry.view.faulted = None;
                key
            }
            Err(error) => {
                let failure = binding::Failure::from(error);
                if entry.view.faulted.as_ref() != Some(&failure.message) {
                    entry.view.faulted = Some(failure.message.clone());
                    self.hosts.faults.push(("remote.scope", failure));
                }
                None
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    pub(crate) fn report(&mut self, outbox: &mut Outbox) {
        for (span, failure) in std::mem::take(&mut self.hosts.faults) {
            outbox.effect(&binding::CoreEffect::Trace {
                span: span.to_owned(),
                failure,
            });
        }
    }

    /// docs/spec/files/reads.yaml, Uninstalled; docs/spec/fields/disclosure.yaml, Manifest; docs/spec/queries/watches.yaml, Named
    pub(super) fn shown(
        &mut self,
        watch: Watch,
        bytes: Vec<u8>,
        reads: &Reads,
        served: Served,
        outbox: &mut Outbox,
    ) -> Shown {
        let online = self.online();
        // docs/spec/queries/watches.yaml, Holds
        let Served::Run(served) = served else {
            return Shown::Kept;
        };
        // docs/spec/queries/watches.yaml, Online
        let held = self
            .watched
            .get(&watch)
            .and_then(|entry| entry.view.described.as_ref())
            .is_some_and(|described| described.held.is_some());
        self.pin(watch, reads, &served, outbox);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Shown::Unloaded;
        };
        entry.view.healing = false;
        entry.view.cover = match (served.local, entry.view.cover) {
            (true, _) => Cover::Answered,
            (false, Cover::Uncovered) => Cover::Uncovered,
            (false, _) => Cover::Covered,
        };
        if online
            && (reads.waiting
                || (!served.complete && held)
                || ((reads.unreached || reads.unreturned) && served.cache.is_none()))
        {
            return Shown::Unloaded;
        }
        match served.cache {
            Some(cache) => Shown::Value(cache.bytes),
            None => Shown::Value(bytes),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Served
    pub(super) fn failed(
        &mut self,
        watch: Watch,
        reads: &Reads,
        answer: binding::CoreAnswer,
        landed: bool,
    ) -> Shown {
        let online = self.online();
        let scoped = self.hosts.scoped.contains(&watch);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Shown::Unloaded;
        };
        if entry.view.cover == Cover::Answered {
            entry.view.cover = Cover::Covered;
        }
        entry.view.healing = untouched(reads);
        if online && (!landed || (scoped && unheld(&answer) && !reads.opened)) {
            return Shown::Unloaded;
        }
        Shown::Error(answer)
    }

    /// docs/spec/queries/watches.yaml, Throws; docs/spec/fields/sealed.yaml, Served
    pub(super) fn landed(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        reads: &Reads,
        scoped: bool,
        lens: &Lens<'_>,
    ) -> Result<Result<Landed, binding::CoreAnswer>, StorageError> {
        if !scoped || reads.opened {
            return Ok(Ok(Landed::Run(true)));
        }
        let Some(key) = self.scoping(step, watch, lens) else {
            return Ok(Ok(Landed::Run(true)));
        };
        let (own, archived) = self.own(step, watch, reads, (Some(&key), lens))?;
        let withheld = self.unreturned(step, (watch, reads), (&key, lens), (own, archived))?;
        if (own || archived) && !withheld && !reads.unpinned() {
            return Ok(Ok(Landed::Run(true)));
        }
        if let Some(refused) = self.refusal(watch) {
            return Ok(Err(refused));
        }
        let current = self.current(&key);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Ok(Landed::Run(true)));
        };
        if !current || !retained(step, &mut entry.view, &key)? {
            return Ok(Ok(Landed::Run(false)));
        }
        if (!self.online() && !withheld) || reads.waiting {
            return Ok(Ok(Landed::Run(true)));
        }
        let Some(mut kept) = self
            .watched
            .get_mut(&watch)
            .and_then(|entry| entry.view.retained.take())
        else {
            return Ok(Ok(Landed::Run(false)));
        };
        let copy = self.copy(step, watch, reads, &mut kept, None, lens);
        let unread = withheld && !self.online();
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Ok(Landed::Run(false)));
        };
        entry.view.retained = Some(kept);
        match copy? {
            Some(copy) => Ok(Ok(Landed::Copy(copy))),
            None if unread => Err(StorageError::Unheld(entry.request.name.clone())),
            None => Ok(Ok(Landed::Run(false))),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped; docs/spec/queries/watches.yaml, Call
    pub(super) fn current(&self, key: &str) -> bool {
        !self.online() || self.hosts.scope.landed(key)
    }

    /// docs/spec/runtime/dispatch.yaml, Served
    pub(super) fn refusal(&self, watch: Watch) -> Option<binding::CoreAnswer> {
        let entry = self.watched.get(&watch)?;
        let held = entry.view.described.as_ref()?.held.as_ref()?;
        let refusal = self.hosts.refusals.get(held.key())?;
        Some(refused(&entry.request.name, refusal))
    }

    /// docs/spec/runtime/dispatch.yaml, Served
    pub(super) fn serve(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        (bytes, value): (&[u8], Option<&Value>),
        reads: &Reads,
        scoped: bool,
        lens: &Lens<'_>,
    ) -> Result<Served, StorageError> {
        // docs/spec/files/reads.yaml, Uninstalled
        if reads.waiting {
            return Ok(Served::run(false));
        }
        if !scoped {
            return Ok(Served::run(true));
        }
        let hidden = self.hides(&reads.set);
        let covered = self
            .watched
            .get(&watch)
            .is_some_and(|entry| entry.view.cover != Cover::Uncovered);
        if covered && !hidden && !reads.foreign && !reads.unreached && reads.misses.is_empty() {
            return Ok(Served::Run(Run {
                cache: None,
                complete: true,
                local: true,
                pins: true,
            }));
        }
        let key = self.scoping(step, watch, lens);
        let spans = (!self.online()).then_some(self.hosts.turns);
        let current = key.as_deref().is_some_and(|key| self.current(key));
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Served::run(true));
        };
        let Some(key) = key else {
            return Ok(Served::run(entry.view.described.is_some()));
        };
        let kept = kept(step, &mut entry.view, &key, spans)?;
        if !current || !kept || hidden {
            return Ok(Served::Run(Run {
                pins: kept || spans.is_some(),
                ..Run::new(false)
            }));
        }
        // docs/spec/fields/sealed.yaml, Served
        if reads.opened {
            return Ok(Served::Run(Run {
                cache: None,
                complete: true,
                local: true,
                pins: true,
            }));
        }
        let Some(mut kept) = entry.view.retained.take() else {
            return Ok(Served::run(false));
        };
        let mut edits = std::mem::take(&mut entry.view.edits);
        let served = self.answer(
            step,
            watch,
            (bytes, value),
            reads,
            (&mut kept, &mut edits),
            lens,
        );
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.retained = Some(kept);
            entry.view.edits = edits;
        }
        served
    }

    /// docs/spec/runtime/dispatch.yaml, Served, Readback
    pub(super) fn answer(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        (bytes, value): (&[u8], Option<&Value>),
        reads: &Reads,
        (kept, edits): (&mut Kept, &mut Edits),
        lens: &Lens<'_>,
    ) -> Result<Served, StorageError> {
        let decoded;
        let value = if let Some(value) = value {
            value
        } else {
            decoded = Value::decode(bytes).map_err(|_| {
                StorageError::Invariant("a query returned bytes that are not a value".to_owned())
            })?;
            &decoded
        };
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Readback::new(&kept.entry, step)?),
        };
        let standing = reading.stands(step, edits, (reads.foreign, &reads.misses), value)?;
        let withheld = self.hosts.withheld.contains(&watch);
        // docs/spec/queries/pagination.yaml, Short
        let open = kept.entry.skeleton.get("isDone") == Some(&Value::Boolean(false));
        let short = !standing.own
            && reads.pages.iter().any(|read| !read.pinned && read.is_done)
            && open
            && (standing.covered
                || value
                    .get("page")
                    .and_then(Value::as_array)
                    .is_some_and(<[Value]>::is_empty));
        // docs/spec/sync/pages.yaml, Stand
        let unplaced = reads
            .pages
            .iter()
            .any(|read| read.pinned && !read.is_done && read.window.is_none());
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Served::run(true));
        };
        // docs/spec/runtime/dispatch.yaml, Readback
        entry.view.cover =
            if standing.covered && !standing.retained && !short && !withheld && !unplaced {
                Cover::Covered
            } else {
                Cover::Uncovered
            };
        // docs/spec/queries/pagination.yaml, Complete
        let ends = !standing.own && open && reads.pages.iter().any(|read| !read.pinned);
        if !standing.retained && !short && !ends && !reads.unreached && !withheld && !unplaced {
            return Ok(Served::run(true));
        }
        Ok(
            match self.copy(step, watch, reads, kept, Some(value), lens)? {
                None if withheld && !self.online() => {
                    return Err(StorageError::Unheld(kept.entry.key.clone()));
                }
                // docs/spec/queries/watches.yaml, Holds
                None if !self.online()
                    && self
                        .watched
                        .get(&watch)
                        .is_some_and(|entry| matches!(entry.view.last, Last::Value { .. })) =>
                {
                    Served::Kept
                }
                None => Served::run(false),
                Some(cache) => Served::Run(Run {
                    cache: Some(cache),
                    complete: true,
                    local: false,
                    pins: true,
                }),
            },
        )
    }
}
