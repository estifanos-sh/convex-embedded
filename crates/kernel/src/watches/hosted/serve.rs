//! Serving a hosted watch's answer, and its refusals.

use super::super::Watches;
use super::super::retained::{Edits, Reading};
use super::super::scope::Watch;
use crate::handlers::Reads;
use crate::outbox::Outbox;
use std::sync::Arc;
use storage::StorageError;
use value::Value;

use super::{
    Cover, Kept, Landed, Lens, Served, Shown, kept, pending, refused, retained, untouched,
};

impl Watches {
    pub(super) fn prune(&mut self, watch: Watch) {
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.edits.forget();
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn unreturned(
        &mut self,
        watch: Watch,
        (key, lens): (&str, &Lens<'_>),
        own: bool,
    ) -> Result<bool, StorageError> {
        let store = Arc::clone(&self.store);
        let online = self.online();
        let spans = (!online).then_some(self.hosts.turns);
        if !self.current(key) {
            return Ok(false);
        }
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(false);
        };
        let view = &mut entry.view;
        if !kept(&store, view, key, spans)? {
            return Ok(false);
        }
        let Some(kept) = view.retained.as_mut().filter(|kept| kept.entry.withheld) else {
            return Ok(false);
        };
        let awake = |page: &str| lens.client.is_some_and(|client| client.awake(page));
        let live: Option<&dyn Fn(&str) -> bool> = online.then_some(&awake);
        kept.withheld = store.result().withheld(&kept.entry.key, live)?;
        if !kept.withheld {
            return Ok(false);
        }
        view.cover = Cover::Uncovered;
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Reading::new(&kept.entry, &store)?),
        };
        if own || reading.moved(&store)? {
            return Err(StorageError::Pending(entry.request.name.clone()));
        }
        Ok(true)
    }

    /// `describe`, reporting a failure once per distinct message and holding the watch's
    /// subscription unformed until the next write.
    pub(super) fn scoping(&mut self, watch: Watch, lens: &Lens<'_>) -> Option<String> {
        let described = self.describe(watch, lens);
        let entry = self.watched.get_mut(&watch)?;
        match described {
            Ok(key) => {
                entry.view.faulted = None;
                key
            }
            Err(error) => {
                let message = binding::Failure::from(error).message;
                if entry.view.faulted.as_ref() != Some(&message) {
                    self.hosts.faults.push(("remote.scope", message.clone()));
                    entry.view.faulted = Some(message);
                }
                None
            }
        }
    }

    /// Hands the host the spans of what the core's own work failed in.
    pub(crate) fn report(&mut self, outbox: &mut Outbox) {
        for (span, error) in std::mem::take(&mut self.hosts.faults) {
            outbox.effect(&binding::CoreEffect::Trace {
                span: span.to_owned(),
                error,
            });
        }
    }

    /// What a run that returned answers: while the deployment is reachable, a watch with a
    /// hosted subscription answers only once the deployment's copy of what it reads has landed,
    /// loading until then, so no app renders or saves against an answer the store holds only
    /// part of; so does any watch whose run met a file whose bytes are pending, even one that
    /// caught the refusal (docs/spec/files/reads.yaml, Pending), and any whose own run, with no
    /// copy of the deployment's to show, caught the refusal of a field the device does not hold
    /// (docs/spec/fields/disclosure.yaml, Manifest) or met a withheld row
    /// (docs/spec/queries/watches.yaml, Named); offline it answers from the store.
    pub(super) fn shown(
        &mut self,
        watch: Watch,
        bytes: Vec<u8>,
        reads: &Reads,
        served: Served,
    ) -> Shown {
        let online = self.online();
        // Whether the run was served under a subscription, read before a page end it pins lets
        // that go to be formed again at the end: a first page is held all the same
        // (docs/spec/queries/watches.yaml, Online).
        let held = self
            .watched
            .get(&watch)
            .and_then(|entry| entry.view.described.as_ref())
            .is_some_and(|described| described.held.is_some());
        self.pin(watch, reads, &served);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Shown::Loading;
        };
        entry.view.healing = false;
        entry.view.cover = match (served.local, entry.view.cover) {
            (true, _) => Cover::Answering,
            (false, Cover::Uncovered) => Cover::Uncovered,
            (false, _) => Cover::Covered,
        };
        if online
            && (reads.waiting
                || (!served.complete && held)
                || ((reads.unreached || reads.unreturned) && served.cache.is_none()))
        {
            return Shown::Loading;
        }
        match served.cache {
            Some(value) => Shown::Value(value.encode()),
            None => Shown::Value(bytes),
        }
    }

    /// What a run that failed answers: while the deployment is reachable, a watch whose
    /// deployment's copy has not `landed` loads, as one that returned does, since the store it
    /// threw against holds only part of what it reads; so does one that read a field the device
    /// holds only as a manifest, which this watch's own page loads. Offline the watch answers why.
    pub(super) fn failed(
        &mut self,
        watch: Watch,
        reads: &Reads,
        answer: binding::CoreAnswer,
        landed: bool,
    ) -> Shown {
        let online = self.online();
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Shown::Loading;
        };
        if entry.view.cover == Cover::Answering {
            entry.view.cover = Cover::Covered;
        }
        entry.view.healing = untouched(reads);
        if online && (!landed || (pending(&answer) && !reads.opened)) {
            return Shown::Loading;
        }
        Shown::Error(answer)
    }

    /// What a run that threw answers by (docs/spec/queries/watches.yaml, Throws): online, the
    /// deployment's copy of what `watch` reads, read back once it landed; else whether its error
    /// answers, or the deployment's refusal. A watch of the device alone, one whose subscription
    /// is not formed, one whose pinned run read the device's own write, one whose run read a
    /// file whose bytes are pending and one whose run read a sealed file's URL
    /// (docs/spec/fields/sealed.yaml, Served) have no copy to wait for.
    pub(super) fn landed(
        &mut self,
        watch: Watch,
        reads: &Reads,
        scoped: bool,
        lens: &Lens<'_>,
    ) -> Result<Result<Landed, binding::CoreAnswer>, StorageError> {
        if !scoped || reads.opened {
            return Ok(Ok(Landed::Run(true)));
        }
        let Some(key) = self.scoping(watch, lens) else {
            return Ok(Ok(Landed::Run(true)));
        };
        let (own, _) = self.own(watch, reads, (Some(&key), lens))?;
        let withheld = self.unreturned(watch, (&key, lens), own)?;
        if own && !reads.unpinned() {
            return Ok(Ok(Landed::Run(true)));
        }
        if let Some(refused) = self.refusal(watch) {
            return Ok(Err(refused));
        }
        let current = self.current(&key);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Ok(Landed::Run(true)));
        };
        if !current || !retained(&self.store, &mut entry.view, &key)? {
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
        let copy = self.copy(watch, reads, &mut kept, None, lens);
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.retained = Some(kept);
        }
        Ok(Ok(copy?.map_or(Landed::Run(false), Landed::Copy)))
    }

    /// Whether the retained result `key` may answer as the deployment's copy: offline the store
    /// is the device's whole truth, and online only a result whose page the client landed since
    /// it held it is the copy the deployment answers now (docs/spec/queries/watches.yaml, Call).
    pub(super) fn current(&self, key: &str) -> bool {
        !self.online() || self.hosts.scope.landed(key)
    }

    /// The deployment's refusal of the subscription `watch` holds, if it refused it.
    pub(super) fn refusal(&self, watch: Watch) -> Option<binding::CoreAnswer> {
        let entry = self.watched.get(&watch)?;
        let held = entry.view.described.as_ref()?.held.as_ref()?;
        let refusal = self.hosts.refusals.get(held.key())?;
        Some(refused(&entry.request.name, refusal))
    }

    /// What a run that returned `bytes` answers before the deployment's reachability decides it.
    pub(super) fn serve(
        &mut self,
        watch: Watch,
        (bytes, value): (&[u8], Option<&Value>),
        reads: &Reads,
        scoped: bool,
        lens: &Lens<'_>,
    ) -> Result<Served, StorageError> {
        // A hosted file the run read has not landed (docs/spec/files/reads.yaml, Pending): online
        // the watch waits for its bytes, as for a page.
        if reads.waiting {
            return Ok(Served::run(false));
        }
        if !scoped {
            return Ok(Served::run(true));
        }
        let covered = self
            .watched
            .get(&watch)
            .is_some_and(|entry| entry.view.cover != Cover::Uncovered);
        if covered && !reads.foreign && !reads.unreached && reads.misses.is_empty() {
            return Ok(Served {
                cache: None,
                complete: true,
                local: true,
                pins: true,
            });
        }
        let key = self.scoping(watch, lens);
        let spans = (!self.online()).then_some(self.hosts.turns);
        let current = key.as_deref().is_some_and(|key| self.current(key));
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Served::run(true));
        };
        let Some(key) = key else {
            return Ok(Served::run(entry.view.described.is_some()));
        };
        let kept = kept(&self.store, &mut entry.view, &key, spans)?;
        if !current || !kept {
            return Ok(Served {
                pins: kept || spans.is_some(),
                ..Served::run(false)
            });
        }
        // docs/spec/fields/sealed.yaml, Served: the deployment's copy names its URL of the
        // envelope, so once that copy landed the run's, naming the opened bytes, answers.
        if reads.opened {
            return Ok(Served {
                cache: None,
                complete: true,
                local: true,
                pins: true,
            });
        }
        let Some(mut kept) = entry.view.retained.take() else {
            return Ok(Served::run(false));
        };
        let mut edits = std::mem::take(&mut entry.view.edits);
        let served = self.answer(watch, (bytes, value), reads, (&mut kept, &mut edits), lens);
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.retained = Some(kept);
            entry.view.edits = edits;
        }
        served
    }

    /// The retained result `kept` read back over the run that returned `bytes`, which the run
    /// decoded to `value` when it did: the value is decoded once a run, and the store asked only of
    /// the rows a write since reached (`edits`, refreshed by [`Self::own`]).
    pub(super) fn answer(
        &mut self,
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
        let store = Arc::clone(&self.store);
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Reading::new(&kept.entry, &store)?),
        };
        let standing = reading.stands(&store, edits, (reads.foreign, &reads.misses), value)?;
        let withheld = kept.withheld;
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
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Served::run(true));
        };
        entry.view.cover = if standing.covered && !short && !withheld {
            Cover::Covered
        } else {
            Cover::Uncovered
        };
        // docs/spec/queries/pagination.yaml, Complete
        let ends = !standing.own && open && reads.pages.iter().any(|read| !read.pinned);
        if !standing.retained && !short && !ends && !reads.unreached && !withheld {
            return Ok(Served::run(true));
        }
        Ok(match self.copy(watch, reads, kept, Some(value), lens)? {
            None if withheld && !self.online() => {
                return Err(StorageError::Pending(kept.entry.key.clone()));
            }
            None => Served::run(false),
            Some(value) => Served {
                cache: Some(value),
                complete: true,
                local: false,
                pins: true,
            },
        })
    }
}
