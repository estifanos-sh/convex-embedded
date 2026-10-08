#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "support/document.rs"]
mod document;
#[path = "bench/engine.rs"]
mod engine;
#[path = "support/forest.rs"]
mod forest;
#[path = "bench/order.rs"]
mod order;
#[path = "support/replica.rs"]
mod replica;
#[path = "support/sequence.rs"]
mod sequence;
#[path = "bench/text.rs"]
mod text;
#[path = "bench/tree.rs"]
mod tree;
