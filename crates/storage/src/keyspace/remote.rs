//! The remote replication state, per identity:
//!
//! - the queue: `[RemoteEnvelopes][identity][commit sequence]` → the mutation id of the push
//!   that commit queued (whose envelope its origin record holds), the wall time it was queued and
//!   its record's counter;
//! - page receipts: `[RemotePageReceipts][identity][subscription]` → the page applied last;
//! - page attempts: `[RemotePageAttempts][identity][subscription]` → the page staged, the page
//!   before it, the store instance that opened it, and whether it waits for a repull;
//! - held pages: `[RemoteHeldPages][identity][subscription]` → the scope entry a row-sync page
//!   was opened for, its query and arguments, its position among the entry's pages and its own
//!   retained result;
//! - held prints: `[RemoteHeldPrints][identity][subscription][fingerprint]` → the table and id
//!   of each row a held page holds (docs/spec/sync/pages.yaml, Fingerprint), so a change writes
//!   only the rows whose fingerprint it changes;
//! - settled rows: `[RemoteSettled][identity][at][table][hosted id]` → nothing: a row an applied
//!   settlement wrote at the deployment's `at` (microseconds), until a held query lists it or
//!   every held page has answered at or after `at` without it;
//! - settled rows by row: `[RemoteSettledRows][identity][table][hosted id]` → the newest `at` the
//!   row waits under in `RemoteSettled`, so the device's own write is found by its row;
//! - settled rows by table: `[RemoteSettledTables][identity][table][at][hosted id]` → nothing.

use super::Keys;
use super::counts::Count;
use super::fronts::Queue;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::{RemoteHeldPage, RemotePageAttempt, RemotePrint};

/// A queued push's header: the mutation it queues, the wall time it was queued at, and its
/// record's counter, so the queue's front answers the counter without its envelope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) mutation_id: String,
    pub(crate) updated_time: i64,
    pub(crate) counter: u64,
}

impl Header {
    fn encode(&self) -> Vec<u8> {
        Record::default()
            .text(&self.mutation_id)
            .int(self.updated_time)
            .int(self.counter.cast_signed())
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            mutation_id: values.text()?,
            updated_time: values.int()?,
            counter: values.int()?.cast_unsigned(),
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn print_corrupt() -> StorageError {
    StorageError::IncompatibleStore("a held page's fingerprint is not 8 bytes".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn prints_unordered() -> StorageError {
    StorageError::Invariant("a held page's fingerprints are not in order".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid_attempt() -> StorageError {
    StorageError::IncompatibleStore("invalid remote page attempt".to_owned())
}

fn attempt_decode(subscription: String, bytes: &[u8]) -> Result<RemotePageAttempt, StorageError> {
    let mut values = Values::new(bytes);
    let page_id = values.text()?;
    let previous_page_id = values.opt_text()?;
    let opened_by: [u8; 16] = values
        .bytes()?
        .try_into()
        .map_err(|_| StorageError::Decode {
            expected: "16-byte store open id",
            index: 3,
            got: "wrong byte length".to_owned(),
        })?;
    let attempt = RemotePageAttempt {
        subscription,
        page_id,
        previous_page_id,
        opened_by,
        ready_to_repull: values.flag()?,
    };
    attempt.decode().map_err(|_| invalid_attempt())?;
    Ok(attempt)
}

impl Keys<'_> {
    fn envelopes(&self, identity: &str) -> Result<Queue, StorageError> {
        Ok(self.queue(self.scoped(Table::RemoteEnvelopes, identity)?))
    }

    fn envelope_key(&self, identity: &str, commit_seq: i64) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .scoped(Table::RemoteEnvelopes, identity)?
            .ordinal(commit_seq.cast_unsigned())
            .into_bytes())
    }

    /// The header of the push queued at `commit_seq`.
    pub(crate) fn remote_read(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<Option<Header>, StorageError> {
        let key = self.envelope_key(identity, commit_seq)?;
        self.read(&key)?
            .map(|bytes| Header::decode(&bytes))
            .transpose()
    }

    /// Queues the push `header` names at `commit_seq`, which no other push holds: each commit
    /// queues at most one.
    pub(crate) fn remote_write(
        &mut self,
        identity: &str,
        commit_seq: i64,
        header: &Header,
    ) -> Result<(), StorageError> {
        let entry = self.envelope_key(identity, commit_seq)?;
        let queue = self.envelopes(identity)?;
        self.queue_write(&queue, entry, header.encode())?;
        self.count_add(identity, Count::Envelopes, 1)
    }

    /// Takes the push queued at `commit_seq` out of the queue, if one is.
    pub(crate) fn remote_delete(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let entry = self.envelope_key(identity, commit_seq)?;
        if self.read(&entry)?.is_none() {
            return Ok(());
        }
        let queue = self.envelopes(identity)?;
        self.queue_delete(&queue, entry)?;
        self.count_add(identity, Count::Envelopes, -1)
    }

    /// The commit sequence and mutation id of the first `limit` queued pushes past commit
    /// sequence `after`, in order.
    pub(crate) fn remote_queued(
        &mut self,
        identity: &str,
        after: Option<i64>,
        limit: usize,
    ) -> Result<Vec<(i64, String)>, StorageError> {
        let queue = self.envelopes(identity)?;
        let after = after
            .map(|commit_seq| self.envelope_key(identity, commit_seq))
            .transpose()?;
        let mut queued = Vec::new();
        self.queue_range(
            &queue,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let commit_seq = fields.ordinal()?.cast_signed();
                queued.push((commit_seq, Header::decode(value)?.mutation_id));
                Ok(true)
            },
        )?;
        Ok(queued)
    }

    /// The record counter of the first queued push by commit sequence.
    pub(crate) fn remote_front(&mut self, identity: &str) -> Result<Option<u64>, StorageError> {
        let queue = self.envelopes(identity)?;
        let mut front = None;
        self.queue_range(&queue, None, lsm::Order::Asc, 1, &mut |_, value| {
            front = Some(Header::decode(value)?.counter);
            Ok(false)
        })?;
        Ok(front)
    }

    /// Moves the push queued at `commit_seq` to the record counter `counter`.
    pub(crate) fn remote_counted(
        &mut self,
        identity: &str,
        commit_seq: i64,
        counter: u64,
    ) -> Result<(), StorageError> {
        let Some(mut header) = self.remote_read(identity, commit_seq)? else {
            return Ok(());
        };
        header.counter = counter;
        let entry = self.envelope_key(identity, commit_seq)?;
        self.write(entry, header.encode());
        Ok(())
    }

    /// The mutation id of the first queued push past commit sequence `commit_seq`.
    pub(crate) fn remote_past(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .remote_queued(identity, Some(commit_seq), 1)?
            .pop()
            .map(|(_, mutation_id)| mutation_id))
    }

    /// The wall time the first queued push by commit sequence was queued at.
    pub(crate) fn remote_oldest(&mut self, identity: &str) -> Result<Option<i64>, StorageError> {
        let queue = self.envelopes(identity)?;
        let mut oldest = None;
        self.queue_range(&queue, None, lsm::Order::Asc, 1, &mut |_, value| {
            oldest = Some(Header::decode(value)?.updated_time);
            Ok(false)
        })?;
        Ok(oldest)
    }

    /// How many push envelopes are queued.
    pub(crate) fn remote_pending(&mut self, identity: &str) -> Result<usize, StorageError> {
        self.count_read(identity, Count::Envelopes)
    }

    /// The lowest commit sequence a queued push envelope holds, if one is queued.
    pub(crate) fn remote_seq_low(&mut self, identity: &str) -> Result<Option<i64>, StorageError> {
        let queue = self.envelopes(identity)?;
        let mut low = None;
        self.queue_range(&queue, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            low = Some(fields.ordinal()?.cast_signed());
            Ok(false)
        })?;
        Ok(low)
    }

    /// The highest commit sequence a queued push envelope holds, or 0.
    pub(crate) fn remote_seq_high(&mut self, identity: &str) -> Result<i64, StorageError> {
        let queue = self.envelopes(identity)?;
        let mut high = 0;
        self.queue_range(&queue, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            high = fields.ordinal()?.cast_signed();
            Ok(false)
        })?;
        Ok(high)
    }

    fn receipt_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        self.keyed(Table::RemotePageReceipts, identity, &[subscription])
    }

    /// The page id of the receipt `subscription` holds.
    pub(crate) fn page_receipt_read(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Option<String>, StorageError> {
        let key = self.receipt_key(identity, subscription)?;
        self.read(key)?
            .map(|bytes| Values::new(&bytes).text())
            .transpose()
    }

    pub(crate) fn page_receipt_write(
        &mut self,
        identity: &str,
        subscription: &str,
        page_id: &str,
    ) -> Result<(), StorageError> {
        let key = self.receipt_key(identity, subscription)?.into_bytes();
        self.write(key, Record::default().text(page_id).into_bytes());
        Ok(())
    }

    pub(crate) fn page_receipt_delete(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let key = self.receipt_key(identity, subscription)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    fn attempt_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        self.keyed(Table::RemotePageAttempts, identity, &[subscription])
    }

    pub(crate) fn page_attempt_read(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Option<RemotePageAttempt>, StorageError> {
        let key = self.attempt_key(identity, subscription);
        self.read(key?)?
            .map(|bytes| attempt_decode(subscription.to_owned(), &bytes))
            .transpose()
    }

    pub(crate) fn page_attempt_write(
        &mut self,
        identity: &str,
        attempt: &RemotePageAttempt,
    ) -> Result<(), StorageError> {
        let key = self
            .attempt_key(identity, &attempt.subscription)?
            .into_bytes();
        let record = Record::default()
            .text(&attempt.page_id)
            .opt_text(attempt.previous_page_id.as_deref())
            .bytes(&attempt.opened_by)
            .flag(attempt.ready_to_repull);
        self.write(key, record.into_bytes());
        Ok(())
    }

    pub(crate) fn page_attempt_delete(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let key = self.attempt_key(identity, subscription)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    /// Up to `limit` attempts after `after`, by subscription.
    pub(crate) fn page_attempts(
        &mut self,
        identity: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RemotePageAttempt>, StorageError> {
        let prefix = self.scoped(Table::RemotePageAttempts, identity)?;
        let after = after.map(|after| prefix.clone().text(after).into_bytes());
        let mut out = Vec::new();
        self.range(
            prefix,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                out.push(attempt_decode(fields.text()?, value)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    fn held_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        self.keyed(Table::RemoteHeldPages, identity, &[subscription])
    }

    fn prints_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        self.keyed(Table::RemoteHeldPrints, identity, &[subscription])
    }

    /// docs/spec/sync/pages.yaml, Unchanged
    pub(crate) fn held_page_write(
        &mut self,
        identity: &str,
        page: &RemoteHeldPage,
        over: Option<&[RemotePrint]>,
    ) -> Result<(), StorageError> {
        let sorted = |prints: &[RemotePrint]| {
            prints.is_sorted_by(|before, after| before.print < after.print)
        };
        if !sorted(&page.prints) || !over.is_none_or(sorted) {
            return Err(prints_unordered());
        }
        self.held_record_write(identity, page)?;
        let prefix = self.prints_key(identity, &page.subscription)?;
        let held;
        let before: &mut dyn Iterator<Item = [u8; 8]> = if let Some(over) = over {
            &mut over.iter().map(|print| print.print)
        } else {
            held = self.fingerprints(&prefix)?;
            &mut held.iter().copied()
        };
        self.held_prints_write(prefix.as_bytes(), before, &page.prints);
        self.done(prefix.into());
        Ok(())
    }

    fn fingerprints(&self, prefix: &Key) -> Result<Vec<[u8; 8]>, StorageError> {
        let mut prints = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                prints.push(fields.fixed(8)?.try_into().map_err(|_| print_corrupt())?);
                Ok(true)
            },
        )?;
        Ok(prints)
    }

    fn held_print(table: &str, id: &str) -> Vec<u8> {
        let size = |text: &str| value::Writer::width(text.len() as u64) + text.len();
        Record::with_capacity(size(table) + size(id))
            .text(table)
            .text(id)
            .into_bytes()
    }

    /// `before` and `after` sorted by fingerprint.
    fn held_prints_write(
        &mut self,
        prefix: &[u8],
        before: &mut dyn Iterator<Item = [u8; 8]>,
        after: &[RemotePrint],
    ) {
        let key = |print: &[u8; 8]| {
            let mut key = Vec::with_capacity(prefix.len() + print.len());
            key.extend_from_slice(prefix);
            key.extend_from_slice(print);
            key
        };
        let mut after = after.iter().peekable();
        let put = |keys: &mut Self, print: &RemotePrint| {
            keys.write(key(&print.print), Self::held_print(&print.table, &print.id));
        };
        for held in before {
            while let Some(print) = after.next_if(|print| print.print < held) {
                put(self, print);
            }
            if after.next_if(|print| print.print == held).is_none() {
                self.delete(key(&held));
            }
        }
        for print in after {
            put(self, print);
        }
    }

    pub(crate) fn held_record_write(
        &mut self,
        identity: &str,
        page: &RemoteHeldPage,
    ) -> Result<(), StorageError> {
        let key = self.held_key(identity, &page.subscription)?.into_bytes();
        let record = Record::default()
            .text(&page.scope)
            .text(&page.function)
            .value(&page.args)
            .text(&page.position)
            .flag(page.answered)
            .opt_text(page.cursor.as_deref())
            .opt_text(page.last.as_deref())
            .text(&page.result_key)
            .opt_text(page.part.as_deref())
            .flag(page.owed)
            .opt_value(page.seam.as_ref())
            .flag(page.closing);
        self.write(key, record.into_bytes());
        Ok(())
    }

    pub(crate) fn held_page_close(
        &mut self,
        identity: &str,
        subscription: &str,
        closing: bool,
    ) -> Result<(), StorageError> {
        if let Some(page) = self.held_page_read(identity, subscription)? {
            self.held_record_write(identity, &RemoteHeldPage { closing, ..page })?;
        }
        Ok(())
    }

    pub(crate) fn held_page_delete(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let key = self.held_key(identity, subscription)?.into_bytes();
        self.delete(key);
        let prefix = self.prints_key(identity, subscription)?;
        let mut held = false;
        self.range(&prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        if held {
            let end = prefix.end();
            self.delete_range(prefix.into_bytes(), end);
        }
        Ok(())
    }

    /// Every page the identity holds, by subscription, without its prints.
    pub(crate) fn held_pages(
        &mut self,
        identity: &str,
    ) -> Result<Vec<RemoteHeldPage>, StorageError> {
        let prefix = self.scoped(Table::RemoteHeldPages, identity)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                out.push(Self::held_page_decode(fields.text()?, value)?);
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// The record of the page under `subscription`, if the store holds one, without its prints.
    pub(crate) fn held_page_read(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Option<RemoteHeldPage>, StorageError> {
        let key = self.held_key(identity, subscription)?.into_bytes();
        self.read(&key)?
            .map(|value| Self::held_page_decode(subscription.to_owned(), &value))
            .transpose()
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    pub(crate) fn held_prints(
        &self,
        identity: &str,
        subscription: &str,
    ) -> Result<std::sync::Arc<[RemotePrint]>, StorageError> {
        let prefix = self.prints_key(identity, subscription)?;
        let mut prints = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let mut values = Values::new(value);
                prints.push(RemotePrint {
                    print: fields.fixed(8)?.try_into().map_err(|_| print_corrupt())?,
                    table: values.text()?.into(),
                    id: values.text()?.into(),
                });
                Ok(true)
            },
        )?;
        Ok(prints.into())
    }

    fn held_page_decode(
        subscription: String,
        value: &[u8],
    ) -> Result<RemoteHeldPage, StorageError> {
        let mut values = Values::new(value);
        Ok(RemoteHeldPage {
            subscription,
            scope: values.text()?,
            function: values.text()?,
            args: values.value()?,
            position: values.text()?,
            answered: values.flag()?,
            cursor: values.opt_text()?,
            last: values.opt_text()?,
            result_key: values.text()?,
            prints: std::sync::Arc::from([]),
            part: values.opt_text()?,
            owed: values.flag()?,
            seam: values.opt_value()?,
            closing: values.flag()?,
        })
    }

    fn settled(&self, identity: &str) -> Result<Queue, StorageError> {
        Ok(self.queue(self.scoped(Table::RemoteSettled, identity)?))
    }

    fn settled_key(
        &self,
        identity: &str,
        at: i64,
        table: &str,
        hosted: &str,
    ) -> Result<Key, StorageError> {
        let key = self.scoped(Table::RemoteSettled, identity)?.int(at);
        Ok(self.table_named(key, table)?.packed(hosted))
    }

    fn settled_table_key(
        &self,
        identity: &str,
        table: &str,
        at: i64,
        hosted: &str,
    ) -> Result<Key, StorageError> {
        let key = self.scoped(Table::RemoteSettledTables, identity)?;
        Ok(self.table_named(key, table)?.int(at).packed(hosted))
    }

    fn settled_row_key(
        &self,
        identity: &str,
        table: &str,
        hosted: &str,
    ) -> Result<Key, StorageError> {
        let key = self.scoped(Table::RemoteSettledRows, identity)?;
        Ok(self.table_named(key, table)?.packed(hosted))
    }

    pub(crate) fn settled_write(
        &mut self,
        identity: &str,
        at: i64,
        table: &str,
        hosted: &str,
    ) -> Result<(), StorageError> {
        let row = self.settled_row_key(identity, table, hosted)?.into_bytes();
        if self.settled_row(&row)?.is_none_or(|newest| newest <= at) {
            self.write(row, Record::default().int(at).into_bytes());
        }
        let indexed = self
            .settled_table_key(identity, table, at, hosted)?
            .into_bytes();
        self.write(indexed, Vec::new());
        let key = self.settled_key(identity, at, table, hosted)?.into_bytes();
        let queue = self.settled(identity)?;
        self.queue_write(&queue, key, Vec::new())
    }

    pub(crate) fn settled_delete(
        &mut self,
        identity: &str,
        at: i64,
        table: &str,
        hosted: &str,
    ) -> Result<(), StorageError> {
        let row = self.settled_row_key(identity, table, hosted)?.into_bytes();
        if self.settled_row(&row)? == Some(at) {
            self.delete(row);
        }
        let indexed = self
            .settled_table_key(identity, table, at, hosted)?
            .into_bytes();
        self.delete(indexed);
        let key = self.settled_key(identity, at, table, hosted)?.into_bytes();
        let queue = self.settled(identity)?;
        self.queue_delete(&queue, key)
    }

    fn settled_row(&mut self, row: &[u8]) -> Result<Option<i64>, StorageError> {
        self.read(row)?
            .map(|value| Values::new(&value).int())
            .transpose()
    }

    /// The commit of the newest applied settlement's write of the row `hosted` awaiting release.
    pub(crate) fn settled_at(
        &mut self,
        identity: &str,
        table: &str,
        hosted: &str,
    ) -> Result<Option<i64>, StorageError> {
        let row = self.settled_row_key(identity, table, hosted)?.into_bytes();
        self.settled_row(&row)
    }

    /// The settled rows written at or before `through`, oldest first, at most `limit` of them.
    pub(crate) fn settled_through(
        &mut self,
        identity: &str,
        through: i64,
        limit: usize,
    ) -> Result<Vec<(i64, String, String)>, StorageError> {
        let queue = self.settled(identity)?;
        let keys = &*self;
        let mut out = Vec::new();
        self.queue_range(
            &queue,
            None,
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
                let at = fields.int()?;
                if at > through {
                    return Ok(false);
                }
                out.push((at, keys.table_of(&mut fields)?, fields.packed()?));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn settled_after(
        &mut self,
        identity: &str,
        table: &str,
        after: i64,
    ) -> Result<bool, StorageError> {
        let prefix = self.table_named(self.scoped(Table::RemoteSettledTables, identity)?, table)?;
        let mut found = false;
        self.range(&prefix, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            found = fields.int()? > after;
            Ok(false)
        })?;
        Ok(found)
    }

    /// Whether any settled row waits under `identity`.
    pub(crate) fn settled_any(&mut self, identity: &str) -> Result<bool, StorageError> {
        let queue = self.settled(identity)?;
        self.queue_held(&queue)
    }
}
