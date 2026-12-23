//! docs/spec/sync/driver.yaml, Follow

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::scope::Key;

/// docs/spec/fields/log.yaml, Unshown
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Obligation {
    /// docs/spec/sync/remote.yaml, Opened
    Entry(Key),
    Page(Arc<str>),
    /// docs/spec/fields/log.yaml, Unshown
    Named(Arc<str>),
}

/// docs/spec/sync/driver.yaml, Follow
#[derive(Default)]
pub(super) struct Ledger {
    newest: u64,
    filed: BTreeMap<Obligation, u64>,
    owed: BTreeSet<u64>,
    /// docs/spec/fields/log.yaml, Unshown
    named: BTreeSet<u64>,
    /// docs/spec/sync/driver.yaml, Follow
    moved: BTreeSet<Arc<str>>,
}

impl Ledger {
    /// docs/spec/sync/driver.yaml, Follow
    pub(super) const fn newest(&self) -> u64 {
        self.newest
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(super) fn answered(&self, through: u64) -> bool {
        self.owed.first().is_none_or(|oldest| *oldest > through)
    }

    /// docs/spec/fields/log.yaml, Unshown
    pub(super) fn heard(&self, through: u64) -> bool {
        self.named.first().is_none_or(|oldest| *oldest > through)
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(super) fn file(&mut self, obligation: Obligation) {
        #[cfg(feature = "counters")]
        crate::OBLIGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let newest = &mut self.newest;
        let open = match obligation {
            Obligation::Entry(_) | Obligation::Page(_) => &mut self.owed,
            Obligation::Named(_) => &mut self.named,
        };
        self.filed.entry(obligation).or_insert_with(|| {
            *newest += 1;
            open.insert(*newest);
            *newest
        });
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(super) fn end(&mut self, obligation: &Obligation) {
        #[cfg(feature = "counters")]
        crate::OBLIGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Some(number) = self.filed.remove(obligation) {
            match obligation {
                Obligation::Entry(_) | Obligation::Page(_) => self.owed.remove(&number),
                Obligation::Named(_) => self.named.remove(&number),
            };
        }
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(super) fn moved(&mut self, page_id: &Arc<str>) {
        self.moved.insert(Arc::clone(page_id));
    }

    pub(super) fn next(&mut self) -> Option<Arc<str>> {
        self.moved.pop_first()
    }
}
