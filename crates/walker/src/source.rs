//! Where a walker reads a field's events: the causal graph's entries and each run's operation, by
//! version. `Log` holds them in memory; a device reads them from its store, so only a replay's
//! transient state is resident.

use std::borrow::Cow;

use crate::graph::Lv;
use crate::history::{Entries, History};
use crate::log::{Edit, Run};

pub trait Source<C: Clone> {
    /// The causal graph's entries.
    fn entries(&self) -> &dyn Entries;
    /// The run holding event `version`.
    fn run(&self, version: Lv) -> Cow<'_, Run<C>>;
    /// The rank two concurrent insertions with one left origin and right parent are ordered by:
    /// the event's sequence, after its author's when the log is ranked by author. It is one total
    /// order over the field's events on every replica: an event not yet sequenced ranks after
    /// every sequenced one, and a source may change an event's rank as it learns its place, but
    /// never the order of two events, or the merge depends on the order it learned them in.
    fn rank(&self, version: Lv) -> (u32, Lv);
}

impl<C: Clone> dyn Source<C> + '_ {
    #[must_use]
    pub fn history(&self) -> History<'_> {
        History::new(self.entries())
    }

    /// Each run's piece inside `start..end`: the run, and the offsets it covers.
    pub fn pieces(&self, start: Lv, end: Lv, mut visit: impl FnMut(&Run<C>, u32, u32)) {
        let mut at = start;
        while at < end {
            let run = self.run(at);
            let stop = (run.start + run.edit.len()).min(end);
            visit(&run, at - run.start, stop - run.start);
            at = stop;
        }
    }

    /// The element event `version` inserted, when it is an insertion.
    #[must_use]
    pub fn inserted(&self, version: Lv) -> Option<C> {
        let run = self.run(version);
        match &run.edit {
            Edit::Insert { content, .. } => content.get((version - run.start) as usize).cloned(),
            Edit::Delete { .. } => None,
        }
    }

    /// The element event `version` deleted, when it is a deletion that kept it.
    #[must_use]
    pub fn deleted(&self, version: Lv) -> Option<C> {
        let run = self.run(version);
        match &run.edit {
            Edit::Delete { content, .. } => content.get((version - run.start) as usize).cloned(),
            Edit::Insert { .. } => None,
        }
    }
}
