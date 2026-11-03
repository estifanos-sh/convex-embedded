//! The remote replication state, per identity:
//!
//! - watermarks: `[Remote][identity][watermark]` → the commit sequence, whether it names a queued
//!   push (whose envelope its origin record holds) and the update time;
//! - page receipts: `[RemotePageReceipts][identity][subscription]` → the page applied last;
//! - page attempts: `[RemotePageAttempts][identity][subscription]` → the page staged, the page
//!   before it, the store instance that opened it, and whether it waits for a repull;
//! - held pages: `[RemoteHeldPages][identity][subscription]` → the scope entry a row-sync page
//!   was opened for, its query and arguments, its position among the entry's pages, its own
//!   retained result, and the era it was opened at;
//! - held prints: `[RemoteHeldPrints][identity][subscription][fingerprint]` → the table and id
//!   of each row a held page holds (docs/spec/sync/pages.yaml, Fingerprint), so a change writes
//!   only the rows whose fingerprint it changes;
//! - holds: `[RemoteHolds][identity][token]` → the era and the registration of a staged read's
//!   hold, until its answer names the pages the read staged under `token`;
//! - settled rows: `[RemoteSettled][identity][at][table][hosted id]` → nothing: a row an applied
//!   settlement wrote at the deployment's `at` (microseconds), until a held query lists it or
//!   every held page has answered at or after `at` without it;
//! - settled rows by row: `[RemoteSettledRows][identity][table][hosted id]` → the newest `at` the
//!   row waits under in `RemoteSettled`, so the device's own write is found by its row.

use super::counts::Count;
use super::fronts::Queue;
use super::key::Key;
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::{RemoteHeldPage, RemoteHold, RemotePageAttempt, RemotePrint};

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
fn print_corrupt() -> StorageError {
    StorageError::IncompatibleStore("a held page's fingerprint is not 8 bytes".to_owned())
}

#[cold]
#[inline(never)]
fn prints_unordered() -> StorageError {
    StorageError::Unsatisfiable("a held page's fingerprints are not in order".to_owned())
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
        self.read(key)?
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
            let size = |text: &str| value::Writer::width(text.len() as u64) + text.len();
            let record = Record::with_capacity(size(&print.table) + size(&print.id))
                .text(&print.table)
                .text(&print.id);
            keys.write(key(&print.print), record.into_bytes());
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
            .int(page.era)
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
    ) -> Result<(), StorageError> {
        if let Some(page) = self.held_page_read(identity, subscription)? {
            self.held_record_write(
                identity,
                &RemoteHeldPage {
                    closing: true,
                    ..page
                },
            )?;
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

    /// Every page the identity holds, by subscription.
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
        for page in &mut out {
            page.prints = self.held_prints(identity, &page.subscription)?;
        }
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
    fn held_prints(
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
            era: values.int()?,
            result_key: values.text()?,
            prints: std::sync::Arc::from([]),
            part: values.opt_text()?,
            owed: values.flag()?,
            seam: values.opt_value()?,
            closing: values.flag()?,
        })
    }

    fn remote_hold_key(&self, identity: &str, token: &str) -> Result<Key, StorageError> {
        self.keyed(Table::RemoteHolds, identity, &[token])
    }

    pub(crate) fn remote_hold_write(
        &mut self,
        identity: &str,
        hold: &RemoteHold,
    ) -> Result<(), StorageError> {
        let key = self.remote_hold_key(identity, &hold.token)?.into_bytes();
        let record = Record::default().int(hold.era).value(&hold.registration);
        self.write(key, record.into_bytes());
        Ok(())
    }

    pub(crate) fn remote_hold_delete(
        &mut self,
        identity: &str,
        token: &str,
    ) -> Result<(), StorageError> {
        let key = self.remote_hold_key(identity, token)?.into_bytes();
        self.delete(key);
        Ok(())
    }

    /// Every hold the identity has yet to see answered, by token.
    pub(crate) fn remote_holds(&mut self, identity: &str) -> Result<Vec<RemoteHold>, StorageError> {
        let prefix = self.scoped(Table::RemoteHolds, identity)?;
        let mut out = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let token = fields.text()?;
                let mut values = Values::new(value);
                out.push(RemoteHold {
                    token,
                    era: values.int()?,
                    registration: values.value()?,
                });
                Ok(true)
            },
        )?;
        Ok(out)
    }

    /// Moves what the page staged under `from` holds to the subscription `to`: its record, rows,
    /// files, receipt and attempt. A page the store does not hold under `from` moves nothing.
    pub(crate) fn held_page_rename(
        &mut self,
        identity: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        let Some(mut page) = self.held_page_read(identity, from)? else {
            return Ok(());
        };
        page.prints = self.held_prints(identity, from)?;
        self.held_page_delete(identity, from)?;
        self.held_page_write(
            identity,
            &RemoteHeldPage {
                subscription: to.to_owned(),
                ..page
            },
            None,
        )?;
        self.membership_rename(identity, from, to)?;
        for (member, file) in self.file_holdings(identity, from)? {
            self.file_holder_delete(identity, from, &member, &file)?;
            self.file_holder_write(identity, to, &member, &file)?;
        }
        if let Some(receipt) = self.page_receipt_read(identity, from)? {
            self.page_receipt_delete(identity, from)?;
            self.page_receipt_write(identity, to, &receipt)?;
        }
        if let Some(attempt) = self.page_attempt_read(identity, from)? {
            self.page_attempt_delete(identity, from)?;
            self.page_attempt_write(
                identity,
                &RemotePageAttempt {
                    subscription: to.to_owned(),
                    ..attempt
                },
            )?;
        }
        Ok(())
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
        let key = self.settled_key(identity, at, table, hosted)?.into_bytes();
        let queue = self.settled(identity)?;
        self.queue_delete(&queue, key)
    }

    fn settled_row(&mut self, row: &[u8]) -> Result<Option<i64>, StorageError> {
        self.read(row)?
            .map(|value| Values::new(&value).int())
            .transpose()
    }

    /// Whether an applied settlement's write of the row `hosted` waits to be released.
    pub(crate) fn settled_holds(
        &mut self,
        identity: &str,
        table: &str,
        hosted: &str,
    ) -> Result<bool, StorageError> {
        let row = self.settled_row_key(identity, table, hosted)?.into_bytes();
        Ok(self.settled_row(&row)?.is_some())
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

    /// Whether any settled row waits under `identity`.
    pub(crate) fn settled_any(&mut self, identity: &str) -> Result<bool, StorageError> {
        let queue = self.settled(identity)?;
        self.queue_held(&queue)
    }
}
