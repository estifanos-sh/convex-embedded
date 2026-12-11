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
//! keeps blocks unpacked. Each run of blocks is followed by its partition of the block index
//! ([`crate::index::Part`]), sealed at `PARTS` past its number under the salt, then its Bloom
//! filter ([`crate::filter::Filter`]), sealed at `FILTERS` past its number, each read through the
//! cache like a block (docs/spec/storage/segments.md, Partitions). Then the
//! segment's table ([`crate::index::Table`]), resident from open: its partitions' first keys and
//! places, its range deletions, the work its entries stand for ([`Segment::work`]), the bytes its
//! deletions hide in older segments ([`Segment::hidden`]) and the segment's own id, which an open
//! checks against the id it was asked for, so a file never stands for another segment, sealed as
//! one message; then a footer `[table offset u64][table length u32][nonce 12][tag 16][magic u32]`.

use std::cmp::Ordering;
use std::ops::Bound;
use std::sync::Arc;

use crate::block;
use crate::cache::Cache;
use crate::cipher::{Cipher, Data, Kind, NONCE, TAG};
use crate::engine::Admit;
use crate::filter::{self, Filter};
use crate::frame::{Item, Source, length, varint};
use crate::index::{Closed, Ended, PART, Part, Placed, Table};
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
pub(crate) const FOOTER: usize = 16 + NONCE + TAG;
/// Blocks of one input a merge's hot check looks at for one block it writes: an output block
/// holds about one input block's entries, and a few more cover the edges of its range.
const HOT: usize = 8;
const MAGIC: u32 = 0x4c53_4d3b;
/// A block's length and size.
const HEADER: usize = 8;
/// Where a segment's table is sealed under its salt: past every block's number.
const TABLE: u64 = u64::MAX;
/// Where a segment's partitions are sealed under its salt, each at this plus its number: past
/// every block's number, below the table's.
const PARTS: u64 = 1 << 63;
/// docs/spec/storage/cipher.md, Nonce
const FILTERS: u64 = PARTS | 1 << 62;
/// Entries from one restart to the next: a read of a key walks at most this many.
pub(crate) const RESTART: usize = 16;

/// Where a block lies in its file, and its bytes.
type Site = (u64, u32);

pub(crate) struct Segment {
    pub(crate) id: u64,
    file: Arc<dyn File>,
    cipher: Arc<Cipher>,
    /// The salt its blocks are sealed under, each at its number, its partitions past `PARTS`
    /// and its table at [`TABLE`] (docs/spec/storage/cipher.md, Nonce).
    salt: [u8; NONCE],
    table: Table,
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
/// file becomes a segment only when `finish` syncs it. It holds the open block, the open
/// partition's block index and key hashes, and its partitions' first keys and places, never a
/// whole segment's index or filter (docs/spec/storage/segments.md, Partitions).
pub(crate) struct Builder {
    id: u64,
    file: Arc<dyn File>,
    at: u64,
    out: Vec<u8>,
    /// The open partition's closed blocks: each one's first key, end and work.
    blocks: Closed<Ended>,
    /// The partitions written: each one's first key and place.
    parts: Closed<Placed>,
    /// Blocks closed so far.
    count: usize,
    /// Where the open partition's first block starts, and the work of the entries before it.
    start: u64,
    before: u64,
    /// The hashes of the keys `filtered` admits in the open partition's blocks and the open block.
    hashes: Vec<u64>,
    /// Scratch a partition's filter is built in, and the units encoded and sealed in.
    bits: Vec<u64>,
    unit: Vec<u8>,
    /// The first and last keys of the block closed last, which a merge's hot check reads.
    closed_first: Vec<u8>,
    closed_last: Vec<u8>,
    block: Vec<u8>,
    /// The open block's first key, while it holds an entry.
    first: Vec<u8>,
    /// The key pushed last into the open block, which the next one shares its prefix with.
    last: Vec<u8>,
    /// The open block's restarts: where each lies in it.
    restarts: Vec<u32>,
    /// Entries in the open block.
    entries: usize,
    filtered: fn(&[u8]) -> bool,
    work: u64,
    values: u64,
    hidden: u64,
    /// Entry bytes the blocks in `out` hold, and those written since the file last synced:
    /// writes and syncs are paced by the entries.
    buffered: usize,
    unsynced: u64,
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

/// Entry bytes a builder writes between syncs, so the sync that finishes a large segment covers
/// only its tail.
const SYNC_EVERY: u64 = 8 * 1024 * 1024;

impl Builder {
    /// A builder of segment `id`, whose filters hold the keys `filtered` admits.
    pub(crate) fn open(
        io: &dyn Io,
        base: &str,
        id: u64,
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
            parts: Closed::default(),
            count: 0,
            start: 0,
            before: 0,
            hashes: Vec::new(),
            bits: Vec::new(),
            unit: Vec::new(),
            closed_first: Vec::new(),
            closed_last: Vec::new(),
            block: Vec::with_capacity(BLOCK + 1024),
            first: Vec::new(),
            last: Vec::new(),
            restarts: Vec::new(),
            entries: 0,
            filtered,
            work: 0,
            values: 0,
            hidden: 0,
            buffered: 0,
            unsynced: 0,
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
        let number = self.count.checked_sub(1)?;
        Some((number, &self.closed_first, &self.closed_last))
    }

    /// The bytes of the block closed last.
    pub(crate) const fn closed_size(&self) -> usize {
        self.last_block.len()
    }

    /// Caches the block closed last under this segment, as a block reads keep hitting, so the
    /// segment serves them once it is published. Costs a copy of one block.
    pub(crate) fn carry(&self, cache: &Cache) -> Result<(), Error> {
        let Some(number) = self.count.checked_sub(1) else {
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
            self.hashes.push(filter::hash(key));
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
        let nonce = Cipher::at(self.salt, self.count as u64);
        let size = packed.len() + HEADER + TAG;
        self.blocks.push(
            &self.first,
            Ended {
                end: at + size as u64,
                work: self.work,
            },
        );
        self.count += 1;
        self.closed_first.clear();
        self.closed_first.extend_from_slice(&self.first);
        self.closed_last.clear();
        self.closed_last.extend_from_slice(&self.last);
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
        if Part::encoded(&self.blocks) + Filter::bytes(self.hashes.len()) >= PART {
            self.close_part();
        }
        if self.out.len() >= WRITE {
            self.flush()?;
        }
        Ok(())
    }

    /// Writes the open partition after its blocks, their index, then the filter of their keys.
    fn close_part(&mut self) {
        let Some(last) = self.blocks.len().checked_sub(1) else {
            return;
        };
        let number = self.count - self.blocks.len();
        let part = self.parts.len() as u64;
        self.unit.clear();
        Part::encode(
            (number, self.start, self.before),
            &self.blocks,
            &mut self.unit,
        );
        let at = self.at + self.out.len() as u64;
        let size = self.seal_unit(Kind::Part, PARTS + part, at);
        self.unit.clear();
        Filter::build(&self.hashes, &mut self.bits, &mut self.unit);
        let filter = self.seal_unit(Kind::Filter, FILTERS + part, at + size as u64);
        self.parts.push(
            self.blocks.first(0),
            Placed {
                at,
                size: length(size),
                filter: length(filter),
                number: length(number),
            },
        );
        self.start = at + (size + filter) as u64;
        self.before = self.blocks.place(last).work;
        self.blocks.clear();
        self.hashes.clear();
    }

    fn seal_unit(&mut self, kind: Kind, position: u64, at: u64) -> usize {
        let nonce = Cipher::at(self.salt, position);
        #[cfg(feature = "counters")]
        crate::counted::AEAD.seal(&nonce);
        let data = Segment::unit_data(kind, &self.cipher, self.id, at);
        let tag = self.cipher.seal(&data, &nonce, &mut self.unit);
        self.out.extend_from_slice(&self.unit);
        self.out.extend_from_slice(&tag);
        self.unit.len() + TAG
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

    /// Work its seal has left, as [`Self::seal`] spends it: the open block's and partition's
    /// bytes, and the table, which grows with each partition written until the seal.
    pub(crate) fn sealing(&self) -> u64 {
        let part = if !self.blocks.is_empty() || !self.block.is_empty() {
            Part::encoded(&self.blocks) + Filter::bytes(self.hashes.len())
        } else {
            0
        };
        (self.block.len() + part + Table::encoded(&self.parts, 0, self.last.len()) + FOOTER) as u64
    }

    /// Writes what follows the last entry: the open block, the open partition, the table and the
    /// footer, then syncs the file, and hands the builder to `then`, which may carry the block
    /// it closed last. Answers the bytes written. The table holds some 24 bytes and a key a
    /// partition, so it is written whole.
    pub(crate) fn seal(
        mut self,
        ranges: &Ranges,
        then: &mut dyn FnMut(&mut Self) -> Result<(), Error>,
    ) -> Result<(Sealed, usize), Error> {
        self.close_block()?;
        self.close_part();
        self.flush()?;
        let deleted: usize = ranges
            .iter()
            .map(|(lower, upper)| 8 + lower.len() + upper.len())
            .sum();
        let mut table = Vec::with_capacity(Table::encoded(&self.parts, deleted, self.last.len()));
        Table::encode(
            &self.parts,
            (self.count, &self.last),
            ranges,
            [self.work, self.values, self.hidden, self.id],
            &mut table,
        );
        let mut sealed = Vec::with_capacity(table.len() + FOOTER);
        sealed.extend_from_slice(&table);
        let nonce = Cipher::at(self.salt, TABLE);
        #[cfg(feature = "counters")]
        crate::counted::AEAD.seal(&nonce);
        let data = Self::table_data(&self.cipher, self.id, self.at);
        let tag = self.cipher.seal(&data, &nonce, &mut sealed);
        sealed.extend_from_slice(&self.at.to_le_bytes());
        sealed.extend_from_slice(&length(table.len()).to_le_bytes());
        sealed.extend_from_slice(&self.salt);
        sealed.extend_from_slice(&tag);
        sealed.extend_from_slice(&MAGIC.to_le_bytes());
        self.file.write(self.at, &sealed)?;
        self.file.order().map_err(|_| Error::Indeterminate)?;
        let table = Table::decode(table)?;
        then(&mut self)?;
        Ok((
            Sealed {
                builder: self,
                table,
            },
            sealed.len(),
        ))
    }

    fn table_data(cipher: &Cipher, id: u64, at: u64) -> Data {
        Data::new(
            Kind::Table,
            cipher.store(),
            &[&id.to_le_bytes(), &at.to_le_bytes()],
        )
    }
}

/// docs/spec/storage/segments.md
pub(crate) struct Sealed {
    builder: Builder,
    table: Table,
}

impl Sealed {
    /// The segment it wrote, its table read in place from what the seal encoded.
    pub(crate) fn finish(self, cache: &Arc<Cache>) -> Segment {
        let Self {
            builder: this,
            table,
        } = self;
        Segment {
            id: this.id,
            work: table.work,
            values: table.values,
            hidden: table.hidden,
            file: this.file,
            cipher: this.cipher,
            salt: this.salt,
            table,
            cache: Arc::clone(cache),
        }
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
pub(crate) struct Entry<'a> {
    pub(crate) shared: usize,
    pub(crate) suffix: &'a [u8],
    pub(crate) value: Option<std::ops::Range<usize>>,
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
pub(crate) fn common(a: &[u8], b: &[u8]) -> usize {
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

    /// Its entries and restarts, borrowed.
    pub(crate) const fn view(&self) -> View<'_> {
        View {
            bytes: self.bytes.as_slice(),
            end: self.end,
            restarts: self.restarts,
        }
    }

    fn entries(&self) -> &[u8] {
        self.view().entries()
    }

    fn restart(&self, number: usize) -> usize {
        self.view().restart(number)
    }

    fn entry(&self, at: usize) -> Result<(Entry<'_>, usize), Error> {
        self.view().entry(at)
    }

    /// The bytes it holds, as the cache counts them: what it allocated.
    pub(crate) fn size(&self) -> usize {
        std::mem::size_of::<Self>() + self.bytes.capacity()
    }

    fn find(&self, key: &[u8], visit: &mut dyn FnMut(Option<&[u8]>)) -> Result<bool, Error> {
        self.view().find(key, visit)
    }

    fn run(&self, bound: &[u8]) -> Result<Option<usize>, Error> {
        self.view().run(bound)
    }

    fn run_end(&self, number: usize) -> usize {
        self.view().run_end(number)
    }
}

/// One block's entries and restarts as they lie unpacked, borrowed from a cached block or from a
/// memtable's sorted run, which keeps its blocks in the same encoding.
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    bytes: &'a [u8],
    /// Where its entries end in `bytes`: its restarts follow.
    end: usize,
    restarts: usize,
}

impl<'a> View<'a> {
    /// The block `bytes` hold, its restarts' count in its last four bytes, written by this
    /// process: its restarts are not checked as an opened file's are.
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        let count = bytes
            .last_chunk()
            .map_or_default(|field| u32::from_le_bytes(*field)) as usize;
        let end = bytes.len().saturating_sub(count * 4 + 4);
        Self {
            bytes,
            end,
            restarts: count,
        }
    }

    /// The entries' bytes.
    pub(crate) fn entries(self) -> &'a [u8] {
        &self.bytes[..self.end]
    }

    /// Where its entries end: past the last.
    pub(crate) const fn end(self) -> usize {
        self.end
    }

    /// Restarts it holds.
    pub(crate) const fn restarts(self) -> usize {
        self.restarts
    }

    /// Where restart `number` lies among the entries; `open` checked each.
    pub(crate) fn restart(self, number: usize) -> usize {
        let at = self.end + number * 4;
        let mut word = [0; 4];
        word.copy_from_slice(&self.bytes[at..at + 4]);
        u32::from_le_bytes(word) as usize
    }

    /// The entry at `at` among the entries, and where the next starts.
    pub(crate) fn entry(self, at: usize) -> Result<(Entry<'a>, usize), Error> {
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
    pub(crate) fn restart_key(self, number: usize) -> Result<&'a [u8], Error> {
        let (entry, _) = self.entry(self.restart(number))?;
        if entry.shared != 0 {
            return Err(malformed("a restart shares a prefix"));
        }
        Ok(entry.suffix)
    }

    /// Hands what the block holds for `key` to `visit`: its value, or `None` for its deletion;
    /// answers whether it holds the key. A search of the restarts, then a walk of one run that
    /// compares each key as it lies, never rebuilding one.
    pub(crate) fn find(
        self,
        key: &[u8],
        visit: &mut dyn FnMut(Option<&'a [u8]>),
    ) -> Result<bool, Error> {
        let Some(run) = self.run(key)? else {
            return Ok(false);
        };
        self.walk(key, (self.restart(run), self.run_end(run)), visit)
    }

    /// [`Self::find`] within one restart run, its entries from `at` up to `stop`.
    pub(crate) fn walk(
        self,
        key: &[u8],
        (at, stop): (usize, usize),
        visit: &mut dyn FnMut(Option<&'a [u8]>),
    ) -> Result<bool, Error> {
        // The block's tag held when it was read, so its varints are read lax, by one cursor over
        // the run rather than one an entry.
        let run = self
            .entries()
            .get(at..stop)
            .ok_or_else(|| malformed("a restart run outside the entries"))?;
        let mut cursor = value::Lax::new(run);
        // The bytes the key before shares with `key`, and that key's length: a key sharing more
        // with the key before than that key shares with `key` orders as that key did, below.
        let (mut matched, mut previous) = (0, 0);
        while cursor.at() < run.len() {
            let parsed = (|| {
                let shared = cursor.usize()?;
                let suffix = cursor.usize()?;
                let suffix = cursor.take(suffix)?;
                let value = match cursor.usize()? {
                    0 => None,
                    present => Some(cursor.take(present - 1)?),
                };
                Some((shared, suffix, value))
            })();
            let (shared, suffix, value) =
                parsed.ok_or_else(|| malformed("entry overruns the block"))?;
            if shared > previous {
                return Err(malformed("a prefix longer than the key before it"));
            }
            previous = shared + suffix.len();
            if shared <= matched {
                // One scan finds both the bytes the entry shares with `key` past its prefix and
                // the first byte they differ at, which orders them.
                let rest = key.get(shared..).unwrap_or_default();
                let same = common(suffix, rest);
                match suffix.get(same).cmp(&rest.get(same)) {
                    Ordering::Equal => {
                        visit(value);
                        return Ok(true);
                    }
                    Ordering::Greater => return Ok(false),
                    Ordering::Less => matched = shared + same,
                }
            }
        }
        Ok(false)
    }

    /// The restart run the key `bound` falls in: the last whose first key is at most `bound`, if
    /// any is.
    pub(crate) fn run(self, bound: &[u8]) -> Result<Option<usize>, Error> {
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
    pub(crate) fn run_end(self, number: usize) -> usize {
        if number + 1 < self.restarts {
            self.restart(number + 1)
        } else {
            self.end
        }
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
pub(crate) fn rebuild(key: &mut Vec<u8>, entry: &Entry<'_>) -> Result<(), Error> {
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
    end: End,
    /// Whether the blocks were narrowed to the bounds.
    bounded: bool,
}

/// docs/spec/storage/reads.md
enum End {
    Open,
    Reached,
    Failed(Error),
}

impl End {
    const fn reached(&self) -> bool {
        !matches!(self, Self::Open)
    }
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
                        self.end = End::Reached;
                        break;
                    }
                    if !short(self.key, self.lower) {
                        keyed.push(self.key, entry.value);
                    }
                }
                self.take = (self.take * 2).min(RESTART);
                self.place = if self.end.reached() || at >= block.end {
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
                if low {
                    self.end = End::Reached;
                }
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
    /// docs/spec/storage/segments.md, Partitions
    pub(crate) fn floor(&self) -> &'a [u8] {
        let segment: &'a Segment = self.blocks.segment;
        let table = &segment.table;
        if self.blocks.descending {
            match self.upper {
                Bound::Included(key) | Bound::Excluded(key) => key.min(table.last()),
                Bound::Unbounded => table.last(),
            }
        } else {
            match self.lower {
                Bound::Included(key) | Bound::Excluded(key) => key.max(table.first()),
                Bound::Unbounded => table.first(),
            }
        }
    }

    /// Narrows the bounds to `key`, passing the blocks before it by the block index alone.
    pub(crate) fn seek(&mut self, key: &'a [u8]) {
        if self.end.reached() || self.within(key) {
            return;
        }
        if let Err(error) = self.narrow(key) {
            self.end = End::Failed(error);
        }
    }

    fn narrow(&mut self, key: &'a [u8]) -> Result<(), Error> {
        self.bound()?;
        let blocks = &mut self.blocks;
        let (segment, admit) = (blocks.segment, blocks.admit);
        if blocks.descending {
            if past(key, self.upper) {
                return Ok(());
            }
            self.upper = Bound::Excluded(key);
            let ceiling = if self.block.is_some() {
                blocks.low = blocks.low.min(blocks.last);
                blocks.last
            } else {
                blocks.high
            };
            let end = segment.bound(key, false, &mut blocks.reader.part, admit)?;
            match end.checked_sub(1) {
                Some(last) if last.min(ceiling) >= blocks.low => blocks.high = last.min(ceiling),
                _ => self.end = End::Reached,
            }
        } else {
            if short(key, self.lower) {
                return Ok(());
            }
            self.lower = Bound::Included(key);
            let floor = if self.block.is_some() {
                blocks.last
            } else {
                blocks.low
            };
            let containing = segment.containing(key, &mut blocks.reader.part, admit)?;
            blocks.low = containing.unwrap_or(0).max(floor);
            if blocks.low > blocks.high {
                self.end = End::Reached;
            }
        }
        self.block = None;
        self.place = Place::Next;
        self.slot = match &self.current {
            Some(current) if !self.blocks.descending => current.len(),
            _ => 0,
        };
        self.take = 1;
        Ok(())
    }

    /// Narrows the blocks to read, which the table bounded by partitions, to those the bounds
    /// reach, once: the far end's partition first, so the near end's stays held for the walk.
    fn bound(&mut self) -> Result<(), Error> {
        if std::mem::replace(&mut self.bounded, true) {
            return Ok(());
        }
        let blocks = &mut self.blocks;
        let (segment, admit) = (blocks.segment, blocks.admit);
        let part = &mut blocks.reader.part;
        let (low, high) = if blocks.descending {
            let low = Self::low(segment, self.lower, blocks.low, part, admit)?;
            (
                low,
                Self::high(segment, self.upper, blocks.high, part, admit)?,
            )
        } else {
            let high = Self::high(segment, self.upper, blocks.high, part, admit)?;
            (
                Self::low(segment, self.lower, blocks.low, part, admit)?,
                high,
            )
        };
        match high {
            Some(high) if low <= high => {
                blocks.low = low;
                blocks.high = high;
                blocks.last = low;
            }
            _ => self.end = End::Reached,
        }
        Ok(())
    }

    /// The first block a scan from `lower` reads.
    fn low(
        segment: &Segment,
        lower: Bound<&[u8]>,
        floor: usize,
        part: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<usize, Error> {
        Ok(match lower {
            Bound::Included(key) | Bound::Excluded(key) => segment
                .containing(key, part, admit)?
                .unwrap_or(0)
                .max(floor),
            Bound::Unbounded => floor,
        })
    }

    /// The last block a scan to `upper` reads, if any.
    fn high(
        segment: &Segment,
        upper: Bound<&[u8]>,
        ceiling: usize,
        part: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<Option<usize>, Error> {
        let end = match upper {
            Bound::Included(key) => segment.bound(key, true, part, admit)?,
            Bound::Excluded(key) => segment.bound(key, false, part, admit)?,
            Bound::Unbounded => return Ok(Some(ceiling)),
        };
        Ok(end.checked_sub(1).map(|last| last.min(ceiling)))
    }
}

impl<'a> Iterator for Entries<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if matches!(self.end, End::Failed(_))
            && let End::Failed(error) = std::mem::replace(&mut self.end, End::Reached)
        {
            return Some(Err(error));
        }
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
                if let Err(error) = self.bound() {
                    self.end = End::Reached;
                    return Some(Err(error));
                }
                if self.end.reached() {
                    return None;
                }
                match self.blocks.next()? {
                    Ok(block) => {
                        if let Err(error) = self.enter(block) {
                            self.end = End::Reached;
                            return Some(Err(error));
                        }
                    }
                    Err(error) => {
                        self.end = End::Reached;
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
                    self.end = End::Reached;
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
}

/// What a walk of ascending lookups in one segment keeps from one lookup to the next: the
/// partition and filter it last read, the block it last read, and the run of blocks a batched
/// read last decoded. Each serves the next lookup while the key lies in it.
#[derive(Default)]
pub(crate) struct Near {
    part: Option<Arc<Part>>,
    filter: Option<Arc<Filter>>,
    block: Option<(usize, Arc<Block>)>,
    run: Option<Run>,
}

/// How far a batched read reaches past the key it looks up: its last key, and the keys it has
/// left, this one among them.
#[derive(Clone, Copy)]
pub(crate) struct Reach<'a> {
    pub(crate) last: &'a [u8],
    pub(crate) remaining: usize,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn beyond() -> Error {
    Error::corrupt("segment", "a block its partitions do not index")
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
        let table = Table::decode(table)?;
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

    /// The additional data of the partition or filter of segment `id` at `at`.
    fn unit_data(kind: Kind, cipher: &Cipher, id: u64, at: u64) -> Data {
        Data::new(
            kind,
            cipher.store(),
            &[&id.to_le_bytes(), &at.to_le_bytes()],
        )
    }

    fn unit(&self, kind: Kind, (at, size): Site, position: u64) -> Result<Vec<u8>, Error> {
        let mut bytes = vec![0; size as usize];
        self.file.read(at, &mut bytes)?;
        let body = bytes
            .len()
            .checked_sub(TAG)
            .ok_or_else(|| Error::corrupt("segment", "a unit shorter than its tag"))?;
        let (sealed, tag) = bytes.split_at_mut(body);
        let nonce = Cipher::at(self.salt, position);
        if !self.cipher.open(
            &Self::unit_data(kind, &self.cipher, self.id, at),
            &nonce,
            sealed,
            tag,
        ) {
            return Err(Error::corrupt("segment", "a unit's tag does not hold"));
        }
        bytes.truncate(body);
        self.cache.missed();
        Ok(bytes)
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

    /// Partition `part`, from the cache or its file; a merge's read reads it past the cache.
    fn part(&self, part: usize, admit: Admit) -> Result<Arc<Part>, Error> {
        let touch = admit != Admit::Pass;
        if let Some(held) = self.cache.part(self.id, part, touch) {
            return Ok(held);
        }
        let bytes = self.unit(Kind::Part, self.table.place(part), PARTS + part as u64)?;
        let decoded = Part::decode(bytes, self.id)?;
        if decoded.number != self.table.number(part)
            || decoded.last() + 1 != self.table.number(part + 1)
        {
            return Err(Error::corrupt(
                "segment",
                "a partition that does not index its blocks",
            ));
        }
        let decoded = Arc::new(decoded);
        if touch {
            self.cache.write_part(self.id, part, &decoded);
        }
        Ok(decoded)
    }

    fn filter_at<'h>(
        &self,
        part: usize,
        kept: &'h mut Option<Arc<Filter>>,
        admit: Admit,
    ) -> Result<&'h Filter, Error> {
        let held = kept
            .as_ref()
            .is_some_and(|held| held.segment == self.id && held.part == part);
        if !held {
            let touch = admit != Admit::Pass;
            let filter = if let Some(cached) = self.cache.filter(self.id, part, touch) {
                cached
            } else {
                let place = self.table.filter(part);
                let bytes = self.unit(Kind::Filter, place, FILTERS + part as u64)?;
                let decoded = Arc::new(Filter::decode(bytes, self.id, part)?);
                if touch {
                    self.cache.write_filter(self.id, part, &decoded);
                }
                decoded
            };
            *kept = Some(filter);
        }
        kept.as_deref().ok_or_else(beyond)
    }

    /// Partition `part`, kept in `held` for the lookups after it.
    fn part_at<'h>(
        &self,
        part: usize,
        held: &'h mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<&'h Part, Error> {
        let number = self.table.number(part);
        let kept = held
            .as_ref()
            .is_some_and(|kept| kept.segment == self.id && kept.number == number);
        if !kept {
            *held = Some(self.part(part, admit)?);
        }
        held.as_deref().ok_or_else(beyond)
    }

    /// The partition indexing block `number`, kept in `held` for the lookups after it.
    fn holding<'h>(
        &self,
        number: usize,
        held: &'h mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<&'h Part, Error> {
        let kept = held
            .as_ref()
            .is_some_and(|kept| kept.segment == self.id && kept.has(number));
        if !kept {
            if number >= self.table.blocks {
                return Err(beyond());
            }
            *held = Some(self.part(self.table.holding(number), admit)?);
        }
        held.as_deref()
            .filter(|kept| kept.has(number))
            .ok_or_else(beyond)
    }

    /// How block `number`'s first key orders against `key`: from the table for a partition's
    /// first block, else from its partition.
    fn order(
        &self,
        number: usize,
        key: &[u8],
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<Ordering, Error> {
        match self.table.order(number, key) {
            Some(order) => Ok(order),
            None => Ok(self.holding(number, held, admit)?.order(number, key)),
        }
    }

    /// Whether block `number`'s range holds `key`.
    fn covers(
        &self,
        number: usize,
        key: &[u8],
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<bool, Error> {
        Ok(self.order(number, key, held, admit)? != Ordering::Greater
            && (number + 1 == self.table.blocks
                || self.order(number + 1, key, held, admit)? == Ordering::Greater))
    }

    /// The block that would hold `key`: the last whose first key is at most `key`, if any is.
    fn containing(
        &self,
        key: &[u8],
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<Option<usize>, Error> {
        let Some(part) = self.table.containing(key) else {
            return Ok(None);
        };
        Ok(self
            .part_at(part, held, admit)?
            .bound(key, true)
            .checked_sub(1))
    }

    /// The first block whose first key is past `key`, or is `key` itself unless `inclusive`: the
    /// end of the blocks before it.
    fn bound(
        &self,
        key: &[u8],
        inclusive: bool,
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<usize, Error> {
        match self.table.bound(key, inclusive).checked_sub(1) {
            None => Ok(0),
            Some(part) => Ok(self.part_at(part, held, admit)?.bound(key, inclusive)),
        }
    }

    /// The work of the entries before block `number`; past the last, all of them.
    fn before(
        &self,
        number: usize,
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<u64, Error> {
        if number >= self.table.blocks {
            return Ok(self.work);
        }
        Ok(self.holding(number, held, admit)?.before(number))
    }

    /// The bytes a range deletion of `[lower, upper)` hides here: the blocks wholly within it,
    /// by the block index, at the work each records, and the entries within it of the two blocks
    /// at its edges, by reading them, so a range costs a search and two blocks at most. A merge
    /// asks it, so it reads past the cache.
    pub(crate) fn spanned(
        &self,
        lower: &[u8],
        upper: &[u8],
        near: &mut Near,
    ) -> Result<u64, Error> {
        let part = &mut near.part;
        let (first, end) = (
            self.bound(lower, false, part, Admit::Pass)?,
            self.bound(upper, false, part, Admit::Pass)?,
        );
        let mut bytes = match end.checked_sub(1) {
            Some(last) if last > first => {
                self.before(last, part, Admit::Pass)? - self.before(first, part, Admit::Pass)?
            }
            _ => 0,
        };
        let starts = self.bound(lower, true, part, Admit::Pass)? > first;
        let edges = [
            first.checked_sub(1).filter(|_| !starts),
            end.checked_sub(1).filter(|last| *last >= first),
        ];
        for number in edges.into_iter().flatten() {
            bytes += self.passing(number, near)?.within(lower, upper)?;
        }
        Ok(bytes)
    }

    /// Block `number`, read past the cache and kept in `near` for the lookups after it.
    fn passing(&self, number: usize, near: &mut Near) -> Result<Arc<Block>, Error> {
        if let Some((_, block)) = near.block.as_ref().filter(|(at, _)| *at == number) {
            return Ok(Arc::clone(block));
        }
        let part = self.holding(number, &mut near.part, Admit::Pass)?;
        let place = (part.at(number), part.size(number));
        let block = self.block(number, place, Admit::Pass)?;
        near.block = Some((number, Arc::clone(&block)));
        Ok(block)
    }

    /// The block that may hold `key`, whose filter hash is `hash`, by the table, the partition's
    /// filter and the partition: its number and place, or `None` when the segment cannot hold the
    /// key. A key the filter rules out reads no partition.
    fn find(
        &self,
        key: &[u8],
        hash: Option<u64>,
        (held, kept): (&mut Option<Arc<Part>>, &mut Option<Arc<Filter>>),
        admit: Admit,
    ) -> Result<Option<(usize, Site)>, Error> {
        if !self.table.within(key) {
            return Ok(None);
        }
        let Some(part) = self.table.containing(key) else {
            return Ok(None);
        };
        if hash.is_some() && !self.filter_at(part, kept, admit)?.may_hold(hash) {
            return Ok(None);
        }
        let part = self.part_at(part, held, admit)?;
        let Some(number) = part.bound(key, true).checked_sub(1) else {
            return Ok(None);
        };
        Ok(Some((number, (part.at(number), part.size(number)))))
    }

    /// The work of what the segment holds for `key`, whose filter hash is `hash`: its key, value
    /// and nine bytes, `None` when it holds nothing. A merge's lookups ascend, so each reuses
    /// `near`, the partition and block the last one read, while the key lies in them, and reads
    /// past the cache.
    pub(crate) fn weigh(
        &self,
        key: &[u8],
        hash: Option<u64>,
        near: &mut Near,
    ) -> Result<Option<u64>, Error> {
        let close = match &near.block {
            Some((number, _)) => self.covers(*number, key, &mut near.part, Admit::Pass)?,
            None => false,
        };
        if !close {
            let found = self.find(key, hash, (&mut near.part, &mut near.filter), Admit::Pass)?;
            let Some((number, place)) = found else {
                return Ok(None);
            };
            near.block = Some((number, self.block(number, place, Admit::Pass)?));
        }
        let Some((_, block)) = &near.block else {
            return Ok(None);
        };
        let mut work = None;
        block.find(key, &mut |value| {
            work = Some((key.len() + value.map_or_default(<[u8]>::len) + 9) as u64);
        })?;
        Ok(work)
    }

    /// Whether reads keep hitting a cached block of this segment holding keys from `first` to
    /// `last` that `take` accepts, handed the block's segment and number and the bytes it holds.
    /// Looks at no more than `HOT` blocks, by the partitions the cache holds alone, so a check
    /// reads nothing, and costs nothing for a segment the cache holds no block of: a block reads
    /// hit was found through its partition, which a query's read admitted beside it.
    pub(crate) fn hot(
        &self,
        first: &[u8],
        last: &[u8],
        take: &mut dyn FnMut((u64, usize), usize) -> bool,
    ) -> bool {
        if !self.cache.holds(self.id) {
            return false;
        }
        let Some((low, high)) = self
            .table
            .overlapping(Bound::Included(first), Bound::Included(last))
        else {
            return false;
        };
        let mut looked = 0;
        for part in low..=high {
            let Some(part) = self.cache.part(self.id, part, false) else {
                continue;
            };
            let from = part.bound(first, true).saturating_sub(1).max(part.number);
            let to = part.bound(last, true).saturating_sub(1).min(part.last());
            for number in from..=to {
                if looked > HOT {
                    return false;
                }
                looked += 1;
                if let Some(held) = self.cache.hot(self.id, number)
                    && take((self.id, number), held)
                {
                    return true;
                }
            }
        }
        false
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
        let Some((number, place)) = self.find(key, hash, (&mut None, &mut None), admit)? else {
            return Ok(false);
        };
        self.block(number, place, admit)?.find(key, visit)
    }

    /// The block of `run` whose range holds `key`, moving it on past the blocks before; `None`
    /// when `key` lies before the block reached or past the run.
    fn reach(
        &self,
        run: &mut Run,
        key: &[u8],
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<Option<usize>, Error> {
        while run.at < run.blocks.len() {
            let number = run.first + run.at;
            if !self.covers(number, key, held, admit)? {
                if self.order(number, key, held, admit)? == Ordering::Greater {
                    return Ok(None);
                }
                run.at += 1;
                continue;
            }
            return Ok(Some(run.at));
        }
        Ok(None)
    }

    /// [`Self::read`] for one key of an ascending batch: a key within the blocks the batch last
    /// read here (`near`) is found there without the filter or the cache. The blocks the batch
    /// reads become `near`'s, and cost one seek.
    #[expect(
        clippy::too_many_arguments,
        reason = "a batched lookup: the key, its hash and reach, what the batch keeps, its seeks, \
            its admission and the visit"
    )]
    pub(crate) fn read_near(
        &self,
        key: &[u8],
        hash: Option<u64>,
        near: &mut Near,
        reach: Reach<'_>,
        seeks: &mut usize,
        admit: Admit,
        visit: &mut dyn FnMut(Option<&[u8]>),
    ) -> Result<bool, Error> {
        let mut at = match &mut near.run {
            Some(run) => self.reach(run, key, &mut near.part, admit)?,
            None => None,
        };
        if at.is_none() {
            let found = self.find(key, hash, (&mut near.part, &mut near.filter), admit)?;
            let Some((number, _)) = found else {
                return Ok(false);
            };
            *seeks += 1;
            let mut run = self.ahead(number, reach, &mut near.part, admit)?;
            at = self.reach(&mut run, key, &mut near.part, admit)?;
            near.run = Some(run);
        }
        let block = at.and_then(|at| near.run.as_ref()?.blocks.get(at));
        match block {
            Some(block) => block.find(key, visit),
            None => Ok(false),
        }
    }

    /// Block `number`, read with the uncached blocks after it in its partition that the batch
    /// will reach when it has at least one key left for each: a batch of neighbouring keys reads
    /// its blocks in one file read, and a sparse one reads only the blocks it needs. The batch
    /// holds the run, so a block the cache does not keep is still decoded once.
    fn ahead(
        &self,
        number: usize,
        reach: Reach<'_>,
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<Run, Error> {
        let touch = admit == Admit::Cache;
        if let Some(block) = self.cache.read(self.id, number, touch) {
            return Ok(Run::new(number, vec![block]));
        }
        let part = self.holding(number, held, admit)?;
        let end = part
            .bound(reach.last, true)
            .saturating_sub(1)
            .max(number)
            .min(part.last());
        let mut last = number;
        if end - number < reach.remaining {
            let mut bytes = part.size(number) as usize;
            while last < end
                && bytes + part.size(last + 1) as usize <= READAHEAD_MAX
                && !self.cache.peek(self.id, last + 1)
            {
                last += 1;
                bytes += part.size(last) as usize;
            }
        }
        if last == number {
            let place = (part.at(number), part.size(number));
            return Ok(Run::new(number, vec![self.block(number, place, admit)?]));
        }
        let start = part.at(number);
        let mut buffer = vec![
            0;
            usize::try_from(part.at(last) + u64::from(part.size(last)) - start)
                .unwrap_or(0)
        ];
        self.file.read(start, &mut buffer)?;
        let mut blocks = Vec::with_capacity(last - number + 1);
        for at in number..=last {
            let from = usize::try_from(part.at(at) - start).unwrap_or(0);
            let bytes = buffer
                .get_mut(from..from + part.size(at) as usize)
                .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
            Block::unseal(self, at, part.at(at), bytes)?;
            let block = Block::decode(bytes).map(Arc::new)?;
            self.cache.missed();
            if touch {
                self.cache.write(self.id, at, &block, false);
            }
            blocks.push(block);
        }
        Ok(Run::new(number, blocks))
    }

    /// Block `number`, which lies at `place`: from the cache, or its file, cached as `admit` says.
    fn block(&self, number: usize, (at, size): Site, admit: Admit) -> Result<Arc<Block>, Error> {
        let touch = admit == Admit::Cache;
        if let Some(block) = self.cache.read(self.id, number, touch) {
            return Ok(block);
        }
        let mut bytes = vec![0; size as usize];
        self.file.read(at, &mut bytes)?;
        Block::unseal(self, number, at, &mut bytes)?;
        let block = Block::decode(&bytes).map(Arc::new)?;
        self.cache.missed();
        if touch {
            self.cache.write(self.id, number, &block, false);
        }
        Ok(block)
    }

    /// Entries within the bounds, ascending or descending, tombstones included, read through
    /// `lane`, whose reader keeps what it read ahead for the next scan of the segment it is
    /// handed to. The table bounds the blocks by partition; the scan's first step narrows them by
    /// the partitions at its ends.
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
        let (low, high) = (table.number(first), table.number(last + 1) - 1);
        let Lane { reader, key, spare } = lane;
        let blocks = Blocks {
            segment: self,
            low,
            high,
            descending,
            reader,
            read: 0,
            last: low,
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
            end: End::Open,
            bounded: false,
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
    /// Where each block of `buffered` lies in the file and its bytes.
    places: Vec<Site>,
    /// Which blocks of `buffered` are opened in place: a later scan handed the reader decodes them
    /// again without opening them twice.
    opened: Vec<bool>,
    /// The partition its scans last read.
    part: Option<Arc<Part>>,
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
            places: Vec::new(),
            opened: Vec::new(),
            part: None,
        }
    }

    /// As [`Self::new`] made it, its buffers' room kept: a new scan reads nothing the last left.
    fn reset(&mut self, sources: usize) {
        self.window = READAHEAD;
        self.most = (READAHEAD_MAX / sources.max(1)).max(READAHEAD);
        self.buffered = 0..0;
        self.places.clear();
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

    /// Lets go of what its scans read: the partition, the bytes read ahead and the block its
    /// slice was rebuilt from, keeping the room of its keys and slots.
    pub(crate) fn release(&mut self) {
        self.reader.part = None;
        self.reader.buffer = Vec::new();
        self.reader.buffered = 0..0;
        if let Some(keyed) = self.spare.as_mut().and_then(Arc::get_mut) {
            keyed.block = None;
        }
    }
}

/// The blocks a scan reads, in its order. A run of uncached blocks of one partition comes in one
/// file read, the run growing from `READAHEAD` to the reader's most bytes; past its first `CACHED`
/// blocks the scan caches what it reads cold.
struct Blocks<'a> {
    segment: &'a Segment,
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
        let touch = self.admit == Admit::Cache;
        if let Some(block) = segment.cache.read(segment.id, number, touch) {
            return Ok(block);
        }
        if !self.reader.buffered.contains(&number) {
            let first = self.run(number)?;
            let reader = &mut *self.reader;
            let (start, end) = match (reader.places.first(), reader.places.last()) {
                (Some(first), Some(last)) => (first.0, last.0 + u64::from(last.1)),
                _ => return Err(beyond()),
            };
            reader
                .buffer
                .resize(usize::try_from(end - start).unwrap_or(0), 0);
            segment.file.read(start, &mut reader.buffer)?;
            reader.buffered = first..first + reader.places.len();
            reader.opened.clear();
            reader.opened.resize(reader.places.len(), false);
            reader.window = (reader.window * 2).min(reader.most);
        }
        let reader = &mut *self.reader;
        let local = number - reader.buffered.start;
        let base = reader.places.first().map_or_default(|place| place.0);
        let (at, size) = *reader.places.get(local).ok_or_else(beyond)?;
        let from = usize::try_from(at - base).unwrap_or(0);
        let bytes = reader
            .buffer
            .get_mut(from..from + size as usize)
            .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
        let opened = reader
            .opened
            .get_mut(local)
            .ok_or_else(|| Error::corrupt("segment", "a block past its read"))?;
        if !*opened {
            Block::unseal(segment, number, at, bytes)?;
            *opened = true;
        }
        let block = Block::decode(bytes).map(Arc::new)?;
        segment.cache.missed();
        if touch {
            segment
                .cache
                .write(segment.id, number, &block, self.read >= CACHED);
        }
        Ok(block)
    }

    /// The blocks one read takes to reach `number`, in the scan's direction: consecutive blocks
    /// of its partition within the window, `number` among them, their places in the reader's,
    /// in file order. Answers the first.
    fn run(&mut self, number: usize) -> Result<usize, Error> {
        let reader = &mut *self.reader;
        let part = self.segment.holding(number, &mut reader.part, self.admit)?;
        let places = &mut reader.places;
        places.clear();
        let mut bytes = part.size(number) as usize;
        places.push((part.at(number), part.size(number)));
        let mut at = number;
        if self.descending {
            let low = self.low.max(part.number);
            while at > low && bytes + part.size(at - 1) as usize <= reader.window {
                at -= 1;
                bytes += part.size(at) as usize;
                places.push((part.at(at), part.size(at)));
            }
            places.reverse();
            Ok(at)
        } else {
            let high = self.high.min(part.last());
            while at < high && bytes + part.size(at + 1) as usize <= reader.window {
                at += 1;
                bytes += part.size(at) as usize;
                places.push((part.at(at), part.size(at)));
            }
            Ok(number)
        }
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
