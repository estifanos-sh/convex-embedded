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
use super::run::{Origins, Run};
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

/// Id-consecutive scalars.
struct Piece {
    first: Id,
    text: String,
}

impl Piece {
    fn len(&self) -> u64 {
        self.text.chars().count() as u64
    }

    fn decode(leaf: &Leaf) -> Result<Self, Error> {
        let bytes = &leaf.bytes;
        let first = bytes
            .get(1..=ID)
            .and_then(Id::decode)
            .ok_or_else(|| Error::mismatch("a text leaf with no first id"))?;
        let text = bytes
            .get(ID + 7..)
            .and_then(|utf8| std::str::from_utf8(utf8).ok())
            .ok_or_else(|| Error::mismatch("a text leaf that is not UTF-8"))?;
        Ok(Self {
            first,
            text: text.to_owned(),
        })
    }

    fn leaf(first: Id, text: &str) -> Leaf {
        let len = text.chars().count();
        let mut bytes = Grammar::default();
        bytes
            .byte(TEXT)
            .id(&first)
            .u16(u16::try_from(len).unwrap_or(u16::MAX))
            .lp(text.as_bytes());
        Leaf {
            key: Rc::from(&first.bytes()[..]),
            weight: len as u64,
            bytes: Rc::from(bytes.0),
        }
    }

    /// The pieces joined where id-consecutive and cut into leaves at clocks that are
    /// multiples of 256.
    fn leaves(pieces: Vec<Self>) -> Vec<Leaf> {
        let mut joined: Vec<Self> = Vec::new();
        for piece in pieces {
            if piece.text.is_empty() {
                continue;
            }
            match joined.last_mut() {
                Some(last)
                    if last
                        .first
                        .add(u32::try_from(last.len()).unwrap_or(u32::MAX) - 1)
                        .precedes(&piece.first) =>
                {
                    last.text.push_str(&piece.text);
                }
                _ => joined.push(piece),
            }
        }
        let mut out = Vec::new();
        for piece in joined {
            let chars: Vec<(usize, char)> = piece.text.char_indices().collect();
            let mut at = 0usize;
            while at < chars.len() {
                let clock = piece.first.clock + at as u64;
                let take = usize::try_from(LEAF - clock % LEAF)
                    .unwrap_or(usize::MAX)
                    .min(chars.len() - at);
                let start = chars[at].0;
                let end = chars
                    .get(at + take)
                    .map_or(piece.text.len(), |(byte, _)| *byte);
                out.push(Self::leaf(
                    piece.first.add(u32::try_from(at).unwrap_or(u32::MAX)),
                    &piece.text[start..end],
                ));
                at += take;
            }
        }
        out
    }
}

/// `pieces` with `remove` scalars at `at` taken out and `insert` put there.
fn edit(pieces: Vec<Piece>, at: u64, remove: u64, insert: Option<(Id, &str)>) -> Vec<Piece> {
    let mut out = Vec::with_capacity(pieces.len() + 2);
    let mut seen = 0u64;
    let end = at + remove;
    let mut placed = insert.is_none();
    for piece in pieces {
        let len = piece.len();
        let chars: Vec<char> = piece.text.chars().collect();
        for (offset, ch) in chars.into_iter().enumerate() {
            let position = seen + offset as u64;
            if position == at && !placed {
                if let Some((first, text)) = insert {
                    out.push(Piece {
                        first,
                        text: text.to_owned(),
                    });
                }
                placed = true;
            }
            if position >= at && position < end {
                continue;
            }
            let id = piece.first.add(u32::try_from(offset).unwrap_or(u32::MAX));
            match out.last_mut() {
                Some(last)
                    if last
                        .first
                        .add(u32::try_from(last.len()).unwrap_or(u32::MAX) - 1)
                        .precedes(&id) =>
                {
                    last.text.push(ch);
                }
                _ => out.push(Piece {
                    first: id,
                    text: ch.to_string(),
                }),
            }
        }
        seen += len;
    }
    if !placed {
        if let Some((first, text)) = insert {
            out.push(Piece {
                first,
                text: text.to_owned(),
            });
        }
    }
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
            out.push_str(&Piece::decode(&leaf)?.text);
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
        hashes: Option<&mut Hashes>,
    ) -> Result<(), Error> {
        let total = self.view.weight();
        let count = self.view.leaves();
        let (from, to, before) = if count == 0 {
            (0, 0, 0)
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
            let from = low.saturating_sub(1);
            let to = (high + 2).min(count);
            let before = self.view.leaf(nodes, from)?.map_or(0, |(before, _)| before);
            (from, to, before)
        };
        let mut pieces = Vec::new();
        for index in from..to {
            let (_, leaf) = self
                .view
                .leaf(nodes, index)?
                .ok_or_else(|| Error::mismatch("a view leaf past the end"))?;
            pieces.push(Piece::decode(&leaf)?);
        }
        let leaves = Piece::leaves(edit(pieces, at - before, remove, insert));
        self.view.replace(nodes, from, to, leaves, hashes)
    }

    fn run(
        first: Id,
        len: u32,
        parent: Option<Id>,
        depth: u32,
        placed: Tag,
        origins: Origins,
    ) -> Run {
        Run {
            first,
            len,
            item: None,
            parent,
            depth,
            placed,
            origins,
            deleted: None,
            dropped: None,
            named: 0,
            under: None,
            retracted: None,
            authored: Vec::new(),
        }
    }

    /// Apply another writer's canonical op: an insert right after its left, a delete interval.
    pub fn apply(
        &mut self,
        nodes: &mut dyn Nodes,
        op: &TextOp,
        tag: Tag,
        hashes: Option<&mut Hashes>,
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
                let run = Self::run(
                    *first,
                    len,
                    *left,
                    depth,
                    tag,
                    Origins {
                        left: *left,
                        right: None,
                    },
                );
                self.order.insert(nodes, at, vec![run])?;
                self.splice(nodes, rank, 0, Some((*first, text)), hashes)
            }
            TextOp::Delete(interval) => self.delete(nodes, interval, tag, hashes).map(|_| ()),
        }
    }

    fn delete(
        &mut self,
        nodes: &mut dyn Nodes,
        interval: &Interval,
        tag: Tag,
        hashes: Option<&mut Hashes>,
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
        self.splice(nodes, from, to - from, None, hashes)?;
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
        hashes: Option<&mut Hashes>,
    ) -> Result<Vec<Placed>, Error> {
        match edit {
            TextEdit::Insert {
                left,
                right,
                first,
                text,
            } => self.insert(nodes, (*left, *right), *first, text, placing, op, hashes),
            TextEdit::Delete(range) => self.select(nodes, range, placing, op, hashes),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "an insert's parts and its placing"
    )]
    fn insert(
        &mut self,
        nodes: &mut dyn Nodes,
        (left, right): (Option<Id>, Option<Id>),
        first: Id,
        text: &str,
        placing: &Placing,
        op: &mut u32,
        hashes: Option<&mut Hashes>,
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
        let mut run = Self::run(
            first,
            len,
            placement.canon,
            placement.depth,
            tag,
            Origins { left, right },
        );
        if placing.own && placement.pred != placement.canon {
            let under = placement.pred.map_or(Under::Start, Under::After);
            run.under = Some(under);
            self.overrides.push(Override {
                writer: placing.writer,
                first,
                under,
                placed: tag,
            });
        }
        let under = run.under;
        self.order.insert(nodes, placement.at, vec![run])?;
        self.splice(nodes, placement.rank, 0, Some((first, text)), hashes)?;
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
        mut hashes: Option<&mut Hashes>,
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
                    run.authored.push((writer, seq));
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
            let (rank, len) = self.delete(nodes, &interval, tag, hashes.as_deref_mut())?;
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
            self.place(nodes, &edit, placing, &mut op, None)?;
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
