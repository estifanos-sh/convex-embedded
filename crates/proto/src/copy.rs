//! The device's copy of a text field's canonical text, kept in the store in chunks of a few
//! kilobytes under ordered keys, so opening a field reads its text in one range scan rather than
//! walking every page of its visible tree (protocol §4.1, finding 26). Each canonical change
//! rewrites the chunks it touches; a chunk past `MAX` bytes splits, and an emptied one leaves.

use std::collections::HashMap;
use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Engine, Order};

use crate::device::Error;
use sequence::Change;

/// A chunk's bytes once it splits, and the size the copy is written in.
const MAX: usize = 8 * 1024;
const CHUNK: usize = 4 * 1024;
/// The gap between the keys of chunks written in order, so a split finds a key between two.
const GAP: u64 = 1 << 32;

pub(crate) struct Copy {
    /// The store's keys for this copy: `prefix ‖ key`.
    prefix: Vec<u8>,
    /// Each chunk's key and its scalars, in order.
    chunks: Vec<(u64, usize)>,
    /// Chunks changed since the last `flush`, and chunks deleted.
    dirty: HashMap<u64, String>,
    gone: Vec<u64>,
}

impl Copy {
    fn key(&self, key: u64) -> Vec<u8> {
        let mut out = self.prefix.clone();
        out.extend_from_slice(&key.to_be_bytes());
        out
    }

    /// The copy under `prefix`, read in key order: answers it and its text.
    pub(crate) fn open(engine: &Arc<Engine>, prefix: Vec<u8>) -> Result<(Self, String), Error> {
        let mut high = prefix.clone();
        high.push(0xFF);
        let mut text = String::new();
        let mut chunks = Vec::new();
        for (key, value) in engine.transaction().scan(
            Bound::Included(prefix.as_slice()),
            Bound::Excluded(high.as_slice()),
            Order::Asc,
            usize::MAX,
        )? {
            let at = key
                .get(prefix.len()..)
                .and_then(|rest| <[u8; 8]>::try_from(rest).ok())
                .ok_or(Error::Mismatch("a text chunk's key"))?;
            let chunk = String::from_utf8(value).map_err(|_| Error::Mismatch("a text chunk"))?;
            chunks.push((u64::from_be_bytes(at), chunk.chars().count()));
            text.push_str(&chunk);
        }
        Ok((
            Self {
                prefix,
                chunks,
                dirty: HashMap::new(),
                gone: Vec::new(),
            },
            text,
        ))
    }

    /// A copy of `text` under `prefix`, written in chunks in order into `batch`.
    pub(crate) fn write(prefix: Vec<u8>, text: &str, batch: &mut Batch) -> Self {
        let mut copy = Self {
            prefix,
            chunks: Vec::new(),
            dirty: HashMap::new(),
            gone: Vec::new(),
        };
        let mut start = 0;
        let mut chars = 0;
        let mut at = 1u64;
        for (byte, _) in text
            .char_indices()
            .chain(std::iter::once((text.len(), ' ')))
        {
            if byte - start >= CHUNK || (byte == text.len() && byte > start) {
                batch.write(copy.key(at * GAP), text.as_bytes()[start..byte].to_vec());
                copy.chunks.push((at * GAP, chars));
                at += 1;
                start = byte;
                chars = 0;
            }
            chars += 1;
        }
        copy
    }

    fn read(&self, engine: &Engine, key: u64) -> Result<String, Error> {
        if let Some(text) = self.dirty.get(&key) {
            return Ok(text.clone());
        }
        let bytes = engine
            .read(&self.key(key))?
            .ok_or(Error::Mismatch("a text chunk the copy names"))?;
        String::from_utf8(bytes).map_err(|_| Error::Mismatch("a text chunk"))
    }

    /// The chunk holding scalar `rank` (the last one for the end) and the rank of its first.
    fn at(&self, rank: usize) -> (usize, usize) {
        let mut start = 0;
        for (index, (_, len)) in self.chunks.iter().enumerate() {
            if rank < start + len || index + 1 == self.chunks.len() {
                return (index, start);
            }
            start += len;
        }
        (0, 0)
    }

    fn byte(text: &str, at: usize) -> usize {
        text.char_indices()
            .nth(at)
            .map_or(text.len(), |(byte, _)| byte)
    }

    /// Apply one canonical change.
    pub(crate) fn apply(&mut self, engine: &Engine, change: &Change) -> Result<(), Error> {
        match change {
            Change::Insert { rank, text } => {
                let rank = *rank as usize;
                if self.chunks.is_empty() {
                    let key = GAP;
                    self.chunks.push((key, text.chars().count()));
                    self.dirty.insert(key, text.clone());
                    return Ok(());
                }
                let (index, start) = self.at(rank);
                let (key, len) = self.chunks[index];
                let mut chunk = self.read(engine, key)?;
                chunk.insert_str(Self::byte(&chunk, rank - start), text);
                self.chunks[index].1 = len + text.chars().count();
                if chunk.len() > MAX {
                    self.split(engine, index, chunk)?;
                } else {
                    self.dirty.insert(key, chunk);
                }
            }
            Change::Delete { rank, len } => {
                let mut left = *len as usize;
                let rank = *rank as usize;
                while left > 0 {
                    let (index, start) = self.at(rank);
                    let (key, size) = self.chunks[index];
                    let from = rank - start;
                    let take = left.min(size - from);
                    if take == 0 {
                        return Err(Error::Mismatch("a delete past the copy's end"));
                    }
                    let mut chunk = self.read(engine, key)?;
                    chunk.replace_range(
                        Self::byte(&chunk, from)..Self::byte(&chunk, from + take),
                        "",
                    );
                    left -= take;
                    if chunk.is_empty() {
                        self.chunks.remove(index);
                        self.dirty.remove(&key);
                        self.gone.push(key);
                    } else {
                        self.chunks[index].1 = size - take;
                        self.dirty.insert(key, chunk);
                    }
                }
            }
            _ => return Err(Error::Mismatch("a change a text copy does not hold")),
        }
        Ok(())
    }

    /// Split chunk `index`, holding `chunk`, at its middle scalar; the second half takes a key
    /// between it and the next, every key spread again first when none is left.
    fn split(&mut self, engine: &Engine, index: usize, chunk: String) -> Result<(), Error> {
        self.dirty.insert(self.chunks[index].0, chunk);
        let next = |copy: &Self| {
            copy.chunks
                .get(index + 1)
                .map_or(copy.chunks[index].0 + 2 * GAP, |(key, _)| *key)
        };
        if next(self) - self.chunks[index].0 < 2 {
            self.spread(engine)?;
        }
        let (key, len) = self.chunks[index];
        let middle = key + (next(self) - key) / 2;
        let chunk = self.dirty.remove(&key).unwrap_or_default();
        let half = len / 2;
        let byte = Self::byte(&chunk, half);
        self.dirty.insert(middle, chunk[byte..].to_owned());
        self.dirty.insert(key, chunk[..byte].to_owned());
        self.chunks[index].1 = half;
        self.chunks.insert(index + 1, (middle, len - half));
        Ok(())
    }

    /// Give every chunk a fresh key `GAP` apart, keeping its text: rare, after many splits
    /// between the same two keys.
    fn spread(&mut self, engine: &Engine) -> Result<(), Error> {
        let mut moved = HashMap::new();
        for at in 0..self.chunks.len() {
            let key = self.chunks[at].0;
            let text = self.read(engine, key)?;
            self.gone.push(key);
            let fresh = (at as u64 + 1) * GAP;
            moved.insert(fresh, text);
            self.chunks[at].0 = fresh;
        }
        self.dirty = moved;
        Ok(())
    }

    /// Write the chunks changed since the last flush, and delete the emptied ones.
    pub(crate) fn flush(&mut self, batch: &mut Batch) {
        for key in std::mem::take(&mut self.gone) {
            if !self.dirty.contains_key(&key) {
                batch.delete(self.key(key));
            }
        }
        for (key, text) in std::mem::take(&mut self.dirty) {
            batch.write(self.key(key), text.into_bytes());
        }
    }

    /// The text, read in order.
    pub(crate) fn text(&self, engine: &Engine) -> Result<String, Error> {
        let mut out = String::new();
        for (key, _) in &self.chunks {
            out.push_str(&self.read(engine, *key)?);
        }
        Ok(out)
    }

    /// Forget changes not flushed: the index as it stood, and no dirty chunks.
    pub(crate) fn restore(&mut self, chunks: Vec<(u64, usize)>) {
        self.chunks = chunks;
        self.dirty.clear();
        self.gone.clear();
    }

    #[must_use]
    pub(crate) fn chunks(&self) -> Vec<(u64, usize)> {
        self.chunks.clone()
    }
}
