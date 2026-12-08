//! The held field's view (arch/writers wmint2.md C1): its cells in display order in one counted
//! tree, each keyed (a head char, an own char the head does not hold yet, or the key of a gap
//! whose char the head no longer holds) or local (an unsent own char), and hidden while a pending
//! record deletes it. Keyed cells stand in key order, so a key is found by a search of the keyed
//! cells alone; a keyed cell is placed before the first keyed cell past it, after every local of
//! its gap.

use std::cell::Cell as Flag;
use std::cmp::Ordering;
use std::hash::Hasher;
use std::rc::Rc;

use sequence::chunk::key::{El, Inc, Key, Run};
use sequence::chunk::router::Router;
use sequence::chunk::text::{Chars, Seg, byte};
use sequence::shared::Shared;
use sequence::tree::{At, Total, Tree, Unit, Write};

use crate::error::StorageError;

/// A cell's identity in the tree, minted once and never reused.
pub type Handle = u32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    Keyed { run: Run, off: i64 },
    Local { record: i64, index: u32 },
}

impl Cell {
    fn at(&self, item: u32) -> Self {
        match self {
            Self::Keyed { run, off } => Self::Keyed {
                run: Run::clone(run),
                off: off + i64::from(item),
            },
            Self::Local { record, index } => Self::Local {
                record: *record,
                index: index + item,
            },
        }
    }
}

/// What a keyed cell is to the view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Head,
    Own,
    /// A key the head no longer holds, kept while a local of its gap follows it.
    Gap,
}

/// The bytes a slice holds in its own footprint: what fits beside a `String`'s capacity, whose
/// unused values carry the tag.
const INLINE: usize = size_of::<String>() - size_of::<usize>() - 1;

/// A piece's chars: in the slice itself while they fit (a typed char always does), else its own
/// until it is cut, then a byte range of the text its pieces share, so a cut copies neither side.
/// A join that is not one shared range is owned again, so a piece that grows by joins grows its
/// own buffer rather than copying itself at each.
#[derive(Clone, Debug)]
pub enum Slice {
    Inline {
        len: u8,
        bytes: [u8; INLINE],
    },
    Own(String),
    Shared {
        text: Rc<String>,
        from: u32,
        to: u32,
    },
}

impl Default for Slice {
    fn default() -> Self {
        Self::Inline {
            len: 0,
            bytes: [0; INLINE],
        }
    }
}

impl From<&str> for Slice {
    fn from(text: &str) -> Self {
        let mut bytes = [0; INLINE];
        match (bytes.get_mut(..text.len()), u8::try_from(text.len())) {
            (Some(into), Ok(len)) => {
                into.copy_from_slice(text.as_bytes());
                Self::Inline { len, bytes }
            }
            _ => Self::Own(text.to_owned()),
        }
    }
}

impl std::ops::Deref for Slice {
    type Target = str;

    fn deref(&self) -> &str {
        match self {
            Self::Inline { len, bytes } => bytes
                .get(..usize::from(*len))
                .and_then(|held| std::str::from_utf8(held).ok())
                .unwrap_or_default(),
            Self::Own(text) => text,
            Self::Shared { text, from, to } => {
                text.get(*from as usize..*to as usize).unwrap_or_default()
            }
        }
    }
}

impl Slice {
    /// Cuts it before scalar `at`, answering the rest.
    fn split(&mut self, at: usize) -> Self {
        let cut = byte(self, at);
        let (text, from, to) = match std::mem::take(self) {
            inline @ Self::Inline { .. } => {
                *self = Self::from(inline.get(..cut).unwrap_or_default());
                return Self::from(inline.get(cut..).unwrap_or_default());
            }
            Self::Own(own) => {
                let to = u32::try_from(own.len()).unwrap_or(u32::MAX);
                (Rc::new(own), 0, to)
            }
            Self::Shared { text, from, to } => (text, from, to),
        };
        let cut = from.saturating_add(u32::try_from(cut).unwrap_or(u32::MAX));
        *self = Self::Shared {
            text: Rc::clone(&text),
            from,
            to: cut,
        };
        Self::Shared {
            text,
            from: cut,
            to,
        }
    }

    fn join(&mut self, next: &Self) {
        match (&mut *self, next) {
            (Self::Own(own), _) => own.push_str(next),
            (Self::Inline { len, bytes }, _) if usize::from(*len) + next.len() <= INLINE => {
                let at = usize::from(*len);
                if let Some(into) = bytes.get_mut(at..at + next.len()) {
                    into.copy_from_slice(next.as_bytes());
                    *len += u8::try_from(next.len()).unwrap_or(0);
                }
            }
            (
                Self::Shared { text, to, .. },
                Self::Shared {
                    text: after,
                    from,
                    to: end,
                },
            ) if Rc::ptr_eq(text, after) && to == from => *to = *end,
            (Self::Inline { .. } | Self::Shared { .. }, _) => {
                let mut own = String::with_capacity(self.len() + next.len());
                own.push_str(self);
                own.push_str(next);
                *self = Self::Own(own);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Piece {
    pub first: Handle,
    pub len: u32,
    /// The pending records deleting it, and one more for a gap.
    pub hidden: u32,
    pub state: State,
    pub cell: Cell,
    pub text: Slice,
}

impl Piece {
    #[must_use]
    pub const fn keyed(&self) -> bool {
        matches!(self.cell, Cell::Keyed { .. })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Count {
    pub items: u64,
    pub shown: u64,
    pub keyed: u64,
}

impl Total for Count {
    const ZERO: Self = Self {
        items: 0,
        shown: 0,
        keyed: 0,
    };

    fn add(&mut self, other: &Self) {
        self.items += other.items;
        self.shown += other.shown;
        self.keyed += other.keyed;
    }

    fn items(&self) -> u64 {
        self.items
    }
}

impl Unit for Piece {
    type Key = Handle;
    type Sum = Count;
    type Tag = ();
    type Layout = Shared;
    const CAP: usize = 32;
    const TAGGED: bool = false;

    fn key(&self) -> Handle {
        self.first
    }

    fn last(&self) -> Handle {
        self.first + self.len - 1
    }

    fn len(&self) -> u32 {
        self.len
    }

    fn offset(&self, key: &Handle) -> Option<u32> {
        (self.first..self.first + self.len)
            .contains(key)
            .then(|| key - self.first)
    }

    fn split(&mut self, at: u32) -> Self {
        let text = self.text.split(at as usize);
        let tail = Self {
            first: self.first + at,
            len: self.len - at,
            hidden: self.hidden,
            state: self.state,
            cell: self.cell.at(at),
            text,
        };
        self.len = at;
        tail
    }

    fn continues(&self, next: &Self) -> bool {
        next.first == self.first + self.len
            && next.hidden == self.hidden
            && next.state == self.state
            && next.cell == self.cell.at(self.len)
    }

    fn absorb(&mut self, next: &Self) {
        self.len += next.len;
        self.text.join(&next.text);
    }

    fn sum(&self) -> Count {
        let items = u64::from(self.len);
        Count {
            items,
            shown: if self.hidden == 0 { items } else { 0 },
            keyed: if self.keyed() { items } else { 0 },
        }
    }
}

/// A keyed cell the view holds.
#[derive(Clone, Copy, Debug)]
pub struct Keyed {
    pub handle: Handle,
    pub state: State,
    pub hidden: u32,
    /// The cells after it in its piece: the same run at the next offsets.
    pub rest: u32,
}

#[derive(Clone, Default)]
pub struct View {
    pub tree: Tree<Piece>,
    next: Handle,
    pub router: Router,
    /// Keys compared by the view's searches.
    pub compared: u64,
    /// Whether its row shows the text as it stands: no cell it shows was placed, taken out,
    /// hidden, shown again or given other chars since [`View::moved`] last answered. A view
    /// built afresh has not been shown.
    rendered: Flag<bool>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn lost(what: &str) -> StorageError {
    StorageError::Invariant(format!("the held view holds no {what}"))
}

/// The `len` scalars of `text` from scalar `from`.
fn scalars(text: &str, from: usize, len: usize) -> &str {
    let at = byte(text, from);
    let rest = text.get(at..).unwrap_or_default();
    rest.get(..byte(rest, len)).unwrap_or_default()
}

pub(super) fn inc_of(run: &[El]) -> Result<Inc, StorageError> {
    run.first()
        .and_then(El::incarnation)
        .ok_or_else(|| lost("incarnation of a key"))
}

impl View {
    #[must_use]
    pub fn new(router: Router) -> Self {
        Self {
            router,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn total(&self) -> Count {
        self.tree.total()
    }

    /// Whether a cell it shows changed since this last answered, which its row then shows: a
    /// landing or a verdict that leaves every shown cell as it was moves nothing to render.
    pub fn moved(&self) -> bool {
        !self.rendered.replace(true)
    }

    /// Its row may not show it: the next [`View::moved`] answers that it moved.
    pub fn stale(&self) {
        self.rendered.set(false);
    }

    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        for piece in self.tree.spans() {
            if piece.hidden == 0 {
                out.push_str(&piece.text);
            }
        }
        out
    }

    /// The handle the next placed cell takes: every cell placed since holds one at or past it.
    #[must_use]
    pub const fn handles(&self) -> Handle {
        self.next
    }

    fn alloc(&mut self, len: u32) -> Handle {
        let first = self.next;
        self.next += len;
        first
    }

    /// The position of `handle` among every cell.
    pub fn locate(&self, handle: Handle) -> Result<u64, StorageError> {
        let at = self.tree.find(handle).ok_or_else(|| lost("handle"))?;
        let (before, ()) = self.tree.prefix(at);
        Ok(before.items + u64::from(at.item))
    }

    pub fn piece(&self, handle: Handle) -> Result<(&Piece, u32), StorageError> {
        let at = self.tree.find(handle).ok_or_else(|| lost("handle"))?;
        Ok((self.tree.span(at), at.item))
    }

    /// The handle of the cell at position `items`, shown or not.
    #[must_use]
    pub fn at(&self, items: u64) -> Option<Handle> {
        let found = self.tree.seek(&|sum| sum.items, items)?;
        Some(self.tree.span(found.at).first + found.at.item)
    }

    /// The handle of the shown char at `index`.
    #[must_use]
    pub fn shown(&self, index: u64) -> Option<Handle> {
        let found = self.tree.seek(&|sum| sum.shown, index)?;
        Some(self.tree.span(found.at).first + found.at.item)
    }

    /// Keyed cells before position `items`, and shown chars before it.
    #[must_use]
    pub fn before(&self, items: u64) -> (u64, u64) {
        let Some(found) = self.tree.seek(&|sum| sum.items, items) else {
            let total = self.tree.total();
            return (total.keyed, total.shown);
        };
        let piece = self.tree.span(found.at);
        let item = u64::from(found.at.item);
        (
            found.before.keyed + if piece.keyed() { item } else { 0 },
            found.before.shown + if piece.hidden == 0 { item } else { 0 },
        )
    }

    /// The `index`th keyed cell, hidden ones counted.
    #[must_use]
    pub fn keyed_at(&self, index: u64) -> Option<(&Piece, u32, u64)> {
        self.keyed(index)
    }

    /// The `index`th keyed cell, hidden ones counted: its piece, its item in it, and its
    /// position among every cell.
    fn keyed(&self, index: u64) -> Option<(&Piece, u32, u64)> {
        let found = self.tree.seek(&|sum| sum.keyed, index)?;
        let piece = self.tree.span(found.at);
        Some((
            piece,
            found.at.item,
            found.before.items + u64::from(found.at.item),
        ))
    }

    /// The first keyed cell whose key is not below `key`: its index among keyed cells and
    /// whether its key is `key`.
    fn lower(&mut self, key: &Key<'_>) -> Result<(u64, bool), StorageError> {
        let (mut lo, mut hi) = (0, self.tree.total().keyed);
        let mut compared = 0;
        let mut equal = false;
        while lo < hi {
            let mid = u64::midpoint(lo, hi);
            let (piece, item, _) = self.keyed(mid).ok_or_else(|| lost("keyed cell"))?;
            let Cell::Keyed { run, off } = &piece.cell else {
                return Err(lost("keyed cell"));
            };
            compared += 1;
            match self
                .router
                .cmp(&Key::char(run, off + i64::from(item)), key)
                .map_err(crate::fields::engine)?
            {
                Ordering::Less => lo = mid + 1,
                Ordering::Equal => {
                    equal = true;
                    hi = mid;
                }
                Ordering::Greater => hi = mid,
            }
        }
        self.compared += compared;
        Ok((lo, equal))
    }

    /// The keyed cell at `run`, `off`, when the view holds it.
    pub fn held(&mut self, run: &Run, off: i64) -> Result<Option<Keyed>, StorageError> {
        if !self.router.holds(inc_of(run)?) {
            return Ok(None);
        }
        let (index, equal) = self.lower(&Key::char(run, off))?;
        if !equal {
            return Ok(None);
        }
        let (piece, item, _) = self.keyed(index).ok_or_else(|| lost("keyed cell"))?;
        Ok(Some(Keyed {
            handle: piece.first + item,
            state: piece.state,
            hidden: piece.hidden,
            rest: piece.len - item - 1,
        }))
    }

    /// Places the keyed cells of `seg` the view does not hold, each before the first keyed cell
    /// past it; one it holds is left where it stands, raised to `Head` with the head's chars when
    /// `state` is: a seed's keys name the chars of the value each side seeded from, so a device
    /// that seeded from a value the deployment's start did not holds them under other chars.
    /// Answers the cells placed.
    pub fn place(&mut self, seg: &Seg, state: State) -> Result<usize, StorageError> {
        self.place_into(seg, state, &mut Vec::new())
    }

    /// Places `seg`, pushing each run of its cells as `(first handle, length)` onto `cells`.
    pub fn place_into(
        &mut self,
        seg: &Seg,
        state: State,
        cells: &mut Vec<(Handle, u32)>,
    ) -> Result<usize, StorageError> {
        let mut done = 0;
        let mut placed = 0;
        while done < seg.len {
            let rest = seg.part(done, seg.len);
            let (index, equal) = self.lower(&rest.key())?;
            let next = self.keyed(index).map(|(piece, item, items)| {
                let n = usize::try_from(piece.len - item)
                    .unwrap_or(usize::MAX)
                    .min(rest.len);
                let raise = state == State::Head
                    && equal
                    && (piece.state != State::Head
                        || scalars(&piece.text, item as usize, n) != scalars(&rest.text, 0, n));
                (piece.first + item, n, raise, piece.cell.at(item), items)
            });
            let items = next
                .as_ref()
                .map_or_else(|| self.tree.total().items, |(_, _, _, _, items)| *items);
            if equal {
                let (start, n, raise, _, _) = next.ok_or_else(|| lost("keyed cell"))?;
                if raise {
                    let chars = scalars(&rest.text, 0, n);
                    self.change(start, n, &mut |piece| {
                        piece.state = State::Head;
                        let from = (piece.first - start) as usize;
                        piece.text = Slice::from(scalars(chars, from, piece.len as usize));
                    })?;
                }
                cells.push((start, u32::try_from(n).map_err(|_| lost("length"))?));
                done += n;
                continue;
            }
            let n = match &next {
                Some((_, _, _, cell, _)) => {
                    let Cell::Keyed { run, off } = cell else {
                        return Err(lost("keyed cell"));
                    };
                    self.compared += 1;
                    rest.below(&self.router, &Key::char(run, *off))
                        .map_err(crate::fields::engine)?
                        .max(1)
                }
                None => rest.len,
            };
            let len = u32::try_from(n).map_err(|_| lost("length"))?;
            let first = self.alloc(len);
            cells.push((first, len));
            let at = self.at_items(items);
            self.stale();
            self.tree.insert(
                at,
                Piece {
                    first,
                    len,
                    hidden: 0,
                    state,
                    cell: Cell::Keyed {
                        run: Run::clone(&rest.run),
                        off: rest.off,
                    },
                    text: Slice::from(rest.text.get(..byte(&rest.text, n)).unwrap_or_default()),
                },
            );
            done += n;
            placed += n;
        }
        Ok(placed)
    }

    /// Places a gap's key the head no longer holds, hidden, so the locals after it keep their
    /// gap.
    pub fn place_gap(&mut self, run: &Run, off: i64) -> Result<Handle, StorageError> {
        let seg = Seg {
            run: Run::clone(run),
            off,
            len: 1,
            text: Chars::from("\u{fffc}"),
        };
        self.place(&seg, State::Gap)?;
        let held = self.held(run, off)?.ok_or_else(|| lost("gap"))?;
        if held.state == State::Gap && held.hidden == 0 {
            self.change(held.handle, 1, &mut |piece| piece.hidden = 1)?;
        }
        Ok(held.handle)
    }

    fn at_items(&self, items: u64) -> At {
        if let Some(found) = self.tree.seek(&|sum| sum.items, items) {
            return found.at;
        }
        match items
            .checked_sub(1)
            .and_then(|last| self.tree.seek(&|sum| sum.items, last))
        {
            Some(found) => At {
                span: found.at.span + 1,
                item: 0,
                ..found.at
            },
            None => self.tree.start(),
        }
    }

    /// Places local cells of `record` from `index` at position `items`, answering the first
    /// one's handle.
    pub fn place_local(&mut self, items: u64, record: i64, index: u32, text: &str) -> Handle {
        let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        let first = self.alloc(len);
        let at = self.at_items(items);
        self.stale();
        self.tree.insert(
            at,
            Piece {
                first,
                len,
                hidden: 0,
                state: State::Own,
                cell: Cell::Local { record, index },
                text: Slice::from(text),
            },
        );
        first
    }

    /// Applies `change` to the `len` cells from `handle`, piece by piece. A piece it shows or
    /// hides, or whose shown chars it changes, leaves the view moved ([`View::moved`]).
    pub fn change(
        &mut self,
        handle: Handle,
        len: usize,
        change: &mut dyn FnMut(&mut Piece),
    ) -> Result<(), StorageError> {
        let mut shifted = false;
        self.each(
            handle,
            len,
            &mut Write::Change(&mut |piece: &mut Piece| {
                let before = (piece.hidden == 0).then(|| digest(&piece.text));
                change(piece);
                let after = (piece.hidden == 0).then(|| digest(&piece.text));
                shifted |= before != after;
            }),
        )?;
        if shifted {
            self.stale();
        }
        Ok(())
    }

    /// Takes the `len` cells from `handle` out of the order; one it showed leaves the view moved.
    pub fn remove(&mut self, handle: Handle, len: usize) -> Result<(), StorageError> {
        if self.shows(handle, len) {
            self.stale();
        }
        self.each(handle, len, &mut Write::Remove)
    }

    /// Whether any of the `len` cells from `handle` is shown.
    fn shows(&self, handle: Handle, len: usize) -> bool {
        let end = u64::from(handle) + u64::try_from(len).unwrap_or(u64::MAX);
        let mut at = handle;
        while u64::from(at) < end {
            let Some(found) = self.tree.find(at) else {
                return false;
            };
            let piece = self.tree.span(found);
            if piece.hidden == 0 {
                return true;
            }
            at = piece.first + piece.len;
        }
        false
    }

    fn each(
        &mut self,
        handle: Handle,
        len: usize,
        write: &mut Write<'_, Piece>,
    ) -> Result<(), StorageError> {
        let end = u64::from(handle) + u64::try_from(len).unwrap_or(u64::MAX);
        let mut at = handle;
        while u64::from(at) < end {
            let found = self.tree.find(at).ok_or_else(|| lost("handle"))?;
            let piece = self.tree.span(found);
            let n = u64::from(piece.len - found.item).min(end - u64::from(at));
            let (before, ()) = self.tree.prefix(found);
            let from = before.items + u64::from(found.item);
            self.tree.write(from, from + n, write);
            at += u32::try_from(n).map_err(|_| lost("length"))?;
        }
        Ok(())
    }

    /// The text of the `len` cells from `handle`, in handle order.
    #[must_use]
    pub fn text(&self, handle: Handle, len: u32) -> String {
        let mut out = String::new();
        let mut at = handle;
        while at < handle + len {
            let Some(found) = self.tree.find(at) else {
                break;
            };
            let piece = self.tree.span(found);
            let n = (piece.len - found.item).min(handle + len - at);
            let from = byte(&piece.text, found.item as usize);
            let to = byte(&piece.text, (found.item + n) as usize);
            out.push_str(piece.text.get(from..to).unwrap_or_default());
            at += n;
        }
        out
    }

    /// Whether the cell after `handle` is a local: a gap a head delete must keep.
    pub fn local_follows(&self, handle: Handle) -> Result<bool, StorageError> {
        let items = self.locate(handle)?;
        Ok(self
            .tree
            .seek(&|sum| sum.items, items + 1)
            .is_some_and(|found| !self.tree.span(found.at).keyed()))
    }

    /// Every piece in order.
    pub fn pieces(&self) -> impl Iterator<Item = &Piece> {
        self.tree.spans()
    }

    pub fn pieces_rev(&self) -> impl Iterator<Item = &Piece> {
        self.tree.spans_rev()
    }

    /// The keyed cells of incarnation `inc` in key order, a piece's cells at a time: each one's
    /// first handle, key and length.
    pub fn of(&mut self, inc: Inc) -> Result<Vec<(Handle, Run, i64, u32)>, StorageError> {
        let run: Run = Rc::from([El::inc(inc)].as_slice());
        let (mut index, _) = self.lower(&Key {
            run: &run,
            off: None,
        })?;
        let mut out = Vec::new();
        while let Some((piece, item, _)) = self.keyed(index) {
            let Cell::Keyed { run, off } = &piece.cell else {
                return Err(lost("keyed cell"));
            };
            if inc_of(run)? != inc {
                break;
            }
            out.push((
                piece.first + item,
                Run::clone(run),
                off + i64::from(item),
                piece.len - item,
            ));
            index += u64::from(piece.len - item);
        }
        Ok(out)
    }

    /// Re-keys the `len` cells from `handle` to `run`, `off`.
    pub fn rekey(
        &mut self,
        handle: Handle,
        len: usize,
        run: &Run,
        off: i64,
    ) -> Result<(), StorageError> {
        self.each(
            handle,
            len,
            &mut Write::Change(&mut |piece: &mut Piece| {
                piece.cell = Cell::Keyed {
                    run: Run::clone(run),
                    off: off + i64::from(piece.first - handle),
                };
            }),
        )
    }
}

/// The chars of a shown piece, told apart from other chars without a copy of them.
fn digest(text: &str) -> u64 {
    let mut hasher = rustc_hash::FxHasher::default();
    hasher.write(text.as_bytes());
    hasher.finish()
}
