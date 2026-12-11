//! docs/spec/storage/lsm.yaml, Packed; docs/engineering/size.yaml, Blocks

use crate::Error;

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
