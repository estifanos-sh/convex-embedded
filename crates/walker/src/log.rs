//! A field's log: every event's operation as authored, positional, in the version its parents
//! name, beside the causal graph. Consecutive events of one edit are one run: an insertion's
//! characters at consecutive positions, or deletions at one position (forward) or at falling
//! ones (backspace). A deletion keeps the content it removed, so a version's text can be rendered
//! from a later one.

use crate::graph::{Graph, Lv};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Edit<C> {
    /// `content` inserted at `pos`, one event an element.
    Insert { pos: u32, content: Vec<C> },
    /// `len` elements deleted from `pos`, one event each: forward deletes all at `pos`, backward
    /// ones (backspace) at `pos`, `pos − 1`, …
    Delete {
        pos: u32,
        len: u32,
        forward: bool,
        content: Vec<C>,
    },
}

impl<C> Edit<C> {
    #[must_use]
    pub fn len(&self) -> u32 {
        match self {
            Self::Insert { content, .. } => u32::try_from(content.len()).unwrap_or(u32::MAX),
            Self::Delete { len, .. } => *len,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Run<C> {
    pub(crate) start: Lv,
    pub(crate) edit: Edit<C>,
}

/// Every event's operation and the causal graph over them.
#[derive(Clone, Debug)]
pub struct Log<C> {
    pub(crate) graph: Graph,
    pub(crate) runs: Vec<Run<C>>,
    /// Each run's author, for a log ranked by author before sequence (`Log::by_author`).
    authors: Option<Vec<u32>>,
}

impl<C> Default for Log<C> {
    fn default() -> Self {
        Self {
            graph: Graph::new(),
            runs: Vec::new(),
            authors: None,
        }
    }
}

impl<C: Clone> Log<C> {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub const fn graph(&self) -> &Graph {
        &self.graph
    }

    /// Append `edit` as events standing on `parents`; answers the first event's version.
    pub fn push(&mut self, parents: &[Lv], edit: Edit<C>) -> Lv {
        let start = self.graph.add(edit.len(), parents);
        self.runs.push(Run { start, edit });
        start
    }

    /// Append `edit` by `author`, in a log ranked by author before sequence: how a peer-to-peer
    /// event graph (a trace recorded under Diamond Types) breaks ties, where the sequenced log
    /// breaks them by sequence alone.
    pub fn push_by(&mut self, author: u32, parents: &[Lv], edit: Edit<C>) -> Lv {
        let runs = self.runs.len();
        self.authors
            .get_or_insert_with(|| vec![0; runs])
            .push(author);
        self.push(parents, edit)
    }

    /// The rank two concurrent insertions with one left origin and right parent are ordered by:
    /// the event's sequence, after its author's when the log is ranked by author.
    pub(crate) fn rank(&self, version: Lv) -> (u32, Lv) {
        let author = self.authors.as_ref().map_or(0, |authors| {
            let at = self
                .runs
                .partition_point(|run| run.start + run.edit.len() <= version)
                .min(self.runs.len() - 1);
            authors.get(at).copied().unwrap_or(0)
        });
        (author, version)
    }

    /// The run holding event `version`.
    pub(crate) fn run(&self, version: Lv) -> &Run<C> {
        let at = self
            .runs
            .partition_point(|run| run.start + run.edit.len() <= version)
            .min(self.runs.len() - 1);
        &self.runs[at]
    }

    /// Each run's piece inside `start..end`: the run, and the offsets it covers.
    pub(crate) fn pieces(&self, start: Lv, end: Lv, mut visit: impl FnMut(&Run<C>, u32, u32)) {
        let mut at = start;
        while at < end {
            let run = self.run(at);
            let stop = (run.start + run.edit.len()).min(end);
            visit(run, at - run.start, stop - run.start);
            at = stop;
        }
    }

    /// The element event `version` inserted, when it is an insertion.
    pub(crate) fn inserted(&self, version: Lv) -> Option<&C> {
        let run = self.run(version);
        match &run.edit {
            Edit::Insert { content, .. } => content.get((version - run.start) as usize),
            Edit::Delete { .. } => None,
        }
    }

    /// The element event `version` deleted, when it is a deletion that kept it.
    pub(crate) fn deleted(&self, version: Lv) -> Option<&C> {
        let run = self.run(version);
        match &run.edit {
            Edit::Delete { content, .. } => content.get((version - run.start) as usize),
            Edit::Insert { .. } => None,
        }
    }
}
