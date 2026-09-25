//! The binding's crate-private lane, reachable from `tests/` only through the `testkit` feature.

pub type Job = Box<dyn FnOnce(&storage::EmbeddedStore) + Send>;

#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn lane_store(jobs: std::sync::mpsc::Sender<Job>) -> Box<dyn remote::RemoteStore + Send> {
    Box::new(crate::remote::LaneStore::new(jobs))
}
