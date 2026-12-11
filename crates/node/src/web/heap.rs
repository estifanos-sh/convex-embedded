//! docs/spec/runtime/addon.yaml, Counted

use heap::Heap;
use value::region::Regions;

use crate::web::memory;

#[global_allocator]
static HEAP: Heap<Regions> = Heap::over(Regions::new());

/// docs/spec/runtime/addon.yaml, Counted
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

/// docs/spec/runtime/addon.yaml, Counted
#[unsafe(no_mangle)]
pub extern "C" fn heap_peak_reset() {
    HEAP.peak_reset();
}
