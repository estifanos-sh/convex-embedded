#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "support/protocol.rs"]
mod protocol;

#[path = "engine/change.rs"]
mod change;
#[path = "engine/delivery.rs"]
mod delivery;
#[path = "engine/fork.rs"]
mod fork;
