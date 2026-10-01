//! The value codec: its laws over drawn values and drawn damage to their bytes, and its cost.

#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "codec/cost.rs"]
mod cost;

#[path = "codec/laws.rs"]
mod laws;
