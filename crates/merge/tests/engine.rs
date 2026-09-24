#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "support/protocol.rs"]
mod protocol;

#[path = "engine/activation.rs"]
mod activation;
#[path = "engine/change.rs"]
mod change;
#[path = "engine/delivery.rs"]
mod delivery;
#[path = "engine/derived.rs"]
mod derived;
#[path = "engine/fork.rs"]
mod fork;
