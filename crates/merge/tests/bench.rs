#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "bench/engine.rs"]
mod engine;
#[path = "bench/order.rs"]
mod order;
#[path = "support/sequence.rs"]
mod sequence;
