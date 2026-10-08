#[global_allocator]
static HEAP: testkit::Heap = testkit::Heap::new();

mod support;

#[path = "cost/backlog.rs"]
mod backlog;
#[path = "cost/batch.rs"]
mod batch;
#[path = "cost/blocks.rs"]
mod blocks;
#[path = "cost/detail.rs"]
mod detail;
#[path = "cost/device.rs"]
mod device;
#[path = "cost/dirty.rs"]
mod dirty;
#[path = "cost/edges.rs"]
mod edges;
#[path = "cost/files.rs"]
mod files;
#[path = "cost/history.rs"]
mod history;
#[path = "cost/hydrate.rs"]
mod hydrate;
#[path = "cost/identity.rs"]
mod identity;
#[path = "cost/import.rs"]
mod import;
#[path = "cost/inert.rs"]
mod inert;
#[path = "cost/ledger.rs"]
mod ledger;
#[path = "cost/list.rs"]
mod list;
#[path = "cost/log.rs"]
mod log;
#[path = "cost/marks.rs"]
mod marks;
#[path = "cost/membership.rs"]
mod membership;
#[path = "cost/memory.rs"]
mod memory;
#[path = "cost/migration.rs"]
mod migration;
#[path = "cost/open.rs"]
mod open;
#[path = "cost/paged.rs"]
mod paged;
#[path = "cost/pull.rs"]
mod pull;
#[path = "cost/reads.rs"]
mod reads;
#[path = "cost/references.rs"]
mod references;
#[path = "cost/reset.rs"]
mod reset;
#[path = "cost/scan.rs"]
mod scan;
#[path = "cost/schedule.rs"]
mod schedule;
#[path = "cost/search.rs"]
mod search;
#[path = "cost/sequence.rs"]
mod sequence;
#[path = "cost/space.rs"]
mod space;
#[path = "cost/stress.rs"]
mod stress;
#[path = "cost/tree.rs"]
mod tree;

#[path = "cost/values.rs"]
mod values;
