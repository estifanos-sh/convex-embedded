//! docs/spec/runtime/dispatch.yaml, Run

use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use storage::push::Call;
use storage::{FileMetadata, RunPushed, SealedImage};
use value::{Tag, Value, Writer};

use super::Unready;
use super::registry::Placement;
use super::state::{
    Body, Buffer, Effects, EffectsMark, Entry, Finished, Frame, Keyed, Mode, Mutation, Outcome,
    Replay, Route, State,
};

impl State {
    pub(crate) fn top(&self) -> Option<&Frame> {
        self.frames.last()
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) fn device(&self) -> bool {
        self.frames
            .first()
            .is_some_and(|root| root.placement == Placement::Local)
    }

    /// docs/spec/mutations/nested.yaml, Staged; docs/spec/runtime/meta.yaml, Stale
    pub(crate) fn writing(&self, at: usize) -> bool {
        matches!(self.body, Body::Mutation(_))
            && !self
                .frames
                .iter()
                .take(at + 1)
                .any(|frame| matches!(frame.mode, Mode::Query { stale: Some(_), .. }))
    }

    pub(crate) fn mutation(&self) -> Option<&Mutation> {
        match &self.body {
            Body::Mutation(mutation) => Some(mutation),
            Body::Query { .. } | Body::Action { .. } => None,
        }
    }

    pub(crate) fn mutation_mut(&mut self) -> Option<&mut Mutation> {
        match &mut self.body {
            Body::Mutation(mutation) => Some(mutation),
            Body::Query { .. } | Body::Action { .. } => None,
        }
    }

    pub(crate) fn replay(&self) -> Option<&Replay> {
        match &self.mutation()?.route {
            Route::Pushed(replay) => Some(replay),
            Route::Local | Route::Unpushed => None,
        }
    }

    pub(crate) fn replay_mut(&mut self) -> Option<&mut Replay> {
        match &mut self.mutation_mut()?.route {
            Route::Pushed(replay) => Some(replay),
            Route::Local | Route::Unpushed => None,
        }
    }

    /// docs/spec/mutations/nested.yaml, Framed
    pub(crate) fn frame(&self) -> Vec<Call> {
        self.frames
            .iter()
            .filter_map(|frame| match &frame.mode {
                Mode::Mutation(Entry::Nested {
                    call: Some((call, _)),
                    ..
                }) => Some(call.clone()),
                Mode::Mutation(_) | Mode::Query { .. } => None,
            })
            .collect()
    }

    /// docs/spec/queries/pagination.yaml, Single
    pub(crate) fn spent(&self) -> bool {
        matches!(
            self.top().map(|frame| &frame.mode),
            Some(Mode::Query { paged: true, .. })
        )
    }

    /// docs/spec/queries/pagination.yaml, Single
    pub(crate) fn spend(&mut self) {
        if let Some(Frame {
            mode: Mode::Query { paged, .. },
            ..
        }) = self.frames.last_mut()
        {
            *paged = true;
        }
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn waits(&mut self, unready: Unready) {
        use Unready::Unmapped;
        match (&mut self.needs, unready) {
            (Some(Unmapped(rows)), Unmapped(more)) => rows.extend(more),
            (Some(Unmapped(_)), _) => {}
            (needs, unready) => *needs = Some(unready),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Run
    pub(crate) fn finish(&mut self, finished: Finished) {
        if !matches!(self.outcome, Outcome::Exceeded(_)) {
            self.outcome = Outcome::Finished(finished);
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Carried
    pub(crate) fn exceed(&mut self, message: String) {
        if !matches!(self.outcome, Outcome::Exceeded(_)) {
            self.outcome = Outcome::Exceeded(message);
        }
    }
}

impl Replay {
    /// docs/spec/runtime/dispatch.yaml, Run, Fetched
    pub(crate) fn pushed(
        self,
        deletes: &Keyed<String>,
        sealed: Vec<SealedImage>,
        args: Option<Value>,
    ) -> (String, Box<RunPushed>) {
        let files = self
            .files
            .into_iter()
            .filter(|file| !deletes.contains(&file.storage_id))
            .collect();
        let pushed = RunPushed {
            checkpoints: self.checkpoints,
            files,
            sealed,
            seals: storage::Seals::default(),
            args,
        };
        (self.mutation_id, Box::new(pushed))
    }
}

impl<T> Default for Keyed<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            first: FxHashMap::default(),
            firsts: Vec::new(),
        }
    }
}

impl<T> Keyed<T> {
    pub(crate) fn push(&mut self, id: &str, item: T) {
        if !self.first.contains_key(id) {
            let id: Arc<str> = Arc::from(id);
            self.first.insert(Arc::clone(&id), self.items.len());
            self.firsts.push(id);
        }
        self.items.push(item);
    }

    pub(crate) fn get(&self, id: &str) -> Option<&T> {
        self.items.get(*self.first.get(id)?)
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.first.contains_key(id)
    }

    pub(crate) fn iter(&self) -> std::slice::Iter<'_, T> {
        self.items.iter()
    }

    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    fn truncate(&mut self, len: usize) {
        self.items.truncate(len);
        while let Some(id) = self
            .firsts
            .pop_if(|id| self.first.get(id).is_some_and(|at| *at >= len))
        {
            self.first.remove(&id);
        }
    }

    pub(crate) fn take(&mut self) -> Vec<T> {
        self.first.clear();
        self.firsts.clear();
        std::mem::take(&mut self.items)
    }
}

impl Effects {
    pub(crate) fn mark(&self) -> EffectsMark {
        EffectsMark {
            schedules: self.schedules.len(),
            cancels: self.cancels.len(),
            deletes: self.deletes.len(),
            uploads: self.uploads,
            files: self.files.len(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Run, Fetched
    pub(crate) fn files_kept(&mut self) -> (Vec<(FileMetadata, Vec<u8>)>, Vec<String>) {
        let (files, unstored): (Vec<_>, Vec<_>) = self
            .files
            .take()
            .into_iter()
            .partition(|(file, _)| !self.deletes.contains(&file.storage_id));
        let unstored: FxHashSet<String> = unstored
            .into_iter()
            .map(|(file, _)| file.storage_id)
            .collect();
        let deletes = self
            .deletes
            .take()
            .into_iter()
            .filter(|id| !unstored.contains(id))
            .collect();
        (files, deletes)
    }

    pub(crate) fn rewind(&mut self, mark: EffectsMark) {
        self.schedules.truncate(mark.schedules);
        self.cancels.truncate(mark.cancels);
        self.deletes.truncate(mark.deletes);
        self.uploads = mark.uploads;
        self.files.truncate(mark.files);
    }
}

impl Buffer {
    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn adopt(objects: storage::Objects) -> Self {
        let (bytes, ends) = objects.into_parts();
        Self {
            bytes,
            ends,
            handed: runtime::Handed::default(),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn append(&mut self, rows: Self) {
        if self.is_empty() {
            *self = rows;
            return;
        }
        let base = self.bytes.len();
        self.bytes.extend_from_slice(&rows.bytes);
        self.ends.extend(rows.ends.iter().map(|end| base + end));
        self.handed.stands.extend_from_slice(&rows.handed.stands);
        self.handed.table = rows.handed.table;
        self.handed.roots = rows.handed.roots;
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn rows(&self) -> impl Iterator<Item = &[u8]> {
        self.ends.iter().scan(0, |start, &end| {
            let row = self.bytes.get(std::mem::replace(start, end)..end);
            Some(row.unwrap_or_default())
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn replace(&mut self, bytes: Vec<u8>, ends: Vec<usize>) {
        self.bytes = bytes;
        self.ends = ends;
    }

    pub(crate) fn len(&self) -> usize {
        self.ends.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn row(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
        self.ends.push(self.bytes.len());
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(crate) fn write_rows(&self, out: &mut Writer) {
        out.byte(Tag::ARRAY);
        out.count(self.ends.len());
        out.raw(&self.bytes);
    }

    /// docs/spec/fields/disclosure.yaml, Accessors
    pub(crate) fn handing(&self) -> Option<runtime::Handed> {
        (!self.handed.roots.is_empty()).then(|| self.handed.clone())
    }
}
