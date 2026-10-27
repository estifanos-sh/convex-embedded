//! The visible text a text keeps beside its order: its scalars in chunks, in the run tree
//! (`crate::tree`), positions counted in scalars. Typing appends to the chunk it continues, and a
//! version shares every chunk it does not change, as the order tree does.
//!
//! A text opened at its top (`Text::paged`) holds its view's subtrees as holes (`view::Part`), each
//! a range of a subtree's scalars: an edit splits and trims holes without reading them. A
//! whole-text read (`read`) reads the pages under every hole; a slice steps into the holes it
//! covers and takes the text of only the leaves it reaches, the rest of a page staying a hole, a
//! page not read failing naming its row (`Miss::Page`), which the text's owner reads
//! and slices again.

use std::sync::Arc;

use crate::error::Error;
#[cfg(feature = "bench")]
use crate::shared::ARC;
use crate::tree::{At, Total, Tree, Unit, Write};

use super::store::Nodes;
use super::view;

/// Scalars a widening reads at a time.
const READ: u64 = 32;

/// Bytes a chunk grows to before a run of text starts another.
const BYTES: usize = 512;

/// A chunk of text and its scalars. Its text is shared, so a version that copies a leaf copies
/// its chunks' counts and writes only the chunk it changes.
#[derive(Clone, Debug)]
pub struct Chunk {
    #[expect(
        clippy::rc_buffer,
        reason = "typing grows the chunk it continues in place, while a leaf copied for another \
                  version shares the rest"
    )]
    text: Arc<String>,
    len: u32,
    /// The scalars of a view subtree it stands for while not read, its text then empty. A hole
    /// is never joined.
    hole: Option<Hole>,
}

/// Scalars `skip..skip + len` of a view subtree, `len` the chunk's.
#[derive(Clone, Debug)]
struct Hole {
    part: view::Part,
    skip: u64,
}

/// What a subtree of chunks holds: its scalars, the bytes they take (of the chunks read) and its
/// holes.
#[derive(Clone, Copy, Debug)]
pub struct Extent {
    scalars: u64,
    bytes: u64,
    holes: u64,
}

impl Total for Extent {
    const ZERO: Self = Self {
        scalars: 0,
        bytes: 0,
        holes: 0,
    };

    fn add(&mut self, other: &Self) {
        self.scalars += other.scalars;
        self.bytes += other.bytes;
        self.holes += other.holes;
    }

    fn items(&self) -> u64 {
        self.scalars
    }
}

impl Unit for Chunk {
    type Key = u32;
    type Sum = Extent;
    type Tag = ();
    type Layout = crate::shared::Shared;
    // A version that writes a chunk copies its leaf's chunks: few, so a fold over a shared
    // version copies little.
    const CAP: usize = 16;
    const TAGGED: bool = false;
    const INDEXED: bool = false;

    fn key(&self) -> u32 {
        0
    }

    fn last(&self) -> u32 {
        0
    }

    fn len(&self) -> u32 {
        self.len
    }

    fn offset(&self, _key: &u32) -> Option<u32> {
        None
    }

    fn split(&mut self, at: u32) -> Self {
        if let Some(hole) = &self.hole {
            let tail = Self {
                text: Arc::default(),
                len: self.len - at,
                hole: Some(Hole {
                    part: hole.part.clone(),
                    skip: hole.skip + u64::from(at),
                }),
            };
            self.len = at;
            return tail;
        }
        let cut = self.byte(at);
        let tail = Self {
            text: Arc::new(self.text[cut..].to_owned()),
            len: self.len - at,
            hole: None,
        };
        let head = Arc::make_mut(&mut self.text);
        head.truncate(cut);
        head.shrink_to_fit();
        self.len = at;
        tail
    }

    fn continues(&self, next: &Self) -> bool {
        self.hole.is_none() && next.hole.is_none() && self.text.len() + next.text.len() <= BYTES
    }

    fn absorb(&mut self, next: &Self) {
        Arc::make_mut(&mut self.text).push_str(&next.text);
        self.len += next.len;
    }

    fn sum(&self) -> Extent {
        Extent {
            scalars: u64::from(self.len),
            bytes: self.text.len() as u64,
            holes: u64::from(self.hole.is_some()),
        }
    }
}

impl Chunk {
    /// A hole sharing this chunk's text, which a hole's is: empty, never an allocation of its
    /// own.
    fn hole(&self, part: view::Part, skip: u64, len: u64) -> Self {
        Self {
            text: Arc::clone(&self.text),
            len: u32::try_from(len).unwrap_or(u32::MAX),
            hole: Some(Hole { part, skip }),
        }
    }

    /// The byte offset of scalar `at`: the scalar itself in a chunk of one byte a scalar.
    fn byte(&self, at: u32) -> usize {
        if self.text.len() == self.len as usize {
            return (at as usize).min(self.text.len());
        }
        self.text
            .char_indices()
            .nth(at as usize)
            .map_or(self.text.len(), |(byte, _)| byte)
    }
}

/// A piece of a hole read, decoded before the hole leaves: `len` scalars of a leaf, or a part's
/// scalars `skip..skip + len`, or the read hole's own scalars `skip..skip + len` that hold only
/// leaves the read does not reach.
enum Fill<'a> {
    Text(&'a str, u64),
    Hole(&'a view::Part, u64, u64),
    Rest(u64, u64),
}

#[derive(Clone, Default)]
pub struct Rope {
    tree: Tree<Chunk>,
}

impl std::fmt::Debug for Rope {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Rope").field("len", &self.len()).finish()
    }
}

impl Rope {
    #[must_use]
    pub fn len(&self) -> u64 {
        self.tree.total().scalars
    }

    /// The bytes the scalars take, in UTF-8.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.tree.total().bytes
    }

    /// The heap the rope holds beside its own size: its tree and its chunks' strings.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        self.tree.heap()
            + self.tree.units() * (ARC + size_of::<String>())
            + usize::try_from(self.bytes()).unwrap_or(usize::MAX)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// A rope standing for `part`'s text, `len` scalars, read where an edit or a slice steps.
    #[must_use]
    pub fn hollow(part: view::Part, len: u64) -> Self {
        let mut rope = Self::default();
        if len > 0 {
            let start = rope.tree.start();
            let chunk = Chunk {
                text: Arc::default(),
                len: u32::try_from(len).unwrap_or(u32::MAX),
                hole: Some(Hole { part, skip: 0 }),
            };
            let _: At = rope.tree.insert(start, chunk);
        }
        rope
    }

    /// Whether every chunk is read: none stands for a part not read.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.tree.total().holes == 0
    }

    /// Read every hole: a whole-text read.
    pub fn read(&mut self, nodes: &dyn Nodes) -> Result<(), Error> {
        while let Some(found) = self.tree.seek(&|sum| sum.holes, 0) {
            let start = found.before.scalars;
            self.expand(Some(nodes), found.at, start, (0, u64::MAX))?;
        }
        Ok(())
    }

    /// The hole at `at`, starting at scalar `start`, read into its pieces in its place: the
    /// leaves under it holding a scalar of `want` as chunks of their text, each run of the others
    /// a hole of the same part, its pages as holes of their own. Its page is read from `nodes`
    /// when given, and fails naming its row otherwise.
    fn expand(
        &mut self,
        nodes: Option<&dyn Nodes>,
        at: At,
        start: u64,
        (first, last): (u64, u64),
    ) -> Result<(), Error> {
        let chunk = self.tree.span(at).clone();
        let (Some(hole), len) = (chunk.hole.clone(), u64::from(chunk.len)) else {
            return Ok(());
        };
        let pieces = hole.part.open(nodes)?;
        let (from, to) = (hole.skip, hole.skip + len);
        let mut fills = Vec::new();
        let mut seen = 0;
        for piece in &pieces {
            let weight = match piece {
                view::Piece::Leaf(leaf) => leaf.weight,
                view::Piece::Part(_, weight) => *weight,
            };
            let (low, high) = (seen.max(from), (seen + weight).min(to));
            let place = start + low.saturating_sub(from);
            if low < high {
                let wanted = place < last && place + (high - low) > first;
                if let (view::Piece::Leaf(_), false) = (piece, wanted) {
                    match fills.last_mut() {
                        Some(Fill::Rest(skip, len)) if *skip + *len == low => *len += high - low,
                        _ => fills.push(Fill::Rest(low, high - low)),
                    }
                } else {
                    fills.push(match piece {
                        view::Piece::Leaf(leaf) => {
                            let text = super::text::scalars(leaf)?;
                            let byte = |text: &str, at: u64| {
                                let at = usize::try_from(at).unwrap_or(usize::MAX);
                                text.char_indices()
                                    .nth(at)
                                    .map_or(text.len(), |(byte, _)| byte)
                            };
                            let begin = byte(text, low - seen);
                            let end = begin + byte(&text[begin..], high - low);
                            Fill::Text(&text[begin..end], high - low)
                        }
                        view::Piece::Part(part, _) => Fill::Hole(part, low - seen, high - low),
                    });
                }
            }
            seen += weight;
            if seen >= to {
                break;
            }
        }
        // Every leaf is decoded before the hole leaves, so a leaf that fails to decode leaves
        // the rope as it was, never short of the hole's scalars.
        self.tree.write(start, start + len, &mut Write::Remove);
        let mut place = start;
        for fill in fills {
            match fill {
                Fill::Text(text, len) => {
                    self.insert(place, text);
                    place += len;
                }
                Fill::Hole(part, skip, len) => {
                    let at = self.before(place);
                    let _: At = self.tree.insert(at, chunk.hole(part.clone(), skip, len));
                    place += len;
                }
                Fill::Rest(skip, len) => {
                    let at = self.before(place);
                    let _: At = self
                        .tree
                        .insert(at, chunk.hole(hole.part.clone(), skip, len));
                    place += len;
                }
            }
        }
        Ok(())
    }

    /// Read every hole holding a scalar of `from..to`.
    fn read_range(&mut self, from: u64, to: u64) -> Result<(), Error> {
        let mut at = from;
        while at < to {
            let Some(found) = self.tree.seek(&|sum| sum.scalars, at) else {
                break;
            };
            let start = found.before.scalars;
            if self.tree.span(found.at).hole.is_some() {
                self.expand(None, found.at, start, (from, to))?;
            } else {
                at = start + u64::from(self.tree.span(found.at).len);
            }
        }
        Ok(())
    }

    /// The place before scalar `at`, which falls between chunks.
    fn before(&self, at: u64) -> At {
        let found = at
            .checked_sub(1)
            .and_then(|last| self.tree.seek(&|sum| sum.scalars, last));
        match found {
            Some(found) if found.at.item + 1 < self.tree.span(found.at).len => At {
                item: found.at.item + 1,
                ..found.at
            },
            Some(found) => self.tree.past(found.at),
            None => self.tree.start(),
        }
    }

    /// Put `text` before scalar `at`: into the chunk that holds the place while it has room, as a
    /// chunk of its own otherwise. A text longer than a chunk goes in as chunks of at most
    /// `BYTES`, so a version that writes one copies a chunk, never the whole text. A hole the
    /// place falls inside is split, never read.
    pub fn insert(&mut self, at: u64, text: &str) {
        if text.is_empty() {
            return;
        }
        if text.len() > BYTES {
            let mut at = at;
            let mut rest = text;
            while !rest.is_empty() {
                let mut cut = BYTES.min(rest.len());
                while !rest.is_char_boundary(cut) {
                    cut -= 1;
                }
                let (piece, after) = rest.split_at(cut);
                self.insert(at, piece);
                at += piece.chars().count() as u64;
                rest = after;
            }
            return;
        }
        let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        // The chunk holding the item before the place, and the place within it.
        let held = match at.checked_sub(1) {
            Some(before) => match self.tree.seek(&|sum| sum.scalars, before) {
                Some(found) => Some(At {
                    item: found.at.item + 1,
                    ..found.at
                }),
                None => return,
            },
            None => None,
        };
        if let Some(place) = held {
            let chunk = self.tree.span(place);
            if chunk.hole.is_none() && chunk.text.len() + text.len() <= BYTES {
                self.tree.widen(
                    place,
                    &mut |chunk| {
                        let cut = chunk.byte(place.item);
                        Arc::make_mut(&mut chunk.text).insert_str(cut, text);
                        chunk.len += len;
                    },
                    Extent {
                        scalars: u64::from(len),
                        bytes: text.len() as u64,
                        holes: 0,
                    },
                );
                return;
            }
        }
        let place = held.map_or_else(
            || self.tree.start(),
            |place| {
                if place.item < self.tree.span(place).len {
                    place
                } else {
                    self.tree.past(place)
                }
            },
        );
        let chunk = Chunk {
            text: Arc::new(text.to_owned()),
            len,
            hole: None,
        };
        let _: At = self.tree.insert(place, chunk);
    }

    /// Take scalars `from..to` out: from the one chunk that holds them, in place, when one does
    /// and keeps others. A hole it covers or cuts is taken or trimmed, never read.
    pub fn remove(&mut self, from: u64, to: u64) {
        if to <= from {
            return;
        }
        if let Some(found) = self.tree.seek(&|sum| sum.scalars, from) {
            let count = u32::try_from(to - from).unwrap_or(u32::MAX);
            let chunk = self.tree.span(found.at);
            let held = chunk.len;
            if chunk.hole.is_none() && found.at.item + count <= held && count < held {
                let item = found.at.item;
                self.tree.reshape(found.at, &mut |chunk| {
                    let (start, end) = (chunk.byte(item), chunk.byte(item + count));
                    Arc::make_mut(&mut chunk.text).replace_range(start..end, "");
                    chunk.len -= count;
                });
                return;
            }
        }
        self.tree.write(from, to, &mut Write::Remove);
    }

    /// Scalars `from..to`, appended to `out`: the holes they stand in read first.
    pub fn slice(&mut self, from: u64, to: u64, out: &mut String) -> Result<(), Error> {
        self.read_range(from, to)?;
        self.read_slice(from, to, out);
        Ok(())
    }

    /// Scalars `from..to` of a rope read there, appended to `out`.
    fn read_slice(&self, from: u64, to: u64, out: &mut String) {
        self.tree.each(
            &|sum| sum.scalars,
            (from, to),
            &mut |chunk, (), offset, count| {
                let (start, end) = (chunk.byte(offset), chunk.byte(offset + count));
                out.push_str(&chunk.text[start..end]);
            },
        );
    }

    /// The text's chunks in order: the whole text without copying it.
    pub fn chunks(&self) -> impl Iterator<Item = &str> + Clone {
        self.tree.spans().map(|chunk| chunk.text.as_str())
    }

    /// The text's chunks from the last: the whole text backwards without copying it.
    pub fn chunks_rev(&self) -> impl Iterator<Item = &str> + Clone {
        self.tree.spans_rev().map(|chunk| chunk.text.as_str())
    }

    /// The whole text.
    #[must_use]
    pub fn text(&self) -> String {
        let mut out = String::new();
        for chunk in self.tree.spans() {
            out.push_str(&chunk.text);
        }
        out
    }

    /// The window that tells `before` from this rope, as each renders it, widened on either side
    /// over the scalars `wide` holds: none when they render alike. The scalars both share from
    /// either end are found by walking both a subtree at a time, so a subtree a version shares
    /// with the other is passed whole, and the walk reads what differs and the paths to it.
    #[must_use]
    pub fn window(&self, before: &Self, wide: &dyn Fn(char) -> bool) -> Option<(String, String)> {
        let most = self.len().min(before.len());
        let prefix = Walk::shared(self, before, false, most);
        if prefix == self.len() && prefix == before.len() {
            return None;
        }
        let suffix = Walk::shared(self, before, true, most - prefix);
        let from = prefix - self.reach(prefix, true, wide);
        let past = suffix - suffix.min(self.reach(self.len() - suffix, false, wide));
        let mut out = (String::new(), String::new());
        before.read_slice(from, before.len() - past, &mut out.0);
        self.read_slice(from, self.len() - past, &mut out.1);
        Some(out)
    }

    /// How many scalars beside `at` (before it when `back`) `wide` holds, read a piece at a time.
    fn reach(&self, at: u64, back: bool, wide: &dyn Fn(char) -> bool) -> u64 {
        let mut count = 0;
        let mut piece = String::new();
        loop {
            let (from, to) = if back {
                ((at - count).saturating_sub(READ), at - count)
            } else {
                (at + count, (at + count + READ).min(self.len()))
            };
            if from == to {
                return count;
            }
            piece.clear();
            self.read_slice(from, to, &mut piece);
            let run = if back {
                piece
                    .chars()
                    .rev()
                    .take_while(|scalar| wide(*scalar))
                    .count()
            } else {
                piece.chars().take_while(|scalar| wide(*scalar)).count()
            } as u64;
            count += run;
            if run != to - from {
                return count;
            }
        }
    }
}

/// What a walk over a rope has yet to pass at its front: a subtree with its scalars, or a chunk
/// with how many of its scalars the walk has passed.
#[derive(Clone, Copy)]
enum Part<'a> {
    Node(u32, u64),
    Leaf(u32, u64),
    Chunk(&'a Chunk, u32),
}

impl Part<'_> {
    fn len(&self) -> u64 {
        match self {
            Self::Node(_, len) | Self::Leaf(_, len) => *len,
            Self::Chunk(chunk, passed) => u64::from(chunk.len - passed),
        }
    }
}

/// A walk over a rope's scalars from one end, a subtree at a time.
struct Walk<'a> {
    tree: &'a Tree<Chunk>,
    parts: Vec<Part<'a>>,
    back: bool,
}

impl<'a> Walk<'a> {
    fn new(rope: &'a Rope, back: bool) -> Self {
        Self {
            tree: &rope.tree,
            parts: vec![Part::Node(rope.tree.root(), rope.len())],
            back,
        }
    }

    /// The front part opened into its children, in the walk's order.
    fn open(&mut self) {
        let start = self.parts.len();
        match self.parts.pop() {
            Some(Part::Node(node, _)) => {
                let branch = self.tree.node(node);
                self.parts
                    .extend(branch.children.iter().zip(branch.sums).map(|(child, sum)| {
                        if branch.leaves {
                            Part::Leaf(*child, sum.scalars)
                        } else {
                            Part::Node(*child, sum.scalars)
                        }
                    }));
            }
            Some(Part::Leaf(leaf, _)) => {
                self.parts.extend(
                    self.tree
                        .leaf(leaf)
                        .iter()
                        .map(|chunk| Part::Chunk(chunk, 0)),
                );
            }
            Some(chunk) => {
                self.parts.push(chunk);
                return;
            }
            None => return,
        }
        if !self.back {
            self.parts[start - 1..].reverse();
        }
    }

    /// Whether two fronts are one part both versions share unchanged: a node or leaf both hold
    /// (a version that changes one copies it), or one chunk at the same place.
    fn same(&self, other: &Self, mine: Part<'_>, theirs: Part<'_>) -> bool {
        match (mine, theirs) {
            (Part::Node(left, _), Part::Node(right, _)) => std::ptr::eq(
                self.tree.node(left).children,
                other.tree.node(right).children,
            ),
            (Part::Leaf(left, _), Part::Leaf(right, _)) => {
                std::ptr::eq(self.tree.leaf(left), other.tree.leaf(right))
            }
            (Part::Chunk(left, at), Part::Chunk(right, from)) => {
                at == from && Arc::ptr_eq(&left.text, &right.text) && left.len == right.len
            }
            _ => false,
        }
    }

    /// Passes `count` scalars of the front chunk.
    fn pass(&mut self, count: u32) {
        if let Some(Part::Chunk(chunk, passed)) = self.parts.last_mut() {
            *passed += count;
            if *passed >= chunk.len {
                self.parts.pop();
            }
        }
    }

    /// How many scalars `mine` and `theirs` share from their start, or from their end when
    /// `back`, at most `most`.
    fn shared(mine: &Rope, theirs: &Rope, back: bool, most: u64) -> u64 {
        let (mut left, mut right) = (Walk::new(mine, back), Walk::new(theirs, back));
        let mut same = 0;
        while same < most {
            let (Some(this), Some(that)) =
                (left.parts.last().copied(), right.parts.last().copied())
            else {
                break;
            };
            if this.len() == 0 {
                left.parts.pop();
                continue;
            }
            if that.len() == 0 {
                right.parts.pop();
                continue;
            }
            if left.same(&right, this, that) && same + this.len() <= most {
                same += this.len();
                left.parts.pop();
                right.parts.pop();
                continue;
            }
            match (this, that) {
                (Part::Chunk(ours, at), Part::Chunk(other, from)) => {
                    let limit = this.len().min(that.len()).min(most - same);
                    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
                    let equal = |(left, right): &(char, char)| left == right;
                    let run = if back {
                        ours.text
                            .chars()
                            .rev()
                            .skip(at as usize)
                            .zip(other.text.chars().rev().skip(from as usize))
                            .take(limit)
                            .take_while(equal)
                            .count()
                    } else {
                        ours.text[ours.byte(at)..]
                            .chars()
                            .zip(other.text[other.byte(from)..].chars())
                            .take(limit)
                            .take_while(equal)
                            .count()
                    };
                    same += run as u64;
                    if run < limit {
                        break;
                    }
                    let run = u32::try_from(run).unwrap_or(u32::MAX);
                    left.pass(run);
                    right.pass(run);
                }
                (Part::Chunk(..), _) => right.open(),
                (_, Part::Chunk(..)) => left.open(),
                _ if this.len() >= that.len() => left.open(),
                _ => right.open(),
            }
        }
        same
    }
}
