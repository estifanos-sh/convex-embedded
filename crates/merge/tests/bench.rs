#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "bench/engine.rs"]
mod engine;
