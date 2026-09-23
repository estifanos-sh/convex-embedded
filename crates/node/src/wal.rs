//! The WAL receiver: checkpointing the write-ahead log.

use napi::Env;
use napi_derive::napi;

use crate::lane::{Lane, Reply};

#[napi]
pub struct Wal {
    pub(crate) lane: Lane,
}

#[napi]
impl Wal {
    #[napi]
    pub fn fence_write(&self, env: Env) -> napi::Result<Reply<()>> {
        self.lane.run(env, |store| store.wal().fence_write())
    }

    #[napi]
    pub fn write(&self, env: Env) -> napi::Result<Reply<()>> {
        self.lane.run(env, |store| store.wal().write())
    }

    /// Whether the last commit left the WAL past the store's checkpoint bound. Synchronous: it
    /// reads one in-memory flag, never the database.
    #[napi]
    pub fn checkpoint_due(&self) -> napi::Result<bool> {
        Ok(self.lane.store()?.wal().checkpoint_due())
    }
}
