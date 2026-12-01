//! QuickJS's allocator hooks over the region its runtime's opaque names
//! (docs/spec/storage/arenas.md, Regions).

use std::alloc::Layout;
use std::ffi::c_void;
use std::ptr;

use value::region::Region;

pub(crate) unsafe extern "C" fn malloc(opaque: *mut c_void, size: usize) -> *mut c_void {
    let Ok(layout) = Layout::from_size_align(size.max(1), 16) else {
        return ptr::null_mut();
    };
    // SAFETY: the runtime's opaque is the engine's region, which outlives the runtime.
    let region = unsafe { &*opaque.cast::<Region>() };
    region.alloc(layout).cast()
}

pub(crate) unsafe extern "C" fn calloc(
    opaque: *mut c_void,
    count: usize,
    size: usize,
) -> *mut c_void {
    let Some(total) = count.checked_mul(size) else {
        return ptr::null_mut();
    };
    // SAFETY: `malloc` answers `total` writable bytes or null.
    unsafe {
        let block = malloc(opaque, total);
        if !block.is_null() {
            block.cast::<u8>().write_bytes(0, total);
        }
        block
    }
}

pub(crate) unsafe extern "C" fn free(_opaque: *mut c_void, block: *mut c_void) {
    if !block.is_null() {
        // SAFETY: QuickJS frees only blocks the region lent it, once.
        unsafe { Region::free(block.cast()) };
    }
}

pub(crate) unsafe extern "C" fn realloc(
    opaque: *mut c_void,
    block: *mut c_void,
    size: usize,
) -> *mut c_void {
    if block.is_null() {
        // SAFETY: a null block is a fresh allocation.
        return unsafe { malloc(opaque, size) };
    }
    if size == 0 {
        // SAFETY: as in `free`.
        unsafe { free(opaque, block) };
        return ptr::null_mut();
    }
    // SAFETY: `block` was lent by the region and is live.
    if unsafe { Region::fits(block.cast(), size, 16) } {
        return block;
    }
    // SAFETY: as above; the new block holds `size` bytes and the old one is freed once copied.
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
    // SAFETY: QuickJS asks only of blocks the region lent it.
    unsafe { Region::usable(block.cast()) }
}
