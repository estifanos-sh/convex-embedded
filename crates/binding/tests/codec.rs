//! The call protocol's codec: its laws over drawn values of every declared type.

#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "codec/laws.rs"]
mod laws;
#[path = "codec/reply.rs"]
mod reply;
