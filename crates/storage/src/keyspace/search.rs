//! A table's full-text indexes, inside its documents' partition ([`super::documents`]) under
//! `[SEARCH][index]`, each kept in the transaction that writes the row:
//!
//! - postings: `[POSTINGS][term][number]` → the term's frequency in the row, the row by the
//!   number its table gave it, which the row carries ([`super::documents`]), read only by ranges:
//!   a rewrite or delete of a row tokenizes the row it replaces ([`Layout::entry`] over the stored
//!   bytes, the one function that indexed them) for the terms it held, and an edit of a searched
//!   collaborative text reads the postings of the terms its window moved;
//! - heads: `[HEADS][number]` → the row's id, creation time, token count and filter values, which
//!   a query reads for each row its postings name;
//! - totals: `[TOTALS]` → how many rows the index holds and their tokens, BM25's `N` and length sum;
//! - documents: `[DOCUMENTS][term]` → how many rows hold the term, its document frequency, so a
//!   query weighs and chooses its terms a key each, never by their postings.
//!
//! Frequencies, counts, lengths and widths are LEB128 varints. The index is a set of engine keys,
//! so the engine's own compaction merges its segments and nothing rebuilds it on open.

use std::cmp::Ordering;
use std::ops::{Bound, ControlFlow};
use std::sync::Arc;

use super::key::{Fields, Key};
use super::Keys;
use crate::data::Data;
use crate::error::StorageError;

pub(crate) const POSTINGS: u8 = 0;
const TOTALS: u8 = 1;
const HEADS: u8 = 2;
const DOCUMENTS: u8 = 3;

/// A token of this many UTF-8 bytes or more is dropped (Tantivy's `RemoveLongFilter::limit(32)`
/// keeps a token only while it is shorter than its limit).
pub(crate) const TERM_BYTES: usize = 32;
/// The tokens a query keeps, in order.
pub(crate) const QUERY_TERMS: usize = 16;
/// The distinct index terms a query scores: its exact and filter terms, then the terms its last
/// token prefixes, in byte order, until this many.
pub(crate) const UNIQUE_TERMS: usize = 64;

const K1: f32 = 1.2;
const B: f32 = 0.75;
/// A term only the last query token prefixes weighs half an exact one.
const PREFIX_BOOST: f32 = 0.5;

/// A search index as the documents keep it: the field it tokenizes, its filter fields, and whether
/// the field is a collaborative text, whose terms follow its rendered text rather than the row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) name: String,
    pub(crate) field: String,
    pub(crate) filters: Vec<Filter>,
    pub(crate) merged: bool,
}

/// A search index's filter field, and the table whose ids the schema types its values as, which
/// its keys pack as an index column's do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Filter {
    pub(crate) field: String,
    pub(crate) ids: Option<Arc<str>>,
}

/// How a searched collaborative text's rendered text moved in one transaction: by the windows
/// its edits changed, each before and after and bounded on both sides by a character that is not
/// alphanumeric (or the text's end), so no token crosses a window's edge.
#[derive(Debug)]
pub(crate) enum Moved {
    Edits(Vec<(String, String)>),
}

impl Moved {
    /// Each term's count change over every window, and the token count's, terms in byte order and
    /// none that nets to zero.
    pub(crate) fn delta(windows: &[(String, String)]) -> (Vec<(String, i64)>, i64) {
        let mut words: Vec<(String, i64)> = Vec::new();
        for (before, after) in windows {
            for (text, sign) in [(before, -1i64), (after, 1)] {
                words.extend(tokens(text).into_iter().map(|word| (word, sign)));
            }
        }
        let length = words.iter().map(|(_, sign)| sign).sum::<i64>();
        words.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let mut delta: Vec<(String, i64)> = Vec::new();
        for (word, sign) in words {
            match delta.last_mut() {
                Some((last, by)) if *last == word => *by += sign,
                _ => delta.push((word, sign)),
            }
        }
        delta.retain(|(_, by)| *by != 0);
        (delta, length)
    }
}

/// The tokens of `text` as Convex's `convex_en` analyzer reads it: each maximal run of
/// alphanumeric characters, dropped at [`TERM_BYTES`] bytes or more before lowercasing, then each
/// character lowercased alone, so a final sigma folds to `σ` as every other does.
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

/// How one row stands in an index beside its terms: its creation time, token count, and its
/// filter values' order keys.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Head {
    pub(crate) creation_time: f64,
    pub(crate) length: u32,
    pub(crate) filters: Vec<Vec<u8>>,
}

/// A row's head and each distinct term with its frequency, in term order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    pub(crate) head: Head,
    pub(crate) terms: Vec<(String, u32)>,
}

impl Layout {
    /// The entry of a row whose fields `fields` hands out, each name and its value's encoding: a
    /// search field that holds no string has no tokens, and a filter value that is no scalar
    /// matches no filter. `text`, when given, is the searched text in place of the row's field: a
    /// collaborative text's rendered text, which the row does not carry.
    pub(crate) fn entry(
        &self,
        fields: &mut dyn Iterator<Item = (&str, &[u8])>,
        creation_time: f64,
        text: Option<&str>,
    ) -> Entry {
        let mut field = None;
        let mut filters = vec![None; self.filters.len()];
        for (name, value) in fields {
            if text.is_none() && Data::head(&self.field) == name {
                field = Data::at(&self.field, value).ok().flatten();
            }
            for (filter, held) in self.filters.iter().zip(&mut filters) {
                if Data::head(&filter.field) == name {
                    *held = Data::at(&filter.field, value).ok().flatten();
                }
            }
        }
        let field = field.and_then(Data::text).unwrap_or_default();
        Entry::new(
            text.unwrap_or(&*field),
            creation_time,
            filters
                .into_iter()
                .zip(&self.filters)
                .map(|(value, filter)| filter_key(value, filter.ids.as_deref()))
                .collect(),
        )
    }

    /// The encodings of the top-level fields the index reads of a row whose fields `fields` hands
    /// out, its searched field's and then each filter's: a row whose creation time and these stand
    /// as they were holds the entry it held.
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

/// Each distinct term of `text` with its frequency, in term order, and its token count.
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

/// The order key of a filter value, encoded as `value` or missing, in a filter field whose text is
/// keyed as `ids` says; one no filter can name is a key no scalar encodes to.
pub(crate) fn filter_key(value: Option<&[u8]>, ids: Option<&str>) -> Vec<u8> {
    let mut key = Vec::new();
    match value {
        None => crate::types::ColValue::Undefined.write_key(&mut key),
        Some(value) => {
            if Data::key(value, &mut key, ids).is_err() {
                return vec![0xFF, 0xFF];
            }
        }
    }
    key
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

    /// Whether the row's filter values equal every `(position, order key)` of `wanted`.
    pub(crate) fn admits(&self, wanted: &[(usize, Vec<u8>)]) -> bool {
        wanted
            .iter()
            .all(|(at, key)| self.filters.get(*at).is_some_and(|held| held == key))
    }
}

/// The next `N` bytes of `bytes`.
fn take<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N], StorageError> {
    let (field, rest) = bytes.split_first_chunk::<N>().ok_or_else(corrupt)?;
    *bytes = rest;
    Ok(*field)
}

/// A posting's term frequency.
fn frequency(bytes: &[u8]) -> Result<u32, StorageError> {
    let mut input = value::Reader::new(bytes);
    let frequency = input.u32().map_err(|_| corrupt())?;
    input.finish().map_err(|_| corrupt())?;
    Ok(frequency)
}

/// A term's document frequency.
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
#[inline(never)]
fn corrupt() -> StorageError {
    StorageError::Decode {
        expected: "a search index entry",
        index: 0,
        got: "a malformed entry".to_owned(),
    }
}

/// How many rows an index holds and their tokens.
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

/// A query's tokens as Convex compiles them: its first [`QUERY_TERMS`] tokens, repeats kept.
/// Each matches the term it spells exactly, and the last also every longer term it prefixes.
#[derive(Clone, Debug, Default)]
pub(crate) struct Terms {
    /// The distinct tokens, in byte order.
    pub(crate) exact: Vec<String>,
    /// The last token.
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

    /// Whether `term` is one the last token prefixes and no token spells; the last token spells
    /// itself, so every such term is longer than it.
    pub(crate) fn expands(&self, term: &str) -> bool {
        self.prefix
            .as_ref()
            .is_some_and(|prefix| term.as_bytes().starts_with(prefix.as_bytes()))
            && !self.exact(term)
    }
}

/// One row holding a term: its number and the term's frequency in it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Hit {
    pub(crate) number: u64,
    pub(crate) frequency: u32,
}

/// A ranked row: its id, score, creation time, and the internal id of the hosted id the store
/// maps it to, when it maps it to one.
pub(crate) type Ranked = (String, f32, f64, Option<[u8; 16]>);

/// Relevance order, as Convex's `PostingListMatch` sorts descending: the higher score first, then
/// the newer row, then the greater internal id.
pub(crate) fn rank(left: &Ranked, right: &Ranked) -> Ordering {
    right
        .1
        .total_cmp(&left.1)
        .then_with(|| right.2.total_cmp(&left.2))
        .then_with(|| Tiebreak::of(right).cmp(&Tiebreak::of(left)))
}

/// One query term's BM25 weight, as Tantivy's `Bm25Weight` computes it in `f32`: `idf × (1 + k1) ×
/// boost`, the document frequency every row holding the term, over the index's totals.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Weight {
    weight: f32,
    average: f32,
}

impl Weight {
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

    /// The term's part of a row's score: `weight × tf / (tf + k1 × (1 − b + b × norm / avg))`.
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

/// The best [`value::Limits::SEARCH_RESULTS`] rows a ranking has offered, in [`rank`] order once read, and how many it
/// offered: a ranking holds its best rows, never every row it matches.
#[derive(Debug, Default)]
pub(crate) struct Ranking {
    best: std::collections::BinaryHeap<Kept>,
    offered: usize,
}

/// A kept row, ordered by [`rank`], so the heap's top is the worst it keeps.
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

impl Ranking {
    /// Offers one scored row: kept while it is among the best [`value::Limits::SEARCH_RESULTS`].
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

    /// The rows kept, unsorted, and how many rows were offered.
    pub(crate) fn ranked(self) -> (Vec<Ranked>, usize) {
        (
            self.best.into_iter().map(|kept| kept.0).collect(),
            self.offered,
        )
    }
}

/// Sorts `ranked` stably by `by`: the one sort every ranking shares.
pub(crate) fn sort(ranked: &mut [Ranked], by: &mut dyn FnMut(&Ranked, &Ranked) -> Ordering) {
    ranked.sort_by(|left, right| by(left, right));
}

/// The field length Tantivy scores a row at: its token count rounded down to one of the 256 values
/// its one-byte field norm encodes (`fieldnorm/code.rs`: 24 exact, then 3 mantissa bits).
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

/// A row's place among equal scores and creation times: a row the store maps to a hosted id by
/// that id's sixteen internal bytes, as Convex's `PostingListMatch` orders them, and a row no
/// hosted id names yet below all of them.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tiebreak<'i> {
    Local(&'i str),
    Hosted([u8; 16]),
}

impl<'i> Tiebreak<'i> {
    fn of(ranked: &'i Ranked) -> Self {
        ranked.3.map_or(Self::Local(&ranked.0), Self::Hosted)
    }
}

/// One search index of one partition of a table's documents.
/// One term's postings, read a chunk at a time by [`Search::next`].
pub(crate) struct Postings {
    lower: Vec<u8>,
    upper: Vec<u8>,
    skip: usize,
    /// The last key read, which the next chunk starts past; `spare` is the buffer the chunk
    /// after reads its last key into, so a cursor allocates its keys once.
    from: Option<Vec<u8>>,
    spare: Vec<u8>,
    buffer: std::collections::VecDeque<Hit>,
    done: bool,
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

    /// The internal id of the hosted id the store maps row `id` to, when it maps it to one.
    pub(crate) fn hosted(&mut self, id: &str) -> Result<Option<[u8; 16]>, StorageError> {
        self.keys.id_mapping_internal(self.identity, self.table, id)
    }

    fn head_key(&self, number: u64) -> Key {
        self.base.clone().tag(HEADS).ordinal(number)
    }

    fn posting_key(&self, term: &str, number: u64) -> Key {
        self.base.clone().tag(POSTINGS).text(term).ordinal(number)
    }

    /// The head the index holds for the row `number`.
    pub(crate) fn head(&mut self, number: u64) -> Result<Option<Head>, StorageError> {
        Ok(self.named(number)?.map(|(head, _)| head))
    }

    /// The head the index holds for the row `number`, and the row's id.
    pub(crate) fn named(&mut self, number: u64) -> Result<Option<(Head, String)>, StorageError> {
        let key = self.head_key(number);
        let table = self.table;
        let mut held = None;
        self.keys.read_with(key, &mut |value| {
            let mut fields = Fields::new(value, 0);
            held = Some(
                super::documents::read_id(&mut fields, table)
                    .and_then(|id| Ok((Head::decode(fields.rest())?, id))),
            );
        })?;
        held.transpose()
    }

    pub(crate) fn totals(&mut self) -> Result<Totals, StorageError> {
        let key = self.base.clone().tag(TOTALS);
        let mut totals = Ok(Totals::default());
        self.keys
            .read_with(key, &mut |value| totals = Totals::decode(value))?;
        totals
    }

    /// Moves each term of `row`, its number and id, by its count in `delta` and its length by
    /// `length`, reading only those terms' postings; a row unindexed stays so.
    pub(crate) fn adjust(
        &mut self,
        row: (u64, &str),
        delta: &[(String, i64)],
        length: i64,
    ) -> Result<(), StorageError> {
        let Some(stored) = self.head(row.0)? else {
            return Ok(());
        };
        let mut before = Vec::with_capacity(delta.len());
        let mut after = Vec::with_capacity(delta.len());
        for (term, by) in delta {
            let key = self.posting_key(term, row.0);
            let mut held = None;
            self.keys
                .read_with(key, &mut |value| held = Some(frequency(value)))?;
            let held = held.transpose()?.unwrap_or(0);
            let now = i64::from(held).saturating_add(*by).max(0);
            before.push((term.clone(), held));
            after.push((term.clone(), u32::try_from(now).unwrap_or(u32::MAX)));
        }
        before.retain(|(_, count)| *count > 0);
        after.retain(|(_, count)| *count > 0);
        let head = Head {
            length: u32::try_from((i64::from(stored.length) + length).max(0)).unwrap_or(u32::MAX),
            ..stored.clone()
        };
        self.change(row, Some(&stored), Some(&head), &before, &after)
    }

    /// Makes the index hold `entry` for `row`, its number and id, whose head it holds as `stored`
    /// with the terms `before`, or nothing once it is `None`; only the terms whose frequency
    /// changes move.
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

    /// Moves the row `number`, whose id is `id`, from `before` (its terms under `was`) to `terms`
    /// under `head`: each term whose frequency differs is written or deleted, then the head and
    /// totals.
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

    /// Whether the index holds `terms` for the row `number`, each at its frequency, and no
    /// other: its head's length is their sum. The bench's audit, never shipped.
    #[cfg(feature = "bench")]
    pub(crate) fn holds(
        &mut self,
        number: u64,
        terms: &[(String, u32)],
    ) -> Result<bool, StorageError> {
        let length = terms.iter().map(|(_, count)| *count).sum::<u32>();
        if self.head(number)?.map(|head| head.length) != Some(length) {
            return Ok(false);
        }
        for (term, count) in terms {
            let mut held = None;
            self.keys
                .read_with(self.posting_key(term, number), &mut |value| {
                    held = Some(frequency(value));
                })?;
            if held.transpose()?.unwrap_or(0) != *count {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Counts one more row holding `term`, or one fewer.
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

    /// How many rows hold exactly `term`: its document frequency.
    pub(crate) fn documents(&mut self, term: &str) -> Result<u64, StorageError> {
        let key = self.documents_key(term);
        let mut held = Ok(0);
        self.keys.read_with(key, &mut |value| held = count(value))?;
        held
    }

    /// `term`'s postings, to read in row order with [`Search::next`].
    pub(crate) fn cursor(&self, term: &str) -> Postings {
        let key = self.base.clone().tag(POSTINGS).text(term);
        let upper = key.end();
        let lower = key.into_bytes();
        let skip = lower.len();
        Postings {
            lower,
            upper,
            skip,
            from: None,
            spare: Vec::new(),
            buffer: std::collections::VecDeque::new(),
            done: false,
        }
    }

    /// The next posting of `postings` whose row `excluded` does not name, in the order of the
    /// rows' numbers, which every term's postings share. A chunk of keys is read at a time, so a
    /// cursor holds a chunk, never a term's postings.
    pub(crate) fn next(
        &mut self,
        postings: &mut Postings,
        excluded: &dyn Fn(u64) -> bool,
    ) -> Result<Option<Hit>, StorageError> {
        const CHUNK: usize = 256;
        while postings.buffer.is_empty() && !postings.done {
            let start = postings
                .from
                .as_deref()
                .map_or(Bound::Included(postings.lower.as_slice()), Bound::Excluded);
            let (mut seen, mut failed) = (0usize, None);
            let mut last = std::mem::take(&mut postings.spare);
            let skip = postings.skip;
            let buffer = &mut postings.buffer;
            self.keys.visit(
                start,
                Bound::Excluded(postings.upper.as_slice()),
                lsm::Order::Asc,
                CHUNK,
                &mut |key, value| {
                    seen += 1;
                    last.clear();
                    last.extend_from_slice(key);
                    let read = Fields::new(key, skip).ordinal().and_then(|number| {
                        if !excluded(number) {
                            let frequency = frequency(value)?;
                            buffer.push_back(Hit { number, frequency });
                        }
                        Ok(())
                    });
                    match read {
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
            postings.done = seen < CHUNK;
            if seen == 0 {
                postings.spare = last;
            } else if let Some(before) = postings.from.replace(last) {
                postings.spare = before;
            }
        }
        Ok(postings.buffer.pop_front())
    }

    /// The first `needed` terms in byte order the query's last token prefixes and no token spells,
    /// of those `held` admits by their document frequency: a key a term, never its postings, in
    /// one scan that stops at the last term it needs.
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
