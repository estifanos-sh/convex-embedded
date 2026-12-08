//! Queues: entries under one prefix, read from their front. A key deleted leaves the engine a
//! deletion that a scan steps over until a merge reaching the oldest segment drops it, so a queue
//! popped from its front and read from its prefix would cost every pop since then. A queue keeps
//! its front instead, `[Fronts][prefix]` → the first key it holds, or its prefix's end when it is
//! empty, moved in the transaction that writes or deletes an entry, and every read starts there
//! (the low watermark `RocksDB` keeps for a queue). No entry of the queue lies below its front:
//! an entry written below it lowers it, and one deleted at it moves it to the next entry, so a
//! read and a pop each cost a seek. With no front kept, a queue's front is its prefix.

use std::ops::{Bound, ControlFlow};

use super::Keys;
use super::key::Key;
use super::record::Record;
use super::table::{Table, Visit};
use crate::error::StorageError;

/// A queue: its entries' prefix, and the key its front is kept under.
pub(crate) struct Queue {
    pub(crate) prefix: Key,
    front: Vec<u8>,
}

impl Keys<'_> {
    /// The queue of the entries under `prefix`, its front kept in the active generation.
    pub(crate) fn queue(&self, prefix: Key) -> Queue {
        let front = self
            .table_in_generation(Table::Fronts, self.generation)
            .bytes(prefix.as_bytes())
            .into_bytes();
        Queue { prefix, front }
    }

    /// Keeps `queue`'s buffers for the next keys, once the operation it served is done.
    pub(crate) fn queue_done(&self, queue: Queue) {
        self.spare_keep(queue.prefix.into_bytes());
        self.spare_keep(queue.front);
    }

    /// [`Self::queue_done`], and the buffer of the key a range of it resumed past.
    pub(crate) fn queue_after_done(&self, queue: Queue, after: Option<Vec<u8>>) {
        self.queue_done(queue);
        if let Some(after) = after {
            self.spare_keep(after);
        }
    }

    /// The queue of the entries under `prefix`, its front kept in `generation`, which its
    /// entries go with.
    pub(crate) fn queue_at(prefix: Key, generation: i64) -> Queue {
        let front = Self::table_at(Table::Fronts, generation)
            .bytes(prefix.as_bytes())
            .into_bytes();
        Queue { prefix, front }
    }

    /// The key no entry of `queue` lies below.
    pub(crate) fn queue_front(&self, queue: &Queue) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .kept(&queue.front)?
            .unwrap_or_else(|| queue.prefix.as_bytes().to_vec()))
    }

    /// Writes an entry of `queue`.
    pub(crate) fn queue_write(
        &mut self,
        queue: &Queue,
        key: Vec<u8>,
        value: &dyn Fn(Record) -> Record,
    ) -> Result<(), StorageError> {
        let mut below = false;
        self.kept_with(queue.front.as_slice(), &mut |front| {
            below = key.as_slice() < front.unwrap_or(queue.prefix.as_bytes());
        })?;
        if below {
            self.write_record(queue.front.as_slice(), &|front| front.raw(&key));
        }
        self.write_record(key, value);
        Ok(())
    }

    /// Deletes an entry of `queue`.
    pub(crate) fn queue_delete(&mut self, queue: &Queue, key: Vec<u8>) -> Result<(), StorageError> {
        let front = self.queue_front(queue)?;
        let moves = key >= front;
        self.delete(key);
        if moves {
            let end = queue.prefix.end();
            let mut first = None;
            self.visit(
                Bound::Included(&front),
                Bound::Excluded(&end),
                lsm::Order::Asc,
                1,
                &mut |key, _| {
                    first = Some(key.to_vec());
                    ControlFlow::Break(())
                },
            )?;
            let first = first.unwrap_or(end);
            if first != front {
                self.write(queue.front.as_slice(), first);
            }
        }
        Ok(())
    }

    /// Deletes `key`, the one entry `queue` holds, as its caller's count says: its front moves to
    /// its prefix's end without a read for the next entry.
    pub(crate) fn queue_emptied(&mut self, queue: &Queue, key: Vec<u8>) {
        self.delete(key);
        self.write_with(queue.front.as_slice(), &mut |out| {
            super::key::end_onto(queue.prefix.as_bytes(), out);
        });
    }

    /// Moves `queue`'s front past `key`, every entry up to which the caller deleted: a queue
    /// drained in key order, which nothing writes into again.
    pub(crate) fn queue_past(&mut self, queue: &Queue, key: &[u8]) {
        let mut past = key.to_vec();
        past.push(0);
        self.write(queue.front.as_slice(), past);
    }

    /// [`Self::range`] over `queue`, from its front.
    pub(crate) fn queue_range(
        &self,
        queue: &Queue,
        after: Option<&[u8]>,
        order: lsm::Order,
        limit: usize,
        visit: &mut Visit<'_>,
    ) -> Result<(), StorageError> {
        let front = self.queue_front(queue)?;
        self.range_from(
            &queue.prefix,
            &front,
            after,
            order,
            limit,
            lsm::Admit::Cache,
            visit,
        )
    }

    /// Whether `queue` holds an entry past `key`.
    pub(crate) fn queue_past_held(&self, queue: &Queue, key: &[u8]) -> Result<bool, StorageError> {
        let mut held = false;
        self.queue_range(queue, Some(key), lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        Ok(held)
    }

    /// Whether `queue` holds an entry.
    pub(crate) fn queue_held(&self, queue: &Queue) -> Result<bool, StorageError> {
        let mut held = false;
        self.queue_range(queue, None, lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        Ok(held)
    }
}
