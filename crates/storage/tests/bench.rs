#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

mod support;

#[path = "bench/author.rs"]
mod author;
#[path = "bench/page.rs"]
mod page;
