//! The page store's port (architecture v2 D13, §8.4): every node of a container's order and view
//! trees is a row at its tree position, one version a write. A parent names its children's exact
//! keys, so a reader follows keys and a version is a root; `current` answers the newest row of a
//! position, which only the head's upward walks read; the id index (`ids`) maps each
//! id-contiguous piece to the order leaf holding it, at the head only. `Memory` is the in-memory
//! adapter the harnesses and the race run on, and `Layer` a writer's fold space over another
//! store, read through where it wrote nothing.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use rustc_hash::FxHashMap;

use crate::error::Error;
use crate::id::{Id, Writer};

use super::order::OrderPage;
use super::view::ViewPage;

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Tree {
    Order,
    View,
}

/// A node's place: its tree, its container (a handle the field numbers its containers by), its
/// level, and its anchor, an item (order) or a leaf key (view) its subtree holds and no other
/// node of its level does.
#[derive(Clone, Debug, Eq, Ord, PartialOrd)]
pub struct Position {
    pub tree: Tree,
    pub container: u32,
    pub level: u8,
    pub anchor: Rc<[u8]>,
}

/// One version of a node: its position and the version that wrote it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Key {
    pub position: Position,
    pub version: u64,
}

impl PartialEq for Position {
    fn eq(&self, other: &Self) -> bool {
        self.tree == other.tree
            && self.container == other.container
            && self.level == other.level
            && (Rc::ptr_eq(&self.anchor, &other.anchor) || self.anchor == other.anchor)
    }
}

impl std::hash::Hash for Position {
    /// An anchor's last eight bytes, an id's clock, tell positions apart; equality decides.
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u8(self.level);
        state.write_u32(self.container);
        let tail = self.anchor.len().saturating_sub(8);
        state.write(&self.anchor[tail..]);
    }
}

impl Position {
    /// `u8(tree) u32(container) u8(level) lp(anchor)`.
    pub fn write(&self, out: &mut value::Writer) {
        out.byte(match self.tree {
            Tree::Order => 0,
            Tree::View => 1,
        });
        out.u32(self.container);
        out.byte(self.level);
        out.bytes(&self.anchor);
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let tree = match reader.tag(2)? {
            0 => Tree::Order,
            _ => Tree::View,
        };
        Ok(Self {
            tree,
            container: reader.u32()?,
            level: reader.byte()?,
            anchor: Rc::from(reader.bytes()?),
        })
    }
}

impl Key {
    /// `position u64(version)`.
    pub fn write(&self, out: &mut value::Writer) {
        self.position.write(out);
        out.u64(self.version);
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        Ok(Self {
            position: Position::read(reader)?,
            version: reader.u64()?,
        })
    }
}

#[derive(Clone)]
pub enum Page {
    Order(OrderPage),
    View(ViewPage),
}

impl Page {
    /// The page owned: moved out when this was its last handle, copied otherwise.
    #[must_use]
    pub fn owned(page: Rc<Self>) -> Self {
        Rc::try_unwrap(page).unwrap_or_else(|shared| (*shared).clone())
    }

    pub fn order(&self) -> Result<&OrderPage, Error> {
        match self {
            Self::Order(page) => Ok(page),
            Self::View(_) => Err(Error::mismatch("an order key names a view page")),
        }
    }

    pub fn view(&self) -> Result<&ViewPage, Error> {
        match self {
            Self::View(page) => Ok(page),
            Self::Order(_) => Err(Error::mismatch("a view key names an order page")),
        }
    }

    fn position(&self) -> &Position {
        match self {
            Self::Order(page) => &page.position,
            Self::View(page) => &page.position,
        }
    }
}

pub trait Nodes {
    fn read(&self, key: &Key) -> Result<Rc<Page>, Error>;
    /// The node at `key` for a writer that will replace it: the store's own row, taken out, when
    /// no root but the one being rewritten reads it, so the writer changes it in place; shared
    /// otherwise, and the writer copies it.
    fn take(&mut self, key: &Key) -> Result<Rc<Page>, Error>;
    /// A subtree the head no longer reaches, its root at `key`: collected once no retained root
    /// reads it, walked then, a node at a time.
    fn retire(&mut self, key: &Key) -> Result<(), Error>;
    /// Write a new version of the page's position.
    fn write(&mut self, page: Page) -> Result<Key, Error>;
    fn current(&self, position: &Position) -> Result<Option<Key>, Error>;
    /// The order leaf holding `id`.
    fn piece(&self, container: u32, id: &Id) -> Result<Option<Position>, Error>;
    /// File ids `first..first + len` under `leaf`.
    fn index(&mut self, container: u32, first: Id, len: u32, leaf: &Position) -> Result<(), Error>;
    fn unindex(&mut self, container: u32, first: Id, len: u32) -> Result<(), Error>;
}

/// Where the index files a piece: under a leaf, or gone (a purge in a fold's space).
#[derive(Clone)]
enum Filed {
    Leaf(Position),
    Gone,
}

type Pieces = BTreeMap<(u32, Writer, u64), (u32, Filed)>;

/// Nodes held in memory, every version kept.
#[derive(Default)]
pub struct Memory {
    rows: FxHashMap<Key, Rc<Page>>,
    current: FxHashMap<Position, u64>,
    pieces: Pieces,
    version: u64,
    /// Rows a writer replaced, with the version that replaced them (their `until`).
    superseded: Vec<(Key, u64)>,
    /// Subtrees the head stopped reaching, with the version that dropped them.
    orphans: Vec<(Key, u64)>,
    /// Whether the head is the only root anything reads (a device's canonical state, a fold's
    /// space): then a writer changes a row in place, and no version is kept.
    exclusive: bool,
    reads: Cell<u64>,
    writes: u64,
}

impl Memory {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A store whose head is the only root: rows a write replaces are not kept.
    #[must_use]
    pub fn exclusive() -> Self {
        Self {
            exclusive: true,
            ..Self::default()
        }
    }

    /// The version every later write is stamped with.
    pub fn stamp(&mut self, version: u64) {
        self.version = version;
    }

    /// Nodes read and written so far.
    #[must_use]
    pub fn counts(&self) -> (u64, u64) {
        (self.reads.get(), self.writes)
    }

    /// Take a node another store holds as this one's row for its position.
    pub fn adopt(&mut self, key: Key, page: Rc<Page>) {
        self.current.insert(key.position.clone(), key.version);
        self.rows.insert(key, page);
    }

    #[must_use]
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// Delete the rows replaced at or below `floor`, and the subtrees dropped at or below it,
    /// which no version a reader may still hold reads (D13: collection below the oldest retained
    /// root). Every row left is a node some root at or past `floor` reaches.
    pub fn collect(&mut self, floor: u64) {
        let rows = &mut self.rows;
        self.superseded.retain(|(key, until)| {
            if *until <= floor {
                rows.remove(key);
                false
            } else {
                true
            }
        });
        let mut dropped = Vec::new();
        self.orphans.retain(|(key, until)| {
            if *until <= floor {
                dropped.push(key.clone());
                false
            } else {
                true
            }
        });
        while let Some(key) = dropped.pop() {
            if let Some(page) = self.rows.remove(&key) {
                if self.current.get(&key.position) == Some(&key.version) {
                    self.current.remove(&key.position);
                }
                match &*page {
                    Page::View(page) => {
                        for item in &page.items {
                            if let super::view::Node::Page(child) = &item.node {
                                dropped.push(child.clone());
                            }
                        }
                    }
                    Page::Order(page) => {
                        if let super::order::Body::Branch(children) = &page.body {
                            dropped.extend(children.iter().map(|child| child.key.clone()));
                        }
                    }
                }
            }
        }
    }

    fn covering(pieces: &Pieces, container: u32, id: &Id) -> Option<Filed> {
        let (&(held, writer, first), (len, leaf)) = pieces
            .range(..=(container, id.writer, id.clock))
            .next_back()?;
        (held == container && writer == id.writer && id.clock < first + u64::from(*len))
            .then(|| leaf.clone())
    }

    /// Set ids `first..first + len` to `leaf`, cutting whatever pieces they overlap.
    fn file(pieces: &mut Pieces, container: u32, first: Id, len: u32, leaf: Filed) {
        let start = first.clock;
        let end = start + u64::from(len);
        let mut cut = Vec::new();
        if let Some((&key, &(held, ref at))) =
            pieces.range(..(container, first.writer, start)).next_back()
        {
            if key.0 == container && key.1 == first.writer && key.2 + u64::from(held) > start {
                cut.push((key, held, at.clone()));
            }
        }
        for (&key, &(held, ref at)) in
            pieces.range((container, first.writer, start)..(container, first.writer, end))
        {
            cut.push((key, held, at.clone()));
        }
        for (key, held, at) in cut {
            pieces.remove(&key);
            let piece_end = key.2 + u64::from(held);
            if key.2 < start {
                pieces.insert(
                    key,
                    (u32::try_from(start - key.2).unwrap_or(u32::MAX), at.clone()),
                );
            }
            if piece_end > end {
                pieces.insert(
                    (container, first.writer, end),
                    (u32::try_from(piece_end - end).unwrap_or(u32::MAX), at),
                );
            }
        }
        pieces.insert((container, first.writer, start), (len, leaf));
    }
}

impl Nodes for Memory {
    fn read(&self, key: &Key) -> Result<Rc<Page>, Error> {
        self.reads.set(self.reads.get() + 1);
        self.rows
            .get(key)
            .cloned()
            .ok_or_else(|| Error::Store(format!("no node at {key:?}")))
    }

    fn take(&mut self, key: &Key) -> Result<Rc<Page>, Error> {
        if self.current.get(&key.position) == Some(&key.version) {
            self.current.remove(&key.position);
        }
        // A row this version wrote is no retained root's, nor is any row of an exclusive store.
        if !self.exclusive && key.version != self.version {
            self.superseded.push((key.clone(), self.version));
            return self.read(key);
        }
        self.reads.set(self.reads.get() + 1);
        self.rows
            .remove(key)
            .ok_or_else(|| Error::Store(format!("no node at {key:?}")))
    }

    fn retire(&mut self, key: &Key) -> Result<(), Error> {
        self.orphans.push((key.clone(), self.version));
        Ok(())
    }

    fn write(&mut self, page: Page) -> Result<Key, Error> {
        let key = Key {
            position: page.position().clone(),
            version: self.version,
        };
        self.writes += 1;
        self.current.insert(key.position.clone(), self.version);
        self.rows.insert(key.clone(), Rc::new(page));
        Ok(key)
    }

    fn current(&self, position: &Position) -> Result<Option<Key>, Error> {
        Ok(self.current.get(position).map(|version| Key {
            position: position.clone(),
            version: *version,
        }))
    }

    fn piece(&self, container: u32, id: &Id) -> Result<Option<Position>, Error> {
        Ok(match Self::covering(&self.pieces, container, id) {
            Some(Filed::Leaf(leaf)) => Some(leaf),
            _ => None,
        })
    }

    fn index(&mut self, container: u32, first: Id, len: u32, leaf: &Position) -> Result<(), Error> {
        Self::file(
            &mut self.pieces,
            container,
            first,
            len,
            Filed::Leaf(leaf.clone()),
        );
        Ok(())
    }

    fn unindex(&mut self, container: u32, first: Id, len: u32) -> Result<(), Error> {
        Self::file(&mut self.pieces, container, first, len, Filed::Gone);
        Ok(())
    }
}

/// A fold's space over a base store: what it writes stays in its own rows and index.
pub struct Layer<'a> {
    base: &'a dyn Nodes,
    top: Memory,
}

impl<'a> Layer<'a> {
    #[must_use]
    pub fn new(base: &'a dyn Nodes, version: u64) -> Self {
        let mut top = Memory::exclusive();
        top.stamp(version);
        Self { base, top }
    }

    /// The nodes the fold wrote.
    #[must_use]
    pub fn written(&self) -> u64 {
        self.top.writes
    }
}

impl Nodes for Layer<'_> {
    fn read(&self, key: &Key) -> Result<Rc<Page>, Error> {
        match self.top.rows.get(key) {
            Some(page) => Ok(Rc::clone(page)),
            None => self.base.read(key),
        }
    }

    fn take(&mut self, key: &Key) -> Result<Rc<Page>, Error> {
        if self.top.rows.contains_key(key) {
            self.top.take(key)
        } else {
            self.base.read(key)
        }
    }

    fn retire(&mut self, key: &Key) -> Result<(), Error> {
        if self.top.rows.contains_key(key) {
            self.top.retire(key)
        } else {
            Ok(())
        }
    }

    fn write(&mut self, page: Page) -> Result<Key, Error> {
        self.top.write(page)
    }

    fn current(&self, position: &Position) -> Result<Option<Key>, Error> {
        match self.top.current(position)? {
            Some(key) => Ok(Some(key)),
            None => self.base.current(position),
        }
    }

    fn piece(&self, container: u32, id: &Id) -> Result<Option<Position>, Error> {
        match Memory::covering(&self.top.pieces, container, id) {
            Some(Filed::Leaf(leaf)) => Ok(Some(leaf)),
            Some(Filed::Gone) => Ok(None),
            None => self.base.piece(container, id),
        }
    }

    fn index(&mut self, container: u32, first: Id, len: u32, leaf: &Position) -> Result<(), Error> {
        self.top.index(container, first, len, leaf)
    }

    fn unindex(&mut self, container: u32, first: Id, len: u32) -> Result<(), Error> {
        self.top.unindex(container, first, len)
    }
}
