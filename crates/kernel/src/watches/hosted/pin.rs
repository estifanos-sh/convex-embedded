//! A hosted watch's end and pins.

use super::super::Watches;
use super::super::retained::{Cache, Readback, Retained, Spliced};
use super::super::scope::Watch;
use crate::client::Client;
use crate::handlers::cursor::{self, Cursor};
use crate::handlers::registry::{self};
use crate::handlers::tracker::Paged;
use crate::handlers::{Pins, Reads};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use storage::StorageError;
use value::Value;

use super::{
    Cover, Kept, Lens, Served, ended_at, ends_at, following, last, past, provisional, ran, same,
    seam, withheld,
};

impl Watches {
    /// The retained result `kept` read back as the answer `watch` is given, its cursor at the
    /// device's end; `None` while the store cannot read it whole yet.
    pub(super) fn copy(
        &mut self,
        watch: Watch,
        reads: &Reads,
        kept: &mut Kept,
        run: Option<&Value>,
        lens: &Lens<'_>,
    ) -> Result<Option<Cache>, StorageError> {
        let store = Arc::clone(&self.store);
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Readback::new(&kept.entry, &store)?),
        };
        let result = &kept.entry;
        let past = past(result);
        let mut retained = Retained::new(result, &store, reading);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(None);
        };
        let returns = match lens.registry.and_then(|registry| {
            Some((
                registry,
                registry.get(registry::canonical(&entry.request.name))?,
            ))
        }) {
            Some((registry, function)) => registry.declared(function)?.returns_walk.as_ref(),
            None => None,
        };
        let reconstructed = retained.reconstruct(returns, run);
        entry.view.unnamed = retained.unnamed;
        match reconstructed {
            // A field the result names is held at another seq: the copy is read once it reaches it.
            Ok(None) => Ok(None),
            Ok(Some(mut spliced)) => {
                entry.view.unresolved = None;
                entry.view.copied = retained.copied;
                let ended = self.end(
                    watch,
                    reads,
                    &mut spliced,
                    (kept.turn.is_some(), lens.client),
                    past,
                );
                Ok(ended.map(|()| spliced.cache()))
            }
            // The deployment's copy cannot be read back over what the store holds: the device's
            // own run is no stand-in for it, so a connected watch loads until a copy it can read
            // lands.
            Err(error) => {
                entry.view.cover = Cover::Uncovered;
                let seen = (result.key.clone(), result.skeleton_hash);
                if !matches!(error, StorageError::Pending(_))
                    && entry.view.unresolved.as_deref() != Some(&seen)
                {
                    entry.view.unresolved = Some(Box::new(seen));
                    self.hosts
                        .faults
                        .push(("cache.serve", binding::Failure::from(error).message));
                }
                Ok(None)
            }
        }
    }

    /// A served page with the device's cursor at its end, never the deployment's
    /// (docs/spec/queries/pagination.yaml, Unnamed): the `endCursor` its arguments asked, once its
    /// subscription was formed with that end; its provisional end once it is done (the end it
    /// pinned, once it has); or else the device's cursor at the position the deployment's cursor
    /// names, which holds even once the rows of the page were deleted. A value that paginated
    /// nothing is served as it is; one that paginated and answers no page is not served.
    pub(super) fn end(
        &self,
        watch: Watch,
        reads: &Reads,
        fields: &mut Spliced<'_>,
        (taken, client): (bool, Option<&Client>),
        past: Vec<String>,
    ) -> Option<()> {
        let [read] = reads.pages.as_slice() else {
            return reads.pages.is_empty().then_some(());
        };
        if !matches!(fields.field("continueCursor"), Some(Value::String(_))) {
            return None;
        }
        // A copy whose end row was deleted or moved is still its page
        // (docs/spec/queries/pagination.yaml, Position). An end re-anchored at another page's pin
        // formed the subscription at that pin instead.
        let asked = self.watched.get(&watch).and_then(|entry| {
            let end = &entry.view.end.as_ref()?.1;
            let whole = entry.view.described.as_ref()?.whole;
            let anchored = end.pin.is_some()
                && self
                    .hosts
                    .pinned(entry.view.half.as_ref().map(|(seam, _)| seam))
                    .is_some();
            (whole
                && !anchored
                && read.pinned
                && Cursor::decode(&read.continue_cursor).as_ref() == Some(end))
            .then_some(end)
        });
        // docs/spec/queries/pagination.yaml, Cursors
        if let Some(Value::String(split)) = fields.field("splitCursor") {
            let inside = asked.is_none_or(|end| ends_at(fields, read, end));
            let split = ended_at(split, read, None).filter(|_| inside);
            if split.is_none()
                && fields.field("pageStatus").and_then(Value::as_str) == Some("SplitRequired")
            {
                return None;
            }
            let split = split.map_or(Value::Null, |at| Value::String(at.encode()));
            fields.set("splitCursor", split);
        }
        if let Some(end) = asked {
            fields.set("isDone", Value::Boolean(end.is_end()));
            fields.set(
                "continueCursor",
                Value::String(read.continue_cursor.clone()),
            );
            return Some(());
        }
        if fields.field("isDone") != Some(&Value::Boolean(false)) {
            let continued = if !read.pinned {
                cursor::Answer::provisional(&read.scope, &read.key)
            } else if Cursor::decode(&read.continue_cursor).is_some_and(|end| end.is_end()) {
                read.continue_cursor.clone()
            } else {
                return None;
            };
            fields.set("continueCursor", Value::String(continued));
            return Some(());
        }
        // docs/spec/queries/pagination.yaml, Taken
        let run = if taken {
            fields.last().and_then(|row| last(&row, read))
        } else {
            ran(read)
        };
        let mut at = fields
            .field("continueCursor")
            .and_then(Value::as_str)
            .and_then(|ended| ended_at(ended, read, run))?;
        if !read.pinned {
            at.past = past;
            fields.set("continueCursor", Value::String(at.encode()));
            return Some(());
        }
        let pinned = Cursor::decode(&read.continue_cursor)?;
        if !same(&at, &pinned, "_creationTime") && !self.sent(watch, read, client) {
            return None;
        }
        fields.set(
            "continueCursor",
            Value::String(read.continue_cursor.clone()),
        );
        Some(())
    }

    /// docs/spec/queries/pagination.yaml, Sent: whether the copy of `watch`'s page is the one its
    /// subscription asked at the end `read` pinned, which the deployment's page ends at whatever
    /// row it last returns before it, as one pinned on a row it does not hold (Refused).
    fn sent(&self, watch: Watch, read: &Paged, client: Option<&Client>) -> bool {
        let Some((entry, client)) = self.watched.get(&watch).zip(client) else {
            return false;
        };
        let view = &entry.view;
        view.end.is_none()
            && view.ends.len() == 1
            && view.ends.get(&read.key) == Some(&read.continue_cursor)
            && view
                .described
                .as_ref()
                .filter(|described| described.whole)
                .and_then(|described| described.held.as_ref())
                .is_some_and(|held| {
                    held.subscription().end.is_some() && client.sent(held.subscription())
                })
    }

    /// Keeps the ends of the paginated reads the answered run made, as Convex's journal holds
    /// only the latest run's, and pins each unpinned one at the end it answered: a page not done
    /// at its cursor, and a done page at the end of the range once the answer is complete, as
    /// Convex pins one. A done answer given before the deployment's copy of the page reached the
    /// device only says what the device holds so far, so it pins nothing. A moved pin forms the
    /// watch's hosted subscription again, so the deployment's page ends where the device's does.
    pub(super) fn pin(&mut self, watch: Watch, reads: &Reads, served: &Served) {
        // docs/spec/queries/pagination.yaml, Reloaded
        let emptied = served
            .cache
            .as_ref()
            .is_some_and(|cache| cache.open && cache.empty);
        let unpinned: BTreeSet<&String> = match self.watched.get(&watch) {
            Some(entry) if emptied => reads
                .pages
                .iter()
                .filter(|read| read.pinned)
                .filter(|read| {
                    entry
                        .view
                        .ends
                        .get(&read.key)
                        .is_some_and(|end| !self.followed_at(watch, &read.key, end))
                })
                .map(|read| &read.key)
                .collect(),
            _ => BTreeSet::new(),
        };
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        let answered = served
            .cache
            .as_ref()
            .and_then(|cache| Some((!cache.open, cache.continued.clone()?)));
        let mut ends = BTreeMap::new();
        for read in &reads.pages {
            if unpinned.contains(&read.key) {
                continue;
            }
            if let Some(pinned) = entry.view.ends.get(&read.key) {
                ends.insert(read.key.clone(), pinned.clone());
                continue;
            }
            if read.pinned {
                continue;
            }
            let (done, continued) = answered
                .clone()
                .unwrap_or_else(|| (read.is_done, read.continue_cursor.clone()));
            if served.complete || (!done && served.pins) {
                ends.insert(read.key.clone(), continued);
            }
        }
        if ends == entry.view.ends {
            return;
        }
        let before = std::mem::replace(&mut entry.view.ends, ends);
        if entry.view.described.is_some() {
            self.keep(watch, None);
        }
        self.ended(watch, &before);
    }

    /// Whether a page other than `watch`'s starts at the end `end`.
    pub(super) fn followed_at(&self, watch: Watch, read: &str, end: &str) -> bool {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return false;
        };
        let [at, _] = following(read, end, &view.id);
        self.hosts
            .seams
            .get(&at)
            .is_some_and(|seam| seam.after.iter().any(|other| *other != watch))
    }

    pub(in super::super) fn pins(&self, watch: Watch) -> Option<Pins> {
        let view = &self.watched.get(&watch)?.view;
        let mut pins = Pins {
            ends: view.ends.clone(),
            starts: BTreeMap::new(),
            from: Vec::new(),
            bounds: Vec::new(),
        };
        let cursor = view.cursor.as_ref().ok().and_then(Option::as_deref);
        let start = view.chained().zip(self.hosts.pinned(view.seam.as_ref()));
        if let Some((pin, start)) = start {
            pins.starts.insert(pin.to_owned(), start.clone());
        }
        if let Some(((_, cursor), seam)) = cursor.zip(view.seam.as_ref())
            && (!cursor.past.is_empty() || start.is_some())
        {
            self.closed(seam, &mut pins.from);
            if let Some((_, start)) = start {
                self.closed(&self::seam(&cursor.scope, start, &view.id), &mut pins.from);
            }
        }
        for (read, end) in view.ends.iter().filter(|(_, end)| withheld(end)) {
            for seam in following(read, end, &view.id) {
                self.closed(&seam, &mut pins.bounds);
            }
        }
        if let Some((seam, _)) = view.half.as_ref().filter(|(_, end)| withheld(end)) {
            self.closed(seam, &mut pins.bounds);
        }
        Some(pins)
    }

    pub(super) fn closed(&self, seam: &str, out: &mut Vec<String>) {
        let Some(seam) = self.hosts.seams.get(seam) else {
            return;
        };
        for watch in &seam.after {
            if let Some(view) = self.watched.get(watch).map(|entry| &entry.view) {
                out.extend(view.half.iter().map(|(_, end)| end.clone()));
                out.extend(view.ends.values().cloned());
            }
        }
    }

    pub(super) fn ended(&mut self, watch: Watch, before: &BTreeMap<String, String>) {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return;
        };
        let (ends, id, start) = (view.ends.clone(), view.id.clone(), view.seam.clone());
        let half = view.half.as_ref().map(|(seam, _)| seam.clone());
        let mut moved = false;
        let added = ends.keys().filter(|read| !before.contains_key(*read));
        for read in before.keys().chain(added) {
            let (old, new) = (before.get(read), ends.get(read));
            if old == new {
                continue;
            }
            moved = true;
            let gone = old.into_iter().flat_map(|old| following(read, old, &id));
            for seam in gone.filter(|seam| half.as_ref() != Some(seam)) {
                self.depart(watch, &seam);
            }
            if let Some(end) = new {
                for seam in following(read, end, &id) {
                    let seam = self.hosts.seams.entry(seam).or_default();
                    seam.before.insert(watch, withheld(end));
                }
            }
            let chained = provisional(read, &id);
            let pinned = new.cloned().or_else(|| self.holding(&chained, read));
            self.repin(&chained, pinned);
        }
        if let Some(start) = start.filter(|_| moved) {
            self.bounded(&start, watch);
        }
    }

    pub(super) fn holding(&self, seam: &str, read: &str) -> Option<String> {
        self.hosts
            .seams
            .get(seam)?
            .before
            .keys()
            .find_map(|held| self.watched.get(held)?.view.ends.get(read).cloned())
    }

    /// docs/spec/queries/pagination.yaml, Repin
    pub(super) fn repin(&mut self, seam: &str, pinned: Option<String>) {
        let Some(held) = self.hosts.seams.get_mut(seam) else {
            return;
        };
        if held.pinned == pinned {
            return;
        }
        held.pinned = pinned;
        let chained: Vec<Watch> = held.after.iter().copied().collect();
        for chained in chained {
            self.keep(chained, None);
            self.again(chained);
        }
    }

    pub(super) fn depart(&mut self, watch: Watch, seam: &str) {
        if let Some(held) = self.hosts.seams.get_mut(seam) {
            held.before.remove(&watch);
            if held.before.is_empty() && held.after.is_empty() {
                self.hosts.seams.remove(seam);
            }
        }
    }
}
