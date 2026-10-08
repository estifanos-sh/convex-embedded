#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "support/forest.rs"]
mod forest;
#[path = "support/replica.rs"]
mod replica;

#[path = "tree/cycle.rs"]
mod cycle;
#[path = "tree/rank.rs"]
mod rank;
#[path = "tree/reads.rs"]
mod reads;
#[path = "tree/walk.rs"]
mod walk;
