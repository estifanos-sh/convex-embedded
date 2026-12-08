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

/// What a keyed cell is to the view.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Head,
    Own,
    /// A key the head no longer holds, kept while a local of its gap follows it.
    Gap,
}

impl State {
    const fn bits(self) -> u32 {
        match self {
            Self::Head => 0,
            Self::Own => 1,
            Self::Gap => 2,
        }
    }

    const fn of(word: u32) -> Self {
        match word & 3 {
            0 => Self::Head,
            1 => Self::Own,
            _ => Self::Gap,
        }
    }
}

/// The bytes a slice holds in its own footprint: the bytes beside a shared text's pointer, less
/// the one that counts them.
const INLINE: usize = 2 * size_of::<u32>() - 1;

/// A piece's chars: in the slice itself while they fit (a typed char always does), else a byte
/// range of a text its pieces share, so a cut copies neither side. A text no other piece holds
/// grows in place when a join lands at its end, so a piece that grows by joins never copies
/// itself at each.
#[derive(Clone, Debug)]
pub enum Slice {
    Inline {
        len: u8,
        bytes: [u8; INLINE],
    },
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
            _ => Self::own(text.to_owned()),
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
            Self::Shared { text, from, to } => {
                text.get(*from as usize..*to as usize).unwrap_or_default()
            }
        }
    }
}

impl Slice {
    fn own(text: String) -> Self {
        let to = u32::try_from(text.len()).unwrap_or(u32::MAX);
        Self::Shared {
            text: Rc::new(text),
            from: 0,
            to,
        }
    }

    /// Cuts it before scalar `at`, answering the rest.
    fn split(&mut self, at: usize) -> Self {
        let cut = byte(self, at);
        let (text, from, to) = match std::mem::take(self) {
            inline @ Self::Inline { .. } => {
                *self = Self::from(inline.get(..cut).unwrap_or_default());
                return Self::from(inline.get(cut..).unwrap_or_default());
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
            (Self::Inline { len, bytes }, _) if usize::from(*len) + next.len() <= INLINE => {
                let at = usize::from(*len);
                if let Some(into) = bytes.get_mut(at..at + next.len()) {
                    into.copy_from_slice(next.as_bytes());
                    *len += u8::try_from(next.len()).unwrap_or(0);
                }
                return;
            }
            (
                Self::Shared { text, to, .. },
                Self::Shared {
                    text: after,
                    from,
                    to: end,
                },
            ) if Rc::ptr_eq(text, after) && to == from => {
                *to = *end;
                return;
            }
            (Self::Shared { text, from, to }, _) if *from == 0 => {
                if let Some(own) = Rc::get_mut(text).filter(|own| own.len() == *to as usize) {
                    own.push_str(next);
                    *to = u32::try_from(own.len()).unwrap_or(u32::MAX);
                    return;
                }
            }
            _ => {}
        }
        let mut own = String::with_capacity(self.len() + next.len());
        own.push_str(self);
        own.push_str(next);
        *self = Self::own(own);
    }
}

/// A run of the view's cells, 40 bytes: its key is a run the view's `Origins` hold and an offset
/// past theirs, or its record and index, so no piece holds a run's pointer of its own.
#[derive(Clone, Debug)]
pub struct Piece {
    pub first: Handle,
    pub len: u32,
    /// The pending records deleting it, and one more for a gap.
    pub hidden: u32,
    /// Its state in the low two bits, whether it is keyed in the next, and a local's index of its
    /// first cell above those.
    word: u32,
    /// A keyed piece's origin above its first cell's offset past the origin's; a local's record.
    at: u64,
    pub text: Slice,
}

/// A keyed piece's origin above its offset past the origin's, which is negative for cells of the
/// run below the origin's first.
fn pack(origin: u32, past: i32) -> u64 {
    (u64::from(origin) << 32) | u64::from(u32::from_ne_bytes(past.to_ne_bytes()))
}

/// The bits of a piece's word below a local's index.
const SHIFT: u32 = 3;
const KEYED: u32 = 4;

impl Piece {
    fn new_keyed(
        first: Handle,
        len: u32,
        state: State,
        origin: u32,
        past: i32,
        text: Slice,
    ) -> Self {
        Self {
            first,
            len,
            hidden: 0,
            word: state.bits() | KEYED,
            at: pack(origin, past),
            text,
        }
    }

    fn new_local(first: Handle, len: u32, record: i64, index: u32, text: Slice) -> Self {
        Self {
            first,
            len,
            hidden: 0,
            word: State::Own.bits() | (index << SHIFT),
            at: u64::from_ne_bytes(record.to_ne_bytes()),
            text,
        }
    }

    #[must_use]
    pub const fn keyed(&self) -> bool {
        self.word & KEYED != 0
    }

    #[must_use]
    pub const fn state(&self) -> State {
        State::of(self.word)
    }

    pub const fn set_state(&mut self, state: State) {
        self.word = (self.word & !3) | state.bits();
    }

    /// A keyed piece's origin and its first cell's offset past the origin's.
    const fn origin(&self) -> Option<(u32, i32)> {
        if self.keyed() {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the two halves of the word it was packed from"
            )]
            Some((
                (self.at >> 32) as u32,
                i32::from_ne_bytes((self.at as u32).to_ne_bytes()),
            ))
        } else {
            None
        }
    }

    /// A local piece's record and its first cell's index there.
    const fn local(&self) -> Option<(i64, u32)> {
        if self.keyed() {
            None
        } else {
            Some((
                i64::from_ne_bytes(self.at.to_ne_bytes()),
                self.word >> SHIFT,
            ))
        }
    }

    /// Keyed by `origin`, its first cell `past` that origin's offset.
    fn key_to(&mut self, origin: u32, past: i32) {
        self.word = (self.word & 3) | KEYED;
        self.at = pack(origin, past);
    }

    /// Local, its first cell `index` of `record`.
    fn unkey_to(&mut self, record: i64, index: u32) {
        self.word = (self.word & 3) | (index << SHIFT);
        self.at = u64::from_ne_bytes(record.to_ne_bytes());
    }
}

/// Whether a record may hold `chars` chars: past `INDEXES` a write is refused whole, before it
/// places or hides a cell (docs/spec/runtime/limits/documents.yaml, Document).
pub(super) fn fits(chars: usize) -> Result<(), StorageError> {
    if u32::try_from(chars).is_ok_and(|chars| chars <= INDEXES) {
        Ok(())
    } else {
        Err(StorageError::chars())
    }
}

/// The greatest index of a record's chars a local piece holds: the index is packed above a
/// piece's state, and a record's chars are bounded far below it by the value a write carries
/// (docs/spec/runtime/limits/documents.yaml, Document).
const INDEXES: u32 = u32::MAX >> SHIFT;

/// A run the view's keyed pieces name, and the offset they count theirs from.
#[derive(Clone, Debug)]
struct Origin {
    run: Run,
    off: i64,
    /// The view's cells keyed by it: it goes with the last.
    cells: u64,
}

/// The runs keyed pieces name, by the origin a piece holds: a piece cut, joined or changed keeps
/// its origin, so a keystroke into a keyed piece copies no run's pointer.
#[derive(Clone, Debug, Default)]
struct Origins {
    slots: Vec<Option<Origin>>,
    free: Vec<u32>,
}

impl Origins {
    fn get(&self, origin: u32) -> Option<&Origin> {
        self.slots.get(origin as usize)?.as_ref()
    }

    /// An origin for `cells` cells of `run` from `off`.
    fn add(&mut self, run: Run, off: i64, cells: u64) -> u32 {
        let origin = Some(Origin { run, off, cells });
        if let Some(at) = self.free.pop()
            && let Some(slot) = self.slots.get_mut(at as usize)
        {
            *slot = origin;
            return at;
        }
        self.slots.push(origin);
        u32::try_from(self.slots.len() - 1).unwrap_or(u32::MAX)
    }

    fn hold(&mut self, origin: u32, cells: u64) {
        if let Some(Some(held)) = self.slots.get_mut(origin as usize) {
            held.cells += cells;
        }
    }

    /// `cells` of the origin's cells leave the view; the last leaving takes it out.
    fn release(&mut self, origin: u32, cells: u64) {
        let Some(slot) = self.slots.get_mut(origin as usize) else {
            return;
        };
        if let Some(held) = slot {
            held.cells = held.cells.saturating_sub(cells);
            if held.cells == 0 {
                *slot = None;
                self.free.push(origin);
            }
        }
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
        let mut tail = Self {
            first: self.first + at,
            len: self.len - at,
            hidden: self.hidden,
            word: self.word,
            at: self.at,
            text,
        };
        match self.origin() {
            Some((origin, past)) => tail.key_to(origin, past.saturating_add_unsigned(at)),
            None => tail.word += at << SHIFT,
        }
        self.len = at;
        tail
    }

    fn continues(&self, next: &Self) -> bool {
        next.first == self.first + self.len
            && next.hidden == self.hidden
            && next.word & 3 == self.word & 3
            && match (self.origin(), next.origin()) {
                (Some((origin, past)), Some((after, from))) => {
                    origin == after && i64::from(past) + i64::from(self.len) == i64::from(from)
                }
                (None, None) => {
                    next.at == self.at && next.word >> SHIFT == (self.word >> SHIFT) + self.len
                }
                _ => false,
            }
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
    origins: Origins,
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
            let (run, off) = self.key(piece).ok_or_else(|| lost("keyed cell"))?;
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
            state: piece.state(),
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
                    && (piece.state() != State::Head
                        || scalars(&piece.text, item as usize, n) != scalars(&rest.text, 0, n));
                let key = self
                    .key(piece)
                    .map(|(run, off)| (Run::clone(run), off + i64::from(item)));
                (piece.first + item, n, raise, key, items)
            });
            let items = next
                .as_ref()
                .map_or_else(|| self.tree.total().items, |(_, _, _, _, items)| *items);
            if equal {
                let (start, n, raise, _, _) = next.ok_or_else(|| lost("keyed cell"))?;
                if raise {
                    let chars = scalars(&rest.text, 0, n);
                    self.change(start, n, &mut |piece| {
                        piece.set_state(State::Head);
                        let from = (piece.first - start) as usize;
                        piece.text = Slice::from(scalars(chars, from, piece.len as usize));
                    })?;
                }
                cells.push((start, u32::try_from(n).map_err(|_| lost("length"))?));
                done += n;
                continue;
            }
            let n = match &next {
                Some((_, _, _, key, _)) => {
                    let (run, off) = key.as_ref().ok_or_else(|| lost("keyed cell"))?;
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
            let (origin, past) = self.origin(items, &rest.run, rest.off, u64::from(len));
            let at = self.at_items(items);
            self.stale();
            self.tree.insert(
                at,
                Piece::new_keyed(
                    first,
                    len,
                    state,
                    origin,
                    past,
                    Slice::from(rest.text.get(..byte(&rest.text, n)).unwrap_or_default()),
                ),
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
    pub fn place_local(
        &mut self,
        items: u64,
        record: i64,
        index: u32,
        text: &str,
    ) -> Result<Handle, StorageError> {
        let len = u32::try_from(text.chars().count()).map_err(|_| lost("length"))?;
        if index.checked_add(len).is_none_or(|end| end > INDEXES) {
            return Err(StorageError::chars());
        }
        let first = self.alloc(len);
        let at = self.at_items(items);
        self.stale();
        self.tree.insert(
            at,
            Piece::new_local(first, len, record, index, Slice::from(text)),
        );
        Ok(first)
    }

    /// The origin `cells` cells of `run` from `off`, placed at position `items`, take, and the
    /// offset of the first past it: the piece before them's or the piece after them's, when it
    /// names the same run, so one run holds one origin however its segments arrive.
    fn origin(&mut self, items: u64, run: &Run, off: i64, cells: u64) -> (u32, i32) {
        let shared = [items.checked_sub(1), Some(items)]
            .into_iter()
            .flatten()
            .find_map(|near| {
                let found = self.tree.seek(&|sum| sum.items, near)?;
                let (origin, _) = self.tree.span(found.at).origin()?;
                let held = self.origins.get(origin)?;
                let same = Rc::ptr_eq(&held.run, run) || held.run == *run;
                let past = i32::try_from(off.checked_sub(held.off)?).ok()?;
                let end = i64::from(past).checked_add(i64::try_from(cells).ok()?)?;
                (same && i32::try_from(end).is_ok()).then_some((origin, past))
            });
        if let Some((origin, past)) = shared {
            self.origins.hold(origin, cells);
            return (origin, past);
        }
        (self.origins.add(Run::clone(run), off, cells), 0)
    }

    /// The keyed cells among the `len` from `handle` leave their origins.
    fn release(&mut self, handle: Handle, len: usize) {
        let end = u64::from(handle) + u64::try_from(len).unwrap_or(u64::MAX);
        let mut at = handle;
        while u64::from(at) < end {
            let Some(found) = self.tree.find(at) else {
                return;
            };
            let piece = self.tree.span(found);
            let n = u64::from(piece.len - found.item).min(end - u64::from(at));
            if let Some((origin, _)) = piece.origin() {
                self.origins.release(origin, n);
            }
            at += u32::try_from(n).unwrap_or(u32::MAX);
        }
    }

    /// A keyed piece's run and its first cell's offset; none for a local.
    #[must_use]
    pub fn key(&self, piece: &Piece) -> Option<(&Run, i64)> {
        let (origin, past) = piece.origin()?;
        let held = self.origins.get(origin)?;
        Some((&held.run, held.off + i64::from(past)))
    }

    /// The cell `piece` starts at.
    pub fn cell(&self, piece: &Piece) -> Result<Cell, StorageError> {
        match piece.local() {
            Some((record, index)) => Ok(Cell::Local { record, index }),
            None => self
                .key(piece)
                .map(|(run, off)| Cell::Keyed {
                    run: Run::clone(run),
                    off,
                })
                .ok_or_else(|| lost("origin of a keyed cell")),
        }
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
        self.release(handle, len);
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
            let (run, off) = self.key(piece).ok_or_else(|| lost("keyed cell"))?;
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
        if i32::try_from(len).is_err() {
            return Err(StorageError::chars());
        }
        self.release(handle, len);
        let origin = self.origins.add(
            Run::clone(run),
            off,
            u64::try_from(len).map_err(|_| lost("length"))?,
        );
        self.each(
            handle,
            len,
            &mut Write::Change(&mut |piece: &mut Piece| {
                piece.key_to(
                    origin,
                    i32::try_from(piece.first - handle).unwrap_or_default(),
                );
            }),
        )
    }

    /// The `len` cells from `handle` local again: chars `index..` of `record`.
    pub fn unkey(
        &mut self,
        handle: Handle,
        len: usize,
        record: i64,
        index: u32,
    ) -> Result<(), StorageError> {
        let cells = u32::try_from(len).map_err(|_| lost("length"))?;
        if index.checked_add(cells).is_none_or(|end| end > INDEXES) {
            return Err(StorageError::chars());
        }
        self.release(handle, len);
        self.each(
            handle,
            len,
            &mut Write::Change(&mut |piece: &mut Piece| {
                piece.unkey_to(record, index + (piece.first - handle));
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
