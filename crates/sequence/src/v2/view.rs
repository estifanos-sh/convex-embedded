//! A container's view tree: its visible leaves in order, with their content,
//! in content-defined pages. A level-`j` page closes after an item whose
//! key's level exceeds `j`, pages of pages up to the first level that closes none, so the shape is
//! a function of the leaves alone and the top digest is the old grammar's tree digest.
//!
//! The tree lives in memory, a page holding its children by pointer, shared with every retained
//! version that holds it. An edit re-chunks, level by level, only the pages whose items it changed
//! and a page after them whose closing item it removed; every other page stays as it was. Digests
//! are taken when a root is read, each new page hashed once, and `persist` writes the pages made
//! since as rows.

#[cfg(feature = "bench")]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Domain, Value};

use crate::digest::Digest;
use crate::error::{Error, Miss};
use crate::id::ID;
#[cfg(feature = "bench")]
use crate::shared::ARC;

use super::store::{BUDGET, Key, Nodes, Page, Position, Span, Tree};

/// Items a page holds on average: a key's level is `⌊clz256(H) / 5⌋`, so a page closes after one
/// of every `2^5` (`Digest::level`).
#[cfg(feature = "bench")]
const FAN: usize = 32;

/// A leaf: its key (which names it and draws its level), its weight (scalars or items) and its
/// bytes in the grammar, and what it renders that its bytes hold only as a digest (a mark's
/// value, an item's slot), kept beside them and never hashed. All of it is one run of a buffer,
/// the bytes, the key where the bytes do not hold it, and the data, so a member held in the key,
/// the bytes and the data exists once.
#[derive(Clone, Debug)]
pub struct Leaf {
    buf: Arc<[u8]>,
    pub weight: u64,
    at: u32,
    key_at: u32,
    key_len: u32,
    bytes_len: u32,
    /// Where the data starts, `NO_DATA` for none; it ends at `end`.
    data_at: u32,
    end: u32,
}

const NO_DATA: u32 = u32::MAX;

/// Where a grammar puts a leaf's key within its bytes: at their start (a directory entry), after
/// their tag (a map key's), after a tag and a length (a set member's).
const KEY_AT: [usize; 3] = [1, 5, 0];

fn narrow(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

#[cold]
#[optimize(size)]
#[inline(never)]
const fn short(at: usize) -> value::Refusal {
    value::Refusal {
        at,
        expected: "a buffer the leaf fits",
        fault: value::Fault::Overflow,
    }
}

/// What a leaf renders beside its bytes, written straight into its buffer: `head`, then a value's
/// encoding, so a value is encoded once, where its leaf keeps it.
#[derive(Clone, Copy)]
pub struct Data<'a> {
    pub head: &'a [u8],
    pub value: Option<&'a Value>,
}

impl<'a> Data<'a> {
    #[must_use]
    pub const fn bytes(bytes: &'a [u8]) -> Self {
        Self {
            head: bytes,
            value: None,
        }
    }

    #[must_use]
    pub const fn value(value: &'a Value) -> Self {
        Self {
            head: &[],
            value: Some(value),
        }
    }

    fn len(&self) -> usize {
        self.head.len()
            + self.value.map_or_default(|value| {
                let mut measured = value::Writer::measure();
                value.write(&mut measured);
                measured.size()
            })
    }

    fn write(&self, mut out: &mut [u8]) -> Result<(), value::Refusal> {
        out.split_off_mut(..self.head.len())
            .ok_or_else(|| short(self.head.len()))?
            .copy_from_slice(self.head);
        if let Some(value) = self.value {
            let mut filling = value::Writer::filling(out);
            value.write(&mut filling);
            filling.filled()?;
        }
        Ok(())
    }
}

impl Leaf {
    /// A leaf of `head`, a key of `len` bytes `fill` writes, `tail` and `data`, in one buffer; its
    /// bytes are all of them but the data, or, unshared, `head` alone.
    fn built(
        head: &[u8],
        len: usize,
        fill: &mut dyn FnMut(&mut [u8]),
        tail: &[u8],
        shared: bool,
        weight: u64,
        data: Option<Data<'_>>,
    ) -> Result<Self, value::Refusal> {
        let size = head.len() + len + tail.len();
        let data_len = data.as_ref().map_or_default(Data::len);
        let mut buf: Arc<[u8]> = std::iter::repeat_n(0, size + data_len).collect();
        if let Some(mut out) = Arc::get_mut(&mut buf) {
            out.split_off_mut(..head.len())
                .ok_or_else(|| short(0))?
                .copy_from_slice(head);
            fill(out.split_off_mut(..len).ok_or_else(|| short(head.len()))?);
            out.split_off_mut(..tail.len())
                .ok_or_else(|| short(head.len() + len))?
                .copy_from_slice(tail);
            if let Some(data) = &data {
                data.write(out)?;
            }
        }
        let end = narrow(buf.len());
        Ok(Self {
            buf,
            weight,
            at: 0,
            key_at: narrow(head.len()),
            key_len: narrow(len),
            bytes_len: narrow(if shared { size } else { head.len() }),
            data_at: data.map_or(NO_DATA, |_| narrow(size)),
            end,
        })
    }

    /// A leaf whose bytes are `head`, a key of `len` bytes `fill` writes, `tail`.
    pub fn filled(
        head: &[u8],
        len: usize,
        fill: &mut dyn FnMut(&mut [u8]),
        tail: &[u8],
        data: Option<Data<'_>>,
    ) -> Result<Self, value::Refusal> {
        Self::built(head, len, fill, tail, true, 1, data)
    }

    /// A leaf of `key`, `bytes` and `data`, the key shared with the bytes where they hold it.
    pub fn new(
        key: &[u8],
        bytes: &[u8],
        weight: u64,
        data: Option<Data<'_>>,
    ) -> Result<Self, value::Refusal> {
        let fill = &mut |out: &mut [u8]| out.copy_from_slice(key);
        for at in KEY_AT {
            if bytes.get(at..).is_some_and(|rest| rest.starts_with(key)) {
                let (head, tail) = (&bytes[..at], &bytes[at + key.len()..]);
                return Self::built(head, key.len(), fill, tail, true, weight, data);
            }
        }
        Self::built(bytes, key.len(), fill, &[], false, weight, data)
    }

    /// The key, shared with the leaf.
    #[must_use]
    pub fn span(&self) -> Span {
        Span::within(&self.buf, self.key_at as usize, self.key_len as usize)
    }

    #[must_use]
    pub fn key(&self) -> &[u8] {
        let at = self.key_at as usize;
        &self.buf[at..at + self.key_len as usize]
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        let at = self.at as usize;
        &self.buf[at..at + self.bytes_len as usize]
    }

    #[must_use]
    pub fn data(&self) -> Option<&[u8]> {
        (self.data_at != NO_DATA).then(|| &self.buf[self.data_at as usize..self.end as usize])
    }

    /// The leaf with `data` in place of its own.
    pub fn with_data(&self, data: Option<&[u8]>) -> Result<Self, value::Refusal> {
        Self::new(self.key(), self.bytes(), self.weight, data.map(Data::bytes))
    }
}

impl PartialEq for Leaf {
    fn eq(&self, other: &Self) -> bool {
        self.weight == other.weight
            && self.key() == other.key()
            && self.bytes() == other.bytes()
            && self.data() == other.data()
    }
}

impl Eq for Leaf {}

/// An item as a page's row holds it: a leaf, or a child page's key.
#[derive(Clone, Debug)]
pub enum Node {
    Leaf(Leaf),
    Page(Key),
}

/// One item of a page's row, with what its parent knows of it: for a level-0 page, its encoded
/// size (`bytes`), which groups pages without reading them, and its first leaf's key where its
/// key's position is anchored elsewhere (a page after the first of its group).
#[derive(Clone, Debug)]
pub struct Item {
    pub node: Node,
    pub digest: Option<[u8; 32]>,
    pub lvl: u8,
    pub weight: u64,
    pub leaves: u64,
    pub bytes: u64,
    pub first: Option<Span>,
    /// For a mark view's page, how far past the weight before it its stretches reach (`Slot`).
    pub reach: u64,
}

/// A stored page: one page's items, or a group of consecutive level-0 pages' (`blocks`, how many
/// items each holds; one page of every item when empty), their items in order.
#[derive(Clone)]
pub struct ViewPage {
    pub position: Position,
    pub items: Vec<Item>,
    pub blocks: Vec<usize>,
}

/// Leaves and pages hashed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hashes {
    pub leaves: u64,
    pub pages: u64,
}

#[derive(Clone, Debug)]
enum Held {
    Leaf(Leaf),
    Page(Arc<Block>),
    /// A page not read yet (`View::lazy`).
    Stub(Stub),
}

/// Page `nth` of a row not read yet, and the digest its parent claims for it: an item that
/// claims none is read at once, so a stub's digest is never taken from its leaves.
#[derive(Clone, Debug)]
struct Stub {
    row: Arc<Row>,
    nth: usize,
    digest: [u8; 32],
}

/// A stored row as the item naming it gives it: its key, and each page it holds with its
/// anchor and encoded size. It is read once, every clone holding it sharing what it read, so a
/// walk that steps into it fails (`Miss::Page`) until its owner reads it (`Unread::read`) and
/// walks again, in the original as in a copy.
#[derive(Debug)]
struct Row {
    key: Key,
    pages: Vec<(Span, u64)>,
    read: OnceLock<Vec<Arc<Block>>>,
}

/// A row a walk of a view read in part stepped into: its owner reads it and walks again.
#[derive(Clone, Debug)]
pub struct Unread(Arc<Row>);

impl Unread {
    /// Read the row, once.
    pub fn read(&self, nodes: &dyn Nodes) -> Result<(), Error> {
        self.0.fill(nodes)
    }
}

/// A subtree of a view as a version held it, read or not, which a text's rope stands for until
/// a walk steps into it (`Rope`): what it holds never changes, as an edit copies what it changes.
#[derive(Clone, Debug)]
pub struct Part {
    held: Held,
    container: u32,
}

/// What a part holds, in order: parts of its own with their weights, or leaves.
pub enum Piece {
    Part(Part, u64),
    Leaf(Leaf),
}

impl Part {
    /// Its children, its page read from `nodes` if it is not yet; without them, a page not read
    /// fails naming its row.
    pub fn open(&self, nodes: Option<&dyn Nodes>) -> Result<Vec<Piece>, Error> {
        let block = match &self.held {
            Held::Leaf(leaf) => return Ok(vec![Piece::Leaf(leaf.clone())]),
            Held::Page(block) => block,
            Held::Stub(stub) => {
                if let Some(nodes) = nodes {
                    stub.row.fill(nodes)?;
                }
                stub.unread(self.container)?
            }
        };
        Ok(block
            .slots
            .iter()
            .map(|slot| match &slot.held {
                Held::Leaf(leaf) => Piece::Leaf(leaf.clone()),
                held => Piece::Part(
                    Self {
                        held: held.clone(),
                        container: self.container,
                    },
                    slot.weight,
                ),
            })
            .collect())
    }
}

impl Row {
    fn block(&self, nth: usize) -> Option<&Arc<Block>> {
        self.read.get().and_then(|blocks| blocks.get(nth))
    }

    fn stored(&self, nth: usize) -> Stored {
        Stored {
            key: self.key.clone(),
            bytes: self.pages.get(nth).map_or_default(|page| page.1),
            group: self.pages.len(),
        }
    }

    fn anchor(&self, nth: usize) -> Span {
        self.pages
            .get(nth)
            .map_or_else(|| self.key.position.anchor.clone(), |page| page.0.clone())
    }

    /// Its pages from the row, their children stubs of rows of their own.
    fn fill(&self, nodes: &dyn Nodes) -> Result<(), Error> {
        if self.read.get().is_some() {
            return Ok(());
        }
        let page = nodes.read(&self.key)?;
        let page = page.view()?;
        let whole = [page.items.len()];
        let counts = if page.blocks.is_empty() {
            &whole[..]
        } else {
            &page.blocks[..]
        };
        if counts.len() != self.pages.len() {
            return Err(Error::mismatch(
                "a view row that its parent names otherwise",
            ));
        }
        let mut blocks = Vec::with_capacity(counts.len());
        let mut from = 0;
        for (nth, &count) in counts.iter().enumerate() {
            let items = page
                .items
                .get(from..from + count)
                .ok_or_else(|| Error::mismatch("a view row shorter than its blocks"))?;
            from += count;
            blocks.push(Arc::new(Block::new(
                self.key.position.level,
                self.anchor(nth),
                View::stubs(nodes, self.key.position.tree, items)?,
                Some(self.stored(nth)),
            )));
        }
        self.read
            .set(blocks)
            .map_err(|_| Error::mismatch("a view row read twice"))
    }
}

/// One item of a page in memory.
#[derive(Clone, Debug)]
struct Slot {
    held: Held,
    digest: Option<[u8; 32]>,
    lvl: u8,
    weight: u64,
    leaves: u64,
    /// How far past the weight before the item the leaves under it reach: a leaf its weight and
    /// its extent (`View::extent`), a page the furthest of its items. In a mark view, whose
    /// weights are where stretches start, it is where the furthest stretch under it ends, so a
    /// stab descends only into items that reach it (`View::stab`).
    reach: u64,
}

/// A page in memory: its level, the key of its first leaf (its position's anchor), its items,
/// and the stored page that holds it, none before it is written. Clones of a view share its pages,
/// so a persist sets a page's row only on a page its own tree holds alone (`Slot::page_mut`): a
/// row one persist writes is never named by a tree whose writes it is not staged with.
#[derive(Clone, Debug)]
struct Block {
    level: u8,
    anchor: Span,
    slots: Vec<Slot>,
    stored: Option<Stored>,
}

/// The stored page a page was last written in: its key (its own, or a level-0 page's group's),
/// its encoded size there, and how many pages that row holds.
#[derive(Clone, Debug)]
struct Stored {
    key: Key,
    bytes: u64,
    group: usize,
}

impl Block {
    fn new(level: u8, anchor: Span, slots: Vec<Slot>, stored: Option<Stored>) -> Self {
        Self {
            level,
            anchor,
            slots,
            stored,
        }
    }

    fn stored(&self) -> Option<Stored> {
        self.stored.clone()
    }
}

/// Level-0 pages of one stored row, and the row that still stands for them.
struct Group {
    /// Its pages, by their place among the level-1 page's items.
    members: Vec<usize>,
    kept: Option<Key>,
}

/// What a persist leaves: the rows level-0 pages left, retired unless a group still stands on
/// them, and the rows that stand.
#[derive(Default)]
struct Grouping {
    loose: Vec<Key>,
    stands: FxHashSet<Key>,
    /// A lean tree's leaves' data, by leaf key, from the rows read for it, and those rows.
    data: FxHashMap<Arc<[u8]>, Arc<[u8]>>,
    read: FxHashSet<Key>,
}

/// The items a view's walks step onto: a relaxed load and store, never a lock, so a view stays
/// `Sync`.
#[cfg(feature = "bench")]
#[derive(Debug, Default)]
struct Steps(AtomicU64);

#[cfg(feature = "bench")]
impl Steps {
    fn add(&self, count: u64) {
        self.0.fetch_add(count, Ordering::Relaxed);
    }
}

#[cfg(feature = "bench")]
impl Clone for Steps {
    fn clone(&self) -> Self {
        Self(AtomicU64::new(self.0.load(Ordering::Relaxed)))
    }
}

/// Whether a directory leaf's key names an entry a walk may read from its page again.
pub type Kept<'a> = &'a dyn Fn(&[u8]) -> bool;

/// One container's view tree, by the item naming its top page.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub container: u32,
    /// Which of the container's views this is: its content, or a rich text's marks.
    pub tree: Tree,
    top: Option<Slot>,
    /// Keys of rows the tree stopped holding, retired at the next persist.
    gone: Vec<Key>,
    /// Group rows a level-0 page left, retired by the next persist unless a group stands on them.
    loose: Vec<Key>,
    /// Subtrees not read that the tree stopped holding, whose rows the next persist reads to
    /// retire them.
    cut: Vec<Stub>,
    /// Pages not read standing in rows another version retired, which the next persist reads
    /// and writes again (`unshare`).
    forgotten: Vec<Stub>,
    /// Whether a lean tree's persist left a written page its leaves' data, for an entry on it a
    /// walk may read again: stripped once nothing waits.
    kept: bool,
    /// Items a stab, a placement, a search or a span stepped onto so far.
    #[cfg(feature = "bench")]
    steps: Steps,
}

impl Slot {
    fn leaf(leaf: Leaf, lvl: u8, tree: Tree) -> Self {
        Self {
            lvl,
            weight: leaf.weight,
            leaves: 1,
            digest: None,
            reach: leaf.weight + View::extent(tree, &leaf),
            held: Held::Leaf(leaf),
        }
    }

    /// The key of the first leaf under the item.
    fn first(&self) -> Span {
        match &self.held {
            Held::Leaf(leaf) => leaf.span(),
            Held::Page(block) => block.anchor.clone(),
            Held::Stub(stub) => stub.row.anchor(stub.nth),
        }
    }

    /// The level of the page it holds: none for a leaf.
    fn level(&self) -> Option<u8> {
        match &self.held {
            Held::Leaf(_) => None,
            Held::Page(block) => Some(block.level),
            Held::Stub(stub) => Some(stub.row.key.position.level),
        }
    }

    /// The page it holds, once read: none for a leaf or a page not read yet.
    fn read(&self) -> Option<&Arc<Block>> {
        match &self.held {
            Held::Leaf(_) => None,
            Held::Page(block) => Some(block),
            Held::Stub(stub) => stub.row.block(stub.nth),
        }
    }

    /// The page it holds; a page not read fails naming its row, and a leaf is no page.
    fn page(&self, container: u32) -> Result<&Arc<Block>, Error> {
        match &self.held {
            Held::Leaf(_) => Err(Error::mismatch("a view leaf where a page stands")),
            Held::Page(block) => Ok(block),
            Held::Stub(stub) => stub.unread(container),
        }
    }

    /// The page it holds, to change: a stub read becomes the page it read.
    fn page_mut(&mut self, container: u32) -> Result<&mut Block, Error> {
        if let Held::Stub(stub) = &self.held {
            let block = Arc::clone(stub.unread(container)?);
            self.held = Held::Page(block);
        }
        match &mut self.held {
            Held::Page(block) => Ok(Arc::make_mut(block)),
            _ => Err(Error::mismatch("a view leaf where a page stands")),
        }
    }

    /// The row the page it holds was last written in, if any.
    fn stored(&self) -> Option<Stored> {
        match &self.held {
            Held::Leaf(_) => None,
            Held::Page(block) => block.stored(),
            Held::Stub(stub) => stub
                .row
                .block(stub.nth)
                .map_or_else(|| Some(stub.row.stored(stub.nth)), |block| block.stored()),
        }
    }
}

impl Stub {
    /// The page read, or the row to read for it.
    fn unread(&self, container: u32) -> Result<&Arc<Block>, Error> {
        self.row
            .block(self.nth)
            .ok_or_else(|| Error::unreached(container, Miss::Page(Unread(Arc::clone(&self.row)))))
    }

    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.row, &other.row) && self.nth == other.nth
    }
}

/// A view as it stood before an edit (`View::mark`).
pub struct Mark {
    top: Option<Slot>,
    gone: usize,
    loose: usize,
    cut: usize,
}

/// What a stab keeps, and what it found.
/// A visitor of each key and data a directory entry's leaves hold.
pub type Entered<'a> = dyn FnMut(&[u8], Option<&[u8]>) -> Result<(), Error> + 'a;

type Stabbed<'a> = (
    &'a mut dyn FnMut(&Leaf) -> bool,
    &'a mut Vec<(u64, u64, Leaf)>,
);

/// A page's identity while it stands in the tree.
fn identity(block: &Arc<Block>) -> usize {
    Arc::as_ptr(block) as usize
}

impl View {
    #[must_use]
    pub const fn new(container: u32) -> Self {
        Self::of(container, Tree::View)
    }

    /// The container's view of kind `tree`.
    #[must_use]
    pub const fn of(container: u32, tree: Tree) -> Self {
        Self {
            container,
            tree,
            top: None,
            gone: Vec::new(),
            loose: Vec::new(),
            cut: Vec::new(),
            forgotten: Vec::new(),
            kept: false,
            #[cfg(feature = "bench")]
            steps: Steps(AtomicU64::new(0)),
        }
    }

    /// Items a stab, a placement, a search or a span stepped onto so far.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn steps(&self) -> u64 {
        self.steps.0.load(Ordering::Relaxed)
    }

    /// What an edit of its leaves changes, so [`Self::restore`] undoes it: an edit copies the
    /// pages it changes while another holds them, and only appends to its lists of rows.
    #[must_use]
    pub fn mark(&self) -> Mark {
        Mark {
            top: self.top.clone(),
            gone: self.gone.len(),
            loose: self.loose.len(),
            cut: self.cut.len(),
        }
    }

    /// The tree as it stood at `mark`, every edit since undone.
    pub fn restore(&mut self, mark: Mark) {
        self.top = mark.top;
        self.gone.truncate(mark.gone);
        self.loose.truncate(mark.loose);
        self.cut.truncate(mark.cut);
    }

    /// The whole tree as a part, and its weight: none when empty.
    #[must_use]
    pub fn part(&self) -> Option<(Part, u64)> {
        self.top.as_ref().map(|top| {
            (
                Part {
                    held: top.held.clone(),
                    container: self.container,
                },
                top.weight,
            )
        })
    }

    #[must_use]
    pub fn leaves(&self) -> u64 {
        self.top.as_ref().map_or_default(|top| top.leaves)
    }

    /// The heap the view holds beside its own size and the bytes its leaves carry: each leaf
    /// with `leaf` bytes of its own beside its slot, and the pages above them, one for about
    /// every `FAN` items of a level.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self, leaf: usize) -> usize {
        let leaves = usize::try_from(self.leaves()).unwrap_or(usize::MAX);
        let (mut pages, mut level) = (0, leaves);
        while level > 0 && self.top.is_some() {
            level = level.div_ceil(FAN);
            pages += level;
            if level == 1 {
                break;
            }
        }
        leaves * (size_of::<Slot>() + leaf)
            + pages * (size_of::<Slot>() + ARC + size_of::<Block>() + ARC)
    }

    /// The data bytes its leaves hold: in the pages it made or changed, and in the pages it read
    /// as their rows stand, a page not read holding none.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn resident(&self) -> (u64, u64) {
        let mut bytes = (0, 0);
        let mut stack: Vec<(&Slot, bool)> = self.top.iter().map(|top| (top, false)).collect();
        while let Some((slot, read)) = stack.pop() {
            if let Held::Leaf(leaf) = &slot.held {
                let data = leaf.data().map_or_default(|data| data.len() as u64);
                if read {
                    bytes.1 += data;
                } else {
                    bytes.0 += data;
                }
            }
            let read = read || matches!(slot.held, Held::Stub(_));
            if let Some(block) = slot.read() {
                stack.extend(block.slots.iter().map(|slot| (slot, read)));
            }
        }
        bytes
    }

    #[must_use]
    pub fn weight(&self) -> u64 {
        self.top.as_ref().map_or_default(|top| top.weight)
    }

    /// The top page's level, one less than the tree's height.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn height(&self) -> u8 {
        self.top
            .as_ref()
            .and_then(Slot::level)
            .map_or_default(|level| level + 1)
    }

    /// A leaf's level: its key's, or for a directory, which nothing hashes into a root, its key's
    /// sized by its bytes, so the directory's pages close about every `BUDGET` bytes however large
    /// its entries are (`Digest::sized`).
    fn level(tree: Tree, leaf: &Leaf) -> u8 {
        if tree != Tree::Directory {
            return Digest::level(leaf.key());
        }
        let bytes = leaf.key().len() + leaf.data().map_or_default(<[u8]>::len);
        Digest::sized(leaf.key(), u64::try_from(bytes).unwrap_or(u64::MAX), BUDGET)
    }

    fn position(&self, level: u8, anchor: &Span) -> Position {
        Position {
            tree: self.tree,
            container: self.container,
            level,
            anchor: anchor.clone(),
        }
    }

    /// The leaf holding weight `at`: its index, the weight before it, and the leaf.
    pub fn locate(&self, at: u64) -> Result<Option<(u64, u64, Leaf)>, Error> {
        let Some(top) = &self.top else {
            return Ok(None);
        };
        if at >= top.weight {
            return Ok(None);
        }
        let mut slot = top;
        let mut index = 0u64;
        let mut before = 0u64;
        loop {
            if let Held::Leaf(leaf) = &slot.held {
                return Ok(Some((index, before, leaf.clone())));
            }
            let mut next = None;
            for child in &slot.page(self.container)?.slots {
                if at < before + child.weight {
                    next = Some(child);
                    break;
                }
                before += child.weight;
                index += child.leaves;
            }
            slot = next.ok_or_else(|| Error::mismatch("a view page short of its weight"))?;
        }
    }

    /// The leaf at `index`, and the weight before it.
    pub fn leaf(&self, index: u64) -> Result<Option<(u64, Leaf)>, Error> {
        let Some(top) = &self.top else {
            return Ok(None);
        };
        if index >= top.leaves {
            return Ok(None);
        }
        let mut slot = top;
        let mut left = index;
        let mut before = 0u64;
        loop {
            if let Held::Leaf(leaf) = &slot.held {
                return Ok(Some((before, leaf.clone())));
            }
            let mut next = None;
            for child in &slot.page(self.container)?.slots {
                if left < child.leaves {
                    next = Some(child);
                    break;
                }
                left -= child.leaves;
                before += child.weight;
            }
            slot = next.ok_or_else(|| Error::mismatch("a view page short of its leaves"))?;
        }
    }

    /// Leaves `from..to`, and the weight before them.
    pub fn span(&self, from: u64, to: u64) -> Result<(u64, Vec<Leaf>), Error> {
        let mut out = Vec::new();
        if from >= to {
            return Ok((0, out));
        }
        let (mut block, mut at, mut weight) = self.page_at(0, from)?;
        let mut before = None;
        loop {
            for slot in &block.slots {
                if at >= to {
                    break;
                }
                #[cfg(feature = "bench")]
                self.steps.add(1);
                if at >= from
                    && let Held::Leaf(leaf) = &slot.held
                {
                    before.get_or_insert(weight);
                    out.push(leaf.clone());
                }
                at += slot.leaves;
                weight += slot.weight;
            }
            if at >= to || at >= self.leaves() {
                break;
            }
            let (next, start, held) = self.page_at(0, at)?;
            if start != at {
                return Err(Error::mismatch("view pages that do not tile their level"));
            }
            block = next;
            weight = held;
        }
        Ok((before.unwrap_or(weight), out))
    }

    /// The leaves from `from` on, in order, until `each` answers false: each page entered at the
    /// leaf it starts from, none ahead of it stepped onto.
    pub fn walk(
        &self,
        from: u64,
        each: &mut dyn FnMut(&Leaf) -> Result<bool, Error>,
    ) -> Result<(), Error> {
        let mut at = from;
        while at < self.leaves() {
            let (block, start, _) = self.page_at(0, at)?;
            let rest = usize::try_from(at - start)
                .ok()
                .and_then(|skip| block.slots.get(skip..))
                .filter(|rest| !rest.is_empty())
                .ok_or_else(|| Error::mismatch("view pages that do not tile their level"))?;
            for slot in rest {
                #[cfg(feature = "bench")]
                self.steps.add(1);
                let Held::Leaf(leaf) = &slot.held else {
                    return Err(Error::mismatch("a leaf page holding a page"));
                };
                if !each(leaf)? {
                    return Ok(());
                }
                at += 1;
            }
        }
        Ok(())
    }

    /// The level-`level` page holding leaf `leaf` (the last page for the leaf past the end), the
    /// index of its first leaf and the weight before it.
    fn page_at(&self, level: u8, leaf: u64) -> Result<(Arc<Block>, u64, u64), Error> {
        let top = self
            .top
            .as_ref()
            .ok_or_else(|| Error::mismatch("a view with no page"))?;
        let mut block = Arc::clone(top.page(self.container)?);
        let mut start = 0u64;
        let mut weight = 0u64;
        loop {
            if block.level == level {
                return Ok((block, start, weight));
            }
            let count = block.slots.len();
            let mut next = None;
            for (index, child) in block.slots.iter().enumerate() {
                if leaf < start + child.leaves || index + 1 == count {
                    next = Some(child);
                    break;
                }
                start += child.leaves;
                weight += child.weight;
            }
            block = match next {
                Some(child) if !matches!(child.held, Held::Leaf(_)) => {
                    Arc::clone(child.page(self.container)?)
                }
                _ => return Err(Error::mismatch("a view page level out of order")),
            };
        }
    }

    /// The index of the first leaf of the level-`level` page holding leaf `leaf`, and the weight
    /// before it.
    fn locate_page(&self, level: u8, leaf: u64) -> Result<(u64, u64), Error> {
        let (_, start, weight) = self.page_at(level, leaf)?;
        Ok((start, weight))
    }

    /// The items of the level-`level` page holding leaf `leaf`, moved out of the tree (its row
    /// retired), and the page's identity. The pages above it stay as they are, to be replaced by
    /// the level above.
    fn take(&mut self, level: u8, leaf: u64) -> Result<(Vec<Slot>, usize), Error> {
        let container = self.container;
        let top = self
            .top
            .as_mut()
            .ok_or_else(|| Error::mismatch("a view with no page"))?;
        let mut block = top.page_mut(container)?;
        let mut start = 0u64;
        while block.level != level {
            let count = block.slots.len();
            let mut index = count.saturating_sub(1);
            for (at, child) in block.slots.iter().enumerate() {
                if leaf < start + child.leaves || at + 1 == count {
                    index = at;
                    break;
                }
                start += child.leaves;
            }
            block = block.slots[index].page_mut(container)?;
        }
        let id = std::ptr::from_ref::<Block>(block) as usize;
        let stored = block.stored();
        let slots = std::mem::take(&mut block.slots);
        if let Some(stored) = stored {
            if level == 0 {
                self.loose.push(stored.key);
            } else {
                self.gone.push(stored.key);
            }
        }
        Ok((slots, id))
    }

    /// The index of the first leaf `before` is false for, `before` being true for every leaf ahead
    /// of those it is false for: one descent, each page's items told apart by their first leaf's
    /// key, so it reads one page a level.
    pub fn search(
        &self,
        before: &mut dyn FnMut(&[u8]) -> Result<bool, Error>,
    ) -> Result<u64, Error> {
        let Some(mut slot) = self.top.as_ref() else {
            return Ok(0);
        };
        let mut index = 0;
        loop {
            if let Held::Leaf(leaf) = &slot.held {
                #[cfg(feature = "bench")]
                self.steps.add(1);
                return Ok(if before(leaf.key())? {
                    index + 1
                } else {
                    index
                });
            }
            let slots = &slot.page(self.container)?.slots;
            let (mut low, mut high) = (0, slots.len());
            while low < high {
                let middle = low + (high - low) / 2;
                #[cfg(feature = "bench")]
                self.steps.add(1);
                if before(&slots[middle].first())? {
                    low = middle + 1;
                } else {
                    high = middle;
                }
            }
            if low == 0 {
                return Ok(index);
            }
            index += slots[..low - 1]
                .iter()
                .map(|child| child.leaves)
                .sum::<u64>();
            slot = &slots[low - 1];
        }
    }

    /// Apply `edits`, each leaves `from..to` replaced by its leaf if any, in order and apart: the
    /// edits that meet one level-0 page are one replace of the leaves from the first of them to
    /// the last, so each page is rewritten once however many of them it takes. Answers the leaves
    /// they took out.
    pub fn rewrite(
        &mut self,
        mut edits: Vec<(u64, u64, Option<Leaf>)>,
    ) -> Result<Vec<Leaf>, Error> {
        let mut groups: Vec<usize> = Vec::new();
        let mut end = 0;
        for (at, (from, to, _)) in edits.iter().enumerate() {
            if groups.is_empty() || *from > end {
                groups.push(at);
                end = self.ends(*from)?;
            }
            end = end.max(self.ends(to.saturating_sub(1).max(*from))?);
        }
        let mut took = Vec::new();
        for &first in groups.iter().rev() {
            let from = edits.get(first).map_or_default(|edit| edit.0);
            let to = edits[first..].iter().fold(from, |to, edit| to.max(edit.1));
            let mut left = to - from;
            let mut held = Vec::with_capacity(usize::try_from(left).unwrap_or_default());
            if left > 0 {
                self.walk(from, &mut |leaf| {
                    held.push(leaf.clone());
                    left -= 1;
                    Ok(left > 0)
                })?;
            }
            let mut held = held.into_iter();
            let mut out = Vec::with_capacity(held.len() + edits.len() - first);
            let mut cursor = from;
            for (start, end, leaf) in edits.drain(first..) {
                while cursor < start {
                    out.extend(held.next());
                    cursor += 1;
                }
                while cursor < end {
                    took.extend(held.next());
                    cursor += 1;
                }
                out.extend(leaf);
            }
            out.extend(held);
            self.replace(from, to, out)?;
        }
        Ok(took)
    }

    /// The index past the last leaf of the level-0 page holding leaf `leaf`: none past an empty
    /// view.
    fn ends(&self, leaf: u64) -> Result<u64, Error> {
        if self.top.as_ref().is_none_or(|top| top.level().is_none()) {
            return Ok(0);
        }
        let (block, start, _) = self.page_at(0, leaf)?;
        Ok(start + u64::try_from(block.slots.len()).unwrap_or(u64::MAX))
    }

    /// Replace leaves `from..to` by `leaves`. Nothing is hashed here: the pages it makes carry
    /// no digest until a root is read (`digest`), which hashes each of them once.
    pub fn replace(&mut self, from: u64, to: u64, mut leaves: Vec<Leaf>) -> Result<(), Error> {
        if to == from + 1
            && leaves.len() == 1
            && let Some(leaf) = leaves.pop()
        {
            match self.update(from, leaf)? {
                None => return Ok(()),
                Some(leaf) => leaves.push(leaf),
            }
        }
        let tree = self.tree;
        let slots: Vec<Slot> = leaves
            .into_iter()
            .map(|leaf| {
                let lvl = Self::level(tree, &leaf);
                Slot::leaf(leaf, lvl, tree)
            })
            .collect();
        self.splice(from, to, slots)
    }

    /// Replace leaves `from..to` by `slots`, each its leaf with its level.
    fn splice(&mut self, from: u64, to: u64, mut slots: Vec<Slot>) -> Result<(), Error> {
        let old = self.top.as_ref().and_then(Slot::level);
        let total = self.leaves();
        let (mut low, mut high) = (from, to);
        let mut level = 0u8;
        let mut below: Vec<usize> = Vec::new();
        loop {
            let mut taken = Vec::new();
            let (region, start, end) = if old.is_some_and(|top| level <= top) {
                self.region(
                    level,
                    (low, high),
                    std::mem::take(&mut slots),
                    &below,
                    &mut taken,
                )?
            } else {
                (std::mem::take(&mut slots), 0, total)
            };
            let whole = start == 0 && end >= total;
            if region.is_empty() && whole {
                self.abandon(level, &taken);
                self.top = None;
                return Ok(());
            }
            let closed = region.iter().filter(|slot| slot.lvl > level).count();
            // Each page takes its items into a vector of its own size: a page cut off the front
            // of the region would keep the region's whole capacity, and a level of them would
            // hold the square of its items.
            let mut pages = Vec::with_capacity(closed + 1);
            let mut items = region.into_iter();
            while !items.as_slice().is_empty() {
                let size = items
                    .as_slice()
                    .iter()
                    .position(|slot| slot.lvl > level)
                    .map_or_else(|| items.len(), |at| at + 1);
                pages.push(Self::page(level, items.by_ref().take(size).collect()));
            }
            if whole && closed == 0 {
                self.abandon(level, &taken);
                self.top = pages.pop();
                return Ok(());
            }
            slots = pages;
            low = start;
            high = end;
            below = taken;
            level += 1;
        }
    }

    /// Leaf `index` replaced in place by `leaf` of the same key, which draws the same level, so
    /// every page keeps its bounds: only the pages on its path change, and they leave their rows
    /// as `take` leaves them. Answers `leaf` back when its key differs.
    fn update(&mut self, index: u64, leaf: Leaf) -> Result<Option<Leaf>, Error> {
        let Some(top) = &self.top else {
            return Ok(Some(leaf));
        };
        if index >= top.leaves {
            return Ok(Some(leaf));
        }
        let mut slot = top;
        let mut left = index;
        let (old, lvl) = loop {
            match &slot.held {
                Held::Leaf(held) if held.key() == leaf.key() => break (held.weight, slot.lvl),
                Held::Leaf(_) => return Ok(Some(leaf)),
                _ => {
                    let mut next = None;
                    for child in &slot.page(self.container)?.slots {
                        if left < child.leaves {
                            next = Some(child);
                            break;
                        }
                        left -= child.leaves;
                    }
                    slot =
                        next.ok_or_else(|| Error::mismatch("a view page short of its leaves"))?;
                }
            }
        };
        // A directory's leaf takes a level its bytes size, which a new value can change.
        if Self::level(self.tree, &leaf) != lvl {
            return Ok(Some(leaf));
        }
        let (mut gone, mut loose) = (Vec::new(), Vec::new());
        let container = self.container;
        let Some(mut slot) = self.top.as_mut() else {
            return Ok(Some(leaf));
        };
        let mut left = index;
        loop {
            slot.digest = None;
            slot.weight = slot.weight - old + leaf.weight;
            if let Held::Leaf(held) = &mut slot.held {
                *held = leaf;
                break;
            }
            let block = slot.page_mut(container)?;
            let stored = block.stored.take();
            if let Some(stored) = stored {
                if block.level == 0 {
                    loose.push(stored.key);
                } else {
                    gone.push(stored.key);
                }
            }
            let mut next = 0;
            for (at, child) in block.slots.iter().enumerate() {
                if left < child.leaves {
                    next = at;
                    break;
                }
                left -= child.leaves;
            }
            slot = &mut block.slots[next];
        }
        self.loose.append(&mut loose);
        self.gone.append(&mut gone);
        if let Some(top) = self.top.as_mut() {
            Self::refit(top, index, container, self.tree)?;
        }
        Ok(None)
    }

    /// The reach of each item on the path to leaf `index`, whose weight changed, taken again.
    fn refit(slot: &mut Slot, index: u64, container: u32, tree: Tree) -> Result<(), Error> {
        if let Held::Leaf(leaf) = &slot.held {
            slot.reach = leaf.weight + Self::extent(tree, leaf);
            return Ok(());
        }
        let block = slot.page_mut(container)?;
        let mut left = index;
        let mut next = 0;
        for (at, child) in block.slots.iter().enumerate() {
            if left < child.leaves {
                next = at;
                break;
            }
            left -= child.leaves;
        }
        if let Some(child) = block.slots.get_mut(next) {
            Self::refit(child, left, container, tree)?;
        }
        let reach = Self::reach(&block.slots);
        slot.reach = reach;
        Ok(())
    }

    /// The old tree's pages above `level`, which a tree that now tops out at `level` drops, and
    /// each page of `level` under them that the edit did not take, whole.
    fn abandon(&mut self, level: u8, taken: &[usize]) {
        let Some(top) = self.top.as_ref().and_then(Slot::read) else {
            return;
        };
        if top.level <= level {
            return;
        }
        let mut stack = vec![Arc::clone(top)];
        while let Some(block) = stack.pop() {
            if block.level == level {
                if !taken.contains(&identity(&block)) {
                    self.drop_tree(&block);
                }
                continue;
            }
            self.leave(&block);
            for slot in &block.slots {
                match &slot.held {
                    Held::Page(child) => stack.push(Arc::clone(child)),
                    Held::Stub(stub) => match stub.row.block(stub.nth) {
                        Some(child) => stack.push(Arc::clone(child)),
                        None => self.cut.push(stub.clone()),
                    },
                    Held::Leaf(_) => {}
                }
            }
        }
    }

    /// A page the tree stops holding: its row is retired once written. A level-0 page's row is
    /// its group's, which the persist that regroups its siblings retires unless a group still
    /// stands on it.
    fn leave(&mut self, block: &Block) {
        if let Some(stored) = block.stored() {
            if block.level == 0 {
                self.loose.push(stored.key);
            } else {
                self.gone.push(stored.key);
            }
        }
    }

    /// A subtree the tree stops holding, every row of it retired.
    fn drop_tree(&mut self, block: &Arc<Block>) {
        let mut stack = vec![Arc::clone(block)];
        while let Some(block) = stack.pop() {
            if block.stored().is_none() {
                continue;
            }
            self.leave(&block);
            for slot in &block.slots {
                self.drop_held(&slot.held, &mut stack);
            }
        }
    }

    /// A child the tree stops holding: a page read goes on `stack`, one not read is cut, its rows
    /// read by the next persist to retire them.
    fn drop_held(&mut self, held: &Held, stack: &mut Vec<Arc<Block>>) {
        match held {
            Held::Page(child) => stack.push(Arc::clone(child)),
            Held::Stub(stub) => match stub.row.block(stub.nth) {
                Some(child) => stack.push(Arc::clone(child)),
                None => self.cut.push(stub.clone()),
            },
            Held::Leaf(_) => {}
        }
    }

    fn region(
        &mut self,
        level: u8,
        (low, high): (u64, u64),
        mut slots: Vec<Slot>,
        below: &[usize],
        taken: &mut Vec<usize>,
    ) -> Result<(Vec<Slot>, u64, u64), Error> {
        let total = self.leaves();
        let (start, _) = self.locate_page(level, low)?;
        let mut region: Vec<Slot> = Vec::new();
        let mut at = start;
        let mut placed = false;
        let mut next = low;
        loop {
            let (mut held, id) = self.take(level, next)?;
            taken.push(id);
            // The items of this page that fall in the replaced leaves, and where the new go.
            let mut cut = (held.len(), held.len());
            let mut put = held.len();
            let mut offset = at;
            for (index, slot) in held.iter().enumerate() {
                let end = offset + slot.leaves;
                if offset >= low && put == held.len() {
                    put = index;
                }
                if offset >= low && end <= high && offset < high {
                    cut.0 = cut.0.min(index);
                    cut.1 = index + 1;
                }
                offset = end;
            }
            at = offset;
            let new = if placed || (put == held.len() && at < low) {
                Vec::new()
            } else {
                placed = true;
                std::mem::take(&mut slots)
            };
            let gone = cut.1.saturating_sub(cut.0);
            let put = if gone > 0 { cut.0 } else { put };
            // A child page the level below did not take was skipped whole: its subtree leaves.
            for slot in held.splice(put..put + gone, new) {
                match &slot.held {
                    Held::Page(child) if below.contains(&identity(child)) => {}
                    held => {
                        let mut stack = Vec::new();
                        self.drop_held(held, &mut stack);
                        if let Some(child) = stack.pop() {
                            self.drop_tree(&child);
                        }
                    }
                }
            }
            if region.is_empty() {
                region = held;
            } else {
                region.append(&mut held);
            }
            if !placed && at >= low {
                region.append(&mut slots);
                placed = true;
            }
            let closes = region.last().is_some_and(|slot| slot.lvl > level);
            if at >= total || (at >= high && closes) {
                break;
            }
            // Pages wholly inside the replaced leaves leave whole: the walk goes on from the one
            // holding the last of them, and the level above retires the rest.
            let target = if at < high { (high - 1).max(at) } else { at };
            let (next_start, _) = self.locate_page(level, target)?;
            if next_start < at || (target == at && next_start != at) {
                return Err(Error::mismatch("view pages that do not tile their level"));
            }
            at = next_start;
            next = target;
        }
        Ok((region, start, at))
    }

    fn page(level: u8, slots: Vec<Slot>) -> Slot {
        let lvl = slots.last().map_or_default(|slot| slot.lvl);
        let weight = slots.iter().map(|slot| slot.weight).sum();
        let leaves = slots.iter().map(|slot| slot.leaves).sum();
        let anchor = slots.first().map_or_else(Span::default, Slot::first);
        let reach = Self::reach(&slots);
        Slot {
            held: Held::Page(Arc::new(Block::new(level, anchor, slots, None))),
            digest: None,
            lvl,
            weight,
            leaves,
            reach,
        }
    }

    /// How far past the weight before them `slots`, in order, reach.
    fn reach(slots: &[Slot]) -> u64 {
        let mut before = 0;
        let mut reach = 0;
        for slot in slots {
            reach = reach.max(before + slot.reach);
            before += slot.weight;
        }
        reach
    }

    /// The scalars a leaf covers past where it starts: a mark view's leaf's stretch's length,
    /// `u64(len)` after its tag and its two scalars (`v2/marks.rs`); no other tree's leaf covers
    /// any.
    #[must_use]
    pub fn extent(tree: Tree, leaf: &Leaf) -> u64 {
        if tree != Tree::Marks {
            return 0;
        }
        leaf.bytes()
            .get(1 + 2 * ID..9 + 2 * ID)
            .and_then(|len| <[u8; 8]>::try_from(len).ok())
            .map_or_default(u64::from_be_bytes)
    }

    /// A mark view's leaves meeting `low..high` that `keep` keeps, each with its index and where
    /// it starts: those starting before `high` that reach past `low`, read off each item's weight
    /// and reach, so it reads only the pages on the paths to them and to the items it steps over.
    pub fn stab(
        &self,
        (low, high): (u64, u64),
        keep: &mut dyn FnMut(&Leaf) -> bool,
    ) -> Result<Vec<(u64, u64, Leaf)>, Error> {
        let mut out = Vec::new();
        if let Some(top) = &self.top {
            self.stabbed(top, (0, 0), (low, high), &mut (keep, &mut out))?;
        }
        Ok(out)
    }

    fn stabbed(
        &self,
        slot: &Slot,
        (index, before): (u64, u64),
        (low, high): (u64, u64),
        out: &mut Stabbed<'_>,
    ) -> Result<(), Error> {
        #[cfg(feature = "bench")]
        self.steps.add(1);
        if before >= high || before + slot.reach <= low {
            return Ok(());
        }
        if let Held::Leaf(leaf) = &slot.held {
            let start = before + slot.weight;
            if start < high && (out.0)(leaf) {
                out.1.push((index, start, leaf.clone()));
            }
            return Ok(());
        }
        let (mut index, mut before) = (index, before);
        for child in &slot.page(self.container)?.slots {
            if before >= high {
                break;
            }
            self.stabbed(child, (index, before), (low, high), out)?;
            index += child.leaves;
            before += child.weight;
        }
        Ok(())
    }

    /// The index of a mark view's first leaf at or after one starting at `start` and keyed `key`,
    /// by start and then by key. A leaf's key begins with the scalar it starts on, so a page's
    /// anchor tells whether its first leaf starts at `start` without reading it: a page is read
    /// only where its first leaf may come before and its last at or after, about one path.
    pub fn place(&self, start: u64, key: &[u8]) -> Result<u64, Error> {
        let Some(top) = &self.top else {
            return Ok(0);
        };
        Ok(self
            .placed(std::slice::from_ref(top), 0, start, key)?
            .unwrap_or(top.leaves))
    }

    /// Where among `slots`, the weight before them `before`, the leaf at (`start`, `key`) goes:
    /// none when after every one of them.
    fn placed(
        &self,
        slots: &[Slot],
        mut before: u64,
        start: u64,
        key: &[u8],
    ) -> Result<Option<u64>, Error> {
        let scalar = key.get(..ID);
        let mut index = 0;
        for slot in slots {
            #[cfg(feature = "bench")]
            self.steps.add(1);
            let last = before + slot.weight;
            if last >= start {
                if let Held::Leaf(leaf) = &slot.held {
                    if last > start || leaf.key() >= key {
                        return Ok(Some(index));
                    }
                } else {
                    let anchor = slot.first();
                    if scalar.is_some() && anchor.get(..ID) == scalar {
                        if *anchor >= *key {
                            return Ok(Some(index));
                        }
                    } else if before >= start {
                        return Ok(Some(index));
                    }
                    let page = slot.page(self.container)?;
                    if let Some(at) = self.placed(&page.slots, before, start, key)? {
                        return Ok(Some(index + at));
                    }
                }
            }
            index += slot.leaves;
            before = last;
        }
        Ok(None)
    }

    /// `slot`'s digest, hashing the leaves and pages under it that lack theirs.
    fn fill(slot: &mut Slot, hashes: &mut Hashes) -> [u8; 32] {
        if let Some(digest) = slot.digest {
            return digest;
        }
        let digest = match &mut slot.held {
            Held::Leaf(leaf) => {
                hashes.leaves += 1;
                Digest::leaf(leaf.bytes())
            }
            Held::Stub(stub) => stub.digest,
            Held::Page(block) => {
                let block = Arc::make_mut(block);
                let mut digests = Vec::with_capacity(block.slots.len());
                for child in &mut block.slots {
                    digests.push(Self::fill(child, hashes));
                }
                hashes.pages += 1;
                Digest::page(block.level, &digests)
            }
        };
        slot.digest = Some(digest);
        digest
    }

    /// Forgets every digest the view holds, so the next [`Self::digest`] hashes what it holds
    /// rather than what the pages it was loaded from claimed: an installed snapshot's root is
    /// checked against its content. A page not read keeps the digest its parent claims.
    pub fn rehash(&mut self) {
        fn forget(slot: &mut Slot) {
            if let Held::Stub(_) = slot.held {
                return;
            }
            slot.digest = None;
            if let Held::Page(block) = &mut slot.held {
                for child in &mut Arc::make_mut(block).slots {
                    forget(child);
                }
            }
        }
        if let Some(top) = &mut self.top {
            forget(top);
        }
    }

    /// The tree digest, `tree(L)`, hashing whatever is not yet hashed.
    pub fn digest(&mut self, hashes: &mut Hashes) -> [u8; 32] {
        let Some(top) = &mut self.top else {
            return Digest::tree(None);
        };
        let digest = Self::fill(top, hashes);
        Digest::tree(Some((digest, top.level().unwrap_or(0))))
    }

    /// Each leaf in order, visited where it stands: of a view read in part, the leaves read.
    pub fn each(&self, each: &mut dyn FnMut(&Leaf)) {
        fn visit(slot: &Slot, each: &mut dyn FnMut(&Leaf)) {
            if let Held::Leaf(leaf) = &slot.held {
                each(leaf);
            }
            for slot in slot.read().iter().flat_map(|block| &block.slots) {
                visit(slot, each);
            }
        }
        if let Some(top) = &self.top {
            visit(top, each);
        }
    }

    /// Read every page not read yet, in place, every clone sharing what it read: a whole-value
    /// read of a view opened at its top (`lazy`).
    pub fn read(&self, nodes: &dyn Nodes) -> Result<(), Error> {
        let mut stack: Vec<&Slot> = self.top.iter().collect();
        while let Some(slot) = stack.pop() {
            if let Held::Stub(stub) = &slot.held {
                stub.row.fill(nodes)?;
            }
            if let Some(block) = slot.read() {
                stack.extend(&block.slots);
            }
        }
        Ok(())
    }

    /// Every leaf in order: a whole-value read, of a view read in part the leaves read.
    #[must_use]
    pub fn all(&self) -> Vec<Leaf> {
        let mut out = Vec::new();
        let mut stack: Vec<&Slot> = self.top.iter().collect();
        while let Some(slot) = stack.pop() {
            if let Held::Leaf(leaf) = &slot.held {
                out.push(leaf.clone());
            }
            if let Some(block) = slot.read() {
                stack.extend(block.slots.iter().rev());
            }
        }
        out
    }

    /// Write every page made since the last persist as a row at the store's version (each
    /// hashed first), consecutive level-0 pages grouped into rows of about `BUDGET` bytes, and
    /// retire the rows the tree stopped holding: the top item as a parent would name it.
    pub fn persist(
        &mut self,
        nodes: &mut dyn Nodes,
        hashes: &mut Hashes,
    ) -> Result<Option<Item>, Error> {
        self.persist_as(nodes, hashes, None)
    }

    /// [`Self::persist`], a lean tree's written page keeping its leaves' data while one of its
    /// leaves' keys is one `waiting` names: a directory entry still waiting, unrestored, is read
    /// from there again. With none waiting, every page a persist kept so is stripped
    /// (docs/engineering/size.yaml, Resident).
    pub fn persist_as(
        &mut self,
        nodes: &mut dyn Nodes,
        hashes: &mut Hashes,
        waiting: Option<Kept<'_>>,
    ) -> Result<Option<Item>, Error> {
        // Every row it needs is read before any leaves its list, so a read that fails leaves
        // them to the next persist.
        for stub in self.cut.iter().chain(&self.forgotten) {
            stub.row.fill(&*nodes)?;
        }
        while let Some(stub) = self.cut.pop() {
            let block = Arc::clone(stub.unread(self.container)?);
            self.drop_tree(&block);
        }
        let forgotten = std::mem::take(&mut self.forgotten);
        if !forgotten.is_empty() {
            let container = self.container;
            if let Some(top) = &mut self.top {
                Self::recall(top, &forgotten, &*nodes, container, &mut self.loose)?;
            }
        }
        for key in std::mem::take(&mut self.gone) {
            nodes.retire(&key)?;
        }
        self.digest(hashes);
        let mut grouping = Grouping {
            loose: std::mem::take(&mut self.loose),
            stands: FxHashSet::default(),
            data: FxHashMap::default(),
            read: FxHashSet::default(),
        };
        if self.lean() {
            self.hydrate(nodes, &mut grouping)?;
        }
        let mut held = self.top.take();
        let top = held
            .as_mut()
            .map(|top| self.store(nodes, top, &mut grouping))
            .transpose();
        self.top = held;
        let top = top?;
        if let Some(Item {
            node: Node::Page(key),
            ..
        }) = &top
            && let (true, Some(top)) = (self.lean(), &mut self.top)
        {
            if let Some(waiting) = waiting {
                self.kept |= Self::strip(top, Some(key.version), waiting)?;
            } else {
                let written = (!self.kept).then_some(key.version);
                Self::strip(top, written, &|_| false)?;
                self.kept = false;
            }
        }
        let mut seen = FxHashSet::default();
        for key in grouping.loose {
            if !grouping.stands.contains(&key) && seen.insert(key.clone()) {
                nodes.retire(&key)?;
            }
        }
        Ok(top)
    }

    /// Read each of the `forgotten` pages under the pages written nowhere above them and copy it,
    /// written nowhere too, its row left (`unshare`).
    fn recall(
        slot: &mut Slot,
        forgotten: &[Stub],
        nodes: &dyn Nodes,
        container: u32,
        loose: &mut Vec<Key>,
    ) -> Result<(), Error> {
        match &slot.held {
            Held::Stub(stub) if forgotten.iter().any(|held| held.same(stub)) => {
                stub.row.fill(nodes)?;
                let block = slot.page_mut(container)?;
                let stored = block.stored.take();
                loose.extend(stored.map(|stored| stored.key));
            }
            Held::Page(block) if block.stored().is_none() && block.level > 0 => {
                for child in &mut slot.page_mut(container)?.slots {
                    Self::recall(child, forgotten, nodes, container, loose)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Copy every page standing in a row `gone` names, and the pages above it, written nowhere,
    /// so the next persist writes them: a version sharing rows another version retired stops
    /// reading them. A lean tree reads its leaves' data back from those rows (`loose`). Answers
    /// whether it copied any.
    pub fn unshare(&mut self, gone: &dyn Fn(&Key) -> bool) -> bool {
        fn reaches(block: &Block, gone: &dyn Fn(&Key) -> bool) -> bool {
            block.stored().is_some_and(|stored| gone(&stored.key))
                || (block.level > 0
                    && block
                        .slots
                        .iter()
                        .any(|slot| match (slot.read(), &slot.held) {
                            (Some(block), _) => reaches(block, gone),
                            (None, Held::Stub(stub)) => gone(&stub.row.key),
                            (None, _) => false,
                        }))
        }
        fn walk(
            slot: &mut Slot,
            gone: &dyn Fn(&Key) -> bool,
            (loose, forgotten): (&mut Vec<Key>, &mut Vec<Stub>),
        ) {
            match (slot.read(), &slot.held) {
                (Some(block), _) if reaches(block, gone) => {}
                // A page not read in a row another version retired is read and copied by the
                // next persist, which reads it while the row still stands.
                (None, Held::Stub(stub)) if gone(&stub.row.key) => {
                    forgotten.push(stub.clone());
                    return;
                }
                _ => return,
            }
            if let Held::Stub(stub) = &slot.held
                && let Some(block) = stub.row.block(stub.nth)
            {
                slot.held = Held::Page(Arc::clone(block));
            }
            let Held::Page(block) = &mut slot.held else {
                return;
            };
            let block = Arc::make_mut(block);
            let stored = block.stored.take();
            if let Some(stored) = stored {
                loose.push(stored.key);
            }
            if block.level > 0 {
                for child in &mut block.slots {
                    walk(child, gone, (&mut *loose, &mut *forgotten));
                }
            }
        }
        let Some(top) = &mut self.top else {
            return false;
        };
        let hit = match (top.read(), &top.held) {
            (Some(block), _) => reaches(block, gone),
            (None, Held::Stub(stub)) => gone(&stub.row.key),
            (None, _) => false,
        };
        if !hit {
            return false;
        }
        walk(top, gone, (&mut self.loose, &mut self.forgotten));
        true
    }

    /// The tree as a directory entry holds it in place of its pages: `opt(digest) count leaf*`,
    /// its top page's digest and its leaves packed as a page packs them. Its pages are a function
    /// of its leaves, so `read_leaves` builds them again, and the digest spares hashing them.
    pub fn write_leaves(&mut self, out: &mut value::Writer, hashes: &mut Hashes) {
        self.digest(hashes);
        let digest = match &self.top {
            Some(Slot {
                held: Held::Leaf(_),
                ..
            })
            | None => None,
            Some(top) => top.digest,
        };
        out.option(digest.as_ref(), &mut |out, digest| out.raw(digest));
        let mut leaves: Vec<(&Leaf, u8)> = Vec::new();
        let mut stack: Vec<&Slot> = self.top.iter().collect();
        while let Some(slot) = stack.pop() {
            if let Held::Leaf(leaf) = &slot.held {
                leaves.push((leaf, slot.lvl));
            }
            if let Some(block) = slot.read() {
                stack.extend(block.slots.iter().rev());
            }
        }
        ViewPage::write_leaves(out, &leaves);
    }

    /// Each key and data of the leaves a directory entry holds, in order, read into no view
    /// and no leaf: what a render of a container standing in its entry walks.
    pub fn entered(reader: &mut value::Reader<'_>, each: &mut Entered<'_>) -> Result<(), Error> {
        reader.option(&mut |reader| reader.take(32).map(drop))?;
        let count = reader.count()?;
        let mut visit = Visit::new(reader, count)?;
        for _ in 0..count {
            visit.next(reader, each)?;
        }
        Ok(())
    }

    /// The tree an entry holds as its leaves (`write_leaves`), its pages written nowhere.
    pub fn read_leaves(
        container: u32,
        tree: Tree,
        reader: &mut value::Reader<'_>,
    ) -> Result<Self, Error> {
        let digest = reader.option(&mut |reader| {
            let mut digest = [0u8; 32];
            digest.copy_from_slice(reader.take(32)?);
            Ok(digest)
        })?;
        let slots: Vec<Slot> = ViewPage::read_leaves(reader)?
            .into_iter()
            .filter_map(|item| match item.node {
                Node::Leaf(leaf) => Some(Slot::leaf(leaf, item.lvl, tree)),
                Node::Page(_) => None,
            })
            .collect();
        let mut view = Self::of(container, tree);
        if !slots.is_empty() {
            view.splice(0, 0, slots)?;
        }
        if let (Some(top), Some(digest)) = (&mut view.top, digest) {
            top.digest = Some(digest);
        }
        Ok(view)
    }

    /// The bytes its level-0 pages encode to, counted until they pass `limit`.
    pub fn content(&self, limit: u64) -> Result<u64, Error> {
        let mut total = 0;
        let mut stack: Vec<&Slot> = self.top.iter().collect();
        while let Some(slot) = stack.pop() {
            if total > limit {
                break;
            }
            match (slot.read(), &slot.held) {
                (Some(block), _) if block.level == 0 => total += Self::bytes(block)?,
                (Some(block), _) => stack.extend(&block.slots),
                (None, Held::Stub(stub)) if stub.row.key.position.level == 0 => {
                    total += stub.row.stored(stub.nth).bytes;
                }
                // A page not read above level 0 stands in rows, as it was opened from: it counts
                // as past any limit, and keeps them.
                (None, Held::Stub(_)) => return Ok(u64::MAX),
                (None, _) => {}
            }
        }
        Ok(total)
    }

    /// Forget every row the tree's pages stand in, retiring each in `into` when given: its pages
    /// are copied, their digests kept, with no row, so the next persist writes every page and no
    /// clone's pages change.
    pub fn forget(&mut self, into: Option<&mut dyn Nodes>) -> Result<(), Error> {
        let mut keys: std::collections::BTreeSet<Key> = self.loose.drain(..).collect();
        keys.extend(self.gone.drain(..));
        let mut stack: Vec<&Slot> = self.top.iter().collect();
        while let Some(slot) = stack.pop() {
            if let Held::Leaf(_) = slot.held {
                continue;
            }
            let block = slot.page(self.container)?;
            if let Some(stored) = block.stored() {
                keys.insert(stored.key);
            }
            if block.level > 0 {
                stack.extend(&block.slots);
            }
        }
        if keys.is_empty() {
            return Ok(());
        }
        self.top = self.top.as_ref().map(Self::unstored);
        if let Some(into) = into {
            for key in &keys {
                into.retire(key)?;
            }
        }
        Ok(())
    }

    /// `slot` with every page under it copied and written nowhere.
    fn unstored(slot: &Slot) -> Slot {
        let Some(block) = slot.read() else {
            return slot.clone();
        };
        Slot {
            held: Held::Page(Arc::new(Block::new(
                block.level,
                block.anchor.clone(),
                block.slots.iter().map(Self::unstored).collect(),
                None,
            ))),
            digest: slot.digest,
            lvl: slot.lvl,
            weight: slot.weight,
            leaves: slot.leaves,
            reach: slot.reach,
        }
    }

    /// A leaf's item, as a page's row holds it.
    fn item(slot: &Slot) -> Result<Item, Error> {
        let Held::Leaf(leaf) = &slot.held else {
            return Err(Error::mismatch("a level-0 view page holding a page"));
        };
        Ok(Item {
            node: Node::Leaf(leaf.clone()),
            digest: slot.digest,
            lvl: slot.lvl,
            weight: slot.weight,
            leaves: slot.leaves,
            bytes: 0,
            first: None,
            reach: slot.reach,
        })
    }

    /// A level-0 page's encoded size: its row's while it has not changed.
    fn bytes(block: &Block) -> Result<u64, Error> {
        if let Some(stored) = block.stored() {
            return Ok(stored.bytes);
        }
        let mut leaves = Vec::with_capacity(block.slots.len());
        for slot in &block.slots {
            let Held::Leaf(leaf) = &slot.held else {
                return Err(Error::mismatch("a level-0 view page holding a page"));
            };
            leaves.push((leaf, slot.lvl));
        }
        Ok(ViewPage::size(&leaves))
    }

    /// A level-1 page's children in stored rows: consecutive pages, each row as many as fit
    /// `BUDGET` bytes (one at least), and whether a group's row still stands for it: every page
    /// of it unchanged, and all of that row.
    fn groups(slots: &[Slot]) -> Result<Vec<Group>, Error> {
        let mut out = Vec::new();
        let mut open: Vec<usize> = Vec::new();
        let mut bytes = 0;
        for (at, slot) in slots.iter().enumerate() {
            let size = match (slot.read(), &slot.held) {
                (Some(block), _) => Self::bytes(block)?,
                (None, Held::Stub(stub)) => stub.row.stored(stub.nth).bytes,
                (None, _) => return Err(Error::mismatch("a view page level out of order")),
            };
            if !open.is_empty() && bytes + size > BUDGET {
                out.push(Self::close(slots, std::mem::take(&mut open)));
                bytes = 0;
            }
            open.push(at);
            bytes += size;
        }
        if !open.is_empty() {
            out.push(Self::close(slots, open));
        }
        Ok(out)
    }

    fn close(slots: &[Slot], members: Vec<usize>) -> Group {
        let stored = |at: &usize| slots.get(*at).and_then(Slot::stored);
        let first = members.first().and_then(stored);
        let kept = first
            .filter(|first| {
                first.group == members.len()
                    && members
                        .iter()
                        .all(|at| stored(at).is_some_and(|stored| stored.key == first.key))
            })
            .map(|first| first.key);
        Group { members, kept }
    }

    /// The item of a page not read, as its parent names it.
    fn named(slot: &Slot, stub: &Stub, grouping: &mut Grouping) -> Item {
        let stored = stub.row.stored(stub.nth);
        let level0 = stub.row.key.position.level == 0;
        if level0 {
            grouping.stands.insert(stored.key.clone());
        }
        let anchor = stub.row.anchor(stub.nth);
        let first = (level0 && anchor != stored.key.position.anchor).then_some(anchor);
        Item {
            node: Node::Page(stored.key),
            digest: Some(stub.digest),
            lvl: slot.lvl,
            weight: slot.weight,
            leaves: slot.leaves,
            bytes: if level0 { stored.bytes } else { 0 },
            first,
            reach: slot.reach,
        }
    }

    fn store(
        &self,
        nodes: &mut dyn Nodes,
        slot: &mut Slot,
        grouping: &mut Grouping,
    ) -> Result<Item, Error> {
        let stored = match &slot.held {
            Held::Leaf(_) => return Self::item(slot),
            Held::Page(block) => block.stored(),
            Held::Stub(stub) => match stub.row.block(stub.nth) {
                Some(block) => block.stored(),
                None => return Ok(Self::named(slot, stub, grouping)),
            },
        };
        if stored.is_none() {
            let block = slot.page_mut(self.container)?;
            if block.level == 0 {
                self.group(nodes, &mut [&mut *block], grouping)?;
            } else {
                self.write(nodes, block, grouping)?;
            }
        }
        let block = slot.page(self.container)?;
        let stored = block
            .stored()
            .ok_or_else(|| Error::mismatch("a view page its persist did not write"))?;
        let (level, anchor) = (block.level, block.anchor.clone());
        let level0 = level == 0;
        if level0 {
            grouping.stands.insert(stored.key.clone());
        }
        let first = (level0 && anchor != stored.key.position.anchor).then_some(anchor);
        Ok(Item {
            node: Node::Page(stored.key),
            digest: slot.digest,
            lvl: slot.lvl,
            weight: slot.weight,
            leaves: slot.leaves,
            bytes: if level0 { stored.bytes } else { 0 },
            first,
            reach: slot.reach,
        })
    }

    /// Write `block`, a page above level 0 its tree holds alone, and every page under it changed
    /// since: a level-1 page's children regrouped into rows first, each group whose row no longer
    /// stands written again.
    fn write(
        &self,
        nodes: &mut dyn Nodes,
        block: &mut Block,
        grouping: &mut Grouping,
    ) -> Result<(), Error> {
        if block.level == 1 {
            for group in Self::groups(&block.slots)? {
                if let Some(key) = group.kept {
                    grouping.stands.insert(key);
                    continue;
                }
                let (Some(&from), Some(&to)) = (group.members.first(), group.members.last()) else {
                    continue;
                };
                let members = block
                    .slots
                    .get_mut(from..=to)
                    .ok_or_else(|| Error::mismatch("a view group past its page"))?;
                let mut blocks = Vec::with_capacity(members.len());
                for child in members {
                    if let Held::Stub(stub) = &child.held {
                        stub.row.fill(&*nodes)?;
                    }
                    blocks.push(child.page_mut(self.container)?);
                }
                self.group(nodes, &mut blocks, grouping)?;
            }
        }
        let mut items = Vec::with_capacity(block.slots.len());
        for child in &mut block.slots {
            items.push(self.store(nodes, child, grouping)?);
        }
        let position = self.position(block.level, &block.anchor);
        let key = nodes.write(Page::View(ViewPage {
            position,
            items,
            blocks: Vec::new(),
        }))?;
        block.stored = Some(Stored {
            key,
            bytes: 0,
            group: 1,
        });
        Ok(())
    }

    /// Write `blocks`, consecutive level-0 pages, as one row: each takes its key and its size.
    fn group(
        &self,
        nodes: &mut dyn Nodes,
        blocks: &mut [&mut Block],
        grouping: &mut Grouping,
    ) -> Result<(), Error> {
        let mut items = Vec::new();
        let mut counts = Vec::with_capacity(blocks.len());
        let mut sizes = Vec::with_capacity(blocks.len());
        for block in blocks.iter() {
            counts.push(block.slots.len());
            sizes.push(Self::bytes(block)?);
            for slot in &block.slots {
                let mut item = Self::item(slot)?;
                if let Node::Leaf(leaf) = &mut item.node
                    && leaf.data().is_none()
                    && self.lean()
                {
                    if let Some(stored) = &block.stored {
                        Self::rows(&*nodes, std::slice::from_ref(&stored.key), grouping)?;
                    }
                    *leaf = leaf.with_data(Some(&Self::held(leaf, grouping)?))?;
                }
                items.push(item);
            }
        }
        let first = blocks
            .first()
            .ok_or_else(|| Error::mismatch("an empty view group"))?;
        let key = nodes.write(Page::View(ViewPage {
            position: self.position(0, &first.anchor),
            items,
            blocks: counts,
        }))?;
        let group = blocks.len();
        for (block, bytes) in blocks.iter_mut().zip(sizes) {
            if let Some(old) = block.stored.take()
                && old.key != key
            {
                grouping.loose.push(old.key);
            }
            block.stored = Some(Stored {
                key: key.clone(),
                bytes,
                group,
            });
        }
        Ok(())
    }

    /// Whether the tree keeps its leaves' data only while a persist needs it: a directory's,
    /// whose entries' data each container holds again, decoded.
    fn lean(&self) -> bool {
        self.tree == Tree::Directory
    }

    /// The data of every leaf of the pages changed since the last persist that a strip left
    /// without it, read back from the rows those pages left (`loose`): a lean tree's page writes
    /// whole, so each of its leaves needs its data again.
    fn hydrate(&mut self, nodes: &dyn Nodes, grouping: &mut Grouping) -> Result<(), Error> {
        fn walk(slot: &mut Slot, nodes: &dyn Nodes, grouping: &mut Grouping) -> Result<(), Error> {
            let Held::Page(block) = &mut slot.held else {
                return Ok(());
            };
            if block.stored().is_some() {
                return Ok(());
            }
            let block = Arc::make_mut(block);
            for child in &mut block.slots {
                match &mut child.held {
                    Held::Leaf(leaf) if leaf.data().is_none() => {
                        if grouping.data.is_empty() || !grouping.data.contains_key(leaf.key()) {
                            let loose = grouping.loose.clone();
                            View::rows(nodes, &loose, grouping)?;
                        }
                        *leaf = leaf.with_data(Some(&View::held(leaf, grouping)?))?;
                    }
                    Held::Leaf(_) => {}
                    Held::Page(_) | Held::Stub(_) => walk(child, nodes, grouping)?,
                }
            }
            Ok(())
        }
        match &mut self.top {
            Some(top) => walk(top, nodes, grouping),
            None => Ok(()),
        }
    }

    /// Read each of `keys`' rows not read yet, keeping its leaves' data by leaf key.
    fn rows(nodes: &dyn Nodes, keys: &[Key], grouping: &mut Grouping) -> Result<(), Error> {
        for key in keys {
            if !grouping.read.insert(key.clone()) {
                continue;
            }
            let page = nodes.read(key)?;
            for item in &page.view()?.items {
                if let Node::Leaf(leaf) = &item.node
                    && let Some(data) = leaf.data()
                {
                    grouping.data.insert(Arc::from(leaf.key()), Arc::from(data));
                }
            }
        }
        Ok(())
    }

    /// `leaf`'s data as the rows read for it hold it.
    fn held(leaf: &Leaf, grouping: &Grouping) -> Result<Arc<[u8]>, Error> {
        grouping
            .data
            .get(leaf.key())
            .cloned()
            .ok_or_else(|| Error::mismatch("a directory leaf whose data no row holds"))
    }

    /// Drop the data of the leaves under `slot` in the pages written at `written` (every page
    /// written when none) but a page holding a leaf whose key `keep` names: a lean tree reads it
    /// back from their rows when a persist rewrites them. Answers whether it kept a page so.
    fn strip(
        slot: &mut Slot,
        written: Option<u64>,
        keep: Kept<'_>,
    ) -> Result<bool, value::Refusal> {
        let Held::Page(block) = &mut slot.held else {
            return Ok(false);
        };
        let Some(stored) = block.stored() else {
            return Ok(false);
        };
        if written.is_some_and(|written| stored.key.version != written) {
            return Ok(false);
        }
        let held = block
            .slots
            .iter()
            .any(|child| matches!(&child.held, Held::Leaf(leaf) if keep(leaf.key())));
        let strips = |child: &Slot| match &child.held {
            Held::Leaf(leaf) => !held && leaf.data().is_some(),
            Held::Page(page) => page
                .stored
                .as_ref()
                .is_some_and(|stored| written.is_none_or(|written| stored.key.version == written)),
            Held::Stub(_) => false,
        };
        if !block.slots.iter().any(strips) {
            return Ok(held);
        }
        let block = Arc::make_mut(block);
        let mut kept = held;
        for child in &mut block.slots {
            match &mut child.held {
                Held::Leaf(leaf) if !held && leaf.data().is_some() => {
                    *leaf = leaf.with_data(None)?;
                }
                Held::Leaf(_) | Held::Stub(_) => {}
                Held::Page(_) => kept |= Self::strip(child, written, keep)?,
            }
        }
        if let Some(first) = block.slots.first() {
            block.anchor = first.first();
        }
        Ok(kept)
    }

    /// The tree a version's top item names, read whole from its rows.
    pub fn open(container: u32, nodes: &dyn Nodes, top: Option<&Item>) -> Result<Self, Error> {
        Self::open_of(container, Tree::View, nodes, top)
    }

    /// The view of kind `tree` a version's top item names.
    pub fn open_of(
        container: u32,
        tree: Tree,
        nodes: &dyn Nodes,
        top: Option<&Item>,
    ) -> Result<Self, Error> {
        let mut view = Self::of(container, tree);
        view.top = match top {
            Some(item) => Self::load(nodes, tree, std::slice::from_ref(item))?.pop(),
            None => None,
        };
        Ok(view)
    }

    /// The view of kind `tree` a version's top item names, its top page not read: each page is
    /// read where a walk steps into it (`Miss::Page`), every clone sharing what it read.
    pub fn lazy(
        container: u32,
        tree: Tree,
        nodes: &dyn Nodes,
        top: Option<&Item>,
    ) -> Result<Self, Error> {
        let mut view = Self::of(container, tree);
        view.top = match top {
            Some(item) => Self::stubs(nodes, tree, std::slice::from_ref(item))?.pop(),
            None => None,
        };
        Ok(view)
    }

    /// The slots a row's items name, each page a stub of the row it stands in: a group's pages
    /// share one, read once. A page whose item claims no digest is read at once.
    fn stubs(nodes: &dyn Nodes, tree: Tree, items: &[Item]) -> Result<Vec<Slot>, Error> {
        let mut out = Vec::with_capacity(items.len());
        let mut at = 0;
        while at < items.len() {
            let item = &items[at];
            let key = match &item.node {
                Node::Leaf(leaf) => {
                    out.push(Slot {
                        held: Held::Leaf(leaf.clone()),
                        digest: item.digest,
                        lvl: item.lvl,
                        weight: item.weight,
                        leaves: item.leaves,
                        reach: item.weight + Self::extent(tree, leaf),
                    });
                    at += 1;
                    continue;
                }
                Node::Page(key) => key,
            };
            let group = items[at..]
                .iter()
                .take_while(|named| matches!(&named.node, Node::Page(other) if other == key))
                .count();
            let named = &items[at..at + group];
            let row = Arc::new(Row {
                key: key.clone(),
                pages: named
                    .iter()
                    .map(|named| {
                        let anchor = named
                            .first
                            .as_ref()
                            .map_or_else(|| key.position.anchor.clone(), Span::clone);
                        (anchor, named.bytes)
                    })
                    .collect(),
                read: OnceLock::new(),
            });
            if named.iter().any(|named| named.digest.is_none()) {
                row.fill(nodes)?;
            }
            for (nth, named) in named.iter().enumerate() {
                let held = match (named.digest, row.block(nth)) {
                    (Some(digest), _) => Held::Stub(Stub {
                        row: Arc::clone(&row),
                        nth,
                        digest,
                    }),
                    (None, Some(block)) => Held::Page(Arc::clone(block)),
                    (None, None) => return Err(Error::mismatch("a view row read short")),
                };
                out.push(Slot {
                    held,
                    digest: named.digest,
                    lvl: named.lvl,
                    weight: named.weight,
                    leaves: named.leaves,
                    reach: named.reach,
                });
            }
            at += named.len();
        }
        Ok(out)
    }

    /// The slots a row's items name, each page read whole: a group's pages share their row, read
    /// once.
    fn load(nodes: &dyn Nodes, tree: Tree, items: &[Item]) -> Result<Vec<Slot>, Error> {
        let mut out = Vec::with_capacity(items.len());
        let mut at = 0;
        while at < items.len() {
            let item = &items[at];
            let Node::Page(key) = &item.node else {
                let leaf = match &item.node {
                    Node::Leaf(leaf) => leaf.clone(),
                    Node::Page(_) => return Err(Error::mismatch("a view item")),
                };
                out.push(Slot {
                    reach: item.weight + Self::extent(tree, &leaf),
                    held: Held::Leaf(leaf),
                    digest: item.digest,
                    lvl: item.lvl,
                    weight: item.weight,
                    leaves: item.leaves,
                });
                at += 1;
                continue;
            };
            let group = items[at..]
                .iter()
                .take_while(|named| matches!(&named.node, Node::Page(other) if other == key))
                .count();
            let page = nodes.read(key)?;
            let page = page.view()?;
            let whole = [page.items.len()];
            let blocks = if page.blocks.is_empty() {
                &whole[..]
            } else {
                &page.blocks[..]
            };
            if blocks.len() != group {
                return Err(Error::mismatch(
                    "a view row that its parent names otherwise",
                ));
            }
            let mut from = 0;
            for (&count, named) in blocks.iter().zip(&items[at..at + group]) {
                let to = from + count;
                let held = page
                    .items
                    .get(from..to)
                    .ok_or_else(|| Error::mismatch("a view row shorter than its blocks"))?;
                let slots = Self::load(nodes, tree, held)?;
                from = to;
                let block = Block::new(
                    key.position.level,
                    named
                        .first
                        .as_ref()
                        .map_or_else(|| key.position.anchor.clone(), Span::clone),
                    slots,
                    Some(Stored {
                        key: key.clone(),
                        bytes: named.bytes,
                        group,
                    }),
                );
                out.push(Slot {
                    held: Held::Page(Arc::new(block)),
                    digest: named.digest,
                    lvl: named.lvl,
                    weight: named.weight,
                    leaves: named.leaves,
                    reach: named.reach,
                });
            }
            at += group;
        }
        Ok(out)
    }
}

impl Item {
    /// The container its pages are written under, when it names a page.
    #[must_use]
    pub fn container(&self) -> Option<u32> {
        match &self.node {
            Node::Page(key) => Some(key.position.container),
            Node::Leaf(_) => None,
        }
    }

    /// `(0x00 lp(key) u64(weight) lp(bytes) opt(lp(data)) | 0x01 key u64(bytes) opt(lp(first)))
    /// opt(digest) u8(lvl) u64(weight) u64(leaves)`, and a mark view's page `u64(reach)`.
    pub fn write(&self, out: &mut value::Writer) {
        match &self.node {
            Node::Leaf(leaf) => {
                out.byte(0);
                out.bytes(leaf.key());
                out.u64(leaf.weight);
                out.bytes(leaf.bytes());
                out.option(leaf.data().as_ref(), &mut |out, data| out.bytes(data));
            }
            Node::Page(key) => {
                out.byte(1);
                key.write(out);
                out.u64(self.bytes);
                out.option(self.first.as_ref(), &mut |out, first| out.bytes(first));
            }
        }
        out.option(self.digest.as_ref(), &mut |out, digest| out.raw(digest));
        out.byte(self.lvl);
        out.u64(self.weight);
        out.u64(self.leaves);
        if self.marks() {
            out.u64(self.reach);
        }
    }

    /// Whether it names a mark view's page, whose reach it carries.
    fn marks(&self) -> bool {
        matches!(&self.node, Node::Page(key) if key.position.tree == Tree::Marks)
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let (node, bytes, first) = match reader.tag(2)? {
            0 => {
                let key = reader.slice()?;
                let weight = reader.u64()?;
                let bytes = reader.slice()?;
                let data = if reader.bool()? {
                    Some(reader.slice()?)
                } else {
                    None
                };
                (
                    Node::Leaf(Leaf::new(key, bytes, weight, data.map(Data::bytes))?),
                    0,
                    None,
                )
            }
            _ => (
                Node::Page(Key::read(reader)?),
                reader.u64()?,
                reader.option(&mut |reader| reader.bytes())?.map(Span::from),
            ),
        };
        let digest = reader.option(&mut |reader| {
            let at = reader.at();
            reader
                .take(32)?
                .try_into()
                .map_err(|_| reader.refusal_at(at, "a digest"))
        })?;
        let mut item = Self {
            node,
            digest,
            lvl: reader.byte()?,
            weight: reader.u64()?,
            leaves: reader.u64()?,
            bytes,
            first,
            reach: 0,
        };
        if item.marks() {
            item.reach = reader.u64()?;
        }
        Ok(item)
    }
}

/// Earlier leaves of a page a leaf's key is spelled against.
const WINDOW: usize = 8;
/// A leaf's bytes hold its key right after their first byte, and are written without it.
const KEYED: u8 = 1 << 4;
const DATA: u8 = 1 << 5;
/// A leaf's bytes end with its data's value digest, and are written without it.
const VALUED: u8 = 1 << 6;
/// A value digest's bytes.
const DIGEST: usize = 32;
/// `leaf`'s bytes but the value digest of its data that ends them, when they end with one.
fn valued(leaf: &Leaf) -> Option<&[u8]> {
    let data = leaf.data()?;
    let cut = leaf.bytes().len().checked_sub(DIGEST)?;
    let (head, tail) = leaf.bytes().split_at(cut);
    (*tail == Domain::VISIBLE_VALUE.hash(data)).then_some(head)
}

impl ViewPage {
    /// `position (0x00 count (count item*)* | 0x01 count (count leaf*)*)`: each page's items
    /// (`Item::write`), or, when every item is a leaf, each page's leaves packed. A leaf is
    /// `u8(head) [u64(shared)] lp(key[shared..]) u64(weight) (lp(bytes) | u8(bytes[0])
    /// lp(bytes[1 + |key|..])) [lp(data)] u8(lvl)`: `head` names the earlier leaf of the page, at
    /// most `WINDOW` back, whose key shares the longest prefix with its own (none when no prefix is
    /// shared, the nearest on a tie), whether its bytes hold its key (`KEYED`), whether it has
    /// data, and whether its bytes end with its data's value digest (`VALUED`), which is not
    /// written: its data gives it. A leaf's digest is not kept: its bytes give it.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        self.position.write(&mut out);
        let whole = [self.items.len()];
        let blocks = if self.blocks.is_empty() {
            &whole[..]
        } else {
            &self.blocks[..]
        };
        let leaves: Option<Vec<(&Leaf, u8)>> = self
            .items
            .iter()
            .map(|item| match &item.node {
                Node::Leaf(leaf) => Some((leaf, item.lvl)),
                Node::Page(_) => None,
            })
            .collect();
        if let Some(leaves) = leaves {
            out.byte(1);
            Self::pack(&mut out, blocks, &leaves);
        } else {
            out.byte(0);
            out.count(blocks.len());
            let mut items = self.items.iter();
            for count in blocks {
                out.count(*count);
                for item in items.by_ref().take(*count) {
                    item.write(&mut out);
                }
            }
        }
        out.finish()
    }

    /// The encoded size of one page's leaves packed as a row of their own.
    fn size(leaves: &[(&Leaf, u8)]) -> u64 {
        let mut out = value::Writer::measure();
        Self::pack(&mut out, &[leaves.len()], leaves);
        u64::try_from(out.size()).unwrap_or(u64::MAX)
    }

    fn pack(out: &mut value::Writer, blocks: &[usize], leaves: &[(&Leaf, u8)]) {
        out.count(blocks.len());
        let mut at = 0;
        for count in blocks {
            out.count(*count);
            for _ in 0..*count {
                Self::leaf(out, leaves, at);
                at += 1;
            }
        }
    }

    fn leaf(out: &mut value::Writer, leaves: &[(&Leaf, u8)], at: usize) {
        let Some((leaf, lvl)) = leaves.get(at) else {
            return;
        };
        let key = leaf.key();
        let (mut back, mut shared) = (0usize, 0usize);
        for distance in 1..=WINDOW.min(at) {
            let other = leaves[at - distance].0.key();
            let common = key
                .iter()
                .zip(other.iter())
                .take_while(|(a, b)| a == b)
                .count();
            if common > shared {
                back = distance;
                shared = common;
            }
        }
        let trimmed = valued(leaf);
        let bytes = trimmed.unwrap_or_else(|| leaf.bytes());
        let keyed = bytes.len() > key.len() && bytes[1..=key.len()] == *key;
        let mut head = u8::try_from(back).unwrap_or(0);
        if keyed {
            head |= KEYED;
        }
        if leaf.data().is_some() {
            head |= DATA;
        }
        if trimmed.is_some() {
            head |= VALUED;
        }
        out.byte(head);
        if back > 0 {
            out.u64(u64::try_from(shared).unwrap_or(u64::MAX));
        }
        out.bytes(&key[shared..]);
        out.u64(leaf.weight);
        if keyed {
            out.byte(bytes[0]);
            out.bytes(&bytes[1 + key.len()..]);
        } else {
            out.bytes(bytes);
        }
        if let Some(data) = leaf.data() {
            out.bytes(data);
        }
        out.byte(*lvl);
    }

    /// A run of leaves packed as a page packs them, with no position: `count leaf*`.
    pub fn write_leaves(out: &mut value::Writer, leaves: &[(&Leaf, u8)]) {
        out.count(leaves.len());
        for at in 0..leaves.len() {
            Self::leaf(out, leaves, at);
        }
    }

    /// The leaves `write_leaves` packed, as items.
    pub fn read_leaves(reader: &mut value::Reader<'_>) -> Result<Vec<Item>, value::Refusal> {
        let count = reader.count()?;
        let mut items = Vec::with_capacity(count.min(reader.rest().len()));
        unpack(reader, count, &mut items)?;
        Ok(items)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut reader = value::Reader::new(bytes);
        let position = Position::read(&mut reader)?;
        let packed = reader.tag(2)? == 1;
        let count = reader.count()?;
        let mut blocks = Vec::with_capacity(count.min(256));
        if packed {
            let mut items = Vec::new();
            for _ in 0..count {
                let held = reader.count()?;
                blocks.push(held);
                unpack(&mut reader, held, &mut items)?;
            }
            reader.finish()?;
            return Ok(Self {
                position,
                items,
                blocks,
            });
        }
        let mut items: Vec<Item> = Vec::new();
        for _ in 0..count {
            let held = reader.count()?;
            blocks.push(held);
            for _ in 0..held {
                items.push(Item::read(&mut reader)?);
            }
        }
        reader.finish()?;
        Ok(Self {
            position,
            items,
            blocks,
        })
    }
}

/// One packed leaf as its page spells it: its key's prefix shared with the leaf `back` before
/// it and the rest, its bytes (after their tag where the key is the leaf's), its data, and its
/// level. `place` lays it out.
struct Parts<'a> {
    at: usize,
    head: u8,
    shared: usize,
    suffix: &'a [u8],
    weight: u64,
    tag: u8,
    bytes: &'a [u8],
    data: Option<&'a [u8]>,
    lvl: u8,
}

/// Where a packed leaf's pieces fall in the buffer `Parts::place` writes it into.
struct Placed {
    at: u32,
    key_at: u32,
    key_len: u32,
    bytes_len: u32,
    data_at: u32,
    end: u32,
}

impl<'a> Parts<'a> {
    fn read(reader: &mut value::Reader<'a>, seen: usize) -> Result<Self, value::Refusal> {
        let at = reader.at();
        let head = reader.byte()?;
        let back = usize::from(head & 0x0f);
        if back > WINDOW || back > seen || (head & VALUED != 0 && head & DATA == 0) {
            return Err(reader.refusal_at(at, "a packed leaf's head"));
        }
        let shared = if back > 0 {
            usize::try_from(reader.u64()?)
                .map_err(|_| reader.refusal_at(at, "a packed leaf's key"))?
        } else {
            0
        };
        let suffix = reader.slice()?;
        let weight = reader.u64()?;
        let tag = if head & KEYED != 0 { reader.byte()? } else { 0 };
        let bytes = reader.slice()?;
        let data = if head & DATA == 0 {
            None
        } else {
            Some(reader.slice()?)
        };
        Ok(Self {
            at,
            head,
            shared,
            suffix,
            weight,
            tag,
            bytes,
            data,
            lvl: reader.byte()?,
        })
    }

    fn back(&self) -> usize {
        usize::from(self.head & 0x0f)
    }

    /// The digest its bytes end with in place of a visible value's data.
    fn hash(&self) -> Option<value::Digest> {
        match (self.head & VALUED != 0, self.data) {
            (true, Some(data)) => Some(Domain::VISIBLE_VALUE.hash(data)),
            _ => None,
        }
    }

    /// The bytes it lays out to, its key being `prefix` then its suffix: a key the bytes hold
    /// (`KEY_AT`, as `Leaf::new`) is not kept again beside them.
    fn size(&self, prefix: &[u8], hash: &[u8]) -> (usize, Option<usize>) {
        let key = prefix.len() + self.suffix.len();
        let rest = self.bytes.len() + hash.len() + self.data.map_or_default(<[u8]>::len);
        if self.head & KEYED != 0 {
            return (1 + key + rest, None);
        }
        let held = KEY_AT
            .iter()
            .copied()
            .find(|&within| self.holds(prefix, hash, within));
        (if held.is_some() { rest } else { key + rest }, held)
    }

    fn holds(&self, prefix: &[u8], hash: &[u8], within: usize) -> bool {
        let key = prefix.len() + self.suffix.len();
        self.bytes.len() + hash.len() >= within + key
            && self
                .bytes
                .iter()
                .chain(hash)
                .skip(within)
                .take(key)
                .eq(prefix.iter().chain(self.suffix))
    }

    /// It laid out into `out`, which `size` sized, `held` where its bytes hold its key.
    fn place(&self, prefix: &[u8], hash: &[u8], held: Option<usize>, out: &mut [u8]) -> Placed {
        let key_len = prefix.len() + self.suffix.len();
        let data = self.data.unwrap_or_default();
        let mut end = 0;
        let mut put = |piece: &[u8]| {
            if let Some(room) = out.get_mut(end..end + piece.len()) {
                room.copy_from_slice(piece);
            }
            end += piece.len();
            end
        };
        let (at, key_at) = if self.head & KEYED != 0 {
            put(&[self.tag]);
            put(prefix);
            put(self.suffix);
            (0, 1)
        } else if let Some(within) = held {
            (0, within)
        } else {
            put(prefix);
            put(self.suffix);
            (key_len, 0)
        };
        put(self.bytes);
        let bytes_end = put(hash);
        let end = put(data);
        let data_at = if self.data.is_some() {
            narrow(bytes_end)
        } else {
            NO_DATA
        };
        Placed {
            at: narrow(at),
            key_at: narrow(key_at),
            key_len: narrow(key_len),
            bytes_len: narrow(bytes_end - at),
            data_at,
            end: narrow(end),
        }
    }

    /// It as an item, `prior` the key of the leaf it shares a prefix with: its bytes, key and
    /// data in one allocation of their own.
    fn item(&self, reader: &value::Reader<'_>, prior: &[u8]) -> Result<Item, value::Refusal> {
        let prefix = prior
            .get(..self.shared)
            .ok_or_else(|| reader.refusal_at(self.at, "a packed leaf's key"))?;
        let hash = self.hash();
        let hash = hash.as_ref().map_or(&[][..], |hash| &hash[..]);
        let (size, held) = self.size(prefix, hash);
        let mut buf: Arc<[u8]> = std::iter::repeat_n(0, size).collect();
        let placed = match Arc::get_mut(&mut buf) {
            Some(out) => self.place(prefix, hash, held, out),
            None => return Err(reader.refusal_at(self.at, "a packed leaf")),
        };
        Ok(Item {
            node: Node::Leaf(Leaf {
                buf,
                weight: self.weight,
                at: placed.at,
                key_at: placed.key_at,
                key_len: placed.key_len,
                bytes_len: placed.bytes_len,
                data_at: placed.data_at,
                end: placed.end,
            }),
            digest: None,
            lvl: self.lvl,
            weight: self.weight,
            leaves: 1,
            bytes: 0,
            first: None,
            reach: 0,
        })
    }
}

/// `count` packed leaves read as items onto `items`, a key's shared prefix read from the item
/// it names.
fn unpack(
    reader: &mut value::Reader<'_>,
    count: usize,
    items: &mut Vec<Item>,
) -> Result<(), value::Refusal> {
    for _ in 0..count {
        let parts = Parts::read(reader, items.len())?;
        let prior = match items
            .len()
            .checked_sub(parts.back())
            .and_then(|at| items.get(at))
        {
            Some(Item {
                node: Node::Leaf(leaf),
                ..
            }) if parts.back() > 0 => leaf.key(),
            _ => &[],
        };
        let item = parts.item(reader, prior)?;
        items.push(item);
    }
    Ok(())
}

/// A page's packed leaves visited where they are decoded, into one buffer of what they decode to
/// at most, read ahead: a key's shared prefix is read back from the buffer itself.
struct Visit {
    buf: Vec<u8>,
    len: usize,
    keys: [(usize, usize); WINDOW],
    seen: usize,
}

impl Visit {
    fn new(reader: &value::Reader<'_>, count: usize) -> Result<Self, value::Refusal> {
        let mut ahead = reader.clone();
        let (mut keys, mut bytes) = ([0usize; WINDOW], 0usize);
        for seen in 0..count {
            let parts = Parts::read(&mut ahead, seen)?;
            let key = parts.shared + parts.suffix.len();
            if parts.back() > 0 && parts.shared > keys[(seen - parts.back()) % WINDOW] {
                return Err(ahead.refusal_at(parts.at, "a packed leaf's key"));
            }
            keys[seen % WINDOW] = key;
            bytes += 1
                + key
                + parts.bytes.len()
                + parts.data.map_or_default(<[u8]>::len)
                + if parts.head & VALUED != 0 {
                    size_of::<value::Digest>()
                } else {
                    0
                };
        }
        Ok(Self {
            buf: vec![0; bytes],
            len: 0,
            keys: [(0, 0); WINDOW],
            seen: 0,
        })
    }

    fn next(
        &mut self,
        reader: &mut value::Reader<'_>,
        each: &mut Entered<'_>,
    ) -> Result<(), Error> {
        let parts = Parts::read(reader, self.seen)?;
        let (written, rest) = self.buf.split_at_mut(self.len);
        let prefix = if parts.back() > 0 {
            let (from, len) = self.keys[(self.seen - parts.back()) % WINDOW];
            written
                .get(from..from + len)
                .and_then(|key| key.get(..parts.shared))
                .ok_or_else(|| reader.refusal_at(parts.at, "a packed leaf's key"))?
        } else {
            &[]
        };
        let hash = parts.hash();
        let hash = hash.as_ref().map_or(&[][..], |hash| &hash[..]);
        let (size, held) = parts.size(prefix, hash);
        let out = rest
            .get_mut(..size)
            .ok_or_else(|| reader.refusal_at(parts.at, "a packed leaf"))?;
        let placed = parts.place(prefix, hash, held, out);
        let base = self.len;
        let key = base + placed.key_at as usize..base + (placed.key_at + placed.key_len) as usize;
        self.keys[self.seen % WINDOW] = (key.start, key.end - key.start);
        self.seen += 1;
        self.len += size;
        let data = (placed.data_at != NO_DATA)
            .then(|| &self.buf[base + placed.data_at as usize..base + placed.end as usize]);
        each(&self.buf[key], data)
    }
}

impl super::inline::Trees for View {
    fn content(&mut self, limit: u64) -> Result<u64, Error> {
        Self::content(self, limit)
    }

    fn forget(&mut self, into: Option<&mut dyn Nodes>) -> Result<(), Error> {
        Self::forget(self, into)
    }
}
