#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[cfg(feature = "testkit")]
#[path = "support/history.rs"]
mod history;

#[path = "admission/hostile.rs"]
mod hostile;
#[path = "admission/laws.rs"]
mod laws;
#[path = "admission/requirement.rs"]
mod requirement;
