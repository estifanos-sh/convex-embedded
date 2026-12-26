//! docs/spec/storage/outbox.md, Live

use super::Looked;
use super::Outbox;
use super::Renew;
#[cfg(feature = "counters")]
use super::anatomy::Queued;
use super::compact::Compaction;
use super::frame::Carried;
#[cfg(feature = "counters")]
use super::frame::Outcome;
#[cfg(feature = "counters")]
use super::index::Call;
use super::index::Rows;
use super::index::Stance;
use super::unreadable;
use crate::error::StorageError;

impl Outbox {
    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn call(&mut self, id: &str) -> Result<Option<Queued>, StorageError> {
        self.rows()?;
        let rows = self.index.rows.rows();
        rows.and_then(|rows| rows.calls.get(*rows.at.get(id)?)?.as_ref())
            .map(|call| self.queued(call))
            .transpose()
    }

    /// docs/spec/storage/outbox.md, Live, Renames
    #[cfg(feature = "counters")]
    pub fn calls(&mut self, visit: &mut dyn FnMut(Queued)) -> Result<(), StorageError> {
        self.rows()?;
        let Some(rows) = self.index.rows.rows() else {
            return Ok(());
        };
        for call in rows.calls.iter().flatten() {
            visit(self.queued(call)?);
        }
        Ok(())
    }

    #[cfg(feature = "counters")]
    fn queued(&self, call: &Call) -> Result<Queued, StorageError> {
        let mut called = Self::called(&self.here(), call)?;
        let bound = self.index.bound(&call.identity);
        called.rename(bound);
        Ok(Queued {
            id: call.id.clone(),
            partition: call.identity.clone(),
            path: called.path,
            args: called.args,
            inserts: called
                .inserts
                .into_iter()
                .map(|(table, id)| {
                    let id = bound.get(&id).cloned().unwrap_or(id);
                    (table, id)
                })
                .collect(),
            answered: matches!(called.outcome, Outcome::Answered(..)),
            gated: match called.outcome {
                Outcome::Gated { account, .. } => Some(account),
                _ => None,
            },
        })
    }

    /// docs/spec/storage/outbox.md, Named
    #[cfg(feature = "counters")]
    pub fn vacated(&mut self) -> Result<usize, StorageError> {
        Ok(self.rows()?.vacated.iter().count())
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn settled(&mut self) -> Result<(), StorageError> {
        if self.renew != Renew::Nothing
            || self.other.left()
            || self.naming.is_some()
            || self.end == 0
            || !self.compacting()
        {
            return Ok(());
        }
        let synced = if self.unkept() { self.sync() } else { Ok(()) };
        match synced.and_then(|()| self.compact()) {
            Err(error @ StorageError::CommitIndeterminate(_)) => Err(error),
            Ok(()) | Err(_) => Ok(()),
        }
    }

    /// docs/spec/storage/outbox.md, Rot
    #[cfg(feature = "counters")]
    pub fn sought(&self) -> u64 {
        self.sought.get()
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
    #[cfg(feature = "counters")]
    pub fn live(&mut self) -> Result<usize, StorageError> {
        Ok(self.rows()?.calls.iter().flatten().count())
    }

    /// docs/spec/storage/outbox.md, Live
    pub fn holds(&mut self, id: &str) -> Result<bool, StorageError> {
        Ok(self.rows()?.at.contains_key(id))
    }

    /// docs/spec/storage/outbox.md, Reconcile
    pub(crate) fn carrying(&self, id: &str) -> bool {
        self.index
            .rows
            .rows()
            .is_some_and(|rows| rows.at.contains_key(id))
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
