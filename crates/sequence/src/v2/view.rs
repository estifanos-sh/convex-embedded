//! A container's view tree (architecture v2 §3.2): its visible leaves in order, with their content,
//! in the content-defined pages of protocol §2.5. A level-`j` page closes after an item whose
//! key's level exceeds `j`, pages of pages up to the first level that closes none, so the shape is
//! a function of the leaves alone and the top digest is the old grammar's tree digest.
//!
//! The tree lives in memory, a page holding its children by pointer, shared with every retained
//! version that holds it. An edit re-chunks, level by level, only the pages whose items it changed
//! and a page after them whose closing item it removed; every other page stays as it was. Digests
//! are taken when a root is read, each new page hashed once, and `persist` writes the pages made
//! since as rows.

use std::sync::Arc;
use std::sync::OnceLock;

use crate::digest::Digest;
use crate::error::Error;

use super::store::{Key, Nodes, Page, Position, Tree};

/// A leaf: its key (which names it and draws its level), its weight (scalars or items) and its
/// bytes in the grammar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Leaf {
    pub key: Arc<[u8]>,
    pub weight: u64,
    pub bytes: Arc<[u8]>,
    /// What the leaf renders that its bytes hold only as a digest (a mark's value, an item's
    /// slot), kept beside them and never hashed.
    pub data: Option<Arc<[u8]>>,
}

/// An item as a page's row holds it: a leaf, or a child page's key.
#[derive(Clone, Debug)]
pub enum Node {
    Leaf(Leaf),
    Page(Key),
}

/// One item of a page's row, with what its parent knows of it.
#[derive(Clone, Debug)]
pub struct Item {
    pub node: Node,
    pub digest: Option<[u8; 32]>,
    pub lvl: u8,
    pub weight: u64,
    pub leaves: u64,
}

/// A page as its row holds it.
#[derive(Clone)]
pub struct ViewPage {
    pub position: Position,
    pub items: Vec<Item>,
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
}

/// One item of a page in memory.
#[derive(Clone, Debug)]
struct Slot {
    held: Held,
    digest: Option<[u8; 32]>,
    lvl: u8,
    weight: u64,
    leaves: u64,
}

/// A page in memory: its level, the key of its first leaf (its position's anchor), its items,
/// and the version its row was written at, none before it is.
#[derive(Clone, Debug)]
struct Block {
    level: u8,
    anchor: Arc<[u8]>,
    slots: Vec<Slot>,
    written: OnceLock<u64>,
}

/// One container's view tree, by the item naming its top page.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub container: u32,
    /// Which of the container's views this is: its content, or a rich text's marks.
    pub tree: Tree,
    top: Option<Slot>,
    /// Keys of rows the tree stopped holding, retired at the next persist.
    gone: Vec<Key>,
}

impl Slot {
    fn leaf(leaf: Leaf) -> Self {
        Self {
            lvl: Digest::level(&leaf.key),
            weight: leaf.weight,
            leaves: 1,
            digest: None,
            held: Held::Leaf(leaf),
        }
    }

    /// The key of the first leaf under the item.
    fn first(&self) -> Arc<[u8]> {
        match &self.held {
            Held::Leaf(leaf) => Arc::clone(&leaf.key),
            Held::Page(block) => Arc::clone(&block.anchor),
        }
    }
}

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
        }
    }

    #[must_use]
    pub fn leaves(&self) -> u64 {
        self.top.as_ref().map_or(0, |top| top.leaves)
    }

    #[must_use]
    pub fn weight(&self) -> u64 {
        self.top.as_ref().map_or(0, |top| top.weight)
    }

    /// The top page's level, one less than the tree's height.
    #[must_use]
    pub fn height(&self) -> u8 {
        match &self.top {
            Some(Slot {
                held: Held::Page(block),
                ..
            }) => block.level + 1,
            _ => 0,
        }
    }

    fn position(&self, level: u8, anchor: &Arc<[u8]>) -> Position {
        Position {
            tree: self.tree,
            container: self.container,
            level,
            anchor: Arc::clone(anchor),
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
            match &slot.held {
                Held::Leaf(leaf) => return Ok(Some((index, before, leaf.clone()))),
                Held::Page(block) => {
                    let mut next = None;
                    for child in &block.slots {
                        if at < before + child.weight {
                            next = Some(child);
                            break;
                        }
                        before += child.weight;
                        index += child.leaves;
                    }
                    slot =
                        next.ok_or_else(|| Error::mismatch("a view page short of its weight"))?;
                }
            }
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
            match &slot.held {
                Held::Leaf(leaf) => return Ok(Some((before, leaf.clone()))),
                Held::Page(block) => {
                    let mut next = None;
                    for child in &block.slots {
                        if left < child.leaves {
                            next = Some(child);
                            break;
                        }
                        left -= child.leaves;
                        before += child.weight;
                    }
                    slot =
                        next.ok_or_else(|| Error::mismatch("a view page short of its leaves"))?;
                }
            }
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
                if at >= from && at < to {
                    if let Held::Leaf(leaf) = &slot.held {
                        before.get_or_insert(weight);
                        out.push(leaf.clone());
                    }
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

    /// The level-`level` page holding leaf `leaf` (the last page for the leaf past the end), the
    /// index of its first leaf and the weight before it.
    fn page_at(&self, level: u8, leaf: u64) -> Result<(Arc<Block>, u64, u64), Error> {
        let Some(Slot {
            held: Held::Page(top),
            ..
        }) = &self.top
        else {
            return Err(Error::mismatch("a view with no page"));
        };
        let mut block = Arc::clone(top);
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
            block = match next.map(|child| &child.held) {
                Some(Held::Page(child)) => Arc::clone(child),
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
        let Some(Slot {
            held: Held::Page(top),
            ..
        }) = &mut self.top
        else {
            return Err(Error::mismatch("a view with no page"));
        };
        let mut block = Arc::make_mut(top);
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
            block = match &mut block.slots[index].held {
                Held::Page(child) => Arc::make_mut(child),
                Held::Leaf(_) => return Err(Error::mismatch("a view page level out of order")),
            };
        }
        let id = std::ptr::from_ref::<Block>(block) as usize;
        let gone = block
            .written
            .get()
            .map(|version| (*version, Arc::clone(&block.anchor)));
        let slots = std::mem::take(&mut block.slots);
        if let Some((version, anchor)) = gone {
            let position = self.position(level, &anchor);
            self.gone.push(Key { position, version });
        }
        Ok((slots, id))
    }

    /// Replace leaves `from..to` by `leaves`. Nothing is hashed here: the pages it makes carry
    /// no digest until a root is read (`digest`), which hashes each of them once.
    pub fn replace(&mut self, from: u64, to: u64, leaves: Vec<Leaf>) -> Result<(), Error> {
        let old = match &self.top {
            Some(Slot {
                held: Held::Page(block),
                ..
            }) => Some(block.level),
            _ => None,
        };
        let total = self.leaves();
        let mut slots: Vec<Slot> = leaves.into_iter().map(Slot::leaf).collect();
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
            let mut sizes = Vec::new();
            let mut open = 0;
            for slot in &region {
                open += 1;
                if slot.lvl > level {
                    sizes.push(open);
                    open = 0;
                }
            }
            let closed = sizes.len();
            if open > 0 {
                sizes.push(open);
            }
            // Each page takes its items into a vector of its own size: a page cut off the front
            // of the region would keep the region's whole capacity, and a level of them would
            // hold the square of its items.
            let mut pages = Vec::with_capacity(sizes.len());
            let mut items = region.into_iter();
            for size in sizes {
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

    /// The old tree's pages above `level`, which a tree that now tops out at `level` drops, and
    /// each page of `level` under them that the edit did not take, whole.
    fn abandon(&mut self, level: u8, taken: &[usize]) {
        let Some(Slot {
            held: Held::Page(top),
            ..
        }) = &self.top
        else {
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
                if let Held::Page(child) = &slot.held {
                    stack.push(Arc::clone(child));
                }
            }
        }
    }

    /// A page the tree stops holding: its row is retired once written.
    fn leave(&mut self, block: &Block) {
        if let Some(version) = block.written.get().copied() {
            self.gone.push(Key {
                position: self.position(block.level, &block.anchor),
                version,
            });
        }
    }

    /// A subtree the tree stops holding, every row of it retired.
    fn drop_tree(&mut self, block: &Arc<Block>) {
        let mut stack = vec![Arc::clone(block)];
        while let Some(block) = stack.pop() {
            if block.written.get().copied().is_none() {
                continue;
            }
            self.leave(&block);
            for slot in &block.slots {
                if let Held::Page(child) = &slot.held {
                    stack.push(Arc::clone(child));
                }
            }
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
                if let Held::Page(child) = &slot.held {
                    if !below.contains(&identity(child)) {
                        self.drop_tree(child);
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
        let lvl = slots.last().map_or(0, |slot| slot.lvl);
        let weight = slots.iter().map(|slot| slot.weight).sum();
        let leaves = slots.iter().map(|slot| slot.leaves).sum();
        let anchor = slots
            .first()
            .map_or_else(|| Arc::from(&[][..]), Slot::first);
        Slot {
            held: Held::Page(Arc::new(Block {
                level,
                anchor,
                slots,
                written: OnceLock::new(),
            })),
            digest: None,
            lvl,
            weight,
            leaves,
        }
    }

    /// `slot`'s digest, hashing the leaves and pages under it that lack theirs.
    fn fill(slot: &mut Slot, hashes: &mut Hashes) -> [u8; 32] {
        if let Some(digest) = slot.digest {
            return digest;
        }
        let digest = match &mut slot.held {
            Held::Leaf(leaf) => {
                hashes.leaves += 1;
                Digest::leaf(&leaf.bytes)
            }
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

    /// The tree digest, `tree(L)` of protocol §2.5, hashing whatever is not yet hashed.
    pub fn digest(&mut self, hashes: &mut Hashes) -> [u8; 32] {
        let Some(top) = &mut self.top else {
            return Digest::tree(None);
        };
        let digest = Self::fill(top, hashes);
        let level = match &top.held {
            Held::Page(block) => block.level,
            Held::Leaf(_) => 0,
        };
        Digest::tree(Some((digest, level)))
    }

    /// Every leaf in order: a whole-value read.
    #[must_use]
    pub fn all(&self) -> Vec<Leaf> {
        let mut out = Vec::new();
        let mut stack: Vec<&Slot> = self.top.iter().collect();
        while let Some(slot) = stack.pop() {
            match &slot.held {
                Held::Leaf(leaf) => out.push(leaf.clone()),
                Held::Page(block) => stack.extend(block.slots.iter().rev()),
            }
        }
        out
    }

    /// Write every page made since the last persist as a row at the store's version (each
    /// hashed first), and retire the rows the tree stopped holding: the top item as a parent
    /// would name it.
    pub fn persist(
        &mut self,
        nodes: &mut dyn Nodes,
        hashes: &mut Hashes,
    ) -> Result<Option<Item>, Error> {
        for key in std::mem::take(&mut self.gone) {
            nodes.retire(&key)?;
        }
        self.digest(hashes);
        match &self.top {
            Some(top) => Ok(Some(self.store(nodes, top)?)),
            None => Ok(None),
        }
    }

    fn store(&self, nodes: &mut dyn Nodes, slot: &Slot) -> Result<Item, Error> {
        let node = match &slot.held {
            Held::Leaf(leaf) => Node::Leaf(leaf.clone()),
            Held::Page(block) => {
                let position = self.position(block.level, &block.anchor);
                let key = if let Some(version) = block.written.get().copied() {
                    Key { position, version }
                } else {
                    let mut items = Vec::with_capacity(block.slots.len());
                    for child in &block.slots {
                        items.push(self.store(nodes, child)?);
                    }
                    let key = nodes.write(Page::View(ViewPage { position, items }))?;
                    block.written.get_or_init(|| key.version);
                    key
                };
                Node::Page(key)
            }
        };
        Ok(Item {
            node,
            digest: slot.digest,
            lvl: slot.lvl,
            weight: slot.weight,
            leaves: slot.leaves,
        })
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
            Some(item) => Some(Self::load(nodes, item)?),
            None => None,
        };
        Ok(view)
    }

    fn load(nodes: &dyn Nodes, item: &Item) -> Result<Slot, Error> {
        let held = match &item.node {
            Node::Leaf(leaf) => Held::Leaf(leaf.clone()),
            Node::Page(key) => {
                let page = nodes.read(key)?;
                let page = page.view()?;
                let mut slots = Vec::with_capacity(page.items.len());
                for child in &page.items {
                    slots.push(Self::load(nodes, child)?);
                }
                Held::Page(Arc::new(Block {
                    level: key.position.level,
                    anchor: Arc::clone(&key.position.anchor),
                    slots,
                    written: OnceLock::from(key.version),
                }))
            }
        };
        Ok(Slot {
            held,
            digest: item.digest,
            lvl: item.lvl,
            weight: item.weight,
            leaves: item.leaves,
        })
    }
}

impl Item {
    /// `(0x00 lp(key) u64(weight) lp(bytes) opt(lp(data)) | 0x01 key) opt(digest) u8(lvl) u64(weight)
    /// u64(leaves)`.
    pub fn write(&self, out: &mut value::Writer) {
        match &self.node {
            Node::Leaf(leaf) => {
                out.byte(0);
                out.bytes(&leaf.key);
                out.u64(leaf.weight);
                out.bytes(&leaf.bytes);
                out.option(leaf.data.as_ref(), &mut |out, data| out.bytes(data));
            }
            Node::Page(key) => {
                out.byte(1);
                key.write(out);
            }
        }
        out.option(self.digest.as_ref(), &mut |out, digest| out.raw(digest));
        out.byte(self.lvl);
        out.u64(self.weight);
        out.u64(self.leaves);
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let node = match reader.tag(2)? {
            0 => Node::Leaf(Leaf {
                key: Arc::from(reader.bytes()?),
                weight: reader.u64()?,
                bytes: Arc::from(reader.bytes()?),
                data: reader.option(&mut |reader| reader.bytes())?.map(Arc::from),
            }),
            _ => Node::Page(Key::read(reader)?),
        };
        let digest = reader.option(&mut |reader| {
            let at = reader.at();
            reader
                .take(32)?
                .try_into()
                .map_err(|_| reader.refusal_at(at, "a digest"))
        })?;
        Ok(Self {
            node,
            digest,
            lvl: reader.byte()?,
            weight: reader.u64()?,
            leaves: reader.u64()?,
        })
    }
}

impl ViewPage {
    /// `position count item*`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        self.position.write(&mut out);
        out.count(self.items.len());
        for item in &self.items {
            item.write(&mut out);
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut reader = value::Reader::new(bytes);
        let position = Position::read(&mut reader)?;
        let count = reader.count()?;
        let mut items = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            items.push(Item::read(&mut reader)?);
        }
        reader.finish()?;
        Ok(Self { position, items })
    }
}
