//! A table's full-text indexes, inside its documents' partition ([`super::documents`]) under
//! `[SEARCH][index]`, each kept in the transaction that writes the row:
//!
//! - postings: `[POSTINGS][term][id]` → the term's frequency in the row;
//! - terms: `[TERMS][id][term]` → the same frequency, so a rewrite, delete or edit of a row moves
//!   the postings of the terms it changes, term by term, without the row's old data;
//! - heads: `[HEADS][id]` → the row's creation time, token count and filter values, which a query
//!   reads for each row its postings name;
//! - totals: `[TOTALS]` → how many rows the index holds and their tokens, BM25's `N` and length sum.
//!
//! The index is a set of engine keys, so the engine's own compaction merges its segments and
//! nothing rebuilds it on open. A term's document frequency is the postings a query reads for it.

use std::cmp::Ordering;
use std::ops::Bound;

use super::key::{Fields, Key};
use super::Keys;
use crate::data::Data;
use crate::error::StorageError;

#[cfg(feature = "testkit")]
thread_local! {
    /// Engine keys spent indexing collaborative texts' edits, so a cost gate counts them alone.
    pub static TEXT_INDEX_WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

const POSTINGS: u8 = 0;
const TERMS: u8 = 1;
const TOTALS: u8 = 2;
const HEADS: u8 = 3;

/// A token of this many UTF-8 bytes or more is dropped (Tantivy's `RemoveLongFilter::limit(32)`
/// keeps a token only while it is shorter than its limit).
pub(crate) const TERM_BYTES: usize = 32;
/// The tokens a query keeps, in order.
pub(crate) const QUERY_TERMS: usize = 16;
/// The distinct index terms a query scores: its exact and filter terms, then the terms its last
/// token prefixes, in byte order, until this many.
pub(crate) const UNIQUE_TERMS: usize = 64;
/// The results a query ranks: past them nothing is returned.
pub(crate) const RESULTS: usize = 1024;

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
    pub(crate) filters: Vec<String>,
    pub(crate) merged: bool,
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
    /// The entry of a row whose fields are `fields`: a search field that holds no string has no
    /// tokens, and a filter value that is no scalar matches no filter.
    pub(crate) fn entry(&self, fields: &crate::data::Fields, creation_time: f64) -> Entry {
        let text = match Data::path(fields, &self.field) {
            Some(value::Value::String(text)) => text.as_str(),
            _ => "",
        };
        let filters = self
            .filters
            .iter()
            .map(|field| filter_key(Data::path(fields, field)))
            .collect();
        Entry::new(text, creation_time, filters)
    }
}

impl Entry {
    pub(crate) fn new(text: &str, creation_time: f64, filters: Vec<Vec<u8>>) -> Self {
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

/// A filter value's order key; one no filter can name is a key no scalar encodes to.
pub(crate) fn filter_key(value: Option<&value::Value>) -> Vec<u8> {
    Data::col(value).map_or_else(|_| vec![0xFF, 0xFF], |value| value.encode_key())
}

impl Head {
    fn encode(&self) -> Vec<u8> {
        let mut out = self.creation_time.to_bits().to_be_bytes().to_vec();
        out.extend_from_slice(&self.length.to_be_bytes());
        for filter in &self.filters {
            out.extend_from_slice(&u32::try_from(filter.len()).unwrap_or(0).to_be_bytes());
            out.extend_from_slice(filter);
        }
        out
    }

    fn decode(mut bytes: &[u8]) -> Result<Self, StorageError> {
        let creation_time = f64::from_bits(u64::from_be_bytes(take(&mut bytes)?));
        let length = u32::from_be_bytes(take(&mut bytes)?);
        let mut filters = Vec::new();
        while !bytes.is_empty() {
            let width = usize::try_from(u32::from_be_bytes(take(&mut bytes)?)).unwrap_or(0);
            let (filter, rest) = bytes.split_at_checked(width).ok_or_else(corrupt)?;
            filters.push(filter.to_vec());
            bytes = rest;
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

fn frequency(mut bytes: &[u8]) -> Result<u32, StorageError> {
    Ok(u32::from_be_bytes(take(&mut bytes)?))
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

/// One row holding a term: its id and the term's frequency in it, then, once its head is read,
/// its creation time and length and whether it passes the query's filters.
#[derive(Clone, Debug)]
pub(crate) struct Hit {
    pub(crate) id: String,
    pub(crate) frequency: u32,
    pub(crate) creation_time: f64,
    pub(crate) length: u32,
    pub(crate) admitted: bool,
}

impl Hit {
    pub(crate) fn new(id: String, frequency: u32) -> Self {
        Self {
            id,
            frequency,
            creation_time: 0.0,
            length: 0,
            admitted: false,
        }
    }
}

/// An index term a query scores: whether a token spells it, and every row holding it.
#[derive(Debug)]
pub(crate) struct Term {
    pub(crate) name: String,
    pub(crate) exact: bool,
    pub(crate) hits: Vec<Hit>,
}

/// The index terms a query scores, in byte order.
#[derive(Debug, Default)]
pub(crate) struct Chosen {
    pub(crate) terms: Vec<Term>,
}

/// A ranked row: its id, score and creation time.
pub(crate) type Ranked = (String, f32, f64);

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

impl Chosen {
    /// The rows holding `term`, placed in byte order when the query does not score it yet.
    pub(crate) fn hits(&mut self, term: &str, exact: bool) -> &mut Vec<Hit> {
        let at = match self
            .terms
            .binary_search_by(|held| held.name.as_str().cmp(term))
        {
            Ok(at) => at,
            Err(at) => {
                self.terms.insert(
                    at,
                    Term {
                        name: term.to_owned(),
                        exact,
                        hits: Vec::new(),
                    },
                );
                at
            }
        };
        &mut self.terms[at].hits
    }

    pub(crate) fn scores(&self, term: &str) -> bool {
        self.terms
            .binary_search_by(|held| held.name.as_str().cmp(term))
            .is_ok()
    }

    /// Each admitted row's BM25 score over `totals` as Tantivy's `Bm25Weight` computes it in
    /// `f32`: per term `idf × (1 + k1) × boost × tf / (tf + k1 × (1 − b + b × norm / avg))`, the
    /// document frequency every row holding the term, summed over the terms in byte order.
    #[expect(
        clippy::cast_precision_loss,
        reason = "Tantivy converts its counts to f32 exactly so"
    )]
    pub(crate) fn scored(self, totals: Totals) -> Vec<Ranked> {
        let rows = totals.rows as f32;
        let average = totals.tokens as f32 / rows;
        let mut parts: Vec<Ranked> = Vec::new();
        for Term { exact, hits, .. } in self.terms {
            let held = u64::try_from(hits.len()).unwrap_or(u64::MAX);
            let idf =
                (1.0 + (totals.rows.saturating_sub(held) as f32 + 0.5) / (held as f32 + 0.5)).ln();
            let weight = idf * (1.0 + K1) * if exact { 1.0 } else { PREFIX_BOOST };
            for hit in hits.into_iter().filter(|hit| hit.admitted) {
                let norm = K1 * (1.0 - B + B * fieldnorm(hit.length) as f32 / average);
                let frequency = hit.frequency as f32;
                parts.push((
                    hit.id,
                    weight * (frequency / (frequency + norm)),
                    hit.creation_time,
                ));
            }
        }
        // Stable, so each row's parts stay in term order and add up as Tantivy's sum does.
        sort(&mut parts, &mut |left, right| left.0.cmp(&right.0));
        let mut scored: Vec<Ranked> = Vec::with_capacity(parts.len());
        for (id, score, creation_time) in parts {
            match scored.last_mut() {
                Some(last) if last.0 == id => last.1 += score,
                _ => scored.push((id, score, creation_time)),
            }
        }
        scored
    }
}

/// A row id's place among equal scores and creation times: a deployment id by its internal id's
/// sixteen bytes, as Convex's `PostingListMatch` orders them, and any other id after none of them.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Tiebreak<'i> {
    Local(&'i str),
    Hosted([u8; 16]),
}

impl<'i> Tiebreak<'i> {
    /// A deployment id is base32 text of its table number, internal id and a two-byte checksum.
    pub(crate) fn new(id: &'i str) -> Self {
        const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
        let mut bytes = Vec::with_capacity(id.len() * 5 / 8);
        let (mut acc, mut bits) = (0u32, 0u32);
        for &char in id.as_bytes() {
            let Some(value) = ALPHABET.iter().position(|held| *held == char) else {
                return Self::Local(id);
            };
            acc = (acc << 5) | u32::try_from(value).unwrap_or(0);
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                bytes.push(u8::try_from((acc >> bits) & 0xFF).unwrap_or(0));
            }
        }
        match bytes
            .len()
            .checked_sub(18)
            .and_then(|at| bytes.get(at..at + 16))
        {
            Some(internal) if bytes.len() >= 19 => {
                internal.try_into().map_or(Self::Local(id), Self::Hosted)
            }
            _ => Self::Local(id),
        }
    }
}

/// One search index of one partition of a table's documents.
pub(crate) struct Search<'k, 't> {
    keys: &'k mut Keys<'t>,
    base: Key,
    table: &'k str,
}

impl<'k, 't> Search<'k, 't> {
    pub(crate) fn new(keys: &'k mut Keys<'t>, base: Key, table: &'k str) -> Self {
        Self { keys, base, table }
    }

    fn head_key(&self, id: &str) -> Key {
        super::documents::id_field(self.base.clone().tag(HEADS), self.table, id)
    }

    fn terms_key(&self, id: &str) -> Key {
        super::documents::id_field(self.base.clone().tag(TERMS), self.table, id)
    }

    fn posting_key(&self, term: &str, id: &str) -> Key {
        super::documents::id_field(self.base.clone().tag(POSTINGS).text(term), self.table, id)
    }

    /// The head the index holds for `id`.
    pub(crate) fn head(&mut self, id: &str) -> Result<Option<Head>, StorageError> {
        let key = self.head_key(id);
        let mut held = None;
        self.keys.read_with(key.as_bytes(), &mut |value| {
            held = Some(Head::decode(value));
        })?;
        held.transpose()
    }

    /// The terms the index holds for `id`, with their frequencies, in term order.
    fn terms(&mut self, id: &str) -> Result<Vec<(String, u32)>, StorageError> {
        let key = self.terms_key(id);
        let skip = key.as_bytes().len();
        let end = key.end();
        let mut out = Vec::new();
        let mut failed = None;
        self.keys.visit(
            Bound::Included(key.as_bytes()),
            Bound::Excluded(&end),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, value| {
                let read = Fields::new(key, skip)
                    .text()
                    .and_then(|term| Ok((term, frequency(value)?)));
                match read {
                    Ok(term) => out.push(term),
                    Err(error) => failed = Some(error),
                }
            },
        )?;
        failed.map_or(Ok(out), Err)
    }

    pub(crate) fn totals(&mut self) -> Result<Totals, StorageError> {
        let key = self.base.clone().tag(TOTALS);
        let mut totals = Ok(Totals::default());
        self.keys
            .read_with(key.as_bytes(), &mut |value| totals = Totals::decode(value))?;
        totals
    }

    /// Moves `id` to `head`, keeping the terms and length it holds; `false` when it holds none.
    pub(crate) fn rehead(&mut self, id: &str, mut head: Head) -> Result<bool, StorageError> {
        let Some(stored) = self.head(id)? else {
            return Ok(false);
        };
        head.length = stored.length;
        self.change(id, Some(&stored), Some(&head), &[], &[])?;
        Ok(true)
    }

    /// Moves each term of `id` by its count in `delta` and its length by `length`, reading only
    /// those terms; `id` unindexed stays so.
    pub(crate) fn adjust(
        &mut self,
        id: &str,
        delta: &[(String, i64)],
        length: i64,
    ) -> Result<(), StorageError> {
        let Some(stored) = self.head(id)? else {
            return Ok(());
        };
        let mut before = Vec::with_capacity(delta.len());
        let mut after = Vec::with_capacity(delta.len());
        for (term, by) in delta {
            let key = self.terms_key(id).text(term);
            let mut held = None;
            self.keys
                .read_with(key.as_bytes(), &mut |value| held = Some(frequency(value)))?;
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
        self.change(id, Some(&stored), Some(&head), &before, &after)
    }

    /// Makes the index hold `entry` for `id`, or nothing once it is `None`; only the terms whose
    /// frequency changes move.
    pub(crate) fn write(&mut self, id: &str, entry: Option<&Entry>) -> Result<(), StorageError> {
        let stored = self.head(id)?;
        let before = if stored.is_some() {
            self.terms(id)?
        } else {
            Vec::new()
        };
        let terms = entry.map_or(&[][..], |entry| entry.terms.as_slice());
        self.change(
            id,
            stored.as_ref(),
            entry.map(|entry| &entry.head),
            &before,
            terms,
        )
    }

    /// Moves `id` from `before` (its terms under `was`) to `terms` under `head`: each term whose
    /// frequency differs is written or deleted, then the head and totals.
    pub(crate) fn change(
        &mut self,
        id: &str,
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
            let posting = self.posting_key(term, id).into_bytes();
            let listed = self.terms_key(id).text(term).into_bytes();
            if after == 0 {
                self.keys.delete(posting);
                self.keys.delete(listed);
            } else {
                self.keys.write(posting, after.to_be_bytes().to_vec());
                self.keys.write(listed, after.to_be_bytes().to_vec());
            }
        }
        if was == head {
            return Ok(());
        }
        let mut totals = self.totals()?;
        if let Some(was) = was {
            totals.remove(was);
        }
        let key = self.head_key(id).into_bytes();
        match head {
            Some(head) => {
                totals.add(head);
                self.keys.write(key, head.encode());
            }
            None => self.keys.delete(key),
        }
        let key = self.base.clone().tag(TOTALS);
        self.keys.write(key.into_bytes(), totals.encode());
        Ok(())
    }

    /// Every row holding exactly `term`, skipping the rows `excluded` names.
    pub(crate) fn postings(
        &mut self,
        term: &str,
        excluded: &dyn Fn(&str) -> bool,
        out: &mut Vec<Hit>,
    ) -> Result<(), StorageError> {
        let key = self.base.clone().tag(POSTINGS).text(term);
        let end = key.end();
        let lower = key.into_bytes();
        self.scan(&lower, &end, excluded, &mut |_, hit| {
            out.push(hit);
            true
        })
    }

    /// The first `needed` terms in byte order the query's last token prefixes and no token spells,
    /// each with every row holding it, skipping the rows in `excluded`; a term only excluded rows
    /// hold is none. The scan stops at the first row of the term past them.
    pub(crate) fn expansions(
        &mut self,
        terms: &Terms,
        needed: usize,
        excluded: &dyn Fn(&str) -> bool,
    ) -> Result<Vec<Term>, StorageError> {
        let mut out: Vec<Term> = Vec::new();
        let Some(prefix) = &terms.prefix else {
            return Ok(out);
        };
        if needed == 0 {
            return Ok(out);
        }
        let key = self.base.clone().tag(POSTINGS).fixed(prefix.as_bytes());
        let end = key.end();
        let lower = key.into_bytes();
        self.scan(&lower, &end, excluded, &mut |term, hit| {
            if !terms.expands(term) {
                return true;
            }
            let full = out.len() == needed;
            match out.last_mut() {
                Some(last) if last.name == term => last.hits.push(hit),
                _ if full => return false,
                _ => out.push(Term {
                    name: term.to_owned(),
                    exact: false,
                    hits: vec![hit],
                }),
            }
            true
        })?;
        Ok(out)
    }

    /// Hands each posting in `[lower, upper)` whose row `excluded` does not name to `take` with
    /// its term, a chunk of keys at a time, until `take` answers `false`.
    fn scan(
        &mut self,
        lower: &[u8],
        upper: &[u8],
        excluded: &dyn Fn(&str) -> bool,
        take: &mut dyn FnMut(&str, Hit) -> bool,
    ) -> Result<(), StorageError> {
        const CHUNK: usize = 256;
        let skip = self.base.clone().tag(POSTINGS).as_bytes().len();
        let table = self.table;
        let mut from: Option<Vec<u8>> = None;
        loop {
            let (mut seen, mut last, mut done, mut failed) = (0usize, None, false, None);
            let start = from
                .as_deref()
                .map_or(Bound::Included(lower), Bound::Excluded);
            self.keys.visit(
                start,
                Bound::Excluded(upper),
                lsm::Order::Asc,
                CHUNK,
                &mut |key, value| {
                    seen += 1;
                    if done || failed.is_some() {
                        return;
                    }
                    last = Some(key.to_vec());
                    let mut fields = Fields::new(key, skip);
                    let read = fields.text().and_then(|term| {
                        let id = super::documents::read_id(&mut fields, table)?;
                        if excluded(&id) {
                            return Ok(true);
                        }
                        let frequency = frequency(value)?;
                        Ok(take(&term, Hit::new(id, frequency)))
                    });
                    match read {
                        Ok(more) => done = !more,
                        Err(error) => failed = Some(error),
                    }
                },
            )?;
            if let Some(error) = failed {
                return Err(error);
            }
            if done || seen < CHUNK {
                return Ok(());
            }
            from = last;
        }
    }
}
