#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[cfg(feature = "testkit")]
#[path = "support/history.rs"]
mod history;

#[path = "support/sequence.rs"]
mod sequence;

#[path = "read/conflicts.rs"]
mod conflicts;
#[path = "read/materialized.rs"]
mod materialized;
#[path = "read/order.rs"]
mod order;
#[path = "read/point.rs"]
mod point;
#[path = "read/slots.rs"]
mod slots;
