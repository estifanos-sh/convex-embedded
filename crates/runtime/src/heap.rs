//! QuickJS's allocations through Rust's global allocator, for a measured build: the counting
//! allocator (`crates/heap`) then counts the engine's blocks with the rest of the process's. Each
//! block carries its size in a header, which `free` and `realloc` need and QuickJS never passes;
//! every block is aligned to the header, so the size is read and written aligned.
#![expect(
    clippy::cast_ptr_alignment,
    reason = "every block starts on a HEADER-aligned address, where its size is stored"
)]

use std::alloc::{Layout, alloc, dealloc, realloc};
use std::ffi::c_void;
use std::ptr;

use crate::sys::JSMallocFunctions;

const HEADER: usize = 16;

fn layout(size: usize) -> Option<Layout> {
    Layout::from_size_align(size.checked_add(HEADER)?, HEADER).ok()
}

unsafe extern "C" fn malloc(_opaque: *mut c_void, size: usize) -> *mut c_void {
    let Some(layout) = layout(size) else {
        return ptr::null_mut();
    };
    // SAFETY: the layout is non-zero; the header is written within the block before it is lent.
    unsafe {
        let block = alloc(layout);
        if block.is_null() {
            return ptr::null_mut();
        }
        block.cast::<usize>().write(size);
        block.add(HEADER).cast()
    }
}

unsafe extern "C" fn calloc(opaque: *mut c_void, count: usize, size: usize) -> *mut c_void {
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

unsafe extern "C" fn free(_opaque: *mut c_void, block: *mut c_void) {
    if block.is_null() {
        return;
    }
    // SAFETY: `block` was lent by `malloc` or `realloc`, its size in the header before it.
    unsafe {
        let start = block.cast::<u8>().sub(HEADER);
        let size = start.cast::<usize>().read();
        if let Some(layout) = layout(size) {
            dealloc(start, layout);
        }
    }
}

unsafe extern "C" fn resize(opaque: *mut c_void, block: *mut c_void, size: usize) -> *mut c_void {
    if block.is_null() {
        // SAFETY: a null block is a fresh allocation.
        return unsafe { malloc(opaque, size) };
    }
    if size == 0 {
        // SAFETY: as in `free`.
        unsafe { free(opaque, block) };
        return ptr::null_mut();
    }
    let Some(new) = layout(size) else {
        return ptr::null_mut();
    };
    // SAFETY: `block` was lent by `malloc` or `realloc`, its size in the header before it.
    unsafe {
        let start = block.cast::<u8>().sub(HEADER);
        let Some(old) = layout(start.cast::<usize>().read()) else {
            return ptr::null_mut();
        };
        let moved = realloc(start, old, new.size());
        if moved.is_null() {
            return ptr::null_mut();
        }
        moved.cast::<usize>().write(size);
        moved.add(HEADER).cast()
    }
}

unsafe extern "C" fn usable(block: *const c_void) -> usize {
    if block.is_null() {
        return 0;
    }
    // SAFETY: `block` was lent by `malloc` or `realloc`, its size in the header before it.
    unsafe { block.cast::<u8>().sub(HEADER).cast::<usize>().read() }
}

pub(crate) static FUNCTIONS: JSMallocFunctions = JSMallocFunctions {
    calloc: Some(calloc),
    malloc: Some(malloc),
    free: Some(free),
    realloc: Some(resize),
    usable: Some(usable),
};
