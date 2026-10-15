//! A text (architecture v2 §4.1): an order tree of its scalars' placements and a view tree of its
//! visible scalars, leaves `0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8)` of 1–256 id-consecutive
//! scalars cut at every clock that is a multiple of 256 (protocol §2.5, unchanged).
//!
//! - A record's insert names its origins and its first id; its delete is a framed range.
//! - The sequencer places an insert by `FugueMax` on its writer's branch and writes it right after
//!   its visible left, with an override when its author's branch holds it after a tombstone the
//!   shared order puts after it; a delete becomes one op per head interval.
//! - Every other replica applies an insert right after its left, as the left's newest child, and
//!   a delete interval as one lazy tag and one view splice.
//! - A record's `B` folds its writer's in-flight records by the same placement, and a record
//!   resolves on it, applying each edit as it goes.

use std::rc::Rc;

use crate::digest::{Digest, Grammar, TEXT};
use crate::error::Error;
use crate::id::{Id, Writer, ID};
use crate::op::Change;

use super::codec;
use super::frame::{Frame, Override};
use super::integrate::Integrate;
use super::mint::Mint;
use super::order::Order;
use super::resolve::{Interval, Range, Resolve};
use super::run::Run;
use super::store::{Memory, Nodes};
use super::summary::Lazy;
use super::tag::{Tag, Under};
use super::view::{Hashes, Leaf, View};

/// A scalar run a leaf holds at most, and the clocks leaves are cut at.
const LEAF: u64 = 256;

/// A text edit as a record carries it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextEdit {
    Insert {
        left: Option<Id>,
        right: Option<Id>,
        first: Id,
        text: String,
    },
    Delete(Range),
}

/// A text op as a canonical entry carries it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextOp {
    Insert {
        left: Option<Id>,
        first: Id,
        text: String,
    },
    Delete(Interval),
}

/// A canonical op and where it applied: the visible scalars before it and the scalars it
/// inserted or took out.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Placed {
    pub op: TextOp,
    pub rank: u64,
    pub len: u64,
}

/// How an edit is placed: on whose branch, against what base, at what seq, whether the edit is
/// that writer's own (so it leaves overrides and FIX 4 marks), and whether its placement raises
/// the `named` watermark (only where collection reads it).
#[derive(Clone, Copy, Debug)]
pub struct Placing {
    pub writer: Writer,
    pub base: u64,
    pub seq: u64,
    pub own: bool,
    pub names: bool,
}

/// A FIX 4 mark as the container's index holds it, for expiry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mark {
    pub writer: Writer,
    pub seq: u64,
    pub first: Id,
    pub last: Id,
}

#[derive(Clone, Debug, Default)]
pub struct Text {
    pub order: Order,
    pub view: View,
    pub overrides: Vec<Override>,
    pub marks: Vec<Mark>,
}

/// Id-consecutive scalars, borrowed from the leaf or the edit that holds them.
#[derive(Clone, Copy)]
struct Piece<'a> {
    first: Id,
    text: &'a str,
}

impl<'a> Piece<'a> {
    fn len(&self) -> u64 {
        self.text.chars().count() as u64
    }

    fn decode(leaf: &'a Leaf) -> Result<Self, Error> {
        let bytes = &leaf.bytes;
        let first = bytes
            .get(1..=ID)
            .and_then(Id::decode)
            .ok_or_else(|| Error::mismatch("a text leaf with no first id"))?;
        let text = bytes
            .get(ID + 7..)
            .and_then(|utf8| std::str::from_utf8(utf8).ok())
            .ok_or_else(|| Error::mismatch("a text leaf that is not UTF-8"))?;
        Ok(Self { first, text })
    }

    fn leaf(first: Id, text: &str, len: u64) -> Leaf {
        let mut bytes = Grammar(Vec::with_capacity(ID + 7 + text.len()));
        bytes
            .byte(TEXT)
            .id(&first)
            .u16(u16::try_from(len).unwrap_or(u16::MAX))
            .lp(text.as_bytes());
        Leaf {
            key: Rc::from(&first.bytes()[..]),
            weight: len,
            bytes: Rc::from(bytes.0),
        }
    }

    /// The pieces joined where id-consecutive and cut into leaves at clocks that are
    /// multiples of 256.
    fn leaves(pieces: &[Self]) -> Vec<Leaf> {
        let mut out = Vec::new();
        let mut open: Option<(Id, u64)> = None;
        let mut text = String::new();
        for piece in pieces {
            let (mut first, mut rest) = (piece.first, piece.text);
            while !rest.is_empty() {
                let joins = open.is_some_and(|(start, len)| {
                    first.clock % LEAF != 0
                        && start
                            .add(u32::try_from(len).unwrap_or(u32::MAX) - 1)
                            .precedes(&first)
                });
                if !joins {
                    if let Some((start, len)) = open.take() {
                        out.push(Self::leaf(start, &text, len));
                        text.clear();
                    }
                    open = Some((first, 0));
                }
                let room = LEAF - first.clock % LEAF;
                let (cut, taken) = rest
                    .char_indices()
                    .nth(usize::try_from(room).unwrap_or(usize::MAX))
                    .map_or((rest.len(), rest.chars().count() as u64), |(byte, _)| {
                        (byte, room)
                    });
                text.push_str(&rest[..cut]);
                if let Some((_, len)) = open.as_mut() {
                    *len += taken;
                }
                first = first.add(u32::try_from(taken).unwrap_or(u32::MAX));
                rest = &rest[cut..];
            }
        }
        if let Some((start, len)) = open {
            out.push(Self::leaf(start, &text, len));
        }
        out
    }
}

/// The byte offset of scalar `at` in `text`.
fn byte(text: &str, at: u64) -> usize {
    usize::try_from(at)
        .ok()
        .and_then(|at| text.char_indices().nth(at))
        .map_or(text.len(), |(byte, _)| byte)
}

/// `pieces` with `remove` scalars at `at` taken out and `insert` put there.
fn edit<'a>(
    pieces: &[Piece<'a>],
    at: u64,
    remove: u64,
    insert: Option<(Id, &'a str)>,
) -> Vec<Piece<'a>> {
    let end = at + remove;
    let mut out = Vec::with_capacity(pieces.len() + 2);
    let mut seen = 0u64;
    let mut insert = insert.map(|(first, text)| Piece { first, text });
    for piece in pieces {
        let len = piece.len();
        let low = at.clamp(seen, seen + len) - seen;
        let high = end.clamp(seen, seen + len) - seen;
        let (cut, resume) = (byte(piece.text, low), byte(piece.text, high));
        if low > 0 {
            out.push(Piece {
                first: piece.first,
                text: &piece.text[..cut],
            });
        }
        if at < seen + len {
            out.extend(insert.take());
        }
        if high < len {
            out.push(Piece {
                first: piece.first.add(u32::try_from(high).unwrap_or(u32::MAX)),
                text: &piece.text[resume..],
            });
        }
        seen += len;
    }
    out.extend(insert);
    out
}

impl Text {
    #[must_use]
    pub fn new(container: u32) -> Self {
        Self {
            order: Order::new(container),
            view: View::new(container),
            overrides: Vec::new(),
            marks: Vec::new(),
        }
    }

    /// The text it renders: a whole-value read of the view.
    pub fn render(&self, nodes: &dyn Nodes) -> Result<String, Error> {
        let mut out = String::new();
        for leaf in self.view.all(nodes)? {
            out.push_str(Piece::decode(&leaf)?.text);
        }
        Ok(out)
    }

    /// The text's view root, `H(root, 0x01 ‖ tree(L))`.
    pub fn root(&mut self, nodes: &mut dyn Nodes, hashes: &mut Hashes) -> Result<[u8; 32], Error> {
        let tree = self.view.digest(nodes, hashes)?;
        let mut parts = Grammar::default();
        parts.byte(TEXT).raw(&tree);
        Ok(Digest::root(&parts.0))
    }

    /// Splice the view at visible scalar `at`: `remove` scalars out, then `insert` in.
    fn splice(
        &mut self,
        nodes: &mut dyn Nodes,
        at: u64,
        remove: u64,
        insert: Option<(Id, &str)>,
    ) -> Result<(), Error> {
        let total = self.view.weight();
        let count = self.view.leaves();
        let (low, high) = if count == 0 {
            (0, 0)
        } else {
            let low = if at > 0 {
                self.view
                    .locate(nodes, at - 1)?
                    .map_or(0, |(index, _, _)| index)
            } else {
                0
            };
            let high = if at + remove < total {
                self.view
                    .locate(nodes, at + remove)?
                    .map_or(count - 1, |(index, _, _)| index)
            } else {
                count - 1
            };
            (low, high)
        };
        let (from, to) = if count == 0 {
            (0, 0)
        } else {
            (low.saturating_sub(1), (high + 2).min(count))
        };
        // The leaves strictly between the one before the edit and the one at its end hold only
        // scalars it removes: they leave whole, read for their weight alone.
        let skips = high > low + 1;
        let (before, mut held) = self
            .view
            .span(nodes, from, if skips { low + 1 } else { to })?;
        let (left, mut skipped) = (held.len(), 0);
        if skips {
            let (after, right) = self.view.span(nodes, high, to)?;
            let kept: u64 = held.iter().map(|leaf| leaf.weight).sum();
            skipped = after - before - kept;
            held.extend(right);
        }
        let mut pieces = Vec::with_capacity(held.len());
        for leaf in &held {
            pieces.push(Piece::decode(leaf)?);
        }
        let mut leaves = Piece::leaves(&edit(&pieces, at - before, remove - skipped, insert));
        // Leaves the edit left as they were keep their place: only the changed ones are replaced.
        let same = |held: &Leaf, made: &Leaf| held.key == made.key && held.bytes == made.bytes;
        let right = held.len() - left;
        let before_edit = held
            .iter()
            .zip(&leaves)
            .take(if skips { left } else { held.len() })
            .take_while(|(held, made)| same(held, made))
            .count();
        let after_edit = held[before_edit..]
            .iter()
            .rev()
            .zip(leaves[before_edit..].iter().rev())
            .take(if skips { right } else { held.len() })
            .take_while(|(held, made)| same(held, made))
            .count();
        leaves.truncate(leaves.len() - after_edit);
        leaves.drain(..before_edit);
        let (from, to) = (from + before_edit as u64, to - after_edit as u64);
        self.view.replace(nodes, from, to, leaves)
    }

    /// Apply another writer's canonical op: an insert right after its left, a delete interval.
    /// `owner` is the writer a Head entry was written for, whose own its items are.
    pub fn apply(
        &mut self,
        nodes: &mut dyn Nodes,
        op: &TextOp,
        tag: Tag,
        owner: Option<Writer>,
    ) -> Result<(), Error> {
        match op {
            TextOp::Insert { left, first, text } => {
                let (at, depth, rank) = match left {
                    Some(id) => {
                        let spot = self.order.locate(nodes, id)?.ok_or_else(|| {
                            Error::mismatch("an insert after an id the text does not hold")
                        })?;
                        if !spot.run.visible() {
                            return Err(Error::mismatch(
                                "an insert after a scalar that does not render",
                            ));
                        }
                        (spot.total + 1, spot.depth() + 1, spot.visible + 1)
                    }
                    None => (0, 0, 0),
                };
                let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                let mut run = Run::new(*first, len, *left, depth, tag);
                if let Some(owner) = owner.filter(|owner| *owner != first.writer) {
                    run.extra().owner = Some(owner);
                }
                self.order.insert(nodes, at, vec![run])?;
                self.splice(nodes, rank, 0, Some((*first, text)))
            }
            TextOp::Delete(interval) => self.delete(nodes, interval, tag).map(|_| ()),
        }
    }

    fn delete(
        &mut self,
        nodes: &mut dyn Nodes,
        interval: &Interval,
        tag: Tag,
    ) -> Result<(u64, u64), Error> {
        let low = self
            .order
            .locate(nodes, &interval.first)?
            .ok_or_else(|| Error::mismatch("a delete of an id the text does not hold"))?;
        let high = self
            .order
            .locate(nodes, &interval.last)?
            .ok_or_else(|| Error::mismatch("a delete of an id the text does not hold"))?;
        let from = low.visible;
        let to = self.order.visible_before(nodes, high.total + 1)?;
        if !low.run.visible() || !high.run.visible() || to <= from {
            return Err(Error::mismatch(
                "a delete interval whose ends do not render",
            ));
        }
        self.order.tag(
            nodes,
            low.total,
            high.total + 1,
            Lazy {
                delete: Some(tag),
                ..Lazy::default()
            },
        )?;
        self.splice(nodes, from, to - from, None)?;
        Ok((from, to - from))
    }

    /// Place a record's edit on `placing.writer`'s branch at the head (or on a `B` it folds into):
    /// the canonical ops it becomes, numbered on from `op`.
    pub fn place(
        &mut self,
        nodes: &mut dyn Nodes,
        edit: &TextEdit,
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        match edit {
            TextEdit::Insert {
                left,
                right,
                first,
                text,
            } => self.insert(nodes, (*left, *right), *first, text, placing, op),
            TextEdit::Delete(range) => self.select(nodes, range, placing, op),
        }
    }

    fn insert(
        &mut self,
        nodes: &mut dyn Nodes,
        (left, right): (Option<Id>, Option<Id>),
        first: Id,
        text: &str,
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        let frame = Frame::new(&self.order, nodes, placing.writer, &self.overrides)?;
        let placement = Integrate {
            order: &self.order,
            nodes,
            frame: &frame,
            base: placing.base,
        }
        .place(left, right)?;
        let tag = Tag::new(placing.seq, *op);
        *op += 1;
        let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        let mut run = Run::new(first, len, placement.canon, placement.depth, tag);
        if placing.own && first.writer != placing.writer {
            run.extra().owner = Some(placing.writer);
        }
        if placing.own && placement.pred != placement.canon {
            let under = placement.pred.map_or(Under::Start, Under::After);
            run.extra().under = Some(under);
            self.overrides.push(Override {
                writer: placing.writer,
                first,
                under,
                placed: tag,
            });
        }
        let under = run.under();
        self.order.insert(nodes, placement.at, vec![run])?;
        self.splice(nodes, placement.rank, 0, Some((first, text)))?;
        if placing.names {
            self.name(
                nodes,
                placement.at,
                u64::from(len),
                placement.rank,
                &[left, right],
                under,
                placing.seq,
            )?;
        }
        Ok(vec![Placed {
            op: TextOp::Insert {
                left: placement.canon,
                first,
                text: text.to_owned(),
            },
            rank: placement.rank,
            len: u64::from(len),
        }])
    }

    /// A delete's range, expanded into the intervals it takes out here.
    fn select(
        &mut self,
        nodes: &mut dyn Nodes,
        range: &Range,
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        let frame = Frame::new(&self.order, nodes, placing.writer, &self.overrides)?;
        let resolve = Resolve {
            order: &self.order,
            nodes,
            writer: placing.writer,
            base: placing.base,
        };
        let passed = if placing.own {
            resolve.passed(&frame, &range.first, &range.last)?
        } else {
            Vec::new()
        };
        let intervals = resolve.intervals(&frame, &range.first, &range.last)?;
        if !passed.is_empty() {
            let writer = placing.writer;
            let seq = placing.seq;
            for (from, to) in &passed {
                self.order.update(nodes, *from, *to, &mut |run| {
                    run.extra().authored.push((writer, seq));
                })?;
            }
            self.marks.push(Mark {
                writer,
                seq,
                first: range.first,
                last: range.last,
            });
        }
        let mut out = Vec::with_capacity(intervals.len());
        for interval in intervals {
            let tag = Tag::new(placing.seq, *op);
            *op += 1;
            let (rank, len) = self.delete(nodes, &interval, tag)?;
            out.push(Placed {
                op: TextOp::Delete(interval),
                rank,
                len,
            });
        }
        Ok(out)
    }

    /// Raise `named` to `seq` (§8.3) on what the placement at `at` can be read through: its
    /// resolved origins, the tombstones between it and the next visible item, and its override's
    /// target. Each is one lazy raise.
    #[expect(clippy::too_many_arguments, reason = "the placement's parts")]
    fn name(
        &mut self,
        nodes: &mut dyn Nodes,
        at: u64,
        len: u64,
        rank: u64,
        origins: &[Option<Id>],
        under: Option<Under>,
        seq: u64,
    ) -> Result<(), Error> {
        let raise = Lazy {
            named: seq,
            ..Lazy::default()
        };
        let gap = at + len;
        let next = self
            .order
            .seek_visible(nodes, rank + len)?
            .map_or_else(|| self.order.total(), |spot| spot.total);
        if next > gap {
            self.order.tag(nodes, gap, next, raise)?;
        }
        let target = match under {
            Some(Under::After(id)) => Some(id),
            _ => None,
        };
        for id in origins.iter().flatten().chain(target.iter()) {
            if let Some(spot) = self.order.locate(nodes, id)? {
                self.order.tag(nodes, spot.total, spot.total + 1, raise)?;
            }
        }
        Ok(())
    }

    /// Resolve a record's positional changes on this `B` (its writer's branch at `base`, its
    /// in-flight records folded), applying each as it goes: the record's edits.
    pub fn resolve(
        &mut self,
        nodes: &mut dyn Nodes,
        changes: &[Change],
        placing: &Placing,
        mint: &mut Mint,
    ) -> Result<Vec<TextEdit>, Error> {
        let mut out = Vec::with_capacity(changes.len());
        let mut op = 0u32;
        for (frame, change) in changes.iter().enumerate() {
            let edit = match change {
                Change::Insert { rank, text } => {
                    if text.is_empty() {
                        continue;
                    }
                    let branch = Frame::new(&self.order, nodes, placing.writer, &self.overrides)?;
                    let (left, right) = Resolve {
                        order: &self.order,
                        nodes,
                        writer: placing.writer,
                        base: placing.base,
                    }
                    .gap(&branch, u64::from(*rank))?;
                    let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                    TextEdit::Insert {
                        left,
                        right,
                        first: mint.take(len),
                        text: text.clone(),
                    }
                }
                Change::Delete { rank, len } => {
                    if *len == 0 {
                        continue;
                    }
                    let (first, last) = Resolve {
                        order: &self.order,
                        nodes,
                        writer: placing.writer,
                        base: placing.base,
                    }
                    .range(u64::from(*rank), u64::from(*len))?;
                    TextEdit::Delete(Range {
                        first,
                        last,
                        frame: u32::try_from(frame).unwrap_or(u32::MAX),
                    })
                }
                _ => return Err(Error::invalid("a change a text does not take")),
            };
            self.place(nodes, &edit, placing, &mut op)?;
            out.push(edit);
        }
        Ok(out)
    }

    /// This version whole, in a store of its own: what a push reads as `B`'s start.
    pub fn load(&self, nodes: &dyn Nodes) -> Result<Memory, Error> {
        let mut out = Memory::new();
        let mut pages = Vec::new();
        self.order.nodes(nodes, &mut pages)?;
        self.view.nodes(nodes, &mut pages)?;
        for (key, page) in pages {
            if let Ok(order) = page.order() {
                if let super::order::Body::Leaf(runs) = &order.body {
                    for run in runs {
                        out.index(self.order.container, run.first, run.len, &key.position)?;
                    }
                }
            }
            out.adopt(key, page);
        }
        Ok(out)
    }
}

impl TextEdit {
    pub const INSERT: u8 = 0x01;
    pub const DELETE: u8 = 0x02;

    /// `0x01 opt(left) opt(right) first lp(utf8)` or `0x02 range`.
    pub fn write(&self, out: &mut value::Writer) {
        match self {
            Self::Insert {
                left,
                right,
                first,
                text,
            } => {
                out.byte(Self::INSERT);
                codec::opt_id(out, left.as_ref());
                codec::opt_id(out, right.as_ref());
                codec::id(out, first);
                out.str(text);
            }
            Self::Delete(range) => {
                out.byte(Self::DELETE);
                range.write(out);
            }
        }
    }

    pub fn read(tag: u8, reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        if tag == Self::INSERT {
            Ok(Self::Insert {
                left: codec::read_opt_id(reader)?,
                right: codec::read_opt_id(reader)?,
                first: codec::read_id(reader)?,
                text: reader.str()?,
            })
        } else {
            Ok(Self::Delete(Range::read(reader)?))
        }
    }

    /// The scalars it mints.
    #[must_use]
    pub fn minted(&self) -> u64 {
        match self {
            Self::Insert { text, .. } => text.chars().count() as u64,
            Self::Delete(_) => 0,
        }
    }
}

impl TextOp {
    /// `0x01 opt(left) first lp(utf8)` or `0x02 interval`.
    pub fn write(&self, out: &mut value::Writer) {
        match self {
            Self::Insert { left, first, text } => {
                out.byte(TextEdit::INSERT);
                codec::opt_id(out, left.as_ref());
                codec::id(out, first);
                out.str(text);
            }
            Self::Delete(interval) => {
                out.byte(TextEdit::DELETE);
                interval.write(out);
            }
        }
    }

    pub fn read(tag: u8, reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        if tag == TextEdit::INSERT {
            Ok(Self::Insert {
                left: codec::read_opt_id(reader)?,
                first: codec::read_id(reader)?,
                text: reader.str()?,
            })
        } else {
            Ok(Self::Delete(Interval::read(reader)?))
        }
    }
}
