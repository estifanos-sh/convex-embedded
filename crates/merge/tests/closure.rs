#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[cfg(feature = "testkit")]
#[path = "support/history.rs"]
mod history;

#[path = "closure/clock.rs"]
mod clock;
#[cfg(feature = "testkit")]
#[path = "closure/laws.rs"]
mod laws;
#[path = "closure/lineage.rs"]
mod lineage;
#[path = "closure/memory.rs"]
mod memory;
#[path = "closure/scale.rs"]
mod scale;
#[path = "closure/size.rs"]
mod size;
