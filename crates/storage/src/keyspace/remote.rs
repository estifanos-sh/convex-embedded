//! docs/spec/storage/layout.md, `RemoteKeys`

use std::ops::Bound;

use rustc_hash::FxHashSet;

use super::Keys;
use super::counts::Count;
use super::fronts::Queue;
use super::key::Key;
use super::marks::Mark;
use super::record::{Record, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::types::{Attempt, RemoteHeldPage, RemoteMember, RemotePageAttempt, RemotePrint};

/// docs/spec/sync/push.yaml, Queued
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Header {
    pub(crate) mutation_id: String,
    pub(crate) updated_time: i64,
    pub(crate) counter: u64,
}

impl Header {
    fn columns(record: Record, mutation_id: &str, updated_time: i64, counter: u64) -> Record {
        record
            .text(mutation_id)
            .int(updated_time)
            .int(counter.cast_signed())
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
    StorageError::corrupt(
        "a held page record",
        "a held page's fingerprint is not 8 bytes".to_owned(),
    )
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
    StorageError::corrupt(
        "a held page record",
        "invalid remote page attempt".to_owned(),
    )
}

/// docs/spec/sync/pages.yaml, Fingerprint
fn printed(prints: &[RemotePrint], print: &RemotePrint) -> bool {
    prints
        .binary_search_by(|held| held.print.cmp(&print.print))
        .is_ok()
}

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

fn page_record_bytes(lead: &Lead, page: &[u8]) -> Vec<u8> {
    let record = Record::with_capacity(page.len() + 2 * PAGE_ID + 24)
        .opt_int(lead.ordinal.map(u64::cast_signed))
        .opt_bytes(lead.receipt.as_ref().map(<[u8; PAGE_ID]>::as_slice));
    let record = match &lead.attempt {
        Some(attempt) => record
            .flag(true)
            .bytes(&attempt.page)
            .opt_bytes(attempt.previous.as_ref().map(<[u8; PAGE_ID]>::as_slice))
            .opt_bytes(match &attempt.state {
                Attempt::Staged { by } => Some(by.as_slice()),
                Attempt::Repull => None,
            }),
        None => record.flag(false),
    };
    let mut bytes = record.into_bytes();
    bytes.extend_from_slice(page);
    bytes
}

/// docs/spec/sync/pages.yaml, Attempt
struct Attempted {
    page: [u8; PAGE_ID],
    previous: Option<[u8; PAGE_ID]>,
    state: Attempt,
}

impl Attempted {
    fn named(&self, subscription: String) -> RemotePageAttempt {
        RemotePageAttempt {
            subscription,
            page_id: page_id(&self.page),
            previous_page_id: self.previous.as_ref().map(page_id),
            state: self.state,
        }
    }
}

/// docs/spec/storage/layout.md, Pages
#[derive(Default)]
pub(super) struct Lead {
    pub(super) ordinal: Option<u64>,
    receipt: Option<[u8; PAGE_ID]>,
    attempt: Option<Attempted>,
}

impl Lead {
    fn decode(values: &mut Values<'_>) -> Result<Self, StorageError> {
        let ordinal = values
            .opt_int()?
            .map(|ordinal| u64::try_from(ordinal).map_err(|_| super::memberships::unnumbered()))
            .transpose()?;
        let receipt = values.opt_bytes()?.map(page_column).transpose()?;
        let attempt = match values.opt_bytes()? {
            Some(page) => Some(Attempted {
                page: page_column(page)?,
                previous: values.opt_bytes()?.map(page_column).transpose()?,
                state: match values.opt_bytes()? {
                    Some(by) => Attempt::Staged {
                        by: by.try_into().map_err(|_| invalid_attempt())?,
                    },
                    None => Attempt::Repull,
                },
            }),
            None => None,
        };
        Ok(Self {
            ordinal,
            receipt,
            attempt,
        })
    }

    pub(super) fn ordinal_only(ordinal: u64) -> Vec<u8> {
        page_record_bytes(
            &Self {
                ordinal: Some(ordinal),
                ..Self::default()
            },
            &[],
        )
    }

    const fn empty(&self) -> bool {
        self.ordinal.is_none() && self.receipt.is_none() && self.attempt.is_none()
    }
}

/// docs/spec/storage/layout.md, Pages
struct PageRecord {
    lead: Lead,
    bytes: Vec<u8>,
    held: usize,
}

impl PageRecord {
    fn decode(bytes: Vec<u8>) -> Result<Self, StorageError> {
        let mut values = Values::new(&bytes);
        let lead = Lead::decode(&mut values)?;
        let held = bytes.len() - values.remaining();
        Ok(Self { lead, bytes, held })
    }

    fn attempted(bytes: &[u8]) -> Result<Option<Attempted>, StorageError> {
        Ok(Lead::decode(&mut Values::new(bytes))?.attempt)
    }

    fn skip(bytes: &[u8]) -> Result<&[u8], StorageError> {
        let mut values = Values::new(bytes);
        Lead::decode(&mut values)?;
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

    pub(crate) fn remote_read(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<Option<Header>, StorageError> {
        let key = self.envelope_key(identity, commit_seq)?;
        self.decoded(key, Header::decode)
    }

    pub(crate) fn remote_queues(
        &mut self,
        identity: &str,
        commit_seq: i64,
        mutation_id: &str,
    ) -> Result<Option<bool>, StorageError> {
        let key = self.envelope_key(identity, commit_seq)?;
        self.decoded(key, |bytes| {
            Ok(Values::new(bytes).text_ref()? == mutation_id)
        })
    }

    pub(crate) fn remote_write(
        &mut self,
        identity: &str,
        commit_seq: i64,
        mutation_id: &str,
        (updated_time, counter): (i64, u64),
    ) -> Result<(), StorageError> {
        let entry = self.envelope_key(identity, commit_seq)?;
        let queue = self.envelopes(identity)?;
        self.queue_write(&queue, entry, &|record| {
            Header::columns(record, mutation_id, updated_time, counter)
        })?;
        self.queue_done(queue);
        self.count_add(identity, Count::Envelopes, 1)
    }

    pub(crate) fn remote_delete(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<(), StorageError> {
        let entry = self.envelope_key(identity, commit_seq)?;
        if !self.holds(&entry)? {
            self.done(entry.into());
            return Ok(());
        }
        let queue = self.envelopes(identity)?;
        let last = if self.remote_pending(identity)? > 1 {
            let last =
                entry > self.queue_front(&queue)? && !self.queue_past_held(&queue, &entry)?;
            self.queue_delete(&queue, entry)?;
            last
        } else {
            self.queue_emptied(&queue, entry);
            true
        };
        self.queue_done(queue);
        // docs/spec/storage/layout.md, Queue
        if last && self.mark_read(Mark::CommitSeq, identity)? < Some(commit_seq.cast_unsigned()) {
            self.mark_write(Mark::CommitSeq, identity, commit_seq.cast_unsigned())?;
        }
        self.count_add(identity, Count::Envelopes, -1)
    }

    pub(crate) fn remote_queued(
        &mut self,
        identity: &str,
        from: Bound<i64>,
        limit: usize,
    ) -> Result<Vec<(i64, String)>, StorageError> {
        let queue = self.envelopes(identity)?;
        let from = match from {
            Bound::Included(commit_seq) => {
                Bound::Included(self.envelope_key(identity, commit_seq)?)
            }
            Bound::Excluded(commit_seq) => {
                Bound::Excluded(self.envelope_key(identity, commit_seq)?)
            }
            Bound::Unbounded => Bound::Unbounded,
        };
        let mut queued = Vec::new();
        let ranged = self.queue_range_from(
            &queue,
            from.as_ref().map(Vec::as_slice),
            lsm::Order::Asc,
            limit,
            &mut |mut fields, value| {
                let commit_seq = fields.ordinal()?.cast_signed();
                queued.push((commit_seq, Header::decode(value)?.mutation_id));
                Ok(true)
            },
        );
        let key = match from {
            Bound::Included(key) | Bound::Excluded(key) => Some(key),
            Bound::Unbounded => None,
        };
        self.queue_after_done(queue, key);
        ranged?;
        Ok(queued)
    }

    fn remote_first(
        &mut self,
        identity: &str,
        at: i64,
    ) -> Result<Option<(i64, Header)>, StorageError> {
        let queue = self.envelopes(identity)?;
        let after = (at > 0)
            .then(|| self.envelope_key(identity, at - 1))
            .transpose()?;
        let mut first = None;
        let ranged = self.queue_range(
            &queue,
            after.as_deref(),
            lsm::Order::Asc,
            1,
            &mut |mut fields, value| {
                first = Some((fields.ordinal()?.cast_signed(), Header::decode(value)?));
                Ok(false)
            },
        );
        self.queue_after_done(queue, after);
        ranged?;
        Ok(first)
    }

    /// docs/spec/principles.yaml, Cost
    pub(crate) fn remote_counter(
        &mut self,
        identity: &str,
        (from, through): (i64, i64),
        counter: u64,
    ) -> Result<Option<String>, StorageError> {
        let mut seek = |at: i64| -> Result<Option<(i64, Header)>, StorageError> {
            Ok(self
                .remote_first(identity, at)?
                .filter(|(seq, header)| *seq <= through && header.counter <= counter))
        };
        let Some(mut best) = seek(from)? else {
            return Ok(None);
        };
        let mut step: i64 = 1;
        let mut hi = loop {
            let probe = best.0.saturating_add(step);
            if probe > through {
                break through;
            }
            match seek(probe)? {
                Some(found) => {
                    best = found;
                    step = step.saturating_mul(2);
                }
                None => break probe - 1,
            }
        };
        let mut lo = best.0.saturating_add(1);
        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            match seek(mid)? {
                Some(found) if found.0 <= hi => {
                    lo = found.0.saturating_add(1);
                    best = found;
                }
                _ => hi = mid - 1,
            }
        }
        Ok((best.1.counter == counter).then_some(best.1.mutation_id))
    }

    pub(crate) fn remote_front(
        &mut self,
        identity: &str,
        after: Option<i64>,
    ) -> Result<Option<u64>, StorageError> {
        let queue = self.envelopes(identity)?;
        let after = after
            .map(|commit_seq| self.envelope_key(identity, commit_seq))
            .transpose()?;
        let mut front = None;
        let ranged = self.queue_range(
            &queue,
            after.as_deref(),
            lsm::Order::Asc,
            1,
            &mut |_, value| {
                front = Some(Header::decode(value)?.counter);
                Ok(false)
            },
        );
        self.queue_after_done(queue, after);
        ranged?;
        Ok(front)
    }

    pub(crate) fn remote_counted(
        &mut self,
        identity: &str,
        commit_seq: i64,
        counter: u64,
    ) -> Result<(), StorageError> {
        let Some(header) = self.remote_read(identity, commit_seq)? else {
            return Ok(());
        };
        let entry = self.envelope_key(identity, commit_seq)?;
        self.write_record(entry, &|record| {
            Header::columns(record, &header.mutation_id, header.updated_time, counter)
        });
        Ok(())
    }

    pub(crate) fn remote_past(
        &mut self,
        identity: &str,
        commit_seq: i64,
    ) -> Result<Option<String>, StorageError> {
        Ok(self
            .remote_queued(identity, Bound::Excluded(commit_seq), 1)?
            .pop()
            .map(|(_, mutation_id)| mutation_id))
    }

    pub(crate) fn remote_oldest(&mut self, identity: &str) -> Result<Option<i64>, StorageError> {
        let queue = self.envelopes(identity)?;
        let mut oldest = None;
        let ranged = self.queue_range(&queue, None, lsm::Order::Asc, 1, &mut |_, value| {
            oldest = Some(Header::decode(value)?.updated_time);
            Ok(false)
        });
        self.queue_done(queue);
        ranged?;
        Ok(oldest)
    }

    pub(crate) fn remote_pending(&mut self, identity: &str) -> Result<usize, StorageError> {
        self.count_read(identity, Count::Envelopes)
    }

    pub(crate) fn remote_seq_low(&mut self, identity: &str) -> Result<Option<i64>, StorageError> {
        let queue = self.envelopes(identity)?;
        let mut low = None;
        let ranged = self.queue_range(&queue, None, lsm::Order::Asc, 1, &mut |mut fields, _| {
            low = Some(fields.ordinal()?.cast_signed());
            Ok(false)
        });
        self.queue_done(queue);
        ranged?;
        Ok(low)
    }

    pub(crate) fn remote_seq_high(&mut self, identity: &str) -> Result<i64, StorageError> {
        let queue = self.envelopes(identity)?;
        let mut high = 0;
        let ranged = self.queue_range(&queue, None, lsm::Order::Desc, 1, &mut |mut fields, _| {
            high = fields.ordinal()?.cast_signed();
            Ok(false)
        });
        self.queue_done(queue);
        ranged?;
        Ok(high)
    }

    pub(crate) fn remote_last(
        &mut self,
        identity: &str,
    ) -> Result<Option<(i64, String)>, StorageError> {
        let queue = self.envelopes(identity)?;
        let mut last = None;
        let ranged = self.queue_range(
            &queue,
            None,
            lsm::Order::Desc,
            1,
            &mut |mut fields, value| {
                let commit_seq = fields.ordinal()?.cast_signed();
                last = Some((commit_seq, Header::decode(value)?.mutation_id));
                Ok(false)
            },
        );
        self.queue_done(queue);
        ranged?;
        Ok(last)
    }

    fn page_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        Ok(self
            .scoped(Table::RemoteHeldPages, identity)?
            .packed(subscription))
    }

    fn prints_key(&self, identity: &str, subscription: &str) -> Result<Key, StorageError> {
        Ok(self
            .scoped(Table::RemoteHeldPrints, identity)?
            .packed(subscription))
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    fn unprinted_key(
        &self,
        identity: &str,
        subscription: &str,
        (table, id): (&str, &str),
    ) -> Result<Key, StorageError> {
        let key = self
            .scoped(Table::RemoteHeldUnprinted, identity)?
            .packed(subscription);
        Ok(self.table_named(key, table)?.packed(id))
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(crate) fn held_unprinted(
        &self,
        identity: &str,
        subscription: &str,
    ) -> Result<Vec<RemoteMember>, StorageError> {
        let prefix = self
            .scoped(Table::RemoteHeldUnprinted, identity)?
            .packed(subscription);
        let mut rows = Vec::new();
        self.range(
            prefix,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, _| {
                rows.push(RemoteMember {
                    table: self.table_of(&mut fields)?,
                    server_document_id: fields.packed()?,
                });
                Ok(true)
            },
        )?;
        Ok(rows)
    }

    /// docs/spec/sync/pages.yaml, Rewritten, Unchanged; docs/spec/storage/layout.md, Pages
    pub(crate) fn held_unprinted_settle(
        &mut self,
        identity: &str,
        subscription: &str,
        unprinted: &[RemoteMember],
        (over, members): (&[RemotePrint], &[RemotePrint]),
    ) -> Result<(), StorageError> {
        if unprinted.is_empty() {
            return Ok(());
        }
        let skipped = members
            .iter()
            .filter(|print| printed(over, print))
            .map(|print| (&*print.table, &*print.id))
            .collect::<FxHashSet<_>>();
        for row in unprinted {
            let row = (row.table.as_str(), row.server_document_id.as_str());
            if !skipped.contains(&row) {
                let key = self.unprinted_key(identity, subscription, row)?;
                self.delete(key.into_bytes());
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(crate) fn held_unprinted_drop(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let prefix = self
            .scoped(Table::RemoteHeldUnprinted, identity)?
            .packed(subscription);
        let end = prefix.end();
        self.delete_range(prefix.into_bytes(), end);
        Ok(())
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

    fn page_record_write(&mut self, key: Vec<u8>, lead: &Lead, page: &[u8]) {
        if lead.empty() && page.is_empty() {
            self.delete(key);
            return;
        }
        self.write(key, page_record_bytes(lead, page));
    }

    pub(super) fn page_lead(
        &self,
        identity: &str,
        subscription: &str,
    ) -> Result<Lead, StorageError> {
        let mut lead = Ok(Lead::default());
        self.read_with(self.page_key(identity, subscription)?, &mut |stored| {
            lead = Lead::decode(&mut Values::new(stored));
        })?;
        lead
    }

    pub(super) fn page_lead_write(
        &mut self,
        identity: &str,
        subscription: &str,
        change: &mut dyn FnMut(&mut Lead),
    ) -> Result<(), StorageError> {
        let (key, record) = self.page_record(identity, subscription)?;
        let (mut lead, bytes, held) = record.map_or_else(
            || (Lead::default(), Vec::new(), 0),
            |PageRecord { lead, bytes, held }| (lead, bytes, held),
        );
        change(&mut lead);
        self.page_record_write(key, &lead, &bytes[held..]);
        Ok(())
    }

    pub(super) fn page_ordinal(
        &mut self,
        identity: &str,
        subscription: &str,
        next: &mut dyn FnMut(&Self) -> Result<u64, StorageError>,
    ) -> Result<(u64, bool), StorageError> {
        let mut held = Ok(None);
        let mut stored = None;
        self.read_with(self.page_key(identity, subscription)?, &mut |bytes| {
            held = Lead::decode(&mut Values::new(bytes)).map(|lead| lead.ordinal);
            if matches!(held, Ok(None)) {
                stored = Some(bytes.to_vec());
            }
        })?;
        if let Some(ordinal) = held? {
            return Ok((ordinal, false));
        }
        let ordinal = next(self)?;
        let key = self.page_key(identity, subscription)?.into_bytes();
        let (mut lead, bytes, held) = stored.map(PageRecord::decode).transpose()?.map_or_else(
            || (Lead::default(), Vec::new(), 0),
            |PageRecord { lead, bytes, held }| (lead, bytes, held),
        );
        lead.ordinal = Some(ordinal);
        self.page_record_write(key, &lead, &bytes[held..]);
        Ok((ordinal, true))
    }

    pub(crate) fn page_state(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(Option<String>, Option<RemotePageAttempt>), StorageError> {
        let lead = self.page_lead(identity, subscription)?;
        Ok((
            lead.receipt.as_ref().map(page_id),
            lead.attempt
                .map(|attempt| attempt.named(subscription.to_owned())),
        ))
    }

    pub(crate) fn page_forget(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let lead = self.page_lead(identity, subscription)?;
        if lead.receipt.is_some() || lead.attempt.is_some() {
            self.page_lead_write(identity, subscription, &mut |lead| {
                lead.receipt = None;
                lead.attempt = None;
            })?;
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Attempt
    pub(crate) fn page_attempt_write(
        &mut self,
        identity: &str,
        attempt: &RemotePageAttempt,
    ) -> Result<(), StorageError> {
        let page = page_bytes(&attempt.page_id)?;
        let previous = attempt
            .previous_page_id
            .as_deref()
            .map(page_bytes)
            .transpose()?;
        self.page_lead_write(identity, &attempt.subscription, &mut |lead| {
            lead.attempt = Some(Attempted {
                page,
                previous,
                state: attempt.state,
            });
        })
    }

    pub(crate) fn page_attempt_delete(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        if self.page_lead(identity, subscription)?.attempt.is_some() {
            self.page_lead_write(identity, subscription, &mut |lead| lead.attempt = None)?;
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, `CatchUp`
    pub(crate) fn page_attempts(
        &mut self,
        identity: &str,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<RemotePageAttempt>, StorageError> {
        let prefix = self.scoped(Table::RemoteHeldPages, identity)?;
        let after = after.map(|after| prefix.clone().packed(after).into_bytes());
        let mut out = Vec::new();
        self.range(
            prefix,
            after.as_deref(),
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                if let Some(attempt) = PageRecord::attempted(value)? {
                    out.push(attempt.named(fields.packed()?));
                }
                Ok(out.len() < limit)
            },
        )?;
        Ok(out)
    }

    /// docs/spec/sync/pages.yaml, Untaken
    pub(crate) fn held_page_land(
        &mut self,
        identity: &str,
        page: &RemoteHeldPage,
        page_id: &str,
        (over, kept): (Option<&[RemotePrint]>, bool),
    ) -> Result<(), StorageError> {
        let sorted = |prints: &[RemotePrint]| {
            prints.is_sorted_by(|before, after| before.print < after.print)
        };
        if !sorted(&page.prints) || !over.is_none_or(sorted) {
            return Err(prints_unordered());
        }
        let receipt = page_bytes(page_id)?;
        let ordinal = self.page_lead(identity, &page.subscription)?.ordinal;
        let key = self.page_key(identity, &page.subscription)?.into_bytes();
        let lead = Lead {
            ordinal,
            receipt: Some(receipt),
            attempt: None,
        };
        self.page_record_write(key, &lead, &Self::held_page_encode(page));
        let held;
        let before = if let Some(over) = over {
            over
        } else {
            held = self.held_prints(identity, &page.subscription)?;
            &held
        };
        self.held_prints_write(identity, &page.subscription, (before, &page.prints), kept)?;
        self.done(self.prints_key(identity, &page.subscription)?.into());
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    fn print_row_key(&self, identity: &str, table: &str, id: &str) -> Result<Key, StorageError> {
        Ok(self
            .tabled(Table::RemoteHeldPrintsByRow, identity, table)?
            .packed(id))
    }

    /// docs/spec/sync/pages.yaml, Rewritten
    pub(crate) fn held_prints_drop(
        &mut self,
        identity: &str,
        (table, id): (&str, &str),
        drops: &dyn Fn(&str) -> bool,
        dropped: &mut Vec<(String, [u8; 8])>,
    ) -> Result<(), StorageError> {
        let row = self.print_row_key(identity, table, id)?;
        let mut named = Vec::new();
        self.range(
            &row,
            None,
            lsm::Order::Asc,
            usize::MAX,
            &mut |mut fields, value| {
                let print: [u8; 8] = value.try_into().map_err(|_| print_corrupt())?;
                let subscription = fields.packed()?;
                if drops(&subscription) {
                    named.push((subscription, print));
                }
                Ok(true)
            },
        )?;
        for (subscription, print) in named {
            let mut key = self.prints_key(identity, &subscription)?.into_bytes();
            key.extend_from_slice(&print);
            self.delete(key);
            self.delete(row.clone().packed(&subscription).into_bytes());
            let unprinted = self.unprinted_key(identity, &subscription, (table, id))?;
            self.write(unprinted.into_bytes(), Vec::new());
            dropped.push((subscription, print));
        }
        Ok(())
    }

    fn held_print(table: &str, id: &str) -> Vec<u8> {
        let size = |text: &str| value::Writer::width(text.len() as u64) + text.len();
        Record::with_capacity(size(table) + size(id))
            .text(table)
            .text(id)
            .into_bytes()
    }

    /// docs/spec/sync/pages.yaml, Unchanged, Rewritten
    /// docs/spec/sync/pages.yaml, Rewritten; docs/spec/queries/watches.yaml, `StoreRefused`
    fn held_prints_write(
        &mut self,
        identity: &str,
        subscription: &str,
        (before, after): (&[RemotePrint], &[RemotePrint]),
        kept: bool,
    ) -> Result<(), StorageError> {
        let prefix = self.prints_key(identity, subscription)?.into_bytes();
        let key = |print: &[u8; 8]| {
            let mut key = Vec::with_capacity(prefix.len() + print.len());
            key.extend_from_slice(&prefix);
            key.extend_from_slice(print);
            key
        };
        for print in before.iter().filter(|print| !printed(after, print)) {
            self.delete(key(&print.print));
            let row = self.print_row_key(identity, &print.table, &print.id)?;
            self.delete(row.packed(subscription).into_bytes());
            if kept {
                let unprinted =
                    self.unprinted_key(identity, subscription, (&print.table, &print.id))?;
                self.write(unprinted.into_bytes(), Vec::new());
            }
        }
        for print in after.iter().filter(|print| !printed(before, print)) {
            self.write(key(&print.print), Self::held_print(&print.table, &print.id));
            let row = self.print_row_key(identity, &print.table, &print.id)?;
            self.write(row.packed(subscription).into_bytes(), print.print.to_vec());
        }
        Ok(())
    }

    /// docs/spec/storage/layout.md, Pages
    fn held_page_encode(page: &RemoteHeldPage) -> Vec<u8> {
        let record = match value::Hex::array::<32>(&page.scope) {
            Some(scope) => Record::default().flag(true).bytes(&scope),
            None => Record::default().flag(false).text(&page.scope),
        };
        record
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
            .into_bytes()
    }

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
                self.page_record_write(key, &record.lead, &[]);
            }
        }
        self.prints_delete(identity, subscription)?;
        Ok(held)
    }

    pub(crate) fn page_delete(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<(), StorageError> {
        let ordinal = self.page_lead(identity, subscription)?.ordinal;
        let key = self.page_key(identity, subscription)?.into_bytes();
        self.page_record_write(
            key,
            &Lead {
                ordinal,
                ..Lead::default()
            },
            &[],
        );
        self.prints_delete(identity, subscription)
    }

    fn prints_delete(&mut self, identity: &str, subscription: &str) -> Result<(), StorageError> {
        self.held_unprinted_drop(identity, subscription)?;
        let held = self.held_prints(identity, subscription)?;
        if held.is_empty() {
            return Ok(());
        }
        for print in &*held {
            let row = self.print_row_key(identity, &print.table, &print.id)?;
            self.delete(row.packed(subscription).into_bytes());
        }
        let prefix = self.prints_key(identity, subscription)?;
        let end = prefix.end();
        self.delete_range(prefix.into_bytes(), end);
        Ok(())
    }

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
                    out.push(Self::held_page_decode(fields.packed()?, page)?);
                }
                Ok(true)
            },
        )?;
        Ok(out)
    }

    pub(crate) fn held_page_read(
        &mut self,
        identity: &str,
        subscription: &str,
    ) -> Result<Option<RemoteHeldPage>, StorageError> {
        let (key, record) = self.page_record(identity, subscription)?;
        self.spare_keep(key);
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
        let scope = if values.flag()? {
            value::Hex::encode(values.bytes()?)
        } else {
            values.text()?
        };
        Ok(RemoteHeldPage {
            subscription,
            scope,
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
        self.queue_write(&queue, key, &|record| record)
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

    pub(crate) fn settled_at(
        &mut self,
        identity: &str,
        table: &str,
        hosted: &str,
    ) -> Result<Option<i64>, StorageError> {
        let row = self.settled_row_key(identity, table, hosted)?.into_bytes();
        self.settled_row(&row)
    }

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

    pub(crate) fn settled_any(&mut self, identity: &str) -> Result<bool, StorageError> {
        let queue = self.settled(identity)?;
        self.queue_held(&queue)
    }
}
