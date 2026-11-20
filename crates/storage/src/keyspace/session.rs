//! A session's state in the store (docs/spec/sync/peers.yaml, Effects), each in the identity's
//! partition:
//!
//! - head: `[Session][identity]` → the member's index and the greatest stamp it has given or
//!   placed; held while a session is open;
//! - frames: `[SessionFrames][identity][author][counter]` → the frame, encoded: an author's last
//!   key is its entry in the member's vector (Link), so no vector is kept beside them;
//! - cells: `[SessionCells][identity][table][row][field]` → the key of the write a field shows and
//!   what the field held before the session's first write to it; the field `""` is the row's own
//!   cell, a session's insert or delete of it, a deleted row's naming every delete placed of it.

use value::{Reader, Value, Writer};

use super::Keys;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::push::Frame;

/// The field a row's own cell is filed under: no Convex field is named by the empty string.
pub(crate) const ROW: &str = "";

/// docs/spec/sync/peers.yaml, Placed: `(stamp, author, counter)`, the order every member places
/// by. A record queued and not yet sent orders above every stamp, since the stamp it is given at
/// send is above every stamp the member has placed (Stamp).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rank {
    pub stamp: u64,
    pub author: u32,
    pub counter: u64,
}

impl Rank {
    pub(crate) const UNSENT: u64 = u64::MAX;
}

/// An open session's head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) me: u32,
    pub(crate) stamp: u64,
}

/// What a cell's write did to its row, for the row's own cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Did {
    Wrote = 0,
    Inserted = 1,
    Deleted = 2,
}

/// What a retraction puts back for a cell: what its field, or for the row's own cell its row,
/// held before the session first wrote it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Base {
    /// The field's value, or the row's plain fields with the cell's creation time.
    Held(Value),
    /// The field held nothing on a row the member held, or the row did not exist.
    Absent,
    /// The session inserted the row: the field holds what its insert wrote.
    Inserted,
}

/// The write a field shows and what it held before the session first wrote it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cell {
    pub(crate) order: Rank,
    pub(crate) did: Did,
    pub(crate) base: Base,
    pub(crate) created: f64,
    /// A deleted row's other deletes, in rank order: a retraction of the one `order` names
    /// leaves the row deleted by the next.
    pub(crate) deletes: Vec<Rank>,
}

impl Cell {
    /// The cell a deleted row keeps of the deletes `keep` admits, the one it names first where
    /// that is kept; none when it admits none.
    pub(crate) fn kept(&self, keep: &dyn Fn(&Rank) -> bool) -> Option<Self> {
        let mut ranks = std::iter::once(self.order)
            .chain(self.deletes.iter().copied())
            .filter(|rank| keep(rank));
        let order = ranks.next()?;
        Some(Self {
            order,
            did: self.did,
            base: self.base.clone(),
            created: self.created,
            deletes: ranks.collect(),
        })
    }

    fn encode(&self) -> Vec<u8> {
        let record = Record::default()
            .int(self.order.stamp.cast_signed())
            .int(i64::from(self.order.author))
            .int(self.order.counter.cast_signed())
            .int(self.did as i64)
            .int(match self.base {
                Base::Absent => 0,
                Base::Inserted => 1,
                Base::Held(_) => 2,
            })
            .opt_value(match &self.base {
                Base::Held(value) => Some(value),
                Base::Absent | Base::Inserted => None,
            })
            .int(self.created.to_bits().cast_signed())
            .int(i64::try_from(self.deletes.len()).unwrap_or(i64::MAX));
        self.deletes
            .iter()
            .fold(record, |record, rank| {
                record
                    .int(rank.stamp.cast_signed())
                    .int(i64::from(rank.author))
                    .int(rank.counter.cast_signed())
            })
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let stamp = values.int()?.cast_unsigned();
        let author = u32::try_from(values.int()?).map_err(|_| corrupt("an author"))?;
        let counter = values.int()?.cast_unsigned();
        let did = match values.int()? {
            0 => Did::Wrote,
            1 => Did::Inserted,
            2 => Did::Deleted,
            _ => return Err(corrupt("a cell's write")),
        };
        let base = match (values.int()?, values.opt_value()?) {
            (0, None) => Base::Absent,
            (1, None) => Base::Inserted,
            (2, Some(value)) => Base::Held(value),
            _ => return Err(corrupt("a cell's base")),
        };
        let created = f64::from_bits(values.int()?.cast_unsigned());
        let count = usize::try_from(values.int()?).map_err(|_| corrupt("a cell's deletes"))?;
        let mut deletes = Vec::with_capacity(count.min(values.remaining()));
        for _ in 0..count {
            deletes.push(Rank {
                stamp: values.int()?.cast_unsigned(),
                author: u32::try_from(values.int()?).map_err(|_| corrupt("an author"))?,
                counter: values.int()?.cast_unsigned(),
            });
        }
        values.end()?;
        Ok(Self {
            order: Rank {
                stamp,
                author,
                counter,
            },
            did,
            base,
            created,
            deletes,
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt(what: &str) -> StorageError {
    StorageError::IncompatibleStore(format!("a session record holds {what} it cannot read"))
}

impl Keys<'_> {
    pub(crate) fn session_head(&self, identity: &str) -> Result<Option<Head>, StorageError> {
        let mut found = Ok(None);
        let key = self.scoped(Table::Session, identity)?;
        self.read_with(key, &mut |bytes| {
            found = (|| {
                let mut values = Values::new(bytes);
                let me = u32::try_from(values.int()?).map_err(|_| corrupt("a member index"))?;
                let stamp = values.int()?.cast_unsigned();
                values.end()?;
                Ok(Some(Head { me, stamp }))
            })();
        })?;
        found
    }

    pub(crate) fn session_head_write(
        &mut self,
        identity: &str,
        head: Head,
    ) -> Result<(), StorageError> {
        let key = self.scoped(Table::Session, identity)?.into_bytes();
        let record = Record::default()
            .int(i64::from(head.me))
            .int(head.stamp.cast_signed());
        self.write(key, record.into_bytes());
        Ok(())
    }

    /// The last counter of `author`'s frames this member holds, 0 for none.
    pub(crate) fn session_heard(&self, identity: &str, author: u32) -> Result<u64, StorageError> {
        let prefix = self
            .scoped(Table::SessionFrames, identity)?
            .ordinal(u64::from(author));
        let mut last = 0;
        self.range(prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            last = fields.ordinal()?;
            Ok(false)
        })?;
        Ok(last)
    }

    /// Every author whose frames the member holds, with its last counter, in author order: one
    /// seek to each author's first frame and one to its last.
    pub(crate) fn session_vector(&self, identity: &str) -> Result<Vec<(u32, u64)>, StorageError> {
        let prefix = self.scoped(Table::SessionFrames, identity)?;
        let mut out = Vec::new();
        let mut next = Some(0_u64);
        while let Some(floor) = next {
            let lower = prefix.clone().ordinal(floor).into_bytes();
            let mut found = None;
            self.range_from(
                prefix.clone(),
                &lower,
                None,
                lsm::Order::Asc,
                1,
                lsm::Admit::Cache,
                &mut |mut fields, _| {
                    found = Some(fields.ordinal()?);
                    Ok(false)
                },
            )?;
            let Some(author) = found else {
                break;
            };
            let author = u32::try_from(author).map_err(|_| corrupt("an author"))?;
            out.push((author, self.session_heard(identity, author)?));
            next = u64::from(author).checked_add(1);
        }
        Ok(out)
    }

    fn frame_key(&self, identity: &str, author: u32, counter: u64) -> Result<Key, StorageError> {
        Ok(self
            .scoped(Table::SessionFrames, identity)?
            .ordinal(u64::from(author))
            .ordinal(counter))
    }

    /// Whether the member holds `author`'s frame `counter`.
    pub(crate) fn session_frame_held(
        &self,
        identity: &str,
        author: u32,
        counter: u64,
    ) -> Result<bool, StorageError> {
        self.read_with(self.frame_key(identity, author, counter)?, &mut |_| {})
    }

    pub(crate) fn session_frame(
        &self,
        identity: &str,
        author: u32,
        counter: u64,
    ) -> Result<Option<Frame>, StorageError> {
        let mut found = Ok(None);
        self.read_with(self.frame_key(identity, author, counter)?, &mut |bytes| {
            found = Frame::decode(&mut Reader::new(bytes))
                .map(Some)
                .map_err(|_| corrupt("a frame"));
        })?;
        found
    }

    /// Writes `frame` under its author and counter; answers its encoding's length.
    pub(crate) fn session_frame_write(
        &mut self,
        identity: &str,
        frame: &Frame,
    ) -> Result<usize, StorageError> {
        let key = self
            .frame_key(identity, frame.author, frame.counter)?
            .into_bytes();
        let mut measured = Writer::measure();
        frame.encode(&mut measured);
        let mut out = Writer::with_capacity(measured.size());
        frame.encode(&mut out);
        let bytes = out.finish();
        let length = bytes.len();
        self.write(key, bytes);
        Ok(length)
    }

    fn cell_key(
        &self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Key, StorageError> {
        Ok(self
            .rowed(Table::SessionCells, identity, table, row)?
            .text(field))
    }

    pub(crate) fn session_cell(
        &self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<Option<Cell>, StorageError> {
        let mut found = Ok(None);
        self.read_with(self.cell_key(identity, table, row, field)?, &mut |bytes| {
            found = Cell::decode(bytes).map(Some);
        })?;
        found
    }

    pub(crate) fn session_cell_write(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
        cell: &Cell,
    ) -> Result<(), StorageError> {
        let key = self.cell_key(identity, table, row, field)?.into_bytes();
        self.write(key, cell.encode());
        Ok(())
    }

    pub(crate) fn session_cell_delete(
        &mut self,
        identity: &str,
        table: &str,
        row: &str,
        field: &str,
    ) -> Result<(), StorageError> {
        let key = self.cell_key(identity, table, row, field)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    /// The cells of one row, by field, its own cell first.
    pub(crate) fn session_row_cells(
        &self,
        identity: &str,
        table: &str,
        row: &str,
    ) -> Result<Vec<(String, Cell)>, StorageError> {
        let prefix = self.rowed(Table::SessionCells, identity, table, row)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                out.push((fields.text()?, Cell::decode(bytes)?));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Every cell of the partition, by table and row and then field.
    pub(crate) fn session_cells(
        &self,
        identity: &str,
    ) -> Result<Vec<(String, String, String, Cell)>, StorageError> {
        let prefix = self.scoped(Table::SessionCells, identity)?;
        let keys = self;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, bytes| {
                let (table, row) = keys.row_of(&mut fields)?;
                out.push((table, row, fields.text()?, Cell::decode(bytes)?));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Drops the partition's session: its head, vector, frames and cells.
    pub(crate) fn session_clear(&mut self, identity: &str) -> Result<(), StorageError> {
        for table in [Table::Session, Table::SessionFrames, Table::SessionCells] {
            let prefix = self.scoped(table, identity)?;
            self.clear(&prefix);
        }
        Ok(())
    }
}
