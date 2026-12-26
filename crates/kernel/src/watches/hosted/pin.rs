//! docs/spec/runtime/dispatch.yaml, Pinned

use super::super::Watches;
use super::super::retained::{Cache, Readback, Retained, Spliced};
use super::super::scope::Watch;
use crate::handlers::cursor::{self, Cursor, Place};
use crate::handlers::registry::{self};
use crate::handlers::tracker::{Copied, Paged};
use crate::handlers::{End, Ends, Pins, Reads, Split, device_url, gone};
use crate::outbox::Outbox;
use crate::sealer::{Sealer, Unread};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use storage::{ResultEntry, StorageError};
use value::{Digest, Value};

use super::{
    Asked, Cover, Kept, Lens, Localized, Run, Stand, Start, View, Writes, ends_at, keyed, last,
    past, ran, same, seam, withheld,
};

impl Watches {
    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(super) fn copy(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        reads: &Reads,
        (kept, result): (&mut Kept, &ResultEntry),
        run: Option<&Value>,
        (lens, sealer): (&Lens<'_>, &mut Sealer),
    ) -> Result<Option<Cache>, StorageError> {
        let mut files = Copied::default();
        let urls = self.served(step, kept.held.key(), (lens, sealer), &mut files)?;
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(None);
        };
        // docs/spec/files/reads.yaml, Uninstalled
        let Some(urls) = urls else {
            entry.view.localized = Some(Box::new(Localized {
                copied: files,
                ..Localized::default()
            }));
            return Ok(None);
        };
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Readback::new(result, step)?),
        };
        let past = past(result);
        let sent = (self.watched.get(&watch)).is_some_and(|entry| entry.view.cover == Cover::Sent)
            || self.hosts.withheld.contains(&watch) && !self.online();
        let mut retained = Retained::new(result, step, reading, sent);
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
        let localized = entry.view.localized.insert(Box::new(Localized {
            unnamed: retained.unnamed,
            paired: retained.paired,
            copied: files,
        }));
        match reconstructed {
            // docs/spec/runtime/dispatch.yaml, Localized
            Ok(None) => Ok(None),
            Ok(Some(mut spliced)) => {
                spliced.localize(urls);
                entry.view.unresolved = None;
                localized.copied.join(retained.copied);
                let ended = self.end(watch, reads, &mut spliced, kept.turn.is_some(), past);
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

    /// docs/spec/files/hosted.yaml, Rows; docs/spec/fields/sealed.yaml, Served
    fn served(
        &mut self,
        step: &storage::Step<'_>,
        key: &str,
        (lens, sealer): (&Lens<'_>, &mut Sealer),
        read: &mut Copied,
    ) -> Result<Option<BTreeMap<String, Option<String>>>, StorageError> {
        let mut urls = BTreeMap::new();
        let mut landed = true;
        for (local, file) in step.file().told(key)? {
            let Some(served) = file.served else {
                continue;
            };
            read.row("_storage", &local, std::iter::empty());
            let metadata = step.file().read(&local)?;
            let url = match metadata.filter(storage::FileMetadata::held) {
                Some(metadata) => match sealer.opening(step, &metadata) {
                    Ok(opening) => device_url(step, lens.directory, &metadata, opening),
                    Err(Unread::Refused(_)) => Ok(Value::Null),
                    Err(Unread::Unloaded) => {
                        landed = false;
                        continue;
                    }
                },
                None => match gone(step, value::RowId::decode(&local)) {
                    Ok(true) => Ok(Value::Null),
                    Ok(false) => {
                        landed = false;
                        continue;
                    }
                    Err(fault) => Err(fault),
                },
            };
            match url {
                Ok(Value::String(url)) => urls.insert(served.url, Some(url)),
                Ok(_) => urls.insert(served.url, None),
                Err(fault) => {
                    self.hosts.faults.push(("cache.serve", *fault));
                    landed = false;
                    continue;
                }
            };
        }
        Ok(landed.then_some(urls))
    }

    /// docs/spec/queries/pagination.yaml, Unnamed
    pub(super) fn end(
        &self,
        watch: Watch,
        reads: &Reads,
        fields: &mut Spliced<'_>,
        taken: bool,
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
                    let mut at = Cursor::copied(sealed, past, stand);
                    // docs/spec/sync/pages.yaml, Stand
                    if name == "splitCursor" && !keyed(ended) {
                        at.position = Place::Unplaced;
                    }
                    fields.set(name, Value::String(at.encode()));
                }
            }
            return Some(());
        };
        // docs/spec/queries/pagination.yaml, Scoped
        let asked = self.watched.get(&watch).and_then(|entry| {
            let half = entry.view.half.as_ref()?;
            let whole = entry.view.described.as_ref()?.whole;
            let end = Cursor::decode(&half.text).filter(|_| whole && read.pinned)?;
            let anchored = end.pin.is_some() && self.hosts.pinned(&half.seam).is_some();
            (!anchored && Cursor::decode(&read.continue_cursor).as_ref() == Some(&end))
                .then_some(end)
        });
        // docs/spec/queries/pagination.yaml, Cursors
        if let Some(Value::String(split)) = fields.field("splitCursor") {
            let inside = asked.as_ref().is_none_or(|end| ends_at(fields, read, end));
            let split = read.split_at(split).filter(|_| inside);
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
            // docs/spec/runtime/dispatch.yaml, Pinned
            let continued = if read.pinned
                && Cursor::decode(&read.continue_cursor).is_some_and(|end| end.is_end())
            {
                read.continue_cursor.clone()
            } else {
                cursor::Answer::provisional(&read.scope, &read.key)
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
            .and_then(|ended| read.ended_at(ended, run))?;
        if !read.pinned {
            at.past = past;
            fields.set("continueCursor", Value::String(at.encode()));
            return Some(());
        }
        let pinned = Cursor::decode(&read.continue_cursor)?;
        // docs/spec/runtime/dispatch.yaml, Pinned
        if !same(&at, &pinned, "_creationTime") {
            at.past = past;
            fields.set("continueCursor", Value::String(at.encode()));
            return Some(());
        }
        fields.set(
            "continueCursor",
            Value::String(read.continue_cursor.clone()),
        );
        Some(())
    }

    /// docs/spec/runtime/dispatch.yaml, Pinned
    pub(super) fn pin(
        &mut self,
        watch: Watch,
        reads: &Reads,
        served: &Run,
        outbox: &mut Outbox,
    ) -> bool {
        // docs/spec/queries/pagination.yaml, Journal
        let emptied = served
            .cache
            .as_ref()
            .is_some_and(|cache| cache.open && cache.empty);
        let answered = served
            .cache
            .as_ref()
            .and_then(|cache| Some((!cache.open, cache.continued.clone()?)));
        let ends = if reads.pages.is_empty() {
            let Some((current, id)) = self
                .watched
                .get(&watch)
                .map(|entry| (entry.view.ends.clone(), &entry.view.id))
            else {
                return false;
            };
            // docs/spec/runtime/dispatch.yaml, Copied
            match current {
                Ends::Unpinned => match answered {
                    Some((false, continued)) if served.complete || served.pins => {
                        Ends::Copied(Arc::from(continued))
                    }
                    _ => Ends::Unpinned,
                },
                Ends::Copied(end) => {
                    if emptied && !self.followed_at(watch, &ended(&end, id)) {
                        Ends::Unpinned
                    } else {
                        Ends::Copied(end)
                    }
                }
                Ends::Named(mut map) => {
                    if emptied {
                        map.retain(|end| self.followed_at(watch, &end.seam));
                    }
                    Ends::kept(map)
                }
            }
        } else {
            let unpinned: BTreeSet<&String> = match self.watched.get(&watch) {
                Some(entry) if emptied => reads
                    .pages
                    .iter()
                    .filter(|read| read.pinned)
                    .filter(|read| {
                        prior(&entry.view, read)
                            .is_some_and(|end| !self.followed_at(watch, &end.seam))
                    })
                    .map(|read| &read.key)
                    .collect(),
                _ => BTreeSet::new(),
            };
            let Some(entry) = self.watched.get(&watch) else {
                return false;
            };
            let mut map = BTreeMap::new();
            for read in &reads.pages {
                if unpinned.contains(&read.key) {
                    continue;
                }
                if let Some(end) = kept(&entry.view, read, answered.as_ref()) {
                    map.insert(end.read, end);
                    continue;
                }
                if read.pinned {
                    continue;
                }
                let (done, continued) = answered
                    .clone()
                    .unwrap_or_else(|| (read.is_done, read.continue_cursor.clone()));
                if served.complete || (!done && served.pins) {
                    let end = End::new(&read.key, Arc::from(continued), &entry.view.id);
                    map.insert(end.read, end);
                }
            }
            Ends::named(map)
        };
        let Some(entry) = self.watched.get_mut(&watch) else {
            return false;
        };
        if ends == entry.view.ends {
            return false;
        }
        // docs/spec/runtime/dispatch.yaml, Pinned
        let moved = reads.pages.iter().any(|read| moved(&ends, read));
        let before = std::mem::replace(&mut entry.view.ends, ends);
        if entry.view.described.is_some() {
            self.keep(watch, None);
        }
        self.ended(watch, &before, outbox);
        // docs/spec/runtime/dispatch.yaml, Pinned
        let owed = served.writes == Writes::Owed;
        if owed || (moved && !self.online()) {
            self.again(watch);
        }
        owed
    }

    /// docs/spec/runtime/dispatch.yaml, Pinned
    pub(super) fn followed_at(&self, watch: Watch, seam: &Digest) -> bool {
        self.hosts
            .seams
            .get(seam)
            .is_some_and(|seam| seam.after.iter().any(|other| *other != watch))
    }

    pub(super) fn end_seams(ends: &Ends, id: &str) -> BTreeMap<Digest, bool> {
        let mut seams = BTreeMap::new();
        match ends {
            Ends::Unpinned => {}
            Ends::Copied(end) => {
                seams.insert(ended(end, id), withheld(Cursor::decode(end).as_ref()));
            }
            Ends::Named(ends) => {
                for end in ends.iter() {
                    let is_withheld = withheld(Cursor::decode(&end.text).as_ref());
                    for key in [end.seam, end.provisional] {
                        *seams.entry(key).or_default() |= is_withheld;
                    }
                }
            }
        }
        seams
    }

    pub(super) fn end_provisionals(ends: &Ends) -> BTreeMap<Digest, &End> {
        match ends {
            Ends::Unpinned | Ends::Copied(_) => BTreeMap::new(),
            Ends::Named(ends) => ends.iter().map(|end| (end.provisional, end)).collect(),
        }
    }

    pub(in super::super) fn pins(&self, watch: Watch) -> Option<Pins> {
        let entry = self.watched.get(&watch)?;
        let view = &entry.view;
        let mut pins = Pins {
            ends: view.ends.clone(),
            starts: BTreeMap::new(),
            from: Vec::new(),
            bounds: Vec::new(),
            split: self.split(watch),
        };
        match &view.start {
            Start::Page {
                seam,
                stand: Stand::Past,
            } => self.closed(seam, &mut pins.from),
            Start::Page {
                seam,
                stand: Stand::Chained,
            } => {
                if let Some(start) = self.hosts.pinned(seam) {
                    let args = Value::decode(&entry.request.args).ok()?;
                    let Cursor { scope, pin, .. } = Asked::new(&args).cursor.ok()??.cursor;
                    pins.starts.insert(pin?, Arc::clone(start));
                    self.closed(seam, &mut pins.from);
                    self.closed(
                        &self::seam(
                            scope.as_deref(),
                            start,
                            Cursor::decode(start).as_ref(),
                            &view.id,
                        ),
                        &mut pins.from,
                    );
                }
            }
            Start::Unpaged | Start::Several | Start::Page { .. } => {}
        }
        for (seam, is_withheld) in Self::end_seams(&view.ends, &view.id) {
            if is_withheld {
                self.closed(&seam, &mut pins.bounds);
            }
        }
        if let Some(half) = view.half.as_ref().filter(|half| half.withheld) {
            self.closed(&half.seam, &mut pins.bounds);
        }
        Some(pins)
    }

    /// docs/spec/queries/pagination.yaml, Halved
    pub(in super::super) fn split(&self, watch: Watch) -> Split {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return Split::default();
        };
        view.retained
            .as_ref()
            .filter(|kept| {
                view.held_key()
                    .map_or_else(|| kept.turn.is_none(), |key| key == kept.held.key())
            })
            .map_or_default(|kept| kept.split.clone())
    }

    pub(super) fn closed(&self, seam: &Digest, out: &mut Vec<Arc<str>>) {
        let Some(seam) = self.hosts.seams.get(seam) else {
            return;
        };
        for watch in &seam.after {
            if let Some(view) = self.watched.get(watch).map(|entry| &entry.view) {
                out.extend(view.half.iter().map(|half| Arc::clone(&half.text)));
                match &view.ends {
                    Ends::Unpinned => {}
                    Ends::Copied(end) => out.push(Arc::clone(end)),
                    Ends::Named(ends) => {
                        out.extend(ends.iter().map(|end| Arc::clone(&end.text)));
                    }
                }
            }
        }
    }

    pub(in super::super) fn ended(&mut self, watch: Watch, before: &Ends, outbox: &mut Outbox) {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return;
        };
        let (ends, id) = (view.ends.clone(), view.id.clone());
        let start = view.start.seam().copied();
        let half = view.half.as_ref().map(|half| half.seam);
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
                .entry(*seam)
                .or_default()
                .precede(watch, *is_withheld);
        }
        let old_provisionals = Self::end_provisionals(before);
        let new_provisionals = Self::end_provisionals(&ends);
        for (chained, end) in &old_provisionals {
            if !new_provisionals.contains_key(chained) {
                let pinned = self.holding(end);
                self.repin(chained, pinned, outbox);
            }
        }
        for (chained, end) in &new_provisionals {
            if old_provisionals.get(chained).map(|old| &old.text) != Some(&end.text) {
                self.repin(chained, Some(Arc::clone(&end.text)), outbox);
            }
        }
        if let Some(start) = start.filter(|_| before != &ends) {
            self.bounded(&start, watch);
        }
    }

    pub(super) fn holding(&self, end: &End) -> Option<Arc<str>> {
        let seam = self.hosts.seams.get(&end.provisional)?;
        seam.before
            .iter()
            .find_map(|before| match &self.watched.get(&before.watch)?.view.ends {
                Ends::Unpinned | Ends::Copied(_) => None,
                Ends::Named(ends) => ends.get(&end.read).map(|end| Arc::clone(&end.text)),
            })
    }

    /// docs/spec/queries/pagination.yaml, Repin
    pub(super) fn repin(&mut self, seam: &Digest, pinned: Option<Arc<str>>, outbox: &mut Outbox) {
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

    pub(super) fn depart(&mut self, watch: Watch, seam: &Digest) {
        if let Some(held) = self.hosts.seams.get_mut(seam) {
            held.before.remove(&watch);
            if held.before.is_empty() && held.after.is_empty() {
                self.hosts.seams.remove(seam);
            }
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Copied
fn ended(end: &str, id: &str) -> Digest {
    seam(None, end, Cursor::decode(end).as_ref(), id)
}

/// docs/spec/runtime/dispatch.yaml, Pinned
fn prior(view: &View, read: &Paged) -> Option<End> {
    match &view.ends {
        Ends::Unpinned => None,
        Ends::Copied(end) => Some(End::new(&read.key, Arc::clone(end), &view.id)),
        Ends::Named(ends) => ends.get(&cursor::digest(&read.key)).cloned(),
    }
}

/// docs/spec/runtime/dispatch.yaml, Pinned
fn kept(view: &View, read: &Paged, answered: Option<&(bool, String)>) -> Option<End> {
    let text = match &view.ends {
        Ends::Unpinned => return None,
        Ends::Copied(_) if !read.pinned => return None,
        Ends::Copied(_) => read.continue_cursor.as_str(),
        Ends::Named(ends) => {
            let prior = ends.get(&cursor::digest(&read.key))?;
            let moved = answered.filter(|(_, end)| read.pinned && **end != *prior.text);
            if moved.is_none() {
                return Some(prior.clone());
            }
            &prior.text
        }
    };
    let text = answered
        .filter(|_| read.pinned)
        .map_or(text, |(_, end)| end);
    Some(End::new(&read.key, Arc::from(text), &view.id))
}

/// docs/spec/runtime/dispatch.yaml, Pinned
fn moved(ends: &Ends, read: &Paged) -> bool {
    let Ends::Named(ends) = ends else {
        return false;
    };
    !read.pinned
        && ends.get(&cursor::digest(&read.key)).is_some_and(|end| {
            !Cursor::decode(&end.text)
                .zip(Cursor::decode(&read.continue_cursor))
                .is_some_and(|(pin, own)| pin.past.is_empty() && same(&pin, &own, ""))
        })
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
                Some(raw) => storage::ColValue::from(Some(storage::json::value(raw.get()).ok()?)),
            });
        }
    }
    Some((sealed, stand))
}
