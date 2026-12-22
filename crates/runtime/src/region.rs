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
    fn refuse(&self) -> *mut c_void {
        self.refused.store(true, Ordering::Relaxed);
        ptr::null_mut()
    }
}

pub(crate) unsafe extern "C" fn malloc(opaque: *mut c_void, size: usize) -> *mut c_void {
    // SAFETY: docs/spec/storage/arenas.md, Regions
    let heap = unsafe { &*opaque.cast::<Heap>() };
    let Ok(layout) = Layout::from_size_align(size.max(1), 16) else {
        return heap.refuse();
    };
    // docs/spec/runtime/engine.yaml, Memory
    if heap
        .held
        .load(Ordering::Relaxed)
        .saturating_add(layout.size())
        > LIMIT
    {
        return heap.refuse();
    }
    let block = heap.region.alloc(layout);
    if block.is_null() {
        return heap.refuse();
    }
    // SAFETY: docs/spec/storage/arenas.md, Regions
    let usable = unsafe { Region::usable(block) };
    heap.held.fetch_add(usable, Ordering::Relaxed);
    #[cfg(feature = "counters")]
    heap.allocated.fetch_add(usable as u64, Ordering::Relaxed);
    block.cast()
}

pub(crate) unsafe extern "C" fn calloc(
    opaque: *mut c_void,
    count: usize,
    size: usize,
) -> *mut c_void {
    let Some(total) = count.checked_mul(size) else {
        // SAFETY: docs/spec/storage/arenas.md, Regions
        return unsafe { &*opaque.cast::<Heap>() }.refuse();
    };
    // SAFETY: docs/spec/storage/arenas.md, Regions
    unsafe {
        let block = malloc(opaque, total);
        if !block.is_null() {
            block.cast::<u8>().write_bytes(0, total);
        }
        block
    }
}

pub(crate) unsafe extern "C" fn free(opaque: *mut c_void, block: *mut c_void) {
    if !block.is_null() {
        // SAFETY: docs/spec/storage/arenas.md, Regions
        let heap = unsafe { &*opaque.cast::<Heap>() };
        // SAFETY: docs/spec/storage/arenas.md, Regions
        unsafe {
            heap.held
                .fetch_sub(Region::usable(block.cast()), Ordering::Relaxed);
            Region::free(block.cast());
        }
    }
}

pub(crate) unsafe extern "C" fn realloc(
    opaque: *mut c_void,
    block: *mut c_void,
    size: usize,
) -> *mut c_void {
    if block.is_null() {
        // SAFETY: docs/spec/storage/arenas.md, Regions
        return unsafe { malloc(opaque, size) };
    }
    if size == 0 {
        // SAFETY: docs/spec/storage/arenas.md, Regions
        unsafe { free(opaque, block) };
        return ptr::null_mut();
    }
    // SAFETY: docs/spec/storage/arenas.md, Regions
    if unsafe { Region::fits(block.cast(), size, 16) } {
        return block;
    }
    // SAFETY: docs/spec/storage/arenas.md, Regions
    unsafe {
        let held = Region::usable(block.cast());
        let moved = malloc(opaque, size);
        if !moved.is_null() {
            ptr::copy_nonoverlapping(block.cast::<u8>(), moved.cast::<u8>(), held.min(size));
            free(opaque, block);
        }
        moved
    }
}

pub(crate) unsafe extern "C" fn usable(block: *const c_void) -> usize {
    if block.is_null() {
        return 0;
    }
    // SAFETY: docs/spec/storage/arenas.md, Regions
    unsafe { Region::usable(block.cast()) }
}
