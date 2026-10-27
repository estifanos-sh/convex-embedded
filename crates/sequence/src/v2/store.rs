//! The page store's port (docs/spec/storage/component/versions.md, Pages): the persistence
//! boundary. A container's order and view trees live in memory, linked by handle and by pointer,
//! and a write changes them in place; at a batch end, a feed page or a snapshot, the trees write
//! the nodes they changed as rows at their tree position, one version a write. A parent page names
//! its children's exact keys, so a reader follows keys and a version is a root. The bench's
//! `Memory` is the in-memory adapter the harnesses run on.

#[cfg(feature = "bench")]
use std::cell::Cell;
use std::sync::Arc;

#[cfg(feature = "bench")]
use rustc_hash::FxHashMap;

use crate::error::Error;
use crate::id::Id;

use super::order::OrderPage;
use super::view::ViewPage;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Tree {
    Order,
    #[default]
    View,
    /// A rich text's mark view, the same pages as a view.
    Marks,
    /// A field's directory of its containers and sibling lists by path, the same pages as a view.
    Directory,
    /// A rich text's starts, its mark view's stretches by key (`v2/marks.rs`), the same pages as a
    /// view.
    Starts,
}

/// A run of a shared buffer, equal and ordered by the bytes it names: a leaf's key as the page
/// that opens with it is anchored on it, without a copy.
#[derive(Clone, Debug)]
pub struct Span {
    buf: Arc<[u8]>,
    at: u32,
    len: u32,
}

impl Span {
    /// The run `at..at + len` of `buf`, clamped to it.
    #[must_use]
    pub fn within(buf: &Arc<[u8]>, at: usize, len: usize) -> Self {
        let at = at.min(buf.len());
        let len = len.min(buf.len() - at);
        Self {
            buf: Arc::clone(buf),
            at: u32::try_from(at).unwrap_or(u32::MAX),
            len: u32::try_from(len).unwrap_or(u32::MAX),
        }
    }
}

impl Default for Span {
    fn default() -> Self {
        Self::from(&[][..])
    }
}

impl From<&[u8]> for Span {
    fn from(bytes: &[u8]) -> Self {
        Self::within(&Arc::from(bytes), 0, bytes.len())
    }
}

impl From<Vec<u8>> for Span {
    fn from(bytes: Vec<u8>) -> Self {
        Self::from(&bytes[..])
    }
}

impl std::ops::Deref for Span {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        let at = self.at as usize;
        &self.buf[at..at + self.len as usize]
    }
}

impl PartialEq for Span {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Span {}

impl PartialOrd for Span {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Span {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (**self).cmp(&**other)
    }
}

impl std::hash::Hash for Span {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        (**self).hash(state);
    }
}

/// A node's place: its tree, its container (a handle the field numbers its containers by), its
/// level, and its anchor, an item (order) or a leaf key (view) its subtree holds and no other
/// node of its level does.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Position {
    pub tree: Tree,
    pub container: u32,
    pub level: u8,
    pub anchor: Span,
}

/// One version of a node: its position and the version that wrote it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Key {
    pub position: Position,
    pub version: u64,
}

impl Position {
    /// `u8(tree) u32(container) u8(level) lp(anchor)`.
    pub fn write(&self, out: &mut value::Writer) {
        out.byte(match self.tree {
            Tree::Order => 0,
            Tree::View => 1,
            Tree::Marks => 2,
            Tree::Directory => 3,
            Tree::Starts => 4,
        });
        out.u32(self.container);
        out.byte(self.level);
        out.bytes(&self.anchor);
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let tree = match reader.tag(5)? {
            0 => Tree::Order,
            1 => Tree::View,
            2 => Tree::Marks,
            3 => Tree::Directory,
            _ => Tree::Starts,
        };
        Ok(Self {
            tree,
            container: reader.u32()?,
            level: reader.byte()?,
            anchor: Span::from(reader.bytes()?),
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

/// Bytes a stored page holds about, once grouped: consecutive sibling leaves (order leaves, view
/// level-0 pages) share a page up to this many bytes, so a version is tens to hundreds of pages
/// even near the value bound, while each leaf in memory stays as small as a write wants it.
pub const BUDGET: u64 = 24 * 1024;

#[derive(Clone)]
pub enum Page {
    Order(OrderPage),
    View(ViewPage),
}

impl Page {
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

    pub(crate) fn position(&self) -> &Position {
        match self {
            Self::Order(page) => &page.position,
            Self::View(page) => &page.position,
        }
    }

    /// The page's bytes in its codec.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Order(page) => page.encode(),
            Self::View(page) => page.encode(),
        }
    }
}

pub trait Nodes {
    fn read(&self, key: &Key) -> Result<Arc<Page>, Error>;
    /// Write a new version of the page's position.
    fn write(&mut self, page: Page) -> Result<Key, Error>;
    /// A row the roots written from now on no longer reach: collected once no retained root
    /// reads it.
    fn retire(&mut self, key: &Key) -> Result<(), Error>;
    /// File each run `(first, len)` of an order leaf anchored on `leaf`, under the node anchored
    /// on `parent`, as what `find` answers for its items: the runs of a leaf a persist wrote or
    /// moved. `changed` when the leaf's runs changed, so one may have taken in runs filed before.
    /// A store that opens no tree partly files nothing.
    fn file(
        &mut self,
        _container: u32,
        (_parent, _leaf): (&Id, &Id),
        _runs: &[(Id, u32)],
        _changed: bool,
    ) -> Result<(), Error> {
        Ok(())
    }

    /// Where the order leaf holding `id` was last filed: its anchor and its parent's. A hint a
    /// partly read tree checks against the pages it reads, never trusts.
    fn find(&self, _container: u32, _id: &Id) -> Result<Option<(Id, Id)>, Error> {
        Ok(None)
    }

    /// The newest row standing at `position`: a hint of a stored node's place, as `find`.
    fn latest(&self, _position: &Position) -> Result<Option<Key>, Error> {
        Ok(None)
    }
}

/// Pages held in memory, every version kept until collected.
#[cfg(feature = "bench")]
#[derive(Default)]
pub struct Memory {
    rows: FxHashMap<Key, Arc<Page>>,
    version: u64,
    /// Rows the trees stopped reaching, with the version that dropped them (their `until`).
    retired: Vec<(Key, u64)>,
    reads: Cell<u64>,
    writes: u64,
}

#[cfg(feature = "bench")]
impl Memory {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The version every later write is stamped with.
    pub fn stamp(&mut self, version: u64) {
        self.version = version;
    }

    /// Pages read and written so far.
    #[must_use]
    pub fn counts(&self) -> (u64, u64) {
        (self.reads.get(), self.writes)
    }

    #[must_use]
    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    /// Delete the rows retired at or below `floor`, which no version a reader may still hold
    /// reads (collection below the oldest retained root, docs/laws/retention.md).
    pub fn collect(&mut self, floor: u64) {
        let rows = &mut self.rows;
        self.retired.retain(|(key, until)| {
            if *until <= floor {
                rows.remove(key);
                false
            } else {
                true
            }
        });
    }
}

#[cfg(feature = "bench")]
impl Nodes for Memory {
    fn read(&self, key: &Key) -> Result<Arc<Page>, Error> {
        self.reads.set(self.reads.get() + 1);
        self.rows
            .get(key)
            .cloned()
            .ok_or_else(|| Error::Store(format!("no node at {key:?}")))
    }

    fn write(&mut self, page: Page) -> Result<Key, Error> {
        let key = Key {
            position: page.position().clone(),
            version: self.version,
        };
        self.writes += 1;
        self.rows.insert(key.clone(), Arc::new(page));
        Ok(key)
    }

    fn retire(&mut self, key: &Key) -> Result<(), Error> {
        // A row this version wrote is no retained root's.
        if key.version == self.version {
            self.rows.remove(key);
        } else {
            self.retired.push((key.clone(), self.version));
        }
        Ok(())
    }
}
