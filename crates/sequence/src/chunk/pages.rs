//! A sequence held as pages (arch/chunk-parts.md): runs of consecutive elements, each at most
//! [`PAGE`] bytes, shared between copies until one of them writes it. A copy of a chunk copies its
//! pages' pointers, and a write copies the one page it reaches first when another copy holds it,
//! so a fold of an unbounded chunk costs the pages its ops touch (docs/spec/fields/log.yaml,
//! Paged). A page is a part of one document, never one any key, map or record names.

use std::ops::Range;
use std::rc::Rc;

/// The page bound: the bytes a page holds at most, the bound a deployment's fold cuts a chunk at.
pub const PAGE: usize = 4096;

/// An element's bytes as a page holds it.
pub trait Weighed {
    fn bytes(&self) -> usize;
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
pub struct Pages<T> {
    pages: Vec<Page<T>>,
    len: usize,
}

impl<T> Clone for Pages<T> {
    fn clone(&self) -> Self {
        Self {
            pages: self.pages.clone(),
            len: self.len,
        }
    }
}

impl<T> Default for Pages<T> {
    fn default() -> Self {
        Self {
            pages: Vec::new(),
            len: 0,
        }
    }
}

impl<T: PartialEq> PartialEq for Pages<T> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

impl<T: Eq> Eq for Pages<T> {}

impl<T: Clone + Weighed> From<Vec<T>> for Pages<T> {
    /// The elements cut into pages in order, each page filled to the bound; elements that fit one
    /// page are that page as they are.
    fn from(items: Vec<T>) -> Self {
        let mut cuts = Vec::new();
        let (mut n, mut bytes) = (0, 0);
        for item in &items {
            let weight = item.bytes();
            if n > 0 && bytes + weight > PAGE {
                cuts.push((n, bytes));
                (n, bytes) = (0, 0);
            }
            n += 1;
            bytes += weight;
        }
        let mut pages = Self::default();
        if cuts.is_empty() {
            pages.push_page(items, bytes);
            return pages;
        }
        cuts.push((n, bytes));
        let mut rest = items.into_iter();
        for (n, bytes) in cuts {
            pages.push_page(rest.by_ref().take(n).collect(), bytes);
        }
        pages
    }
}

impl<T: Clone + Weighed> FromIterator<T> for Pages<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self::from(iter.into_iter().collect::<Vec<T>>())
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
    pub const fn len(&self) -> usize {
        self.len
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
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
            out.pages.extend(part.pages.iter().cloned());
            out.len += part.len;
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
        if index >= self.len {
            return None;
        }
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
        let to = range.end.min(self.len);
        let from = range.start.min(to);
        self.iter().skip(from).take(to - from)
    }

    /// The first index whose element `pred` answers false for, the elements answering true
    /// first.
    pub fn partition_point(&self, pred: impl Fn(&T) -> bool) -> usize {
        let mut before = 0;
        for page in &self.pages {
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
        self.len += items.len();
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
            let bytes = page.iter().map(Weighed::bytes).sum();
            out.push_page(page, bytes);
        }
        out
    }

    /// Element `index` changed by `change`, its page settled after.
    pub fn update<R>(&mut self, index: usize, change: impl FnOnce(&mut T) -> R) -> Option<R> {
        if index >= self.len {
            return None;
        }
        let (page, at) = self.locate(index);
        let held = self.pages.get_mut(page)?;
        let out = Rc::make_mut(&mut held.items).get_mut(at).map(change);
        self.settle(page);
        out
    }

    /// Element `index` to change in place; its page is weighed again at the next write that
    /// reaches it.
    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        if index >= self.len {
            return None;
        }
        let (page, at) = self.locate(index);
        let held = self.pages.get_mut(page)?;
        Rc::make_mut(&mut held.items).get_mut(at)
    }

    pub fn last_mut(&mut self) -> Option<&mut T> {
        let held = self.pages.last_mut()?;
        Rc::make_mut(&mut held.items).last_mut()
    }

    /// The elements from `at` on, taken out.
    #[must_use]
    pub fn split_off(&mut self, at: usize) -> Self {
        let len = self.len;
        Self::from(self.splice(at..len, []))
    }

    /// Every element changed by `change`, each page settled after.
    pub fn each(&mut self, change: &mut dyn FnMut(&mut T)) {
        for page in &mut self.pages {
            let items = Rc::make_mut(&mut page.items);
            items.iter_mut().for_each(&mut *change);
            page.bytes = items.iter().map(Weighed::bytes).sum();
        }
        let mut page = self.pages.len();
        while page > 0 {
            page -= 1;
            self.settle(page);
        }
    }

    pub fn insert(&mut self, index: usize, item: T) {
        self.splice(index..index, [item]);
    }

    pub fn push(&mut self, item: T) {
        let at = self.len;
        self.insert(at, item);
    }

    pub fn remove(&mut self, index: usize) -> Option<T> {
        self.splice(index..index + 1, []).pop()
    }

    /// The elements `range` names taken out, and `items` in their place; answers those taken.
    pub fn splice(&mut self, range: Range<usize>, items: impl IntoIterator<Item = T>) -> Vec<T> {
        let items: Vec<T> = items.into_iter().collect();
        let to = range.end.min(self.len);
        let from = range.start.min(to);
        let mut taken = Vec::with_capacity(to - from);
        let mut left = to - from;
        while left > 0 {
            let (page, at) = self.locate(from);
            let Some(held) = self.pages.get_mut(page) else {
                break;
            };
            let each = Rc::make_mut(&mut held.items);
            let n = (each.len().saturating_sub(at)).min(left);
            if n == 0 {
                break;
            }
            taken.extend(each.drain(at..at + n));
            self.len -= n;
            left -= n;
            if each.is_empty() {
                self.pages.remove(page);
            } else {
                self.reweigh(page);
            }
        }
        if !items.is_empty() && self.pages.is_empty() {
            self.pages.push(Page {
                items: Rc::new(Vec::new()),
                bytes: 0,
            });
        }
        if self.pages.is_empty() {
            return taken;
        }
        let (page, at) = self.locate(from);
        if !items.is_empty()
            && let Some(held) = self.pages.get_mut(page)
        {
            self.len += items.len();
            let each = Rc::make_mut(&mut held.items);
            let at = at.min(each.len());
            each.splice(at..at, items);
        }
        self.settle(page);
        taken
    }

    fn reweigh(&mut self, page: usize) {
        if let Some(held) = self.pages.get_mut(page) {
            held.bytes = held.items.iter().map(Weighed::bytes).sum();
        }
    }

    /// Page `page` under the bound: split at its middle by bytes past it, removed when empty,
    /// joined with a neighbour when both together hold at most half the bound.
    fn settle(&mut self, page: usize) {
        let Some(held) = self.pages.get_mut(page) else {
            return;
        };
        held.bytes = held.items.iter().map(Weighed::bytes).sum();
        if held.items.is_empty() {
            self.pages.remove(page);
            return;
        }
        if held.bytes > PAGE && held.items.len() > 1 {
            let items = Rc::make_mut(&mut held.items);
            let half = held.bytes / 2;
            let mut sum = 0;
            let mut cut = items.len() - 1;
            for (at, item) in items.iter().enumerate() {
                sum += item.bytes();
                if sum >= half {
                    cut = (at + 1).min(items.len() - 1);
                    break;
                }
            }
            let rest = items.split_off(cut.max(1));
            let left: usize = items.iter().map(Weighed::bytes).sum();
            let right = held.bytes - left;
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
                    Rc::make_mut(&mut a.items).extend(Rc::unwrap_or_clone(b.items));
                    a.bytes += bytes;
                }
                return;
            }
        }
    }
}
