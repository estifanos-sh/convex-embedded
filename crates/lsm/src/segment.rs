//! An immutable sorted run. Blocks of entries, each `[length u32][size u32]` then the entries and
//! the block's restarts packed ([`crate::block`]) and sealed at the block's number under the
//! segment's salt, `length` bytes of them unpacking to `size` bytes, then the tag, which covers
//! them, the header, the segment's id and where the block lies (docs/spec/storage/cipher.md,
//! Units; Nonce). An entry is
//! `[shared varint][suffix length varint][suffix][value varint]` and, when present, the
//! value: the key is the first `shared` bytes of the key before it in the block then the suffix,
//! so keys that share a table, partition and index prefix store it once per run of entries; the
//! value varint is 0 for a deletion and the value's length plus one otherwise. Every
//! `RESTART`th entry, from the first, shares nothing and so holds its whole key: a restart. The
//! entries are followed by each restart's offset `[u32]` and their count `[u32]`, so a read finds
//! a key in a block unpacked, by a search of its restarts and a walk of one run, and the cache
//! keeps blocks unpacked. Then the segment's table, laid out as a read uses it
//! ([`crate::index`]): its block index, range deletions, Bloom filter over the keys it holds that
//! `Options::filtered` admits, the work its entries stand for ([`Segment::work`]), the bytes its deletions hide in older
//! segments ([`Segment::hidden`]) and the segment's own id, which an open checks against the id it
//! was asked for, so a file never stands for another segment, the whole table sealed as one message;
//! then a footer `[table offset u64][table length u32][nonce 12][tag 16][magic u32]`.

use std::cmp::Ordering;
use std::ops::Bound;
use std::sync::Arc;

use crate::block;
use crate::cache::Cache;
use crate::cipher::{Cipher, Data, Kind, NONCE, Stream, TAG};
use crate::engine::Admit;
use crate::filter::{self, Filter};
use crate::frame::{Item, Source, length, varint};
use crate::index::{Closed, Index, Keys, word};
use crate::range::Ranges;
use crate::{Error, File, Io};

const BLOCK: usize = 4 * 1024;
/// Bytes of closed blocks a builder writes at once: an OPFS write costs about 4 µs a call beside
/// its bytes, so 16 KiB writes move 3.5 GB/s in Chromium where 256 KiB writes move 12.
pub(crate) const WRITE: usize = 256 * 1024;
/// Bytes a scan's first read of uncached blocks takes: one block, so a short scan reads about
/// what it returns. Each later read of the same scan doubles it, up to `READAHEAD_MAX`.
const READAHEAD: usize = BLOCK;
/// The readahead of every segment a scan or merge reads together: each one's share is its most.
const READAHEAD_MAX: usize = 512 * 1024;
/// Blocks a scan caches like a point read's before it caches the rest cold: a short scan repeats
/// like a point read, and a long one must not evict the working set.
const CACHED: usize = 2;
const FOOTER: usize = 16 + NONCE + TAG;
/// Blocks of one input a merge's hot check looks at for one block it writes: an output block
/// holds about one input block's entries, and a few more cover the edges of its range.
const HOT: usize = 8;
const MAGIC: u32 = 0x4c53_4d3a;
/// A block's length and size.
const HEADER: usize = 8;
/// Where a segment's table is sealed under its salt: past every block's number.
const TABLE: u64 = u64::MAX;
/// Entries from one restart to the next: a read of a key walks at most this many.
pub(crate) const RESTART: usize = 16;

pub(crate) struct Segment {
    pub(crate) id: u64,
    file: Arc<dyn File>,
    cipher: Arc<Cipher>,
    /// The salt its blocks are sealed under, each at its number, and its table at [`TABLE`]
    /// (docs/spec/storage/cipher.md, Nonce).
    salt: [u8; NONCE],
    table: Index,
    cache: Arc<Cache>,
    /// The work its entries stand for: each key, value and nine bytes, as folds and merges count
    /// it, so which runs merge is a function of the entries.
    pub(crate) work: u64,
    /// The entries it holds that are values, not deletions.
    pub(crate) values: u64,
    /// The bytes its deletions hide in the segments older than it when it was written: each
    /// deletion's the entry it hides, and each range's the blocks it spans.
    pub(crate) hidden: u64,
}

/// A segment being written, one entry at a time, so a merge can write it across many calls. Its
/// file becomes a segment only when `finish` syncs it.
pub(crate) struct Builder {
    id: u64,
    file: Arc<dyn File>,
    at: u64,
    out: Vec<u8>,
    blocks: Closed,
    /// Each block's last key, which a merge's hot check reads.
    lasts: Keys,
    block: Vec<u8>,
    /// The open block's first key, while it holds an entry.
    first: Vec<u8>,
    /// The key pushed last into the open block, which the next one shares its prefix with.
    last: Vec<u8>,
    /// The open block's restarts: where each lies in it.
    restarts: Vec<u32>,
    /// Entries in the open block.
    entries: usize,
    /// The bits of every key `filtered` admits, set as it is pushed into a filter sized for the
    /// most keys the builder was opened for, and folded to those keys once they are all in.
    filter: Filter,
    filtered: fn(&[u8]) -> bool,
    /// Keys pushed that the filter holds.
    count: usize,
    work: u64,
    values: u64,
    hidden: u64,
    /// Entry bytes the blocks in `out` hold, and those written since the file last synced:
    /// writes and syncs are paced by the entries.
    buffered: usize,
    unsynced: u64,
    /// The table and footer once every entry is in, and how much of it is written.
    tail: Option<Tail>,
    /// The entries of the block closed last, and whether `closed` has answered it yet: a merge
    /// caches it when the blocks it replaces were hot.
    last_block: Vec<u8>,
    fresh: bool,
    /// The block being closed, packed.
    packed: Vec<u8>,
    packer: block::Packer,
    cipher: Arc<Cipher>,
    /// The salt drawn for this file, which the footer stores: no other builder seals under it.
    salt: [u8; NONCE],
}

struct Tail {
    stage: Stage,
    ranges: Ranges,
    /// The lines the filter folds to.
    lines: usize,
    /// The table's one message, sealed as its bytes are written, until the footer takes its tag.
    stream: Option<Stream>,
    /// The table bytes a write seals before it lays them down.
    sealed: Vec<u8>,
    /// The table's bytes encoded so far, made at the size the whole table takes: the segment
    /// reads it in place once sealed.
    table: Vec<u8>,
    /// Table bytes written so far.
    written: usize,
    /// The heap bytes of the first keys the index part has passed.
    heap: usize,
}

/// What a seal writes next. Each stage advances by a bounded share of the budget, so a step
/// spends on a segment's table what it spends on its entries, however large the segment.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Folding the filter's lines to the size its keys call for, from this line on.
    Fold(usize),
    /// A part of the block index, from this block on.
    Index(Part, usize),
    /// The range deletions and the filter's length.
    Ranges,
    /// Writing the filter, from this word on.
    Filter(usize),
    /// The work and the footer, then the sync.
    Footer,
    Whole,
}

/// The block index's parts, in the table's order: each block's word, end, work, first key's end in
/// the heap, then the heap.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Words,
    Ends,
    Works,
    Keys,
    Heap,
}

/// Entry bytes a builder writes between syncs, so the sync that finishes a large segment covers
/// only its tail.
const SYNC_EVERY: u64 = 8 * 1024 * 1024;

impl Builder {
    /// A builder of segment `id`, whose filter will hold at most `keys` keys, those `filtered`
    /// admits.
    pub(crate) fn open(
        io: &dyn Io,
        base: &str,
        id: u64,
        keys: usize,
        filtered: fn(&[u8]) -> bool,
        cipher: &Arc<Cipher>,
    ) -> Result<Self, Error> {
        let file = io.open(&Segment::name(base, id))?;
        file.truncate(0)?;
        Ok(Self {
            id,
            file,
            at: 0,
            out: Vec::with_capacity(WRITE + BLOCK + HEADER + TAG),
            blocks: Closed::default(),
            lasts: Keys::default(),
            block: Vec::with_capacity(BLOCK + 1024),
            first: Vec::new(),
            last: Vec::new(),
            restarts: Vec::new(),
            entries: 0,
            filter: Filter::sized(keys),
            filtered,
            count: 0,
            work: 0,
            values: 0,
            hidden: 0,
            buffered: 0,
            unsynced: 0,
            tail: None,
            last_block: Vec::new(),
            fresh: false,
            packed: Vec::with_capacity(BLOCK + 1024),
            packer: block::Packer::default(),
            salt: cipher.salt(),
            cipher: Arc::clone(cipher),
        })
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// The block closed since the last call, once: its number and its first and last keys.
    pub(crate) fn closed(&mut self) -> Option<(usize, &[u8], &[u8])> {
        if !std::mem::take(&mut self.fresh) {
            return None;
        }
        let number = self.blocks.len().checked_sub(1)?;
        Some((number, self.blocks.first(number), self.lasts.get(number)))
    }

    /// Caches the block closed last under this segment, as a block reads keep hitting, so the
    /// segment serves them once it is published. Costs a copy of one block.
    pub(crate) fn carry(&self, cache: &Cache) -> Result<(), Error> {
        let Some(number) = self.blocks.len().checked_sub(1) else {
            return Ok(());
        };
        let block = Arc::new(Block::open(self.last_block.clone())?);
        cache.warm(self.id, number, &block);
        Ok(())
    }

    /// Counts `bytes` of older segments its deletions hide.
    pub(crate) fn hide(&mut self, bytes: u64) {
        self.hidden = self.hidden.saturating_add(bytes);
    }

    /// Appends an entry; entries come sorted and unique by key.
    pub(crate) fn push(&mut self, key: &[u8], value: Option<&[u8]>) -> Result<(), Error> {
        if (self.filtered)(key) {
            self.filter.insert(filter::hash(key));
            self.count += 1;
        }
        self.work += (key.len() + value.map_or_default(<[u8]>::len) + 9) as u64;
        self.values += u64::from(value.is_some());
        let before = self.block.len();
        if before == 0 {
            self.first.clear();
            self.first.extend_from_slice(key);
        }
        let shared = if self.entries.is_multiple_of(RESTART) {
            self.restarts.push(length(before));
            0
        } else {
            common(&self.last, key)
        };
        self.entries += 1;
        varint(&mut self.block, shared);
        varint(&mut self.block, key.len() - shared);
        self.block.extend_from_slice(&key[shared..]);
        self.last.clear();
        self.last.extend_from_slice(key);
        match value {
            Some(value) => {
                varint(&mut self.block, value.len() + 1);
                self.block.extend_from_slice(value);
            }
            None => varint(&mut self.block, 0),
        }
        if self.block.len() >= BLOCK {
            self.close_block()?;
        }
        Ok(())
    }

    fn close_block(&mut self) -> Result<(), Error> {
        if self.block.is_empty() {
            return Ok(());
        }
        for restart in &self.restarts {
            self.block.extend_from_slice(&restart.to_le_bytes());
        }
        self.block
            .extend_from_slice(&length(self.restarts.len()).to_le_bytes());
        self.restarts.clear();
        self.entries = 0;
        self.packer.pack(&self.block, &mut self.packed)?;
        let packed = &self.packed;
        let at = self.at + self.out.len() as u64;
        let nonce = Cipher::at(self.salt, self.blocks.len() as u64);
        self.blocks.push(
            &self.first,
            at,
            length(packed.len() + HEADER + TAG),
            self.work,
        );
        self.lasts.push(&self.last);
        let mut head = [0u8; 8];
        head[..4].copy_from_slice(&length(packed.len()).to_le_bytes());
        head[4..].copy_from_slice(&length(self.block.len()).to_le_bytes());
        #[cfg(feature = "counters")]
        crate::counted::AEAD.seal(&nonce);
        self.out.extend_from_slice(&head);
        let start = self.out.len();
        self.out.extend_from_slice(packed);
        let data = Block::data(&self.cipher, self.id, at, head);
        let tag = self.cipher.seal(&data, &nonce, &mut self.out[start..]);
        self.out.extend_from_slice(&tag);
        self.fresh = true;
        self.buffered += packed.len();
        std::mem::swap(&mut self.block, &mut self.last_block);
        self.block.clear();
        if self.out.len() >= WRITE {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Error> {
        self.file.write(self.at, &self.out)?;
        self.at += self.out.len() as u64;
        self.out.clear();
        self.unsynced += self.buffered as u64;
        self.buffered = 0;
        if self.unsynced >= SYNC_EVERY {
            self.file.order()?;
            self.unsynced = 0;
        }
        Ok(())
    }

    /// Work its seal has left, as [`Self::seal`] spends it: folding the filter to the keys
    /// pushed, then writing the table, which grows with each block closed until the seal starts.
    pub(crate) fn sealing(&self) -> u64 {
        let table = self.table(0, self.filter.folded(self.count) * filter::LINE) + FOOTER;
        let fold = |from: usize, lines: usize| {
            let gather = self.filter.gather(lines);
            if gather > 1 {
                lines.saturating_sub(from) * gather * filter::LINE
            } else {
                1
            }
        };
        let left = match &self.tail {
            None => fold(0, self.filter.folded(self.count)) + table,
            Some(tail) => match tail.stage {
                Stage::Fold(from) => fold(from, tail.lines) + table,
                Stage::Whole => 0,
                _ => table.saturating_sub(tail.table.len()).max(1),
            },
        };
        left as u64
    }

    /// Writes up to about `budget` bytes of the table and footer that follow the last entry,
    /// syncing the file once all are written; answers the work done and whether the segment is
    /// whole. A large segment's table is built and written across many calls.
    pub(crate) fn seal(&mut self, ranges: &Ranges, budget: usize) -> Result<(usize, bool), Error> {
        if self.tail.is_none() {
            self.close_block()?;
            self.flush()?;
            let nonce = Cipher::at(self.salt, TABLE);
            #[cfg(feature = "counters")]
            crate::counted::AEAD.seal(&nonce);
            let data = Self::table_data(&self.cipher, self.id, self.at);
            self.tail = Some(Tail {
                stage: Stage::Fold(0),
                ranges: ranges.clone(),
                lines: self.filter.folded(self.count),
                stream: Some(self.cipher.stream(&data, &nonce)),
                sealed: Vec::new(),
                table: Vec::new(),
                written: 0,
                heap: 0,
            });
        }
        let Some(mut tail) = self.tail.take() else {
            return Ok((0, false));
        };
        let done = self.sealed(&mut tail, budget.max(1));
        self.tail = Some(tail);
        done
    }

    fn sealed(&mut self, tail: &mut Tail, budget: usize) -> Result<(usize, bool), Error> {
        let mut spent = 0;
        while spent < budget && tail.stage != Stage::Whole {
            let left = budget - spent;
            spent += match tail.stage {
                Stage::Fold(from) => {
                    let read = self.filter.gather(tail.lines) * filter::LINE;
                    let end = if read > filter::LINE {
                        tail.lines.min(from + left.div_ceil(read))
                    } else {
                        tail.lines
                    };
                    if read > filter::LINE {
                        self.filter.fold(tail.lines, from, end);
                    }
                    tail.stage = if end < tail.lines {
                        Stage::Fold(end)
                    } else {
                        self.filter.truncate(tail.lines);
                        self.head(tail);
                        Stage::Index(Part::Words, 0)
                    };
                    if read > filter::LINE {
                        (end - from) * read
                    } else {
                        1
                    }
                }
                Stage::Index(part, from) => self.index(tail, part, from, left),
                Stage::Ranges => {
                    let start = tail.table.len();
                    let table = &mut tail.table;
                    table.extend_from_slice(&length(tail.ranges.iter().count()).to_le_bytes());
                    for (lower, upper) in tail.ranges.iter() {
                        for bound in [lower, upper] {
                            table.extend_from_slice(&length(bound.len()).to_le_bytes());
                            table.extend_from_slice(bound);
                        }
                    }
                    table.extend_from_slice(&length(self.filter.bytes()).to_le_bytes());
                    tail.stage = Stage::Filter(0);
                    table.len() - start
                }
                Stage::Filter(from) => {
                    let total = self.filter.words();
                    let end = total.min(from + left.div_ceil(8));
                    for at in from..end {
                        self.filter.write_word(at, &mut tail.table);
                    }
                    tail.stage = if end < total {
                        Stage::Filter(end)
                    } else {
                        Stage::Footer
                    };
                    (end - from) * 8
                }
                Stage::Footer => {
                    tail.table.extend_from_slice(&self.work.to_le_bytes());
                    tail.table.extend_from_slice(&self.values.to_le_bytes());
                    tail.table.extend_from_slice(&self.hidden.to_le_bytes());
                    tail.table.extend_from_slice(&self.id.to_le_bytes());
                    let at = tail.written;
                    self.seal_table(tail);
                    let tag = tail.stream.take().map_or_default(Stream::finish);
                    let footer = &mut tail.sealed;
                    footer.extend_from_slice(&self.at.to_le_bytes());
                    footer.extend_from_slice(&length(tail.table.len()).to_le_bytes());
                    footer.extend_from_slice(&self.salt);
                    footer.extend_from_slice(&tag);
                    footer.extend_from_slice(&MAGIC.to_le_bytes());
                    self.file.write(self.at + at as u64, footer)?;
                    self.file.order().map_err(|_| Error::Indeterminate)?;
                    tail.stage = Stage::Whole;
                    FOOTER
                }
                Stage::Whole => 0,
            };
        }
        self.write(tail)?;
        Ok((spent, tail.stage == Stage::Whole))
    }

    /// Encodes up to about `left` bytes of the block index's `part` from block `from` on.
    fn index(&self, tail: &mut Tail, part: Part, from: usize, left: usize) -> usize {
        let start = tail.table.len();
        let blocks = &self.blocks;
        let prefix = blocks.prefix().len();
        let mut at = from;
        while at < blocks.len() && tail.table.len() - start < left {
            let suffix = &blocks.first(at)[prefix..];
            let table = &mut tail.table;
            match part {
                Part::Words => table.extend_from_slice(&word(suffix).to_le_bytes()),
                Part::Ends => table.extend_from_slice(&blocks.end(at).to_le_bytes()),
                Part::Works => table.extend_from_slice(&blocks.work(at).to_le_bytes()),
                Part::Keys => {
                    tail.heap += suffix.len();
                    table.extend_from_slice(&length(tail.heap).to_le_bytes());
                }
                Part::Heap => table.extend_from_slice(suffix),
            }
            at += 1;
        }
        tail.stage = match (at == blocks.len(), part) {
            (false, _) => Stage::Index(part, at),
            (true, Part::Words) => Stage::Index(Part::Ends, 0),
            (true, Part::Ends) => Stage::Index(Part::Works, 0),
            (true, Part::Works) => Stage::Index(Part::Keys, 0),
            (true, Part::Keys) => Stage::Index(Part::Heap, 0),
            (true, Part::Heap) => Stage::Ranges,
        };
        (tail.table.len() - start).max(1)
    }

    /// Bytes of the table, with `ranges` bytes of range deletions and `filter` of the filter.
    fn table(&self, ranges: usize, filter: usize) -> usize {
        self.blocks.encoded() + self.last.len() + 4 + ranges + 4 + filter + 24
    }

    /// Makes the table at the size it will take, and encodes its head: the block count, the
    /// prefix every first key shares, and the largest key.
    fn head(&self, tail: &mut Tail) {
        let ranges: usize = tail
            .ranges
            .iter()
            .map(|(lower, upper)| 8 + lower.len() + upper.len())
            .sum();
        tail.table = Vec::with_capacity(self.table(ranges, self.filter.bytes()));
        let prefix = self.blocks.prefix();
        tail.table
            .extend_from_slice(&length(self.blocks.len()).to_le_bytes());
        tail.table
            .extend_from_slice(&length(prefix.len()).to_le_bytes());
        tail.table.extend_from_slice(prefix);
        tail.table
            .extend_from_slice(&length(self.last.len()).to_le_bytes());
        tail.table.extend_from_slice(&self.last);
    }

    /// Seals the table bytes encoded since the last write into `tail.sealed`, in place of what it
    /// held.
    fn seal_table(&self, tail: &mut Tail) {
        tail.sealed.clear();
        tail.sealed.extend_from_slice(&tail.table[tail.written..]);
        if let Some(stream) = &mut tail.stream {
            stream.seal(&self.cipher, &mut tail.sealed);
        }
        tail.written = tail.table.len();
    }

    /// Writes the table bytes encoded so far after those already written, sealed.
    fn write(&self, tail: &mut Tail) -> Result<(), Error> {
        if tail.written == tail.table.len() {
            return Ok(());
        }
        let at = tail.written;
        self.seal_table(tail);
        self.file.write(self.at + at as u64, &tail.sealed)
    }

    fn table_data(cipher: &Cipher, id: u64, at: u64) -> Data {
        Data::new(
            Kind::Table,
            cipher.store(),
            &[&id.to_le_bytes(), &at.to_le_bytes()],
        )
    }

    /// The segment a sealed builder wrote, its table read in place from what the seal encoded.
    pub(crate) fn finish(self, cache: &Arc<Cache>) -> Result<Segment, Error> {
        let tail = self
            .tail
            .filter(|tail| tail.stage == Stage::Whole)
            .ok_or_else(|| Error::corrupt("segment", "finished before it was sealed"))?;
        let table = Index::decode(tail.table)?;
        Ok(Segment {
            id: self.id,
            work: table.work,
            values: table.values,
            hidden: table.hidden,
            file: self.file,
            cipher: self.cipher,
            salt: self.salt,
            table,
            cache: Arc::clone(cache),
        })
    }
}

/// One block unpacked: its entries and restarts.
pub(crate) struct Block {
    bytes: Vec<u8>,
    /// Where its entries end in `bytes`: its restarts follow.
    end: usize,
    restarts: usize,
}

/// One entry as it lies in a block's entries: the length its key shares with the key before it,
/// the rest of the key, and where its value lies, `None` for a deletion.
struct Entry<'a> {
    shared: usize,
    suffix: &'a [u8],
    value: Option<std::ops::Range<usize>>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed(detail: &str) -> Error {
    Error::corrupt("segment block", detail.to_owned())
}

/// The footer's table offset, table length, salt and tag, when its magic is ours.
fn footer_fields(footer: &[u8; FOOTER]) -> Option<(u64, u32, [u8; NONCE], [u8; TAG])> {
    let (table_at, rest) = footer.split_first_chunk::<8>()?;
    let (length, rest) = rest.split_first_chunk::<4>()?;
    let (salt, rest) = rest.split_first_chunk::<NONCE>()?;
    let (tag, magic) = rest.split_first_chunk::<TAG>()?;
    (u32::from_le_bytes(*magic.first_chunk()?) == MAGIC).then(|| {
        (
            u64::from_le_bytes(*table_at),
            u32::from_le_bytes(*length),
            *salt,
            *tag,
        )
    })
}

/// How many leading bytes `a` and `b` share, compared eight bytes at a time.
fn common(a: &[u8], b: &[u8]) -> usize {
    let (left, _) = a.as_chunks::<8>();
    let (right, _) = b.as_chunks::<8>();
    let at = 8 * left.iter().zip(right).take_while(|(a, b)| a == b).count();
    at + a[at..]
        .iter()
        .zip(&b[at..])
        .take_while(|(a, b)| a == b)
        .count()
}

impl Block {
    /// The additional data of the block of segment `id` at `at` whose header is `head`.
    fn data(cipher: &Cipher, id: u64, at: u64, head: [u8; 8]) -> Data {
        Data::new(
            Kind::Block,
            cipher.store(),
            &[&id.to_le_bytes(), &at.to_le_bytes(), &head],
        )
    }

    /// The packed length and the size the block at the start of `bytes` names.
    fn head(bytes: &[u8]) -> Result<(usize, usize, [u8; 8]), Error> {
        let head: [u8; 8] = *bytes.first_chunk().ok_or_else(|| malformed("truncated"))?;
        let word =
            |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        Ok((word(0) as usize, word(4) as usize, head))
    }

    /// Opens in place the block `number` that `segment` stores at `at` in `bytes`.
    fn unseal(segment: &Segment, number: usize, at: u64, bytes: &mut [u8]) -> Result<(), Error> {
        let (cipher, id) = (&*segment.cipher, segment.id);
        let (packed, _, head) = Self::head(bytes)?;
        let rest = bytes
            .get_mut(HEADER..)
            .ok_or_else(|| malformed("truncated"))?;
        let nonce = Cipher::at(segment.salt, number as u64);
        let (body, rest) = rest
            .split_at_mut_checked(packed)
            .ok_or_else(|| malformed("truncated"))?;
        let tag = rest.get(..TAG).ok_or_else(|| malformed("truncated"))?;
        if !cipher.open(&Self::data(cipher, id, at, head), &nonce, body, tag) {
            return Err(malformed("its tag does not hold"));
        }
        Ok(())
    }

    /// The block an opened `bytes` hold: its header, then its entries and restarts packed.
    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let (packed, size, _) = Self::head(bytes)?;
        let end = HEADER
            .checked_add(packed)
            .ok_or_else(|| malformed("size"))?;
        let body = bytes
            .get(HEADER..end)
            .ok_or_else(|| malformed("truncated"))?;
        Self::open(block::unpack(body, size)?)
    }

    /// The block `bytes` hold: its entries, then its restarts, which must each lie within the
    /// entries, in order, the first at their start.
    fn open(bytes: Vec<u8>) -> Result<Self, Error> {
        let count = bytes
            .last_chunk()
            .map(|field| u32::from_le_bytes(*field))
            .ok_or_else(|| malformed("no restart count"))? as usize;
        let end = count
            .checked_mul(4)
            .and_then(|table| bytes.len().checked_sub(table + 4))
            .ok_or_else(|| malformed("restarts overrun the block"))?;
        let block = Self {
            end,
            restarts: count,
            bytes,
        };
        let mut before = None;
        for number in 0..count {
            let at = block.restart(number);
            let ordered = before.map_or(at == 0, |before| at > before);
            if !ordered || at >= end {
                return Err(malformed("restarts out of order"));
            }
            before = Some(at);
        }
        if count == 0 && end > 0 {
            return Err(malformed("entries without a restart"));
        }
        Ok(block)
    }

    /// The entries' bytes.
    fn entries(&self) -> &[u8] {
        &self.bytes[..self.end]
    }

    /// Where restart `number` lies among the entries; `open` checked each.
    fn restart(&self, number: usize) -> usize {
        let at = self.end + number * 4;
        let mut word = [0; 4];
        word.copy_from_slice(&self.bytes[at..at + 4]);
        u32::from_le_bytes(word) as usize
    }

    /// The entry at `at` among the entries, and where the next starts.
    fn entry(&self, at: usize) -> Result<(Entry<'_>, usize), Error> {
        // The block's tag held when it was read, so its varints are read lax.
        let mut cursor = value::Lax::new(self.entries().get(at..).unwrap_or_default());
        let parsed = (|| {
            let shared = cursor.usize()?;
            let suffix = cursor.usize()?;
            let key = cursor.take(suffix)?;
            let value = match cursor.usize()? {
                0 => None,
                present => {
                    let from = at + cursor.at();
                    cursor.take(present - 1)?;
                    Some(from..at + cursor.at())
                }
            };
            Some(Entry {
                shared,
                suffix: key,
                value,
            })
        })();
        let entry = parsed.ok_or_else(|| malformed("entry overruns the block"))?;
        Ok((entry, at + cursor.at()))
    }

    /// The whole key restart `number` holds.
    fn restart_key(&self, number: usize) -> Result<&[u8], Error> {
        let (entry, _) = self.entry(self.restart(number))?;
        if entry.shared != 0 {
            return Err(malformed("a restart shares a prefix"));
        }
        Ok(entry.suffix)
    }

    /// The bytes it holds, as the cache counts them: what it allocated.
    pub(crate) fn size(&self) -> usize {
        std::mem::size_of::<Self>() + self.bytes.capacity()
    }

    /// Hands what the block holds for `key` to `visit`: its value, or `None` for its deletion;
    /// answers whether it holds the key. A search of the restarts, then a walk of one run that
    /// compares each key as it lies, never rebuilding one.
    fn find(&self, key: &[u8], visit: &mut dyn FnMut(Option<&[u8]>)) -> Result<bool, Error> {
        let Some(run) = self.run(key)? else {
            return Ok(false);
        };
        let (mut at, stop) = (self.restart(run), self.run_end(run));
        // The bytes the key before shares with `key`, and that key's length: a key sharing more
        // with the key before than that key shares with `key` orders as that key did, below.
        let (mut matched, mut previous) = (0, 0);
        while at < stop {
            let (entry, next) = self.entry(at)?;
            if entry.shared > previous {
                return Err(malformed("a prefix longer than the key before it"));
            }
            previous = entry.shared + entry.suffix.len();
            if entry.shared <= matched {
                // One scan finds both the bytes the entry shares with `key` past its prefix and
                // the first byte they differ at, which orders them.
                let rest = key.get(entry.shared..).unwrap_or_default();
                let same = common(entry.suffix, rest);
                match entry.suffix.get(same).cmp(&rest.get(same)) {
                    Ordering::Equal => {
                        visit(entry.value.map(|value| &self.entries()[value]));
                        return Ok(true);
                    }
                    Ordering::Greater => return Ok(false),
                    Ordering::Less => matched = entry.shared + same,
                }
            }
            at = next;
        }
        Ok(false)
    }
}

/// Entries of one block with their keys rebuilt, which a scan hands out by slot. The values stay
/// where they lie in the block.
#[derive(Default)]
pub(crate) struct Keyed {
    block: Option<Arc<Block>>,
    keys: Vec<u8>,
    slots: Vec<Slot>,
}

struct Slot {
    /// Where the key ends in `keys`: it starts where the slot before's ends.
    key: u32,
    /// The value's place among the block's entries; `None` for a deletion.
    value: Option<(u32, u32)>,
}

impl Keyed {
    fn len(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn key(&self, at: usize) -> &[u8] {
        let start = at
            .checked_sub(1)
            .map_or_default(|before| self.slots[before].key as usize);
        &self.keys[start..self.slots[at].key as usize]
    }

    pub(crate) fn value(&self, at: usize) -> Option<&[u8]> {
        let (start, size) = self.slots[at].value?;
        let start = start as usize;
        Some(&self.block.as_deref()?.entries()[start..start + size as usize])
    }

    /// Starts over on `block`, keeping what it allocated.
    fn reset(&mut self, block: &Arc<Block>) {
        if self.slots.capacity() == 0 {
            self.slots.reserve(RESTART);
        }
        self.keys.clear();
        self.slots.clear();
        self.block = Some(Arc::clone(block));
    }

    fn push(&mut self, key: &[u8], value: Option<std::ops::Range<usize>>) {
        if self.keys.is_empty() {
            self.keys.reserve(key.len() * RESTART);
        }
        self.keys.extend_from_slice(key);
        self.slots.push(Slot {
            key: length(self.keys.len()),
            value: value.map(|value| (length(value.start), length(value.len()))),
        });
    }
}

impl Block {
    /// The restart run the key `bound` falls in: the last whose first key is at most `bound`, if
    /// any is.
    fn run(&self, bound: &[u8]) -> Result<Option<usize>, Error> {
        let (mut low, mut high) = (0, self.restarts);
        while low < high {
            let middle = low + (high - low) / 2;
            if self.restart_key(middle)? <= bound {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low.checked_sub(1))
    }

    /// Where restart run `number` ends among the entries.
    fn run_end(&self, number: usize) -> usize {
        if number + 1 < self.restarts {
            self.restart(number + 1)
        } else {
            self.end
        }
    }

    /// The work of its entries within `[lower, upper)`: each key, value and nine bytes.
    fn within(&self, lower: &[u8], upper: &[u8]) -> Result<u64, Error> {
        let mut at = self.run(lower)?.map_or_default(|run| self.restart(run));
        let (mut key, mut bytes) = (Vec::new(), 0);
        while at < self.end {
            let (entry, next) = self.entry(at)?;
            rebuild(&mut key, &entry)?;
            if key.as_slice() >= upper {
                break;
            }
            if key.as_slice() >= lower {
                bytes += (key.len() + entry.value.map_or_default(|value| value.len()) + 9) as u64;
            }
            at = next;
        }
        Ok(bytes)
    }
}

/// Rebuilds in `key`, which holds the key before it, the key `entry` holds.
fn rebuild(key: &mut Vec<u8>, entry: &Entry<'_>) -> Result<(), Error> {
    if entry.shared > key.len() {
        return Err(malformed("a prefix longer than the key before it"));
    }
    key.truncate(entry.shared);
    key.extend_from_slice(entry.suffix);
    Ok(())
}

fn past(key: &[u8], upper: Bound<&[u8]>) -> bool {
    match upper {
        Bound::Included(bound) => key > bound,
        Bound::Excluded(bound) => key >= bound,
        Bound::Unbounded => false,
    }
}

fn short(key: &[u8], lower: Bound<&[u8]>) -> bool {
    match lower {
        Bound::Included(bound) => key < bound,
        Bound::Excluded(bound) => key <= bound,
        Bound::Unbounded => false,
    }
}

/// Where a scan stands in the block it reads.
enum Place {
    /// It reads the next block.
    Next,
    /// Ascending: the next entry starts at this offset.
    At(usize),
    /// Descending: the runs below this restart run are still to read, the last one first.
    Below(usize),
}

/// The entries of one segment's blocks within the bounds, in the scan's order, their keys rebuilt
/// only as the scan reaches them: ascending, from the restart run the lower bound falls in, in
/// slices that double from one entry to a restart run's, each key built on `key`, the one before;
/// descending, one restart run at a time from the one the upper bound falls in. A scan that stops
/// early parses about the entries it returns. Each slice refills the one before's buffer once the
/// merge has let go of its slots, else the spare one, which its [`Lane`] keeps past the scan.
pub(crate) struct Entries<'a> {
    blocks: Blocks<'a>,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    block: Option<Arc<Block>>,
    place: Place,
    key: &'a mut Vec<u8>,
    current: Option<Arc<Keyed>>,
    spare: &'a mut Option<Arc<Keyed>>,
    /// The next slot of `current` to hand out: ascending, from its first; descending, the slot
    /// past it, from its last.
    slot: usize,
    take: usize,
    /// Whether no entry past the last handed out lies within the bounds.
    ended: bool,
}

impl Entries<'_> {
    /// Places the scan at the start of `block` in its direction.
    fn enter(&mut self, block: Arc<Block>) -> Result<(), Error> {
        self.key.clear();
        self.place = if self.blocks.descending {
            let run = match self.upper {
                Bound::Included(bound) | Bound::Excluded(bound) => block.run(bound)?,
                Bound::Unbounded => block.restarts.checked_sub(1),
            };
            run.map_or(Place::Next, |run| Place::Below(run + 1))
        } else {
            let run = match self.lower {
                Bound::Included(bound) | Bound::Excluded(bound) => block.run(bound)?,
                Bound::Unbounded => None,
            };
            Place::At(run.map_or_default(|run| block.restart(run)))
        };
        self.block = Some(block);
        Ok(())
    }

    /// Rebuilds the block's next slice into `keyed`; answers the entries it parsed.
    fn fill(&mut self, keyed: &mut Keyed) -> Result<usize, Error> {
        let Some(block) = self.block.as_ref() else {
            return Ok(0);
        };
        keyed.reset(block);
        let mut parsed = 0;
        match self.place {
            Place::Next => {}
            Place::At(mut at) => {
                while keyed.len() < self.take && at < block.end {
                    let (entry, next) = block.entry(at)?;
                    parsed += 1;
                    rebuild(self.key, &entry)?;
                    at = next;
                    if past(self.key, self.upper) {
                        self.ended = true;
                        break;
                    }
                    if !short(self.key, self.lower) {
                        keyed.push(self.key, entry.value);
                    }
                }
                self.take = (self.take * 2).min(RESTART);
                self.place = if self.ended || at >= block.end {
                    Place::Next
                } else {
                    Place::At(at)
                };
            }
            Place::Below(runs) => {
                let run = runs - 1;
                let (mut at, end) = (block.restart(run), block.run_end(run));
                self.key.clear();
                let mut low = false;
                while at < end {
                    let (entry, next) = block.entry(at)?;
                    parsed += 1;
                    rebuild(self.key, &entry)?;
                    at = next;
                    if past(self.key, self.upper) {
                        break;
                    }
                    if short(self.key, self.lower) {
                        low = true;
                    } else {
                        keyed.push(self.key, entry.value);
                    }
                }
                self.ended = low;
                self.place = if low || run == 0 {
                    Place::Next
                } else {
                    Place::Below(run)
                };
            }
        }
        if matches!(self.place, Place::Next) {
            self.block = None;
        }
        Ok(parsed)
    }

    /// Seeks within the slice handed out when it reaches `key`, whose block the index has passed.
    fn within(&mut self, key: &[u8]) -> bool {
        let Some(current) = &self.current else {
            return false;
        };
        let descending = self.blocks.descending;
        let (start, end) = if descending {
            (0, self.slot)
        } else {
            (self.slot, current.len())
        };
        let reached = if descending {
            start < end && current.key(start) < key
        } else {
            start < end && current.key(end - 1) >= key
        };
        if reached {
            let (mut low, mut high) = (start, end);
            while low < high {
                let middle = low + (high - low) / 2;
                if current.key(middle) < key {
                    low = middle + 1;
                } else {
                    high = middle;
                }
            }
            self.slot = low;
        }
        reached
    }

    /// The buffer the next slice fills: the last one's once nothing holds its slots, else the
    /// spare's, else a new one; the last one becomes the spare when still held.
    fn reuse(&mut self) -> Arc<Keyed> {
        let spare = match self.current.take() {
            Some(mut held) => {
                if Arc::get_mut(&mut held).is_some() {
                    return held;
                }
                self.spare.replace(held)
            }
            None => self.spare.take(),
        };
        let mut spare = spare.unwrap_or_default();
        if Arc::get_mut(&mut spare).is_none() {
            spare = Arc::default();
        }
        spare
    }
}

impl Drop for Entries<'_> {
    /// Leaves the slice it handed out last to its lane, for the next scan to refill.
    fn drop(&mut self) {
        if self.spare.is_none() {
            *self.spare = self.current.take();
        }
    }
}

impl<'a> Entries<'a> {
    /// Narrows the bounds to `key`, passing the blocks before it by the block index alone.
    pub(crate) fn seek(&mut self, key: &'a [u8]) {
        if self.ended || self.within(key) {
            return;
        }
        let index = self.blocks.index;
        let blocks = &mut self.blocks;
        if blocks.descending {
            if past(key, self.upper) {
                return;
            }
            self.upper = Bound::Excluded(key);
            let ceiling = if self.block.is_some() {
                blocks.low = blocks.low.min(blocks.last);
                blocks.last
            } else {
                blocks.high
            };
            match index.bound(key, false).checked_sub(1) {
                Some(last) if last.min(ceiling) >= blocks.low => blocks.high = last.min(ceiling),
                _ => self.ended = true,
            }
        } else {
            if short(key, self.lower) {
                return;
            }
            self.lower = Bound::Included(key);
            let floor = if self.block.is_some() {
                blocks.last
            } else {
                blocks.low
            };
            blocks.low = index.containing(key).unwrap_or(0).max(floor);
            if blocks.low > blocks.high {
                self.ended = true;
            }
        }
        self.block = None;
        self.place = Place::Next;
        self.slot = match &self.current {
            Some(current) if !self.blocks.descending => current.len(),
            _ => 0,
        };
        self.take = 1;
    }
}

impl<'a> Iterator for Entries<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(current) = &self.current {
                let at = if self.blocks.descending {
                    self.slot.checked_sub(1)
                } else {
                    Some(self.slot).filter(|at| *at < current.len())
                };
                if let Some(at) = at {
                    self.slot = if self.blocks.descending { at } else { at + 1 };
                    return Some(Ok(Item::Block(Arc::clone(current), at)));
                }
            }
            if self.block.is_none() {
                if self.ended {
                    return None;
                }
                match self.blocks.next()? {
                    Ok(block) => {
                        if let Err(error) = self.enter(block) {
                            self.ended = true;
                            return Some(Err(error));
                        }
                    }
                    Err(error) => {
                        self.ended = true;
                        return Some(Err(error));
                    }
                }
            }
            let mut run = self.reuse();
            let filled = match Arc::get_mut(&mut run) {
                Some(keyed) => self.fill(keyed),
                None => Ok(0),
            };
            match filled {
                Ok(parsed) => self.blocks.segment.cache.decoded(parsed),
                Err(error) => {
                    self.ended = true;
                    self.block = None;
                    return Some(Err(error));
                }
            }
            self.slot = if self.blocks.descending { run.len() } else { 0 };
            self.current = Some(run);
        }
    }
}

/// Consecutive blocks of one segment a batched read decoded together, from block `first`, and
/// the one its keys, which ascend, have reached.
pub(crate) struct Run {
    first: usize,
    blocks: Vec<Arc<Block>>,
    at: usize,
}

impl Run {
    fn new(first: usize, blocks: Vec<Arc<Block>>) -> Self {
        Self {
            first,
            blocks,
            at: 0,
        }
    }

    /// The block of the run whose range holds `key`, moving on past the blocks before it; `None`
    /// when `key` lies before the block reached or past the run.
    fn reach(&mut self, table: &Index, key: &[u8]) -> Option<&Arc<Block>> {
        while self.at < self.blocks.len() {
            let number = self.first + self.at;
            if !table.covers(number, key) {
                if table.order(number, key) == Ordering::Greater {
                    return None;
                }
                self.at += 1;
                continue;
            }
            return self.blocks.get(self.at);
        }
        None
    }
}

/// How far a batched read reaches past the key it looks up: its last key, and the keys it has
/// left, this one among them.
#[derive(Clone, Copy)]
pub(crate) struct Reach<'a> {
    pub(crate) last: &'a [u8],
    pub(crate) remaining: usize,
}

impl Segment {
    pub(crate) fn name(base: &str, id: u64) -> String {
        format!("{base}.segment.{id}")
    }

    pub(crate) fn open(
        io: &dyn Io,
        base: &str,
        id: u64,
        cache: &Arc<Cache>,
        cipher: &Arc<Cipher>,
    ) -> Result<Self, Error> {
        let name = Self::name(base, id);
        if !io.has(&name)? {
            return Err(Error::corrupt("segment", format!("{name} is missing")));
        }
        let file = io.open(&name)?;
        let size = file.size()?;
        let corrupt = |detail: &str| Error::corrupt("segment", format!("{name}: {detail}"));
        if size < FOOTER as u64 {
            return Err(corrupt("shorter than its footer"));
        }
        let mut footer = [0u8; FOOTER];
        file.read(size - FOOTER as u64, &mut footer)?;
        let (table_at, length, salt, tag) =
            footer_fields(&footer).ok_or_else(|| corrupt("no footer"))?;
        let mut table = vec![0; usize::try_from(length).map_err(|_| corrupt("table size"))?];
        file.read(table_at, &mut table)?;
        if !cipher.open(
            &Builder::table_data(cipher, id, table_at),
            &Cipher::at(salt, TABLE),
            &mut table,
            &tag,
        ) {
            return Err(corrupt("its table's tag does not hold"));
        }
        let table = Index::decode(table)?;
        if table.id != id {
            return Err(corrupt(&format!("it holds segment {}", table.id)));
        }
        Ok(Self {
            id,
            work: table.work,
            values: table.values,
            hidden: table.hidden,
            file,
            cipher: Arc::clone(cipher),
            salt,
            table,
            cache: Arc::clone(cache),
        })
    }

    /// The bytes its table holds in memory.
    #[cfg(feature = "counters")]
    pub(crate) fn table_bytes(&self) -> usize {
        self.table.bytes()
    }

    /// What the tier rule weighs it at: its work and the bytes its deletions hide, so a run of
    /// deletions merges with the segments holding what they deleted.
    pub(crate) fn weight(&self) -> u64 {
        self.work.saturating_add(self.hidden)
    }

    /// The bytes a range deletion of `[lower, upper)` hides here: the blocks wholly within it,
    /// by the block index, at the work each records, and the
    /// entries within it of the two blocks at its edges, by reading them, so a range costs a
    /// search and two blocks at most. `held` is as [`Self::weigh`]'s.
    pub(crate) fn spanned(
        &self,
        lower: &[u8],
        upper: &[u8],
        held: &mut Option<(usize, Arc<Block>)>,
    ) -> Result<u64, Error> {
        let table = &self.table;
        let (first, end) = (table.bound(lower, false), table.bound(upper, false));
        let mut bytes = match end.checked_sub(1) {
            Some(last) if last > first => table.before(last) - table.before(first),
            _ => 0,
        };
        let starts = table.bound(lower, true) > first;
        let edges = [
            first.checked_sub(1).filter(|_| !starts),
            end.checked_sub(1).filter(|last| *last >= first),
        ];
        for number in edges.into_iter().flatten() {
            bytes += self.passing(number, held)?.within(lower, upper)?;
        }
        Ok(bytes)
    }

    /// Block `number`, read past the cache and kept in `held` for the lookups after it.
    fn passing(
        &self,
        number: usize,
        held: &mut Option<(usize, Arc<Block>)>,
    ) -> Result<Arc<Block>, Error> {
        if let Some((_, block)) = held.as_ref().filter(|(at, _)| *at == number) {
            return Ok(Arc::clone(block));
        }
        let block = self.block(&self.table, number, Admit::Pass)?;
        *held = Some((number, Arc::clone(&block)));
        Ok(block)
    }

    /// The work of what the segment holds for `key`, whose filter hash is `hash`: its key, value
    /// and nine bytes, `None` when it holds nothing. A merge's lookups ascend, so each reuses
    /// `held`, the block the last one read, while the key lies in it, and reads past the cache.
    pub(crate) fn weigh(
        &self,
        key: &[u8],
        hash: Option<u64>,
        held: &mut Option<(usize, Arc<Block>)>,
    ) -> Result<Option<u64>, Error> {
        let table = &self.table;
        let near = held
            .as_ref()
            .is_some_and(|(number, _)| table.covers(*number, key));
        if !near {
            if !table.may_hold(key, hash) {
                return Ok(None);
            }
            let Some(number) = table.containing(key) else {
                return Ok(None);
            };
            self.passing(number, held)?;
        }
        let Some((_, block)) = held else {
            return Ok(None);
        };
        let mut work = None;
        block.find(key, &mut |value| {
            work = Some((key.len() + value.map_or_default(<[u8]>::len) + 9) as u64);
        })?;
        Ok(work)
    }

    /// Whether reads keep hitting a cached block of this segment holding keys from `first` to
    /// `last`. Looks at no more than `HOT` blocks, so a check costs a search of the block index,
    /// and nothing for a segment the cache holds no block of.
    pub(crate) fn hot(&self, first: &[u8], last: &[u8]) -> bool {
        if !self.cache.holds(self.id) {
            return false;
        }
        self.table.spanning(first, last).is_some_and(|(low, high)| {
            (low..=high.min(low + HOT)).any(|number| self.cache.hot(self.id, number))
        })
    }

    /// The most keys its filter holds, as its size bounds them.
    pub(crate) fn keys(&self) -> usize {
        self.table.keys()
    }

    /// Keys deleted in this segment and anything older; its own entries are newer than them.
    pub(crate) fn ranges(&self) -> &Ranges {
        &self.table.ranges
    }

    /// Hands what the segment holds for `key`, whose filter hash is `hash`, to `visit`, borrowed
    /// from its block: the value, or `None` for its deletion. Answers whether the segment holds
    /// the key.
    pub(crate) fn read(
        &self,
        key: &[u8],
        hash: Option<u64>,
        admit: Admit,
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<bool, Error> {
        let table = &self.table;
        if !table.may_hold(key, hash) {
            return Ok(false);
        }
        let Some(block) = table.containing(key) else {
            return Ok(false);
        };
        let block = self.block(table, block, admit)?;
        block.find(key, visit)
    }

    /// [`Self::read`] for one key of an ascending batch: a key within `held`, the blocks the
    /// batch last read here, is found there without the filter, the block index or the cache.
    /// The blocks the batch reads become `held`, and cost one seek.
    pub(crate) fn read_near(
        &self,
        key: &[u8],
        hash: Option<u64>,
        held: &mut Option<Run>,
        reach: Reach<'_>,
        seeks: &mut usize,
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<bool, Error> {
        let table = &self.table;
        let near = held
            .as_mut()
            .is_some_and(|run| run.reach(table, key).is_some());
        if !near {
            if !table.may_hold(key, hash) {
                return Ok(false);
            }
            let Some(number) = table.containing(key) else {
                return Ok(false);
            };
            *seeks += 1;
            *held = Some(self.ahead(table, number, reach)?);
        }
        let Some(block) = held.as_mut().and_then(|run| run.reach(table, key)) else {
            return Ok(false);
        };
        block.find(key, visit)
    }

    /// Block `number`, read with the uncached blocks after it that the batch will reach when it
    /// has at least one key left for each: a batch of neighbouring keys reads its blocks in one
    /// file read, and a sparse one reads only the blocks it needs. The batch holds the run, so a
    /// block the cache does not keep is still decoded once.
    fn ahead(&self, table: &Index, number: usize, reach: Reach<'_>) -> Result<Run, Error> {
        if let Some(block) = self.cache.read(self.id, number) {
            return Ok(Run::new(number, vec![block]));
        }
        let end = table.containing(reach.last).unwrap_or(number).max(number);
        let mut last = number;
        let index = table;
        if end - number < reach.remaining {
            let mut bytes = index.size(number) as usize;
            while last < end
                && bytes + index.size(last + 1) as usize <= READAHEAD_MAX
                && self.cache.peek(self.id, last + 1).is_none()
            {
                last += 1;
                bytes += index.size(last) as usize;
            }
        }
        if last == number {
            return Ok(Run::new(
                number,
                vec![self.block(table, number, Admit::Cache)?],
            ));
        }
        let start = index.at(number);
        let mut buffer = vec![
            0;
            usize::try_from(index.at(last) + u64::from(index.size(last)) - start)
                .unwrap_or(0)
        ];
        self.file.read(start, &mut buffer)?;
        let mut blocks = Vec::with_capacity(last - number + 1);
        for at in number..=last {
            let from = usize::try_from(index.at(at) - start).unwrap_or(0);
            let bytes = buffer
                .get_mut(from..from + index.size(at) as usize)
                .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
            Block::unseal(self, at, index.at(at), bytes)?;
            let block = Block::decode(bytes).map(Arc::new)?;
            self.cache.missed();
            self.cache.write(self.id, at, &block, false);
            blocks.push(block);
        }
        Ok(Run::new(number, blocks))
    }

    fn block(&self, table: &Index, number: usize, admit: Admit) -> Result<Arc<Block>, Error> {
        if let Some(block) = self.cache.read(self.id, number) {
            return Ok(block);
        }
        let mut bytes = vec![0; table.size(number) as usize];
        self.file.read(table.at(number), &mut bytes)?;
        Block::unseal(self, number, table.at(number), &mut bytes)?;
        let block = Block::decode(&bytes).map(Arc::new)?;
        self.cache.missed();
        if admit == Admit::Cache {
            self.cache.write(self.id, number, &block, false);
        }
        Ok(block)
    }

    /// Entries within the bounds, ascending or descending, tombstones included, read through
    /// `lane`, whose reader keeps what it read ahead for the next scan of the segment it is
    /// handed to.
    pub(crate) fn range<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
        lane: &'a mut Lane,
        admit: Admit,
    ) -> Source<'a> {
        let table = &self.table;
        let Some((first, last)) = table.overlapping(lower, upper) else {
            return Source::Empty;
        };
        let Lane { reader, key, spare } = lane;
        let blocks = Blocks {
            segment: self,
            index: table,
            low: first,
            high: last,
            descending,
            reader,
            read: 0,
            last: first,
            admit,
        };
        key.clear();
        Source::Segment(Entries {
            blocks,
            lower,
            upper,
            block: None,
            place: Place::Next,
            key,
            current: None,
            spare,
            slot: 0,
            take: 1,
            ended: false,
        })
    }
}

/// The blocks a scan of one segment read ahead and has not yet handed out, and the size of its
/// next read. A merge keeps one for each member across its slices, so a slice that stops partway
/// through what the last read took resumes there, never reading those bytes again.
struct Reader {
    window: usize,
    most: usize,
    buffer: Vec<u8>,
    buffered: std::ops::Range<usize>,
    /// Which blocks of `buffered` are opened in place: a later scan handed the reader decodes them
    /// again without opening them twice.
    opened: Vec<bool>,
}

impl Reader {
    /// A reader for one of `sources` segments read together: each one's share of one readahead,
    /// so a scan or merge holds about one however many segments it reads.
    fn new(sources: usize) -> Self {
        Self {
            window: READAHEAD,
            most: (READAHEAD_MAX / sources.max(1)).max(READAHEAD),
            buffer: Vec::new(),
            buffered: 0..0,
            opened: Vec::new(),
        }
    }

    /// As [`Self::new`] made it, its buffers' room kept: a new scan reads nothing the last left.
    fn reset(&mut self, sources: usize) {
        self.window = READAHEAD;
        self.most = (READAHEAD_MAX / sources.max(1)).max(READAHEAD);
        self.buffered = 0..0;
        self.opened.clear();
    }
}

/// One segment's share of the scans that read it: the reader, the key its entries are rebuilt
/// on and the slice they are handed out in, each kept from one scan to the next, so a scan after
/// the first allocates none of them.
pub(crate) struct Lane {
    reader: Reader,
    key: Vec<u8>,
    spare: Option<Arc<Keyed>>,
}

impl Lane {
    /// A lane for one of `sources` segments read together.
    pub(crate) fn new(sources: usize) -> Self {
        Self {
            reader: Reader::new(sources),
            key: Vec::new(),
            spare: None,
        }
    }

    /// Ready for a new scan of one of `sources` segments.
    pub(crate) fn reset(&mut self, sources: usize) {
        self.reader.reset(sources);
    }
}

/// The blocks a scan reads, in its order. A run of uncached blocks comes in one file read, the run
/// growing from `READAHEAD` to the reader's most bytes; past its first `CACHED` blocks the scan
/// caches what it reads cold.
struct Blocks<'a> {
    segment: &'a Segment,
    index: &'a Index,
    /// The blocks still to yield, `low..=high`.
    low: usize,
    high: usize,
    descending: bool,
    reader: &'a mut Reader,
    /// Blocks yielded so far.
    read: usize,
    /// The block yielded last.
    last: usize,
    admit: Admit,
}

impl Blocks<'_> {
    fn fetch(&mut self, number: usize) -> Result<Arc<Block>, Error> {
        let segment = self.segment;
        if let Some(block) = segment.cache.read(segment.id, number) {
            return Ok(block);
        }
        if !self.reader.buffered.contains(&number) {
            let (first, last) = self.run(number);
            let start = self.index.at(first);
            let end = self.index.at(last) + u64::from(self.index.size(last));
            let reader = &mut *self.reader;
            reader
                .buffer
                .resize(usize::try_from(end - start).unwrap_or(0), 0);
            segment.file.read(start, &mut reader.buffer)?;
            reader.buffered = first..last + 1;
            reader.opened.clear();
            reader.opened.resize(last + 1 - first, false);
            reader.window = (reader.window * 2).min(reader.most);
        }
        let reader = &mut *self.reader;
        let base = self.index.at(reader.buffered.start);
        let from = usize::try_from(self.index.at(number) - base).unwrap_or(0);
        let bytes = reader
            .buffer
            .get_mut(from..from + self.index.size(number) as usize)
            .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
        let opened = reader
            .opened
            .get_mut(number - reader.buffered.start)
            .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
        if !*opened {
            Block::unseal(segment, number, self.index.at(number), bytes)?;
            *opened = true;
        }
        let block = Block::decode(bytes).map(Arc::new)?;
        segment.cache.missed();
        if self.admit == Admit::Cache {
            segment
                .cache
                .write(segment.id, number, &block, self.read >= CACHED);
        }
        Ok(block)
    }

    /// The blocks one read takes to reach `number`, in the scan's direction: consecutive blocks
    /// within the window, `number` among them.
    fn run(&self, number: usize) -> (usize, usize) {
        let index = self.index;
        let mut bytes = index.size(number) as usize;
        let (mut first, mut last) = (number, number);
        if self.descending {
            while first > self.low && bytes + index.size(first - 1) as usize <= self.reader.window {
                first -= 1;
                bytes += index.size(first) as usize;
            }
        } else {
            while last < self.high && bytes + index.size(last + 1) as usize <= self.reader.window {
                last += 1;
                bytes += index.size(last) as usize;
            }
        }
        (first, last)
    }
}

impl Iterator for Blocks<'_> {
    type Item = Result<Arc<Block>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.low > self.high {
            return None;
        }
        let number = if self.descending {
            let number = self.high;
            if number == 0 {
                self.low = 1;
                self.high = 0;
            } else {
                self.high -= 1;
            }
            number
        } else {
            let number = self.low;
            self.low += 1;
            number
        };
        let block = self.fetch(number);
        self.read += 1;
        self.last = number;
        Some(block)
    }
}
