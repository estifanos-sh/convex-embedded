//! docs/spec/fields/log.yaml, Paged

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

pub const PAGE: usize = 4096;

const NODE: usize = 32;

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

pub trait Weighed {
    const CHAINED: bool = true;

    fn bytes(&self, prev: Option<&Self>) -> usize;

    fn chars(&self) -> usize {
        0
    }
}

#[cfg(feature = "counters")]
thread_local! {
    #[cfg_attr(
        target_os = "android",
        expect(
            clippy::missing_const_for_thread_local,
            reason = "docs/engineering/shape.yaml, Types"
        )
    )]
    static STEPS: Cell<u64> = const { Cell::new(0) };
    #[cfg_attr(
        target_os = "android",
        expect(
            clippy::missing_const_for_thread_local,
            reason = "docs/engineering/shape.yaml, Types"
        )
    )]
    static WEIGHED: Cell<u64> = const { Cell::new(0) };
}

#[cfg(feature = "counters")]
#[must_use]
pub fn steps() -> u64 {
    STEPS.with(Cell::get)
}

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

fn weight<T: Weighed>(item: &T, prev: Option<&T>) -> usize {
    #[cfg(feature = "counters")]
    WEIGHED.with(|weighed| weighed.set(weighed.get() + 1));
    item.bytes(prev)
}

fn weigh<T: Weighed>(items: &[T]) -> usize {
    let mut prev = None;
    let mut bytes = 0;
    for item in items {
        bytes += weight(item, prev);
        prev = Some(item);
    }
    bytes
}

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

fn tally<T: Weighed>(items: &[T]) -> usize {
    items.iter().map(Weighed::chars).sum()
}

fn span<T: Weighed>(items: &[T], from: usize, to: usize) -> usize {
    tally(items.get(from..to.min(items.len())).unwrap_or_default())
}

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

fn narrow(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn wide(n: u32) -> usize {
    usize::try_from(n).unwrap_or(usize::MAX)
}

fn stored(mark: &Cell<u32>) -> Option<u32> {
    mark.get().checked_sub(1)
}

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

    #[must_use]
    pub fn stored(&self) -> Option<u32> {
        stored(&self.stored)
    }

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

    fn paged(&self) -> usize {
        wide(self.pages)
    }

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

    fn absorb(&mut self, next: Self) {
        match (&mut self.kids, next.kids) {
            (Kids::Pages(pages), Kids::Pages(more)) => pages.extend(more),
            (Kids::Nodes(nodes), Kids::Nodes(more)) => nodes.extend(more),
            _ => {}
        }
        self.recount();
    }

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

    fn leaf_at(&self, index: usize) -> Option<(&[Page<T>], usize)> {
        self.leaf_in(index).map(|leaf| (leaf.pages, leaf.before))
    }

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

struct Leaf<'a, T> {
    pages: &'a [Page<T>],
    before: usize,
    len: usize,
    after: &'a [Rc<Node<T>>],
    prior: &'a [Rc<Node<T>>],
}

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

/// docs/spec/principles.yaml, Cost
fn counted<T>(pages: &[Page<T>], held: usize) -> (usize, usize, usize) {
    step(pages.len());
    pages.iter().fold((0, held, 0), |(len, held, chars), page| {
        (len + page.items.len(), held, chars + page.chars)
    })
}

type Change<'a, T, R> = dyn FnMut(&mut Vec<Page<T>>, usize, usize) -> R + 'a;

impl<T: Clone> Node<T> {
    fn edit<R>(this: &mut Rc<Self>, index: usize, change: &mut Change<'_, T, R>) -> R {
        #[cfg(feature = "counters")]
        let copied = crate::Phase::enter("pages: node copy");
        let node = open(this);
        #[cfg(feature = "counters")]
        drop(copied);
        let (out, (was, now)) = match &mut node.kids {
            Kids::Pages(pages) => {
                let (page, at) = place(pages.iter().map(|page| page.items.len()), index);
                let (from, to, held) = (
                    page.saturating_sub(1),
                    (page + 2).min(pages.len()),
                    pages.len(),
                );
                let was = counted(pages.get(from..to).unwrap_or_default(), held);
                let out = change(pages, page, at);
                let to = (to + pages.len()).saturating_sub(held).max(from);
                let now = counted(pages.get(from..to).unwrap_or_default(), pages.len());
                (out, (was, now))
            }
            Kids::Nodes(nodes) => {
                let (kid, at) = place(nodes.iter().map(|node| node.len), index);
                let moved = if let Some(node) = nodes.get_mut(kid) {
                    let was = (node.len, node.paged(), node.chars);
                    let out = Self::edit(node, at, change);
                    (out, (was, (node.len, node.paged(), node.chars)))
                } else {
                    (change(&mut Vec::new(), 0, 0), ((0, 0, 0), (0, 0, 0)))
                };
                settle_nodes(nodes, kid);
                moved
            }
        };
        step(1);
        node.len = node.len - was.0 + now.0;
        node.pages = narrow(node.paged() - was.1 + now.1);
        node.chars = node.chars - was.2 + now.2;
        out
    }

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

fn open<T: Clone>(this: &mut Rc<Node<T>>) -> &mut Node<T> {
    let node = Rc::make_mut(this);
    node.stored.set(0);
    node
}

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

pub struct Tree<T>(Rc<Node<T>>);

impl<T> Clone for Tree<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> Tree<T> {
    #[must_use]
    pub fn stored(&self) -> Option<u32> {
        stored(&self.0.stored)
    }

    pub fn store(&self, id: u32) {
        self.0.stored.set(id.wrapping_add(1));
    }

    #[must_use]
    pub fn pages(&self) -> Option<&[Page<T>]> {
        match &self.0.kids {
            Kids::Pages(pages) => Some(pages),
            Kids::Nodes(_) => None,
        }
    }

    pub fn nodes(&self) -> impl Iterator<Item = Self> + '_ {
        let nodes = match &self.0.kids {
            Kids::Pages(_) => &[][..],
            Kids::Nodes(nodes) => nodes.as_slice(),
        };
        nodes.iter().map(|node| Self(Rc::clone(node)))
    }

    #[must_use]
    pub fn height(&self) -> usize {
        self.0.height()
    }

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

pub struct Parts<'a, T> {
    root: Option<&'a Node<T>>,
    next: usize,
    pages: std::slice::Iter<'a, Page<T>>,
    after: std::slice::Iter<'a, Rc<Node<T>>>,
    start: usize,
    back: std::slice::Iter<'a, Page<T>>,
    prior: std::slice::Iter<'a, Rc<Node<T>>>,
    left: usize,
}

impl<'a, T> Parts<'a, T> {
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

pub type Iter<'a, T> = std::iter::FlatMap<
    Parts<'a, T>,
    std::slice::Iter<'a, T>,
    fn(&'a Page<T>) -> std::slice::Iter<'a, T>,
>;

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

const fn cuts<T>(n: usize, bytes: usize, weighs: usize) -> bool {
    n > 0 && (bytes + weighs > PAGE / 2 || n >= rows::<T>() / 2)
}

pub trait Sink<T> {
    fn put(&mut self, item: T);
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

pub struct Fill<T> {
    pages: Vec<Page<T>>,
    page: Vec<T>,
    bytes: usize,
}

impl<T: Clone + Weighed> Fill<T> {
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
    fn into_pages(self) -> Vec<Page<T>> {
        let mut out = Vec::with_capacity(self.parts().len());
        if let Some(root) = self.root {
            gather(root, &mut out);
        }
        out
    }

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

    #[must_use]
    pub fn tree(&self) -> Option<Tree<T>> {
        self.root.as_ref().map(|root| Tree(Rc::clone(root)))
    }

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

    pub fn range(&self, range: Range<usize>) -> impl Iterator<Item = &T> {
        let to = range.end.min(self.len());
        let from = range.start.min(to);
        let (parts, at) = Parts::from(self.root.as_deref(), from);
        parts
            .flat_map(|page| page.items.iter())
            .skip(at)
            .take(to - from)
    }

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

    pub fn partition_point(&self, pred: impl Fn(&T) -> bool) -> usize {
        self.root
            .as_deref()
            .map_or_default(|node| node.partition_point(&pred))
    }

    pub fn binary_search_by(
        &self,
        order: impl Fn(&T) -> std::cmp::Ordering,
    ) -> Result<usize, usize> {
        self.search_by(order).map(|(at, _)| at)
    }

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
    #[must_use]
    pub fn chars(&self) -> usize {
        self.root.as_ref().map_or_default(|node| node.chars)
    }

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

    pub fn update_last<R>(&mut self, change: impl FnOnce(&mut T) -> R) -> Option<R> {
        let last = self.len().checked_sub(1)?;
        self.update(last, change)
    }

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
