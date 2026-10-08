#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "support/document.rs"]
mod document;

#[path = "support/history.rs"]
mod history;
#[path = "support/replica.rs"]
mod replica;

#[path = "text/bounds.rs"]
mod bounds;
#[path = "text/chunks.rs"]
mod chunks;
#[path = "text/fork.rs"]
mod fork;
#[path = "text/late.rs"]
mod late;
#[path = "text/marks.rs"]
mod marks;
#[path = "text/pages.rs"]
mod pages;
#[path = "text/reads.rs"]
mod reads;
#[path = "text/windows.rs"]
mod windows;
