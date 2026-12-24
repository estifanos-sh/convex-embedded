//! docs/spec/runtime/dispatch.yaml, Served

use super::super::Watches;
use super::super::retained::{Edits, Readback, Stands, alone};
use super::super::scope::Watch;
use crate::handlers::{Base, Done, Reads, Walked};
use crate::outbox::Outbox;
use storage::StorageError;
use value::Value;

use super::{
    Cover, Kept, Landed, Last, Lens, Newest, Proved, Record, Returned, Rows, Run, Served, Shown,
    Writes, kept, refused, retained, unheld, untouched,
};

impl Watches {
    pub(super) fn prune(&mut self, watch: Watch) {
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry
                .view
                .edits
                .hearing(&mut self.readers.records, watch)
                .forget();
        }
    }

    /// docs/spec/queries/watches.yaml, Upgraded
    fn returned(
        &self,
        id: &str,
        client: &crate::client::Client,
        counted: &mut rustc_hash::FxHashMap<Watch, bool>,
    ) -> bool {
        self.readers.records.returned(id).is_some_and(|watch| {
            *counted.entry(watch).or_insert_with(|| {
                self.watched
                    .get(&watch)
                    .and_then(|entry| entry.view.retained.as_ref())
                    .is_some_and(|kept| {
                        let key = kept.held.key();
                        self.hosts.scope.landed(key) && client.current(key)
                    })
            })
        })
    }

    /// docs/spec/queries/watches.yaml, Unreturned, Upgraded; docs/spec/mutations/revisions.yaml, Own
    pub(super) fn unreturned(
        &mut self,
        step: &storage::Step<'_>,
        (watch, reads): (Watch, &Reads),
        (key, lens): (&str, &Lens<'_>),
        (own, archived): (bool, bool),
    ) -> Result<Rows, StorageError> {
        let online = self.online();
        let spans = (!online).then_some(self.hosts.turns);
        let awake = |page: &str| lens.client.is_some_and(|client| client.awake(page));
        let live: Option<&dyn Fn(&str) -> bool> = (online && !archived).then_some(&awake);
        let mut counted = rustc_hash::FxHashMap::default();
        let read: Vec<(&str, &str)> = if let (Some(_), Some(client)) = (live, lens.client) {
            reads
                .set
                .rows()
                .filter(|(_, id)| !self.returned(id, client, &mut counted))
                .collect()
        } else {
            Vec::new()
        };
        let unreturned = !read.is_empty() && step.result().withheld(&read, live)?;
        let asking = digest(step, reads)?;
        if online
            && let Some(asking) = asking
            && let Some(held) = self
                .watched
                .get(&watch)
                .and_then(|entry| entry.view.scoped())
        {
            self.hosts.asks.push((held.shared(), asking));
        }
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
        let parts = kept.map(|kept| kept.held.withheld()).transpose()?;
        let withheld = match &parts {
            Some(parts) if !parts.is_empty() => unreturned
                || !parts.iter().all(
                    |part| matches!(part, storage::Unreturned::Asked(asked) if Some(*asked) == asking),
                ),
            Some(_) | None => unreturned,
        };
        let copied = kept.is_some();
        if let Some(entry) = self.watched.get_mut(&watch)
            && entry.view.cover == Cover::Sent
        {
            entry.view.cover = Cover::Uncovered;
        }
        // docs/spec/queries/watches.yaml, Rebuilt, Call
        let held = copied
            || own
                && match self.watched.get_mut(&watch) {
                    Some(entry) => self::kept(step, &mut entry.view, key, spans)?,
                    None => false,
                };
        if held && !withheld {
            match self.rebuilt(step, watch, reads)? {
                Rows::Whole => {}
                rows => return Ok(rows),
            }
        }
        if !withheld {
            let record = self.record(step, reads)?;
            if let Some(entry) = self.watched.get_mut(&watch) {
                entry.view.record = record;
            }
        }
        if withheld {
            self.hosts.withheld.insert(watch);
        } else {
            self.hosts.withheld.remove(&watch);
        }
        if !withheld || !copied {
            return Ok(Rows::of(withheld));
        }
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Rows::Withheld);
        };
        let view = &mut entry.view;
        let Some(kept) = view.retained.as_mut() else {
            return Ok(Rows::Withheld);
        };
        view.cover = Cover::Uncovered;
        if !online {
            return Ok(Rows::Withheld);
        }
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept
                .reading
                .insert(Readback::new(&kept.held.decode()?, step)?),
        };
        if own || reading.moved() {
            return Err(StorageError::Unheld(entry.request.name.clone()));
        }
        Ok(Rows::Withheld)
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    fn rebuilt(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        reads: &Reads,
    ) -> Result<Rows, StorageError> {
        let Some(view) = self.watched.get_mut(&watch).map(|entry| &mut entry.view) else {
            return Ok(Rows::Whole);
        };
        let Some(kept) = view.retained.as_mut() else {
            return Ok(Rows::Whole);
        };
        let (Proved::Runs(proved) | Proved::Based(proved)) = &mut kept.proved;
        proved.join(reads.proved.clone());
        if !(step.remote().settled()).unreleased(&reads.walked.tables())?
            || (reads.walked).within(proved, &mut |table, first| alone(step, table, first))?
        {
            return Ok(Rows::Whole);
        }
        if matches!(kept.proved, Proved::Based(_)) {
            return self.stood(step, watch);
        }
        let entry = kept.held.decode()?;
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Readback::new(&entry, step)?),
        };
        let edits = &mut view.edits.hearing(&mut self.readers.records, watch);
        Ok(Rows::Based(Base {
            owned: reading.owned(step, edits, &reads.set.docs, &entry)?,
            read: reads.set.docs.clone(),
        }))
    }

    /// docs/spec/queries/watches.yaml, Stood
    fn stood(&mut self, step: &storage::Step<'_>, watch: Watch) -> Result<Rows, StorageError> {
        let settled = step.remote().settled();
        let Some(view) = self.watched.get_mut(&watch).map(|entry| &mut entry.view) else {
            return Ok(Rows::Withheld);
        };
        if matches!(view.record, Record::Settled) {
            view.record = settled.last()?.map_or(Record::Nothing, Record::Applied);
        }
        let stands = match view.record {
            Record::Nothing | Record::Settled => false,
            Record::Queued(_) => true,
            Record::Applied(at) => settled.holds(at)?,
        };
        if stands && matches!(view.last, Last::Value { .. }) {
            return Ok(Rows::Kept);
        }
        view.record = Record::Nothing;
        view.cover = Cover::Sent;
        self.hosts.withheld.insert(watch);
        Ok(Rows::Withheld)
    }

    /// docs/spec/queries/watches.yaml, Stood
    fn record(&mut self, step: &storage::Step<'_>, reads: &Reads) -> Result<Record, StorageError> {
        let settled = step.remote().settled();
        let mut tables: Vec<&str> = super::super::readers::tables(&reads.set).collect();
        tables.sort_unstable();
        tables.dedup();
        let mut queued = None;
        for &table in &tables {
            if !settled.pending(table)? {
                self.hosts.newest.remove(table);
                continue;
            }
            let newest = match self.hosts.newest.get(table) {
                Some(Newest::At(newest)) => Some(*newest),
                Some(Newest::Last) => Some(settled.high()?),
                None => settled.queued(table)?,
            };
            if let Some(newest) = newest {
                (self.hosts.newest).insert(table.to_owned(), Newest::At(newest));
            }
            queued = queued.max(newest);
        }
        if let Some(queued) = queued {
            return Ok(Record::Queued(queued));
        }
        Ok((settled.newest(&tables)?).map_or(Record::Nothing, Record::Applied))
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) fn based(&mut self, watch: Watch, walked: Walked) {
        #[cfg(feature = "counters")]
        {
            self.based += 1;
        }
        if let Some(kept) =
            (self.watched.get_mut(&watch)).and_then(|entry| entry.view.retained.as_mut())
        {
            let (Proved::Runs(proved) | Proved::Based(proved)) = &mut kept.proved;
            proved.join(walked);
            kept.proved = Proved::Based(std::mem::take(proved));
        }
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

    /// docs/spec/sync/pages.yaml, Unreturned
    pub(crate) fn asks(
        &mut self,
    ) -> Vec<(std::sync::Arc<remote::RemoteSubscription>, value::Digest)> {
        std::mem::take(&mut self.hosts.asks)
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
        returned: Returned,
        reads: &Reads,
        served: Served,
        outbox: &mut Outbox,
    ) -> Shown {
        let online = self.online();
        // docs/spec/queries/watches.yaml, Holds
        let served = match served {
            Served::Run(served) => served,
            Served::Kept => return Shown::Kept,
            Served::Based(rows) => {
                let Returned { bytes, value } = returned;
                return Shown::Based(rows, Box::new((Done::Returned(bytes), value)));
            }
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
        entry.view.cover = match (served.writes, entry.view.cover) {
            (Writes::Shown, _) => Cover::Answered,
            (Writes::Unread | Writes::Owed, Cover::Uncovered | Cover::Sent) => Cover::Uncovered,
            (Writes::Unread | Writes::Owed, _) => Cover::Covered,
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
            None => Shown::Value(paired(reads, returned)),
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
        // docs/spec/fields/sealed.yaml, Served
        let escaped = matches!(
            &answer,
            binding::CoreAnswer::Threw { failure } if reads.escaped(failure)
        );
        if online && (!landed || (scoped && unheld(&answer) && !escaped)) {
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
        if !scoped {
            return Ok(Ok(Landed::Run(true)));
        }
        let Some(key) = self.scoping(step, watch, lens) else {
            return Ok(Ok(Landed::Run(true)));
        };
        let (own, archived) = self.own(step, watch, reads, (Some(&key), lens))?;
        let withheld = match self.unreturned(step, (watch, reads), (&key, lens), (own, archived))? {
            Rows::Based(rows) => return Ok(Ok(Landed::Based(rows))),
            Rows::Kept => return Ok(Ok(Landed::Kept)),
            Rows::Whole if reads.refusals.is_empty() => false,
            Rows::Whole => {
                if let Some(entry) = self.watched.get_mut(&watch) {
                    entry.view.record = Record::Nothing;
                }
                self.hosts.withheld.insert(watch);
                true
            }
            Rows::Withheld => true,
        };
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
        let copy = match kept.held.decode() {
            Ok(result) => self.copy(step, watch, reads, (&mut kept, &result), None, lens),
            Err(error) => Err(error),
        };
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
        returned: &mut Returned,
        reads: &Reads,
        (scoped, own): (bool, bool),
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
            .is_some_and(|entry| entry.view.cover == Cover::Covered);
        if covered
            && !own
            && !hidden
            && !reads.foreign
            && !reads.unreached
            && reads.misses.is_empty()
        {
            return Ok(Served::Run(Run::LOCAL));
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
        // docs/spec/queries/watches.yaml, `OwnWrites`
        if own && (!current || !kept) {
            return Ok(Served::Run(Run::LOCAL));
        }
        if !current || !kept || hidden {
            // docs/spec/runtime/dispatch.yaml, Pinned
            return Ok(Served::Run(Run {
                pins: spans.is_some(),
                ..Run::new(false)
            }));
        }
        let Some(mut kept) = entry.view.retained.take() else {
            return Ok(Served::run(false));
        };
        let mut edits = std::mem::take(&mut entry.view.edits);
        let served = self.answer(
            step,
            watch,
            returned,
            reads,
            (&mut kept, &mut edits, own),
            lens,
        );
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.retained = Some(kept);
            entry.view.edits = edits;
        } else {
            // docs/spec/runtime/dispatch.yaml, Readers
            for number in edits.heard() {
                self.readers.records.unhear(number, watch);
            }
        }
        served
    }

    /// docs/spec/runtime/dispatch.yaml, Served, Readback
    pub(super) fn answer(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        returned: &mut Returned,
        reads: &Reads,
        (kept, edits, own): (&mut Kept, &mut Edits, bool),
        lens: &Lens<'_>,
    ) -> Result<Served, StorageError> {
        let (reading, decoded) = if let Some(reading) = kept.reading.take() {
            (reading, None)
        } else {
            let result = kept.held.decode()?;
            (Readback::new(&result, step)?, Some(result))
        };
        let reading = kept.reading.insert(reading);
        let standing = reading.stands(
            step,
            &mut edits.hearing(&mut self.readers.records, watch),
            (reads.foreign, &reads.misses),
            &returned.bytes,
        )?;
        let withheld = self.hosts.withheld.contains(&watch);
        // docs/spec/queries/pagination.yaml, Short
        let open = reading.open();
        let short = !standing.own
            && reads.pages.iter().any(|read| !read.pinned && read.is_done)
            && open
            && (standing.covered || unpaged(&returned.bytes));
        // docs/spec/sync/pages.yaml, Stand
        let unplaced = reads
            .pages
            .iter()
            .any(|read| !read.is_done && read.window.is_none());
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Served::run(true));
        };
        let sent = entry.view.cover == Cover::Sent;
        // docs/spec/runtime/dispatch.yaml, Readback
        entry.view.cover = if sent {
            Cover::Sent
        } else if standing.covered
            && standing.stands == Stands::Run
            && !short
            && !withheld
            && !unplaced
        {
            Cover::Covered
        } else {
            Cover::Uncovered
        };
        // docs/spec/queries/pagination.yaml, Complete
        let ends = open && reads.unpinned();
        // docs/spec/queries/watches.yaml, `OwnWrites`, Holds
        let held = match standing.stands {
            Stands::Run if own => return Ok(Served::Run(Run::LOCAL)),
            Stands::Run if !short && !ends && !reads.unreached && !withheld && !unplaced => {
                return Ok(Served::run(true));
            }
            Stands::Run | Stands::Copy => own,
            Stands::Held => !ends || withheld,
        };
        let answered = self
            .watched
            .get(&watch)
            .is_some_and(|entry| matches!(entry.view.last, Last::Value { .. }));
        // docs/spec/queries/watches.yaml, Unreturned
        let reopened = sent || withheld && !answered && !self.online();
        let copy = if held && !reopened {
            None
        } else {
            let result = match decoded {
                Some(result) => result,
                None => kept.held.decode()?,
            };
            self.copy(
                step,
                watch,
                reads,
                (kept, &result),
                Some(returned.value()?),
                lens,
            )?
        };
        Ok(match copy {
            // docs/spec/queries/watches.yaml, Holds
            None if held && answered => Served::Kept,
            None if withheld && !self.online() => {
                return Err(StorageError::Unheld(kept.held.key().to_owned()));
            }
            // docs/spec/queries/watches.yaml, Holds
            None if !self.online() && answered => Served::Kept,
            None => Served::run(false),
            Some(cache) => Served::Run(Run {
                cache: Some(cache),
                complete: true,
                writes: Writes::Unread,
                pins: true,
            }),
        })
    }
}

/// docs/spec/queries/pagination.yaml, Short
fn unpaged(answer: &[u8]) -> bool {
    let empty = Value::Array(Vec::new()).encode();
    value::Entries::new(answer).is_ok_and(|mut fields| {
        fields.any(|(name, page)| name == "page" && page == empty.as_slice())
    })
}

/// docs/spec/queries/pagination.yaml, Split
fn paired(reads: &Reads, returned: Returned) -> Vec<u8> {
    let [read] = reads.pages.as_slice() else {
        return returned.bytes;
    };
    let Ok(fields) = value::Entries::new(&returned.bytes) else {
        return returned.bytes;
    };
    let text = |text: &Option<String>| text.clone().map_or(Value::Null, Value::String).encode();
    let continued = Value::String(read.continue_cursor.clone()).encode();
    let pair = [
        ("pageStatus", text(&read.split.status)),
        ("splitCursor", text(&read.split.cursor)),
    ];
    let null = Value::Null.encode();
    let mut answered = [None, None];
    let mut resumed = false;
    for (name, bytes) in fields {
        if name == "continueCursor" {
            resumed = bytes == continued.as_slice();
        }
        for ((field, _), slot) in pair.iter().zip(answered.iter_mut()) {
            if name == *field {
                *slot = Some(bytes);
            }
        }
    }
    let mut moved: Vec<(&str, Option<&[u8]>)> = pair
        .iter()
        .zip(answered)
        .filter(|((_, value), answered)| answered.unwrap_or(&null) != value.as_slice())
        .map(|((field, value), _)| (*field, Some(value.as_slice())))
        .collect();
    if !resumed || moved.is_empty() {
        return returned.bytes;
    }
    value::Entries::patched(&returned.bytes, &mut moved).unwrap_or(returned.bytes)
}

/// docs/spec/queries/watches.yaml, Unreturned; docs/spec/sync/pages.yaml, Unreturned
fn digest(step: &storage::Step<'_>, reads: &Reads) -> Result<Option<value::Digest>, StorageError> {
    let read: Vec<(&str, &str)> = reads
        .set
        .rows()
        .filter(|(_, id)| {
            reads
                .returned
                .as_ref()
                .is_none_or(|returned| !returned.contains(*id))
        })
        .collect();
    step.result().unreturned(&read)
}
