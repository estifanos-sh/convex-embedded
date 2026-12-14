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
pub struct Heap<A = System> {
    inner: A,
    allocated: AtomicU64,
    blocks: AtomicU64,
    live: AtomicU64,
    peak: AtomicU64,
}

impl Heap {
    #[must_use]
    pub const fn new() -> Self {
        Self::over(System)
    }
}

impl<A> Heap<A> {
    /// Counts what `inner` lends.
    #[must_use]
    pub const fn over(inner: A) -> Self {
        Self {
            inner,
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

// SAFETY: every call forwards to `inner` with the caller's arguments unchanged; the counters
// never allocate, since the thread tally is a const-initialized `Cell` of a `Copy` value.
unsafe impl<A: GlobalAlloc> GlobalAlloc for Heap<A> {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        self.grow(layout.size() as u64, 0);
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract for `layout`.
        unsafe { self.inner.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        self.grow(layout.size() as u64, 0);
        // SAFETY: as for `alloc`.
        unsafe { self.inner.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        self.shrink(layout.size() as u64);
        // SAFETY: `ptr` was returned by this allocator, which is `inner`, for `layout`.
        unsafe { self.inner.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        self.grow(new_size as u64, layout.size() as u64);
        // SAFETY: as for `dealloc`, and the caller upholds `realloc`'s contract for `new_size`.
        unsafe { self.inner.realloc(ptr, layout, new_size) }
    }
}

/// Heap work by named phase: a product crate built with its `counters` feature enters a phase
/// around the code it names, and the work done inside it and not inside a phase nested in it is
/// the phase's own.
pub mod phases {
    use std::cell::RefCell;

    use super::THREAD;

    struct Open {
        label: &'static str,
        start: (u64, u64),
        inner: (u64, u64),
    }

    /// One phase's totals: `[entries, allocations, bytes]`.
    pub type Totals = Vec<(&'static str, [u64; 3])>;

    const ROOM: usize = 64;

    thread_local! {
        static OPEN: RefCell<Vec<Open>> = RefCell::new(Vec::with_capacity(ROOM));
        static TOTALS: RefCell<Totals> = RefCell::new(Vec::with_capacity(ROOM));
    }

    fn now() -> (u64, u64) {
        THREAD
            .try_with(|tally| {
                let tally = tally.get();
                (tally.blocks, tally.allocated)
            })
            .unwrap_or_default()
    }

    pub fn enter(label: &'static str) {
        OPEN.with(|open| {
            let mut open = open.borrow_mut();
            open.push(Open {
                label,
                start: (0, 0),
                inner: (0, 0),
            });
            let at = open.len() - 1;
            open[at].start = now();
        });
    }

    pub fn leave() {
        let end = now();
        OPEN.with(|open| {
            let mut open = open.borrow_mut();
            let Some(done) = open.pop() else {
                return;
            };
            let whole = (end.0 - done.start.0, end.1 - done.start.1);
            if let Some(parent) = open.last_mut() {
                parent.inner = (parent.inner.0 + whole.0, parent.inner.1 + whole.1);
            }
            let own = [1, whole.0 - done.inner.0, whole.1 - done.inner.1];
            TOTALS.with(|totals| {
                let mut totals = totals.borrow_mut();
                match totals.iter_mut().find(|(label, _)| *label == done.label) {
                    Some((_, held)) => (0..3).for_each(|at| held[at] += own[at]),
                    None => totals.push((done.label, own)),
                }
            });
        });
    }

    /// The totals since the last `take`, in the order phases were first entered. The totals kept
    /// on hold the room they started with, so no measure after sees their table grow.
    #[must_use]
    pub fn take() -> Totals {
        TOTALS.with(|totals| std::mem::replace(&mut *totals.borrow_mut(), Vec::with_capacity(ROOM)))
    }

    /// Forgets the totals so far.
    pub fn clear() {
        TOTALS.with(|totals| totals.borrow_mut().clear());
    }

    /// The totals so far, kept.
    #[must_use]
    pub fn peek() -> Totals {
        TOTALS.with(|totals| totals.borrow().clone())
    }
}
