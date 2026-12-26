//! docs/spec/sync/push.yaml, Latest

use std::sync::Arc;

use super::Keys;
use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::types::QueuedPush;

/// docs/spec/sync/push.yaml, Latest
struct Held {
    rows: Vec<u8>,
    generation: i64,
    record: Arc<QueuedPush>,
}
/// docs/spec/sync/push.yaml, Latest
#[derive(Default)]
pub(crate) struct Latest(Guarded<Option<Held>>);

impl Latest {
    pub(crate) fn get(&self, mutation_id: &str, generation: i64) -> Option<Arc<QueuedPush>> {
        let held = self.0.lock();
        held.as_ref()
            .filter(|held| {
                held.generation == generation && held.record.push.mutation_id == mutation_id
            })
            .map(|held| Arc::clone(&held.record))
    }

    pub(super) fn written(&self, key: &[u8]) {
        let mut held = self.0.lock();
        if held
            .as_ref()
            .is_some_and(|held| key.starts_with(&held.rows))
        {
            *held = None;
        }
    }

    pub(super) fn ranged(&self, lower: &[u8], upper: &[u8]) {
        let mut held = self.0.lock();
        if held.as_ref().is_some_and(|held| {
            let rows = held.rows.as_slice();
            rows < upper && (lower <= rows || lower.starts_with(rows))
        }) {
            *held = None;
        }
    }
}

impl Keys<'_> {
    /// docs/spec/sync/push.yaml, Latest
    pub(crate) fn latest_keep(
        &self,
        identity: &str,
        record: QueuedPush,
    ) -> Result<(), StorageError> {
        let rows = self.origin_rows(identity, &record.push.mutation_id)?;
        *self.driver.latest.0.lock() = Some(Held {
            rows: rows.as_bytes().to_vec(),
            generation: self.generation,
            record: Arc::new(record),
        });
        self.done(rows.into());
        Ok(())
    }
}
