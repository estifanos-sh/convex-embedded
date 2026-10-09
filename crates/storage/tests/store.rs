#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

mod support;

#[path = "store/batch.rs"]
mod batch;
#[path = "store/blob.rs"]
mod blob;
#[path = "store/canonical.rs"]
mod canonical;
#[path = "store/clock.rs"]
mod clock;
#[path = "store/doc.rs"]
mod doc;
#[path = "store/identity.rs"]
mod identity;
#[path = "store/json.rs"]
mod json;
#[path = "store/key.rs"]
mod key;
#[path = "store/layout.rs"]
mod layout;
#[path = "store/migration.rs"]
mod migration;
#[path = "store/origin.rs"]
mod origin;
#[path = "store/panic.rs"]
mod panic;
#[path = "store/projection.rs"]
mod projection;
#[path = "store/read.rs"]
mod read;
#[path = "store/reset.rs"]
mod reset;
#[path = "store/result.rs"]
mod result;
#[path = "store/schedule.rs"]
mod schedule;
#[path = "store/schema.rs"]
mod schema;
#[path = "store/scratch.rs"]
mod scratch;
#[path = "store/search.rs"]
mod search;
#[path = "store/upload.rs"]
mod upload;
#[path = "store/value.rs"]
mod value;
