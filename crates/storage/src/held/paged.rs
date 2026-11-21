//! A list chunk and an index chunk as the store holds them (arch/chunk-parts.md): a header at the
//! chunk's number naming its pages in order, and one document a page at an id the field mints, so
//! a flush writes the header and the pages a fold replaced since the last one, never the chunk
//! whole. A page the last flush wrote is known by its address, held alive here so no other page
//! takes it.

use rustc_hash::FxHashMap;
use sequence::chunk::codec::{Chunk, read_segments, segments};
use sequence::chunk::items::{Ids, Item, Items, Placed, entries, items, read_entries, read_items};
use sequence::chunk::key::Inc;
use sequence::chunk::pages::{Page, Pages};
use sequence::chunk::text::{Seg, Text};
use value::{Fault, Reader, Refusal, Writer as Bytes};

use super::flush::Doc;
use crate::StorageError;

/// One page as the store holds it: its id and the page, kept so its address stays its own.
enum Part {
    Segs(u32, Page<Seg>),
    Items(u32, Page<Item>),
    Entries(u32, Page<Placed>),
}

impl Part {
    const fn id(&self) -> u32 {
        match self {
            Self::Segs(id, _) | Self::Items(id, _) | Self::Entries(id, _) => *id,
        }
    }

    fn addr(&self) -> usize {
        match self {
            Self::Segs(_, page) => page.addr(),
            Self::Items(_, page) => page.addr(),
            Self::Entries(_, page) => page.addr(),
        }
    }
}

/// What a flush writes for one paged document: the header, and each page put or taken out.
pub(crate) type Written = Vec<(Doc, Inc, Option<Vec<u8>>)>;

/// The pages the store holds of each paged document, by container, kind and number.
#[derive(Default)]
pub(crate) struct Paged {
    held: FxHashMap<(usize, Doc, Inc), Vec<Part>>,
    next: u32,
}

impl Paged {
    /// The chunk `inc` of container `at` written, or taken out when it is none.
    pub(super) fn chunk(
        &mut self,
        at: usize,
        inc: Inc,
        chunk: Option<&Chunk>,
    ) -> Result<Written, StorageError> {
        let was = self.held.remove(&(at, Doc::Chunk, inc)).unwrap_or_default();
        let Some(chunk) = chunk else {
            return Ok(gone(Doc::Chunk, inc, &was));
        };
        let mut was: FxHashMap<usize, Part> =
            was.into_iter().map(|part| (part.addr(), part)).collect();
        let mut out = Written::new();
        let mut parts = Vec::new();
        let mut header = Bytes::new();
        header.count(chunk.text.segs.parts().len());
        for page in chunk.text.segs.parts() {
            let id = self.put(&mut was, &mut out, page.addr(), &mut || {
                let mut bytes = Bytes::new();
                segments(&mut bytes, page.items())?;
                Ok(bytes.finish())
            })?;
            header.u32(id);
            parts.push(Part::Segs(id, page.clone()));
        }
        header.count(
            chunk
                .items
                .as_ref()
                .map_or_default(|items| items.list.parts().len()),
        );
        for page in chunk.items.iter().flat_map(|items| items.list.parts()) {
            let id = self.put(&mut was, &mut out, page.addr(), &mut || {
                let mut bytes = Bytes::new();
                bytes.count(page.items().len());
                items(&mut bytes, page.items().iter())?;
                Ok(bytes.finish())
            })?;
            header.u32(id);
            parts.push(Part::Items(id, page.clone()));
        }
        out.extend(was.into_values().map(|part| (Doc::Page, part.id(), None)));
        out.push((Doc::Chunk, inc, Some(header.finish())));
        self.held.insert((at, Doc::Chunk, inc), parts);
        Ok(out)
    }

    /// The index chunk `number` of container `at` written, or taken out when it is none.
    pub(crate) fn ids(
        &mut self,
        at: usize,
        number: Inc,
        ids: Option<&Ids>,
    ) -> Result<Written, StorageError> {
        let was = self
            .held
            .remove(&(at, Doc::Ids, number))
            .unwrap_or_default();
        let Some(ids) = ids else {
            return Ok(gone(Doc::Ids, number, &was));
        };
        let mut was: FxHashMap<usize, Part> =
            was.into_iter().map(|part| (part.addr(), part)).collect();
        let mut out = Written::new();
        let mut parts = Vec::new();
        let mut header = Bytes::new();
        header.bool(ids.tree());
        header.count(ids.entries.parts().len());
        for page in ids.entries.parts() {
            let id = self.put(&mut was, &mut out, page.addr(), &mut || {
                let mut bytes = Bytes::new();
                bytes.count(page.items().len());
                entries(&mut bytes, page.items().iter())?;
                Ok(bytes.finish())
            })?;
            header.u32(id);
            parts.push(Part::Entries(id, page.clone()));
        }
        ids.write_kept(&mut header).map_err(crate::fields::engine)?;
        out.extend(was.into_values().map(|part| (Doc::Page, part.id(), None)));
        out.push((Doc::Ids, number, Some(header.finish())));
        self.held.insert((at, Doc::Ids, number), parts);
        Ok(out)
    }

    /// The page at `addr`: the id the store holds it at when the last flush wrote it, else a new
    /// id and its bytes written.
    fn put(
        &mut self,
        was: &mut FxHashMap<usize, Part>,
        out: &mut Written,
        addr: usize,
        encode: &mut dyn FnMut() -> Result<Vec<u8>, sequence::Error>,
    ) -> Result<u32, StorageError> {
        if let Some(part) = was.remove(&addr) {
            return Ok(part.id());
        }
        let id = self.next;
        self.next = self
            .next
            .checked_add(1)
            .ok_or_else(|| super::view::lost("a page id"))?;
        out.push((
            Doc::Page,
            id,
            Some(encode().map_err(crate::fields::engine)?),
        ));
        Ok(id)
    }

    /// A page the store holds at `id`: every later id is minted past it.
    pub(super) fn stored(&mut self, id: u32) {
        self.next = self.next.max(id.saturating_add(1));
    }

    /// The list chunk `inc` of container `at` its header and `pages` hold.
    pub(super) fn read_chunk(
        &mut self,
        at: usize,
        inc: Inc,
        header: &[u8],
        pages: &FxHashMap<u32, &[u8]>,
    ) -> Result<Chunk, Refusal> {
        let mut reader = Reader::new(header);
        let (mut segs, mut seg_ids) = (Vec::new(), Vec::new());
        for _ in 0..reader.count()? {
            let id = reader.u32()?;
            let mut page = Reader::new(page(pages, id)?);
            segs.push(read_segments(&mut page, inc)?);
            page.finish()?;
            seg_ids.push(id);
        }
        let (mut list, mut item_ids) = (Vec::new(), Vec::new());
        for _ in 0..reader.count()? {
            let id = reader.u32()?;
            let mut page = Reader::new(page(pages, id)?);
            let n = page.count()?;
            list.push(read_items(&mut page, n)?);
            page.finish()?;
            item_ids.push(id);
        }
        reader.finish()?;
        let segs = Pages::of(segs);
        let list: Pages<Item> = Pages::of(list);
        let parts = segs
            .parts()
            .iter()
            .zip(seg_ids)
            .map(|(page, id)| Part::Segs(id, page.clone()))
            .chain(
                list.parts()
                    .iter()
                    .zip(item_ids)
                    .map(|(page, id)| Part::Items(id, page.clone())),
            )
            .collect();
        self.held.insert((at, Doc::Chunk, inc), parts);
        Ok(Chunk::list(inc, Text { segs }, Items { list }))
    }

    /// The index chunk `number` of container `at` its header and `pages` hold.
    pub(super) fn read_ids(
        &mut self,
        at: usize,
        number: Inc,
        header: &[u8],
        pages: &FxHashMap<u32, &[u8]>,
    ) -> Result<Ids, Refusal> {
        let mut reader = Reader::new(header);
        let tree = reader.bool()?;
        let mut held = Vec::new();
        let mut numbers = Vec::new();
        for _ in 0..reader.count()? {
            let id = reader.u32()?;
            let bytes = page(pages, id)?;
            let mut reader = Reader::new(bytes);
            let n = reader.count()?;
            held.push(read_entries(&mut reader, n, tree)?);
            reader.finish()?;
            numbers.push(id);
        }
        let kept = Ids::read_kept(&mut reader)?;
        reader.finish()?;
        let mut ids = Ids::new(number, Vec::new());
        ids.entries = Pages::of(held);
        ids.kept = kept;
        let parts = ids
            .entries
            .parts()
            .iter()
            .zip(numbers)
            .map(|(page, id)| Part::Entries(id, page.clone()))
            .collect();
        self.held.insert((at, Doc::Ids, number), parts);
        Ok(ids)
    }
}

/// What taking out a paged document writes: its header and each of its pages taken out.
fn gone(doc: Doc, number: Inc, parts: &[Part]) -> Written {
    let mut out = Written::with_capacity(parts.len() + 1);
    out.push((doc, number, None));
    out.extend(parts.iter().map(|part| (Doc::Page, part.id(), None)));
    out
}

#[cold]
#[optimize(size)]
#[inline(never)]
const fn unpaged() -> Refusal {
    Refusal {
        at: 0,
        expected: "a held page the store holds",
        fault: Fault::Malformed,
    }
}

fn page<'a>(pages: &FxHashMap<u32, &'a [u8]>, id: u32) -> Result<&'a [u8], Refusal> {
    pages.get(&id).copied().ok_or_else(unpaged)
}
