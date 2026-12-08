//! A sequence held as pages (arch/chunk-parts.md): runs of consecutive elements, each at most
//! [`PAGE`] bytes and [`rows`] elements, shared between copies until one of them writes it. A copy
//! of a chunk copies its pages' pointers, and a write copies the one page it reaches first when
//! another copy holds it, so a fold of an unbounded chunk costs the pages its ops touch
//! (docs/spec/fields/log.yaml, Paged), and that copy weighs in memory at most what a leaf node
//! on its path does, whatever an element weighs against its encoding. A page is a part of one
//! document, never one any key, map or record names.
//!
//! The pages are the leaves of a counted B-tree whose nodes, like the pages, are shared between
//! copies until one writes them: each node keeps the elements and pages under it, so finding an
//! element, a page or a partition point is one descent, `O(log pages)`, however long the chunk
//! grows, and a write copies the nodes on its path.
//!
//! Each page and node carries the id of the document a store last wrote it as, cleared by any
//! write to it, so a store tells what it holds without holding a copy that would make every
//! later write copy its path.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

/// The page bound: the bytes a page holds at most, the bound a deployment's fold cuts a chunk at.
pub const PAGE: usize = 4096;

/// The pages or nodes a node holds before it splits, as `tree::NODE_CHILDREN`.
const NODE: usize = 32;

/// The elements a page of `T` holds before it splits: as many as weigh in memory what a full leaf
/// node does, [`NODE`] pages' handles, so the page a write copies costs no more than the leaf on
/// its path however wide an element is; at most [`NODE`], and at least two, so a split leaves two
/// pages.
const fn rows<T>() -> usize {
    let row = size_of::<T>();
    let leaf = NODE * size_of::<Page<T>>();
    if row == 0 || leaf / row > NODE {
        NODE
    } else if leaf / row < 2 {
        2
    } else {
        leaf / row
    }
}

/// An element's bytes as its chunk's codec spells it after `prev`, the element before it in its
/// page: a page weighs what its elements encode to.
pub trait Weighed {
    /// Whether its bytes read the element before it, so an edit weighs the element after those it
    /// changes again; an element spelled alone weighs the same wherever it stands.
    const CHAINED: bool = true;

    fn bytes(&self, prev: Option<&Self>) -> usize;

    /// The chars it holds, which each page and node sums, so the chars before an element are one
    /// descent: none for an element that holds none.
    fn chars(&self) -> usize {
        0
    }
}

#[cfg(feature = "counters")]
thread_local! {
    /// The pages and nodes descents, scans and recounts have looked at on this thread, and the
    /// elements weighed. Bench counters only: shipped builds hold no state.
    static STEPS: Cell<u64> = const { Cell::new(0) };
    static WEIGHED: Cell<u64> = const { Cell::new(0) };
}

/// The pages and nodes looked at on this thread so far.
#[cfg(feature = "counters")]
#[must_use]
pub fn steps() -> u64 {
    STEPS.with(Cell::get)
}

/// The elements weighed on this thread so far: an edit weighs at most four, the two weights it
/// changes before and after (amp-engine.md, fix 2).
#[cfg(feature = "counters")]
#[must_use]
pub fn weighed() -> u64 {
    WEIGHED.with(Cell::get)
}

#[cfg_attr(
    not(feature = "counters"),
    expect(unused_variables, reason = "counted only by the bench")
)]
fn step(n: usize) {
    #[cfg(feature = "counters")]
    STEPS.with(|steps| steps.set(steps.get() + u64::try_from(n).unwrap_or(u64::MAX)));
}

/// The elements of a page to change, with room for `more`: a page another holds is copied once,
/// at the size it is to grow to, rather than at its length and then again. A page it owns grows
/// as one vector does, but never past the most a page holds before it splits: a doubling past
/// that would leave each half of the split holding room no page reaches.
#[expect(
    clippy::rc_buffer,
    reason = "a page's elements, held as `Page` holds them"
)]
fn own<'a, T: Clone>(items: &'a mut Rc<Vec<T>>, stored: &Cell<u32>, more: usize) -> &'a mut Vec<T> {
    stored.set(0);
    if Rc::get_mut(items).is_none() {
        #[cfg(feature = "counters")]
        let _copy = crate::Phase::enter("pages: copy");
        let mut copy = Vec::with_capacity(items.len() + more);
        copy.extend_from_slice(items);
        *items = Rc::new(copy);
    }
    let items = Rc::make_mut(items);
    let need = items.len() + more;
    if need > items.capacity() {
        #[cfg(feature = "counters")]
        let _grow = crate::Phase::enter("pages: grow");
        if (items.capacity() * 2).max(need) <= rows::<T>() + 1 {
            items.reserve(more);
        } else {
            items.reserve_exact((rows::<T>() + 1).max(need) - items.len());
        }
    }
    items
}

/// Room for one more child in a node's `kids`: grown as one vector does, but never past the one
/// child more than [`NODE`] that splits the node, so a node copied at its length and then given a
/// child allocates its width once more, not twice.
fn room<K>(kids: &mut Vec<K>) {
    if kids.len() < kids.capacity() {
        return;
    }
    if kids.capacity() * 2 <= NODE + 1 {
        kids.reserve(1);
    } else {
        kids.reserve_exact((NODE + 1).max(kids.len() + 1) - kids.len());
    }
}

/// `item`'s bytes after `prev`, counted.
fn weight<T: Weighed>(item: &T, prev: Option<&T>) -> usize {
    #[cfg(feature = "counters")]
    WEIGHED.with(|weighed| weighed.set(weighed.get() + 1));
    item.bytes(prev)
}

/// The bytes of `items` in order, each weighed after the one before it.
fn weigh<T: Weighed>(items: &[T]) -> usize {
    let mut prev = None;
    let mut bytes = 0;
    for item in items {
        bytes += weight(item, prev);
        prev = Some(item);
    }
    bytes
}

/// The weights of `items` from `from` to before `to`, the first after the one before it: what an
/// edit between them changes, for an element's weight reads only the one before it.
fn window<T: Weighed>(items: &[T], from: usize, to: usize) -> usize {
    let to = to.min(items.len());
    let mut bytes = 0;
    for at in from..to {
        if let Some(item) = items.get(at) {
            bytes += weight(item, at.checked_sub(1).and_then(|prev| items.get(prev)));
        }
    }
    bytes
}

/// The chars `items` hold.
fn tally<T: Weighed>(items: &[T]) -> usize {
    items.iter().map(Weighed::chars).sum()
}

/// The chars of `items` from `from` to before `to`.
fn span<T: Weighed>(items: &[T], from: usize, to: usize) -> usize {
    tally(items.get(from..to.min(items.len())).unwrap_or_default())
}

/// `held`'s elements `from..to` replaced by `change`, with room for `more`, its bytes moved by
/// the weights of `from..to` before against those of `from..to` after, `to` moved by the
/// elements the change added or took, and, for elements that read the one before them
/// ([`Weighed::CHAINED`]), the element after them weighed both times too: every other weight
/// reads the same element before it, so the page stays exact; its chars move by those of
/// `from..to` alike.
fn reweigh<T: Clone + Weighed, R>(
    held: &mut Page<T>,
    (from, to): (usize, usize),
    more: usize,
    change: impl FnOnce(&mut Vec<T>) -> R,
) -> R {
    let items = own(&mut held.items, &held.stored, more);
    let next = usize::from(T::CHAINED);
    let (was, had) = (window(items, from, to + next), span(items, from, to));
    let before = items.len();
    let out = change(items);
    let to = (to + items.len()).saturating_sub(before);
    held.bytes = narrow(wide(held.bytes).saturating_sub(was) + window(items, from, to + next));
    held.chars = held.chars.saturating_sub(had) + span(items, from, to);
    out
}

/// A page's bytes or a node's pages as it holds them: a page's bytes are at most the page bound
/// and one element past it, which a document's own bound keeps far inside a `u32`, so each
/// shares a word with the id a store wrote it as.
fn narrow(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn wide(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

/// The document id a store wrote a page or node as, as a mark holds it: none is 0.
fn stored(mark: &Cell<u32>) -> Option<u32> {
    mark.get().checked_sub(1)
}

/// One page: its elements, shared between copies, their bytes and their chars, and the document
/// a store last wrote it as.
#[derive(Debug)]
pub struct Page<T> {
    #[expect(
        clippy::rc_buffer,
        reason = "a page's copy grows and shrinks in place once it is its own (Rc::make_mut), which a shared slice cannot"
    )]
    items: Rc<Vec<T>>,
    bytes: u32,
    stored: Cell<u32>,
    chars: usize,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Page<u8>>() == 24 && size_of::<Node<u8>>() == 56);

impl<T> Page<T> {
    fn new(items: Vec<T>, bytes: usize, chars: usize) -> Self {
        Self {
            items: Rc::new(items),
            bytes: narrow(bytes),
            stored: Cell::new(0),
            chars,
        }
    }

    #[must_use]
    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// The document a store last wrote it as, none once anything wrote to it since.
    #[must_use]
    pub fn stored(&self) -> Option<u32> {
        stored(&self.stored)
    }

    /// Written by a store as document `id`.
    pub fn store(&self, id: u32) {
        self.stored.set(id.wrapping_add(1));
    }
}

impl<T> Clone for Page<T> {
    fn clone(&self) -> Self {
        Self {
            items: Rc::clone(&self.items),
            bytes: self.bytes,
            stored: self.stored.clone(),
            chars: self.chars,
        }
    }
}

/// A node of the page tree: the elements, pages and chars under it, its children, and the
/// document a store last wrote it as.
#[derive(Debug)]
struct Node<T> {
    len: usize,
    pages: u32,
    chars: usize,
    stored: Cell<u32>,
    kids: Kids<T>,
}

#[derive(Debug)]
enum Kids<T> {
    Pages(Vec<Page<T>>),
    Nodes(Vec<Rc<Node<T>>>),
}

impl<T> Clone for Node<T> {
    fn clone(&self) -> Self {
        Self {
            len: self.len,
            pages: self.pages,
            chars: self.chars,
            stored: Cell::new(0),
            kids: match &self.kids {
                Kids::Pages(pages) => Kids::Pages(pages.clone()),
                Kids::Nodes(nodes) => Kids::Nodes(nodes.clone()),
            },
        }
    }
}

impl<T> Node<T> {
    fn leaf(pages: Vec<Page<T>>) -> Self {
        let mut node = Self {
            len: 0,
            pages: 0,
            chars: 0,
            stored: Cell::new(0),
            kids: Kids::Pages(pages),
        };
        node.recount();
        node
    }

    fn branch(nodes: Vec<Rc<Self>>) -> Self {
        let mut node = Self {
            len: 0,
            pages: 0,
            chars: 0,
            stored: Cell::new(0),
            kids: Kids::Nodes(nodes),
        };
        node.recount();
        node
    }

    /// Its children.
    fn width(&self) -> usize {
        match &self.kids {
            Kids::Pages(pages) => pages.len(),
            Kids::Nodes(nodes) => nodes.len(),
        }
    }

    fn recount(&mut self) {
        step(self.width());
        let pages;
        (self.len, pages, self.chars) = match &self.kids {
            Kids::Pages(pages) => pages
                .iter()
                .fold((0, pages.len(), 0), |(len, n, chars), page| {
                    (len + page.items.len(), n, chars + page.chars)
                }),
            Kids::Nodes(nodes) => nodes.iter().fold((0, 0, 0), |(len, pages, chars), node| {
                (len + node.len, pages + node.paged(), chars + node.chars)
            }),
        };
        self.pages = narrow(pages);
    }

    /// The pages under it.
    fn paged(&self) -> usize {
        wide(self.pages)
    }

    /// Its children from the first past what `keep` children hold, as nodes of their own; it
    /// keeps the first `keep`.
    fn split(&mut self, keep: usize) -> Self {
        let kids = match &mut self.kids {
            Kids::Pages(pages) => Kids::Pages(pages.split_off(keep)),
            Kids::Nodes(nodes) => Kids::Nodes(nodes.split_off(keep)),
        };
        self.recount();
        let mut rest = Self {
            len: 0,
            pages: 0,
            chars: 0,
            stored: Cell::new(0),
            kids,
        };
        rest.recount();
        rest
    }

    /// `next`'s children after its own.
    fn absorb(&mut self, next: Self) {
        match (&mut self.kids, next.kids) {
            (Kids::Pages(pages), Kids::Pages(more)) => pages.extend(more),
            (Kids::Nodes(nodes), Kids::Nodes(more)) => nodes.extend(more),
            _ => {}
        }
        self.recount();
    }

    /// The levels of nodes from it down to its leaves: none for a leaf.
    fn height(&self) -> usize {
        let mut node = self;
        let mut height = 0;
        while let Kids::Nodes(nodes) = &node.kids {
            let Some(first) = nodes.first() else {
                break;
            };
            step(1);
            (node, height) = (first, height + 1);
        }
        height
    }

    fn last_page(&self) -> Option<&Page<T>> {
        step(1);
        match &self.kids {
            Kids::Pages(pages) => pages.last(),
            Kids::Nodes(nodes) => nodes.last().and_then(|node| node.last_page()),
        }
    }

    /// The leaf holding element `index`, its pages, and the elements before it; for
    /// `index == len`, the last leaf.
    fn leaf_at(&self, index: usize) -> Option<(&[Page<T>], usize)> {
        self.leaf_in(index).map(|leaf| (leaf.pages, leaf.before))
    }

    /// The leaf holding element `index`, as [`Node::leaf_at`], with the leaves beside it under
    /// its parent.
    fn leaf_in(&self, index: usize) -> Option<Leaf<'_, T>> {
        let mut node = self;
        let mut before = 0;
        let (mut siblings, mut kid): (&[Rc<Self>], usize) = (&[], 0);
        loop {
            match &node.kids {
                Kids::Pages(pages) => {
                    return Some(Leaf {
                        pages,
                        before,
                        len: node.len,
                        after: siblings.get(kid + 1..).unwrap_or_default(),
                        prior: siblings.get(..kid).unwrap_or_default(),
                    });
                }
                Kids::Nodes(nodes) => {
                    let at;
                    (kid, at) = place(nodes.iter().map(|node| node.len), index - before);
                    before += index - before - at;
                    siblings = nodes;
                    node = nodes.get(kid)?;
                }
            }
        }
    }

    /// The first index whose element `pred` answers false for, under this node.
    fn partition_point(&self, pred: &dyn Fn(&T) -> bool) -> usize {
        match &self.kids {
            Kids::Pages(pages) => {
                let kid = pages.partition_point(|page| {
                    step(1);
                    page.items.last().is_some_and(pred)
                });
                step(kid);
                let before: usize = pages.iter().take(kid).map(|page| page.items.len()).sum();
                before
                    + pages
                        .get(kid)
                        .map_or_default(|page| page.items.partition_point(pred))
            }
            Kids::Nodes(nodes) => {
                let kid = nodes.partition_point(|node| {
                    node.last_page()
                        .and_then(|page| page.items.last())
                        .is_some_and(pred)
                });
                step(kid);
                let before: usize = nodes.iter().take(kid).map(|node| node.len).sum();
                before
                    + nodes
                        .get(kid)
                        .map_or_default(|node| node.partition_point(pred))
            }
        }
    }

    /// The element `order` finds under this node with its index, or the index it would stand at,
    /// the elements in its order: one descent, each level's child the first whose last element
    /// is not before it, as [`Node::partition_point`] takes it.
    fn search(&self, order: &dyn Fn(&T) -> std::cmp::Ordering) -> Result<(usize, &T), usize> {
        let before = |each: &T| order(each) == std::cmp::Ordering::Less;
        let mut node = self;
        let mut skipped = 0;
        loop {
            match &node.kids {
                Kids::Nodes(nodes) => {
                    let kid = nodes.partition_point(|node| {
                        node.last_page()
                            .and_then(|page| page.items.last())
                            .is_some_and(before)
                    });
                    step(kid);
                    skipped += nodes.iter().take(kid).map(|node| node.len).sum::<usize>();
                    node = nodes.get(kid).ok_or(skipped)?;
                }
                Kids::Pages(pages) => {
                    let kid = pages.partition_point(|page| {
                        step(1);
                        page.items.last().is_some_and(before)
                    });
                    step(kid);
                    skipped += pages
                        .iter()
                        .take(kid)
                        .map(|page| page.items.len())
                        .sum::<usize>();
                    let page = pages.get(kid).ok_or(skipped)?;
                    let at = page.items.partition_point(before);
                    return match page.items.get(at) {
                        Some(each) if order(each) == std::cmp::Ordering::Equal => {
                            Ok((skipped + at, each))
                        }
                        _ => Err(skipped + at),
                    };
                }
            }
        }
    }
}

/// A leaf a descent found: its pages, the elements before it and under it, and its parent's other
/// children after it and before it.
struct Leaf<'a, T> {
    pages: &'a [Page<T>],
    before: usize,
    len: usize,
    after: &'a [Rc<Node<T>>],
    prior: &'a [Rc<Node<T>>],
}

/// The child of `lens` holding element `index` and its place in it; for `index` past them all,
/// the last child and past its end.
fn place(lens: impl ExactSizeIterator<Item = usize>, index: usize) -> (usize, usize) {
    let last = lens.len().saturating_sub(1);
    let mut at = index;
    for (kid, n) in lens.enumerate() {
        step(1);
        if at < n || kid == last {
            return (kid, at);
        }
        at -= n;
    }
    (0, 0)
}

/// A change to a leaf: its pages, the page holding the element sought and its place there.
type Change<'a, T, R> = dyn FnMut(&mut Vec<Page<T>>, usize, usize) -> R + 'a;

impl<T: Clone> Node<T> {
    /// The leaf holding element `index` changed by `change`, given its pages, the page and the
    /// place in it; each node on the way copied when another copy holds it, and settled after.
    /// A branch's counts move by its changed child's, for settling its children moves
    /// children between nodes and keeps their sum, so only a leaf counts its pages again.
    fn edit<R>(this: &mut Rc<Self>, index: usize, change: &mut Change<'_, T, R>) -> R {
        #[cfg(feature = "counters")]
        let copied = crate::Phase::enter("pages: node copy");
        let node = open(this);
        #[cfg(feature = "counters")]
        drop(copied);
        let (out, moved) = match &mut node.kids {
            Kids::Pages(pages) => {
                let (page, at) = place(pages.iter().map(|page| page.items.len()), index);
                (change(pages, page, at), None)
            }
            Kids::Nodes(nodes) => {
                let (kid, at) = place(nodes.iter().map(|node| node.len), index);
                let (out, moved) = if let Some(node) = nodes.get_mut(kid) {
                    let was = (node.len, node.paged(), node.chars);
                    let out = Self::edit(node, at, change);
                    (out, Some((was, (node.len, node.paged(), node.chars))))
                } else {
                    (change(&mut Vec::new(), 0, 0), Some(((0, 0, 0), (0, 0, 0))))
                };
                settle_nodes(nodes, kid);
                (out, moved)
            }
        };
        match moved {
            Some((was, now)) => {
                step(1);
                node.len = node.len - was.0 + now.0;
                node.pages = narrow(node.paged() - was.1 + now.1);
                node.chars = node.chars - was.2 + now.2;
            }
            None => node.recount(),
        }
        out
    }

    /// Every element changed by `change`, each page and node settled after.
    fn each(this: &mut Rc<Self>, change: &mut dyn FnMut(&mut T))
    where
        T: Weighed,
    {
        let node = open(this);
        match &mut node.kids {
            Kids::Pages(pages) => {
                for page in pages.iter_mut() {
                    let items = own(&mut page.items, &page.stored, 0);
                    items.iter_mut().for_each(&mut *change);
                    page.bytes = narrow(weigh(items));
                    page.chars = tally(items);
                }
                let mut page = pages.len();
                while page > 0 {
                    page -= 1;
                    settle(pages, page);
                }
            }
            Kids::Nodes(nodes) => {
                for node in nodes.iter_mut() {
                    Self::each(node, change);
                }
                let mut kid = nodes.len();
                while kid > 0 {
                    kid -= 1;
                    settle_nodes(nodes, kid);
                }
            }
        }
        node.recount();
    }
}

/// The node to change: copied when another copy holds it, and no longer the document a store
/// wrote.
fn open<T: Clone>(this: &mut Rc<Node<T>>) -> &mut Node<T> {
    let node = Rc::make_mut(this);
    node.stored.set(0);
    node
}

/// Node `kid` within the node bound: removed when empty, cut into nodes at most the bound wide
/// past it, joined with a neighbour when both together hold at most half of it, as pages are.
fn settle_nodes<T: Clone>(nodes: &mut Vec<Rc<Node<T>>>, kid: usize) {
    let Some(node) = nodes.get_mut(kid) else {
        return;
    };
    let width = node.width();
    if width == 0 {
        nodes.remove(kid);
        return;
    }
    if width > NODE {
        let parts = width.div_ceil(NODE);
        let each = width.div_ceil(parts);
        let node = open(node);
        let mut rest = node.split(each);
        let mut at = kid + 1;
        while rest.width() > each {
            let after = rest.split(each);
            room(nodes);
            nodes.insert(at, Rc::new(rest));
            at += 1;
            rest = after;
        }
        room(nodes);
        nodes.insert(at, Rc::new(rest));
        return;
    }
    for (left, right) in [(kid, kid + 1), (kid.wrapping_sub(1), kid)] {
        let (Some(a), Some(b)) = (nodes.get(left), nodes.get(right)) else {
            continue;
        };
        if a.width() + b.width() <= NODE / 2 {
            let b = Rc::unwrap_or_clone(nodes.remove(right));
            if let Some(a) = nodes.get_mut(left) {
                open(a).absorb(b);
            }
            return;
        }
    }
}

/// A node of a [`Pages`] tree and everything under it, shared with the tree: a store holds each
/// node as a document of its own, so a flush writes the nodes a write copied, the one path it
/// changed, never the tree whole.
pub struct Tree<T>(Rc<Node<T>>);

impl<T> Clone for Tree<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> Tree<T> {
    /// The document a store last wrote its node as, none once anything wrote to it since.
    #[must_use]
    pub fn stored(&self) -> Option<u32> {
        stored(&self.0.stored)
    }

    /// Its node written by a store as document `id`.
    pub fn store(&self, id: u32) {
        self.0.stored.set(id.wrapping_add(1));
    }

    /// Its pages, for a leaf.
    #[must_use]
    pub fn pages(&self) -> Option<&[Page<T>]> {
        match &self.0.kids {
            Kids::Pages(pages) => Some(pages),
            Kids::Nodes(_) => None,
        }
    }

    /// Its children, none for a leaf.
    pub fn nodes(&self) -> impl Iterator<Item = Self> + '_ {
        let nodes = match &self.0.kids {
            Kids::Pages(_) => &[][..],
            Kids::Nodes(nodes) => nodes.as_slice(),
        };
        nodes.iter().map(|node| Self(Rc::clone(node)))
    }

    /// The levels of nodes from it down to its leaves: none for a leaf.
    #[must_use]
    pub fn height(&self) -> usize {
        self.0.height()
    }

    /// A node over `nodes`, each as tall as the others; none when there are none or past the
    /// node bound.
    #[must_use]
    pub fn branch(nodes: Vec<Self>) -> Option<Self> {
        let height = nodes.first()?.height();
        if nodes.len() > NODE || nodes.iter().any(|node| node.height() != height) {
            return None;
        }
        Some(Self(Rc::new(Node::branch(
            nodes.into_iter().map(|node| node.0).collect(),
        ))))
    }
}

impl<T: Weighed> Tree<T> {
    /// A leaf over `pages`, each one page as it was held; none when there are none, past the
    /// node bound, or one is empty.
    #[must_use]
    pub fn leaf(pages: Vec<Vec<T>>) -> Option<Self> {
        if pages.is_empty() || pages.len() > NODE || pages.iter().any(Vec::is_empty) {
            return None;
        }
        let pages = pages
            .into_iter()
            .map(|page| {
                let (bytes, chars) = (weigh(&page), tally(&page));
                Page::new(page, bytes, chars)
            })
            .collect();
        Some(Self(Rc::new(Node::leaf(pages))))
    }
}

impl<T> From<Option<Tree<T>>> for Pages<T> {
    fn from(tree: Option<Tree<T>>) -> Self {
        Self {
            root: tree.map(|tree| tree.0),
        }
    }
}

/// The pages of a [`Pages`] in order, from either end: each end walks its leaf, and the count of
/// pages left stops the two where they meet.
/// A leaf's pages walked, the next leaf is the one beside it under its parent, so a walk of every
/// page descends from the root once a parent rather than once a leaf.
pub struct Parts<'a, T> {
    root: Option<&'a Node<T>>,
    /// The element the leaf after `pages` starts at.
    next: usize,
    pages: std::slice::Iter<'a, Page<T>>,
    /// The leaves after the one of `pages` under its parent.
    after: std::slice::Iter<'a, Rc<Node<T>>>,
    /// The element the leaf of `back` starts at.
    start: usize,
    back: std::slice::Iter<'a, Page<T>>,
    /// The leaves before the one of `back` under its parent.
    prior: std::slice::Iter<'a, Rc<Node<T>>>,
    left: usize,
}

impl<'a, T> Parts<'a, T> {
    /// The pages from the one holding element `index` on, and the place of `index` in it.
    fn from(root: Option<&'a Node<T>>, index: usize) -> (Self, usize) {
        let Some(leaf) = root.and_then(|node| node.leaf_in(index)) else {
            return (
                Self {
                    root,
                    next: 0,
                    pages: [].iter(),
                    after: [].iter(),
                    start: 0,
                    back: [].iter(),
                    prior: [].iter(),
                    left: 0,
                },
                0,
            );
        };
        let (pages, before) = (leaf.pages, leaf.before);
        let (page, at) = place(pages.iter().map(|page| page.items.len()), index - before);
        let next = before + leaf.len;
        let skipped = pages.get(..page).map_or_default(<[Page<T>]>::len);
        let total = root.map_or_default(Node::paged);
        let behind: usize = root.map_or_default(|node| pages_before(node, before)) + skipped;
        (
            Self {
                root,
                next,
                pages: pages.get(page..).unwrap_or_default().iter(),
                after: leaf.after.iter(),
                start: root.map_or_default(|node| node.len),
                back: [].iter(),
                prior: [].iter(),
                left: total - behind,
            },
            at,
        )
    }
}

/// The pages under `node` before element `index`, which starts a leaf.
fn pages_before<T>(node: &Node<T>, index: usize) -> usize {
    let mut node = node;
    let (mut pages, mut at) = (0, index);
    loop {
        match &node.kids {
            Kids::Pages(_) => return pages,
            Kids::Nodes(nodes) => {
                let mut next = None;
                for kid in nodes {
                    step(1);
                    if at < kid.len || at == 0 {
                        next = Some(kid);
                        break;
                    }
                    at -= kid.len;
                    pages += kid.paged();
                }
                match next {
                    Some(kid) => node = kid,
                    None => return pages,
                }
            }
        }
    }
}

impl<'a, T> Iterator for Parts<'a, T> {
    type Item = &'a Page<T>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.left == 0 {
                return None;
            }
            if let Some(page) = self.pages.next() {
                self.left -= 1;
                return Some(page);
            }
            if let Some(leaf) = self.after.next() {
                step(1);
                if let Kids::Pages(pages) = &leaf.kids {
                    self.next += leaf.len;
                    self.pages = pages.iter();
                    continue;
                }
            }
            let leaf = self.root?.leaf_in(self.next)?;
            self.next = leaf.before + leaf.len;
            self.pages = leaf.pages.iter();
            self.after = leaf.after.iter();
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.left, Some(self.left))
    }
}

impl<T> DoubleEndedIterator for Parts<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        loop {
            if self.left == 0 {
                return None;
            }
            if let Some(page) = self.back.next_back() {
                self.left -= 1;
                return Some(page);
            }
            if let Some(leaf) = self.prior.next_back() {
                step(1);
                if let Kids::Pages(pages) = &leaf.kids {
                    self.start -= leaf.len;
                    self.back = pages.iter();
                    continue;
                }
            }
            let leaf = self.root?.leaf_in(self.start.checked_sub(1)?)?;
            self.start = leaf.before;
            self.back = leaf.pages.iter();
            self.prior = leaf.prior.iter();
        }
    }
}

impl<T> ExactSizeIterator for Parts<'_, T> {}

/// The elements of a [`Pages`] in order.
pub type Iter<'a, T> = std::iter::FlatMap<
    Parts<'a, T>,
    std::slice::Iter<'a, T>,
    fn(&'a Page<T>) -> std::slice::Iter<'a, T>,
>;

/// No page is empty, and no node.
#[derive(Debug)]
pub struct Pages<T> {
    root: Option<Rc<Node<T>>>,
}

impl<T> Clone for Pages<T> {
    fn clone(&self) -> Self {
        Self {
            root: self.root.as_ref().map(Rc::clone),
        }
    }
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self { root: None }
    }
}

impl<T: PartialEq> PartialEq for Pages<T> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl<T: Eq> Eq for Pages<T> {}

/// Whether a page of `n` elements weighing `bytes` ends before an element weighing `weighs`
/// after its last: each page filled to half the bounds, as a split leaves its halves, so a fold
/// over a copy copies the one page an edit reaches, with room for it, and never splits it too.
const fn cuts<T>(n: usize, bytes: usize, weighs: usize) -> bool {
    n > 0 && (bytes + weighs > PAGE / 2 || n >= rows::<T>() / 2)
}

/// Where elements read in order go: a list of them, or the pages they fill.
pub trait Sink<T> {
    fn put(&mut self, item: T);
    /// The element put last.
    fn last(&self) -> Option<&T>;
}

impl<T> Sink<T> for Vec<T> {
    fn put(&mut self, item: T) {
        self.push(item);
    }

    fn last(&self) -> Option<&T> {
        <[T]>::last(self)
    }
}

/// Pages filled from elements in order, cut as [`Pages::from`] cuts a list of them: each element
/// moves once, from a buffer one page long into the page it ends in, so a decode builds no list
/// of every element to cut into pages after.
pub struct Fill<T> {
    pages: Vec<Page<T>>,
    page: Vec<T>,
    bytes: usize,
}

impl<T: Clone + Weighed> Fill<T> {
    /// To be filled with at most `n` elements, which a page's buffer holds room for up to its
    /// bound.
    #[must_use]
    pub fn new(n: usize) -> Self {
        Self {
            pages: Vec::new(),
            page: Vec::with_capacity(n.min(rows::<T>() / 2).max(1)),
            bytes: 0,
        }
    }

    fn cut(&mut self) {
        let mut items = Vec::with_capacity(self.page.len());
        items.append(&mut self.page);
        let chars = tally(&items);
        self.pages.push(Page::new(items, self.bytes, chars));
    }

    /// The pages filled: elements that fit half a page are that page as they were put.
    #[must_use]
    pub fn finish(mut self) -> Pages<T> {
        if self.pages.is_empty() && !self.page.is_empty() {
            let chars = tally(&self.page);
            return Pages::built(vec![Page::new(self.page, self.bytes, chars)]);
        }
        if !self.page.is_empty() {
            self.cut();
        }
        Pages::built(self.pages)
    }
}

impl<T: Clone + Weighed> Sink<T> for Fill<T> {
    fn put(&mut self, item: T) {
        let weighs = weight(&item, self.page.last());
        if cuts::<T>(self.page.len(), self.bytes, weighs) {
            self.cut();
            self.bytes = weight(&item, None);
        } else {
            self.bytes += weighs;
        }
        self.page.push(item);
    }

    fn last(&self) -> Option<&T> {
        self.page.last()
    }
}

impl<T: Clone + Weighed> From<Vec<T>> for Pages<T> {
    /// The elements cut into pages in order ([`cuts`]). Elements that fit half a page are that
    /// page as they are.
    fn from(items: Vec<T>) -> Self {
        let mut cuts = Vec::new();
        let (mut n, mut bytes) = (0, 0);
        let mut prev: Option<&T> = None;
        for item in &items {
            let weighs = weight(item, prev);
            if self::cuts::<T>(n, bytes, weighs) {
                cuts.push((n, bytes));
                (n, bytes) = (0, weight(item, None));
            } else {
                bytes += weighs;
            }
            n += 1;
            prev = Some(item);
        }
        if items.is_empty() {
            return Self::default();
        }
        if cuts.is_empty() {
            let chars = tally(&items);
            return Self::built(vec![Page::new(items, bytes, chars)]);
        }
        cuts.push((n, bytes));
        let mut pages = Vec::with_capacity(cuts.len());
        let mut rest = items.into_iter();
        for (n, bytes) in cuts {
            let items: Vec<T> = rest.by_ref().take(n).collect();
            let chars = tally(&items);
            pages.push(Page::new(items, bytes, chars));
        }
        Self::built(pages)
    }
}

impl<T: Clone + Weighed> FromIterator<T> for Pages<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let iter = iter.into_iter();
        let mut fill = Fill::new(iter.size_hint().0);
        for item in iter {
            fill.put(item);
        }
        fill.finish()
    }
}

impl<T: Clone> IntoIterator for Pages<T> {
    type Item = T;
    type IntoIter = std::iter::FlatMap<
        std::vec::IntoIter<Page<T>>,
        std::vec::IntoIter<T>,
        fn(Page<T>) -> std::vec::IntoIter<T>,
    >;

    fn into_iter(self) -> Self::IntoIter {
        let pages = self.into_pages();
        let owned: fn(Page<T>) -> std::vec::IntoIter<T> =
            |page| Rc::unwrap_or_clone(page.items).into_iter();
        pages.into_iter().flat_map(owned)
    }
}

impl<'a, T> IntoIterator for &'a Pages<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

/// The pages under `node` in order, moved out of the nodes no other copy holds.
fn gather<T>(node: Rc<Node<T>>, out: &mut Vec<Page<T>>) {
    match Rc::try_unwrap(node) {
        Ok(node) => match node.kids {
            Kids::Pages(pages) => out.extend(pages),
            Kids::Nodes(nodes) => {
                for node in nodes {
                    gather(node, out);
                }
            }
        },
        Err(shared) => out.extend(Parts::from(Some(&shared), 0).0.cloned()),
    }
}

impl<T> Pages<T> {
    /// Its pages in order, each its own where no other copy holds it.
    fn into_pages(self) -> Vec<Page<T>> {
        let mut out = Vec::with_capacity(self.parts().len());
        if let Some(root) = self.root {
            gather(root, &mut out);
        }
        out
    }

    /// A tree over `pages`, none of them empty: leaves of at most the node bound, and nodes over
    /// them until one holds them all.
    fn built(pages: Vec<Page<T>>) -> Self {
        if pages.is_empty() {
            return Self::default();
        }
        if pages.len() <= NODE {
            return Self {
                root: Some(Rc::new(Node::leaf(pages))),
            };
        }
        let mut level: Vec<Rc<Node<T>>> = Vec::with_capacity(pages.len().div_ceil(NODE));
        let mut rest = pages.into_iter();
        while rest.len() > 0 {
            level.push(Rc::new(Node::leaf(rest.by_ref().take(NODE).collect())));
        }
        while level.len() > 1 {
            let mut up = Vec::with_capacity(level.len().div_ceil(NODE));
            let mut rest = level.into_iter();
            while rest.len() > 0 {
                up.push(Rc::new(Node::branch(rest.by_ref().take(NODE).collect())));
            }
            level = up;
        }
        Self { root: level.pop() }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.root.as_ref().map_or_default(|node| node.len)
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    pub fn iter(&self) -> Iter<'_, T> {
        let each: fn(&Page<T>) -> std::slice::Iter<'_, T> = |page| page.items.iter();
        self.parts().flat_map(each)
    }

    /// The pages of each of `parts` in order, shared with them: their roots, each raised to the
    /// tallest by nodes of one child, under nodes of their own, so a join costs its parts, never
    /// their pages.
    pub fn joined<'a>(parts: impl Iterator<Item = &'a Self>) -> Self
    where
        T: 'a,
    {
        let mut level: Vec<(Rc<Node<T>>, usize)> = parts
            .filter_map(|part| part.root.as_ref())
            .map(|root| (Rc::clone(root), root.height()))
            .collect();
        if level.len() <= 1 {
            return Self {
                root: level.pop().map(|(root, _)| root),
            };
        }
        let top = level.iter().map(|(_, height)| *height).max().unwrap_or(0);
        let mut level: Vec<Rc<Node<T>>> = level
            .into_iter()
            .map(|(mut root, height)| {
                for _ in height..top {
                    root = Rc::new(Node::branch(vec![root]));
                }
                root
            })
            .collect();
        while level.len() > 1 {
            let mut up = Vec::with_capacity(level.len().div_ceil(NODE));
            let mut rest = level.into_iter();
            while rest.len() > 0 {
                up.push(Rc::new(Node::branch(rest.by_ref().take(NODE).collect())));
            }
            level = up;
        }
        Self { root: level.pop() }
    }

    /// Its tree, none when it is empty.
    #[must_use]
    pub fn tree(&self) -> Option<Tree<T>> {
        self.root.as_ref().map(|root| Tree(Rc::clone(root)))
    }

    /// Its pages, in order.
    #[must_use]
    pub fn parts(&self) -> Parts<'_, T> {
        Parts::from(self.root.as_deref(), 0).0
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&T> {
        let (pages, before) = self.root.as_deref()?.leaf_at(index)?;
        let (page, at) = place(pages.iter().map(|page| page.items.len()), index - before);
        pages.get(page).and_then(|page| page.items.get(at))
    }

    #[must_use]
    pub fn first(&self) -> Option<&T> {
        self.get(0)
    }

    #[must_use]
    pub fn last(&self) -> Option<&T> {
        self.root
            .as_deref()?
            .last_page()
            .and_then(|page| page.items.last())
    }

    /// The elements `range` names, in order.
    pub fn range(&self, range: Range<usize>) -> impl Iterator<Item = &T> {
        let to = range.end.min(self.len());
        let from = range.start.min(to);
        let (parts, at) = Parts::from(self.root.as_deref(), from);
        parts
            .flat_map(|page| page.items.iter())
            .skip(at)
            .take(to - from)
    }

    /// The elements `range` names, copied.
    #[must_use]
    pub fn slice(&self, range: Range<usize>) -> Vec<T>
    where
        T: Clone,
    {
        let to = range.end.min(self.len());
        let from = range.start.min(to);
        let mut out = Vec::with_capacity(to - from);
        out.extend(self.range(from..to).cloned());
        out
    }

    /// The first index whose element `pred` answers false for, the elements answering true
    /// first.
    pub fn partition_point(&self, pred: impl Fn(&T) -> bool) -> usize {
        self.root
            .as_deref()
            .map_or_default(|node| node.partition_point(&pred))
    }

    /// A binary search by `order`, the elements in its order: the index it finds, or where it
    /// would stand.
    pub fn binary_search_by(
        &self,
        order: impl Fn(&T) -> std::cmp::Ordering,
    ) -> Result<usize, usize> {
        self.search_by(order).map(|(at, _)| at)
    }

    /// [`Pages::binary_search_by`] with the element it finds, from the one descent that finds it.
    pub fn search_by(
        &self,
        order: impl Fn(&T) -> std::cmp::Ordering,
    ) -> Result<(usize, &T), usize> {
        self.root
            .as_deref()
            .map_or(Err(0), |node| node.search(&order))
    }
}

impl<T: Clone + Weighed> Pages<T> {
    /// The chars its elements hold.
    #[must_use]
    pub fn chars(&self) -> usize {
        self.root.as_ref().map_or_default(|node| node.chars)
    }

    /// The chars of the elements before element `index`: one descent summing the nodes and
    /// pages before it, then its page's elements from the nearer end.
    #[must_use]
    pub fn chars_before(&self, index: usize) -> usize {
        let Some(mut node) = self.root.as_deref() else {
            return 0;
        };
        let (mut chars, mut rest) = (0, index.min(node.len));
        loop {
            match &node.kids {
                Kids::Nodes(nodes) => {
                    let (kid, at) = place(nodes.iter().map(|node| node.len), rest);
                    chars += nodes.iter().take(kid).map(|node| node.chars).sum::<usize>();
                    let Some(next) = nodes.get(kid) else {
                        return chars;
                    };
                    (node, rest) = (next, at);
                }
                Kids::Pages(pages) => {
                    let (page, at) = place(pages.iter().map(|page| page.items.len()), rest);
                    chars += pages
                        .iter()
                        .take(page)
                        .map(|page| page.chars)
                        .sum::<usize>();
                    let Some(page) = pages.get(page) else {
                        return chars;
                    };
                    let at = at.min(page.items.len());
                    return chars
                        + if 2 * at <= page.items.len() {
                            span(&page.items, 0, at)
                        } else {
                            page.chars
                                .saturating_sub(span(&page.items, at, page.items.len()))
                        };
                }
            }
        }
    }

    /// The element holding char `chars`, the first the chars before and in it pass: its index,
    /// itself and the chars before it, from one descent summing the nodes and pages it passes;
    /// none past the last char.
    #[must_use]
    pub fn seek(&self, chars: usize) -> Option<(usize, &T, usize)> {
        let mut node = self.root.as_deref()?;
        let (mut index, mut before) = (0, 0);
        loop {
            match &node.kids {
                Kids::Nodes(nodes) => {
                    let mut next = None;
                    for kid in nodes {
                        step(1);
                        if before + kid.chars > chars {
                            next = Some(kid);
                            break;
                        }
                        (index, before) = (index + kid.len, before + kid.chars);
                    }
                    node = next?;
                }
                Kids::Pages(pages) => {
                    for page in pages {
                        step(1);
                        if before + page.chars <= chars {
                            (index, before) = (index + page.items.len(), before + page.chars);
                            continue;
                        }
                        for each in page.items.iter() {
                            if before + each.chars() > chars {
                                return Some((index, each, before));
                            }
                            (index, before) = (index + 1, before + each.chars());
                        }
                        return None;
                    }
                    return None;
                }
            }
        }
    }

    /// Pages as they were held: each run one page, in order.
    #[must_use]
    pub fn of(pages: Vec<Vec<T>>) -> Self {
        let mut out = Vec::with_capacity(pages.len());
        for page in pages {
            if !page.is_empty() {
                let (bytes, chars) = (weigh(&page), tally(&page));
                out.push(Page::new(page, bytes, chars));
            }
        }
        Self::built(out)
    }

    /// The leaf holding element `index` changed by `change`, the tree settled after; an empty
    /// tree is first one empty leaf.
    fn edit<R>(
        &mut self,
        index: usize,
        mut change: impl FnMut(&mut Vec<Page<T>>, usize, usize) -> R,
    ) -> R {
        let root = self
            .root
            .get_or_insert_with(|| Rc::new(Node::leaf(Vec::new())));
        let out = Node::edit(root, index, &mut change);
        self.settle_root();
        out
    }

    /// The root within the node bound: dropped when empty, split under a new root past the
    /// bound, and replaced by its one child.
    fn settle_root(&mut self) {
        while let Some(root) = self.root.take() {
            let width = root.width();
            if width == 0 {
                return;
            }
            if width > NODE {
                let mut nodes = vec![root];
                settle_nodes(&mut nodes, 0);
                self.root = Some(Rc::new(Node::branch(nodes)));
                continue;
            }
            let only = match &root.kids {
                Kids::Nodes(nodes) if nodes.len() == 1 => nodes.first().map(Rc::clone),
                _ => None,
            };
            if let Some(only) = only {
                self.root = Some(only);
            } else {
                self.root = Some(root);
                return;
            }
        }
    }

    /// Element `index` changed by `change`, its page settled after.
    pub fn update<R>(&mut self, index: usize, change: impl FnOnce(&mut T) -> R) -> Option<R> {
        if index >= self.len() {
            return None;
        }
        let mut change = Some(change);
        self.edit(index, |pages, page, at| {
            let held = pages.get_mut(page)?;
            let out = reweigh(held, (at, at + 1), 0, |items| {
                items
                    .get_mut(at)
                    .and_then(|each| change.take().map(|change| change(each)))
            });
            settle(pages, page);
            out
        })
    }

    /// The last element changed by `change`, its page settled after.
    pub fn update_last<R>(&mut self, change: impl FnOnce(&mut T) -> R) -> Option<R> {
        let last = self.len().checked_sub(1)?;
        self.update(last, change)
    }

    /// The elements from `at` on, taken out.
    #[must_use]
    pub fn split_off(&mut self, at: usize) -> Self {
        if at >= self.len() {
            return Self::default();
        }
        let held = std::mem::take(self).into_pages();
        let mut left = Vec::with_capacity(held.len() + 1);
        let mut right = Vec::new();
        let mut before = 0;
        for mut page in held {
            let n = page.items.len();
            if before + n <= at {
                left.push(page);
            } else if before >= at {
                right.push(page);
            } else {
                let items = own(&mut page.items, &page.stored, 0);
                let rest = items.split_off(at - before);
                page.bytes = narrow(weigh(items));
                page.chars = tally(items);
                let (bytes, chars) = (weigh(&rest), tally(&rest));
                left.push(page);
                right.push(Page::new(rest, bytes, chars));
            }
            before += n;
        }
        *self = Self::built(left);
        let mut rest = Self::built(right);
        if let Some(last) = self.len().checked_sub(1) {
            self.edit(last, |pages, page, _| settle(pages, page));
        }
        if !rest.is_empty() {
            rest.edit(0, |pages, page, _| settle(pages, page));
        }
        rest
    }

    /// Every element changed by `change`, each page settled after.
    pub fn each(&mut self, change: &mut dyn FnMut(&mut T)) {
        if let Some(root) = self.root.as_mut() {
            Node::each(root, change);
        }
        self.settle_root();
    }

    pub fn insert(&mut self, index: usize, item: T) {
        let mut item = Some(item);
        self.edit(index, |pages, page, at| {
            let Some(item) = item.take() else {
                return;
            };
            let last = page + 1 >= pages.len();
            let Some(held) = pages.get_mut(page) else {
                let (bytes, chars) = (weight(&item, None), item.chars());
                pages.push(Page::new(vec![item], bytes, chars));
                settle(pages, 0);
                return;
            };
            let at = at.min(held.items.len());
            if last && at >= held.items.len() {
                let bytes = weight(&item, held.items.last());
                if wide(held.bytes) + bytes > PAGE || held.items.len() >= rows::<T>() {
                    let (bytes, chars) = (weight(&item, None), item.chars());
                    room(pages);
                    pages.push(Page::new(vec![item], bytes, chars));
                    return;
                }
            }
            reweigh(held, (at, at), 1, |each| each.insert(at, item));
            settle(pages, page);
        });
    }

    /// `page` placed by pointer before element `at`, the page holding `at` cut there first.
    pub fn graft(&mut self, at: usize, page: &Page<T>) {
        if page.items.is_empty() {
            return;
        }
        self.edit(at, |pages, index, within| {
            let place = match pages.get_mut(index) {
                None => 0,
                Some(_) if within == 0 => index,
                Some(held) if within >= held.items.len() => index + 1,
                Some(held) => {
                    let items = own(&mut held.items, &held.stored, 0);
                    let rest = items.split_off(within);
                    held.bytes = narrow(weigh(items));
                    held.chars = tally(items);
                    let (bytes, chars) = (weigh(&rest), tally(&rest));
                    pages.insert(index + 1, Page::new(rest, bytes, chars));
                    index + 1
                }
            };
            pages.insert(place, page.clone());
        });
    }

    pub fn push(&mut self, item: T) {
        let at = self.len();
        self.insert(at, item);
    }

    pub fn remove(&mut self, index: usize) -> Option<T> {
        if index >= self.len() {
            return None;
        }
        self.edit(index, |pages, page, at| {
            let held = pages.get_mut(page)?;
            if at >= held.items.len() {
                return None;
            }
            let item = reweigh(held, (at, at + 1), 0, |each| each.remove(at));
            settle(pages, page);
            Some(item)
        })
    }

    /// The elements `range` names replaced by `items`: the page it first reaches, copied when
    /// another copy holds it, is copied once with room for `items`, and loses its part of the
    /// range and takes `items` in one change, so the weights that change are weighed once, before
    /// and after; the rest of the range, in the pages after it, is dropped page by page.
    pub fn splice(&mut self, range: Range<usize>, items: impl IntoIterator<Item = T>) {
        let to = range.end.min(self.len());
        let from = range.start.min(to);
        let mut left = to - from;
        let mut items = Some(items.into_iter());
        let placed = self.edit(from, |pages, page, at| {
            let Some(items) = items.take() else {
                return 0;
            };
            if pages.is_empty() {
                pages.push(Page::new(Vec::new(), 0, 0));
            }
            let page = page.min(pages.len() - 1);
            let Some(held) = pages.get_mut(page) else {
                return 0;
            };
            let at = at.min(held.items.len());
            let n = held.items.len().saturating_sub(at).min(left);
            let (before, more) = (held.items.len(), items.size_hint().0);
            reweigh(held, (at, at + n), more, |each| {
                drop(each.splice(at..at + n, items));
            });
            let placed = (held.items.len() + n).saturating_sub(before);
            left -= n;
            if left == 0 {
                settle(pages, page);
            } else if held.items.is_empty() {
                pages.remove(page);
            }
            placed
        });
        if left == 0 {
            return;
        }
        let rest = from + placed;
        while left > 0 {
            let taken = self.edit(rest, |pages, page, at| {
                let Some(held) = pages.get_mut(page) else {
                    return 0;
                };
                let n = (held.items.len().saturating_sub(at)).min(left);
                reweigh(held, (at, at + n), 0, |each| {
                    drop(each.drain(at..at + n));
                });
                if held.items.is_empty() {
                    pages.remove(page);
                }
                n
            });
            if taken == 0 {
                break;
            }
            left -= taken;
        }
        if !self.is_empty() {
            self.edit(from, |pages, page, _| settle(pages, page));
        }
    }
}

/// Page `page` of a leaf under the bounds: split past either, at its middle by bytes or by
/// elements, whichever comes first, removed when empty, joined with a neighbour when both together
/// hold at most half of each bound. The right half of a split keeps the room the page had, up to
/// the most a page holds before it splits, so pages grow as one vector does, each element copied
/// once a doubling, rather than the half copied exact and then again at its next insert. Its
/// bytes are exact as it comes, and each half's and a join's stay exact: the first element of a
/// page weighs as no element precedes it, the one weight a cut or a join changes.
fn settle<T: Clone + Weighed>(pages: &mut Vec<Page<T>>, page: usize) {
    let Some(held) = pages.get_mut(page) else {
        return;
    };
    if held.items.is_empty() {
        pages.remove(page);
        return;
    }
    if (wide(held.bytes) > PAGE || held.items.len() > rows::<T>()) && held.items.len() > 1 {
        #[cfg(feature = "counters")]
        let _split = crate::Phase::enter("pages: split");
        let total = wide(held.bytes);
        let items = own(&mut held.items, &held.stored, 0);
        let half = total / 2;
        let last = items.len() - 1;
        let middle = items.len() / 2;
        let (mut sum, mut left, mut cut) = (0, 0, last);
        let mut prev = None;
        for (at, item) in items.iter().enumerate() {
            left = sum;
            if at == middle {
                cut = at;
                break;
            }
            sum += weight(item, prev);
            prev = Some(item);
            if sum >= half {
                if at < last {
                    (cut, left) = (at + 1, sum);
                } else {
                    cut = at;
                }
                break;
            }
        }
        let joined = window(items, cut, cut + 1);
        let mut rest = Vec::with_capacity(items.capacity().min(rows::<T>() + 1));
        rest.extend(items.drain(cut..));
        let right = total.saturating_sub(left + joined) + window(&rest, 0, 1);
        let chars = tally(&rest);
        held.bytes = narrow(left);
        held.chars = held.chars.saturating_sub(chars);
        room(pages);
        pages.insert(page + 1, Page::new(rest, right, chars));
        settle(pages, page + 1);
        settle(pages, page);
        return;
    }
    for (left, right) in [(page, page + 1), (page.wrapping_sub(1), page)] {
        let (Some(a), Some(b)) = (pages.get(left), pages.get(right)) else {
            continue;
        };
        if wide(a.bytes) + wide(b.bytes) <= PAGE / 2
            && a.items.len() + b.items.len() <= rows::<T>() / 2
        {
            let b = pages.remove(right);
            let first = window(&b.items, 0, 1);
            if let Some(a) = pages.get_mut(left) {
                let joined = b
                    .items
                    .first()
                    .map_or_default(|b0| weight(b0, a.items.last()));
                let bytes = wide(b.bytes).saturating_sub(first) + joined;
                let each = own(&mut a.items, &a.stored, b.items.len());
                match Rc::try_unwrap(b.items) {
                    Ok(items) => each.extend(items),
                    Err(items) => each.extend_from_slice(&items),
                }
                a.bytes = narrow(wide(a.bytes) + bytes);
                a.chars += b.chars;
            }
            return;
        }
    }
}
