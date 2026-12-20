use std::cmp::Ordering;
use std::ops::{Bound, ControlFlow};
use std::sync::Arc;

use super::Keys;
use super::key::{Fields, Key};
use crate::data::{Data, unread};
use crate::error::StorageError;

pub(crate) const POSTINGS: u8 = 0;
const TOTALS: u8 = 1;
const HEADS: u8 = 2;
const DOCUMENTS: u8 = 3;
pub(crate) const FILTERS: u8 = 4;

/// docs/spec/search/rank.yaml, Terms
pub(crate) const TERM_BYTES: usize = 32;
/// docs/spec/search/rank.yaml, Query
pub(crate) const QUERY_TERMS: usize = 16;
/// docs/spec/search/rank.yaml, Chosen
pub(crate) const UNIQUE_TERMS: usize = 64;

const K1: f32 = 1.2;
const B: f32 = 0.75;
/// docs/spec/search/rank.yaml, Chosen
const PREFIX_BOOST: f32 = 0.5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) name: String,
    pub(crate) field: String,
    pub(crate) filters: Vec<Filter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Filter {
    pub(crate) field: String,
    pub(crate) ids: Option<Arc<str>>,
}

/// docs/spec/search/rank.yaml, Terms
pub(crate) fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in text.split(|c: char| !c.is_alphanumeric()) {
        if token.is_empty() || token.len() >= TERM_BYTES {
            continue;
        }
        out.push(token.chars().flat_map(char::to_lowercase).collect());
    }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Head {
    pub(crate) creation_time: f64,
    pub(crate) length: u32,
    pub(crate) filters: Vec<Vec<u8>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub(crate) head: Head,
    pub(crate) terms: Vec<(String, u32)>,
}

impl Layout {
    /// docs/spec/search/rank.yaml, Terms, Match
    pub(crate) fn entry(
        &self,
        fields: &mut dyn Iterator<Item = (&str, &[u8])>,
        creation_time: f64,
    ) -> Result<Entry, StorageError> {
        let (field, filters) = picked(&self.field, &self.filters, fields)?;
        let field = field
            .map(value::Value::spelled)
            .transpose()
            .map_err(unread)?
            .flatten()
            .unwrap_or_default();
        Ok(Entry::new(&field, creation_time, filters))
    }

    /// docs/spec/search/cost.yaml, Write
    pub(crate) fn read<'v>(
        &self,
        fields: &mut dyn Iterator<Item = (&str, &'v [u8])>,
    ) -> Vec<Option<&'v [u8]>> {
        let mut read = vec![None; 1 + self.filters.len()];
        for (name, value) in fields {
            let named = std::iter::once(&self.field).chain(self.filters.iter().map(|f| &f.field));
            for (field, held) in named.zip(&mut read) {
                if Data::head(field) == name {
                    *held = Some(value);
                }
            }
        }
        read
    }
}

pub(crate) fn terms(text: &str) -> (Vec<(String, u32)>, u32) {
    let mut words = tokens(text);
    let length = u32::try_from(words.len()).unwrap_or(u32::MAX);
    words.sort_unstable();
    let mut terms: Vec<(String, u32)> = Vec::new();
    for word in words {
        match terms.last_mut() {
            Some((last, count)) if *last == word => *count += 1,
            _ => terms.push((word, 1)),
        }
    }
    (terms, length)
}

impl Entry {
    pub(crate) fn new(text: &str, creation_time: f64, filters: Vec<Vec<u8>>) -> Self {
        let (terms, length) = terms(text);
        Self {
            head: Head {
                creation_time,
                length,
                filters,
            },
            terms,
        }
    }
}

/// docs/spec/search/cost.yaml, Write; docs/spec/search/vector.yaml, Filter
pub(crate) type Picked<'v> = (Option<&'v [u8]>, Vec<Vec<u8>>);

/// docs/spec/search/cost.yaml, Write; docs/spec/search/vector.yaml, Filter
pub(crate) fn picked<'v>(
    field: &str,
    filters: &[Filter],
    fields: &mut dyn Iterator<Item = (&str, &'v [u8])>,
) -> Result<Picked<'v>, StorageError> {
    let mut picked = None;
    let mut held = vec![None; filters.len()];
    for (name, value) in fields {
        if Data::head(field) == name {
            picked = Data::at(field, value).map_err(unread)?;
        }
        for (filter, held) in filters.iter().zip(&mut held) {
            if Data::head(&filter.field) == name {
                *held = Data::at(&filter.field, value).map_err(unread)?;
            }
        }
    }
    let keys = held
        .into_iter()
        .zip(filters)
        .map(|(value, filter)| filter_key(value, filter.ids.as_deref()))
        .collect::<Result<_, _>>()?;
    Ok((picked, keys))
}

/// docs/spec/search/rank.yaml, Match
pub(crate) fn filter_key(value: Option<&[u8]>, ids: Option<&str>) -> Result<Vec<u8>, StorageError> {
    let mut key = Vec::new();
    match value {
        None => crate::types::ColValue::Undefined.write_key(&mut key),
        Some(value) => Data::key(value, &mut key, ids).map_err(unread)?,
    }
    Ok(key)
}

impl Head {
    fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.creation_time.to_bits().to_be_bytes());
        value::Writer::varint(out, u64::from(self.length));
        for filter in &self.filters {
            value::Writer::varint(out, filter.len() as u64);
            out.extend_from_slice(filter);
        }
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut input = value::Reader::new(bytes);
        let creation_time = f64::from_bits(u64::from_be_bytes(
            input.array::<8>().map_err(|_| corrupt())?,
        ));
        let length = input.u32().map_err(|_| corrupt())?;
        let mut filters = Vec::new();
        while !input.rest().is_empty() {
            let width = input.u64().map_err(|_| corrupt())?;
            let width = usize::try_from(width).map_err(|_| corrupt())?;
            filters.push(input.take(width).map_err(|_| corrupt())?.to_vec());
        }
        Ok(Self {
            creation_time,
            length,
            filters,
        })
    }

    /// docs/spec/search/rank.yaml, Match
    pub(crate) fn admits(&self, wanted: &[(usize, Vec<u8>)]) -> bool {
        wanted
            .iter()
            .all(|(at, key)| self.filters.get(*at).is_some_and(|held| held == key))
    }
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N], StorageError> {
    let (field, rest) = bytes.split_first_chunk::<N>().ok_or_else(corrupt)?;
    *bytes = rest;
    Ok(*field)
}

fn frequency(bytes: &[u8]) -> Result<u32, StorageError> {
    let mut input = value::Reader::new(bytes);
    let frequency = input.u32().map_err(|_| corrupt())?;
    input.finish().map_err(|_| corrupt())?;
    Ok(frequency)
}

fn count(bytes: &[u8]) -> Result<u64, StorageError> {
    let mut input = value::Reader::new(bytes);
    let count = input.u64().map_err(|_| corrupt())?;
    input.finish().map_err(|_| corrupt())?;
    Ok(count)
}

fn varint(value: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(value::Writer::width(value));
    value::Writer::varint(&mut out, value);
    out
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn corrupt() -> StorageError {
    StorageError::corrupt("a search index entry", "a malformed entry".to_owned())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) rows: u64,
    pub(crate) tokens: u64,
}

impl Totals {
    fn decode(mut bytes: &[u8]) -> Result<Self, StorageError> {
        Ok(Self {
            rows: u64::from_be_bytes(take(&mut bytes)?),
            tokens: u64::from_be_bytes(take(&mut bytes)?),
        })
    }

    fn encode(self) -> Vec<u8> {
        let mut out = self.rows.to_be_bytes().to_vec();
        out.extend_from_slice(&self.tokens.to_be_bytes());
        out
    }

    pub(crate) fn add(&mut self, head: &Head) {
        self.rows += 1;
        self.tokens += u64::from(head.length);
    }

    pub(crate) fn remove(&mut self, head: &Head) {
        self.rows = self.rows.saturating_sub(1);
        self.tokens = self.tokens.saturating_sub(u64::from(head.length));
    }
}

/// docs/spec/search/rank.yaml, Query
#[derive(Clone, Debug, Default)]
pub(crate) struct Terms {
    pub(crate) exact: Vec<String>,
    pub(crate) prefix: Option<String>,
}

impl Terms {
    pub(crate) fn new(query: &str) -> Self {
        let mut exact = tokens(query);
        exact.truncate(QUERY_TERMS);
        let prefix = exact.last().cloned();
        exact.sort_unstable();
        exact.dedup();
        Self { exact, prefix }
    }

    pub(crate) fn exact(&self, term: &str) -> bool {
        self.exact
            .binary_search_by(|held| held.as_str().cmp(term))
            .is_ok()
    }

    /// docs/spec/search/rank.yaml, Query
    pub(crate) fn expands(&self, term: &str) -> bool {
        self.prefix
            .as_ref()
            .is_some_and(|prefix| term.as_bytes().starts_with(prefix.as_bytes()))
            && !self.exact(term)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    pub(crate) number: u64,
    pub(crate) frequency: u32,
}

pub(crate) type Ranked = (String, f32, f64, Option<[u8; 16]>);

/// docs/spec/search/rank.yaml, Order
pub(crate) fn rank(left: &Ranked, right: &Ranked) -> Ordering {
    right
        .1
        .total_cmp(&left.1)
        .then_with(|| right.2.total_cmp(&left.2))
        .then_with(|| Tiebreak::of(right).cmp(&Tiebreak::of(left)))
}

/// docs/spec/search/rank.yaml, Bm25
#[derive(Clone, Copy, Debug)]
pub(crate) struct Weight {
    weight: f32,
    average: f32,
}

impl Weight {
    /// docs/spec/search/parity.yaml, Subset
    #[expect(
        clippy::cast_precision_loss,
        reason = "Tantivy converts its counts to f32 exactly so"
    )]
    pub(crate) fn new(totals: Totals, exact: bool, frequency: u64) -> Self {
        let rows = totals.rows as f32;
        let idf = (1.0
            + (totals.rows.saturating_sub(frequency) as f32 + 0.5) / (frequency as f32 + 0.5))
            .ln();
        Self {
            weight: idf * (1.0 + K1) * if exact { 1.0 } else { PREFIX_BOOST },
            average: totals.tokens as f32 / rows,
        }
    }

    /// docs/spec/search/rank.yaml, Bm25
    #[expect(
        clippy::cast_precision_loss,
        reason = "Tantivy converts its counts to f32 exactly so"
    )]
    pub(crate) fn part(self, length: u32, frequency: u32) -> f32 {
        let norm = K1 * (1.0 - B + B * fieldnorm(length) as f32 / self.average);
        let frequency = frequency as f32;
        self.weight * (frequency / (frequency + norm))
    }
}

/// docs/spec/search/rank.yaml, Candidates
#[derive(Debug, Default)]
pub(crate) struct Podium {
    best: std::collections::BinaryHeap<Kept>,
    offered: usize,
}

#[derive(Debug)]
struct Kept(Ranked);

impl PartialEq for Kept {
    fn eq(&self, other: &Self) -> bool {
        rank(&self.0, &other.0) == Ordering::Equal
    }
}

impl Eq for Kept {}

impl PartialOrd for Kept {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Kept {
    fn cmp(&self, other: &Self) -> Ordering {
        rank(&self.0, &other.0)
    }
}

impl Podium {
    pub(crate) fn offer(&mut self, ranked: Ranked) {
        self.offered += 1;
        if self.best.len() < value::Limits::SEARCH_RESULTS {
            self.best.push(Kept(ranked));
            return;
        }
        if self
            .best
            .peek()
            .is_some_and(|worst| rank(&ranked, &worst.0) == Ordering::Less)
        {
            self.best.pop();
            self.best.push(Kept(ranked));
        }
    }

    pub(crate) fn ranked(self) -> (Vec<Ranked>, usize) {
        (
            self.best.into_iter().map(|kept| kept.0).collect(),
            self.offered,
        )
    }
}

pub(crate) fn sort(ranked: &mut [Ranked], by: &mut dyn FnMut(&Ranked, &Ranked) -> Ordering) {
    ranked.sort_by(|left, right| by(left, right));
}

/// docs/spec/search/rank.yaml, Bm25
pub(crate) fn fieldnorm(length: u32) -> u32 {
    let decode = |id: u8| -> u32 {
        if id < 24 {
            return u32::from(id);
        }
        let exp = id - 24;
        let bits = u32::from(exp & 0b111);
        let shift = exp >> 3;
        24 + if shift == 0 {
            bits
        } else {
            (bits | 8) << (shift - 1)
        }
    };
    let (mut low, mut high) = (0u8, 255u8);
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if decode(mid) <= length {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    decode(low)
}

/// docs/spec/search/rank.yaml, Order
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tiebreak<'i> {
    Local(&'i str),
    Hosted([u8; 16]),
}

impl<'i> Tiebreak<'i> {
    fn of(ranked: &'i Ranked) -> Self {
        Self::new(&ranked.0, ranked.3)
    }

    pub(crate) fn new(id: &'i str, hosted: Option<[u8; 16]>) -> Self {
        hosted.map_or(Self::Local(id), Self::Hosted)
    }
}

pub(crate) struct Postings {
    prefix: Key,
    upper: Vec<u8>,
    weighed: bool,
    from: Option<(Vec<u8>, u64)>,
    spare: Vec<u8>,
    chunk: usize,
    buffer: std::collections::VecDeque<Hit>,
    done: bool,
}

const CHUNK: usize = 256;

impl Postings {
    fn new(prefix: Key, weighed: bool) -> Self {
        Self {
            upper: prefix.end(),
            prefix,
            weighed,
            from: None,
            spare: Vec::new(),
            chunk: CHUNK,
            buffer: std::collections::VecDeque::new(),
            done: false,
        }
    }

    pub(crate) fn seek(&mut self, number: u64) {
        while self.buffer.front().is_some_and(|hit| hit.number < number) {
            self.buffer.pop_front();
        }
        let Some(before) = number.checked_sub(1) else {
            return;
        };
        if !self.buffer.is_empty()
            || self.done
            || self.from.as_ref().is_some_and(|(_, read)| *read >= before)
        {
            return;
        }
        let key = self.prefix.clone().ordinal(before).into_bytes();
        self.from = Some((key, before));
        self.chunk = 1;
    }
}

pub(crate) struct Search<'k, 't> {
    keys: &'k mut Keys<'t>,
    base: Key,
    table: &'k str,
    identity: &'k str,
}

impl<'k, 't> Search<'k, 't> {
    pub(crate) fn new(
        keys: &'k mut Keys<'t>,
        base: Key,
        table: &'k str,
        identity: &'k str,
    ) -> Self {
        Self {
            keys,
            base,
            table,
            identity,
        }
    }

    pub(crate) fn hosted(&mut self, id: &str) -> Result<Option<[u8; 16]>, StorageError> {
        self.keys.id_mapping_internal(self.identity, self.table, id)
    }

    fn head_key(&self, number: u64) -> Key {
        self.base.clone().tag(HEADS).ordinal(number)
    }

    fn posting_key(&self, term: &str, number: u64) -> Key {
        self.base.clone().tag(POSTINGS).text(term).ordinal(number)
    }

    fn filter_key(&self, position: usize, value: &[u8]) -> Key {
        self.base
            .clone()
            .tag(FILTERS)
            .ordinal(position as u64)
            .bytes(value)
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cfg(feature = "counters")]
    pub(crate) fn unhead(&mut self) {
        let heads = self.base.clone().tag(HEADS);
        let end = heads.end();
        self.keys.delete_range(heads.as_bytes(), end);
    }

    pub(crate) fn head(&mut self, number: u64) -> Result<Option<Head>, StorageError> {
        Ok(self.named(number)?.map(|(head, _)| head))
    }

    pub(crate) fn named(&mut self, number: u64) -> Result<Option<(Head, String)>, StorageError> {
        let table = self.table;
        self.keys.decoded(self.head_key(number), |value| {
            let mut fields = Fields::new(value, 0);
            let id = super::documents::read_id(&mut fields, table)?;
            Ok((Head::decode(fields.rest())?, id))
        })
    }

    pub(crate) fn totals(&mut self) -> Result<Totals, StorageError> {
        let key = self.base.clone().tag(TOTALS);
        let mut totals = Ok(Totals::default());
        self.keys
            .read_with(key, &mut |value| totals = Totals::decode(value))?;
        totals
    }

    /// docs/spec/search/cost.yaml, Write
    pub(crate) fn write(
        &mut self,
        row: (u64, &str),
        stored: Option<&Head>,
        before: &[(String, u32)],
        entry: Option<&Entry>,
    ) -> Result<(), StorageError> {
        let before = if stored.is_some() { before } else { &[] };
        let terms = entry.map_or(&[][..], |entry| entry.terms.as_slice());
        self.change(row, stored, entry.map(|entry| &entry.head), before, terms)
    }

    /// docs/spec/search/cost.yaml, Write
    pub(crate) fn change(
        &mut self,
        (number, id): (u64, &str),
        was: Option<&Head>,
        head: Option<&Head>,
        before: &[(String, u32)],
        terms: &[(String, u32)],
    ) -> Result<(), StorageError> {
        let (mut old, mut new) = (before.iter().peekable(), terms.iter().peekable());
        loop {
            let (term, before, after) = match (old.peek(), new.peek()) {
                (None, None) => break,
                (Some((term, count)), None) => (term, *count, 0),
                (None, Some((term, count))) => (term, 0, *count),
                (Some((left, before)), Some((right, after))) => match left.cmp(right) {
                    Ordering::Less => (left, *before, 0),
                    Ordering::Greater => (right, 0, *after),
                    Ordering::Equal => (left, *before, *after),
                },
            };
            if before > 0 {
                old.next();
            }
            if after > 0 {
                new.next();
            }
            if before == after {
                continue;
            }
            let posting = self.posting_key(term, number).into_bytes();
            if after == 0 {
                self.keys.delete(posting);
            } else {
                self.keys.write(posting, varint(u64::from(after)));
            }
            if before == 0 || after == 0 {
                self.hold(term, after > 0)?;
            }
        }
        if was == head {
            return Ok(());
        }
        let (old, new) = (
            was.map_or(&[][..], |was| was.filters.as_slice()),
            head.map_or(&[][..], |head| head.filters.as_slice()),
        );
        for position in 0..old.len().max(new.len()) {
            let (before, after) = (old.get(position), new.get(position));
            if before == after {
                continue;
            }
            if let Some(before) = before {
                let key = self.filter_key(position, before).ordinal(number);
                self.keys.delete(key.into_bytes());
            }
            if let Some(after) = after {
                let key = self.filter_key(position, after).ordinal(number);
                self.keys.write(key.into_bytes(), Vec::new());
            }
        }
        let mut totals = self.totals()?;
        if let Some(was) = was {
            totals.remove(was);
        }
        let key = self.head_key(number).into_bytes();
        match head {
            Some(head) => {
                totals.add(head);
                let mut value =
                    super::documents::id_field(Key::default(), self.table, id).into_bytes();
                head.encode(&mut value);
                self.keys.write(key, value);
            }
            None => self.keys.delete(key),
        }
        let key = self.base.clone().tag(TOTALS);
        self.keys.write(key, totals.encode());
        Ok(())
    }

    fn hold(&mut self, term: &str, more: bool) -> Result<(), StorageError> {
        let held = self.documents(term)?;
        let key = self.documents_key(term).into_bytes();
        let now = if more {
            held.saturating_add(1)
        } else {
            held.saturating_sub(1)
        };
        if now == 0 {
            self.keys.delete(key);
        } else {
            self.keys.write(key, varint(now));
        }
        Ok(())
    }

    fn documents_key(&self, term: &str) -> Key {
        self.base.clone().tag(DOCUMENTS).text(term)
    }

    pub(crate) fn documents(&mut self, term: &str) -> Result<u64, StorageError> {
        let key = self.documents_key(term);
        let mut held = Ok(0);
        self.keys.read_with(key, &mut |value| held = count(value))?;
        held
    }

    pub(crate) fn cursor(&self, term: &str) -> Postings {
        Postings::new(self.base.clone().tag(POSTINGS).text(term), true)
    }

    pub(crate) fn filtered(&self, position: usize, value: &[u8]) -> Postings {
        Postings::new(self.filter_key(position, value), false)
    }

    /// docs/spec/search/cost.yaml, Search
    pub(crate) fn next(
        &mut self,
        postings: &mut Postings,
        excluded: &dyn Fn(u64) -> bool,
    ) -> Result<Option<Hit>, StorageError> {
        while postings.buffer.is_empty() && !postings.done {
            let start = postings
                .from
                .as_ref()
                .map_or(Bound::Included(postings.prefix.as_bytes()), |(key, _)| {
                    Bound::Excluded(key.as_slice())
                });
            let (mut seen, mut failed, mut read) = (0usize, None, 0);
            let mut last = std::mem::take(&mut postings.spare);
            let (skip, weighed) = (postings.prefix.as_bytes().len(), postings.weighed);
            let buffer = &mut postings.buffer;
            self.keys.visit(
                start,
                Bound::Excluded(postings.upper.as_slice()),
                lsm::Order::Asc,
                postings.chunk,
                &mut |key, value| {
                    seen += 1;
                    last.clear();
                    last.extend_from_slice(key);
                    let parsed = Fields::new(key, skip).ordinal().and_then(|number| {
                        read = number;
                        if !excluded(number) {
                            let frequency = if weighed { frequency(value)? } else { 0 };
                            buffer.push_back(Hit { number, frequency });
                        }
                        Ok(())
                    });
                    match parsed {
                        Ok(()) => ControlFlow::Continue(()),
                        Err(error) => {
                            failed = Some(error);
                            ControlFlow::Break(())
                        }
                    }
                },
            )?;
            if let Some(error) = failed {
                return Err(error);
            }
            postings.done = seen < postings.chunk;
            postings.chunk = (postings.chunk * 2).min(CHUNK);
            if seen == 0 {
                postings.spare = last;
            } else if let Some((before, _)) = postings.from.replace((last, read)) {
                postings.spare = before;
            }
        }
        Ok(postings.buffer.pop_front())
    }

    /// docs/spec/search/rank.yaml, Chosen; docs/spec/search/cost.yaml, Search
    pub(crate) fn expansions(
        &mut self,
        terms: &Terms,
        needed: usize,
        held: &dyn Fn(&str, u64) -> bool,
    ) -> Result<Vec<String>, StorageError> {
        let mut out: Vec<String> = Vec::new();
        let Some(prefix) = &terms.prefix else {
            return Ok(out);
        };
        if needed == 0 {
            return Ok(out);
        }
        let key = self.base.clone().tag(DOCUMENTS);
        let skip = key.as_bytes().len();
        let key = key.fixed(prefix.as_bytes());
        let upper = key.end();
        let lower = key.into_bytes();
        let mut failed = None;
        self.keys.visit(
            Bound::Included(lower.as_slice()),
            Bound::Excluded(upper.as_slice()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, value| {
                let read = Fields::new(key, skip)
                    .text()
                    .and_then(|term| Ok((term, count(value)?)));
                match read {
                    Ok((term, documents)) => {
                        if terms.expands(&term) && held(&term, documents) {
                            out.push(term);
                        }
                        if out.len() == needed {
                            return ControlFlow::Break(());
                        }
                        ControlFlow::Continue(())
                    }
                    Err(error) => {
                        failed = Some(error);
                        ControlFlow::Break(())
                    }
                }
            },
        )?;
        failed.map_or(Ok(out), Err)
    }
}
