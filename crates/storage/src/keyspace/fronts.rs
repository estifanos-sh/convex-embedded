//! docs/spec/storage/layout.md, Fronts

use std::ops::{Bound, ControlFlow};

use super::Keys;
use super::key::Key;
use super::record::Record;
use super::table::{Table, Visit};
use crate::error::StorageError;

pub(crate) struct Queue {
    pub(crate) prefix: Key,
    front: Vec<u8>,
}

impl Keys<'_> {
    pub(crate) fn queue(&self, prefix: Key) -> Queue {
        let front = self
            .table_in_generation(Table::Fronts, self.generation)
            .bytes(prefix.as_bytes())
            .into_bytes();
        Queue { prefix, front }
    }

    pub(crate) fn queue_done(&self, queue: Queue) {
        self.spare_keep(queue.prefix.into_bytes());
        self.spare_keep(queue.front);
    }

    pub(crate) fn queue_after_done(&self, queue: Queue, after: Option<Vec<u8>>) {
        self.queue_done(queue);
        if let Some(after) = after {
            self.spare_keep(after);
        }
    }

    pub(crate) fn queue_at(prefix: Key, generation: i64) -> Queue {
        let front = Self::table_at(Table::Fronts, generation)
            .bytes(prefix.as_bytes())
            .into_bytes();
        Queue { prefix, front }
    }

    pub(crate) fn queue_front(&self, queue: &Queue) -> Result<Vec<u8>, StorageError> {
        let mut front = self.spare_take();
        front.clear();
        self.kept_with(&queue.front, &mut |held| {
            front.extend_from_slice(held.unwrap_or(queue.prefix.as_bytes()));
        })?;
        Ok(front)
    }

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

    pub(crate) fn queue_emptied(&mut self, queue: &Queue, key: Vec<u8>) {
        self.delete(key);
        self.write_with(queue.front.as_slice(), &mut |out| {
            super::key::end_onto(queue.prefix.as_bytes(), out);
        });
    }

    pub(crate) fn queue_past(&mut self, queue: &Queue, key: &[u8]) {
        let mut past = key.to_vec();
        past.push(0);
        self.write(queue.front.as_slice(), past);
    }

    pub(crate) fn queue_range(
        &self,
        queue: &Queue,
        after: Option<&[u8]>,
        order: lsm::Order,
        limit: usize,
        visit: &mut Visit<'_>,
    ) -> Result<(), StorageError> {
        let from = after.map_or(Bound::Unbounded, Bound::Excluded);
        self.queue_range_from(queue, from, order, limit, visit)
    }

    pub(crate) fn queue_range_from(
        &self,
        queue: &Queue,
        from: Bound<&[u8]>,
        order: lsm::Order,
        limit: usize,
        visit: &mut Visit<'_>,
    ) -> Result<(), StorageError> {
        let front = self.queue_front(queue)?;
        let (floor, after) = match from {
            Bound::Included(at) if at > front.as_slice() => (at, None),
            Bound::Excluded(after) => (front.as_slice(), Some(after)),
            Bound::Included(_) | Bound::Unbounded => (front.as_slice(), None),
        };
        let ranged = self.range_from(
            &queue.prefix,
            floor,
            after,
            order,
            limit,
            lsm::Admit::Cache,
            visit,
        );
        self.spare_keep(front);
        ranged
    }

    pub(crate) fn queue_past_held(&self, queue: &Queue, key: &[u8]) -> Result<bool, StorageError> {
        let mut held = false;
        self.queue_range(queue, Some(key), lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        Ok(held)
    }

    pub(crate) fn queue_held(&self, queue: &Queue) -> Result<bool, StorageError> {
        let mut held = false;
        self.queue_range(queue, None, lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        Ok(held)
    }
}
