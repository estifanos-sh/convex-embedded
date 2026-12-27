//! docs/spec/storage/arenas.md, Regions

use std::alloc::Layout;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use value::region::Region;

/// docs/spec/runtime/engine.yaml, Memory
const LIMIT: usize = (1 << 26) + (1 << 25);

/// docs/spec/runtime/engine.yaml, Memory
pub(crate) const MESSAGE: &str =
    "JavaScript execution ran out of memory (maximum memory usage: 64 MB)";

/// docs/spec/runtime/engine.yaml, Memory; docs/spec/storage/arenas.md, Regions
pub(crate) struct Heap {
    pub(crate) region: Region,
    held: AtomicUsize,
    refused: AtomicBool,
    /// docs/spec/runtime/engine.yaml, Memory
    #[cfg(feature = "counters")]
    pub(crate) allocated: std::sync::atomic::AtomicU64,
}

impl Heap {
    pub(crate) const fn new() -> Self {
        Self {
            region: Region::new(),
            held: AtomicUsize::new(0),
            refused: AtomicBool::new(false),
            #[cfg(feature = "counters")]
            allocated: std::sync::atomic::AtomicU64::new(0),
        }
    }

    /// docs/spec/runtime/engine.yaml, Memory
    pub(crate) fn refused(&self) -> bool {
        self.refused.swap(false, Ordering::Relaxed)
    }

    /// docs/spec/runtime/engine.yaml, Memory
    pub(crate) fn refuse(&self) -> *mut c_void {
        self.refused.store(true, Ordering::Relaxed);
        ptr::null_mut()
    }

    /// docs/spec/runtime/engine.yaml, Memory
    pub(crate) fn admit(&self, size: usize) -> Option<Layout> {
        let layout = Layout::from_size_align(size.max(1), 16).ok()?;
        (self
            .held
            .load(Ordering::Relaxed)
            .saturating_add(layout.size())
            <= LIMIT)
            .then_some(layout)
    }

    /// docs/spec/runtime/engine.yaml, Memory
    pub(crate) fn taken(&self, bytes: usize) {
        self.held.fetch_add(bytes, Ordering::Relaxed);
        #[cfg(feature = "counters")]
        self.allocated.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    /// docs/spec/runtime/engine.yaml, Memory
    pub(crate) fn given(&self, bytes: usize) {
        self.held.fetch_sub(bytes, Ordering::Relaxed);
    }
}
