//! A list chunk and an index chunk as the store holds them (arch/chunk-parts.md): a header at the
//! chunk's number naming the root of each of its page trees, and one document a node and one a
//! page, each at an id the field mints. A flush writes the header, the pages and nodes a fold
//! copied since the last one (the path from each page it wrote up to its root), and takes out the
//! ones they replaced, so it costs the path a write changed, never the chunk whole (Principle 7).
//! A page or node the last flush wrote is known by its address, held alive here so no other takes
//! it, and a node held here is shared with the tree, so a write copies it before it changes.

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::codec::{Chunk, read_segments, segments};
use sequence::chunk::items::{Ids, Item, Items, Placed, entries, items, read_entries, read_items};
use sequence::chunk::key::Inc;
use sequence::chunk::pages::{Page, Pages, Tree, Weighed};
use sequence::chunk::text::{Seg, Text};
use value::{Fault, Reader, Refusal, Writer as Bytes};

use super::flush::Doc;
use crate::StorageError;

/// One page or node as the store holds it: its id and the page or node, kept so its address
/// stays its own.
enum Part {
    Segs(
        u32,
        #[expect(dead_code, reason = "held so its address stays its own")] Page<Seg>,
    ),
    Items(
        u32,
        #[expect(dead_code, reason = "held so its address stays its own")] Page<Item>,
    ),
    Entries(
        u32,
        #[expect(dead_code, reason = "held so its address stays its own")] Page<Placed>,
    ),
    SegNodes(u32, Tree<Seg>),
    ItemNodes(u32, Tree<Item>),
    EntryNodes(u32, Tree<Placed>),
}

impl Part {
    const fn id(&self) -> u32 {
        match self {
            Self::Segs(id, _)
            | Self::Items(id, _)
            | Self::Entries(id, _)
            | Self::SegNodes(id, _)
            | Self::ItemNodes(id, _)
            | Self::EntryNodes(id, _) => *id,
        }
    }
}

/// An element of a paged tree: how its page is spelled and read, and the part that holds its
/// page or node.
trait Element: Clone + Weighed {
    fn page(id: u32, page: Page<Self>) -> Part;
    fn node(id: u32, tree: Tree<Self>) -> Part;
    fn tree(part: &Part) -> Option<&Tree<Self>>;
    fn write(page: &Page<Self>) -> Result<Vec<u8>, sequence::Error>;
    fn read(reader: &mut Reader<'_>, inc: Inc, tree: bool) -> Result<Vec<Self>, Refusal>;
}

impl Element for Seg {
    fn page(id: u32, page: Page<Self>) -> Part {
        Part::Segs(id, page)
    }

    fn node(id: u32, tree: Tree<Self>) -> Part {
        Part::SegNodes(id, tree)
    }

    fn tree(part: &Part) -> Option<&Tree<Self>> {
        match part {
            Part::SegNodes(_, tree) => Some(tree),
            _ => None,
        }
    }

    fn write(page: &Page<Self>) -> Result<Vec<u8>, sequence::Error> {
        let mut bytes = Bytes::new();
        segments(&mut bytes, page.items())?;
        Ok(bytes.finish())
    }

    fn read(reader: &mut Reader<'_>, inc: Inc, _: bool) -> Result<Vec<Self>, Refusal> {
        read_segments(reader, inc)
    }
}

impl Element for Item {
    fn page(id: u32, page: Page<Self>) -> Part {
        Part::Items(id, page)
    }

    fn node(id: u32, tree: Tree<Self>) -> Part {
        Part::ItemNodes(id, tree)
    }

    fn tree(part: &Part) -> Option<&Tree<Self>> {
        match part {
            Part::ItemNodes(_, tree) => Some(tree),
            _ => None,
        }
    }

    fn write(page: &Page<Self>) -> Result<Vec<u8>, sequence::Error> {
        let mut bytes = Bytes::new();
        bytes.count(page.items().len());
        items(&mut bytes, page.items().iter())?;
        Ok(bytes.finish())
    }

    fn read(reader: &mut Reader<'_>, _: Inc, _: bool) -> Result<Vec<Self>, Refusal> {
        let n = reader.count()?;
        read_items(reader, n)
    }
}

impl Element for Placed {
    fn page(id: u32, page: Page<Self>) -> Part {
        Part::Entries(id, page)
    }

    fn node(id: u32, tree: Tree<Self>) -> Part {
        Part::EntryNodes(id, tree)
    }

    fn tree(part: &Part) -> Option<&Tree<Self>> {
        match part {
            Part::EntryNodes(_, tree) => Some(tree),
            _ => None,
        }
    }

    fn write(page: &Page<Self>) -> Result<Vec<u8>, sequence::Error> {
        let mut bytes = Bytes::new();
        bytes.count(page.items().len());
        entries(&mut bytes, page.items().iter())?;
        Ok(bytes.finish())
    }

    fn read(reader: &mut Reader<'_>, _: Inc, tree: bool) -> Result<Vec<Self>, Refusal> {
        let n = reader.count()?;
        read_entries(reader, n, tree)
    }
}

/// What a flush writes for one paged document: the header, and each page or node put or taken
/// out.
pub(crate) type Written = Vec<(Doc, Inc, Option<Vec<u8>>)>;

/// The pages and nodes the store holds of one paged document, by address, and the address of
/// each of its trees' roots as the last flush wrote them.
#[derive(Default)]
struct Held {
    parts: FxHashMap<usize, Part>,
    roots: [Option<usize>; 2],
}

/// One flush of a paged document: the parts the store holds, those of them its trees still
/// reach, and what it writes.
struct Flushed<'a> {
    parts: &'a mut FxHashMap<usize, Part>,
    reached: FxHashSet<usize>,
    out: Written,
    next: &'a mut u32,
}

impl Flushed<'_> {
    fn mint(&mut self) -> Result<u32, StorageError> {
        let id = *self.next;
        *self.next = id
            .checked_add(1)
            .ok_or_else(|| super::view::lost("a page id"))?;
        Ok(id)
    }

    /// The id of `addr` when the store holds it, marked reached.
    fn held(&mut self, addr: usize) -> Option<u32> {
        let id = self.parts.get(&addr).map(Part::id)?;
        self.reached.insert(addr);
        Some(id)
    }

    /// The id of `tree`'s node: the one the store holds it at, else a new one, written with
    /// every page and node under it the store does not hold.
    fn put<T: Element>(&mut self, tree: &Tree<T>) -> Result<u32, StorageError> {
        if let Some(id) = self.held(tree.addr()) {
            return Ok(id);
        }
        let mut node = Bytes::new();
        if let Some(pages) = tree.pages() {
            node.bool(true);
            node.count(pages.len());
            for page in pages {
                let id = if let Some(id) = self.held(page.addr()) {
                    id
                } else {
                    let id = self.mint()?;
                    let bytes = T::write(page).map_err(crate::fields::engine)?;
                    self.out.push((Doc::Page, id, Some(bytes)));
                    self.parts.insert(page.addr(), T::page(id, page.clone()));
                    id
                };
                node.u32(id);
            }
        } else {
            let kids: Vec<Tree<T>> = tree.nodes().collect();
            node.bool(false);
            node.count(kids.len());
            for kid in &kids {
                let id = self.put(kid)?;
                node.u32(id);
            }
        }
        let id = self.mint()?;
        self.out.push((Doc::Page, id, Some(node.finish())));
        self.parts.insert(tree.addr(), T::node(id, tree.clone()));
        Ok(id)
    }

    /// The node at `addr` of a tree the last flush wrote taken out, with each page and node
    /// under it its tree no longer reaches: a node it reaches holds only what it reaches, so the
    /// walk is the path the write replaced.
    fn take<T: Element>(&mut self, addr: usize) {
        if self.reached.contains(&addr) {
            return;
        }
        let Some(part) = self.parts.remove(&addr) else {
            return;
        };
        self.out.push((Doc::Page, part.id(), None));
        let Some(tree) = T::tree(&part) else {
            return;
        };
        match tree.pages() {
            Some(pages) => {
                for page in pages {
                    if !self.reached.contains(&page.addr())
                        && let Some(part) = self.parts.remove(&page.addr())
                    {
                        self.out.push((Doc::Page, part.id(), None));
                    }
                }
            }
            None => {
                for kid in tree.nodes() {
                    self.take::<T>(kid.addr());
                }
            }
        }
    }

    /// `pages`' root put and named in `header`, and the root the last flush wrote at `was` taken
    /// out past what the new one reaches: the new root's address.
    fn tree<T: Element>(
        &mut self,
        header: &mut Bytes,
        pages: Option<&Pages<T>>,
        was: Option<usize>,
    ) -> Result<Option<usize>, StorageError> {
        let tree = pages.and_then(Pages::tree);
        match &tree {
            Some(tree) => {
                let id = self.put(tree)?;
                header.bool(true);
                header.u32(id);
            }
            None => header.bool(false),
        }
        if let Some(was) = was {
            self.take::<T>(was);
        }
        Ok(tree.as_ref().map(Tree::addr))
    }
}

/// The pages the store holds of each paged document, by container, kind and number.
#[derive(Default)]
pub(crate) struct Paged {
    held: FxHashMap<(usize, Doc, Inc), Held>,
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
        let mut held = self.held.remove(&(at, Doc::Chunk, inc)).unwrap_or_default();
        let Some(chunk) = chunk else {
            return Ok(gone(Doc::Chunk, inc, held));
        };
        let mut header = Bytes::new();
        let [segs, list] = held.roots;
        let mut flushed = Flushed {
            parts: &mut held.parts,
            reached: FxHashSet::default(),
            out: Written::new(),
            next: &mut self.next,
        };
        let segs = flushed.tree(&mut header, Some(&chunk.text.segs), segs)?;
        let list = flushed.tree(
            &mut header,
            chunk.items.as_ref().map(|items| &items.list),
            list,
        )?;
        let mut out = flushed.out;
        out.push((Doc::Chunk, inc, Some(header.finish())));
        held.roots = [segs, list];
        self.held.insert((at, Doc::Chunk, inc), held);
        Ok(out)
    }

    /// The index chunk `number` of container `at` written, or taken out when it is none.
    pub(crate) fn ids(
        &mut self,
        at: usize,
        number: Inc,
        ids: Option<&Ids>,
    ) -> Result<Written, StorageError> {
        let mut held = self
            .held
            .remove(&(at, Doc::Ids, number))
            .unwrap_or_default();
        let Some(ids) = ids else {
            return Ok(gone(Doc::Ids, number, held));
        };
        let mut header = Bytes::new();
        header.bool(ids.tree());
        let [was, _] = held.roots;
        let mut flushed = Flushed {
            parts: &mut held.parts,
            reached: FxHashSet::default(),
            out: Written::new(),
            next: &mut self.next,
        };
        let entries = flushed.tree(&mut header, Some(&ids.entries), was)?;
        ids.write_kept(&mut header).map_err(crate::fields::engine)?;
        let mut out = flushed.out;
        out.push((Doc::Ids, number, Some(header.finish())));
        held.roots = [entries, None];
        self.held.insert((at, Doc::Ids, number), held);
        Ok(out)
    }

    /// A page or node the store holds at `id`: every later id is minted past it.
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
        let mut read = Read {
            pages,
            held: Held::default(),
            seen: FxHashSet::default(),
            inc,
            tree: false,
        };
        let segs = read.root::<Seg>(&mut reader)?;
        let list = read.root::<Item>(&mut reader)?;
        reader.finish()?;
        let mut held = read.held;
        held.roots = [segs.as_ref().map(Tree::addr), list.as_ref().map(Tree::addr)];
        self.held.insert((at, Doc::Chunk, inc), held);
        Ok(Chunk::list(
            inc,
            Text {
                segs: Pages::from(segs),
            },
            Items {
                list: Pages::from(list),
            },
        ))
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
        let mut read = Read {
            pages,
            held: Held::default(),
            seen: FxHashSet::default(),
            inc: number,
            tree,
        };
        let entries = read.root::<Placed>(&mut reader)?;
        let kept = Ids::read_kept(&mut reader)?;
        reader.finish()?;
        let mut held = read.held;
        held.roots = [entries.as_ref().map(Tree::addr), None];
        self.held.insert((at, Doc::Ids, number), held);
        let mut ids = Ids::new(number, Vec::new());
        ids.entries = Pages::from(entries);
        ids.kept = kept.into();
        Ok(ids)
    }
}

/// One paged document read: the store's pages and nodes, the parts it read of them, the ids it
/// read, and how its pages spell their elements.
struct Read<'a, 'b> {
    pages: &'a FxHashMap<u32, &'b [u8]>,
    held: Held,
    seen: FxHashSet<u32>,
    inc: Inc,
    tree: bool,
}

impl<'b> Read<'_, 'b> {
    /// The tree a header names next, none when it names none.
    fn root<T: Element>(&mut self, header: &mut Reader<'_>) -> Result<Option<Tree<T>>, Refusal> {
        if !header.bool()? {
            return Ok(None);
        }
        let id = header.u32()?;
        self.node(id).map(Some)
    }

    /// The node at `id` and everything under it: an id read again is refused, so a cycle is
    /// too, and the read costs the documents it names.
    fn node<T: Element>(&mut self, id: u32) -> Result<Tree<T>, Refusal> {
        let mut reader = Reader::new(self.doc(id)?);
        let leaf = reader.bool()?;
        let n = reader.count()?;
        let mut ids = Vec::with_capacity(n);
        for _ in 0..n {
            ids.push(reader.u32()?);
        }
        reader.finish()?;
        let tree = if leaf {
            let mut held = Vec::with_capacity(n);
            for page in &ids {
                let mut reader = Reader::new(self.doc(*page)?);
                held.push(T::read(&mut reader, self.inc, self.tree)?);
                reader.finish()?;
            }
            let tree = Tree::leaf(held).ok_or_else(unpaged)?;
            for (page, id) in tree.pages().unwrap_or_default().iter().zip(ids) {
                self.held
                    .parts
                    .insert(page.addr(), T::page(id, page.clone()));
            }
            tree
        } else {
            let mut kids = Vec::with_capacity(n);
            for kid in ids {
                kids.push(self.node(kid)?);
            }
            Tree::branch(kids).ok_or_else(unpaged)?
        };
        self.held
            .parts
            .insert(tree.addr(), T::node(id, tree.clone()));
        Ok(tree)
    }

    fn doc(&mut self, id: u32) -> Result<&'b [u8], Refusal> {
        if !self.seen.insert(id) {
            return Err(unpaged());
        }
        self.pages.get(&id).copied().ok_or_else(unpaged)
    }
}

/// What taking out a paged document writes: its header and each of its pages and nodes taken
/// out.
fn gone(doc: Doc, number: Inc, held: Held) -> Written {
    let mut out = Written::with_capacity(held.parts.len() + 1);
    out.push((doc, number, None));
    out.extend(
        held.parts
            .into_values()
            .map(|part| (Doc::Page, part.id(), None)),
    );
    out
}

#[cold]
#[optimize(size)]
#[inline(never)]
const fn unpaged() -> Refusal {
    Refusal {
        at: 0,
        expected: "a held page or node the store holds, once",
        fault: Fault::Malformed,
    }
}
