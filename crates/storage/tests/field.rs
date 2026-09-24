#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

mod support;

#[path = "field/divergence.rs"]
mod divergence;
#[path = "field/marks.rs"]
mod marks;
#[path = "field/plan.rs"]
mod plan;
#[path = "field/recovery.rs"]
mod recovery;
#[path = "field/reference.rs"]
mod reference;
#[path = "field/repository.rs"]
mod repository;
