#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[cfg(feature = "testkit")]
#[path = "support/history.rs"]
mod history;

#[path = "closure/laws.rs"]
mod laws;
#[path = "closure/memory.rs"]
mod memory;
