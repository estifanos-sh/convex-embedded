//! docs/spec/storage/arenas.md, Regions

use std::alloc::Layout;
use std::ffi::c_void;
use std::ptr;

use value::region::Region;

pub(crate) unsafe extern "C" fn malloc(opaque: *mut c_void, size: usize) -> *mut c_void {
    let Ok(layout) = Layout::from_size_align(size.max(1), 16) else {
        return ptr::null_mut();
    };
    // SAFETY: docs/spec/storage/arenas.md, Regions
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
    // SAFETY: docs/spec/storage/arenas.md, Regions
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
        // SAFETY: docs/spec/storage/arenas.md, Regions
        unsafe { Region::free(block.cast()) };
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
