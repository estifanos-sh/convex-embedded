//! docs/spec/storage/lsm.yaml, Packed; docs/engineering/size.yaml, Blocks

use crate::Error;
use crate::frame::{length, varint};

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(detail: &str) -> Error {
    Error::corrupt("segment block", detail.to_owned())
}

/// docs/spec/storage/lsm.yaml, Packed
#[derive(Default)]
pub struct Packer {
    table: lz4_flex::block::CompressTable,
}

impl Packer {
    /// docs/spec/storage/lsm.yaml, Packed; docs/spec/storage/outbox.md, Batch
    pub fn pack(&mut self, entries: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        out.clear();
        out.resize(lz4_flex::block::get_maximum_output_size(entries.len()), 0);
        let packed = lz4_flex::block::compress_into_with_table(entries, out, &mut self.table)
            .map_err(|_| refused("a block larger than its bound"))?;
        out.truncate(packed);
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Packed
    #[must_use]
    pub fn room(entries: usize) -> usize {
        entries + lz4_flex::block::get_maximum_output_size(entries)
    }

    /// docs/spec/storage/lsm.yaml, Packed
    pub fn pack_behind(&mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        let entries = out.len();
        out.resize(Self::room(entries), 0);
        let (input, output) = out.split_at_mut(entries);
        let packed = lz4_flex::block::compress_into_with_table(input, output, &mut self.table)
            .map_err(|_| refused("a block larger than its bound"))?;
        out.copy_within(entries..entries + packed, 0);
        out.truncate(packed);
        Ok(())
    }
}

/// docs/spec/storage/lsm.yaml, Packed
pub fn unpack(packed: &[u8], size: usize) -> Result<Vec<u8>, Error> {
    lz4_flex::block::decompress(packed, size).map_err(|_| refused("entries that do not unpack"))
}

/// docs/spec/storage/lsm.yaml, Format
pub(crate) const RESTART: usize = 16;

/// docs/spec/storage/lsm.yaml, Format
#[derive(Default)]
pub(crate) struct Open {
    pub(crate) bytes: Vec<u8>,
    pub(crate) restarts: Vec<u32>,
    pub(crate) last: Vec<u8>,
    pub(crate) entries: usize,
}

impl Open {
    pub(crate) fn push(&mut self, key: &[u8], value: Option<&[u8]>) -> Option<u32> {
        let restart = self
            .entries
            .is_multiple_of(RESTART)
            .then(|| length(self.bytes.len()));
        let shared = if let Some(restart) = restart {
            self.restarts.push(restart);
            0
        } else {
            common(&self.last, key)
        };
        self.entries += 1;
        let suffix = key.get(shared..).unwrap_or_default();
        varint(&mut self.bytes, shared);
        varint(&mut self.bytes, suffix.len());
        self.bytes.extend_from_slice(suffix);
        self.last.truncate(shared);
        self.last.extend_from_slice(suffix);
        match value {
            Some(value) => {
                varint(&mut self.bytes, value.len() + 1);
                self.bytes.extend_from_slice(value);
            }
            None => varint(&mut self.bytes, 0),
        }
        restart
    }

    pub(crate) fn close(&mut self, take: &mut dyn FnMut(&mut Vec<u8>)) {
        for restart in &self.restarts {
            self.bytes.extend_from_slice(&restart.to_le_bytes());
        }
        self.bytes
            .extend_from_slice(&length(self.restarts.len()).to_le_bytes());
        take(&mut self.bytes);
        self.bytes.clear();
        self.restarts.clear();
        self.entries = 0;
    }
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

pub(crate) fn bisect<E>(
    len: usize,
    mut below: impl FnMut(usize) -> Result<bool, E>,
) -> Result<usize, E> {
    let (mut low, mut high) = (0, len);
    while low < high {
        let middle = low + (high - low) / 2;
        if below(middle)? {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    Ok(low)
}
