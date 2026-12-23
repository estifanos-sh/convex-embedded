//! docs/spec/storage/lsm.yaml, Format; docs/spec/storage/cipher.md, Units, Nonce; docs/spec/storage/segments.md, Partitions

use std::cmp::Ordering;
use std::ops::{Bound, ControlFlow};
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
/// docs/spec/storage/lsm.yaml, Format
const ENTRY: usize = 3 * 10;
/// docs/spec/storage/lsm.yaml, Built
pub(crate) const WRITE: usize = 256 * 1024;
/// docs/spec/storage/lsm.yaml, Scanned
const READAHEAD: usize = BLOCK;
/// docs/spec/storage/lsm.yaml, Scanned
const READAHEAD_MAX: usize = 512 * 1024;
/// docs/spec/storage/lsm.yaml, Scanned
const CACHED: usize = 2;
pub(crate) const FOOTER: usize = 16 + NONCE + TAG;
/// docs/spec/storage/segments.md, Hot
const HOT: usize = 8;
const MAGIC: u32 = 0x4c53_4d3b;
/// docs/spec/storage/lsm.yaml, Format
const HEADER: usize = 8;
/// docs/spec/storage/lsm.yaml, Sealed
const TABLE: u64 = u64::MAX;
/// docs/spec/storage/lsm.yaml, Sealed
const PARTS: u64 = 1 << 63;
/// docs/spec/storage/cipher.md, Nonce
const FILTERS: u64 = PARTS | 1 << 62;
/// docs/spec/storage/lsm.yaml, Format
pub(crate) const RESTART: usize = 16;

/// docs/spec/storage/lsm.yaml, Format
type Site = (u64, u32);

pub(crate) struct Segment {
    pub(crate) id: u64,
    file: Arc<dyn File>,
    cipher: Arc<Cipher>,
    /// docs/spec/storage/lsm.yaml, Sealed; docs/spec/storage/cipher.md, Nonce
    salt: [u8; NONCE],
    table: Table,
    cache: Arc<Cache>,
    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) work: u64,
    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) values: u64,
    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) hidden: u64,
}

/// docs/spec/storage/lsm.yaml, Built
#[derive(Default)]
pub(crate) struct Scratch {
    out: Vec<u8>,
    blocks: Closed<Ended>,
    parts: Closed<Placed>,
    packer: Option<block::Packer>,
}

/// docs/spec/storage/lsm.yaml, Built; docs/spec/storage/segments.md, Partitions
pub(crate) struct Builder {
    id: u64,
    file: Arc<dyn File>,
    at: u64,
    out: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Built
    blocks: Closed<Ended>,
    /// docs/spec/storage/lsm.yaml, Built
    parts: Closed<Placed>,
    /// docs/spec/storage/lsm.yaml, Built
    count: usize,
    /// docs/spec/storage/lsm.yaml, Built
    start: u64,
    before: u64,
    /// docs/spec/storage/lsm.yaml, Built
    hashes: Vec<u64>,
    /// docs/spec/storage/lsm.yaml, Built
    bits: Vec<u64>,
    unit: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Built
    closed_first: Vec<u8>,
    closed_last: Vec<u8>,
    block: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Built
    first: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Built
    last: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Built
    restarts: Vec<u32>,
    /// docs/spec/storage/lsm.yaml, Built
    entries: usize,
    filtered: fn(&[u8]) -> bool,
    work: u64,
    values: u64,
    hidden: u64,
    /// docs/spec/storage/lsm.yaml, Built
    buffered: usize,
    unsynced: u64,
    /// docs/spec/storage/lsm.yaml, Built
    last_block: Vec<u8>,
    fresh: bool,
    /// docs/spec/storage/lsm.yaml, Built
    packed: Vec<u8>,
    packer: block::Packer,
    cipher: Arc<Cipher>,
    /// docs/spec/storage/lsm.yaml, Built
    salt: [u8; NONCE],
    /// docs/spec/storage/segments.md, Admission
    cache: Arc<Cache>,
}

/// docs/spec/storage/lsm.yaml, Built
const SYNC_EVERY: u64 = 8 * 1024 * 1024;

impl Builder {
    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn open(
        io: &dyn Io,
        base: &str,
        id: u64,
        filtered: fn(&[u8]) -> bool,
        (cipher, cache): (&Arc<Cipher>, &Arc<Cache>),
        scratch: Scratch,
        writes: u64,
    ) -> Result<Self, Error> {
        let file = io.open(&Segment::name(base, id))?;
        file.truncate(0)?;
        let Scratch {
            mut out,
            mut blocks,
            mut parts,
            packer,
        } = scratch;
        out.clear();
        #[cfg(feature = "counters")]
        if packer.is_none() {
            crate::counted::COLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        let writes = usize::try_from(writes).unwrap_or(usize::MAX);
        Self::hold(&mut out, writes.min(WRITE) + BLOCK + HEADER + TAG);
        blocks.hold(writes);
        parts.hold(writes);
        Ok(Self {
            id,
            file,
            at: 0,
            out,
            blocks,
            parts,
            count: 0,
            start: 0,
            before: 0,
            hashes: Vec::new(),
            bits: Vec::new(),
            unit: Vec::new(),
            closed_first: Vec::new(),
            closed_last: Vec::new(),
            block: Vec::with_capacity(writes.min(BLOCK + 1024)),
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
            packed: Vec::with_capacity(writes.min(BLOCK + 1024)),
            packer: packer.unwrap_or_default(),
            salt: cipher.salt(),
            cipher: Arc::clone(cipher),
            cache: Arc::clone(cache),
        })
    }

    pub(crate) const fn flushed_to(&self) -> u64 {
        self.at
    }

    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn closed(&mut self) -> Option<(usize, &[u8], &[u8])> {
        if !std::mem::take(&mut self.fresh) {
            return None;
        }
        let number = self.count.checked_sub(1)?;
        Some((number, &self.closed_first, &self.closed_last))
    }

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) const fn closed_size(&self) -> usize {
        self.last_block.len()
    }

    /// docs/spec/storage/segments.md, Hot
    pub(crate) fn carry(&self, cache: &Cache) -> Result<(), Error> {
        let Some(number) = self.count.checked_sub(1) else {
            return Ok(());
        };
        let block = Arc::new(Block::open(self.last_block.clone())?);
        cache.warm(self.id, number, &block);
        Ok(())
    }

    /// docs/spec/storage/segments.md, Weight
    pub(crate) fn hide(&mut self, bytes: u64) {
        self.hidden = self.hidden.saturating_add(bytes);
    }

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn push(&mut self, key: &[u8], value: Option<&[u8]>) -> Result<(), Error> {
        let entry = key.len() + value.map_or_default(<[u8]>::len) + ENTRY;
        if !self.block.is_empty() && self.block.len() + entry > BLOCK {
            self.close_block()?;
        }
        self.block.reserve(entry + 4 * (self.restarts.len() + 2));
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
        let size = self.packed.len() + HEADER + TAG;
        self.fit(size)?;
        let packed = &self.packed;
        let at = self.at + self.out.len() as u64;
        let nonce = Cipher::at(self.salt, self.count as u64);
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
        Self::room(&mut self.out, size);
        #[cfg(feature = "counters")]
        let capacity = self.out.capacity();
        self.out.extend_from_slice(&head);
        let start = self.out.len();
        self.out.extend_from_slice(packed);
        let data = Block::data(&self.cipher, self.id, at, head);
        let tag = self.cipher.seal(&data, &nonce, &mut self.out[start..]);
        self.out.extend_from_slice(&tag);
        #[cfg(feature = "counters")]
        crate::counted::outgrown(capacity, self.out.capacity());
        self.fresh = true;
        self.buffered += packed.len();
        std::mem::swap(&mut self.block, &mut self.last_block);
        self.block.clear();
        if Part::encoded(&self.blocks) + Filter::bytes(self.hashes.len()) >= PART {
            self.close_part()?;
        }
        if self.out.len() >= WRITE {
            self.file.write(self.at, &self.out[..WRITE])?;
            self.at += WRITE as u64;
            self.out.drain(..WRITE);
            self.flushed()?;
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Built
    fn close_part(&mut self) -> Result<(), Error> {
        let Some(last) = self.blocks.len().checked_sub(1) else {
            return Ok(());
        };
        let number = self.count - self.blocks.len();
        let part = self.parts.len();
        self.unit.clear();
        Part::encode(
            (number, self.start, self.before),
            &self.blocks,
            &mut self.unit,
        );
        let decoded = Part::decode(self.unit.clone(), self.id)?;
        self.cache.write_part(self.id, part, &Arc::new(decoded));
        self.fit(self.unit.len() + TAG)?;
        let at = self.at + self.out.len() as u64;
        let size = self.seal_unit(Kind::Part, PARTS + part as u64, at);
        self.unit.clear();
        Filter::build(&self.hashes, &mut self.bits, &mut self.unit);
        let decoded = Filter::decode(self.unit.clone(), self.id, part)?;
        self.cache.write_filter(self.id, part, &Arc::new(decoded));
        self.fit(self.unit.len() + TAG)?;
        let filtered = self.at + self.out.len() as u64;
        let filter = self.seal_unit(Kind::Filter, FILTERS + part as u64, filtered);
        self.parts.push(
            self.blocks.first(0),
            Placed {
                at,
                size: length(size),
                filter: length(filter),
                number: length(number),
            },
        );
        self.start = filtered + filter as u64;
        self.before = self.blocks.place(last).work;
        self.blocks.clear();
        self.hashes.clear();
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Built
    fn fit(&mut self, size: usize) -> Result<(), Error> {
        if !self.out.is_empty() && self.out.len() + size > self.out.capacity() {
            self.flush()?;
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Built
    fn hold(out: &mut Vec<u8>, bytes: usize) {
        #[cfg(feature = "counters")]
        if out.capacity() < bytes {
            crate::counted::RESERVED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        out.reserve(bytes.saturating_sub(out.len()));
    }

    /// docs/spec/storage/lsm.yaml, Built
    fn room(out: &mut Vec<u8>, bytes: usize) {
        if out.capacity() - out.len() < bytes {
            Self::hold(out, (WRITE + BLOCK + HEADER + TAG).max(out.len() + bytes));
        }
    }

    fn seal_unit(&mut self, kind: Kind, position: u64, at: u64) -> usize {
        let nonce = Cipher::at(self.salt, position);
        #[cfg(feature = "counters")]
        crate::counted::AEAD.seal(&nonce);
        let data = Segment::unit_data(kind, &self.cipher, self.id, at);
        let tag = self.cipher.seal(&data, &nonce, &mut self.unit);
        Self::room(&mut self.out, self.unit.len() + TAG);
        #[cfg(feature = "counters")]
        let capacity = self.out.capacity();
        self.out.extend_from_slice(&self.unit);
        self.out.extend_from_slice(&tag);
        #[cfg(feature = "counters")]
        crate::counted::outgrown(capacity, self.out.capacity());
        self.unit.len() + TAG
    }

    /// docs/spec/storage/lifecycle.yaml, Asked
    pub(crate) fn spill(&mut self) -> Result<(), Error> {
        if self.out.is_empty() {
            return Ok(());
        }
        self.flush()
    }

    /// docs/spec/storage/lsm.yaml, Built; docs/spec/storage/maintenance.md, Bounded
    pub(crate) fn unbuffer(&mut self) -> Result<bool, Error> {
        let take = self.out.len().min(WRITE);
        if take == 0 {
            return Ok(false);
        }
        self.file.write(self.at, &self.out[..take])?;
        self.at += take as u64;
        self.out.drain(..take);
        self.flushed()?;
        Ok(true)
    }

    fn flush(&mut self) -> Result<(), Error> {
        self.file.write(self.at, &self.out)?;
        self.at += self.out.len() as u64;
        self.out.clear();
        self.flushed()
    }

    fn flushed(&mut self) -> Result<(), Error> {
        self.unsynced += self.buffered as u64;
        self.buffered = 0;
        if self.unsynced >= SYNC_EVERY {
            self.file.order()?;
            self.unsynced = 0;
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn sealing(&self) -> u64 {
        let part = if !self.blocks.is_empty() || !self.block.is_empty() {
            Part::encoded(&self.blocks) + Filter::bytes(self.hashes.len())
        } else {
            0
        };
        (self.out.len()
            + self.block.len()
            + part
            + Table::encoded(&self.parts, 0, self.last.len())
            + FOOTER) as u64
    }

    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn seal(
        mut self,
        ranges: &Ranges,
        then: &mut dyn FnMut(&mut Self) -> Result<(), Error>,
    ) -> Result<(Sealed, usize), Error> {
        self.close_block()?;
        self.close_part()?;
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
    /// docs/spec/storage/lsm.yaml, Built
    pub(crate) fn finish(self) -> (Segment, Scratch) {
        let Self {
            builder: this,
            table,
        } = self;
        let segment = Segment {
            id: this.id,
            work: table.work,
            values: table.values,
            hidden: table.hidden,
            file: this.file,
            cipher: this.cipher,
            salt: this.salt,
            table,
            cache: this.cache,
        };
        let (mut blocks, mut parts) = (this.blocks, this.parts);
        blocks.clear();
        parts.clear();
        let scratch = Scratch {
            out: this.out,
            blocks,
            parts,
            packer: Some(this.packer),
        };
        #[cfg(feature = "counters")]
        crate::counted::RETAINED.fetch_max(
            (scratch.blocks.held() + scratch.parts.held()) as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        #[cfg(feature = "counters")]
        crate::counted::WRITTEN.fetch_max(
            scratch.out.capacity() as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        (segment, scratch)
    }
}

/// docs/spec/storage/lsm.yaml, Format
pub(crate) struct Block {
    bytes: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Format
    end: usize,
    restarts: usize,
}

/// docs/spec/storage/lsm.yaml, Format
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

/// docs/spec/storage/lsm.yaml, Format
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

/// docs/spec/storage/lsm.yaml, Format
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
    /// docs/spec/storage/lsm.yaml, Sealed
    fn data(cipher: &Cipher, id: u64, at: u64, head: [u8; 8]) -> Data {
        Data::new(
            Kind::Block,
            cipher.store(),
            &[&id.to_le_bytes(), &at.to_le_bytes(), &head],
        )
    }

    /// docs/spec/storage/lsm.yaml, Format
    fn head(bytes: &[u8]) -> Result<(usize, usize, [u8; 8]), Error> {
        let head: [u8; 8] = *bytes.first_chunk().ok_or_else(|| malformed("truncated"))?;
        let word =
            |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
        Ok((word(0) as usize, word(4) as usize, head))
    }

    /// docs/spec/storage/lsm.yaml, Sealed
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

    /// docs/spec/storage/lsm.yaml, Format
    fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let (packed, size, _) = Self::head(bytes)?;
        let end = HEADER
            .checked_add(packed)
            .ok_or_else(|| malformed("size"))?;
        let body = bytes
            .get(HEADER..end)
            .ok_or_else(|| malformed("truncated"))?;
        #[cfg(feature = "counters")]
        for (count, by) in crate::counted::UNPACKED.iter().zip([1, packed, size]) {
            count.fetch_add(by as u64, std::sync::atomic::Ordering::Relaxed);
        }
        Self::open(block::unpack(body, size)?)
    }

    /// docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Clock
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

/// docs/spec/storage/lsm.yaml, Format
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    bytes: &'a [u8],
    /// docs/spec/storage/lsm.yaml, Format
    end: usize,
    restarts: usize,
}

impl<'a> View<'a> {
    /// docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn entries(self) -> &'a [u8] {
        &self.bytes[..self.end]
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) const fn end(self) -> usize {
        self.end
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) const fn restarts(self) -> usize {
        self.restarts
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn restart(self, number: usize) -> usize {
        let at = self.end + number * 4;
        let mut word = [0; 4];
        word.copy_from_slice(&self.bytes[at..at + 4]);
        u32::from_le_bytes(word) as usize
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn entry(self, at: usize) -> Result<(Entry<'a>, usize), Error> {
        // docs/spec/storage/lsm.yaml, Format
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

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn restart_key(self, number: usize) -> Result<&'a [u8], Error> {
        let (entry, _) = self.entry(self.restart(number))?;
        if entry.shared != 0 {
            return Err(malformed("a restart shares a prefix"));
        }
        Ok(entry.suffix)
    }

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
    pub(crate) fn walk(
        self,
        key: &[u8],
        (at, stop): (usize, usize),
        visit: &mut dyn FnMut(Option<&'a [u8]>),
    ) -> Result<bool, Error> {
        // docs/spec/storage/lsm.yaml, Point
        let run = self
            .entries()
            .get(at..stop)
            .ok_or_else(|| malformed("a restart run outside the entries"))?;
        let mut cursor = value::Lax::new(run);
        // docs/spec/storage/lsm.yaml, Point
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
                // docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
    pub(crate) fn run_end(self, number: usize) -> usize {
        if number + 1 < self.restarts {
            self.restart(number + 1)
        } else {
            self.end
        }
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
#[derive(Default)]
pub(crate) struct Keyed {
    block: Option<Arc<Block>>,
    keys: Vec<u8>,
    slots: Vec<Slot>,
}

struct Slot {
    /// docs/spec/storage/lsm.yaml, Scanned
    key: u32,
    /// docs/spec/storage/lsm.yaml, Scanned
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

    /// docs/spec/storage/lsm.yaml, Scanned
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
    /// docs/spec/storage/lsm.yaml, Scanned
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

/// docs/spec/storage/lsm.yaml, Scanned
pub(crate) fn rebuild(key: &mut Vec<u8>, entry: &Entry<'_>) -> Result<(), Error> {
    if entry.shared > key.len() {
        return Err(malformed("a prefix longer than the key before it"));
    }
    key.truncate(entry.shared);
    key.extend_from_slice(entry.suffix);
    Ok(())
}

pub(crate) fn past(key: &[u8], upper: Bound<&[u8]>) -> bool {
    match upper {
        Bound::Included(bound) => key > bound,
        Bound::Excluded(bound) => key >= bound,
        Bound::Unbounded => false,
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
fn reaches(key: &[u8], entry: &Entry<'_>, stop: &[u8]) -> Result<bool, Error> {
    let prefix = key
        .get(..entry.shared)
        .ok_or_else(|| malformed("a prefix longer than the key before it"))?;
    let head = stop.get(..prefix.len().min(stop.len())).unwrap_or_default();
    Ok(match prefix.cmp(head) {
        std::cmp::Ordering::Equal => entry.suffix >= stop.get(prefix.len()..).unwrap_or_default(),
        order => order == std::cmp::Ordering::Greater,
    })
}

pub(crate) fn short(key: &[u8], lower: Bound<&[u8]>) -> bool {
    match lower {
        Bound::Included(bound) => key < bound,
        Bound::Excluded(bound) => key <= bound,
        Bound::Unbounded => false,
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
pub(crate) type Taken<'v> = dyn FnMut(&[u8], Option<&[u8]>) -> ControlFlow<()> + 'v;

/// docs/spec/storage/lsm.yaml, Scanned
enum Place<'a> {
    /// docs/spec/storage/lsm.yaml, Scanned
    Seek(&'a [u8]),
    /// docs/spec/storage/lsm.yaml, Scanned
    Next,
    /// docs/spec/storage/lsm.yaml, Scanned
    At(usize),
    /// docs/spec/storage/lsm.yaml, Scanned
    Below(usize),
}

/// docs/spec/storage/lsm.yaml, Scanned
pub(crate) struct Entries<'a> {
    blocks: Blocks<'a>,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    block: Option<Arc<Block>>,
    place: Place<'a>,
    key: &'a mut Vec<u8>,
    current: Option<Arc<Keyed>>,
    spare: &'a mut Option<Arc<Keyed>>,
    /// docs/spec/storage/lsm.yaml, Scanned
    slot: usize,
    take: usize,
    end: End,
    /// docs/spec/storage/lsm.yaml, Scanned
    bounded: bool,
}

/// docs/spec/storage/lsm.yaml, Scanned
enum Sink<'s, 'v> {
    Keyed(&'s mut Keyed),
    Visit(Option<&'s [u8]>, &'s mut Taken<'v>),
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
    /// docs/spec/storage/lsm.yaml, Scanned
    fn enter(&mut self, block: Arc<Block>) -> Result<(), Error> {
        self.key.clear();
        self.place = if self.blocks.descending {
            let run = match self.upper {
                Bound::Included(bound) | Bound::Excluded(bound) => block.run(bound)?,
                Bound::Unbounded => block.restarts.checked_sub(1),
            };
            run.map_or(Place::Next, |run| Place::Below(run + 1))
        } else {
            let run = match self.place {
                Place::Seek(bound) => block.run(bound)?,
                Place::Next | Place::At(_) | Place::Below(_) => None,
            };
            Place::At(run.map_or_default(|run| block.restart(run)))
        };
        self.block = Some(block);
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn ready(&mut self) -> Result<bool, Error> {
        if self.block.is_some() {
            return Ok(true);
        }
        self.bound()?;
        if self.end.reached() {
            return Ok(false);
        }
        match self.blocks.next() {
            None => Ok(false),
            Some(block) => {
                self.enter(block?)?;
                Ok(true)
            }
        }
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn parse(&mut self, mut at: usize, sink: &mut Sink<'_, '_>) -> Result<bool, Error> {
        let Some(block) = self.block.take() else {
            return Ok(false);
        };
        if let Sink::Keyed(keyed) = sink {
            keyed.reset(&block);
        }
        let (mut parsed, mut broke) = (0, false);
        while at < block.end {
            if let Sink::Keyed(keyed) = sink
                && keyed.len() >= self.take
            {
                break;
            }
            let (entry, next) = block.entry(at)?;
            if let Sink::Visit(Some(stop), _) = sink
                && reaches(self.key, &entry, stop)?
            {
                break;
            }
            parsed += 1;
            rebuild(self.key, &entry)?;
            at = next;
            if past(self.key, self.upper) {
                self.end = End::Reached;
                break;
            }
            if short(self.key, self.lower) {
                continue;
            }
            match sink {
                Sink::Keyed(keyed) => keyed.push(self.key, entry.value),
                Sink::Visit(_, visit) => {
                    let value = entry.value.map(|range| &block.entries()[range]);
                    if visit(self.key, value).is_break() {
                        broke = true;
                        break;
                    }
                }
            }
        }
        self.blocks.segment.cache.decoded(parsed);
        if self.end.reached() || at >= block.end {
            self.place = Place::Next;
        } else {
            self.place = Place::At(at);
            self.block = Some(block);
        }
        Ok(broke)
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn fill(&mut self, keyed: &mut Keyed) -> Result<(), Error> {
        if let Place::At(at) = self.place {
            self.parse(at, &mut Sink::Keyed(keyed))?;
            self.take = (self.take * 2).min(RESTART);
            return Ok(());
        }
        let Some(block) = self.block.take() else {
            return Ok(());
        };
        keyed.reset(&block);
        let Place::Below(runs) = self.place else {
            self.place = Place::Next;
            return Ok(());
        };
        let run = runs - 1;
        let (mut at, end) = (block.restart(run), block.run_end(run));
        self.key.clear();
        let (mut parsed, mut low) = (0, false);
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
        self.blocks.segment.cache.decoded(parsed);
        if low {
            self.end = End::Reached;
        }
        if low || run == 0 {
            self.place = Place::Next;
        } else {
            self.place = Place::Below(run);
            self.block = Some(block);
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn serve(
        &mut self,
        stop: Option<&[u8]>,
        visit: &mut Taken<'_>,
    ) -> Result<bool, Error> {
        if let End::Failed(_) = self.end
            && let End::Failed(error) = std::mem::replace(&mut self.end, End::Reached)
        {
            return Err(error);
        }
        if let Some(current) = &self.current {
            while self.slot < current.len() {
                let at = self.slot;
                if stop.is_some_and(|stop| current.key(at) >= stop) {
                    return Ok(false);
                }
                self.slot += 1;
                if visit(current.key(at), current.value(at)).is_break() {
                    return Ok(true);
                }
            }
        }
        while self.ready()? {
            let Place::At(at) = self.place else {
                return Ok(false);
            };
            if self.parse(at, &mut Sink::Visit(stop, visit))? {
                return Ok(true);
            }
            if self.block.is_some() {
                return Ok(false);
            }
        }
        Ok(false)
    }

    /// docs/spec/storage/lsm.yaml, Scanned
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

    /// docs/spec/storage/lsm.yaml, Scanned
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
    /// docs/spec/storage/lsm.yaml, Scanned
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

    /// docs/spec/storage/lsm.yaml, Scanned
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
        self.place = if self.blocks.descending {
            Place::Next
        } else {
            Place::Seek(key)
        };
        self.slot = match &self.current {
            Some(current) if !self.blocks.descending => current.len(),
            _ => 0,
        };
        self.take = 1;
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Scanned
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

    /// docs/spec/storage/lsm.yaml, Scanned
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

    /// docs/spec/storage/lsm.yaml, Scanned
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
            match self.ready() {
                Ok(true) => {}
                Ok(false) => return None,
                Err(error) => {
                    self.end = End::Reached;
                    return Some(Err(error));
                }
            }
            let mut run = self.reuse();
            let filled = match Arc::get_mut(&mut run) {
                Some(keyed) => self.fill(keyed),
                None => Ok(()),
            };
            if let Err(error) = filled {
                self.end = End::Reached;
                self.block = None;
                return Some(Err(error));
            }
            self.slot = if self.blocks.descending { run.len() } else { 0 };
            self.current = Some(run);
        }
    }
}

/// docs/spec/storage/lsm.yaml, Point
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

/// docs/spec/storage/lsm.yaml, Point
#[derive(Default)]
pub(crate) struct Near {
    part: Option<Arc<Part>>,
    filter: Option<Arc<Filter>>,
    block: Option<(usize, Arc<Block>)>,
    run: Option<Run>,
}

/// docs/spec/storage/lsm.yaml, Point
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
        #[cfg(feature = "counters")]
        for unit in [crate::counted::TABLE, crate::counted::TABLE + 1] {
            crate::counted::SPANS.reach(cache.reach, id, unit);
        }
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

    /// docs/spec/storage/lsm.yaml, Sealed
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

    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) fn table_bytes(&self) -> usize {
        self.table.bytes()
    }

    /// docs/spec/storage/segments.md, Weight
    pub(crate) fn weight(&self) -> u64 {
        self.work.saturating_add(self.hidden)
    }

    /// docs/spec/storage/lsm.yaml, Point
    fn part(&self, part: usize, admit: Admit) -> Result<Arc<Part>, Error> {
        #[cfg(feature = "counters")]
        crate::counted::SPANS.reach(
            self.cache.reach,
            self.id,
            crate::counted::PARTITION | part as u64,
        );
        let touch = admit != Admit::Pass;
        if let Some(held) = self.cache.part(self.id, part, touch) {
            return Ok(held);
        }
        let pass = admit == Admit::Pass;
        if pass && let Some(held) = self.cache.held_part(self.id, part) {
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
        } else {
            self.cache.keep_part(self.id, part, &decoded);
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
            #[cfg(feature = "counters")]
            crate::counted::SPANS.reach(
                self.cache.reach,
                self.id,
                crate::counted::FILTER | part as u64,
            );
            let touch = admit != Admit::Pass;
            let filter = if let Some(cached) = self.cache.filter(self.id, part, touch) {
                cached
            } else if let Some(held) = (!touch)
                .then(|| self.cache.held_filter(self.id, part))
                .flatten()
            {
                held
            } else {
                let place = self.table.filter(part);
                let bytes = self.unit(Kind::Filter, place, FILTERS + part as u64)?;
                let decoded = Arc::new(Filter::decode(bytes, self.id, part)?);
                if touch {
                    self.cache.write_filter(self.id, part, &decoded);
                } else {
                    self.cache.keep_filter(self.id, part, &decoded);
                }
                decoded
            };
            *kept = Some(filter);
        }
        kept.as_deref().ok_or_else(beyond)
    }

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/segments.md, Weight; docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/segments.md, Hot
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

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn ranges(&self) -> &Ranges {
        &self.table.ranges
    }

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
    fn ahead(
        &self,
        number: usize,
        reach: Reach<'_>,
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<Run, Error> {
        let touch = admit == Admit::Cache;
        if let Some(block) = self.cache.read(self.id, number, touch) {
            #[cfg(feature = "counters")]
            crate::counted::SPANS.reach(self.cache.reach, self.id, number as u64);
            self.cache.hit(self.id, number, admit, &block);
            return Ok(Run::new(number, vec![block]));
        }
        let pass = admit == Admit::Pass;
        if let Some(block) = self.cache.held_block(self.id, number, admit) {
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
                && !self.cache.keeps(self.id, last + 1, admit)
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
        #[cfg(feature = "counters")]
        for at in number..=last {
            crate::counted::SPANS.reach(self.cache.reach, self.id, at as u64);
            if pass {
                crate::counted::SPANS.fetch(self.cache.reach, self.id, at as u64);
            }
        }
        #[cfg(feature = "counters")]
        self.cache.fetched(self.id, number..last + 1);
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
            } else if pass {
                self.cache.keep_block(self.id, at, &block);
            } else {
                #[cfg(feature = "counters")]
                self.cache.holding(self.id, at, 0);
                self.cache.keep_used(self.id, at, &block, false);
            }
            blocks.push(block);
        }
        Ok(Run::new(number, blocks))
    }

    /// docs/spec/storage/lsm.yaml, Point; docs/spec/storage/segments.md, Admission
    fn block(&self, number: usize, (at, size): Site, admit: Admit) -> Result<Arc<Block>, Error> {
        #[cfg(feature = "counters")]
        crate::counted::SPANS.reach(self.cache.reach, self.id, number as u64);
        let touch = admit == Admit::Cache;
        if let Some(block) = self.cache.read(self.id, number, touch) {
            self.cache.hit(self.id, number, admit, &block);
            return Ok(block);
        }
        let pass = admit == Admit::Pass;
        if let Some(block) = self.cache.held_block(self.id, number, admit) {
            return Ok(block);
        }
        let mut bytes = vec![0; size as usize];
        self.file.read(at, &mut bytes)?;
        #[cfg(feature = "counters")]
        if pass {
            crate::counted::SPANS.fetch(self.cache.reach, self.id, number as u64);
        }
        #[cfg(feature = "counters")]
        self.cache.fetched(self.id, number..number + 1);
        Block::unseal(self, number, at, &mut bytes)?;
        let block = Block::decode(&bytes).map(Arc::new)?;
        self.cache.missed();
        if touch {
            self.cache.write(self.id, number, &block, false);
        } else if pass {
            self.cache.keep_block(self.id, number, &block);
        } else {
            #[cfg(feature = "counters")]
            self.cache.holding(self.id, number, 0);
            self.cache.keep_used(self.id, number, &block, false);
        }
        Ok(block)
    }

    /// docs/spec/storage/lsm.yaml, Scanned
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
            place: match (descending, lower) {
                (false, Bound::Included(key) | Bound::Excluded(key)) => Place::Seek(key),
                _ => Place::Next,
            },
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

/// docs/spec/storage/lsm.yaml, Scanned
struct Reader {
    window: usize,
    most: usize,
    buffer: Vec<u8>,
    buffered: std::ops::Range<usize>,
    /// docs/spec/storage/lsm.yaml, Scanned
    places: Vec<Site>,
    /// docs/spec/storage/lsm.yaml, Scanned
    opened: Vec<bool>,
    /// docs/spec/storage/lsm.yaml, Scanned
    part: Option<Arc<Part>>,
    /// docs/spec/storage/lsm.yaml, Scanned
    unpacked: [Option<(usize, Arc<Block>)>; 2],
}

impl Reader {
    /// docs/spec/storage/lsm.yaml, Scanned
    fn new(sources: usize) -> Self {
        Self {
            window: READAHEAD,
            most: (READAHEAD_MAX / sources.max(1)).max(READAHEAD),
            buffer: Vec::new(),
            buffered: 0..0,
            places: Vec::new(),
            opened: Vec::new(),
            part: None,
            unpacked: [None, None],
        }
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn reset(&mut self, sources: usize) {
        self.window = READAHEAD;
        self.most = (READAHEAD_MAX / sources.max(1)).max(READAHEAD);
        self.buffered = 0..0;
        self.places.clear();
        self.opened.clear();
        self.unpacked = [None, None];
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
pub(crate) struct Lane {
    reader: Reader,
    key: Vec<u8>,
    spare: Option<Arc<Keyed>>,
}

impl Lane {
    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn new(sources: usize) -> Self {
        Self {
            reader: Reader::new(sources),
            key: Vec::new(),
            spare: None,
        }
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn reset(&mut self, sources: usize) {
        self.reader.reset(sources);
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn release(&mut self) {
        self.reader.part = None;
        self.reader.buffer = Vec::new();
        self.reader.buffered = 0..0;
        self.reader.unpacked = [None, None];
        if let Some(keyed) = self.spare.as_mut().and_then(Arc::get_mut) {
            keyed.block = None;
        }
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
struct Blocks<'a> {
    segment: &'a Segment,
    /// docs/spec/storage/lsm.yaml, Scanned
    low: usize,
    high: usize,
    descending: bool,
    reader: &'a mut Reader,
    /// docs/spec/storage/lsm.yaml, Scanned
    read: usize,
    /// docs/spec/storage/lsm.yaml, Scanned
    last: usize,
    admit: Admit,
}

impl Blocks<'_> {
    fn fetch(&mut self, number: usize) -> Result<Arc<Block>, Error> {
        #[cfg(feature = "counters")]
        crate::counted::SPANS.reach(self.segment.cache.reach, self.segment.id, number as u64);
        let segment = self.segment;
        let touch = self.admit == Admit::Cache;
        if let Some(block) = segment.cache.read(segment.id, number, touch) {
            segment.cache.hit(segment.id, number, self.admit, &block);
            return Ok(block);
        }
        let pass = self.admit == Admit::Pass;
        if let Some(block) = segment.cache.held_block(segment.id, number, self.admit) {
            return Ok(block);
        }
        if let Some((_, block)) = self
            .reader
            .unpacked
            .iter()
            .flatten()
            .find(|(unpacked, _)| *unpacked == number)
        {
            return Ok(Arc::clone(block));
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
            #[cfg(feature = "counters")]
            if pass {
                for at in reader.buffered.clone() {
                    crate::counted::SPANS.fetch(segment.cache.reach, segment.id, at as u64);
                }
            }
            #[cfg(feature = "counters")]
            segment.cache.fetched(segment.id, reader.buffered.clone());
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
        } else if pass {
            segment.cache.keep_block(segment.id, number, &block);
        } else {
            let long = self.read >= CACHED;
            #[cfg(feature = "counters")]
            segment.cache.holding(segment.id, number, self.read);
            segment.cache.keep_used(segment.id, number, &block, long);
        }
        reader.unpacked.rotate_right(1);
        reader.unpacked[0] = Some((number, Arc::clone(&block)));
        Ok(block)
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn run(&mut self, number: usize) -> Result<usize, Error> {
        let reader = &mut *self.reader;
        let segment = self.segment;
        let part = segment.holding(number, &mut reader.part, self.admit)?;
        let held = |at: usize| segment.cache.keeps(segment.id, at, self.admit);
        let places = &mut reader.places;
        places.clear();
        let mut bytes = part.size(number) as usize;
        places.push((part.at(number), part.size(number)));
        let mut at = number;
        if self.descending {
            let low = self.low.max(part.number);
            while at > low && bytes + part.size(at - 1) as usize <= reader.window && !held(at - 1) {
                at -= 1;
                bytes += part.size(at) as usize;
                places.push((part.at(at), part.size(at)));
            }
            places.reverse();
            Ok(at)
        } else {
            let high = self.high.min(part.last());
            while at < high && bytes + part.size(at + 1) as usize <= reader.window && !held(at + 1)
            {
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
