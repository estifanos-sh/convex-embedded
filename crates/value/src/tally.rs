//! docs/spec/storage/lsm.yaml, Counted

use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u16)]
pub enum Counter {
    PageReads,
    RowsRead,
    RowsWritten,
    Commits,
}

impl Counter {
    pub const COUNT: usize = Self::Commits as usize + 1;
}

static COUNTS: [AtomicU64; Counter::COUNT] = [const { AtomicU64::new(0) }; Counter::COUNT];

pub fn add(counter: Counter, by: u64) {
    if let Some(count) = COUNTS.get(counter as usize) {
        count.fetch_add(by, Ordering::Relaxed);
    }
}

#[must_use]
pub fn take() -> [u64; Counter::COUNT] {
    std::array::from_fn(|at| {
        COUNTS
            .get(at)
            .map_or_default(|count| count.swap(0, Ordering::Relaxed))
    })
}
