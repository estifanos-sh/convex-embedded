//! docs/spec/runtime/kernel.yaml, Barred

use std::collections::{BTreeSet, VecDeque};

use crate::calls::{CallId, Origin};

/// docs/spec/runtime/kernel.yaml, Barred
#[derive(Default)]
pub(crate) struct Barriers {
    /// docs/spec/runtime/kernel.yaml, Barred
    queue: VecDeque<(CallId, i64, Origin)>,
    /// docs/spec/runtime/kernel.yaml, Barred
    unanswered: BTreeSet<CallId>,
    /// docs/spec/runtime/kernel.yaml, Barred
    moved: bool,
}

impl Barriers {
    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn push(&mut self, call: CallId, at: i64, origin: Origin) {
        self.unanswered.insert(call);
        self.queue.push_back((call, at, origin));
        self.moved = true;
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn owe(&mut self, call: CallId) {
        self.unanswered.insert(call);
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn first(&self) -> Option<i64> {
        self.queue.front().map(|(_, at, _)| *at)
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn answered(&mut self, calls: &[CallId]) -> bool {
        let mut held = false;
        for call in calls {
            held |= self.unanswered.remove(call);
        }
        while let Some((call, _, _)) = self.queue.front() {
            if self.unanswered.contains(call) {
                break;
            }
            self.queue.pop_front();
        }
        self.moved |= held;
        held
    }

    /// docs/spec/runtime/kernel.yaml, Barred; docs/spec/sync/reset.md, Carried
    pub(crate) fn place(&mut self, placed: impl Iterator<Item = (CallId, i64, Origin)>) {
        let ahead = self.queue.iter();
        let ahead = ahead
            .take_while(|(_, _, origin)| *origin == Origin::Relaunched)
            .count();
        let since = self.queue.split_off(ahead);
        let mut queue = Vec::from(std::mem::take(&mut self.queue));
        queue.extend(placed.filter(|(call, _, _)| self.unanswered.contains(call)));
        queue.sort_by_key(|(_, at, _)| *at);
        self.queue = queue.into();
        self.queue.extend(since);
        self.moved = true;
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) const fn untold(&mut self) {
        self.moved = true;
    }

    /// docs/spec/sync/reset.md, Carried
    pub(crate) fn queued(&self) -> impl Iterator<Item = (CallId, i64, Origin)> + '_ {
        let queued = self.queue.iter().copied();
        queued.filter(|(call, _, _)| self.unanswered.contains(call))
    }

    /// docs/spec/sync/reset.md, Carried
    pub(crate) fn unplace(&mut self) {
        self.queue.clear();
    }

    /// docs/spec/runtime/kernel.yaml, Barred
    pub(crate) fn carry(&mut self, ended: &mut Self) {
        self.queue.append(&mut ended.queue);
        self.unanswered.append(&mut ended.unanswered);
        self.moved = true;
    }

    #[cfg(feature = "counters")]
    pub(crate) fn len(&self) -> usize {
        self.queue.len()
    }
}
