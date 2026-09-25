//! Test-only exports: the parity harness's authoring and ingest hooks and the heap counters the
//! browser memory gates read. Built only with the `testkit` feature, which no shipped artifact enables, so no
//! shipped artifact carries the counting allocator or these exports; left out of the binding
//! contract.
#[cfg(not(target_arch = "wasm32"))]
mod addon;
#[cfg(not(target_arch = "wasm32"))]
pub mod binding;

#[cfg(not(target_arch = "wasm32"))]
pub use addon::*;

#[global_allocator]
pub(crate) static HEAP: ::testkit::Heap = ::testkit::Heap::new();

/// Every thread's heap counters since the module loaded (allocated, blocks, live and peak bytes),
/// as the memory gates read them from the browser's testkit module.
#[cfg(target_arch = "wasm32")]
#[unsafe(no_mangle)]
pub extern "C" fn heap_read() -> *mut u8 {
    let usage = HEAP.process();
    let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    let mut out = binding::Reply::ok();
    out.i64(count(usage.allocated));
    out.i64(count(usage.blocks));
    out.i64(usage.live);
    out.i64(count(usage.peak));
    crate::web::memory::leak(&out.finish())
}
