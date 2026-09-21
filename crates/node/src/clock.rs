//! The clock receiver: creation times.

use napi_derive::napi;

use crate::lane::{storage_error, Lane};

#[napi]
pub struct Clock {
    lane: Lane,
}

impl Clock {
    pub(crate) const fn new(lane: Lane) -> Self {
        Self { lane }
    }
}

#[napi]
impl Clock {
    /// The next monotonic creation time. Synchronous by design: it touches only the in-memory
    /// clock, never the database.
    #[napi]
    pub fn read(&self) -> napi::Result<f64> {
        self.lane.store()?.clock().read().map_err(storage_error)
    }
}
