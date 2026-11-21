//! A sequence held as pages (arch/chunk-parts.md): runs of consecutive elements, each at most
//! [`PAGE`] bytes, shared between copies until one of them writes it. A copy of a chunk copies its
//! pages' pointers, and a write copies the one page it reaches first when another copy holds it,
//! so a fold of an unbounded chunk costs the pages its ops touch (docs/spec/fields/log.yaml,
//! Paged). A page is a part of one document, never one any key, map or record names.

#[cfg(feature = "bench")]
use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

/// The page bound: the bytes a page holds at most, the bound a deployment's fold cuts a chunk at.
pub const PAGE: usize = 4096;

/// An element's bytes as its chunk's codec spells it after `prev`, the element before it in its
/// page: a page weighs what its elements encode to, so a chunk within the bound is one page.
pub trait Weighed {
    fn bytes(&self, prev: Option<&Self>) -> usize;
}

#[cfg(feature = "bench")]
thread_local! {
    /// The pages scans and descents have looked at on this thread: a bench counter, so shipped
    /// builds hold no state.
    static STEPS: Cell<u64> = const { Cell::new(0) };
}

/// The pages looked at on this thread so far.
#[cfg(feature = "bench")]
#[must_use]
pub fn steps() -> u64 {
    STEPS.with(Cell::get)
}

#[cfg_attr(
    not(feature = "bench"),
    expect(unused_variables, reason = "counted only by the bench")
)]
fn step(n: usize) {
    #[cfg(feature = "bench")]
    STEPS.with(|steps| steps.set(steps.get() + u64::try_from(n).unwrap_or(u64::MAX)));
}

/// The elements of a page to change, with room for `more`: a page another holds is copied once,
/// at the size it is to grow to, rather than at its length and then again.
#[expect(
    clippy::rc_buffer,
    reason = "a page's elements, held as `Page` holds them"
)]
fn own<T: Clone>(items: &mut Rc<Vec<T>>, more: usize) -> &mut Vec<T> {
    if Rc::get_mut(items).is_none() {
        let mut copy = Vec::with_capacity(items.len() + more);
        copy.extend_from_slice(items);
        *items = Rc::new(copy);
    }
    Rc::make_mut(items)
}

/// The bytes of `items` in order, each weighed after the one before it.
fn weigh<T: Weighed>(items: &[T]) -> usize {
    let mut prev = None;
    let mut bytes = 0;
    for item in items {
        bytes += item.bytes(prev);
        prev = Some(item);
    }
    bytes
}

/// The elements of a [`Pages`] in order.
pub type Iter<'a, T> = std::iter::FlatMap<
    std::slice::Iter<'a, Page<T>>,
    std::slice::Iter<'a, T>,
    fn(&'a Page<T>) -> std::slice::Iter<'a, T>,
>;

/// One page: its elements, shared between copies, and their bytes.
#[derive(Debug)]
pub struct Page<T> {
    #[expect(
        clippy::rc_buffer,
        reason = "a page's copy grows and shrinks in place once it is its own (Rc::make_mut), which a shared slice cannot"
    )]
    items: Rc<Vec<T>>,
    bytes: usize,
}

impl<T> Page<T> {
    #[must_use]
    pub fn items(&self) -> &[T] {
        &self.items
    }

    /// Where its elements live: equal for two copies of one page, and unique among the pages
    /// alive.
    #[must_use]
    pub fn addr(&self) -> usize {
        Rc::as_ptr(&self.items).addr()
    }
}

impl<T> Clone for Page<T> {
    fn clone(&self) -> Self {
        Self {
            items: Rc::clone(&self.items),
            bytes: self.bytes,
        }
    }
}

#[derive(Debug)]
/// No page is empty. The length is counted from the pages, so a chunk holding `Pages` is no larger
/// than one holding a `Vec`: chunks and index chunks are copied by the value into a fold's maps.
pub struct Pages<T> {
    pages: Vec<Page<T>>,
}

impl<T> Clone for Pages<T> {
    fn clone(&self) -> Self {
        Self {
            pages: self.pages.clone(),
        }
    }
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self { pages: Vec::new() }
    }
}

impl<T: PartialEq> PartialEq for Pages<T> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl<T: Eq> Eq for Pages<T> {}

impl<T: Clone + Weighed> From<Vec<T>> for Pages<T> {
    /// The elements cut into pages in order, each page filled to the bound; elements that fit one
    /// page are that page as they are.
    fn from(items: Vec<T>) -> Self {
        let mut cuts = Vec::new();
        let (mut n, mut bytes) = (0, 0);
        let mut prev: Option<&T> = None;
        for item in &items {
            let weight = item.bytes(prev);
            if n > 0 && bytes + weight > PAGE {
                cuts.push((n, bytes));
                (n, bytes) = (0, item.bytes(None));
            } else {
                bytes += weight;
            }
            n += 1;
            prev = Some(item);
        }
        let mut pages = Self::default();
        if cuts.is_empty() {
            pages.push_page(items, bytes);
            return pages;
        }
        cuts.push((n, bytes));
        pages.pages.reserve_exact(cuts.len());
        let mut rest = items.into_iter();
        for (n, bytes) in cuts {
            pages.push_page(rest.by_ref().take(n).collect(), bytes);
        }
        pages
    }
}

impl<T: Clone + Weighed> FromIterator<T> for Pages<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let iter = iter.into_iter();
        let mut items = Vec::with_capacity(iter.size_hint().0);
        items.extend(iter);
        Self::from(items)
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
        let owned: fn(Page<T>) -> std::vec::IntoIter<T> =
            |page| Rc::unwrap_or_clone(page.items).into_iter();
        self.pages.into_iter().flat_map(owned)
    }
}

impl<'a, T> IntoIterator for &'a Pages<T> {
    type Item = &'a T;
    type IntoIter = Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<T> Pages<T> {
    #[must_use]
    pub fn len(&self) -> usize {
        step(self.pages.len());
        self.pages.iter().map(|page| page.items.len()).sum()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }

    pub fn iter(&self) -> Iter<'_, T> {
        let each: fn(&Page<T>) -> std::slice::Iter<'_, T> = |page| page.items.iter();
        self.pages.iter().flat_map(each)
    }

    /// The pages of each of `parts` in order, shared with them.
    pub fn joined<'a>(parts: impl Iterator<Item = &'a Self>) -> Self
    where
        T: 'a,
    {
        let mut out = Self::default();
        for part in parts {
            if out.pages.is_empty() {
                out.pages.reserve_exact(part.pages.len());
            }
            out.pages.extend(part.pages.iter().cloned());
        }
        out
    }

    /// Its pages, in order.
    #[must_use]
    pub fn parts(&self) -> &[Page<T>] {
        &self.pages
    }

    /// The page holding element `index` and its place in it; for `index == len`, past the last
    /// element of the last page.
    fn locate(&self, index: usize) -> (usize, usize) {
        let mut at = index;
        for (page, held) in self.pages.iter().enumerate() {
            step(1);
            let n = held.items.len();
            if at < n {
                return (page, at);
            }
            if page + 1 == self.pages.len() {
                return (page, at);
            }
            at -= n;
        }
        (0, 0)
    }

    #[must_use]
    pub fn get(&self, index: usize) -> Option<&T> {
        let (page, at) = self.locate(index);
        self.pages.get(page).and_then(|page| page.items.get(at))
    }

    #[must_use]
    pub fn first(&self) -> Option<&T> {
        self.get(0)
    }

    #[must_use]
    pub fn last(&self) -> Option<&T> {
        self.pages.last().and_then(|page| page.items.last())
    }

    /// The elements `range` names, in order.
    pub fn range(&self, range: Range<usize>) -> impl Iterator<Item = &T> {
        let to = range.end.min(self.len());
        let from = range.start.min(to);
        let (page, at) = self.locate(from);
        self.pages
            .get(page..)
            .unwrap_or_default()
            .iter()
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
        let mut before = 0;
        for page in &self.pages {
            step(1);
            match page.items.last() {
                Some(last) if pred(last) => before += page.items.len(),
                _ => return before + page.items.partition_point(&pred),
            }
        }
        before
    }

    /// A binary search by `order`, the elements in its order: the index it finds, or where it
    /// would stand.
    pub fn binary_search_by(
        &self,
        order: impl Fn(&T) -> std::cmp::Ordering,
    ) -> Result<usize, usize> {
        let at = self.partition_point(|each| order(each) == std::cmp::Ordering::Less);
        match self.get(at) {
            Some(each) if order(each) == std::cmp::Ordering::Equal => Ok(at),
            _ => Err(at),
        }
    }

    fn push_page(&mut self, items: Vec<T>, bytes: usize) {
        if items.is_empty() {
            return;
        }
        if self.pages.is_empty() {
            self.pages.reserve_exact(1);
        }
        self.pages.push(Page {
            items: Rc::new(items),
            bytes,
        });
    }
}

impl<T: Clone + Weighed> Pages<T> {
    /// Pages as they were held: each run one page, in order.
    #[must_use]
    pub fn of(pages: Vec<Vec<T>>) -> Self {
        let mut out = Self::default();
        for page in pages {
            let bytes = weigh(&page);
            out.push_page(page, bytes);
        }
        out
    }

    /// Element `index` changed by `change`, its page settled after.
    pub fn update<R>(&mut self, index: usize, change: impl FnOnce(&mut T) -> R) -> Option<R> {
        let (page, at) = self.locate(index);
        let held = self.pages.get_mut(page)?;
        let out = own(&mut held.items, 0).get_mut(at).map(change);
        self.settle(page);
        out
    }

    /// Element `index` to change in place; its page is weighed again at the next write that
    /// reaches it.
    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        let (page, at) = self.locate(index);
        let held = self.pages.get_mut(page)?;
        own(&mut held.items, 0).get_mut(at)
    }

    pub fn last_mut(&mut self) -> Option<&mut T> {
        let held = self.pages.last_mut()?;
        own(&mut held.items, 0).last_mut()
    }

    /// The elements from `at` on, taken out.
    #[must_use]
    pub fn split_off(&mut self, at: usize) -> Self {
        let (page, within) = self.locate(at);
        let Some(held) = self.pages.get_mut(page) else {
            return Self::default();
        };
        let from = if within == 0 {
            page
        } else if within >= held.items.len() {
            page + 1
        } else {
            let items = own(&mut held.items, 0);
            let rest = items.split_off(within);
            held.bytes = weigh(items);
            let bytes = weigh(&rest);
            self.pages.insert(
                page + 1,
                Page {
                    items: Rc::new(rest),
                    bytes,
                },
            );
            page + 1
        };
        let mut rest = Self {
            pages: self.pages.split_off(from),
        };
        if let Some(last) = self.pages.len().checked_sub(1) {
            self.settle(last);
        }
        rest.settle(0);
        rest
    }

    /// Every element changed by `change`, each page settled after.
    pub fn each(&mut self, change: &mut dyn FnMut(&mut T)) {
        for page in &mut self.pages {
            let items = own(&mut page.items, 0);
            items.iter_mut().for_each(&mut *change);
            page.bytes = weigh(items);
        }
        let mut page = self.pages.len();
        while page > 0 {
            page -= 1;
            self.settle(page);
        }
    }

    pub fn insert(&mut self, index: usize, item: T) {
        if self.pages.is_empty() {
            self.push_page(vec![item], 0);
            self.settle(0);
            return;
        }
        let (page, at) = self.locate(index);
        let last = page + 1 == self.pages.len();
        if let Some(held) = self.pages.get_mut(page) {
            if last && at >= held.items.len() {
                let bytes = item.bytes(held.items.last());
                if held.bytes + bytes > PAGE {
                    let bytes = item.bytes(None);
                    self.push_page(vec![item], bytes);
                    return;
                }
            }
            let each = own(&mut held.items, 1);
            each.insert(at.min(each.len()), item);
        }
        self.settle(page);
    }

    /// `page` placed by pointer before element `at`, the page holding `at` cut there first.
    pub fn graft(&mut self, at: usize, page: &Page<T>) {
        if page.items.is_empty() {
            return;
        }
        let (index, within) = self.locate(at);
        let place = match self.pages.get_mut(index) {
            None => 0,
            Some(_) if within == 0 => index,
            Some(held) if within >= held.items.len() => index + 1,
            Some(held) => {
                let items = own(&mut held.items, 0);
                let rest = items.split_off(within);
                held.bytes = weigh(items);
                let bytes = weigh(&rest);
                self.pages.insert(
                    index + 1,
                    Page {
                        items: Rc::new(rest),
                        bytes,
                    },
                );
                index + 1
            }
        };
        self.pages.insert(place, page.clone());
    }

    pub fn push(&mut self, item: T) {
        let at = self.len();
        self.insert(at, item);
    }

    pub fn remove(&mut self, index: usize) -> Option<T> {
        let (page, at) = self.locate(index);
        let held = self.pages.get_mut(page)?;
        if at >= held.items.len() {
            return None;
        }
        let item = own(&mut held.items, 0).remove(at);
        self.settle(page);
        Some(item)
    }

    /// The elements `range` names replaced by `items`.
    pub fn splice(&mut self, range: Range<usize>, items: impl IntoIterator<Item = T>) {
        let mut items = items.into_iter().peekable();
        let to = range.end.min(self.len());
        let from = range.start.min(to);
        let mut left = to - from;
        while left > 0 {
            let (page, at) = self.locate(from);
            let Some(held) = self.pages.get_mut(page) else {
                break;
            };
            let each = own(&mut held.items, 0);
            let n = (each.len().saturating_sub(at)).min(left);
            if n == 0 {
                break;
            }
            each.drain(at..at + n);
            left -= n;
            if each.is_empty() {
                self.pages.remove(page);
            } else {
                self.reweigh(page);
            }
        }
        if items.peek().is_none() {
            if !self.pages.is_empty() {
                let (page, _) = self.locate(from);
                self.settle(page);
            }
            return;
        }
        if self.pages.is_empty() {
            self.pages.reserve_exact(1);
            self.pages.push(Page {
                items: Rc::new(Vec::new()),
                bytes: 0,
            });
        }
        let (page, at) = self.locate(from);
        if let Some(held) = self.pages.get_mut(page) {
            let each = own(&mut held.items, items.size_hint().0);
            let at = at.min(each.len());
            each.splice(at..at, items);
        }
        self.settle(page);
    }

    fn reweigh(&mut self, page: usize) {
        if let Some(held) = self.pages.get_mut(page) {
            held.bytes = weigh(&held.items);
        }
    }

    /// Page `page` under the bound: split at its middle by bytes past it, removed when empty,
    /// joined with a neighbour when both together hold at most half the bound. The right half of
    /// a split keeps the room the page had, so pages grow as one vector does, each element copied
    /// once a doubling, rather than the half copied exact and then again at its next insert.
    fn settle(&mut self, page: usize) {
        let Some(held) = self.pages.get_mut(page) else {
            return;
        };
        held.bytes = weigh(&held.items);
        if held.items.is_empty() {
            self.pages.remove(page);
            return;
        }
        if held.bytes > PAGE && held.items.len() > 1 {
            let items = own(&mut held.items, 0);
            let half = held.bytes / 2;
            let mut sum = 0;
            let mut cut = items.len() - 1;
            let mut prev = None;
            for (at, item) in items.iter().enumerate() {
                sum += item.bytes(prev);
                prev = Some(item);
                if sum >= half {
                    cut = (at + 1).min(items.len() - 1);
                    break;
                }
            }
            let mut rest = Vec::with_capacity(items.capacity());
            rest.extend(items.drain(cut.max(1)..));
            let left = weigh(items);
            let right = weigh(&rest);
            held.bytes = left;
            self.pages.insert(
                page + 1,
                Page {
                    items: Rc::new(rest),
                    bytes: right,
                },
            );
            self.settle(page + 1);
            self.settle(page);
            return;
        }
        for (left, right) in [(page, page + 1), (page.wrapping_sub(1), page)] {
            let (Some(a), Some(b)) = (self.pages.get(left), self.pages.get(right)) else {
                continue;
            };
            if a.bytes + b.bytes <= PAGE / 2 {
                let b = self.pages.remove(right);
                let bytes = b.bytes;
                if let Some(a) = self.pages.get_mut(left) {
                    let each = own(&mut a.items, b.items.len());
                    match Rc::try_unwrap(b.items) {
                        Ok(items) => each.extend(items),
                        Err(items) => each.extend_from_slice(&items),
                    }
                    a.bytes += bytes;
                }
                return;
            }
        }
    }
}
