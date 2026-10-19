//! The visible text a text keeps beside its order: its scalars in chunks, in the run tree
//! (`crate::tree`), positions counted in scalars. Typing appends to the chunk it continues, and a
//! version shares every chunk it does not change, as the order tree does.

use std::sync::Arc;

use crate::shared::ARC;
use crate::tree::{At, Total, Tree, Unit, Write};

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
}

/// What a subtree of chunks holds: its scalars and the bytes they take.
#[derive(Clone, Copy, Debug)]
pub struct Extent {
    scalars: u64,
    bytes: u64,
}

impl Total for Extent {
    const ZERO: Self = Self {
        scalars: 0,
        bytes: 0,
    };

    fn add(&mut self, other: &Self) {
        self.scalars += other.scalars;
        self.bytes += other.bytes;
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
        let cut = self.byte(at);
        let tail = Self {
            text: Arc::new(self.text[cut..].to_owned()),
            len: self.len - at,
        };
        let head = Arc::make_mut(&mut self.text);
        head.truncate(cut);
        head.shrink_to_fit();
        self.len = at;
        tail
    }

    fn continues(&self, next: &Self) -> bool {
        self.text.len() + next.text.len() <= BYTES
    }

    fn absorb(&mut self, next: &Self) {
        Arc::make_mut(&mut self.text).push_str(&next.text);
        self.len += next.len;
    }

    fn sum(&self) -> Extent {
        Extent {
            scalars: u64::from(self.len),
            bytes: self.text.len() as u64,
        }
    }
}

impl Chunk {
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

    /// The heap one write to the rope copies while a clone still holds it: the chunk it changes
    /// besides the tree's path.
    #[must_use]
    pub fn fork(&self) -> usize {
        self.tree.fork() + ARC + size_of::<String>() + BYTES
    }

    /// The heap the rope holds beside its own size: its tree and its chunks' strings.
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

    /// Put `text` before scalar `at`: into the chunk that holds the place while it has room, as a
    /// chunk of its own otherwise. A text longer than a chunk goes in as chunks of at most
    /// `BYTES`, so a version that writes one copies a chunk, never the whole text.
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
            if self.tree.span(place).text.len() + text.len() <= BYTES {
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
        };
        let _: At = self.tree.insert(place, chunk);
    }

    /// Take scalars `from..to` out: from the one chunk that holds them, in place, when one does
    /// and keeps others.
    pub fn remove(&mut self, from: u64, to: u64) {
        if to <= from {
            return;
        }
        if let Some(found) = self.tree.seek(&|sum| sum.scalars, from) {
            let count = u32::try_from(to - from).unwrap_or(u32::MAX);
            let held = self.tree.span(found.at).len;
            if found.at.item + count <= held && count < held {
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

    /// Scalars `from..to`, appended to `out`.
    pub fn slice(&self, from: u64, to: u64, out: &mut String) {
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
        before.slice(from, before.len() - past, &mut out.0);
        self.slice(from, self.len() - past, &mut out.1);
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
            self.slice(from, to, &mut piece);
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
