//! A container's view tree (architecture v2 §3.2): its visible leaves in order, with their content,
//! in the content-defined pages of protocol §2.5. A level-`j` page closes after an item whose
//! key's level exceeds `j`, pages of pages up to the first level that closes none, so the shape is
//! a function of the leaves alone and the top digest is the old grammar's tree digest. A page is a
//! row at its position (level and first leaf key) and names its children's exact keys and
//! digests. An edit re-chunks, level by level, only the pages whose items it changed and a page
//! after them whose closing item it removed, and writes them; an unchanged page keeps its row.
//! Digests are taken when a writer asks for them: a canonical step hashes the pages it wrote, and a
//! fold that only reads values hashes nothing.

use std::rc::Rc;

use crate::digest::Digest;
use crate::error::Error;

use super::store::{Key, Nodes, Page, Position, Tree};

/// A leaf: its key (which names it and draws its level), its weight (scalars or items) and its
/// bytes in the grammar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Leaf {
    pub key: Rc<[u8]>,
    pub weight: u64,
    pub bytes: Rc<[u8]>,
}

#[derive(Clone, Debug)]
pub enum Node {
    Leaf(Leaf),
    Page(Key),
}

/// One item of a page: a leaf, or a child page with what its parent knows of it.
#[derive(Clone, Debug)]
pub struct Item {
    pub node: Node,
    pub digest: Option<[u8; 32]>,
    pub lvl: u8,
    pub weight: u64,
    pub leaves: u64,
}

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

/// One container's view tree, by the item naming its top page.
#[derive(Clone, Debug, Default)]
pub struct View {
    pub container: u32,
    pub top: Option<Item>,
}

impl Item {
    fn leaf(leaf: Leaf, hash: Option<&mut Hashes>) -> Self {
        let digest = hash.map(|hashes| {
            hashes.leaves += 1;
            Digest::leaf(&leaf.bytes)
        });
        Self {
            lvl: Digest::level(&leaf.key),
            weight: leaf.weight,
            leaves: 1,
            digest,
            node: Node::Leaf(leaf),
        }
    }

    /// The key of the first leaf under the item.
    fn first(&self) -> Rc<[u8]> {
        match &self.node {
            Node::Leaf(leaf) => Rc::clone(&leaf.key),
            Node::Page(key) => Rc::clone(&key.position.anchor),
        }
    }
}

impl View {
    #[must_use]
    pub const fn new(container: u32) -> Self {
        Self {
            container,
            top: None,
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
            Some(Item {
                node: Node::Page(key),
                ..
            }) => key.position.level + 1,
            _ => 0,
        }
    }

    fn page(nodes: &dyn Nodes, key: &Key) -> Result<Rc<Page>, Error> {
        nodes.read(key)
    }

    /// The leaf holding weight `at`: its index, the weight before it, and the leaf.
    pub fn locate(&self, nodes: &dyn Nodes, at: u64) -> Result<Option<(u64, u64, Leaf)>, Error> {
        let Some(top) = &self.top else {
            return Ok(None);
        };
        if at >= top.weight {
            return Ok(None);
        }
        let mut item = top.clone();
        let mut index = 0u64;
        let mut before = 0u64;
        loop {
            match &item.node {
                Node::Leaf(leaf) => return Ok(Some((index, before, leaf.clone()))),
                Node::Page(key) => {
                    let page = Self::page(nodes, key)?;
                    let mut next = None;
                    for child in &page.view()?.items {
                        if at < before + child.weight {
                            next = Some(child.clone());
                            break;
                        }
                        before += child.weight;
                        index += child.leaves;
                    }
                    item =
                        next.ok_or_else(|| Error::mismatch("a view page short of its weight"))?;
                }
            }
        }
    }

    /// The leaf at `index`, and the weight before it.
    pub fn leaf(&self, nodes: &dyn Nodes, index: u64) -> Result<Option<(u64, Leaf)>, Error> {
        let Some(top) = &self.top else {
            return Ok(None);
        };
        if index >= top.leaves {
            return Ok(None);
        }
        let mut item = top.clone();
        let mut left = index;
        let mut before = 0u64;
        loop {
            match &item.node {
                Node::Leaf(leaf) => return Ok(Some((before, leaf.clone()))),
                Node::Page(key) => {
                    let page = Self::page(nodes, key)?;
                    let mut next = None;
                    for child in &page.view()?.items {
                        if left < child.leaves {
                            next = Some(child.clone());
                            break;
                        }
                        left -= child.leaves;
                        before += child.weight;
                    }
                    item =
                        next.ok_or_else(|| Error::mismatch("a view page short of its leaves"))?;
                }
            }
        }
    }

    /// Leaves `from..to`, and the weight before them: one descent, then the pages that follow.
    pub fn span(&self, nodes: &dyn Nodes, from: u64, to: u64) -> Result<(u64, Vec<Leaf>), Error> {
        let mut out = Vec::new();
        if from >= to {
            return Ok((0, out));
        }
        let (key, mut at, mut weight) = self.page_at(nodes, 0, from)?;
        let mut page = Self::page(nodes, &key)?;
        let mut before = None;
        loop {
            for item in &page.view()?.items {
                if at >= from && at < to {
                    if let Node::Leaf(leaf) = &item.node {
                        before.get_or_insert(weight);
                        out.push(leaf.clone());
                    }
                }
                at += item.leaves;
                weight += item.weight;
            }
            if at >= to || at >= self.leaves() {
                break;
            }
            let (next, start, held) = self.page_at(nodes, 0, at)?;
            if start != at {
                return Err(Error::mismatch("view pages that do not tile their level"));
            }
            page = Self::page(nodes, &next)?;
            weight = held;
        }
        Ok((before.unwrap_or(weight), out))
    }

    /// The level-`level` page holding leaf `leaf` (the last page for the leaf past the end), and
    /// the index of its first leaf.
    fn page_at(&self, nodes: &dyn Nodes, level: u8, leaf: u64) -> Result<(Key, u64, u64), Error> {
        let Some(Item {
            node: Node::Page(top),
            ..
        }) = &self.top
        else {
            return Err(Error::mismatch("a view with no page"));
        };
        let mut key = top.clone();
        let mut start = 0u64;
        let mut weight = 0u64;
        loop {
            let page = Self::page(nodes, &key)?;
            if key.position.level == level {
                return Ok((key, start, weight));
            }
            let items = &page.view()?.items;
            let mut next = None;
            let count = items.len();
            for (index, child) in items.iter().enumerate() {
                if leaf < start + child.leaves || index + 1 == count {
                    next = Some(child);
                    break;
                }
                start += child.leaves;
                weight += child.weight;
            }
            match next.map(|child| &child.node) {
                Some(Node::Page(child)) => key = child.clone(),
                _ => return Err(Error::mismatch("a view page level out of order")),
            }
        }
    }

    /// Replace leaves `from..to` by `leaves`. Nothing is hashed here: the pages it writes carry
    /// no digest until a root is read (`digest`), which hashes each of them once.
    pub fn replace(
        &mut self,
        nodes: &mut dyn Nodes,
        from: u64,
        to: u64,
        leaves: Vec<Leaf>,
    ) -> Result<(), Error> {
        let old = match &self.top {
            Some(Item {
                node: Node::Page(key),
                ..
            }) => Some(key.position.level),
            _ => None,
        };
        let total = self.leaves();
        let mut items: Vec<Item> = leaves
            .into_iter()
            .map(|leaf| Item::leaf(leaf, None))
            .collect();
        let (mut low, mut high) = (from, to);
        let mut level = 0u8;
        let mut below: Vec<Key> = Vec::new();
        loop {
            let mut taken = Vec::new();
            let (region, start, end) = if old.is_some_and(|top| level <= top) {
                self.region(
                    nodes,
                    level,
                    (low, high),
                    std::mem::take(&mut items),
                    &below,
                    &mut taken,
                )?
            } else {
                (std::mem::take(&mut items), 0, total)
            };
            let whole = start == 0 && end >= total;
            if region.is_empty() && whole {
                self.abandon(nodes, level, &taken)?;
                self.top = None;
                return Ok(());
            }
            let mut sizes = Vec::new();
            let mut open = 0;
            for item in &region {
                open += 1;
                if item.lvl > level {
                    sizes.push(open);
                    open = 0;
                }
            }
            let closed = sizes.len();
            if open > 0 {
                sizes.push(open);
            }
            let mut pages = Vec::with_capacity(sizes.len());
            let mut rest = region;
            for size in sizes {
                let tail = if size < rest.len() {
                    rest.split_off(size)
                } else {
                    Vec::new()
                };
                let part = std::mem::replace(&mut rest, tail);
                pages.push(self.write(nodes, level, part, None)?);
            }
            if whole && closed == 0 {
                self.abandon(nodes, level, &taken)?;
                self.top = pages.pop();
                return Ok(());
            }
            items = pages;
            low = start;
            high = end;
            below = taken;
            level += 1;
        }
    }

    /// The old tree's pages above `level`, which a tree that now tops out at `level` drops: each
    /// taken, and each page of `level` under them that the edit did not take retired whole.
    fn abandon(&self, nodes: &mut dyn Nodes, level: u8, taken: &[Key]) -> Result<(), Error> {
        let Some(Item {
            node: Node::Page(top),
            ..
        }) = &self.top
        else {
            return Ok(());
        };
        if top.position.level <= level {
            return Ok(());
        }
        let mut stack = vec![top.clone()];
        while let Some(key) = stack.pop() {
            if key.position.level == level {
                if !taken.contains(&key) {
                    nodes.retire(&key)?;
                }
                continue;
            }
            if let Page::View(page) = &*nodes.take(&key)? {
                for item in &page.items {
                    if let Node::Page(child) = &item.node {
                        stack.push(child.clone());
                    }
                }
            }
        }
        Ok(())
    }

    fn region(
        &self,
        nodes: &mut dyn Nodes,
        level: u8,
        (low, high): (u64, u64),
        mut items: Vec<Item>,
        below: &[Key],
        taken: &mut Vec<Key>,
    ) -> Result<(Vec<Item>, u64, u64), Error> {
        let total = self.leaves();
        let (mut key, start, _) = self.page_at(nodes, level, low)?;
        let mut region: Vec<Item> = Vec::new();
        let mut at = start;
        let mut placed = false;
        loop {
            let mut held = match Page::owned(nodes.take(&key)?) {
                Page::View(page) => page.items,
                Page::Order(_) => return Err(Error::mismatch("a view key names an order page")),
            };
            taken.push(key);
            // The items of this page that fall in the replaced leaves, and where the new go.
            let mut cut = (held.len(), held.len());
            let mut put = held.len();
            let mut offset = at;
            for (index, item) in held.iter().enumerate() {
                let end = offset + item.leaves;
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
                std::mem::take(&mut items)
            };
            let gone = cut.1.saturating_sub(cut.0);
            let put = if gone > 0 { cut.0 } else { put };
            // A child page the level below did not take was skipped whole: its subtree leaves.
            for item in held.splice(put..put + gone, new) {
                if let Node::Page(child) = &item.node {
                    if !below.contains(child) {
                        nodes.retire(child)?;
                    }
                }
            }
            if region.is_empty() {
                region = held;
            } else {
                region.append(&mut held);
            }
            if !placed && at >= low {
                region.append(&mut items);
                placed = true;
            }
            let closes = region.last().is_some_and(|item| item.lvl > level);
            if at >= total || (at >= high && closes) {
                break;
            }
            // Pages wholly inside the replaced leaves leave whole: the walk goes on from the one
            // holding the last of them, and the level above retires the rest.
            let target = if at < high { (high - 1).max(at) } else { at };
            let (next, next_start, _) = self.page_at(nodes, level, target)?;
            if next_start < at || (target == at && next_start != at) {
                return Err(Error::mismatch("view pages that do not tile their level"));
            }
            at = next_start;
            key = next;
        }
        Ok((region, start, at))
    }

    fn write(
        &self,
        nodes: &mut dyn Nodes,
        level: u8,
        mut items: Vec<Item>,
        hashes: Option<&mut Hashes>,
    ) -> Result<Item, Error> {
        let digest = match hashes {
            Some(hashes) => {
                for item in &mut items {
                    if item.digest.is_none() {
                        *item = self.fill(nodes, item, hashes)?;
                    }
                }
                hashes.pages += 1;
                let digests: Vec<[u8; 32]> = items.iter().filter_map(|item| item.digest).collect();
                Some(Digest::page(level, &digests))
            }
            None => None,
        };
        let lvl = items.last().map_or(0, |item| item.lvl);
        let weight = items.iter().map(|item| item.weight).sum();
        let leaves = items.iter().map(|item| item.leaves).sum();
        let position = Position {
            tree: Tree::View,
            container: self.container,
            level,
            anchor: items[0].first(),
        };
        let key = nodes.write(Page::View(ViewPage { position, items }))?;
        Ok(Item {
            node: Node::Page(key),
            digest,
            lvl,
            weight,
            leaves,
        })
    }

    /// `item` with its digest, hashing the leaves and rewriting the pages under it that lack
    /// theirs.
    fn fill(&self, nodes: &mut dyn Nodes, item: &Item, hashes: &mut Hashes) -> Result<Item, Error> {
        if item.digest.is_some() {
            return Ok(item.clone());
        }
        match &item.node {
            Node::Leaf(leaf) => Ok(Item::leaf(leaf.clone(), Some(hashes))),
            Node::Page(key) => {
                let items = match Page::owned(nodes.take(key)?) {
                    Page::View(page) => page.items,
                    Page::Order(_) => {
                        return Err(Error::mismatch("a view key names an order page"));
                    }
                };
                self.write(nodes, key.position.level, items, Some(hashes))
            }
        }
    }

    /// The tree digest, `tree(L)` of protocol §2.5, hashing whatever is not yet hashed.
    pub fn digest(
        &mut self,
        nodes: &mut dyn Nodes,
        hashes: &mut Hashes,
    ) -> Result<[u8; 32], Error> {
        let Some(top) = &self.top else {
            return Ok(Digest::tree(None));
        };
        let top = self.fill(nodes, top, hashes)?;
        let level = match &top.node {
            Node::Page(key) => key.position.level,
            Node::Leaf(_) => 0,
        };
        let digest = top.digest.unwrap_or([0; 32]);
        self.top = Some(top);
        Ok(Digest::tree(Some((digest, level))))
    }

    /// Every leaf in order: a whole-value read.
    pub fn all(&self, nodes: &dyn Nodes) -> Result<Vec<Leaf>, Error> {
        let mut out = Vec::new();
        let mut stack: Vec<Item> = self.top.iter().cloned().collect();
        while let Some(item) = stack.pop() {
            match item.node {
                Node::Leaf(leaf) => out.push(leaf),
                Node::Page(key) => {
                    let page = Self::page(nodes, &key)?;
                    stack.extend(page.view()?.items.iter().rev().cloned());
                }
            }
        }
        Ok(out)
    }

    /// Every page of this version with its key, top first.
    pub fn nodes(&self, nodes: &dyn Nodes, out: &mut Vec<(Key, Rc<Page>)>) -> Result<(), Error> {
        let mut stack: Vec<Key> = match &self.top {
            Some(Item {
                node: Node::Page(key),
                ..
            }) => vec![key.clone()],
            _ => Vec::new(),
        };
        while let Some(key) = stack.pop() {
            let page = Self::page(nodes, &key)?;
            for item in &page.view()?.items {
                if let Node::Page(child) = &item.node {
                    stack.push(child.clone());
                }
            }
            out.push((key, page));
        }
        Ok(())
    }
}

impl ViewPage {
    /// `position count item*`, `item := (0x00 lp(key) u64(weight) lp(bytes) | 0x01 key)
    /// opt(digest) u8(lvl) u64(weight) u64(leaves)`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        self.position.write(&mut out);
        out.count(self.items.len());
        for item in &self.items {
            match &item.node {
                Node::Leaf(leaf) => {
                    out.byte(0);
                    out.bytes(&leaf.key);
                    out.u64(leaf.weight);
                    out.bytes(&leaf.bytes);
                }
                Node::Page(key) => {
                    out.byte(1);
                    key.write(&mut out);
                }
            }
            out.option(item.digest.as_ref(), &mut |out, digest| out.raw(digest));
            out.byte(item.lvl);
            out.u64(item.weight);
            out.u64(item.leaves);
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut reader = value::Reader::new(bytes);
        let position = Position::read(&mut reader)?;
        let count = reader.count()?;
        let mut items = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            let node = match reader.tag(2)? {
                0 => Node::Leaf(Leaf {
                    key: Rc::from(reader.bytes()?),
                    weight: reader.u64()?,
                    bytes: Rc::from(reader.bytes()?),
                }),
                _ => Node::Page(Key::read(&mut reader)?),
            };
            let digest = reader.option(&mut |reader| {
                let at = reader.at();
                reader
                    .take(32)?
                    .try_into()
                    .map_err(|_| reader.refusal_at(at, "a digest"))
            })?;
            items.push(Item {
                node,
                digest,
                lvl: reader.byte()?,
                weight: reader.u64()?,
                leaves: reader.u64()?,
            });
        }
        reader.finish()?;
        Ok(Self { position, items })
    }
}
