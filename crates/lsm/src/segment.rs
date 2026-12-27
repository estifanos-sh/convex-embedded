//! docs/spec/storage/lsm.yaml, Format; docs/spec/storage/cipher.md, Units, Nonce; docs/spec/storage/segments.md, Partitions

use std::cmp::Ordering;
use std::convert::Infallible;
use std::ops::{Bound, ControlFlow, Range};
use std::rc::Rc;
use std::sync::Arc;

use crate::block::{self, RESTART, bisect, common};
use crate::cache::Cache;
use crate::cipher::{Cipher, Data, Kind, NONCE, TAG};
use crate::engine::Admit;
use crate::filter::{self, Filter};
use crate::frame::{Item, Source, length};
use crate::index::{Closed, Ended, PART, Part, Placed, Table};
use crate::probe::Probe;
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
type Site = (u64, u32);

pub(crate) struct Segment {
    pub(crate) id: u64,
    file: Arc<dyn File>,
    cipher: Arc<Cipher>,
    /// docs/spec/storage/lsm.yaml, Sealed; docs/spec/storage/cipher.md, Nonce
    salt: [u8; NONCE],
    table: Table,
    cache: Rc<Cache>,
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
    open: block::Open,
    filtered: fn(&[u8]) -> bool,
    work: u64,
    values: u64,
    hidden: u64,
    /// docs/spec/storage/lsm.yaml, Built
    buffered: usize,
    unsynced: u64,
    /// docs/spec/storage/lsm.yaml, Built
    last_block: Vec<u8>,
    /// The number of a block closed since [`Builder::closed`] last answered one.
    fresh: Option<usize>,
    /// docs/spec/storage/lsm.yaml, Built
    packed: Vec<u8>,
    packer: block::Packer,
    cipher: Arc<Cipher>,
    /// docs/spec/storage/lsm.yaml, Built
    salt: [u8; NONCE],
    /// docs/spec/storage/segments.md, Admission
    cache: Rc<Cache>,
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
        (cipher, cache): (&Arc<Cipher>, &Rc<Cache>),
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
        let packer = packer.unwrap_or_else(|| {
            Probe::cold();
            block::Packer::default()
        });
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
            open: block::Open {
                bytes: Vec::with_capacity(writes.min(BLOCK + 1024)),
                ..block::Open::default()
            },
            filtered,
            work: 0,
            values: 0,
            hidden: 0,
            buffered: 0,
            unsynced: 0,
            last_block: Vec::new(),
            fresh: None,
            packed: Vec::with_capacity(writes.min(BLOCK + 1024)),
            packer,
            salt: cipher.salt(),
            cipher: Arc::clone(cipher),
            cache: Rc::clone(cache),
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
        let number = self.fresh.take()?;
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
        if self.open.bytes.len() + entry > BLOCK {
            self.close_block()?;
        }
        let block = &mut self.open.bytes;
        block.reserve(entry + 4 * (self.open.restarts.len() + 2));
        self.hashes.extend(filter::probe(key, self.filtered));
        self.work += (key.len() + value.map_or_default(<[u8]>::len) + 9) as u64;
        self.values += u64::from(value.is_some());
        self.open.push(key, value);
        if self.open.bytes.len() >= BLOCK {
            self.close_block()?;
        }
        Ok(())
    }

    fn close_block(&mut self) -> Result<(), Error> {
        if self.open.bytes.is_empty() {
            return Ok(());
        }
        self.open
            .close(&mut |block| std::mem::swap(block, &mut self.last_block));
        self.packer.pack(&self.last_block, &mut self.packed)?;
        let size = self.packed.len() + HEADER + TAG;
        self.fit(size)?;
        let packed = &self.packed;
        let at = self.at + self.out.len() as u64;
        let nonce = Cipher::at(self.salt, self.count as u64);
        let first = View::new(&self.last_block).restart_key(0)?;
        self.blocks.push(
            first,
            Ended {
                end: at + size as u64,
                work: self.work,
            },
        );
        self.closed_first.clear();
        self.closed_first.extend_from_slice(first);
        self.closed_last.clear();
        self.closed_last.extend_from_slice(&self.open.last);
        let mut head = [0u8; 8];
        head[..4].copy_from_slice(&length(packed.len()).to_le_bytes());
        head[4..].copy_from_slice(&length(self.last_block.len()).to_le_bytes());
        Probe::seal(&nonce);
        Self::room(&mut self.out, size);
        self.out.extend_from_slice(&head);
        let start = self.out.len();
        self.out.extend_from_slice(packed);
        let data = Block::data(&self.cipher, self.id, at, head);
        let tag = self.cipher.seal(&data, &nonce, &mut self.out[start..]);
        self.out.extend_from_slice(&tag);
        self.fresh = Some(self.count);
        self.count += 1;
        self.buffered += packed.len();
        if Part::encoded(&self.blocks) + Filter::bytes(self.hashes.len()) >= PART {
            self.close_part()?;
        }
        if self.out.len() >= WRITE {
            self.unbuffer()?;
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
        let (at, size) = self.seal_unit(Kind::Part, PARTS + part as u64)?;
        self.unit.clear();
        Filter::build(&self.hashes, &mut self.bits, &mut self.unit);
        let decoded = Filter::decode(self.unit.clone(), self.id, part)?;
        self.cache.write_filter(self.id, part, &Arc::new(decoded));
        let (filtered, filter) = self.seal_unit(Kind::Filter, FILTERS + part as u64)?;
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
        if self.out.len() + size > self.out.capacity() {
            self.spill()?;
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Built
    fn hold(out: &mut Vec<u8>, bytes: usize) {
        out.reserve(bytes.saturating_sub(out.len()));
    }

    /// docs/spec/storage/lsm.yaml, Built
    fn room(out: &mut Vec<u8>, bytes: usize) {
        if out.capacity() - out.len() < bytes {
            Self::hold(out, (WRITE + BLOCK + HEADER + TAG).max(out.len() + bytes));
        }
    }

    /// Seals `unit` into the write, answering where it lies and its sealed size.
    fn seal_unit(&mut self, kind: Kind, position: u64) -> Result<(u64, usize), Error> {
        self.fit(self.unit.len() + TAG)?;
        let at = self.at + self.out.len() as u64;
        let nonce = Cipher::at(self.salt, position);
        Probe::seal(&nonce);
        let data = Segment::unit_data(kind, &self.cipher, self.id, at);
        let tag = self.cipher.seal(&data, &nonce, &mut self.unit);
        Self::room(&mut self.out, self.unit.len() + TAG);
        self.out.extend_from_slice(&self.unit);
        self.out.extend_from_slice(&tag);
        Ok((at, self.unit.len() + TAG))
    }

    /// docs/spec/storage/lifecycle.yaml, Asked
    pub(crate) fn spill(&mut self) -> Result<(), Error> {
        self.lay(usize::MAX).map(drop)
    }

    /// docs/spec/storage/lsm.yaml, Built; docs/spec/storage/maintenance.md, Bounded
    pub(crate) fn unbuffer(&mut self) -> Result<bool, Error> {
        self.lay(WRITE)
    }

    /// Writes at most `most` bytes of what the write holds, answering whether it held any.
    fn lay(&mut self, most: usize) -> Result<bool, Error> {
        let take = self.out.len().min(most);
        if take == 0 {
            return Ok(false);
        }
        self.file.write(self.at, &self.out[..take])?;
        self.at += take as u64;
        self.out.drain(..take);
        self.flushed()?;
        Ok(true)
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
        let part = if !self.blocks.is_empty() || !self.open.bytes.is_empty() {
            Part::encoded(&self.blocks) + Filter::bytes(self.hashes.len())
        } else {
            0
        };
        (self.out.len()
            + self.open.bytes.len()
            + part
            + Table::encoded(&self.parts, 0, self.open.last.len())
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
        self.spill()?;
        let deleted: usize = ranges
            .iter()
            .map(|(lower, upper)| 8 + lower.len() + upper.len())
            .sum();
        let mut table =
            Vec::with_capacity(Table::encoded(&self.parts, deleted, self.open.last.len()));
        Table::encode(
            &self.parts,
            (self.count, &self.open.last),
            ranges,
            [self.work, self.values, self.hidden, self.id],
            &mut table,
        );
        let mut sealed = Vec::with_capacity(table.len() + FOOTER);
        sealed.extend_from_slice(&table);
        let nonce = Cipher::at(self.salt, TABLE);
        Probe::seal(&nonce);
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
        Probe::written(scratch.out.capacity());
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
    pub(crate) value: Option<Range<usize>>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn malformed(detail: &str) -> Error {
    Error::corrupt("segment block", detail.to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn past_read() -> Error {
    Error::corrupt("segment", "a block past its read")
}

/// An entry's shared prefix length, key suffix and value.
type Parsed<'a> = (usize, &'a [u8], Option<&'a [u8]>);

/// docs/spec/storage/lsm.yaml, Format
#[inline]
fn parse<'a>(cursor: &mut value::Lax<'a>) -> Result<Parsed<'a>, Error> {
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
    parsed.ok_or_else(|| malformed("entry overruns the block"))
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
        Probe::unpacked(packed, size);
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
        let restarts = bytes[end..end + count * 4].as_chunks::<4>().0;
        let at = |word: &[u8; 4]| u32::from_le_bytes(*word) as usize;
        if restarts.first().is_some_and(|first| at(first) != 0)
            || !restarts.is_sorted_by(|before, after| at(before) < at(after))
            || restarts.last().is_some_and(|last| at(last) >= end)
        {
            return Err(malformed("restarts out of order"));
        }
        if count == 0 && end > 0 {
            return Err(malformed("entries without a restart"));
        }
        Ok(Self {
            end,
            restarts: count,
            bytes,
        })
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) const fn view(&self) -> View<'_> {
        View {
            bytes: self.bytes.as_slice(),
            end: self.end,
            restarts: self.restarts,
        }
    }

    /// docs/spec/storage/lsm.yaml, Clock
    pub(crate) fn size(&self) -> usize {
        std::mem::size_of::<Self>() + self.bytes.capacity()
    }

    /// The work of the entries from `lower` to before `upper` (docs/spec/storage/segments.md, Weight).
    fn within(&self, lower: &[u8], upper: &[u8]) -> Result<u64, Error> {
        let view = self.view();
        let at = view.run(lower)?.map_or_default(|run| view.restart(run));
        let mut bytes = 0;
        view.scan(
            at..self.end,
            &mut Vec::new(),
            (Bound::Included(lower), Bound::Excluded(upper)),
            None,
            |key, value| {
                bytes += (key.len() + value.map_or_default(|value| value.len()) + 9) as u64;
                ControlFlow::Continue(())
            },
        )?;
        Ok(bytes)
    }
}

/// Where [`View::scan`] left off.
struct Scanned {
    at: usize,
    parsed: usize,
    /// Whether a key lay below the lower bound.
    short: bool,
    halt: Halt,
}

enum Halt {
    /// The entries it was given ran out.
    Drained,
    /// A key reached the stop; its entry is left to parse.
    Stopped,
    /// A key passed the upper bound.
    Past,
    /// The taker broke.
    Broke,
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
        let (shared, suffix, value) = parse(&mut cursor)?;
        let end = at + cursor.at();
        let value = value.map(|value| end - value.len()..end);
        let entry = Entry {
            shared,
            suffix,
            value,
        };
        Ok((entry, end))
    }

    /// docs/spec/storage/lsm.yaml, Format
    pub(crate) fn restart_key(self, number: usize) -> Result<&'a [u8], Error> {
        let (entry, _) = self.entry(self.restart(number))?;
        if entry.shared != 0 {
            return Err(malformed("a restart shares a prefix"));
        }
        Ok(entry.suffix)
    }

    /// Parses the entries of `run`, each key rebuilt in `key`, which holds the key before the
    /// first of them, and gives `take` those within the bounds until a key reaches `stop`
    /// (docs/spec/storage/lsm.yaml, Scanned).
    fn scan(
        self,
        run: Range<usize>,
        key: &mut Vec<u8>,
        (lower, upper): (Bound<&[u8]>, Bound<&[u8]>),
        stop: Option<&[u8]>,
        mut take: impl FnMut(&[u8], Option<Range<usize>>) -> ControlFlow<()>,
    ) -> Result<Scanned, Error> {
        let mut scanned = Scanned {
            at: run.start,
            parsed: 0,
            short: false,
            halt: Halt::Drained,
        };
        while scanned.at < run.end {
            let (entry, next) = self.entry(scanned.at)?;
            rebuild(key, &entry)?;
            // Parsing this entry again over its own key rebuilds the same key.
            if stop.is_some_and(|stop| key.as_slice() >= stop) {
                scanned.halt = Halt::Stopped;
                break;
            }
            scanned.parsed += 1;
            scanned.at = next;
            if past(key, upper) {
                scanned.halt = Halt::Past;
                break;
            }
            if short(key, lower) {
                scanned.short = true;
                continue;
            }
            if take(key, entry.value).is_break() {
                scanned.halt = Halt::Broke;
                break;
            }
        }
        Ok(scanned)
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
            let (shared, suffix, value) = parse(&mut cursor)?;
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
        let runs = bisect(self.restarts, |middle| {
            Ok::<_, Error>(self.restart_key(middle)? <= bound)
        })?;
        Ok(runs.checked_sub(1))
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
        Some(&self.block.as_deref()?.view().entries()[start..start + size as usize])
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn reset(&mut self, block: &Arc<Block>) {
        self.keys.clear();
        self.slots.clear();
        self.slots.reserve(RESTART);
        self.block = Some(Arc::clone(block));
    }

    fn push(&mut self, key: &[u8], value: Option<Range<usize>>) {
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
    /// Its blocks are not yet bounded by the scan's keys.
    Unread(Option<&'a [u8]>),
    /// No block is held: the next is entered at this key.
    Between(Option<&'a [u8]>),
    /// The held block's entries from this one on, ascending.
    Ahead(Arc<Block>, usize),
    /// The held block's restart runs from this one down, descending.
    Below(Arc<Block>, usize),
    Over,
    /// docs/spec/storage/reads.md
    Failed(Error),
}

/// docs/spec/storage/lsm.yaml, Scanned
pub(crate) struct Entries<'a> {
    blocks: Blocks<'a>,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    place: Place<'a>,
    key: &'a mut Vec<u8>,
    current: Option<Arc<Keyed>>,
    spare: &'a mut Option<Arc<Keyed>>,
    /// The entries of `current` not yet taken.
    unread: Range<usize>,
    take: usize,
}

/// The next of `unread` from the end a walk takes.
fn step(unread: &mut Range<usize>, descending: bool) -> Option<usize> {
    if descending {
        unread.next_back()
    } else {
        unread.next()
    }
}

impl<'a> Entries<'a> {
    fn failed(&mut self) -> Result<(), Error> {
        if let Place::Failed(_) = self.place
            && let Place::Failed(error) = std::mem::replace(&mut self.place, Place::Over)
        {
            return Err(error);
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn bound(&mut self) -> Result<(), Error> {
        let Place::Unread(seek) = self.place else {
            return Ok(());
        };
        let blocks = &mut self.blocks;
        let floor = blocks.left.start;
        // The far bound first, so the partition of the near one is left held.
        let (low, end) = if blocks.descending {
            let low = blocks.first_at(self.lower, floor)?;
            (low, blocks.end_at(self.upper)?)
        } else {
            let end = blocks.end_at(self.upper)?;
            (blocks.first_at(self.lower, floor)?, end)
        };
        blocks.left = low..end;
        blocks.last = low;
        self.place = Place::Between(seek);
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn enter(&mut self, block: Arc<Block>, seek: Option<&[u8]>) -> Result<(), Error> {
        self.key.clear();
        let view = block.view();
        self.place = if self.blocks.descending {
            let run = match self.upper {
                Bound::Included(bound) | Bound::Excluded(bound) => view.run(bound)?,
                Bound::Unbounded => view.restarts().checked_sub(1),
            };
            match run {
                Some(run) => Place::Below(block, run),
                None => Place::Between(None),
            }
        } else {
            let run = match seek {
                Some(bound) => view.run(bound)?,
                None => None,
            };
            let at = run.map_or_default(|run| view.restart(run));
            Place::Ahead(block, at)
        };
        Ok(())
    }

    /// Whether a block is held, entering the next where none is (docs/spec/storage/lsm.yaml,
    /// Scanned).
    fn ready(&mut self) -> Result<bool, Error> {
        self.bound()?;
        while let Place::Between(seek) = self.place {
            match self.blocks.next() {
                Some(block) => self.enter(block?, seek)?,
                None => self.place = Place::Over,
            }
        }
        Ok(matches!(self.place, Place::Ahead(..) | Place::Below(..)))
    }

    fn passed(&mut self, block: Arc<Block>, scanned: &Scanned) {
        self.blocks.segment.cache.decoded(scanned.parsed);
        self.place = match scanned.halt {
            Halt::Past => Place::Over,
            _ if scanned.at < block.end => Place::Ahead(block, scanned.at),
            Halt::Drained | Halt::Stopped | Halt::Broke => Place::Between(None),
        };
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn fill(&mut self, keyed: &mut Keyed) -> Result<(), Error> {
        let bounds = (self.lower, self.upper);
        match std::mem::replace(&mut self.place, Place::Between(None)) {
            Place::Ahead(block, at) => {
                let take = self.take;
                keyed.reset(&block);
                let run = at..block.end;
                let scanned = block
                    .view()
                    .scan(run, self.key, bounds, None, |key, value| {
                        keyed.push(key, value);
                        if keyed.len() < take {
                            ControlFlow::Continue(())
                        } else {
                            ControlFlow::Break(())
                        }
                    })?;
                self.passed(block, &scanned);
                self.take = (take * 2).min(RESTART);
            }
            Place::Below(block, run) => {
                let view = block.view();
                keyed.reset(&block);
                self.key.clear();
                let entries = view.restart(run)..view.run_end(run);
                let scanned = view.scan(entries, self.key, bounds, None, |key, value| {
                    keyed.push(key, value);
                    ControlFlow::Continue(())
                })?;
                self.blocks.segment.cache.decoded(scanned.parsed);
                self.place = match (scanned.short, run.checked_sub(1)) {
                    (true, _) => Place::Over,
                    (false, Some(run)) => Place::Below(block, run),
                    (false, None) => Place::Between(None),
                };
            }
            place => self.place = place,
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn serve(
        &mut self,
        stop: Option<&[u8]>,
        visit: &mut Taken<'_>,
    ) -> Result<bool, Error> {
        self.failed()?;
        while let Some(current) = &self.current
            && let Some(at) = self.unread.clone().next()
        {
            if stop.is_some_and(|stop| current.key(at) >= stop) {
                return Ok(false);
            }
            self.unread.start += 1;
            if visit(current.key(at), current.value(at)).is_break() {
                return Ok(true);
            }
        }
        while self.ready()? {
            let (block, at) = match std::mem::replace(&mut self.place, Place::Between(None)) {
                Place::Ahead(block, at) => (block, at),
                place => {
                    self.place = place;
                    break;
                }
            };
            let entries = block.view().entries();
            let scanned = block.view().scan(
                at..block.end,
                self.key,
                (self.lower, self.upper),
                stop,
                |key, value| visit(key, value.map(|range| &entries[range])),
            )?;
            self.passed(block, &scanned);
            match scanned.halt {
                Halt::Broke => return Ok(true),
                Halt::Stopped => break,
                Halt::Drained | Halt::Past => {}
            }
        }
        Ok(false)
    }

    /// Passes the entries of the current run short of `key`, answering whether it holds one the
    /// scan has yet to take (docs/spec/storage/lsm.yaml, Scanned).
    fn within(&mut self, key: &[u8]) -> bool {
        let Some(current) = &self.current else {
            return false;
        };
        let unread = self.unread.clone();
        let Ok(below) = bisect(unread.len(), |middle| {
            Ok::<_, Infallible>(current.key(unread.start + middle) < key)
        });
        let split = unread.start + below;
        let kept = if self.blocks.descending {
            unread.start..split
        } else {
            split..unread.end
        };
        let reached = !kept.is_empty();
        if reached {
            self.unread = kept;
        }
        reached
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn reuse(&mut self) -> Arc<Keyed> {
        let spare = match self.current.take() {
            Some(held) if Arc::strong_count(&held) == 1 => return held,
            Some(held) => self.spare.replace(held),
            None => self.spare.take(),
        };
        spare
            .filter(|spare| Arc::strong_count(spare) == 1)
            .unwrap_or_default()
    }

    /// docs/spec/storage/segments.md, Partitions
    pub(crate) fn floor(&self) -> &'a [u8] {
        let segment: &'a Segment = self.blocks.segment;
        let table = &segment.table;
        match (self.blocks.descending, self.lower, self.upper) {
            (true, _, Bound::Included(key) | Bound::Excluded(key)) => key.min(table.last()),
            (true, _, Bound::Unbounded) => table.last(),
            (false, Bound::Included(key) | Bound::Excluded(key), _) => key.max(table.first()),
            (false, Bound::Unbounded, _) => table.first(),
        }
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn seek(&mut self, key: &'a [u8]) {
        if matches!(self.place, Place::Over | Place::Failed(_)) || self.within(key) {
            return;
        }
        if let Err(error) = self.narrow(key) {
            self.place = Place::Failed(error);
        }
    }

    fn narrow(&mut self, key: &'a [u8]) -> Result<(), Error> {
        self.bound()?;
        let blocks = &mut self.blocks;
        // A block still held is fetched again, `key` perhaps in it.
        let resumed = match self.place {
            Place::Ahead(..) | Place::Below(..) => blocks.last..blocks.last + 1,
            Place::Unread(_) | Place::Between(_) | Place::Over | Place::Failed(_) => {
                blocks.left.clone()
            }
        };
        if blocks.descending {
            if past(key, self.upper) {
                return Ok(());
            }
            self.upper = Bound::Excluded(key);
            let part = &mut blocks.reader.part;
            let end = blocks.segment.bound(key, false, part, blocks.admit)?;
            blocks.left.end = end.min(resumed.end);
            self.place = Place::Between(None);
        } else {
            if short(key, self.lower) {
                return Ok(());
            }
            self.lower = Bound::Included(key);
            blocks.left.start = blocks.first_at(self.lower, resumed.start)?;
            self.place = Place::Between(Some(key));
        }
        self.unread = 0..0;
        self.take = 1;
        Ok(())
    }

    fn advance(&mut self) -> Result<Option<Item<'a>>, Error> {
        self.failed()?;
        loop {
            if let Some(current) = &self.current
                && let Some(at) = step(&mut self.unread, self.blocks.descending)
            {
                return Ok(Some(Item::Block(Arc::clone(current), at)));
            }
            if !self.ready()? {
                return Ok(None);
            }
            let mut run = self.reuse();
            if let Some(keyed) = Arc::get_mut(&mut run) {
                self.fill(keyed)?;
            }
            self.unread = 0..run.len();
            self.current = Some(run);
        }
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

impl<'a> Iterator for Entries<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.advance()
            .inspect_err(|_| self.place = Place::Over)
            .transpose()
    }
}

/// The blocks a batch's lookups read ahead, the first left the one its last key was in
/// (docs/spec/storage/lsm.yaml, Point).
struct Run {
    first: usize,
    blocks: std::vec::IntoIter<Arc<Block>>,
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

/// A partition or its filter, each cached, held or read alike
/// (docs/spec/storage/segments.md, Admission).
trait Paged: Sized {
    const REACH: fn(&Probe, u64, usize);
    const CACHED: fn(&Cache, u64, usize, bool) -> Option<Arc<Self>>;
    const HELD: fn(&Cache, u64, usize) -> Option<Arc<Self>>;
    const WRITE: fn(&Cache, u64, usize, &Arc<Self>);
    const KEEP: fn(&Cache, u64, usize, &Arc<Self>);

    /// Whether this is `segment`'s unit of partition `part`.
    fn of(&self, segment: &Segment, part: usize) -> bool;

    fn load(segment: &Segment, part: usize) -> Result<Self, Error>;
}

impl Paged for Part {
    const REACH: fn(&Probe, u64, usize) = Probe::reach_part;
    const CACHED: fn(&Cache, u64, usize, bool) -> Option<Arc<Self>> = Cache::part;
    const HELD: fn(&Cache, u64, usize) -> Option<Arc<Self>> = Cache::held_part;
    const WRITE: fn(&Cache, u64, usize, &Arc<Self>) = Cache::write_part;
    const KEEP: fn(&Cache, u64, usize, &Arc<Self>) = Cache::keep_part;

    fn of(&self, segment: &Segment, part: usize) -> bool {
        self.segment == segment.id && self.number == segment.table.number(part)
    }

    fn load(segment: &Segment, part: usize) -> Result<Self, Error> {
        let table = &segment.table;
        let bytes = segment.unit(Kind::Part, table.place(part), PARTS + part as u64)?;
        let decoded = Self::decode(bytes, segment.id)?;
        if decoded.number != table.number(part) || decoded.last() + 1 != table.number(part + 1) {
            return Err(Error::corrupt(
                "segment",
                "a partition that does not index its blocks",
            ));
        }
        Ok(decoded)
    }
}

impl Paged for Filter {
    const REACH: fn(&Probe, u64, usize) = Probe::reach_filter;
    const CACHED: fn(&Cache, u64, usize, bool) -> Option<Arc<Self>> = Cache::filter;
    const HELD: fn(&Cache, u64, usize) -> Option<Arc<Self>> = Cache::held_filter;
    const WRITE: fn(&Cache, u64, usize, &Arc<Self>) = Cache::write_filter;
    const KEEP: fn(&Cache, u64, usize, &Arc<Self>) = Cache::keep_filter;

    fn of(&self, segment: &Segment, part: usize) -> bool {
        self.segment == segment.id && self.part == part
    }

    fn load(segment: &Segment, part: usize) -> Result<Self, Error> {
        let place = segment.table.filter(part);
        let bytes = segment.unit(Kind::Filter, place, FILTERS + part as u64)?;
        Self::decode(bytes, segment.id, part)
    }
}

/// How many of `next`, taken in order, one read starting at block `from` takes: up to the one
/// that would carry it past `most` bytes or that is `held`.
fn reaching(
    part: &Part,
    from: usize,
    next: impl Iterator<Item = usize>,
    most: usize,
    held: impl Fn(usize) -> bool,
) -> usize {
    let mut bytes = part.size(from) as usize;
    next.take_while(|&at| {
        bytes += part.size(at) as usize;
        bytes <= most && !held(at)
    })
    .count()
}

impl Segment {
    pub(crate) fn name(base: &str, id: u64) -> String {
        format!("{base}.segment.{id}")
    }

    pub(crate) fn open(
        io: &dyn Io,
        base: &str,
        id: u64,
        cache: &Rc<Cache>,
        cipher: &Arc<Cipher>,
    ) -> Result<Self, Error> {
        let name = Self::name(base, id);
        if !io.has(&name)? {
            return Err(Error::corrupt("segment", format!("{name} is missing")));
        }
        let file = io.open(&name)?;
        let corrupt = |detail: &str| Error::corrupt("segment", format!("{name}: {detail}"));
        let footer_at = file
            .size()?
            .checked_sub(FOOTER as u64)
            .ok_or_else(|| corrupt("shorter than its footer"))?;
        let mut footer = [0u8; FOOTER];
        file.read(footer_at, &mut footer)?;
        let (table_at, length, salt, tag) =
            footer_fields(&footer).ok_or_else(|| corrupt("no footer"))?;
        let mut table = vec![0; usize::try_from(length).map_err(|_| corrupt("table size"))?];
        file.read(table_at, &mut table)?;
        cache.probe.reach_table(id);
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
            cache: Rc::clone(cache),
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
    fn paged<U: Paged>(&self, part: usize, admit: Admit) -> Result<Arc<U>, Error> {
        (U::REACH)(&self.cache.probe, self.id, part);
        let pass = admit == Admit::Pass;
        if let Some(unit) = (U::CACHED)(&self.cache, self.id, part, !pass) {
            return Ok(unit);
        }
        if pass && let Some(unit) = (U::HELD)(&self.cache, self.id, part) {
            return Ok(unit);
        }
        let unit = Arc::new(U::load(self, part)?);
        let admitted = if pass { U::KEEP } else { U::WRITE };
        admitted(&self.cache, self.id, part, &unit);
        Ok(unit)
    }

    /// The unit of partition `part`, the one `slot` kept or else read into it.
    fn kept<'h, U: Paged>(
        &self,
        part: usize,
        slot: &'h mut Option<Arc<U>>,
        admit: Admit,
    ) -> Result<&'h U, Error> {
        let unit = match slot.take().filter(|unit| unit.of(self, part)) {
            Some(unit) => unit,
            None => self.paged(part, admit)?,
        };
        Ok(slot.insert(unit))
    }

    /// docs/spec/storage/lsm.yaml, Point
    fn holding<'h>(
        &self,
        number: usize,
        held: &'h mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<&'h Part, Error> {
        let part = match held
            .take()
            .filter(|kept| kept.segment == self.id && kept.has(number))
        {
            Some(kept) => kept,
            None if number < self.table.blocks => self.paged(self.table.holding(number), admit)?,
            None => return Err(beyond()),
        };
        Some(&**held.insert(part))
            .filter(|part| part.has(number))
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
            .kept(part, held, admit)?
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
            Some(part) => Ok(self.kept(part, held, admit)?.bound(key, inclusive)),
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
        if let Some(hash) = hash
            && !self.kept(part, kept, admit)?.may_hold(hash)
        {
            return Ok(None);
        }
        let part = self.kept(part, held, admit)?;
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
        match &near.block {
            Some((number, _)) if self.covers(*number, key, &mut near.part, Admit::Pass)? => {}
            _ => {
                let found =
                    self.find(key, hash, (&mut near.part, &mut near.filter), Admit::Pass)?;
                let Some((number, place)) = found else {
                    return Ok(None);
                };
                near.block = Some((number, self.block(number, place, Admit::Pass)?));
            }
        }
        let Some((_, block)) = &near.block else {
            return Ok(None);
        };
        let mut work = None;
        block.view().find(key, &mut |value| {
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
        (low..=high)
            .filter_map(|part| self.cache.part(self.id, part, false))
            .flat_map(|part| {
                let block = |key| part.bound(key, true).saturating_sub(1);
                block(first).max(part.number)..=block(last).min(part.last())
            })
            .take(HOT + 1)
            .any(|number| {
                self.cache
                    .hot(self.id, number)
                    .is_some_and(|held| take((self.id, number), held))
            })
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
        self.block(number, place, admit)?.view().find(key, visit)
    }

    /// Drops the blocks of `run` that `key` is past, answering whether the next covers it
    /// (docs/spec/storage/lsm.yaml, Point).
    fn reach(
        &self,
        run: &mut Run,
        key: &[u8],
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<bool, Error> {
        while !run.blocks.as_slice().is_empty() {
            if self.covers(run.first, key, held, admit)? {
                return Ok(true);
            }
            if self.order(run.first, key, held, admit)? == Ordering::Greater {
                break;
            }
            run.blocks.next();
            run.first += 1;
        }
        Ok(false)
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
        let reached = match &mut near.run {
            Some(run) => self.reach(run, key, &mut near.part, admit)?,
            None => false,
        };
        if !reached {
            let found = self.find(key, hash, (&mut near.part, &mut near.filter), admit)?;
            let Some((number, _)) = found else {
                return Ok(false);
            };
            *seeks += 1;
            near.run = Some(self.ahead(number, reach, &mut near.part, admit)?);
        }
        match near
            .run
            .as_ref()
            .and_then(|run| run.blocks.as_slice().first())
        {
            Some(block) => block.view().find(key, visit),
            None => Ok(false),
        }
    }

    /// The run a batch reads from block `number`, which covers its key
    /// (docs/spec/storage/lsm.yaml, Point).
    fn ahead(
        &self,
        number: usize,
        reach: Reach<'_>,
        held: &mut Option<Arc<Part>>,
        admit: Admit,
    ) -> Result<Run, Error> {
        if let Some(block) = self.cached(number, admit) {
            self.cache.probe.reach(self.id, number);
            return Ok(Run {
                first: number,
                blocks: vec![block].into_iter(),
            });
        }
        let part = self.holding(number, held, admit)?;
        let end = part
            .bound(reach.last, true)
            .saturating_sub(1)
            .max(number)
            .min(part.last());
        let mut last = number;
        if end - number < reach.remaining {
            last += reaching(part, number, number + 1..=end, READAHEAD_MAX, |at| {
                self.cache.peek(self.id, at) || self.cache.keeps(self.id, at, admit)
            });
        }
        let blocks = number..last + 1;
        let start = part.at(number);
        let mut buffer = Vec::new();
        self.load(blocks.clone(), start..part.at(last + 1), &mut buffer, admit)?;
        let mut unpacked = Vec::with_capacity(blocks.len());
        for at in blocks {
            self.cache.probe.reach(self.id, at);
            let from = usize::try_from(part.at(at) - start).unwrap_or(0);
            let bytes = buffer
                .get_mut(from..from + part.size(at) as usize)
                .ok_or_else(past_read)?;
            Block::unseal(self, at, part.at(at), bytes)?;
            unpacked.push(self.admit(at, bytes, admit, 0)?);
        }
        Ok(Run {
            first: number,
            blocks: unpacked.into_iter(),
        })
    }

    /// docs/spec/storage/lsm.yaml, Point; docs/spec/storage/segments.md, Admission
    fn block(&self, number: usize, (at, size): Site, admit: Admit) -> Result<Arc<Block>, Error> {
        self.cache.probe.reach(self.id, number);
        if let Some(block) = self.cached(number, admit) {
            return Ok(block);
        }
        let mut bytes = Vec::new();
        let span = at..at + u64::from(size);
        self.load(number..number + 1, span, &mut bytes, admit)?;
        Block::unseal(self, number, at, &mut bytes)?;
        self.admit(number, &bytes, admit, 0)
    }

    /// Reads `span`, which holds `blocks`, into `buffer`.
    fn load(
        &self,
        blocks: Range<usize>,
        span: Range<u64>,
        buffer: &mut Vec<u8>,
        admit: Admit,
    ) -> Result<(), Error> {
        buffer.resize(usize::try_from(span.end - span.start).unwrap_or(0), 0);
        self.file.read(span.start, buffer)?;
        self.cache.fetched(self.id, blocks, admit == Admit::Pass);
        Ok(())
    }

    /// docs/spec/storage/segments.md, Admission
    ///
    /// The block as the cache or the admission's units hold it.
    fn cached(&self, number: usize, admit: Admit) -> Option<Arc<Block>> {
        if let Some(block) = self.cache.read(self.id, number, admit == Admit::Cache) {
            self.cache.hit(self.id, number, admit, &block);
            return Some(block);
        }
        self.cache.held_block(self.id, number, admit)
    }

    /// docs/spec/storage/segments.md, Admission
    ///
    /// Unpacks a block read from the file and gives it to what `admit` keeps, `scanned` blocks
    /// into its scan.
    fn admit(
        &self,
        number: usize,
        bytes: &[u8],
        admit: Admit,
        scanned: usize,
    ) -> Result<Arc<Block>, Error> {
        let block = Block::decode(bytes).map(Arc::new)?;
        self.cache.missed();
        let long = scanned >= CACHED;
        match admit {
            Admit::Cache => self.cache.write(self.id, number, &block, long),
            Admit::Pass => self.cache.keep_block(self.id, number, &block),
            Admit::Index => {
                self.cache.holding(self.id, number, scanned);
                self.cache.keep_used(self.id, number, &block, long);
            }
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
        let low = table.number(first);
        let Lane { reader, key, spare } = lane;
        let seek = match (descending, lower) {
            (false, Bound::Included(key) | Bound::Excluded(key)) => Some(key),
            _ => None,
        };
        Source::Segment(Entries {
            blocks: Blocks {
                segment: self,
                left: low..table.number(last + 1),
                descending,
                reader,
                read: 0,
                last: low,
                admit,
            },
            lower,
            upper,
            place: Place::Unread(seek),
            key,
            current: None,
            spare,
            unread: 0..0,
            take: 1,
        })
    }
}

/// A block of a reader's buffer.
struct Buffered {
    at: u64,
    size: u32,
    /// Its bytes are not yet opened in place.
    sealed: bool,
}

/// docs/spec/storage/lsm.yaml, Scanned
#[derive(Default)]
struct Reader {
    window: usize,
    most: usize,
    buffer: Vec<u8>,
    /// The number of the first of `buffered`.
    first: usize,
    /// docs/spec/storage/lsm.yaml, Scanned
    buffered: Vec<Buffered>,
    /// docs/spec/storage/lsm.yaml, Scanned
    part: Option<Arc<Part>>,
    /// docs/spec/storage/lsm.yaml, Scanned
    unpacked: [Option<(usize, Arc<Block>)>; 2],
}

impl Reader {
    /// docs/spec/storage/lsm.yaml, Scanned
    fn reset(&mut self, sources: usize) {
        self.window = READAHEAD;
        self.most = (READAHEAD_MAX / sources.max(1)).max(READAHEAD);
        self.buffered.clear();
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
        let mut lane = Self {
            reader: Reader::default(),
            key: Vec::new(),
            spare: None,
        };
        lane.reset(sources);
        lane
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn reset(&mut self, sources: usize) {
        self.reader.reset(sources);
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn release(&mut self) {
        self.reader.part = None;
        self.reader.buffer = Vec::new();
        self.reader.buffered.clear();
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
    left: Range<usize>,
    descending: bool,
    reader: &'a mut Reader,
    /// docs/spec/storage/lsm.yaml, Scanned
    read: usize,
    /// docs/spec/storage/lsm.yaml, Scanned
    last: usize,
    admit: Admit,
}

impl Blocks<'_> {
    /// The first block a scan bounded below by `lower` reads, none before `floor`.
    fn first_at(&mut self, lower: Bound<&[u8]>, floor: usize) -> Result<usize, Error> {
        Ok(match lower {
            Bound::Included(key) | Bound::Excluded(key) => self
                .segment
                .containing(key, &mut self.reader.part, self.admit)?
                .unwrap_or(0)
                .max(floor),
            Bound::Unbounded => floor,
        })
    }

    /// Past the last block a scan bounded above by `upper` reads.
    fn end_at(&mut self, upper: Bound<&[u8]>) -> Result<usize, Error> {
        let (key, inclusive) = match upper {
            Bound::Included(key) => (key, true),
            Bound::Excluded(key) => (key, false),
            Bound::Unbounded => return Ok(self.left.end),
        };
        let part = &mut self.reader.part;
        let end = self.segment.bound(key, inclusive, part, self.admit)?;
        Ok(end.min(self.left.end))
    }

    fn fetch(&mut self, number: usize) -> Result<Arc<Block>, Error> {
        let segment = self.segment;
        segment.cache.probe.reach(segment.id, number);
        if let Some(block) = segment.cached(number, self.admit) {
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
        let buffered = self.reader.first..self.reader.first + self.reader.buffered.len();
        if !buffered.contains(&number) {
            self.buffer(number)?;
        }
        let reader = &mut *self.reader;
        let base = reader.buffered.first().map_or_default(|block| block.at);
        let held = number
            .checked_sub(reader.first)
            .and_then(|at| reader.buffered.get_mut(at))
            .ok_or_else(beyond)?;
        let from = usize::try_from(held.at - base).unwrap_or(0);
        let bytes = reader
            .buffer
            .get_mut(from..from + held.size as usize)
            .ok_or_else(past_read)?;
        if held.sealed {
            Block::unseal(segment, number, held.at, bytes)?;
            held.sealed = false;
        }
        let block = segment.admit(number, bytes, self.admit, self.read)?;
        reader.unpacked.rotate_right(1);
        reader.unpacked[0] = Some((number, Arc::clone(&block)));
        Ok(block)
    }

    /// Reads into the buffer the blocks one read from `number` takes
    /// (docs/spec/storage/lsm.yaml, Scanned).
    fn buffer(&mut self, number: usize) -> Result<(), Error> {
        let segment = self.segment;
        let reader = &mut *self.reader;
        let part = segment.holding(number, &mut reader.part, self.admit)?;
        let held = |at: usize| segment.cache.keeps(segment.id, at, self.admit);
        let window = reader.window;
        let blocks = if self.descending {
            let low = self.left.start.max(part.number);
            number - reaching(part, number, (low..number).rev(), window, held)..number + 1
        } else {
            let high = self.left.end.min(part.last() + 1);
            number..number + 1 + reaching(part, number, number + 1..high, window, held)
        };
        reader.buffered.clear();
        let span = part.at(blocks.start)..part.at(blocks.end);
        segment.load(blocks.clone(), span, &mut reader.buffer, self.admit)?;
        reader.first = blocks.start;
        reader.buffered.extend(blocks.map(|at| Buffered {
            at: part.at(at),
            size: part.size(at),
            sealed: true,
        }));
        reader.window = (window * 2).min(reader.most);
        Ok(())
    }
}

impl Iterator for Blocks<'_> {
    type Item = Result<Arc<Block>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let number = step(&mut self.left, self.descending)?;
        let block = self.fetch(number);
        self.read += 1;
        self.last = number;
        Some(block)
    }
}
