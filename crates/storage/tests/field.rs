#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

mod support;

#[path = "field/atomic.rs"]
mod atomic;
#[path = "field/bounds.rs"]
mod bounds;
#[path = "field/divergence.rs"]
mod divergence;
#[path = "field/edit.rs"]
mod edit;
#[path = "field/fork.rs"]
mod fork;
#[path = "field/history.rs"]
mod history;
#[path = "field/image.rs"]
mod image;
#[path = "field/pages.rs"]
mod pages;
#[path = "field/plan.rs"]
mod plan;
#[path = "field/receivers.rs"]
mod receivers;
#[path = "field/reference.rs"]
mod reference;
#[path = "field/repository.rs"]
mod repository;
#[path = "field/token.rs"]
mod token;
