//! docs/spec/runtime/dispatch.yaml, Scoped

use std::collections::BTreeMap;

use super::super::Watches;
use super::super::scope::Watch;
use crate::handlers::Ends;
use crate::handlers::cursor::Cursor;
use crate::outbox::Outbox;
use value::{Digest, Domain};

use super::{Last, Shown, Stand, Start, withheld};

/// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/queries/watches.yaml, Holds
#[derive(Default)]
pub(crate) struct Answered(BTreeMap<Watch, Last>);

impl Watches {
    /// docs/spec/sync/pages.yaml, Stand
    pub(super) fn bounded(&mut self, seam: &Digest, moved: Watch) {
        let Some(held) = self.hosts.seams.get(seam) else {
            return;
        };
        let mut behind: Vec<Watch> = held
            .before
            .iter()
            .filter(|before| before.withheld)
            .map(|before| before.watch)
            .collect();
        let mut starts = vec![held];
        for before in &held.before {
            let Some(view) = self.watched.get(&before.watch).map(|entry| &entry.view) else {
                continue;
            };
            let Ends::Named(ends) = &view.ends else {
                continue;
            };
            for end in ends.iter().filter(|end| end.seam == *seam) {
                starts.extend(
                    self.hosts
                        .seams
                        .get(&end.provisional)
                        .filter(|chained| chained.pinned.as_ref() == Some(&end.text)),
                );
            }
        }
        behind.extend(
            starts
                .iter()
                .flat_map(|start| &start.after)
                .filter(|after| **after != moved && self.stands(**after)),
        );
        for behind in behind {
            #[cfg(feature = "counters")]
            {
                self.hosts.bounded += 1;
            }
            #[cfg(feature = "counters")]
            self.because(behind, super::super::Queued::Bounded);
            self.again(behind);
        }
    }

    pub(super) fn stands(&self, watch: Watch) -> bool {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return false;
        };
        match &view.start {
            Start::Page {
                seam,
                stand: Stand::Chained,
            } => self
                .hosts
                .pinned(seam)
                .is_some_and(|start| withheld(Cursor::decode(start).as_ref())),
            Start::Page {
                stand: Stand::Past, ..
            } => true,
            Start::Unpaged | Start::Several | Start::Page { .. } => false,
        }
    }

    pub(in super::super) fn trail(&mut self, watch: Watch) {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return;
        };
        let start = view.start.seam().copied();
        let half = view.half.as_ref().map(|half| (half.seam, half.withheld));
        if let Some((seam, is_withheld)) = half {
            let seam = self.hosts.seams.entry(seam).or_default();
            seam.precede(watch, is_withheld);
        }
        if let Some(seam) = start {
            self.hosts
                .seams
                .entry(seam)
                .or_default()
                .after
                .insert(watch);
            if half.is_some() {
                self.bounded(&seam, watch);
            }
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(in super::super) fn retire(&mut self, watch: Watch, outbox: &mut Outbox) {
        self.hosts.withheld.remove(&watch);
        let Some(entry) = self.watched.get(&watch) else {
            return;
        };
        let (ends, id) = (entry.view.ends.clone(), entry.view.id.clone());
        let half = entry.view.half.as_ref().map(|half| half.seam);
        let start = entry.view.start.seam().copied();
        let key = entry
            .view
            .described
            .as_ref()
            .and_then(|described| described.held.as_ref())
            .map(|held| held.key().to_owned());
        let filed: Vec<(String, String)> = entry.view.filed.iter().cloned().collect();
        for seam in Self::end_seams(&ends, &id).keys() {
            self.depart(watch, seam);
        }
        for end in Self::end_provisionals(&ends).values() {
            if let Some(held) = self.holding(end) {
                self.repin(&end.provisional, Some(held), outbox);
            }
        }
        if let Some(seam) = half {
            self.depart(watch, &seam);
        }
        if let Some(seam) = start {
            if let Some(held) = self.hosts.seams.get_mut(&seam) {
                held.after.remove(&watch);
            }
            if half.is_some() || !ends.is_empty() {
                self.bounded(&seam, watch);
            }
            self.depart(watch, &seam);
        }
        self.enroll(watch, false, outbox);
        for (table, id) in filed {
            let Some(moving) = self.hosts.moving.get_mut(&table) else {
                continue;
            };
            if let Some(watches) = moving.rows.get_mut(&id) {
                watches.remove(&watch);
                if watches.is_empty() {
                    moving.rows.remove(&id);
                }
            }
            if let Some(count) = moving.watches.get_mut(&watch) {
                *count -= 1;
                if *count == 0 {
                    moving.watches.remove(&watch);
                }
            }
            if moving.rows.is_empty() {
                self.hosts.moving.remove(&table);
            }
        }
        // docs/spec/sync/pages.yaml, Closed
        if let Some(key) = key
            && self.hosts.scope.holders(&key).next().is_none()
        {
            self.hosts.refusals.remove(&key);
        }
    }

    /// docs/spec/queries/watches.yaml, Holds
    pub(in super::super) fn holds(&self, watch: Watch, shown: &Shown) -> bool {
        self.loads(watch, shown)
            && self
                .watched
                .get(&watch)
                .is_some_and(|entry| entry.view.last.stands())
    }

    /// docs/spec/mutations/settlement.yaml, Answered; docs/spec/storage/outbox.md, Hidden
    pub(in super::super) fn owes(
        &self,
        watch: Watch,
        shown: &Shown,
        (holds, first): (bool, bool),
    ) -> bool {
        matches!(shown, Shown::Owed)
            || (holds || first && self.loads(watch, shown))
                && self
                    .watched
                    .get(&watch)
                    .is_some_and(|entry| !self.hides(&entry.reads))
    }

    /// docs/spec/queries/watches.yaml, Holds
    fn loads(&self, watch: Watch, shown: &Shown) -> bool {
        matches!(shown, Shown::Unloaded)
            && self.online()
            && self.watched.get(&watch).is_some_and(|entry| {
                entry
                    .view
                    .described
                    .as_ref()
                    .is_some_and(|described| described.held.is_some())
            })
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/queries/watches.yaml, Holds
    pub(in super::super) fn answered(&self) -> Answered {
        Answered(
            self.watched
                .iter()
                .map(|(watch, entry)| (*watch, entry.view.last))
                .collect(),
        )
    }

    /// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/queries/watches.yaml, Holds
    pub(in super::super) fn reopened(&mut self, watch: Watch) {
        let Some(last) = self.answered.0.remove(&watch) else {
            return;
        };
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.last = last;
        }
    }

    /// docs/spec/sync/sealer.yaml, Withheld
    pub(crate) fn unshown(&mut self, watch: Watch) {
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.last = Last::None;
        }
        self.again(watch);
    }

    /// docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn cleared(&mut self, outbox: &mut Outbox) -> u64 {
        self.answered = Answered::default();
        for entry in self.watched.values_mut() {
            entry.view.last = Last::None;
        }
        self.switched(outbox)
    }

    /// docs/spec/queries/watches.yaml, Stood; docs/spec/sync/auth/partitions.yaml, Partition
    pub(crate) fn switched(&mut self, outbox: &mut Outbox) -> u64 {
        self.hosts.newest.clear();
        for entry in self.watched.values_mut() {
            entry.view.record = super::Record::Nothing;
        }
        self.reread(None, outbox)
    }

    /// docs/spec/runtime/dispatch.yaml, Served; docs/spec/queries/watches.yaml, Publish
    pub(in super::super) fn publication(
        &mut self,
        watch: Watch,
        at: i64,
        (shown, ran): (Shown, bool),
    ) -> Option<(i64, Option<binding::CoreAnswer>)> {
        let online = self.online();
        let entry = self.watched.get_mut(&watch)?;
        // docs/spec/queries/watches.yaml, Holds
        if matches!(shown, Shown::Kept) {
            return None;
        }
        // docs/spec/queries/watches.yaml, Reconnected
        if ran && online && entry.view.offline() && matches!(shown, Shown::Unloaded) {
            return None;
        }
        let (last, answer) = match shown {
            Shown::Unloaded | Shown::Kept | Shown::Owed | Shown::Based(..) => {
                (Last::Unloaded, None)
            }
            Shown::Value(bytes) => (
                Last::Value {
                    digest: Domain::VALUE.hash(&bytes),
                    connected: online,
                },
                Some(binding::CoreAnswer::Returned { value: bytes }),
            ),
            Shown::Error(answer) => {
                let mut encoded = binding::Writer::default();
                answer.encode(&mut encoded);
                (
                    Last::Error {
                        digest: Domain::VALUE.hash(&encoded.finish()),
                        connected: online,
                    },
                    Some(answer),
                )
            }
        };
        let same = match (entry.view.last, last) {
            (Last::Value { digest: was, .. }, Last::Value { digest: now, .. })
            | (Last::Error { digest: was, .. }, Last::Error { digest: now, .. }) => was == now,
            (was, now) => was == now,
        };
        entry.view.last = last;
        (!same).then_some((at, answer))
    }
}
