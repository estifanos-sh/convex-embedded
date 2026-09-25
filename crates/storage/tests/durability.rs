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
#[path = "durability/power.rs"]
mod power;
#[path = "durability/shutdown.rs"]
mod shutdown;
#[path = "durability/wal.rs"]
mod wal;
