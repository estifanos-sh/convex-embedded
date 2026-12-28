//! docs/spec/storage/outbox.md, Live

use super::Looked;
use super::Outbox;
use super::Probe;
use super::compact::Compaction;
use super::frame::Carried;
use super::index::Rows;
use super::index::Stance;
use super::unreadable;
use crate::error::StorageError;

impl Outbox {
    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn settled(&mut self) -> Result<(), StorageError> {
        let due = Probe::replaying(&mut self.files[self.current]) || self.compacting();
        if self.naming.is_some() || self.end == 0 || !due {
            return Ok(());
        }
        let synced = if self.unkept() { self.sync() } else { Ok(()) };
        match synced.and_then(|()| self.compact()) {
            // docs/spec/storage/outbox.md, Left
            Err(error @ (StorageError::ReadFailed(_) | StorageError::CommitIndeterminate(_))) => {
                Err(error)
            }
            Ok(()) | Err(_) => Ok(()),
        }
    }

    pub fn rows(&mut self) -> Result<&Rows, StorageError> {
        if self.index.rows.rows().is_none() {
            self.look()?;
        }
        self.index.rows.hold();
        self.index
            .rows
            .rows()
            .ok_or_else(|| unreadable("a look left no rows"))
    }

    /// docs/spec/storage/outbox.md, Index
    pub fn release(&mut self) {
        if let Compaction::Region(region) = &mut self.compaction {
            region.held = false;
            return;
        }
        self.index.rows = Looked::Unread;
    }

    /// docs/spec/storage/outbox.md, Live
    pub fn holds(&mut self, id: &str) -> Result<bool, StorageError> {
        Ok(self.rows()?.at.contains_key(id))
    }

    /// docs/spec/mutations/revisions.yaml, Called
    pub(crate) fn identity(&mut self, id: &str) -> Result<Option<String>, StorageError> {
        let rows = self.rows()?;
        Ok(rows
            .at
            .get(id)
            .and_then(|&index| rows.calls[index].as_ref())
            .map(|call| call.identity.clone()))
    }

    /// docs/spec/storage/outbox.md, Reconcile
    pub fn ids(&mut self, identity: &str) -> Result<Vec<String>, StorageError> {
        Ok(self
            .rows()?
            .calls
            .iter()
            .flatten()
            .filter(|call| call.identity == identity)
            .map(|call| call.id.clone())
            .collect())
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn put_back(&mut self, identity: &str) -> Result<Vec<(String, bool)>, StorageError> {
        Ok(self
            .rows()?
            .calls
            .iter()
            .flatten()
            .filter_map(|call| {
                let strayed = call.identity != identity;
                (!strayed || call.stance == Stance::Gated).then(|| (call.id.clone(), strayed))
            })
            .collect())
    }

    /// docs/spec/storage/outbox.md, Renames, Base
    pub fn read(&mut self, id: &str) -> Result<Option<Carried>, StorageError> {
        self.rows()?;
        let Some(rows) = self.index.rows.rows() else {
            return Ok(None);
        };
        let Some(call) = rows
            .at
            .get(id)
            .and_then(|&index| rows.calls[index].as_ref())
        else {
            return Ok(None);
        };
        let here = self.here();
        let mut called = Self::called(&here, call)?;
        called.whole(&mut |nth| Self::stood_whole(&here, rows, call, nth))?;
        called.rename(self.index.bound(&call.identity));
        Ok(Some(Carried {
            id: called.id,
            path: called.path,
            args: called.args,
            inserts: called.inserts,
            images: called.images,
            sealed: called.sealed,
            allocated: called.allocated,
            seals: called.seals,
            outcome: called.outcome,
            cut: call.cut,
        }))
    }
}
