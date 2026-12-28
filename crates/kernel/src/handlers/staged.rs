//! docs/spec/runtime/dispatch.yaml, Run

use std::sync::Arc;

use binding::Failure;
use runtime::Kind;
use rustc_hash::{FxHashMap, FxHashSet};
use storage::push;
use storage::{FileMetadata, RunPushed, SealedImage};
use value::{Tag, Value, Writer};

use super::registry::Placement;
use super::session::{Fault, invalid};
use super::state::{
    Buffer, Call, Decision, Ended, Entry, Frame, Frames, Keyed, Log, LogMark, Mode, Mutation,
    Replay, Sent, State,
};
use super::{Done, Unready};

impl Frames {
    pub(crate) fn top(&self) -> &Frame {
        self.nested.last().unwrap_or(&self.root)
    }

    pub(crate) fn top_mut(&mut self) -> &mut Frame {
        self.nested.last_mut().unwrap_or(&mut self.root)
    }

    /// docs/spec/mutations/nested.yaml, Serial
    pub(crate) fn at(&self, depth: usize) -> &Frame {
        let under = self.nested.get(..depth.min(self.nested.len()));
        under.and_then(<[Frame]>::last).unwrap_or(&self.root)
    }
}

impl State {
    /// docs/spec/runtime/dispatch.yaml, Reached
    pub(crate) fn device(&self) -> bool {
        self.rules.calls == Placement::Local
    }

    pub(crate) fn mutation(&self) -> Option<&Mutation> {
        self.call.mutation()
    }

    pub(crate) fn mutation_mut(&mut self) -> Option<&mut Mutation> {
        match &mut self.call {
            Call::Mutation(mutation) => Some(mutation),
            Call::Query(_) | Call::Action => None,
        }
    }

    pub(crate) fn replay(&self) -> Option<&Replay> {
        self.mutation()?.replay.as_deref()
    }

    /// docs/spec/mutations/nested.yaml, Framed
    pub(crate) fn framed(&self) -> Vec<push::Call> {
        self.frames
            .nested
            .iter()
            .filter_map(|frame| match &frame.mode {
                Mode::Mutation {
                    entry:
                        Entry::Nested {
                            call: Some((call, _)),
                            ..
                        },
                    ..
                } => Some(call.clone()),
                Mode::Mutation { .. } | Mode::Query { .. } | Mode::Action => None,
            })
            .collect()
    }

    /// docs/spec/queries/pagination.yaml, Single
    pub(crate) fn paginate(&mut self) -> Result<(), Fault> {
        let Mode::Query { paged, .. } = &mut self.frames.top_mut().mode else {
            return Ok(());
        };
        if std::mem::replace(paged, true) {
            return Err(invalid(
                "This query function ran multiple paginated queries. Convex only supports a single paginated query in each query function.",
            ));
        }
        Ok(())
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
    pub(crate) fn end(&mut self, ending: Ended) {
        if !matches!(self.ended, Some(Err(Done::Failed(_)))) {
            self.ended = Some(ending);
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Predicted
    pub(crate) fn foretold(&mut self, failure: &Failure) {
        if self.meter.foretold(&failure.message) {
            self.exceed(&failure.message);
        }
    }

    /// docs/spec/runtime/limits/transactions.yaml, Predicted, Carried
    pub(crate) fn exceed(&mut self, message: &str) {
        self.end(Err(Done::Failed(super::finish::exceeded(message))));
    }
}

impl Call {
    pub(crate) const fn kind(&self) -> Kind {
        match self {
            Self::Query(_) => Kind::Query,
            Self::Mutation(_) => Kind::Mutation,
            Self::Action => Kind::Action,
        }
    }

    pub(crate) fn mutation(&self) -> Option<&Mutation> {
        match self {
            Self::Mutation(mutation) => Some(mutation),
            Self::Query(_) | Self::Action => None,
        }
    }
}

impl Mutation {
    pub(crate) fn new(sent: Sent) -> Self {
        Self {
            sent,
            replay: None,
            standing: Decision::Local,
            members: false,
            removable: FxHashSet::default(),
        }
    }
}

impl Replay {
    /// docs/spec/runtime/dispatch.yaml, Run, Fetched
    pub(crate) fn pushed(
        self,
        log: &mut Log,
        sealed: Vec<SealedImage>,
        args: Option<Value>,
    ) -> (String, Box<RunPushed>) {
        let files = std::mem::take(&mut log.stored)
            .into_iter()
            .filter(|file| !log.deletes.contains(&file.storage_id))
            .collect();
        let pushed = RunPushed {
            checkpoints: std::mem::take(&mut log.checkpoints),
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
            placed: storage::Placed::default(),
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

    /// docs/spec/runtime/dispatch.yaml, Systems
    pub(crate) fn place(&mut self, id: &str, created: i64, item: T) {
        self.placed.push(id, created);
        self.push(id, item);
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    pub(crate) fn at(&self, at: usize, len: usize) -> Option<&T> {
        self.items.get(at).filter(|_| at < len)
    }

    /// docs/spec/runtime/dispatch.yaml, Systems
    pub(crate) fn before(&self, id: &str, len: usize) -> Option<&T> {
        self.at(*self.first.get(id)?, len)
    }

    pub(crate) fn get(&self, id: &str) -> Option<&T> {
        self.items.get(*self.first.get(id)?)
    }

    pub(crate) fn contains(&self, id: &str) -> bool {
        self.first.contains_key(id)
    }

    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    fn truncate(&mut self, len: usize) {
        self.items.truncate(len);
        self.placed.truncate(len);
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
        self.placed.truncate(0);
        std::mem::take(&mut self.items)
    }
}

impl Log {
    pub(crate) fn mark(&self) -> LogMark {
        LogMark {
            schedules: self.schedules.len(),
            cancels: self.cancels.len(),
            deletes: self.deletes.len(),
            uploads: self.uploads,
            files: self.files.len(),
            audienced: self.audienced.len(),
            checkpoints: self.checkpoints.len(),
            stored: self.stored.len(),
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

    /// docs/spec/mutations/nested.yaml, Rollback
    pub(crate) fn rewind(&mut self, mark: LogMark) {
        self.schedules.truncate(mark.schedules);
        self.cancels.truncate(mark.cancels);
        self.deletes.truncate(mark.deletes);
        self.uploads = mark.uploads;
        self.files.truncate(mark.files);
        self.audienced.truncate(mark.audienced);
        self.checkpoints.truncate(mark.checkpoints);
        self.stored.truncate(mark.stored);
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
