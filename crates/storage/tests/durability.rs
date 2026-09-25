mod support;

#[path = "durability/bounded.rs"]
mod bounded;
#[path = "durability/checkpoint.rs"]
mod checkpoint;
#[path = "durability/completion.rs"]
mod completion;
#[path = "durability/crash.rs"]
mod crash;
#[path = "durability/disposition.rs"]
mod disposition;
#[path = "durability/fence.rs"]
mod fence;
// The store over the SQL database's own file system; the engine's is certified in `crates/lsm`.
#[cfg(not(feature = "lsm"))]
#[path = "durability/power.rs"]
mod power;
#[cfg(not(feature = "lsm"))]
#[path = "durability/shutdown.rs"]
mod shutdown;
#[path = "durability/wal.rs"]
mod wal;
