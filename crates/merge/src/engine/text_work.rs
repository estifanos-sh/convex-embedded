use std::sync::atomic::{AtomicUsize, Ordering};

/// Work a text read spends, so cost gates count work rather than time.
#[derive(Default)]
pub(super) struct TextWork {
    /// Scalars a read examined, hidden or shown.
    visits: AtomicUsize,
    /// Mark candidates a read tested against a scalar's source or name.
    predicates: AtomicUsize,
    /// Mark boundaries resolved and page events a read opened or stepped over.
    schedule: AtomicUsize,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Spent {
    pub(super) visits: usize,
    pub(super) predicates: usize,
    pub(super) schedule: usize,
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
    pub(super) fn take(&self) -> Spent {
        Spent {
            visits: self.visits.swap(0, Ordering::Relaxed),
            predicates: self.predicates.swap(0, Ordering::Relaxed),
            schedule: self.schedule.swap(0, Ordering::Relaxed),
        }
    }
}
