#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "support/forest.rs"]
mod forest;

#[path = "tree/rank.rs"]
mod rank;
#[path = "tree/reads.rs"]
mod reads;
#[path = "tree/scale.rs"]
mod scale;
#[path = "tree/walk.rs"]
mod walk;
