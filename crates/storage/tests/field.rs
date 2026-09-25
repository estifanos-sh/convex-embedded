#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

mod support;

#[path = "field/bounds.rs"]
mod bounds;
#[path = "field/divergence.rs"]
mod divergence;
#[path = "field/fork.rs"]
mod fork;
#[path = "field/marks.rs"]
mod marks;
#[path = "field/pages.rs"]
mod pages;
#[path = "field/plan.rs"]
mod plan;
#[path = "field/recovery.rs"]
mod recovery;
#[path = "field/reference.rs"]
mod reference;
#[path = "field/rejection.rs"]
mod rejection;
#[path = "field/repository.rs"]
mod repository;
#[path = "field/restore.rs"]
mod restore;
#[path = "field/token.rs"]
mod token;
