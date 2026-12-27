//! docs/spec/storage/outbox.md, Hidden

use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// docs/spec/storage/outbox.md, Hidden
#[derive(Default)]
pub(super) struct Hidden {
    queued: BTreeMap<String, BTreeSet<String>>,
    replied: VecDeque<(Option<i64>, BTreeSet<String>)>,
    stalled: bool,
}

/// docs/spec/storage/outbox.md, Hidden
impl Hidden {
    pub(super) fn any(&self) -> bool {
        !self.queued.is_empty() || !self.replied.is_empty()
    }

    pub(super) fn hides<'r>(&self, mut read: impl Iterator<Item = &'r str>) -> bool {
        let queued = (!self.stalled).then(|| self.queued.values());
        let replied = self.replied.iter().map(|(_, tables)| tables);
        let hidden = queued.into_iter().flatten().chain(replied);
        read.any(|table| hidden.clone().any(|tables| tables.contains(table)))
    }

    pub(super) fn replace(
        &mut self,
        writes: BTreeMap<String, BTreeSet<String>>,
    ) -> BTreeSet<String> {
        let mut before = std::mem::replace(&mut self.queued, writes);
        before.retain(|mutation, _| !self.queued.contains_key(mutation));
        self.stalled = false;
        before.into_values().flatten().collect()
    }

    pub(super) fn replied(
        &mut self,
        mutation: &str,
        (refused, at): (bool, Option<i64>),
    ) -> BTreeSet<String> {
        match self.queued.remove(mutation) {
            Some(tables) if refused => tables,
            Some(tables) => {
                self.replied.push_back((at, tables));
                BTreeSet::new()
            }
            None => BTreeSet::new(),
        }
    }

    pub(super) fn paced(&mut self, (owed, through): (bool, Option<i64>)) -> BTreeSet<String> {
        let mut shown = BTreeSet::new();
        if std::mem::replace(&mut self.stalled, !owed) == owed {
            shown.extend(self.queued.values().flatten().cloned());
        }
        while let Some(through) = through
            && let Some((_, tables)) = self
                .replied
                .pop_front_if(|(at, _)| at.is_none_or(|at| through >= at))
        {
            shown.extend(tables);
        }
        shown
    }
}
