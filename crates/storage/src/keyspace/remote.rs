//! The remote replication state, per identity:
//!
//! - the queue: `[RemoteEnvelopes][identity][commit sequence]` → the mutation id of the push
//!   that commit queued (whose envelope its origin record holds), the wall time it was queued and
//!   its record's counter;
//! - pages: `[RemoteHeldPages][identity][subscription]` → one record a subscription: the page
//!   applied last (its receipt), the page staged over it (its attempt: the page, the page before
//!   it, the store instance that opened it, and whether it waits for a repull), each page id as its
//!   32 bytes, then, while the subscription is a held page, the scope entry it was opened for, its
//!   query and arguments, its position among the entry's pages and its own retained result;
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

/// The bytes of a page id: a SHA-256 in lowercase hex (`RemotePageReceipt::decode_id`).
const PAGE_ID: usize = 32;

fn page_bytes(page_id: &str) -> Result<[u8; PAGE_ID], StorageError> {
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let mut bytes = [0; PAGE_ID];
    if page_id.len() != 2 * PAGE_ID {
        return Err(invalid_page_id());
    }
    for (byte, [high, low]) in bytes.iter_mut().zip(page_id.as_bytes().as_chunks::<2>().0) {
        let (Some(high), Some(low)) = (digit(*high), digit(*low)) else {
            return Err(invalid_page_id());
        };
        *byte = high << 4 | low;
    }
    Ok(bytes)
}

fn page_id(bytes: &[u8; PAGE_ID]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(2 * PAGE_ID);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}

fn page_column(bytes: &[u8]) -> Result<[u8; PAGE_ID], StorageError> {
    bytes.try_into().map_err(|_| invalid_attempt())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn invalid_page_id() -> StorageError {
    StorageError::Unsatisfiable(
        "remote page receipt requires a lowercase SHA-256 page id".to_owned(),
    )
}

/// A page record's bytes: its receipt and attempt, then its held page's columns.
fn page_record_bytes(
    (receipt, attempt): (Option<&[u8; PAGE_ID]>, Option<&Attempted>),
    page: &[u8],
) -> Vec<u8> {
    let record = Record::with_capacity(page.len() + 2 * PAGE_ID + 24)
        .opt_bytes(receipt.map(<[u8; PAGE_ID]>::as_slice));
    let record = match attempt {
        Some(attempt) => record
            .flag(true)
            .bytes(&attempt.page)
            .opt_bytes(attempt.previous.as_ref().map(<[u8; PAGE_ID]>::as_slice))
            .bytes(&attempt.opened_by)
            .flag(attempt.ready),
        None => record.flag(false),
    };
    let mut bytes = record.into_bytes();
    bytes.extend_from_slice(page);
    bytes
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unattempted(why: &str) -> StorageError {
    StorageError::Unsatisfiable(why.to_owned())
}

/// docs/spec/sync/pages.yaml, Attempt
struct Attempted {
    page: [u8; PAGE_ID],
    previous: Option<[u8; PAGE_ID]>,
    opened_by: [u8; 16],
    ready: bool,
}

impl Attempted {
    fn named(&self, subscription: String) -> RemotePageAttempt {
        RemotePageAttempt {
            subscription,
            page_id: page_id(&self.page),
            previous_page_id: self.previous.as_ref().map(page_id),
            opened_by: self.opened_by,
            ready_to_repull: self.ready,
        }
    }
}

/// A subscription's page record: its receipt and attempt, and its held page's columns after
/// them, from `held`, none when they are empty.
struct PageRecord {
    receipt: Option<[u8; PAGE_ID]>,
    attempt: Option<Attempted>,
    bytes: Vec<u8>,
    held: usize,
}

impl PageRecord {
    fn header(
        values: &mut Values<'_>,
    ) -> Result<(Option<[u8; PAGE_ID]>, Option<Attempted>), StorageError> {
        let receipt = values.opt_bytes()?.map(page_column).transpose()?;
        let attempt = match values.opt_bytes()? {
            Some(page) => Some(Attempted {
                page: page_column(page)?,
                previous: values.opt_bytes()?.map(page_column).transpose()?,
                opened_by: values.bytes()?.try_into().map_err(|_| invalid_attempt())?,
                ready: values.flag()?,
            }),
            None => None,
        };
        Ok((receipt, attempt))
    }

    fn decode(bytes: Vec<u8>) -> Result<Self, StorageError> {
        let mut values = Values::new(&bytes);
        let (receipt, attempt) = Self::header(&mut values)?;
        let held = bytes.len() - values.remaining();
        Ok(Self {
            receipt,
            attempt,
            bytes,
            held,
        })
    }

    /// The attempt a stored record holds, reading nothing past it.
    fn attempted(bytes: &[u8]) -> Result<Option<Attempted>, StorageError> {
        Ok(Self::header(&mut Values::new(bytes))?.1)
    }

    /// The held page's columns of a stored record.
    fn skip(bytes: &[u8]) -> Result<&[u8], StorageError> {
        let mut values = Values::new(bytes);
        Self::header(&mut values)?;
        Ok(&bytes[bytes.len() - values.remaining()..])
    }

    fn page(&self) -> &[u8] {
        &self.bytes[self.held..]
    }

    fn held(&self, subscription: &str) -> Result<Option<RemoteHeldPage>, StorageError> {
        let page = self.page();
        if page.is_empty() {
            return Ok(None);
        }
        Keys::held_page_decode(subscription.to_owned(), page).map(Some)
    }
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

    fn page_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        self.keyed(Table::RemoteHeldPages, identity, &[subscription])
    }

    fn prints_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        self.keyed(Table::RemoteHeldPrints, identity, &[subscription])
    }

    fn page_record(
        &self,
        identity: &str,
        subscription: &str,
    ) -> Result<(Vec<u8>, Option<PageRecord>), StorageError> {
        let key = self.page_key(identity, subscription)?.into_bytes();
        let record = self.read(&key)?.map(PageRecord::decode).transpose()?;
        Ok((key, record))
    }

    /// Writes the record under `key`, or deletes it once it holds nothing.
    fn page_record_write(
        &mut self,
        key: Vec<u8>,
        header: (Option<&[u8; 32]>, Option<&Attempted>),
        page: &[u8],
    ) {
        if header.0.is_none() && header.1.is_none() && page.is_empty() {
            self.delete(key);
            return;
        }
        self.write(key, page_record_bytes(header, page));
    }

    /// What `subscription`'s record holds before its held page, read in place.
    fn page_header(
        &self,
        identity: &str,
        subscription: &str,
    ) -> Result<(Option<[u8; PAGE_ID]>, Option<Attempted>), StorageError> {
        let mut header = Ok((None, None));
        self.read_with(self.page_key(identity, subscription)?, &mut |stored| {
            header = PageRecord::header(&mut Values::new(stored));
        })?;
        header
    }

    /// Whether `subscription`'s record holds an attempt at `page_id` this store instance
    /// (`owner`) made and has not left to a repull, or, holding none, the receipt of `page_id`
    /// (docs/spec/sync/pages.yaml, Attempt).
    pub(crate) fn page_attempted(
        &self,
        identity: &str,
        subscription: &str,
        page_id: &str,
        owner: [u8; 16],
    ) -> Result<(), StorageError> {
        let page = page_bytes(page_id)?;
        match self.page_header(identity, subscription)? {
            (receipt, None) if receipt == Some(page) => Ok(()),
            (_, None) => Err(unattempted("remote page receipt has no durable attempt")),
            (_, Some(attempt)) if attempt.page != page => Err(unattempted(
                "remote page receipt does not match durable attempt",
            )),
            (_, Some(attempt)) if attempt.opened_by != owner => Err(unattempted(
                "remote page attempt belongs to a previous store instance",
            )),
            (_, Some(attempt)) if attempt.ready => Err(unattempted(
                "remote page attempt requires a newly staged page",
            )),
            (_, Some(_)) => Ok(()),
        }
    }

    /// The page id of the receipt `subscription`'s record holds, and its attempt.
    pub(crate) fn page_state(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(Option<String>, Option<RemotePageAttempt>), StorageError> {
        let (receipt, attempt) = self.page_header(identity, subscription)?;
        Ok((
            receipt.as_ref().map(page_id),
            attempt.map(|attempt| attempt.named(subscription.to_owned())),
        ))
    }

    /// Takes the receipt and attempt of `subscription` out of its record, keeping its held page.
    pub(crate) fn page_forget(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let (key, record) = self.page_record(identity, subscription)?;
        if let Some(record) = record
            && (record.receipt.is_some() || record.attempt.is_some())
        {
            self.page_record_write(key, (None, None), record.page());
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Attempt
    pub(crate) fn page_attempt_write(
        &mut self,
        identity: &str,
        attempt: &RemotePageAttempt,
    ) -> Result<(), StorageError> {
        let attempted = Attempted {
            page: page_bytes(&attempt.page_id)?,
            previous: attempt
                .previous_page_id
                .as_deref()
                .map(page_bytes)
                .transpose()?,
            opened_by: attempt.opened_by,
            ready: attempt.ready_to_repull,
        };
        let key = self.page_key(identity, &attempt.subscription)?.into_bytes();
        let mut written = Ok(None);
        self.read_with(&key, &mut |stored| {
            let mut values = Values::new(stored);
            written = PageRecord::header(&mut values).map(|(receipt, _)| {
                let page = stored
                    .get(stored.len() - values.remaining()..)
                    .unwrap_or_default();
                Some(page_record_bytes(
                    (receipt.as_ref(), Some(&attempted)),
                    page,
                ))
            });
        })?;
        let written = written?.unwrap_or_else(|| page_record_bytes((None, Some(&attempted)), &[]));
        self.write(key, written);
        Ok(())
    }

    pub(crate) fn page_attempt_delete(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let (key, record) = self.page_record(identity, subscription)?;
        if let Some(record) = record
            && record.attempt.is_some()
        {
            self.page_record_write(key, (record.receipt.as_ref(), None), record.page());
        }
        Ok(())
    }

    /// Up to `limit` attempts after `after`, by subscription: each page record is read, as a
    /// reopened store reads every one anyway (docs/spec/sync/pages.yaml, `CatchUp`).
    pub(crate) fn page_attempts(
        &mut self,
        identity: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RemotePageAttempt>, StorageError> {
        let prefix = self.scoped(Table::RemoteHeldPages, identity)?;
        let after = after.map(|after| prefix.clone().text(after).into_bytes());
        let mut out = Vec::new();
        self.range(
            prefix,
            after.as_deref(),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                if let Some(attempt) = PageRecord::attempted(value)? {
                    out.push(attempt.named(fields.text()?));
                }
                Ok(out.len() < limit)
            },
        )?;
        Ok(out)
    }

    /// docs/spec/sync/pages.yaml, Untaken: the held page's record, its receipt `page_id` and its
    /// prints (Unchanged), in one write that takes its attempt with it (Attempt).
    pub(crate) fn held_page_land(
        &mut self,
        identity: &str,
        page: &RemoteHeldPage,
        page_id: &str,
        over: Option<&[RemotePrint]>,
    ) -> Result<(), StorageError> {
        let sorted = |prints: &[RemotePrint]| {
            prints.is_sorted_by(|before, after| before.print < after.print)
        };
        if !sorted(&page.prints) || !over.is_none_or(sorted) {
            return Err(prints_unordered());
        }
        let receipt = page_bytes(page_id)?;
        let key = self.page_key(identity, &page.subscription)?.into_bytes();
        self.page_record_write(key, (Some(&receipt), None), &Self::held_page_encode(page));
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

    fn held_page_encode(page: &RemoteHeldPage) -> Vec<u8> {
        Record::default()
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
            .flag(page.closing)
            .into_bytes()
    }

    pub(crate) fn held_page_close(
        &mut self,
        identity: &str,
        subscription: &str,
        closing: bool,
    ) -> Result<(), StorageError> {
        let (key, record) = self.page_record(identity, subscription)?;
        let Some(record) = record else {
            return Ok(());
        };
        if let Some(page) = record.held(subscription)? {
            let held = Self::held_page_encode(&RemoteHeldPage { closing, ..page });
            self.page_record_write(
                key,
                (record.receipt.as_ref(), record.attempt.as_ref()),
                &held,
            );
        }
        Ok(())
    }

    /// Takes the held page and its prints out of `subscription`'s record, keeping its receipt and
    /// attempt: the page it held, without its prints.
    pub(crate) fn held_page_delete(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Option<RemoteHeldPage>, StorageError> {
        let (key, record) = self.page_record(identity, subscription)?;
        let mut held = None;
        if let Some(record) = record {
            held = record.held(subscription)?;
            if held.is_some() {
                self.page_record_write(
                    key,
                    (record.receipt.as_ref(), record.attempt.as_ref()),
                    &[],
                );
            }
        }
        self.prints_delete(identity, subscription)?;
        Ok(held)
    }

    /// Takes every part of `subscription`'s record and its prints out of the store.
    pub(crate) fn page_delete(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let key = self.page_key(identity, subscription)?.into_bytes();
        self.delete(key);
        self.prints_delete(identity, subscription)
    }

    fn prints_delete(&mut self, identity: &str, subscription: &str) -> Result<(), StorageError> {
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
                let page = PageRecord::skip(value)?;
                if !page.is_empty() {
                    out.push(Self::held_page_decode(fields.text()?, page)?);
                }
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
        let (_, record) = self.page_record(identity, subscription)?;
        record.map_or(Ok(None), |record| record.held(subscription))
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
