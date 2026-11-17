//! The one counting allocator: what a measured build allocates, holds and peaks at. It is linked
//! into the `heap` builds of the Node addon and the browser module and into the bench, none of
//! which is packed; memory is reported, never gated.
//!
//! Architecture: `docs/content/architecture/crates/heap-and-bench.md`.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicU64, Ordering};

/// Heap counters. As a reading they are totals since the thread or process began; as a
/// measurement they are what one scope did: `live` its net change, negative when it freed more
/// than it allocated, and `peak` its high-water above the live bytes it started with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Bytes requested by `alloc` and `realloc`, each `realloc` counting its new size.
    pub allocated: u64,
    /// `alloc` and `realloc` calls.
    pub blocks: u64,
    pub live: i64,
    pub peak: u64,
}

#[derive(Clone, Copy)]
struct Tally {
    allocated: u64,
    blocks: u64,
    live: u64,
    peak: u64,
}

thread_local! {
    static THREAD: Cell<Tally> = const {
        Cell::new(Tally { allocated: 0, blocks: 0, live: 0, peak: 0 })
    };
}

/// The one counting allocator: install it with
/// `#[global_allocator] static HEAP: Heap = Heap::new();` and read it through `measure`.
///
/// Counters are kept per thread, so tests running in parallel never see each other's work, and
/// once for the whole process. Live bytes wrap rather than underflow, because a block freed on
/// another thread than the one that allocated it lowers only the freeing thread's count. A
/// `realloc` is counted as its new block allocated before its old one is freed, which is the
/// high-water a moving reallocation reaches.
pub struct Heap {
    allocated: AtomicU64,
    blocks: AtomicU64,
    live: AtomicU64,
    peak: AtomicU64,
}

impl Heap {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            allocated: AtomicU64::new(0),
            blocks: AtomicU64::new(0),
            live: AtomicU64::new(0),
            peak: AtomicU64::new(0),
        }
    }

    /// This thread's counters.
    #[must_use]
    pub fn thread(&self) -> Usage {
        THREAD.with(|tally| tally.get().usage())
    }

    /// Every thread's counters together.
    #[must_use]
    pub fn process(&self) -> Usage {
        Tally {
            allocated: self.allocated.load(Ordering::Relaxed),
            blocks: self.blocks.load(Ordering::Relaxed),
            live: self.live.load(Ordering::Relaxed),
            peak: self.peak.load(Ordering::Relaxed),
        }
        .usage()
    }

    /// Lowers every thread's process peak to the bytes live now, so the next `process` reading's
    /// peak is the high-water since this call.
    pub fn peak_reset(&self) {
        self.peak
            .store(self.live.load(Ordering::Relaxed), Ordering::Relaxed);
    }

    /// Lowers this thread's peak to the bytes it holds live now, so the next `thread` reading's
    /// peak is the high-water since this call.
    pub fn thread_peak_reset(&self) {
        THREAD.with(|tally| {
            let now = tally.get();
            tally.set(Tally {
                peak: now.live,
                ..now
            });
        });
    }

    /// What `run` did to this thread's heap, and its result. Measurements nest: an enclosing one
    /// still sees the peak an inner one reached.
    pub fn measure<R>(&self, run: impl FnOnce() -> R) -> (Usage, R) {
        let start = THREAD.with(|tally| {
            let before = tally.get();
            tally.set(Tally {
                peak: before.live,
                ..before
            });
            before
        });
        let result = run();
        let end = THREAD.with(|tally| {
            let after = tally.get();
            tally.set(Tally {
                peak: signed_max(start.peak, after.peak),
                ..after
            });
            after
        });
        let usage = Usage {
            allocated: end.allocated - start.allocated,
            blocks: end.blocks - start.blocks,
            live: end.live.wrapping_sub(start.live).cast_signed(),
            peak: end
                .peak
                .wrapping_sub(start.live)
                .cast_signed()
                .max(0)
                .cast_unsigned(),
        };
        (usage, result)
    }

    fn grow(&self, size: u64, freed: u64) {
        THREAD
            .try_with(|tally| {
                let mut next = tally.get();
                next.allocated += size;
                next.blocks += 1;
                next.peak = signed_max(next.peak, next.live.wrapping_add(size));
                next.live = next.live.wrapping_add(size).wrapping_sub(freed);
                tally.set(next);
            })
            .unwrap_or_default();
        self.allocated.fetch_add(size, Ordering::Relaxed);
        self.blocks.fetch_add(1, Ordering::Relaxed);
        let live = self
            .live
            .fetch_add(size, Ordering::Relaxed)
            .wrapping_add(size);
        self.peak.fetch_max(live, Ordering::Relaxed);
        self.live.fetch_sub(freed, Ordering::Relaxed);
    }

    fn shrink(&self, size: u64) {
        THREAD
            .try_with(|tally| {
                let mut next = tally.get();
                next.live = next.live.wrapping_sub(size);
                tally.set(next);
            })
            .unwrap_or_default();
        self.live.fetch_sub(size, Ordering::Relaxed);
    }
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

impl Tally {
    fn usage(self) -> Usage {
        Usage {
            allocated: self.allocated,
            blocks: self.blocks,
            live: self.live.cast_signed(),
            peak: self.peak,
        }
    }
}

fn signed_max(left: u64, right: u64) -> u64 {
    left.cast_signed().max(right.cast_signed()).cast_unsigned()
}

// SAFETY: every call forwards to `System` with the caller's arguments unchanged; the counters
// never allocate, since the thread tally is a const-initialized `Cell` of a `Copy` value.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.grow(layout.size() as u64, 0);
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract for `layout`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        self.grow(layout.size() as u64, 0);
        // SAFETY: as for `alloc`.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.shrink(layout.size() as u64);
        // SAFETY: `ptr` was returned by this allocator, which is `System`, for `layout`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        self.grow(new_size as u64, layout.size() as u64);
        // SAFETY: as for `dealloc`, and the caller upholds `realloc`'s contract for `new_size`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}
