//! docs/spec/sync/peers.yaml, Projected, Departed, Switched, Replaced, Folded

use crate::error::StorageError;
use crate::keyspace::writes::Copy;
use crate::store::Txn;

use super::{Order, Stood};

/// docs/spec/sync/peers.yaml, Departed
pub enum Copied {
    Absent,
    Shown,
    Under(value::Value),
}

/// docs/spec/storage/durability.md, Savepoint
pub struct Event<'e, 't> {
    txn: &'e Txn<'t>,
    stood: Option<&'e Stood>,
}

impl<'e, 't> Event<'e, 't> {
    pub(in crate::store) const fn new(txn: &'e Txn<'t>) -> Self {
        Self { txn, stood: None }
    }

    pub(in crate::store) const fn stood(txn: &'e Txn<'t>, stood: &'e Stood) -> Self {
        Self {
            txn,
            stood: Some(stood),
        }
    }

    /// docs/spec/storage/ids.md, Decoded
    pub fn resolve<'a>(
        &self,
        table: &str,
        id: value::RowId<'a>,
    ) -> Result<crate::types::Locus<'a>, StorageError> {
        self.txn.id_resolve(table, id)
    }

    /// docs/spec/sync/peers.yaml, Projected
    #[must_use]
    pub fn deleted(&self, table: &str, row: &str) -> Option<&'e value::Value> {
        self.stood?.deleted.get(table)?.get(row)
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn moved(&self, table: &str, row: &str) -> Option<&'e value::Value> {
        self.stood?.moved.get(table)?.get(row)
    }

    /// docs/spec/sync/peers.yaml, Departed
    pub fn copied(&self, table: &str, row: &str) -> Result<Copied, StorageError> {
        let writes = self.txn.writes();
        let doc = writes.doc(table, row)?;
        Ok(match writes.copy(doc)? {
            Some(Copy::Row { row, .. }) => Copied::Under(value::Value::Object(row)),
            Some(Copy::Gone { .. } | Copy::Unmade) => Copied::Under(value::Value::Null),
            None if writes.answered(doc)?.is_some() => Copied::Shown,
            None => Copied::Absent,
        })
    }

    #[must_use]
    pub fn seated(&self, handle: u64) -> bool {
        self.txn.store().rooms.lock().seated(handle)
    }

    pub fn order<T>(
        &self,
        at: (u64, &str),
        work: impl FnOnce(&mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        self.lent(at, false, work)
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub fn reseat<T>(
        &self,
        at: (u64, &str),
        work: impl FnOnce(&mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        self.lent(at, true, work)
    }

    fn lent<T>(
        &self,
        at: (u64, &str),
        dropped: bool,
        work: impl FnOnce(&mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        let mut work = Some(work);
        let mut done = None;
        self.order_run(at, dropped, &mut |order| {
            done = work.take().map(|work| work(order));
        })?;
        done.ok_or_else(unrun)
    }

    #[inline(never)]
    fn order_run(
        &self,
        at: (u64, &str),
        dropped: bool,
        work: &mut dyn FnMut(&mut Order<'_, '_>),
    ) -> Result<(), StorageError> {
        let mut failed = None;
        self.txn
            .unit(|| match self.txn.room_order(at, dropped, work) {
                Ok(()) => Ok(Some(())),
                Err(error) => {
                    failed = Some(error);
                    Ok(None)
                }
            })?;
        failed.map_or(Ok(()), Err)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn stored(&self, room: &str) -> Result<crate::room::Stored, StorageError> {
        let identity = self.txn.identity_key.read();
        self.txn
            .driver
            .keys(&mut |keys| keys.room_read(&identity, room))
    }

    /// docs/spec/sync/peers.yaml, Stored
    pub fn landed(
        &self,
        table: &str,
        id: &str,
        holds: (bool, &[String]),
    ) -> Result<bool, StorageError> {
        self.txn.room_landed(table, id, holds)
    }

    /// docs/spec/sync/peers.yaml, Switched
    pub fn switched(
        &self,
        (table, id): (&str, &str),
        room: &str,
        switched: crate::room::Switched,
        covers: &dyn crate::room::Covers,
    ) -> Result<bool, StorageError> {
        use crate::room::Switched;
        match switched {
            Switched::Marked => {}
            Switched::Unmarked => return Ok(false),
            Switched::Asked => {
                let pages = self.txn.fields_disclosers(table, id)?;
                #[cfg(feature = "counters")]
                crate::PAGES.fetch_add(pages.len() as u64, std::sync::atomic::Ordering::Relaxed);
                if !pages.iter().any(|page| covers.covers(*page)) {
                    return Ok(false);
                }
            }
        }
        Ok(self.landed(table, id, (true, &[room.to_owned()]))? || switched == Switched::Marked)
    }

    /// docs/spec/sync/peers.yaml, Room, Forked, Overlaid
    pub fn clear(
        &self,
        room: &str,
        me: sequence::room::Author,
        rows: &[(String, String)],
    ) -> Result<(), StorageError> {
        let author = me.packed();
        let identity = self.txn.identity_key.read();
        self.txn.driver.keys(&mut |keys| {
            keys.room_clear_but(&identity, room, author)?;
            keys.room_unrow(&identity, room)
        })?;
        drop(identity);
        for (table, row) in rows {
            if !self.txn.room_kept(table, row)? {
                self.txn.origin_units_drop(table, row)?;
            }
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Replaced
    pub fn unswitch(&self, rooms: &[String]) -> Result<crate::room::Unswitched, StorageError> {
        self.txn.room_rows(rooms)
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn pushes(
        &self,
        room: &str,
    ) -> Result<Vec<(String, Vec<crate::room::Pushed>)>, StorageError> {
        self.txn.queued_framed(room)
    }

    /// docs/spec/sync/peers.yaml, Effects
    pub fn push(
        &self,
        mutation_id: &str,
        written: crate::types::Writes,
    ) -> Result<Option<(crate::push::Push, crate::types::Writes)>, StorageError> {
        Ok(self
            .txn
            .queued_push(mutation_id)?
            .map(|push| (push, written)))
    }

    pub fn writer(&self, commit_seq: i64) -> Result<crate::Replica, StorageError> {
        Ok(self.txn.replica_record()?.writer_of(commit_seq))
    }

    /// docs/spec/sync/peers.yaml, Folded
    pub fn held(
        &self,
        held: &[crate::push::HeldRow],
    ) -> Result<Vec<crate::room::Framed>, StorageError> {
        if held.is_empty() {
            return Ok(Vec::new());
        }
        self.txn.held_roomed(held)
    }

    /// docs/spec/sync/peers.yaml, Folded
    pub fn ranked(
        &self,
        held: &[crate::push::HeldRow],
        room: &str,
        rank: sequence::room::Rank,
    ) -> Result<crate::Changed, StorageError> {
        if held.is_empty() {
            return Ok(crate::Changed::default());
        }
        let roomed = (sequence::chunk::rank::Rank::roomed(room), rank);
        self.txn.held_room_ranked(held, roomed)
    }

    /// docs/spec/sync/peers.yaml, Headed
    pub fn framed(
        &self,
        mutation_id: &str,
        frames: Vec<crate::room::Pushed>,
    ) -> Result<(), StorageError> {
        if frames.is_empty() {
            return Ok(());
        }
        let identity = self.txn.identity_key.read();
        let mut item = crate::outbox::ItemRecord::new(&identity);
        item.pushed(mutation_id, &frames);
        let mut item = item.finish();
        self.txn.queued_framed_put(mutation_id.as_bytes(), frames)?;
        self.txn.driver.keys(&mut |keys| {
            let item = std::mem::take(&mut item);
            keys.item_write(&identity, (crate::outbox::PUSHES, mutation_id), item)
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unrun() -> StorageError {
    StorageError::Invariant("a room's event ran no work".to_owned())
}
