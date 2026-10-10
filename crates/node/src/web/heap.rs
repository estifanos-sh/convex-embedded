//! The counting allocator's readings, for the bench's `embedded-heap` subject: a module built
//! with the `heap` feature (`tool build wasm --heap`) counts every allocation, and is never packed.

use heap::Heap;

use crate::web::memory;

#[global_allocator]
static HEAP: Heap = Heap::new();

/// Every thread's counters as a reply block: allocated bytes, blocks, live bytes and peak bytes,
/// each eight bytes little-endian, live signed.
#[unsafe(no_mangle)]
pub extern "C" fn heap_read() -> *mut u8 {
    let usage = HEAP.process();
    let mut reply = [0u8; 32];
    reply[..8].copy_from_slice(&usage.allocated.to_le_bytes());
    reply[8..16].copy_from_slice(&usage.blocks.to_le_bytes());
    reply[16..24].copy_from_slice(&usage.live.to_le_bytes());
    reply[24..].copy_from_slice(&usage.peak.to_le_bytes());
    memory::reply(reply.to_vec())
}

/// Starts a new peak from the bytes live now.
#[unsafe(no_mangle)]
pub extern "C" fn heap_peak_reset() {
    HEAP.peak_reset();
}
