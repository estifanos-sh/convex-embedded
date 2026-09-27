//! The remote replication state, per identity:
//!
//! - watermarks: `[Remote][identity][watermark]` → the commit sequence, the cursor (or a queued
//!   push envelope) and the update time;
//! - page receipts: `[RemotePageReceipts][identity][subscription]` → the page applied last;
//! - page attempts: `[RemotePageAttempts][identity][subscription]` → the page staged, the page
//!   before it, the store instance that opened it, and whether it waits for a repull.

use super::key::{Fields, Key};
use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;
use crate::types::RemotePageAttempt;

/// One watermark row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Watermark {
    pub(crate) commit_seq: i64,
    pub(crate) cursor: Option<String>,
    pub(crate) updated_time: i64,
}

impl Watermark {
    fn encode(&self) -> Vec<u8> {
        Record::default()
            .int(self.commit_seq)
            .opt_text(self.cursor.as_deref())
            .int(self.updated_time)
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        Ok(Self {
            commit_seq: values.int()?,
            cursor: values.opt_text()?,
            updated_time: values.int()?,
        })
    }
}

/// A queued push envelope: its watermark, the envelope, and its commit sequence.
pub(crate) struct Envelope {
    pub(crate) watermark: String,
    pub(crate) cursor: String,
    pub(crate) commit_seq: i64,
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
    fn watermark_key(&self, identity: &str, watermark: &str) -> Key {
        self.table(Table::Remote).text(identity).text(watermark)
    }

    pub(crate) fn remote_read(
        &mut self,
        identity: &str,
        watermark: &str,
    ) -> Result<Option<Watermark>, StorageError> {
        let key = self.watermark_key(identity, watermark);
        self.read(key.as_bytes())?
            .map(|bytes| Watermark::decode(&bytes))
            .transpose()
    }

    pub(crate) fn remote_write(&mut self, identity: &str, watermark: &str, row: &Watermark) {
        let key = self.watermark_key(identity, watermark).into_bytes();
        self.write(key, row.encode());
    }

    pub(crate) fn remote_delete(&mut self, identity: &str, watermark: &str) {
        let key = self.watermark_key(identity, watermark).into_bytes();
        self.delete(key);
    }

    /// Hands each watermark starting with `prefix` to `visit`, in watermark order.
    fn remote_prefixed(
        &mut self,
        identity: &str,
        prefix: &str,
        visit: &mut dyn FnMut(String, Watermark) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        let range = self
            .table(Table::Remote)
            .text(identity)
            .fixed(prefix.as_bytes());
        self.range(
            &range,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields: Fields<'_>, value| {
                let mut watermark = prefix.to_owned();
                watermark.push_str(&fields.text()?);
                visit(watermark, Watermark::decode(value)?)?;
                Ok(true)
            },
        )
    }

    /// Every watermark starting with `prefix` that holds a cursor, by commit sequence and then
    /// watermark.
    pub(crate) fn remote_envelopes(
        &mut self,
        identity: &str,
        prefix: &str,
    ) -> Result<Vec<Envelope>, StorageError> {
        let mut out = Vec::new();
        self.remote_prefixed(identity, prefix, &mut |watermark, row| {
            if let Some(cursor) = row.cursor {
                out.push(Envelope {
                    watermark,
                    cursor,
                    commit_seq: row.commit_seq,
                });
            }
            Ok(())
        })?;
        out.sort_by(|left, right| {
            (left.commit_seq, &left.watermark).cmp(&(right.commit_seq, &right.watermark))
        });
        Ok(out)
    }

    /// How many watermarks starting with `prefix` hold a cursor.
    pub(crate) fn remote_pending(
        &mut self,
        identity: &str,
        prefix: &str,
    ) -> Result<usize, StorageError> {
        let mut count = 0;
        self.remote_prefixed(identity, prefix, &mut |_, row| {
            count += usize::from(row.cursor.is_some());
            Ok(())
        })?;
        Ok(count)
    }

    /// The highest commit sequence a watermark starting with `prefix` holds, or 0.
    pub(crate) fn remote_seq_high(
        &mut self,
        identity: &str,
        prefix: &str,
    ) -> Result<i64, StorageError> {
        let mut high = 0;
        self.remote_prefixed(identity, prefix, &mut |_, row| {
            high = high.max(row.commit_seq);
            Ok(())
        })?;
        Ok(high)
    }

    fn receipt_key(&self, identity: &str, subscription: &str) -> Key {
        self.table(Table::RemotePageReceipts)
            .text(identity)
            .text(subscription)
    }

    /// The page id of the receipt `subscription` holds.
    pub(crate) fn page_receipt_read(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Option<String>, StorageError> {
        let key = self.receipt_key(identity, subscription);
        self.read(key.as_bytes())?
            .map(|bytes| Values::new(&bytes).text())
            .transpose()
    }

    pub(crate) fn page_receipt_write(&mut self, identity: &str, subscription: &str, page_id: &str) {
        let key = self.receipt_key(identity, subscription).into_bytes();
        self.write(key, Record::default().text(page_id).into_bytes());
    }

    pub(crate) fn page_receipt_delete(&mut self, identity: &str, subscription: &str) {
        let key = self.receipt_key(identity, subscription).into_bytes();
        self.delete(key);
    }

    fn attempt_key(&self, identity: &str, subscription: &str) -> Key {
        self.table(Table::RemotePageAttempts)
            .text(identity)
            .text(subscription)
    }

    pub(crate) fn page_attempt_read(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Option<RemotePageAttempt>, StorageError> {
        let key = self.attempt_key(identity, subscription);
        self.read(key.as_bytes())?
            .map(|bytes| attempt_decode(subscription.to_owned(), &bytes))
            .transpose()
    }

    pub(crate) fn page_attempt_write(&mut self, identity: &str, attempt: &RemotePageAttempt) {
        let key = self
            .attempt_key(identity, &attempt.subscription)
            .into_bytes();
        let record = Record::default()
            .text(&attempt.page_id)
            .opt_text(attempt.previous_page_id.as_deref())
            .bytes(&attempt.opened_by)
            .flag(attempt.ready_to_repull);
        self.write(key, record.into_bytes());
    }

    pub(crate) fn page_attempt_delete(&mut self, identity: &str, subscription: &str) {
        let key = self.attempt_key(identity, subscription).into_bytes();
        self.delete(key);
    }

    /// Up to `limit` attempts after `after`, by subscription.
    pub(crate) fn page_attempts(
        &mut self,
        identity: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RemotePageAttempt>, StorageError> {
        let prefix = self.table(Table::RemotePageAttempts).text(identity);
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

    /// The first attempt, by subscription, whose page no receipt records.
    pub(crate) fn page_attempt_unresolved(
        &mut self,
        identity: &str,
    ) -> Result<Option<RemotePageAttempt>, StorageError> {
        for attempt in self.page_attempts(identity, None, usize::MAX)? {
            if self
                .page_receipt_read(identity, &attempt.subscription)?
                .as_deref()
                != Some(attempt.page_id.as_str())
            {
                return Ok(Some(attempt));
            }
        }
        Ok(None)
    }
}
