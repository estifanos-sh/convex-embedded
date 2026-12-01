//! The counting allocator's readings, for the bench's `embedded-heap` subject on Node: an addon
//! built with the `heap` feature (`tools/build.ts native --heap`) counts every allocation, and is
//! never packed.

use heap::Heap;
use napi_derive::napi;
use value::region::Regions;

#[global_allocator]
pub(crate) static HEAP: Heap<Regions> = Heap::over(Regions::new());

/// Every thread's counters: allocated bytes, blocks, live bytes and peak bytes.
#[napi(js_name = "heapRead")]
#[must_use]
pub fn heap_read() -> Vec<f64> {
    let usage = HEAP.process();
    #[expect(
        clippy::cast_precision_loss,
        reason = "a byte or block count stays far below 2^53, where a JS number is exact"
    )]
    let counts = vec![
        usage.allocated as f64,
        usage.blocks as f64,
        usage.live as f64,
        usage.peak as f64,
    ];
    counts
}

/// Starts a new peak from the bytes live now.
#[napi(js_name = "heapPeakReset")]
pub fn heap_peak_reset() {
    HEAP.peak_reset();
}
