use std::time::Duration;

/// A store opened with a storage worker that checkpoints after `idle` rather than the shipped gap.
pub struct Idle;

impl Idle {
    /// Open `path` and return its handle for the `cem_*` functions.
    ///
    /// # Errors
    ///
    /// The bridge's failure marker when the store does not open.
    pub fn open(path: String, idle: Duration) -> Result<u64, String> {
        crate::host::open_with_idle(path, None, None, idle).map_err(|error| error.marker())
    }
}
