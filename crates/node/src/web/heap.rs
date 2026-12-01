//! The counting allocator's readings, for the bench's `embedded-heap` subject: a module built
//! with the `heap` feature (`tools/build.ts wasm --heap`) counts every allocation, and is never
//! packed.

use heap::Heap;
use value::region::Regions;

use crate::web::memory;

#[global_allocator]
static HEAP: Heap<Regions> = Heap::over(Regions::new());

/// Every thread's counters as a reply: allocated bytes, blocks, live bytes and peak bytes,
/// each eight bytes little-endian, live signed.
#[unsafe(no_mangle)]
pub extern "C" fn heap_read() -> *mut u8 {
    let usage = HEAP.process();
    let mut reply = Vec::with_capacity(32 + binding::FRAME);
    reply.extend_from_slice(&usage.allocated.to_le_bytes());
    reply.extend_from_slice(&usage.blocks.to_le_bytes());
    reply.extend_from_slice(&usage.live.to_le_bytes());
    reply.extend_from_slice(&usage.peak.to_le_bytes());
    memory::reply(reply)
}

/// Starts a new peak from the bytes live now.
#[unsafe(no_mangle)]
pub extern "C" fn heap_peak_reset() {
    HEAP.peak_reset();
}
