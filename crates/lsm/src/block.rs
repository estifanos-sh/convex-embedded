//! A segment block's entries as its file holds them: one LZ4 block. Its keys share prefixes and
//! its values repeat their tables' text, ids and names, so a block of narrow rows keeps under half
//! its bytes and one of wide rows about three quarters; the cache holds blocks unpacked, so only a
//! miss decodes. Zstd keeps a tenth more away by coding base32 and base64 text below a byte a
//! character, but a cold point read took 2.6 times as long and ingest up to 1.7 times, where LZ4
//! took about a tenth more of either (`docs/engineering/size.yaml`, Blocks).

use crate::Error;

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(detail: &str) -> Error {
    Error::corrupt("segment block", detail.to_owned())
}

/// What packs blocks: LZ4's match table, kept across packs, since a pack without one builds its
/// own and a pack of a ~100 B batch then allocates 8 KiB for it.
#[derive(Default)]
pub struct Packer {
    table: lz4_flex::block::CompressTable,
}

impl Packer {
    /// `entries` packed, in place of what `out` held: a segment's block, or a log batch's
    /// operations (docs/spec/storage/outbox.md, Batch).
    pub fn pack(&mut self, entries: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
        out.clear();
        out.resize(lz4_flex::block::get_maximum_output_size(entries.len()), 0);
        let packed = lz4_flex::block::compress_into_with_table(entries, out, &mut self.table)
            .map_err(|_| refused("a block larger than its bound"))?;
        out.truncate(packed);
        Ok(())
    }

    /// The room [`Self::pack_behind`] packs `entries` bytes in.
    #[must_use]
    pub fn room(entries: usize) -> usize {
        entries + lz4_flex::block::get_maximum_output_size(entries)
    }

    /// The entries `out` holds packed in place of them, behind them in the same buffer, so a
    /// buffer made with [`Self::room`] for them packs them with no allocation of its own.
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

/// The `size` bytes of entries `packed` holds.
pub fn unpack(packed: &[u8], size: usize) -> Result<Vec<u8>, Error> {
    lz4_flex::block::decompress(packed, size).map_err(|_| refused("entries that do not unpack"))
}
