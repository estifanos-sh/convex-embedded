#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

mod support;

#[path = "cost/checkpoint.rs"]
mod checkpoint;

#[path = "cost/maintenance.rs"]
mod maintenance;
