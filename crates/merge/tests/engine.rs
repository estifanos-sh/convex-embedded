#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[path = "support/history.rs"]
mod history;
#[path = "support/protocol.rs"]
mod protocol;

#[path = "engine/activation.rs"]
mod activation;
#[path = "engine/delivery.rs"]
mod delivery;
#[path = "engine/fork.rs"]
mod fork;
#[path = "engine/image.rs"]
mod image;
