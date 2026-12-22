//! docs/spec/runtime/dispatch.yaml, Scoped

use std::collections::BTreeMap;

use super::super::Watches;
use super::super::scope::Watch;
use crate::handlers::Ends;
use crate::handlers::cursor::Cursor;
use crate::outbox::Outbox;
use value::Domain;

use super::{Last, Shown, following, withheld};

/// docs/spec/runtime/kernel.yaml, Reopened; docs/spec/queries/watches.yaml, Holds
#[derive(Default)]
pub(crate) struct Answered(BTreeMap<Watch, Last>);

impl Watches {
    /// docs/spec/sync/pages.yaml, Stand
    pub(super) fn bounded(&mut self, seam: &str, moved: Watch) {
        let Some(held) = self.hosts.seams.get(seam) else {
            return;
        };
        let mut behind: Vec<Watch> = held
            .before
            .iter()
            .filter(|(_, withheld)| **withheld)
            .map(|(watch, _)| *watch)
            .collect();
        let mut starts = vec![held];
        for watch in held.before.keys() {
            let Some(view) = self.watched.get(watch).map(|entry| &entry.view) else {
                continue;
            };
            let Ends::Named(ends) = &view.ends else {
                continue;
            };
            for (read, end) in ends.iter() {
                let [at, chained] = following(read, end, &view.id);
                if at != seam {
                    continue;
                }
                starts.extend(
                    self.hosts
                        .seams
                        .get(&chained)
                        .filter(|chained| chained.pinned.as_ref() == Some(end)),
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
        match view.chained() {
            Some(_) => self
                .hosts
                .pinned(view.seam.as_ref())
                .is_some_and(|start| withheld(Cursor::decode(start).as_ref())),
            None => view
                .cursor
                .as_ref()
                .ok()
                .and_then(Option::as_deref)
                .is_some_and(|(_, cursor)| !cursor.past.is_empty()),
        }
    }

    pub(in super::super) fn trail(&mut self, watch: Watch) {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return;
        };
        let (start, half) = (view.seam.clone(), view.half.clone());
        let is_withheld = withheld(view.end.as_deref().map(|(_, end)| end));
        if let Some((seam, _)) = &half {
            let seam = self.hosts.seams.entry(seam.clone()).or_default();
            seam.before.insert(watch, is_withheld);
        }
        if let Some(seam) = start {
            self.hosts
                .seams
                .entry(seam.clone())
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
        let (start, half) = (entry.view.seam.clone(), entry.view.half.clone());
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
        for (chained, (read, _)) in Self::end_provisionals(&ends, &id) {
            if let Some(end) = self.holding(&chained, read) {
                self.repin(&chained, Some(end), outbox);
            }
        }
        if let Some((seam, _)) = &half {
            self.depart(watch, seam);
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
        matches!(shown, Shown::Unloaded)
            && self.online()
            && self
                .watched
                .get(&watch)
                .filter(|entry| {
                    entry
                        .view
                        .described
                        .as_ref()
                        .is_some_and(|described| described.held.is_some())
                })
                .is_some_and(|entry| match entry.view.last {
                    Last::Value { .. } => true,
                    Last::Error { connected, .. } => connected,
                    Last::None | Last::Unloaded => false,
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

    /// docs/spec/sync/auth/partitions.yaml, Clear
    pub(crate) fn cleared(&mut self, outbox: &mut Outbox) -> u64 {
        self.answered = Answered::default();
        for entry in self.watched.values_mut() {
            entry.view.last = Last::None;
        }
        self.reread(None, outbox)
    }

    /// docs/spec/runtime/dispatch.yaml, Served; docs/spec/queries/watches.yaml, Publish
    pub(in super::super) fn publication(
        &mut self,
        watch: Watch,
        at: i64,
        shown: Shown,
    ) -> Option<(i64, Option<binding::CoreAnswer>)> {
        let online = self.online();
        let entry = self.watched.get_mut(&watch)?;
        // docs/spec/queries/watches.yaml, Holds
        if matches!(shown, Shown::Kept) {
            return None;
        }
        if online && entry.view.offline() && matches!(shown, Shown::Unloaded) {
            return None;
        }
        let (last, answer) = match shown {
            Shown::Unloaded | Shown::Kept => (Last::Unloaded, None),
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
