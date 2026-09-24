use std::sync::atomic::{AtomicUsize, Ordering};

/// Work a text read spends, so cost gates count work rather than time.
#[derive(Default)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct TextWork {
    /// Scalars a read examined, hidden or shown.
    visits: AtomicUsize,
    /// Mark candidates a read tested against a scalar's source or name.
    predicates: AtomicUsize,
    /// Mark boundaries resolved and page events a read opened or stepped over.
    schedule: AtomicUsize,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Spent {
    pub visits: usize,
    pub predicates: usize,
    pub schedule: usize,
}

impl TextWork {
    pub(super) fn visit(&self, count: usize) {
        self.visits.fetch_add(count, Ordering::Relaxed);
    }

    pub(super) fn predicate(&self, count: usize) {
        self.predicates.fetch_add(count, Ordering::Relaxed);
    }

    pub(super) fn schedule(&self, count: usize) {
        self.schedule.fetch_add(count, Ordering::Relaxed);
    }

    /// The work spent since the last take, clearing it.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn take(&self) -> Spent {
        Spent {
            visits: self.visits.swap(0, Ordering::Relaxed),
            predicates: self.predicates.swap(0, Ordering::Relaxed),
            schedule: self.schedule.swap(0, Ordering::Relaxed),
        }
    }
}
