//! docs/spec/storage/outbox.md, Base; docs/spec/storage/fields/cost.md, Replica

use super::Keys;
use super::key::Key;
use crate::error::StorageError;

/// docs/spec/storage/outbox.md, Base
#[derive(Debug)]
pub(crate) struct Stood {
    key: Vec<u8>,
    bytes: Option<Vec<u8>>,
}

/// docs/spec/storage/outbox.md, Base; docs/spec/storage/fields/cost.md, Replica
#[derive(Clone, Copy)]
pub(crate) enum Slot {
    Origin,
    Replica,
}

/// docs/spec/storage/lsm.yaml, Versioned
#[derive(Debug, Default)]
struct Held {
    committed: Option<(u64, Stood)>,
    base: Option<Stood>,
}

impl Held {
    fn held(&self, version: u64, key: &[u8]) -> Option<lsm::Staged<'_>> {
        let committed = self
            .committed
            .as_ref()
            .filter(|(at, _)| *at == version)
            .map(|(_, record)| record);
        self.base
            .as_ref()
            .or(committed)
            .filter(|record| record.key == key)
            .map(|record| match &record.bytes {
                Some(bytes) => lsm::Staged::Value(bytes),
                None => lsm::Staged::Deleted,
            })
    }

    fn staged(&mut self, txn: &lsm::Transaction, version: Option<u64>) -> Option<Stood> {
        let committed = self
            .committed
            .take()
            .filter(|(at, _)| Some(*at) == version)
            .map(|(_, record)| record);
        let record = self.base.take().or(committed)?;
        Some(match txn.overlaid(&record.key) {
            Some(lsm::Staged::Value(bytes)) => Stood {
                key: record.key,
                bytes: Some(bytes.to_vec()),
            },
            Some(lsm::Staged::Deleted) => Stood {
                key: record.key,
                bytes: None,
            },
            None => record,
        })
    }
}

/// docs/spec/storage/outbox.md, Base; docs/spec/storage/fields/cost.md, Replica;
/// docs/spec/storage/lsm.yaml, Versioned
#[derive(Debug, Default)]
pub(crate) struct Recorded {
    slots: [Held; 2],
}

/// docs/spec/storage/lsm.yaml, Transacted
pub(crate) type Staged = [Option<Stood>; 2];

impl Recorded {
    const fn slot(&mut self, slot: Slot) -> &mut Held {
        &mut self.slots[slot as usize]
    }

    /// docs/spec/storage/lsm.yaml, Transacted
    pub(crate) fn staged(&mut self, txn: &lsm::Transaction, version: Option<u64>) -> Staged {
        self.slots.each_mut().map(|held| held.staged(txn, version))
    }

    pub(crate) fn commit(&mut self, version: Option<u64>, staged: Staged) {
        for (held, record) in self.slots.iter_mut().zip(staged) {
            held.committed = version.zip(record);
        }
    }

    pub(crate) fn rollback(&mut self) {
        for held in &mut self.slots {
            held.base = None;
        }
    }
}

impl Keys<'_> {
    /// docs/spec/storage/outbox.md, Base; docs/spec/storage/fields/cost.md, Replica
    pub(crate) fn recorded(
        &self,
        slot: Slot,
        key: Key,
        visit: &mut dyn FnMut(&[u8]) -> Result<(), StorageError>,
    ) -> Result<bool, StorageError> {
        if let Some(staged) = self.txn.overlaid(key.as_bytes()) {
            return visited(&staged, visit);
        }
        if matches!(self.reads, super::kept::Reads::Pinned(_)) {
            let mut visited = Ok(false);
            self.read_with(key, &mut |bytes| visited = visit(bytes).map(|()| true))?;
            return visited;
        }
        let version = self.driver.commits()?;
        let recorded = self.driver.recorded();
        if let Some(staged) = recorded.lock().slot(slot).held(version, key.as_bytes()) {
            return visited(&staged, visit);
        }
        #[cfg(feature = "counters")]
        if matches!(slot, Slot::Replica) {
            crate::REPLICA.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let mut read = None;
        let spelled = key.as_bytes().to_vec();
        self.read_with(key, &mut |bytes| read = Some(bytes.to_vec()))?;
        let visited = read.as_deref().map(&mut *visit).transpose()?.is_some();
        recorded.lock().slot(slot).base = Some(Stood {
            key: spelled,
            bytes: read,
        });
        Ok(visited)
    }
}

/// docs/spec/storage/lsm.yaml, Transacted
fn visited(
    staged: &lsm::Staged<'_>,
    visit: &mut dyn FnMut(&[u8]) -> Result<(), StorageError>,
) -> Result<bool, StorageError> {
    match staged {
        lsm::Staged::Value(bytes) => visit(bytes).map(|()| true),
        lsm::Staged::Deleted => Ok(false),
    }
}
