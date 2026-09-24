//! The WAL receiver: checkpointing the write-ahead log.

use napi::Env;
use napi_derive::napi;

use crate::lane::{Lane, Reply};

#[napi(object)]
pub struct JsWalWrite {
    pub frames: u32,
    pub remaining: u32,
}

impl JsWalWrite {
    fn encode(write: storage::WalWrite) -> Self {
        Self {
            frames: u32::try_from(write.frames).unwrap_or(u32::MAX),
            remaining: u32::try_from(write.remaining).unwrap_or(u32::MAX),
        }
    }
}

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

    /// One bounded step of `write`: at most `frames` frames backfilled, as its own store job.
    #[napi]
    pub fn write_bounded(&self, env: Env, frames: u32) -> napi::Result<Reply<JsWalWrite>> {
        self.lane.run(env, move |store| {
            store
                .wal()
                .write_bounded(u64::from(frames))
                .map(JsWalWrite::encode)
        })
    }

    /// Whether the last commit left the WAL past the store's checkpoint bound. Synchronous: it
    /// reads one in-memory flag, never the database.
    #[napi]
    pub fn checkpoint_due(&self) -> napi::Result<bool> {
        Ok(self.lane.store()?.wal().checkpoint_due())
    }
}
