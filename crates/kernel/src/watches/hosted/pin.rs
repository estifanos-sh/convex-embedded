//! docs/spec/runtime/dispatch.yaml, Pinned

use super::super::Watches;
use super::super::retained::{Cache, Readback, Retained, Spliced};
use super::super::scope::Watch;
use crate::client::Client;
use crate::handlers::cursor::{self, Cursor};
use crate::handlers::registry::{self};
use crate::handlers::tracker::Paged;
use crate::handlers::{Ends, Pins, Reads};
use crate::outbox::Outbox;
use std::collections::{BTreeMap, BTreeSet};
use storage::StorageError;
use value::Value;

use super::{
    Cover, Kept, Lens, Run, at, ended_at, ends_at, last, past, provisional, ran, same, seam,
    withheld,
};

impl Watches {
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(super) fn copy(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        reads: &Reads,
        kept: &mut Kept,
        run: Option<&Value>,
        lens: &Lens<'_>,
    ) -> Result<Option<Cache>, StorageError> {
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Readback::new(&kept.entry, step)?),
        };
        let result = &kept.entry;
        let past = past(result);
        let mut retained = Retained::new(
            result,
            step,
            reading,
            self.hosts.withheld.contains(&watch) && !self.online(),
        );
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
        entry.view.paired = retained.paired;
        match reconstructed {
            // docs/spec/runtime/dispatch.yaml, Localized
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
            // docs/spec/runtime/dispatch.yaml, Served
            Err(error) => {
                entry.view.cover = Cover::Uncovered;
                let seen = (result.key.clone(), result.skeleton_hash);
                if !matches!(error, StorageError::Unheld(_))
                    && entry.view.unresolved.as_deref() != Some(&seen)
                {
                    entry.view.unresolved = Some(Box::new(seen));
                    self.hosts
                        .faults
                        .push(("cache.serve", binding::Failure::from(error)));
                }
                Ok(None)
            }
        }
    }

    /// docs/spec/queries/pagination.yaml, Unnamed
    pub(super) fn end(
        &self,
        watch: Watch,
        reads: &Reads,
        fields: &mut Spliced<'_>,
        (taken, client): (bool, Option<&Client>),
        past: Vec<String>,
    ) -> Option<()> {
        if !matches!(fields.field("continueCursor"), Some(Value::String(_))) {
            return Some(());
        }
        let [read] = reads.pages.as_slice() else {
            if !reads.pages.is_empty() {
                return None;
            }
            // docs/spec/runtime/dispatch.yaml, Copied
            for (name, past) in [("continueCursor", past), ("splitCursor", Vec::new())] {
                if let Some(Value::String(ended)) = fields.field(name)
                    && let Some((sealed, stand)) = copied(ended)
                {
                    let at = Cursor::copied(sealed, past, stand);
                    fields.set(name, Value::String(at.encode()));
                }
            }
            return Some(());
        };
        // docs/spec/queries/pagination.yaml, Position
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

    /// docs/spec/runtime/dispatch.yaml, Pinned; docs/spec/queries/pagination.yaml, Sent
    fn sent(&self, watch: Watch, read: &Paged, client: Option<&Client>) -> bool {
        let Some((entry, client)) = self.watched.get(&watch).zip(client) else {
            return false;
        };
        let view = &entry.view;
        let matches_end = match &view.ends {
            Ends::Unpinned => false,
            Ends::Copied(_) => true,
            Ends::Named(ends) => {
                ends.len() == 1 && ends.get(&read.key) == Some(&read.continue_cursor)
            }
        };
        view.end.is_none()
            && matches_end
            && view
                .described
                .as_ref()
                .filter(|described| described.whole)
                .and_then(|described| described.held.as_ref())
                .is_some_and(|held| {
                    held.subscription().end.is_some() && client.sent(held.subscription())
                })
    }

    /// docs/spec/runtime/dispatch.yaml, Pinned
    pub(super) fn pin(&mut self, watch: Watch, reads: &Reads, served: &Run, outbox: &mut Outbox) {
        // docs/spec/queries/pagination.yaml, Reloaded
        let emptied = served
            .cache
            .as_ref()
            .is_some_and(|cache| cache.open && cache.empty);
        let answered = served
            .cache
            .as_ref()
            .and_then(|cache| Some((!cache.open, cache.continued.clone()?)));
        let ends = if reads.pages.is_empty() {
            let Some(current) = self
                .watched
                .get(&watch)
                .map(|entry| entry.view.ends.clone())
            else {
                return;
            };
            // docs/spec/runtime/dispatch.yaml, Copied
            match current {
                Ends::Unpinned => match answered {
                    Some((false, continued)) if served.complete || served.pins => {
                        Ends::Copied(continued)
                    }
                    _ => Ends::Unpinned,
                },
                Ends::Copied(end) => {
                    if emptied && !self.followed_at(watch, None, &end) {
                        Ends::Unpinned
                    } else {
                        Ends::Copied(end)
                    }
                }
                Ends::Named(mut map) => {
                    if emptied {
                        map.retain(|read, end| self.followed_at(watch, Some(read), end));
                    }
                    Ends::named(map)
                }
            }
        } else {
            let unpinned: BTreeSet<&String> = match self.watched.get(&watch) {
                Some(entry) if emptied => reads
                    .pages
                    .iter()
                    .filter(|read| read.pinned)
                    .filter(|read| {
                        let pinned = match &entry.view.ends {
                            Ends::Unpinned => None,
                            Ends::Copied(end) => Some(end.as_str()),
                            Ends::Named(ends) => ends.get(&read.key).map(String::as_str),
                        };
                        pinned.is_some_and(|end| !self.followed_at(watch, Some(&read.key), end))
                    })
                    .map(|read| &read.key)
                    .collect(),
                _ => BTreeSet::new(),
            };
            let Some(entry) = self.watched.get(&watch) else {
                return;
            };
            let mut map = BTreeMap::new();
            for read in &reads.pages {
                if unpinned.contains(&read.key) {
                    continue;
                }
                if let Ends::Named(prev) = &entry.view.ends
                    && let Some(pinned) = prev.get(&read.key)
                {
                    map.insert(read.key.clone(), pinned.clone());
                    continue;
                }
                if read.pinned {
                    if matches!(entry.view.ends, Ends::Copied(_)) {
                        map.insert(read.key.clone(), read.continue_cursor.clone());
                    }
                    continue;
                }
                let (done, continued) = answered
                    .clone()
                    .unwrap_or_else(|| (read.is_done, read.continue_cursor.clone()));
                if served.complete || (!done && served.pins) {
                    map.insert(read.key.clone(), continued);
                }
            }
            Ends::named(map)
        };
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        if ends == entry.view.ends {
            return;
        }
        let before = std::mem::replace(&mut entry.view.ends, ends);
        if entry.view.described.is_some() {
            self.keep(watch, None);
        }
        self.ended(watch, &before, outbox);
        // docs/spec/runtime/dispatch.yaml, Pinned
        if !self.online() && reads.pages.iter().any(|read| !read.pinned) {
            self.again(watch);
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Pinned
    pub(super) fn followed_at(&self, watch: Watch, read: Option<&str>, end: &str) -> bool {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return false;
        };
        let key = match read {
            Some(read) => at(read, end, &view.id),
            None => seam(None, end, &view.id),
        };
        self.hosts
            .seams
            .get(&key)
            .is_some_and(|seam| seam.after.iter().any(|other| *other != watch))
    }

    pub(super) fn end_seams(ends: &Ends, id: &str) -> BTreeMap<String, bool> {
        let mut seams = BTreeMap::new();
        match ends {
            Ends::Unpinned => {}
            Ends::Copied(end) => {
                seams.insert(seam(None, end, id), withheld(end));
            }
            Ends::Named(ends) => {
                for (read, end) in ends {
                    let is_withheld = withheld(end);
                    for key in [at(read, end, id), provisional(read, id)] {
                        *seams.entry(key).or_default() |= is_withheld;
                    }
                }
            }
        }
        seams
    }

    pub(super) fn end_provisionals<'a>(
        ends: &'a Ends,
        id: &str,
    ) -> BTreeMap<String, (&'a str, &'a str)> {
        let mut out = BTreeMap::new();
        if let Ends::Named(ends) = ends {
            for (read, end) in ends {
                out.insert(provisional(read, id), (read.as_str(), end.as_str()));
            }
        }
        out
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
                self.closed(
                    &self::seam(cursor.scope.as_deref(), start, &view.id),
                    &mut pins.from,
                );
            }
        }
        for (seam, is_withheld) in Self::end_seams(&view.ends, &view.id) {
            if is_withheld {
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
                match &view.ends {
                    Ends::Unpinned => {}
                    Ends::Copied(end) => out.push(end.clone()),
                    Ends::Named(ends) => out.extend(ends.values().cloned()),
                }
            }
        }
    }

    pub(super) fn ended(&mut self, watch: Watch, before: &Ends, outbox: &mut Outbox) {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return;
        };
        let (ends, id, start) = (view.ends.clone(), view.id.clone(), view.seam.clone());
        let half = view.half.as_ref().map(|(seam, _)| seam.clone());
        let old_seams = Self::end_seams(before, &id);
        let new_seams = Self::end_seams(&ends, &id);
        for seam in old_seams.keys() {
            if !new_seams.contains_key(seam) && half.as_ref() != Some(seam) {
                self.depart(watch, seam);
            }
        }
        for (seam, is_withheld) in &new_seams {
            self.hosts
                .seams
                .entry(seam.clone())
                .or_default()
                .before
                .insert(watch, *is_withheld);
        }
        let old_prov = Self::end_provisionals(before, &id);
        let new_prov = Self::end_provisionals(&ends, &id);
        for (chained, (read, _)) in &old_prov {
            if !new_prov.contains_key(chained) {
                let pinned = self.holding(chained, read);
                self.repin(chained, pinned, outbox);
            }
        }
        for (chained, (_, end)) in &new_prov {
            if old_prov.get(chained).map(|(_, old)| *old) != Some(*end) {
                self.repin(chained, Some((*end).to_owned()), outbox);
            }
        }
        if let Some(start) = start.filter(|_| before != &ends) {
            self.bounded(&start, watch);
        }
    }

    pub(super) fn holding(&self, seam: &str, read: &str) -> Option<String> {
        self.hosts.seams.get(seam)?.before.keys().find_map(|held| {
            match &self.watched.get(held)?.view.ends {
                Ends::Unpinned | Ends::Copied(_) => None,
                Ends::Named(ends) => ends.get(read).cloned(),
            }
        })
    }

    /// docs/spec/queries/pagination.yaml, Repin
    pub(super) fn repin(&mut self, seam: &str, pinned: Option<String>, outbox: &mut Outbox) {
        let Some(held) = self.hosts.seams.get_mut(seam) else {
            return;
        };
        if held.pinned == pinned {
            return;
        }
        held.pinned = pinned;
        let chained: BTreeSet<Watch> = held.after.iter().copied().collect();
        for watch in &chained {
            self.keep(*watch, None);
        }
        if !chained.is_empty() {
            self.owe(chained, outbox);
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

/// docs/spec/runtime/dispatch.yaml, Copied
fn copied(ended: &str) -> Option<(String, Vec<storage::ColValue>)> {
    let body = storage::json::object(ended).ok()?;
    let Value::String(sealed) = storage::json::value(body.get("e")?.get()).ok()? else {
        return None;
    };
    let mut stand = Vec::new();
    if let Some(key) = body.get("k") {
        for entry in storage::json::array(key.get()).ok()? {
            let entry = storage::json::array(entry.get()).ok()?;
            stand.push(match entry.first() {
                None => storage::ColValue::Undefined,
                Some(raw) => storage::ColValue::of(Some(&storage::json::value(raw.get()).ok()?)),
            });
        }
    }
    Some((sealed, stand))
}
