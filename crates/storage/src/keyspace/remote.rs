//! The remote replication state, per identity:
//!
//! - watermarks: `[Remote][identity][watermark]` → the commit sequence, whether it names a queued
//!   push (whose envelope its origin record holds) and the update time;
//! - page receipts: `[RemotePageReceipts][identity][subscription]` → the page applied last;
//! - page attempts: `[RemotePageAttempts][identity][subscription]` → the page staged, the page
//!   before it, the store instance that opened it, and whether it waits for a repull;
//! - held pages: `[RemoteHeldPages][identity][subscription]` → the scope entry a row-sync page
//!   was opened for, its query and arguments, its position among the entry's pages, its own
//!   retained result, and the epoch it was opened at;
//! - settled rows: `[RemoteSettled][identity][at][table][hosted id]` → nothing: a row an applied
//!   settlement wrote at the deployment's `at` (microseconds), until a held query lists it or
//!   every held page has answered at or after `at` without it.

use super::counts::Count;
use super::fronts::Queue;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{RemoteHeldPage, RemotePageAttempt};

/// One watermark row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Watermark {
    pub(crate) commit_seq: i64,
    pub(crate) queued: bool,
    pub(crate) updated_time: i64,
}

impl Watermark {
    fn encode(&self) -> Vec<u8> {
        Record::default()
            .int(self.commit_seq)
            .flag(self.queued)
            .int(self.updated_time)
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            commit_seq: values.int()?,
            queued: values.flag()?,
            updated_time: values.int()?,
        })
    }
}

#[cold]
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
    fn watermark_key(&self, identity: &str, watermark: &str) -> Result<Key, StorageError> {
        Ok(self.scoped(Table::Remote, identity)?.packed(watermark))
    }

    pub(crate) fn remote_read(
        &mut self,
        identity: &str,
        watermark: &str,
    ) -> Result<Option<Watermark>, StorageError> {
        let key = self.watermark_key(identity, watermark)?;
        self.read(key.as_bytes())?
            .map(|bytes| Watermark::decode(&bytes))
            .transpose()
    }

    /// Writes a watermark; a queued push's is indexed by its commit sequence.
    pub(crate) fn remote_write(
        &mut self,
        identity: &str,
        watermark: &str,
        row: &Watermark,
    ) -> Result<(), StorageError> {
        self.remote_delete(identity, watermark)?;
        if row.queued {
            let entry = self.envelope_key(identity, row.commit_seq, watermark)?;
            let queue = self.envelopes(identity)?;
            self.queue_write(&queue, entry, Vec::new())?;
            self.count_add(identity, Count::Envelopes, 1)?;
        }
        let key = self.watermark_key(identity, watermark)?.into_bytes();
        self.write(key, row.encode());
        Ok(())
    }

    pub(crate) fn remote_delete(
        &mut self,
        identity: &str,
        watermark: &str,
    ) -> Result<(), StorageError> {
        if let Some(held) = self.remote_read(identity, watermark)? {
            if held.queued {
                let entry = self.envelope_key(identity, held.commit_seq, watermark)?;
                let queue = self.envelopes(identity)?;
                self.queue_delete(&queue, entry)?;
                self.count_add(identity, Count::Envelopes, -1)?;
            }
        }
        let key = self.watermark_key(identity, watermark)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    fn envelopes(&self, identity: &str) -> Result<Queue, StorageError> {
        Ok(self.queue(self.scoped(Table::RemoteEnvelopes, identity)?))
    }

    fn envelope_key(
        &self,
        identity: &str,
        commit_seq: i64,
        watermark: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .scoped(Table::RemoteEnvelopes, identity)?
            .ordinal(commit_seq.cast_unsigned())
            .packed(watermark)
            .into_bytes())
    }

    /// The watermarks of the first `limit` queued pushes, by commit sequence and then watermark.
    pub(crate) fn remote_queued(
        &mut self,
        identity: &str,
        after: Option<(i64, &str)>,
        limit: usize,
    ) -> Result<Vec<String>, StorageError> {
        let queue = self.envelopes(identity)?;
        let after = after
            .map(|(commit_seq, watermark)| self.envelope_key(identity, commit_seq, watermark))
            .transpose()?;
        let mut watermarks = Vec::new();
        self.queue_range(
            &queue,
            after.as_deref(),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, _| {
                fields.ordinal()?;
                watermarks.push(fields.packed()?);
                Ok(true)
            },
        )?;
        Ok(watermarks)
    }

    /// The watermark of the first queued push past commit sequence `commit_seq`.
    pub(crate) fn remote_past(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<Option<String>, StorageError> {
        let queue = self.envelopes(identity)?;
        // Every entry of a later sequence extends this key, and every entry of one at or below it
        // orders before it.
        let after = self
            .scoped(Table::RemoteEnvelopes, identity)?
            .ordinal(commit_seq.saturating_add(1).cast_unsigned())
            .into_bytes();
        let mut past = None;
        self.queue_range(
            &queue,
            Some(&after),
            lsm::Order::Asc,
            1,
            &mut |mut fields, _| {
                fields.ordinal()?;
                past = Some(fields.packed()?);
                Ok(false)
            },
        )?;
        Ok(past)
    }

    /// The wall time the first queued push by commit sequence was queued at.
    pub(crate) fn remote_oldest(&mut self, identity: &str) -> Result<Option<i64>, StorageError> {
        let Some(watermark) = self.remote_queued(identity, None, 1)?.pop() else {
            return Ok(None);
        };
        Ok(self
            .remote_read(identity, &watermark)?
            .map(|row| row.updated_time))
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
        self.read(key.as_bytes())?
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
        self.read(key?.as_bytes())?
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
            &prefix,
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

    pub(crate) fn held_page_write(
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
            .int(page.epoch)
            .text(&page.result_key)
            .opt_int(page.base);
        self.write(key, record.into_bytes());
        Ok(())
    }

    pub(crate) fn held_page_delete(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let key = self.held_key(identity, subscription)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    /// Every page the identity holds, by subscription.
    pub(crate) fn held_pages(
        &mut self,
        identity: &str,
    ) -> Result<Vec<RemoteHeldPage>, StorageError> {
        let prefix = self.scoped(Table::RemoteHeldPages, identity)?;
        let mut out = Vec::new();
        self.range(
            &prefix,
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

    /// The page the identity holds under `subscription`, if it holds one.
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
            epoch: values.int()?,
            result_key: values.text()?,
            base: values.opt_int()?,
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

    pub(crate) fn settled_write(
        &mut self,
        identity: &str,
        at: i64,
        table: &str,
        hosted: &str,
    ) -> Result<(), StorageError> {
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
        let key = self.settled_key(identity, at, table, hosted)?.into_bytes();
        let queue = self.settled(identity)?;
        self.queue_delete(&queue, key)
    }

    /// The settled rows written strictly before `through`, oldest first, at most `limit` of them.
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
                if at >= through {
                    return Ok(false);
                }
                out.push((at, keys.table_of(&mut fields)?, fields.packed()?));
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Whether any settled row waits under `identity`.
    pub(crate) fn settled_any(&mut self, identity: &str) -> Result<bool, StorageError> {
        let queue = self.settled(identity)?;
        self.queue_held(&queue)
    }
}
