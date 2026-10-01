#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

#[cfg(feature = "testkit")]
#[path = "support/history.rs"]
mod history;
#[path = "support/protocol.rs"]
mod protocol;

#[path = "codec/bytes.rs"]
mod bytes;
#[path = "codec/cost.rs"]
mod cost;
#[path = "codec/hashing.rs"]
mod hashing;
#[path = "codec/identity.rs"]
mod identity;
#[path = "codec/laws.rs"]
mod laws;
#[path = "codec/runs.rs"]
mod runs;
#[path = "codec/token.rs"]
mod token;
#[path = "codec/wire.rs"]
mod wire;
