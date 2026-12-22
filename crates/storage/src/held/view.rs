//! docs/spec/fields/held.yaml, Cells

use std::cell::Cell as Flag;
use std::cmp::Ordering;
use std::hash::Hasher;
use std::rc::Rc;

use sequence::chunk::codec::Chunk;
use sequence::chunk::key::{El, Inc, Key, Run, Who};
use sequence::chunk::router::Router;
use sequence::chunk::text::{Chars, Seg, Text, byte, count};
use sequence::shared::Shared;
use sequence::tree::{At, Total, Tree, Unit, Write};

use super::BOUND;
use crate::error::StorageError;

pub type Handle = u32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cell {
    Keyed { run: Run, off: i64 },
    Local { record: i64, index: u32 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Head,
    Own,
    /// docs/spec/fields/held.yaml, Gap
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

#[derive(Clone, Debug)]
pub struct Piece {
    #[expect(
        clippy::rc_buffer,
        reason = "a text no other piece holds grows in place, which a shared `str` cannot"
    )]
    shared: Option<Rc<String>>,
    pub first: Handle,
    pub len: u32,
    pub hidden: u32,
    origin: u32,
    word: u32,
    tail: [u8; 4],
    start: u32,
}

const _: () = assert!(size_of::<Piece>() <= 40);

const KEYED: u32 = 4;

#[cfg(feature = "counters")]
pub static WALKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(feature = "counters")]
fn walked(chars: u32) {
    WALKED.fetch_add(u64::from(chars), std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(feature = "counters"))]
const fn walked(_: u32) {}

#[cfg(feature = "counters")]
pub static LOOKED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/principles.yaml, Cost
#[cfg(feature = "counters")]
pub static WROTE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn width(bytes: &[u8], len: u32) -> usize {
    let mut at = 0;
    for _ in 0..len {
        at += match bytes.get(at) {
            Some(lead) if *lead < 0x80 => 1,
            Some(lead) if *lead >> 5 == 0b110 => 2,
            Some(lead) if *lead >> 4 == 0b1110 => 3,
            Some(_) => 4,
            None => return at,
        };
    }
    at
}

fn offset(text: &str, len: u32, at: u32) -> usize {
    let back = len.saturating_sub(at);
    walked(at.min(back));
    if at <= back {
        return byte(text, at as usize);
    }
    match back.checked_sub(1) {
        None => text.len(),
        Some(last) => text
            .char_indices()
            .rev()
            .nth(last as usize)
            .map_or_default(|(index, _)| index),
    }
}

impl Piece {
    fn new(first: Handle, len: u32, origin: u32, word: u32, text: &str) -> Self {
        let mut piece = Self {
            shared: None,
            first,
            len,
            hidden: 0,
            origin,
            word,
            tail: [0; 4],
            start: 0,
        };
        piece.set_text(text);
        piece
    }

    fn new_keyed(
        first: Handle,
        len: u32,
        state: State,
        origin: u32,
        past: i32,
        text: &str,
    ) -> Self {
        Self::new(first, len, origin, pack(past, state), text)
    }

    fn new_local(first: Handle, len: u32, text: &str) -> Self {
        Self::new(first, len, 0, State::Own.bits(), text)
    }

    #[must_use]
    pub fn text(&self) -> &str {
        match &self.shared {
            None => {
                let bytes = self
                    .tail
                    .get(..width(&self.tail, self.len))
                    .unwrap_or_default();
                std::str::from_utf8(bytes).unwrap_or_default()
            }
            Some(text) => text
                .get(self.start as usize..self.end())
                .unwrap_or_default(),
        }
    }

    #[must_use]
    pub fn chars(&self, from: u32, n: u32) -> &str {
        let text = self.text();
        let (at, to) = (
            offset(text, self.len, from),
            offset(text, self.len, from + n),
        );
        text.get(at..to).unwrap_or_default()
    }

    pub fn set_text(&mut self, text: &str) {
        match inline(text) {
            Some(tail) => {
                self.shared = None;
                self.tail = tail;
            }
            None => self.own(text.to_owned()),
        }
    }

    fn own(&mut self, text: String) {
        self.tail = u32::try_from(text.len()).unwrap_or(u32::MAX).to_ne_bytes();
        self.shared = Some(Rc::new(text));
        self.start = 0;
    }

    fn end(&self) -> usize {
        u32::from_ne_bytes(self.tail) as usize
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

    const fn origin(&self) -> Option<(u32, i32)> {
        if self.keyed() {
            Some((
                self.origin,
                i32::from_ne_bytes(self.word.to_ne_bytes()) >> 3,
            ))
        } else {
            None
        }
    }

    const fn key_to(&mut self, origin: u32, past: i32) {
        self.origin = origin;
        self.word = pack(past, self.state());
    }

    fn unkey_to(&mut self) {
        self.word = self.state().bits();
        self.origin = 0;
    }

    #[expect(clippy::rc_buffer, reason = "the shared text a piece holds")]
    fn split_text(&mut self, at: u32) -> (Option<Rc<String>>, [u8; 4], u32) {
        let text = self.text();
        let cut = offset(text, self.len, at);
        let rest = text.len() - cut;
        match &self.shared {
            None => {
                let (head, tail) = text.split_at(cut);
                let (head, tail) = (
                    inline(head).unwrap_or_default(),
                    inline(tail).unwrap_or_default(),
                );
                self.tail = head;
                (None, tail, 0)
            }
            Some(shared) => {
                let (shared, tail) = (Rc::clone(shared), self.tail);
                let end = self.end() - rest;
                self.tail = u32::try_from(end).unwrap_or(u32::MAX).to_ne_bytes();
                (Some(shared), tail, u32::try_from(end).unwrap_or(u32::MAX))
            }
        }
    }

    fn join(&mut self, next: &Self) {
        let after = next.text();
        if self.shared.is_none() {
            let own = width(&self.tail, self.len);
            if let Some(into) = self.tail.get_mut(own..own + after.len()) {
                into.copy_from_slice(after.as_bytes());
                return;
            }
        }
        if let (Some(text), Some(other)) = (&self.shared, &next.shared)
            && Rc::ptr_eq(text, other)
            && self.end() + after.len() == next.end()
        {
            self.tail = next.tail;
            return;
        }
        let end = self.end();
        if let Some(text) = self.shared.as_mut().and_then(Rc::get_mut)
            && text.len() == end
        {
            text.push_str(after);
            self.tail = u32::try_from(text.len()).unwrap_or(u32::MAX).to_ne_bytes();
            return;
        }
        let mut joined = String::with_capacity(self.text().len() + after.len());
        joined.push_str(self.text());
        joined.push_str(after);
        self.own(joined);
    }
}

const fn pack(past: i32, state: State) -> u32 {
    u32::from_ne_bytes(past.wrapping_shl(3).to_ne_bytes()) | KEYED | state.bits()
}

fn inline(text: &str) -> Option<[u8; 4]> {
    let mut tail = [0; 4];
    tail.get_mut(..text.len())?.copy_from_slice(text.as_bytes());
    Some(tail)
}

/// docs/spec/runtime/limits/documents.yaml, Document
pub(super) fn fits(chars: usize) -> Result<(), StorageError> {
    if u32::try_from(chars).is_ok_and(|chars| chars < PAST) {
        Ok(())
    } else {
        Err(StorageError::chars())
    }
}

/// docs/spec/runtime/limits/documents.yaml, Document
const PAST: u32 = 1 << 28;

/// docs/spec/fields/kinds.yaml, Commands
const HANDLES: u32 = 1 << 29;

fn packs(past: i64) -> bool {
    past.unsigned_abs() < u64::from(PAST)
}

#[derive(Clone, Debug)]
struct Origin {
    run: Run,
    off: i64,
    cells: u64,
}

#[derive(Clone, Debug, Default)]
struct Origins {
    slots: Vec<Option<Origin>>,
    free: Vec<u32>,
}

/// docs/spec/sync/peers.yaml, Indexed
const OWNED: u32 = 1 << 31;

const fn slot(origin: u32) -> usize {
    (origin & !OWNED) as usize
}

impl Origins {
    fn get(&self, origin: u32) -> Option<&Origin> {
        self.slots.get(slot(origin))?.as_ref()
    }

    fn add(&mut self, run: Run, off: i64, cells: u64) -> Result<u32, StorageError> {
        let owned = if run.iter().any(|element| {
            element.tie().is_some()
                && element
                    .author()
                    .is_some_and(|author| author.who() == Who::OWN)
        }) {
            OWNED
        } else {
            0
        };
        let origin = Some(Origin { run, off, cells });
        if let Some(at) = self.free.pop()
            && let Some(slot) = self.slots.get_mut(at as usize)
        {
            *slot = origin;
            return Ok(at | owned);
        }
        let at = u32::try_from(self.slots.len())
            .ok()
            .filter(|at| at & OWNED == 0)
            .ok_or_else(StorageError::crowded)?;
        self.slots.push(origin);
        Ok(at | owned)
    }

    fn hold(&mut self, origin: u32, cells: u64) {
        if let Some(Some(held)) = self.slots.get_mut(slot(origin)) {
            held.cells += cells;
        }
    }

    fn release(&mut self, origin: u32, cells: u64) {
        let Some(at) = self.slots.get_mut(slot(origin)) else {
            return;
        };
        if let Some(held) = at {
            held.cells = held.cells.saturating_sub(cells);
            if held.cells == 0 {
                *at = None;
                self.free.push(origin & !OWNED);
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Count {
    pub items: u64,
    pub shown: u64,
    pub keyed: u64,
    /// docs/spec/sync/peers.yaml, Indexed
    pub owned: u64,
}

impl Total for Count {
    const ZERO: Self = Self {
        items: 0,
        shown: 0,
        keyed: 0,
        owned: 0,
    };

    fn add(&mut self, other: &Self) {
        self.items += other.items;
        self.shown += other.shown;
        self.keyed += other.keyed;
        self.owned += other.owned;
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
        let (shared, text, start) = self.split_text(at);
        let mut tail = Self {
            shared,
            first: self.first + at,
            len: self.len - at,
            hidden: self.hidden,
            origin: self.origin,
            word: self.word,
            tail: text,
            start,
        };
        if let Some((origin, past)) = self.origin() {
            tail.key_to(origin, past.saturating_add_unsigned(at));
        }
        self.len = at;
        tail
    }

    fn continues(&self, next: &Self) -> bool {
        // docs/spec/fields/log.yaml, Paged
        self.text().len() + next.text().len() <= BOUND.bytes
            && next.first == self.first + self.len
            && next.hidden == self.hidden
            && next.state() == self.state()
            && match (self.origin(), next.origin()) {
                (Some((origin, past)), Some((after, from))) => {
                    origin == after && i64::from(past) + i64::from(self.len) == i64::from(from)
                }
                (None, None) => true,
                _ => false,
            }
    }

    fn absorb(&mut self, next: &Self) {
        self.join(next);
        self.len += next.len;
    }

    fn sum(&self) -> Count {
        let items = u64::from(self.len);
        Count {
            items,
            shown: if self.hidden == 0 { items } else { 0 },
            keyed: if self.keyed() { items } else { 0 },
            owned: match self.origin() {
                Some((origin, _)) if origin & OWNED != 0 => items,
                _ => 0,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Keyed {
    pub handle: Handle,
    pub state: State,
    pub hidden: u32,
    pub rest: u32,
}

#[derive(Clone, Default)]
pub struct View {
    pub tree: Tree<Piece>,
    next: Handle,
    pub router: Router,
    pub compared: u64,
    /// docs/spec/fields/held.yaml, Moved
    rendered: Flag<bool>,
    origins: Origins,
    /// docs/spec/fields/held.yaml, Joined
    seams: std::collections::BTreeSet<Handle>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn lost(what: &str) -> StorageError {
    StorageError::Invariant(format!("the held view holds no {what}"))
}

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

    /// docs/spec/fields/held.yaml, Moved
    pub fn moved(&self) -> bool {
        !self.rendered.replace(true)
    }

    /// docs/spec/fields/held.yaml, Moved
    pub fn stale(&self) {
        self.rendered.set(false);
    }

    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        for piece in self.showing(false) {
            if piece.hidden == 0 {
                out.push_str(piece.text());
            }
        }
        out
    }

    #[must_use]
    pub const fn handles(&self) -> Handle {
        self.next
    }

    /// docs/spec/fields/kinds.yaml, Commands
    pub fn room(&self, chars: usize) -> Result<(), StorageError> {
        let end = u32::try_from(chars)
            .ok()
            .and_then(|chars| self.next.checked_add(chars));
        if end.is_some_and(|end| end <= HANDLES) {
            Ok(())
        } else {
            Err(StorageError::crowded())
        }
    }

    #[cfg(feature = "counters")]
    pub const fn crowd(&mut self, room: u32) {
        self.next = HANDLES.saturating_sub(room);
    }

    fn alloc(&mut self, len: u32) -> Result<Handle, StorageError> {
        self.room(len as usize)?;
        let first = self.next;
        self.next += len;
        Ok(first)
    }

    pub fn locate(&self, handle: Handle) -> Result<u64, StorageError> {
        let at = self.tree.find(handle).ok_or_else(|| lost("handle"))?;
        let (before, ()) = self.tree.prefix(at);
        Ok(before.items + u64::from(at.item))
    }

    /// docs/spec/fields/held.yaml, Minted
    pub fn gap(&self, handle: Handle) -> Result<(u64, u64, &Piece, u32), StorageError> {
        let at = self.tree.find(handle).ok_or_else(|| lost("handle"))?;
        let (before, ()) = self.tree.prefix(at);
        let piece = self.tree.span(at);
        let keyed = before.keyed + if piece.keyed() { u64::from(at.item) } else { 0 };
        Ok((before.items + u64::from(at.item), keyed, piece, at.item))
    }

    pub fn piece(&self, handle: Handle) -> Result<(&Piece, u32), StorageError> {
        let at = self.tree.find(handle).ok_or_else(|| lost("handle"))?;
        Ok((self.tree.span(at), at.item))
    }

    #[must_use]
    pub fn at(&self, items: u64) -> Option<Handle> {
        let found = self.tree.seek(&|sum| sum.items, items)?;
        Some(self.tree.span(found.at).first + found.at.item)
    }

    #[must_use]
    pub fn shown(&self, index: u64) -> Option<Handle> {
        let found = self.tree.seek(&|sum| sum.shown, index)?;
        Some(self.tree.span(found.at).first + found.at.item)
    }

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

    #[must_use]
    pub fn keyed_at(&self, index: u64) -> Option<(&Piece, u32, u64)> {
        self.keyed(index)
    }

    fn keyed(&self, index: u64) -> Option<(&Piece, u32, u64)> {
        let found = self.tree.seek(&|sum| sum.keyed, index)?;
        let piece = self.tree.span(found.at);
        Some((
            piece,
            found.at.item,
            found.before.items + u64::from(found.at.item),
        ))
    }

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
                .map_err(|error| self.unranked(key, &error))?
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
        #[cfg(feature = "counters")]
        LOOKED.fetch_add(compared, std::sync::atomic::Ordering::Relaxed);
        Ok((lo, equal))
    }

    /// docs/spec/storage/end.md, Corrupt
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unranked(&self, key: &Key<'_>, error: &sequence::Error) -> StorageError {
        match key.inc().map(|inc| self.router.rank(inc)) {
            Some(Ok(_)) => StorageError::corrupt("a held field's cell", error.to_string()),
            _ => StorageError::Invariant(error.to_string()),
        }
    }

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

    /// docs/spec/fields/held.yaml, Cells
    pub fn place(&mut self, seg: &Seg, state: State) -> Result<usize, StorageError> {
        self.place_into(seg, state, &mut Vec::new())
    }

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
                        || scalars(piece.text(), item as usize, n) != scalars(&rest.text, 0, n));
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
                        piece.set_text(scalars(chars, from, piece.len as usize));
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
            let first = self.alloc(len)?;
            cells.push((first, len));
            self.seams.extend([first, first + len - 1]);
            let (origin, past) = self.origin(items, items, &rest.run, rest.off, u64::from(len))?;
            self.stale();
            self.insert_text(
                items,
                first,
                rest.text.get(..byte(&rest.text, n)).unwrap_or_default(),
                &|handle, from, len, text| {
                    Piece::new_keyed(
                        handle,
                        len,
                        state,
                        origin,
                        past.saturating_add_unsigned(from),
                        text,
                    )
                },
            );
            done += n;
            placed += n;
        }
        Ok(placed)
    }

    /// docs/spec/fields/held.yaml, Gap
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

    pub fn place_local(&mut self, items: u64, text: &str) -> Result<Handle, StorageError> {
        let len = u32::try_from(text.chars().count()).map_err(|_| StorageError::crowded())?;
        let first = self.alloc(len)?;
        self.stale();
        self.insert_text(items, first, text, &|handle, _, len, text| {
            Piece::new_local(handle, len, text)
        });
        Ok(first)
    }

    // docs/spec/fields/log.yaml, Paged
    fn insert_text(
        &mut self,
        items: u64,
        first: Handle,
        text: &str,
        piece: &dyn Fn(Handle, u32, u32, &str) -> Piece,
    ) {
        let (mut rest, mut from) = (text, 0);
        loop {
            let mut cut = rest.len().min(BOUND.bytes);
            while !rest.is_char_boundary(cut) {
                cut -= 1;
            }
            let (head, tail) = rest.split_at(cut);
            let len = u32::try_from(head.chars().count()).unwrap_or(u32::MAX);
            let at = self.at_items(items + u64::from(from));
            self.tree.insert(at, piece(first + from, from, len, head));
            from += len;
            rest = tail;
            if rest.is_empty() {
                break;
            }
        }
    }

    fn origin(
        &mut self,
        items: u64,
        after: u64,
        run: &Run,
        off: i64,
        cells: u64,
    ) -> Result<(u32, i32), StorageError> {
        let shared = [items.checked_sub(1), Some(after)]
            .into_iter()
            .flatten()
            .find_map(|near| {
                let found = self.tree.seek(&|sum| sum.items, near)?;
                let (origin, _) = self.tree.span(found.at).origin()?;
                let held = self.origins.get(origin)?;
                let same = Rc::ptr_eq(&held.run, run) || held.run == *run;
                let past = off.checked_sub(held.off)?;
                let end = past.checked_add(i64::try_from(cells).ok()?)?;
                let past = i32::try_from(past).ok()?;
                (same && packs(i64::from(past)) && packs(end)).then_some((origin, past))
            });
        if let Some((origin, past)) = shared {
            self.origins.hold(origin, cells);
            return Ok((origin, past));
        }
        Ok((self.origins.add(Run::clone(run), off, cells)?, 0))
    }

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

    #[must_use]
    pub fn key(&self, piece: &Piece) -> Option<(&Run, i64)> {
        let (origin, past) = piece.origin()?;
        let held = self.origins.get(origin)?;
        Some((&held.run, held.off + i64::from(past)))
    }

    /// docs/spec/fields/held.yaml, Moved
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
                let before = (piece.hidden == 0).then(|| digest(piece.text()));
                change(piece);
                let after = (piece.hidden == 0).then(|| digest(piece.text()));
                shifted |= before != after;
            }),
        )?;
        if shifted {
            self.stale();
        }
        Ok(())
    }

    /// docs/spec/fields/held.yaml, Moved
    pub fn remove(&mut self, handle: Handle, len: usize) -> Result<(), StorageError> {
        if self.shows(handle, len) {
            self.stale();
        }
        if let Some(before) = self
            .locate(handle)?
            .checked_sub(1)
            .and_then(|items| self.at(items))
        {
            self.seams.insert(before);
        }
        self.release(handle, len);
        self.each(handle, len, &mut Write::Remove)
    }

    /// docs/spec/fields/held.yaml, Joined
    pub fn mend(&mut self) -> Result<(), StorageError> {
        for seam in std::mem::take(&mut self.seams) {
            let Some(found) = self.tree.find(seam) else {
                continue;
            };
            let (before, ()) = self.tree.prefix(found);
            let (mut lo, mut hi) = (
                before.items,
                before.items + u64::from(self.tree.span(found).len),
            );
            while let Some((start, _)) =
                lo.checked_sub(1)
                    .and_then(|last| self.unit(last))
                    .filter(|(start, piece)| {
                        self.unit(lo)
                            .is_some_and(|(_, next)| self.joins(piece, next) && *start < lo)
                    })
            {
                lo = start;
            }
            while let Some((_, next)) = self.unit(hi).filter(|(_, next)| {
                self.unit(hi - 1)
                    .is_some_and(|(_, piece)| self.joins(piece, next))
            }) {
                hi += u64::from(next.len);
            }
            self.join(lo, hi)?;
        }
        Ok(())
    }

    fn unit(&self, items: u64) -> Option<(u64, &Piece)> {
        let found = self.tree.seek(&|sum| sum.items, items)?;
        let (before, ()) = self.tree.prefix(found.at);
        Some((before.items, self.tree.span(found.at)))
    }

    fn joins(&self, piece: &Piece, next: &Piece) -> bool {
        piece.state() == State::Head
            && next.state() == State::Head
            && piece.hidden == next.hidden
            && piece.text().len() + next.text().len() <= BOUND.bytes
            && match (self.key(piece), self.key(next)) {
                (Some((run, off)), Some((after, from))) => {
                    (Rc::ptr_eq(run, after) || run == after) && off + i64::from(piece.len) == from
                }
                _ => false,
            }
    }

    /// docs/spec/fields/held.yaml, Joined; docs/spec/fields/held.yaml, Cells
    fn join(&mut self, lo: u64, hi: u64) -> Result<(), StorageError> {
        let mut pieces = Vec::new();
        let mut at = lo;
        while at < hi {
            let (_, piece) = self.unit(at).ok_or_else(|| lost("joined piece"))?;
            pieces.push((piece.first, piece.len));
            at += u64::from(piece.len);
        }
        if pieces.len() < 2 {
            return Ok(());
        }
        let cells = hi - lo;
        let len = u32::try_from(cells).map_err(|_| lost("length"))?;
        if self.room(len as usize).is_err() {
            return Ok(());
        }
        let (first_piece, _) = pieces
            .first()
            .copied()
            .ok_or_else(|| lost("joined piece"))?;
        let (piece, _) = self.piece(first_piece)?;
        let (state, hidden) = (piece.state(), piece.hidden);
        let (run, off) = self
            .key(piece)
            .map(|(run, off)| (Run::clone(run), off))
            .ok_or_else(|| lost("joined key"))?;
        let mut text = String::new();
        for (handle, len) in &pieces {
            text.push_str(&self.text(*handle, *len));
            self.release(*handle, *len as usize);
        }
        self.tree.write(lo, hi, &mut Write::Remove);
        let first = self.alloc(len)?;
        let (origin, past) = self.origin(lo, lo, &run, off, cells)?;
        self.insert_text(lo, first, &text, &|handle, from, len, text| {
            let mut piece = Piece::new_keyed(
                handle,
                len,
                state,
                origin,
                past.saturating_add_unsigned(from),
                text,
            );
            piece.hidden = hidden;
            piece
        });
        Ok(())
    }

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
            #[cfg(feature = "counters")]
            WROTE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            at += u32::try_from(n).map_err(|_| lost("length"))?;
        }
        Ok(())
    }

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
            out.push_str(piece.chars(found.item, n));
            at += n;
        }
        out
    }

    /// docs/spec/fields/held.yaml, Gap
    pub fn local_follows(&self, handle: Handle) -> Result<bool, StorageError> {
        let items = self.locate(handle)?;
        Ok(self
            .tree
            .seek(&|sum| sum.items, items + 1)
            .is_some_and(|found| !self.tree.span(found.at).keyed()))
    }

    pub fn pieces(&self) -> impl Iterator<Item = &Piece> {
        self.tree.spans()
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub fn owned(&self) -> impl Iterator<Item = &Piece> {
        self.tree.kept(&|sum| sum.owned > 0, false)
    }

    pub fn pieces_rev(&self) -> impl Iterator<Item = &Piece> {
        self.tree.spans_rev()
    }

    /// docs/spec/principles.yaml, Cost
    pub fn showing(&self, back: bool) -> impl Iterator<Item = &Piece> {
        self.tree.kept(&|sum| sum.shown > 0, back)
    }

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

    pub fn chunk(&mut self, inc: Inc) -> Result<Chunk, StorageError> {
        let mut segs: Vec<Seg> = Vec::new();
        for (handle, run, off, len) in self.of(inc)? {
            if self.piece(handle)?.0.state() != State::Head {
                continue;
            }
            let text = self.text(handle, len);
            match segs.last_mut() {
                Some(seg) if seg.run == run && seg.off + count(seg.len) == off => {
                    seg.text.push_str(&text);
                    seg.len += usize::try_from(len).map_err(|_| lost("length"))?;
                }
                _ => segs.push(Seg::new(Run::clone(&run), off, text)),
            }
        }
        Ok(Chunk::new(inc, Text::new(segs)))
    }

    pub fn rekey(
        &mut self,
        handle: Handle,
        len: usize,
        run: &Run,
        off: i64,
    ) -> Result<(), StorageError> {
        if !i64::try_from(len).is_ok_and(packs) {
            return Err(StorageError::chars());
        }
        self.release(handle, len);
        let cells = u64::try_from(len).map_err(|_| lost("length"))?;
        let items = self.locate(handle)?;
        if let Some(last) = u32::try_from(len)
            .ok()
            .and_then(|len| handle.checked_add(len.checked_sub(1)?))
        {
            self.seams.extend([handle, last]);
        }
        let (origin, past) = self.origin(items, items + cells, run, off, cells)?;
        self.each(
            handle,
            len,
            &mut Write::Change(&mut |piece: &mut Piece| {
                piece.key_to(origin, past.saturating_add_unsigned(piece.first - handle));
            }),
        )
    }

    pub fn unkey(&mut self, handle: Handle, len: usize) -> Result<(), StorageError> {
        self.release(handle, len);
        self.each(
            handle,
            len,
            &mut Write::Change(&mut |piece: &mut Piece| piece.unkey_to()),
        )
    }
}

fn digest(text: &str) -> u64 {
    let mut hasher = rustc_hash::FxHasher::default();
    hasher.write(text.as_bytes());
    hasher.finish()
}
