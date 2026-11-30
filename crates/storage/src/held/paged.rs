//! A list chunk and an index chunk as the store holds them (arch/chunk-parts.md): a header at the
//! chunk's number naming the root of each of its page trees, and one document a node and one a
//! page, each at an id the field mints. A flush writes the header, the pages and nodes a fold
//! changed since the last one (the path from each page it wrote up to its root), and takes out the
//! ones they replaced, so it costs the path a write changed, never the chunk whole (Principle 7).
//! A page or node the last flush wrote carries its id until a write changes it, and the store's
//! documents are held here as ids alone: holding the pages themselves would share each with the
//! tree, so every later write would copy its whole path before it wrote.

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::codec::{Chunk, read_segments, segments};
use sequence::chunk::items::{Ids, Item, Items, Placed, entries, items, read_entries, read_items};
use sequence::chunk::key::Inc;
use sequence::chunk::pages::{Page, Pages, Tree, Weighed};
use sequence::chunk::text::{Seg, Text};
use value::{Fault, Reader, Refusal, Writer as Bytes};

use super::flush::Doc;
use crate::StorageError;

/// An element of a paged tree: how its page is spelled and read.
trait Element: Clone + Weighed {
    fn write(page: &Page<Self>) -> Result<Vec<u8>, sequence::Error>;
    fn read(reader: &mut Reader<'_>, inc: Inc, tree: bool) -> Result<Vec<Self>, Refusal>;
}

impl Element for Seg {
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

/// A node the store holds: whether its children are pages, and their ids.
struct Node {
    leaf: bool,
    kids: Box<[u32]>,
}

/// The pages and nodes the store holds of one paged document, by id, and the id of each of its
/// trees' roots as the last flush wrote them.
#[derive(Default)]
struct Held {
    nodes: FxHashMap<u32, Node>,
    pages: FxHashSet<u32>,
    roots: [Option<u32>; 2],
}

/// One flush of a paged document: the parts the store holds, those of them its trees still
/// reach, and what it writes.
struct Flushed<'a> {
    held: &'a mut Held,
    reached: FxHashSet<u32>,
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

    /// The id of `tree`'s node: the one the store holds it at, else a new one, written with
    /// every page and node under it the store does not hold. A node the store holds holds only
    /// what the store does under it, for a write to anything under it clears its id.
    fn put<T: Element>(&mut self, tree: &Tree<T>) -> Result<u32, StorageError> {
        if let Some(id) = tree.stored().filter(|id| self.held.nodes.contains_key(id)) {
            self.reached.insert(id);
            return Ok(id);
        }
        let mut node = Bytes::new();
        let leaf = tree.pages().is_some();
        let mut kids = Vec::new();
        if let Some(pages) = tree.pages() {
            node.bool(true);
            node.count(pages.len());
            kids.reserve_exact(pages.len());
            for page in pages {
                let id = if let Some(id) = page.stored().filter(|id| self.held.pages.contains(id)) {
                    self.reached.insert(id);
                    id
                } else {
                    let id = self.mint()?;
                    let bytes = T::write(page).map_err(crate::fields::engine)?;
                    self.out.push((Doc::Page, id, Some(bytes)));
                    self.held.pages.insert(id);
                    page.store(id);
                    id
                };
                node.u32(id);
                kids.push(id);
            }
        } else {
            let nodes: Vec<Tree<T>> = tree.nodes().collect();
            node.bool(false);
            node.count(nodes.len());
            kids.reserve_exact(nodes.len());
            for kid in &nodes {
                let id = self.put(kid)?;
                node.u32(id);
                kids.push(id);
            }
        }
        let id = self.mint()?;
        self.out.push((Doc::Page, id, Some(node.finish())));
        self.held.nodes.insert(
            id,
            Node {
                leaf,
                kids: kids.into(),
            },
        );
        tree.store(id);
        Ok(id)
    }

    /// The node `id` of a tree the last flush wrote taken out, with each page and node under it
    /// its tree no longer reaches: a node it reaches holds only what it reaches, so the walk is
    /// the path the write replaced.
    fn take(&mut self, id: u32) {
        if self.reached.contains(&id) {
            return;
        }
        let Some(node) = self.held.nodes.remove(&id) else {
            return;
        };
        self.out.push((Doc::Page, id, None));
        for kid in node.kids {
            if !node.leaf {
                self.take(kid);
            } else if !self.reached.contains(&kid) && self.held.pages.remove(&kid) {
                self.out.push((Doc::Page, kid, None));
            }
        }
    }

    /// `pages`' root put and named in `header`, and the root the last flush wrote at `was` taken
    /// out past what the new one reaches: the new root's id.
    fn tree<T: Element>(
        &mut self,
        header: &mut Bytes,
        pages: Option<&Pages<T>>,
        was: Option<u32>,
    ) -> Result<Option<u32>, StorageError> {
        let root = if let Some(tree) = pages.and_then(Pages::tree) {
            let id = self.put(&tree)?;
            header.bool(true);
            header.u32(id);
            Some(id)
        } else {
            header.bool(false);
            None
        };
        if let Some(was) = was {
            self.take(was);
        }
        Ok(root)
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
            held: &mut held,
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
            held: &mut held,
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
        held.roots = [
            segs.as_ref().and_then(Tree::stored),
            list.as_ref().and_then(Tree::stored),
        ];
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
        held.roots = [entries.as_ref().and_then(Tree::stored), None];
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
            for (page, id) in tree.pages().unwrap_or_default().iter().zip(&ids) {
                page.store(*id);
                self.held.pages.insert(*id);
            }
            tree
        } else {
            let mut kids = Vec::with_capacity(n);
            for kid in &ids {
                kids.push(self.node(*kid)?);
            }
            Tree::branch(kids).ok_or_else(unpaged)?
        };
        tree.store(id);
        self.held.nodes.insert(
            id,
            Node {
                leaf,
                kids: ids.into(),
            },
        );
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
    let mut out = Written::with_capacity(held.nodes.len() + held.pages.len() + 1);
    out.push((doc, number, None));
    out.extend(
        held.nodes
            .into_keys()
            .chain(held.pages)
            .map(|id| (Doc::Page, id, None)),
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
