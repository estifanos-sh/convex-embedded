#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "support/document.rs"]
mod document;

#[path = "support/history.rs"]
mod history;

#[path = "text/bounds.rs"]
mod bounds;
#[path = "text/edits.rs"]
mod edits;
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
#[path = "text/scale.rs"]
mod scale;
#[path = "text/slots.rs"]
mod slots;
