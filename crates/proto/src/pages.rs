//! Protocol v19's `Pages` (§P3) as a text field's visible tree (§2.5): content-addressed pages,
//! each named by its visible digest (a text field keeps no sidecars, so the digest names the
//! page's whole content). A page closes after an item whose key's level exceeds the page's, so the
//! tree's shape is a function of the visible leaves alone, and an edit rewrites only the pages on
//! its path and the run of pages its boundaries moved: O(changed · log n) pages read, hashed and
//! written. `sequence/proto/pages.ts` is the deployment's, held to the same digests.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use value::{Reader, Refusal, Writer as Bytes};

use crate::device::Error;
use crate::id::{Scalar, Writer, WRITER};
use crate::visible::{Digest, Run, Runs};

pub type Id = [u8; 32];

/// A page's reference to a child page: its digest, the visible scalars under it, and its last
/// key's level, which decides where the parent's page closes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Child {
    pub id: Id,
    pub count: u32,
    pub lvl: u8,
}

#[derive(Clone, Debug)]
pub enum Items {
    Leaves(Vec<Run>),
    Children(Vec<Child>),
}

impl Items {
    fn is_empty(&self) -> bool {
        match self {
            Self::Leaves(leaves) => leaves.is_empty(),
            Self::Children(children) => children.is_empty(),
        }
    }

    /// Whether the last item closes a page at `level`.
    fn closed(&self, level: u8) -> bool {
        match self {
            Self::Leaves(leaves) => leaves
                .last()
                .is_some_and(|leaf| Digest::level(&leaf.first.bytes()) > level),
            Self::Children(children) => children.last().is_some_and(|child| child.lvl > level),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Page {
    pub level: u8,
    pub items: Items,
    pub id: Id,
    pub count: u32,
    pub lvl: u8,
}

impl Page {
    #[must_use]
    pub fn new(level: u8, items: Items) -> Self {
        let (digests, count, lvl): (Vec<Id>, u32, u8) = match &items {
            Items::Leaves(leaves) => (
                leaves.iter().map(Digest::leaf).collect(),
                leaves.iter().map(Run::len).sum(),
                leaves
                    .last()
                    .map_or(0, |leaf| Digest::level(&leaf.first.bytes())),
            ),
            Items::Children(children) => (
                children.iter().map(|child| child.id).collect(),
                children.iter().map(|child| child.count).sum(),
                children.last().map_or(0, |child| child.lvl),
            ),
        };
        Self {
            level,
            id: Digest::page(level, &digests),
            items,
            count,
            lvl,
        }
    }

    #[must_use]
    pub const fn child(&self) -> Child {
        Child {
            id: self.id,
            count: self.count,
            lvl: self.lvl,
        }
    }

    /// The page's stored bytes: a leaf page's ids against a per-page writer table, each clock a
    /// delta from its writer's previous leaf in the page, so a leaf costs a few bytes beside its
    /// text.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.byte(self.level);
        match &self.items {
            Items::Leaves(leaves) => {
                let mut writers: Vec<Writer> = Vec::new();
                for leaf in leaves {
                    if !writers.contains(&leaf.first.writer) {
                        writers.push(leaf.first.writer);
                    }
                }
                out.count(writers.len());
                for writer in &writers {
                    out.bytes(&writer.0);
                }
                out.count(leaves.len());
                let mut clocks = vec![0u64; writers.len()];
                for leaf in leaves {
                    let index = writers
                        .iter()
                        .position(|writer| *writer == leaf.first.writer)
                        .unwrap_or(0);
                    out.u32(u32::try_from(index).unwrap_or(u32::MAX));
                    out.i64(leaf.first.clock.wrapping_sub(clocks[index]).cast_signed());
                    clocks[index] = leaf.first.clock;
                    out.str(&leaf.text);
                }
            }
            Items::Children(children) => {
                out.count(children.len());
                for child in children {
                    out.bytes(&child.id);
                    out.u32(child.count);
                    out.byte(child.lvl);
                }
            }
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let level = reader.byte()?;
        let items = if level == 0 {
            let mut writers = Vec::new();
            for _ in 0..reader.count()? {
                let at = reader.at();
                let writer: [u8; WRITER] = reader
                    .slice()?
                    .try_into()
                    .map_err(|_| reader.refusal_at(at, "a writer"))?;
                writers.push(Writer(writer));
            }
            let count = reader.count()?;
            let mut leaves = Vec::with_capacity(count.min(1024));
            let mut clocks = vec![0u64; writers.len()];
            for _ in 0..count {
                let at = reader.at();
                let index = reader.u32()? as usize;
                let writer = *writers
                    .get(index)
                    .ok_or_else(|| reader.refusal_at(at, "a writer index"))?;
                let clock = clocks[index].wrapping_add(reader.i64()?.cast_unsigned());
                clocks[index] = clock;
                leaves.push(Run {
                    first: Scalar { writer, clock },
                    text: reader.str()?,
                });
            }
            Items::Leaves(leaves)
        } else {
            let count = reader.count()?;
            let mut children = Vec::with_capacity(count.min(1024));
            for _ in 0..count {
                let at = reader.at();
                let id: Id = reader
                    .slice()?
                    .try_into()
                    .map_err(|_| reader.refusal_at(at, "a page id"))?;
                children.push(Child {
                    id,
                    count: reader.u32()?,
                    lvl: reader.byte()?,
                });
            }
            Items::Children(children)
        };
        reader.finish()?;
        Ok(Self::new(level, items))
    }

    /// Split `items` into pages at `level`, each closing after an item whose level exceeds it.
    #[must_use]
    pub fn chunk(level: u8, items: Items) -> Vec<Self> {
        let mut pages = Vec::new();
        match items {
            Items::Leaves(leaves) => {
                let mut open = Vec::new();
                for leaf in leaves {
                    let closes = Digest::level(&leaf.first.bytes()) > level;
                    open.push(leaf);
                    if closes {
                        pages.push(Self::new(level, Items::Leaves(std::mem::take(&mut open))));
                    }
                }
                if !open.is_empty() {
                    pages.push(Self::new(level, Items::Leaves(open)));
                }
            }
            Items::Children(children) => {
                let mut open = Vec::new();
                for child in children {
                    let closes = child.lvl > level;
                    open.push(child);
                    if closes {
                        pages.push(Self::new(level, Items::Children(std::mem::take(&mut open))));
                    }
                }
                if !open.is_empty() {
                    pages.push(Self::new(level, Items::Children(open)));
                }
            }
        }
        pages
    }
}

/// Runs joined where id-consecutive and cut into leaves at offsets that are multiples of 256.
#[must_use]
pub fn leaves(runs: &[Run]) -> Vec<Run> {
    let mut joined: Vec<Run> = Vec::new();
    for run in runs {
        if run.is_empty() {
            continue;
        }
        match joined.last_mut() {
            Some(last) if last.joins(run) => last.text.push_str(&run.text),
            _ => joined.push(run.clone()),
        }
    }
    let mut out = Vec::with_capacity(joined.len());
    for run in &joined {
        Digest::cut(run, &mut out);
    }
    out
}

/// Where a tree reads the pages it does not hold: the device's store.
pub trait Load {
    fn load(&self, id: &Id) -> Result<Page, Error>;
}

/// A text field's visible tree while it is edited: the pages read and written so far, and the
/// stored pages its edits superseded.
pub struct Tree<'a> {
    load: &'a dyn Load,
    top: Option<(Id, u8)>,
    count: u32,
    cache: HashMap<Id, Rc<Page>>,
    written: HashSet<Id>,
    superseded: HashSet<Id>,
}

impl<'a> Tree<'a> {
    #[must_use]
    pub fn new(load: &'a dyn Load, top: Option<(Id, u8)>, count: u32) -> Self {
        Self {
            load,
            top,
            count,
            cache: HashMap::new(),
            written: HashSet::new(),
            superseded: HashSet::new(),
        }
    }

    #[must_use]
    pub const fn top(&self) -> Option<(Id, u8)> {
        self.top
    }

    #[must_use]
    pub const fn count(&self) -> u32 {
        self.count
    }

    #[must_use]
    pub fn root(&self) -> [u8; 32] {
        Digest::root(self.top)
    }

    /// The pages written that the tree still reaches, and the stored pages it no longer does.
    #[must_use]
    pub fn changes(&self) -> (Vec<Rc<Page>>, Vec<Id>) {
        let written = self
            .written
            .iter()
            .filter_map(|id| self.cache.get(id).cloned())
            .collect();
        let dropped = self
            .superseded
            .iter()
            .filter(|id| !self.written.contains(*id))
            .copied()
            .collect();
        (written, dropped)
    }

    fn page(&mut self, id: &Id) -> Result<Rc<Page>, Error> {
        if let Some(page) = self.cache.get(id) {
            return Ok(Rc::clone(page));
        }
        let page = Rc::new(self.load.load(id)?);
        self.cache.insert(*id, Rc::clone(&page));
        Ok(page)
    }

    fn write(&mut self, page: Page) -> Child {
        let child = page.child();
        self.written.insert(page.id);
        self.cache.insert(page.id, Rc::new(page));
        child
    }

    fn supersede(&mut self, id: Id) {
        if !self.written.remove(&id) {
            self.superseded.insert(id);
        }
    }

    /// The page at `level` holding scalar `rank` (the last page for `rank == count`) and the
    /// rank its first scalar has.
    fn at(&mut self, level: u8, rank: u32) -> Result<(Rc<Page>, u32), Error> {
        let (id, _) = self.top.ok_or(Error::Mismatch("a page of an empty tree"))?;
        let mut page = self.page(&id)?;
        let mut start = 0u32;
        while page.level > level {
            let Items::Children(children) = &page.items else {
                return Err(Error::Mismatch("a leaf page above level 0"));
            };
            let mut chosen = None;
            let mut first = start;
            for (index, child) in children.iter().enumerate() {
                if rank < first + child.count || index + 1 == children.len() {
                    chosen = Some(child.id);
                    break;
                }
                first += child.count;
            }
            let id = chosen.ok_or(Error::Mismatch("an empty page"))?;
            start = first;
            page = self.page(&id)?;
        }
        Ok((page, start))
    }

    /// The pages at `level` covering scalars `lo..=hi`, and the ranks they span.
    fn span(&mut self, level: u8, lo: u32, hi: u32) -> Result<(u32, u32, Vec<Rc<Page>>), Error> {
        let (page, start) = self.at(level, lo)?;
        let mut end = start + page.count;
        let mut pages = vec![page];
        while end <= hi && end < self.count {
            let (page, _) = self.at(level, end)?;
            end += page.count;
            pages.push(page);
        }
        Ok((start, end, pages))
    }

    /// The scalar at `rank`.
    pub fn id(&mut self, rank: u32) -> Result<Option<Scalar>, Error> {
        if rank >= self.count {
            return Ok(None);
        }
        let (page, start) = self.at(0, rank)?;
        let Items::Leaves(leaves) = &page.items else {
            return Err(Error::Mismatch("a child page at level 0"));
        };
        Ok(Runs(leaves.clone()).id(rank - start))
    }

    /// The text of scalars `rank..rank + len`.
    pub fn text(&mut self, rank: u32, len: u32) -> Result<String, Error> {
        let mut out = String::new();
        let mut at = rank;
        let end = rank + len;
        while at < end {
            let (page, start) = self.at(0, at)?;
            let Items::Leaves(leaves) = &page.items else {
                return Err(Error::Mismatch("a child page at level 0"));
            };
            let mut first = start;
            for leaf in leaves {
                let len = leaf.len();
                let from = at.max(first);
                let to = end.min(first + len);
                if from < to {
                    out.extend(
                        leaf.text
                            .chars()
                            .skip((from - first) as usize)
                            .take((to - from) as usize),
                    );
                }
                first += len;
            }
            at = start + page.count;
        }
        Ok(out)
    }

    /// Every leaf, in visible order.
    pub fn leaves(&mut self) -> Result<Vec<Run>, Error> {
        let mut out = Vec::new();
        let mut at = 0;
        while at < self.count {
            let (page, start) = self.at(0, at)?;
            if let Items::Leaves(leaves) = &page.items {
                out.extend(leaves.iter().cloned());
            }
            at = start + page.count;
        }
        Ok(out)
    }

    /// Replace scalars `lo..hi` with `runs`, placed at `lo`.
    pub fn replace(&mut self, lo: u32, hi: u32, runs: &[Run]) -> Result<(), Error> {
        let inserted: u32 = runs.iter().map(Run::len).sum();
        let total = self.count;
        let Some((_, top)) = self.top else {
            let pages = Page::chunk(0, Items::Leaves(leaves(runs)));
            self.count = inserted;
            return self.settle(0, pages);
        };
        // The leaves either side of the edit join into it where they continue it.
        let (mut a, mut b, pages) = self.span(0, lo.saturating_sub(1), hi.min(total - 1))?;
        let mut region = Runs::default();
        for page in pages {
            self.supersede(page.id);
            if let Items::Leaves(leaves) = &page.items {
                region.0.extend(leaves.iter().cloned());
            }
        }
        region.delete(lo - a, hi - lo);
        let mut at = lo - a;
        for run in runs {
            region.insert(at, run.first, &run.text);
            at += run.len();
        }
        let mut items = Items::Leaves(leaves(&region.0));
        let mut level = 0u8;
        loop {
            while !items.closed(level) && b < total {
                let (page, _) = self.at(level, b)?;
                self.supersede(page.id);
                b += page.count;
                match (&mut items, &page.items) {
                    (Items::Leaves(into), Items::Leaves(from)) => into.extend(from.iter().cloned()),
                    (Items::Children(into), Items::Children(from)) => {
                        into.extend(from.iter().cloned());
                    }
                    _ => return Err(Error::Mismatch("pages of two kinds at one level")),
                }
            }
            let fresh = Page::chunk(level, items);
            if level == top {
                self.count = total - (hi - lo) + inserted;
                return self.settle(level, fresh);
            }
            let (pa, pb, parents) = self.span(level + 1, a, b - 1)?;
            let mut children = Vec::new();
            let mut placed = false;
            let mut pos = pa;
            for parent in parents {
                self.supersede(parent.id);
                let Items::Children(held) = &parent.items else {
                    return Err(Error::Mismatch("a leaf page above level 0"));
                };
                for child in held {
                    if pos < a || pos >= b {
                        children.push(child.clone());
                    } else if !placed {
                        placed = true;
                        for page in &fresh {
                            children.push(page.child());
                        }
                    }
                    pos += child.count;
                }
            }
            for page in fresh {
                self.write(page);
            }
            items = Items::Children(children);
            a = pa;
            b = pb;
            level += 1;
        }
    }

    /// Make `pages`, the whole of the old top's level, the tree: grow while a level's pages do
    /// not form one unclosed page, then drop single-child tops a lower level stands for.
    fn settle(&mut self, level: u8, pages: Vec<Page>) -> Result<(), Error> {
        let mut level = level;
        let mut pages = pages;
        let top = loop {
            if pages.is_empty() {
                self.top = None;
                return Ok(());
            }
            if pages.len() == 1 && pages[0].lvl <= level {
                let page = pages.remove(0);
                let child = self.write(page);
                break child.id;
            }
            let children = pages.into_iter().map(|page| self.write(page)).collect();
            level += 1;
            pages = Page::chunk(level, Items::Children(children));
        };
        let mut top = top;
        while level > 0 {
            let page = self.page(&top)?;
            let Items::Children(children) = &page.items else {
                break;
            };
            match children.as_slice() {
                [only] if only.lvl < level => {
                    self.supersede(top);
                    top = only.id;
                    level -= 1;
                }
                _ => break,
            }
        }
        self.top = Some((top, level));
        Ok(())
    }
}

/// The visible tree built from runs in visible order, as a snapshot installs it.
#[derive(Default)]
pub struct Builder {
    /// The run being gathered: maximal and id-consecutive across the runs fed.
    pending: Option<Run>,
    /// Per level, the open page's items and how many pages closed there.
    levels: Vec<(Items, usize)>,
    pub pages: Vec<Page>,
    count: u32,
}

impl Builder {
    pub fn feed(&mut self, runs: &[Run]) {
        for run in runs {
            self.count += run.len();
            match &mut self.pending {
                Some(pending) if pending.joins(run) => pending.text.push_str(&run.text),
                _ => {
                    if let Some(done) = self.pending.replace(run.clone()) {
                        self.flush(&done);
                    }
                }
            }
            // A leaf ends at every clock that is a multiple of 256, so every leaf of the run but
            // its last is final however the run grows: build them now, and keep a run of one
            // leaf at most, whatever size the field typed in one run is.
            if let Some(pending) = self.pending.take() {
                let mut cut = Vec::new();
                Digest::cut(&pending, &mut cut);
                let last = cut.pop();
                for leaf in cut {
                    let lvl = Digest::level(&leaf.first.bytes());
                    self.push(0, lvl, Item::Leaf(leaf));
                }
                self.pending = last;
            }
        }
    }

    fn flush(&mut self, run: &Run) {
        let mut cut = Vec::new();
        Digest::cut(run, &mut cut);
        for leaf in cut {
            let lvl = Digest::level(&leaf.first.bytes());
            self.push(0, lvl, Item::Leaf(leaf));
        }
    }

    fn push(&mut self, level: usize, lvl: u8, item: Item) {
        if self.levels.len() <= level {
            let empty = if level == 0 {
                Items::Leaves(Vec::new())
            } else {
                Items::Children(Vec::new())
            };
            self.levels.push((empty, 0));
        }
        match (&mut self.levels[level].0, item) {
            (Items::Leaves(leaves), Item::Leaf(leaf)) => leaves.push(leaf),
            (Items::Children(children), Item::Child(child)) => children.push(child),
            _ => {}
        }
        if usize::from(lvl) > level {
            self.close(level);
        }
    }

    fn close(&mut self, level: usize) {
        let empty = if level == 0 {
            Items::Leaves(Vec::new())
        } else {
            Items::Children(Vec::new())
        };
        let items = std::mem::replace(&mut self.levels[level].0, empty);
        self.levels[level].1 += 1;
        if items.is_empty() {
            return;
        }
        let page = Page::new(u8::try_from(level).unwrap_or(u8::MAX), items);
        let child = page.child();
        self.pages.push(page);
        self.push(level + 1, child.lvl, Item::Child(child));
    }

    /// The top page's id and level and the scalars under it.
    #[must_use]
    pub fn finish(mut self) -> (Option<(Id, u8)>, u32, Vec<Page>) {
        if let Some(done) = self.pending.take() {
            self.flush(&done);
        }
        let mut level = 0;
        let top = loop {
            let Some((open, closed)) = self.levels.get(level) else {
                break None;
            };
            if *closed == 0 {
                let empty = Items::Children(Vec::new());
                let items = std::mem::replace(&mut self.levels[level].0, empty);
                let page = Page::new(u8::try_from(level).unwrap_or(u8::MAX), items);
                let top = (page.id, page.level);
                self.pages.push(page);
                break Some(top);
            }
            if !open.is_empty() {
                self.close(level);
            }
            level += 1;
        };
        (top, self.count, self.pages)
    }
}

enum Item {
    Leaf(Run),
    Child(Child),
}
