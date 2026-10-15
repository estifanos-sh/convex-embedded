//! A text (architecture v2 §4.1): an order tree of its scalars' placements and a view tree of its
//! visible scalars, leaves `0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8)` of 1–256 id-consecutive
//! scalars cut at every clock that is a multiple of 256 (protocol §2.5, unchanged).
//!
//! - A record's insert names its origins and its first id; its delete is a framed range.
//! - The sequencer places an insert by `FugueMax` on its writer's branch and writes it right after
//!   its visible left, with an override when its author's branch holds it after a tombstone the
//!   shared order puts after it; a delete becomes one op per head interval.
//! - Every other replica applies an insert right after its left, as the left's newest child, and
//!   a delete interval as one lazy tag.
//! - A record's `B` folds its writer's in-flight records by the same placement, and a record
//!   resolves on it, applying each edit as it goes: the cursor its rank read is the one its
//!   placement inserts at.
//!
//! Placement changes the order and the visible text (the walker's rope) and marks the stretch of
//! visible text it changed; the view is that text projected into canonical leaves, regenerated
//! over the marked stretches when a root is read or the trees persist.

use std::sync::Arc;

use value::{Object, Value};

use crate::digest::{Digest, Grammar, RICH, TEXT};
use crate::error::Error;
use crate::id::{Id, Writer, ID};
use crate::op::Change;

use super::codec;
use super::frame::{Frame, Override};
use super::integrate::Integrate;
use super::marks::{MarkEdit, MarkOp, Marks};
use super::mint::Mint;
use super::ops::{EditForm, OpForm};
use super::order::{Child, Order, Spot};
use super::resolve::{Interval, Range, Resolve};
use super::rope::Rope;
use super::run::Run;
use super::store::{Nodes, Tree};
use super::summary::Lazy;
use super::tag::{Tag, Under};
use super::view::{Hashes, Item, Leaf, View};

/// A scalar run a leaf holds at most, and the clocks leaves are cut at.
const LEAF: u64 = 256;

/// Stretches closer than this are projected as one: a projection reads the leaf before a
/// stretch's and the one after, at most two leaves each side, so two stretches this far apart
/// never read each other's leaves.
const NEAR: u64 = 2 * LEAF + 1;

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
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub op: OpForm,
    pub rank: u64,
    pub len: u64,
}

/// How an edit is placed: on whose branch, against what base, at what seq, whether the edit is
/// that writer's own (so it leaves overrides and FIX 4 marks), and whether its placement raises
/// the `named` watermark (only where collection reads it). `pin` is the record's floor: the
/// lowest base among its writer's records pending when it was authored, itself included. Its
/// branch holds only the writer's overrides placed past it, so the branch a record is resolved
/// and placed on is a function of the record, whichever side reads it and however each side's
/// expiry (by the replica's pin, never above a pending record's floor) has run (§3.5).
#[derive(Clone, Copy, Debug)]
pub struct Placing {
    pub writer: Writer,
    pub base: u64,
    pub pin: u64,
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

/// A stretch of visible text the order changed since the view was last projected: ranks
/// `lo..hi` now, which held `hi - lo - delta` scalars in the view.
#[derive(Clone, Copy, Debug)]
struct Stretch {
    lo: u64,
    hi: u64,
    delta: i64,
}

/// A version's tops as persisted: the order's, the view's and a rich text's mark view's.
#[derive(Clone, Debug, Default)]
pub struct Roots {
    pub order: Option<Child>,
    pub view: Option<Item>,
    pub marks: Option<Item>,
}

impl Roots {
    /// `opt(key summary lazy) opt(item) opt(item)`: what a snapshot's last page names its pages
    /// by.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        out.option(self.order.as_ref(), &mut |out, top| {
            top.key.write(out);
            top.summary.write(out);
            top.lazy.write(out);
        });
        out.option(self.view.as_ref(), &mut |out, top| top.write(out));
        out.option(self.marks.as_ref(), &mut |out, top| top.write(out));
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut reader = value::Reader::new(bytes);
        let order = reader.option(&mut |reader| {
            Ok(Child {
                key: super::store::Key::read(reader)?,
                summary: super::summary::Summary::read(reader)?,
                lazy: Lazy::read(reader)?,
            })
        })?;
        let view = reader.option(&mut |reader| Item::read(reader))?;
        let marks = reader.option(&mut |reader| Item::read(reader))?;
        reader.finish()?;
        Ok(Self { order, view, marks })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Text {
    pub order: Order,
    pub view: View,
    pub overrides: Vec<Override>,
    pub marks: Vec<Mark>,
    /// A rich text's marks (§4.2); none for a plain text.
    pub rich: Option<Marks>,
    /// The visible text, by visible rank.
    content: Rope,
    /// Ordered and apart by more than `NEAR`.
    stretches: Vec<Stretch>,
}

/// Id-consecutive scalars, borrowed from the order or the leaf that holds them.
#[derive(Clone, Copy)]
struct Piece<'a> {
    first: Id,
    text: &'a str,
}

impl<'a> Piece<'a> {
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
            key: Arc::from(&first.bytes()[..]),
            weight: len,
            bytes: Arc::from(bytes.0),
            data: None,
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

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

impl Text {
    #[must_use]
    pub fn new(container: u32) -> Self {
        Self {
            order: Order::new(container),
            view: View::new(container),
            overrides: Vec::new(),
            marks: Vec::new(),
            rich: None,
            content: Rope::default(),
            stretches: Vec::new(),
        }
    }

    /// A rich text: a text with its marks.
    #[must_use]
    pub fn rich(container: u32) -> Self {
        Self {
            rich: Some(Marks::new(container)),
            ..Self::new(container)
        }
    }

    /// The text it renders: a whole-value read.
    pub fn render(&self) -> Result<String, Error> {
        Ok(self.content.text())
    }

    /// The value it renders: a plain text's string, or a rich text's `{ marks, text }`, its
    /// marks `{ from, key, to, value }` by `from`, then key.
    pub fn value(&self) -> Result<Value, Error> {
        let text = Value::String(self.content.text());
        let Some(rich) = &self.rich else {
            return Ok(text);
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "a text's ranks stay far below 2^52"
        )]
        let marks = rich
            .render(&self.order)?
            .into_iter()
            .map(|(from, to, key, value)| {
                Value::Object(Object::from([
                    ("from", Value::Float64(from as f64)),
                    ("key", Value::String(key)),
                    ("to", Value::Float64(to as f64)),
                    ("value", value),
                ]))
            })
            .collect();
        Ok(Value::Object(Object::from([
            ("marks", Value::Array(marks)),
            ("text", text),
        ])))
    }

    /// The text's view root: `H(root, 0x01 ‖ tree(L))`, or a rich text's
    /// `H(root, 0x02 ‖ tree(L) ‖ tree(marks))`.
    pub fn root(&mut self, hashes: &mut Hashes) -> Result<[u8; 32], Error> {
        self.project()?;
        let tree = self.view.digest(hashes);
        let mut parts = Grammar::default();
        match &mut self.rich {
            Some(rich) => {
                let marks = rich.view.digest(hashes);
                parts.byte(RICH).raw(&tree).raw(&marks);
            }
            None => {
                parts.byte(TEXT).raw(&tree);
            }
        }
        Ok(Digest::root(&parts.0))
    }

    /// Mark visible ranks `at..at + removed` replaced by `inserted` scalars.
    fn touch(&mut self, at: u64, removed: u64, inserted: u64) {
        let end = at + removed;
        let shift = signed(inserted) - signed(removed);
        let first = self
            .stretches
            .partition_point(|stretch| stretch.hi + NEAR < at);
        let mut last = first;
        let mut joined = Stretch {
            lo: at,
            hi: end,
            delta: 0,
        };
        while let Some(stretch) = self.stretches.get(last) {
            if stretch.lo > end + NEAR {
                break;
            }
            joined.lo = joined.lo.min(stretch.lo);
            joined.hi = joined.hi.max(stretch.hi);
            joined.delta += stretch.delta;
            last += 1;
        }
        joined.hi = unsigned(signed(joined.hi) + shift);
        joined.delta += shift;
        for stretch in &mut self.stretches[last..] {
            stretch.lo = unsigned(signed(stretch.lo) + shift);
            stretch.hi = unsigned(signed(stretch.hi) + shift);
        }
        self.stretches.splice(first..last, std::iter::once(joined));
    }

    /// Regenerate the view over every stretch the order changed since: its canonical leaves,
    /// from the order's text, and the pages over them.
    pub fn project(&mut self) -> Result<(), Error> {
        if self.stretches.is_empty() {
            return Ok(());
        }
        let stretches = std::mem::take(&mut self.stretches);
        let mut left: i64 = stretches.iter().map(|stretch| stretch.delta).sum();
        for stretch in stretches.iter().rev() {
            left -= stretch.delta;
            let low = unsigned(signed(stretch.lo) - left);
            let high = unsigned(signed(stretch.hi - stretch.lo) - stretch.delta) + low;
            self.reproject((low, high), left, stretch.delta)?;
        }
        Ok(())
    }

    /// Replace the view's leaves around its ranks `low..high`, which the order now holds
    /// `delta` scalars more of, by the order's text there; `left` is what the stretches before
    /// it shifted the view by.
    fn reproject(&mut self, (low, high): (u64, u64), left: i64, delta: i64) -> Result<(), Error> {
        let total = self.view.weight();
        let count = self.view.leaves();
        let (first, last) = if count == 0 {
            (0, 0)
        } else {
            let first = if low > 0 {
                self.view.locate(low - 1)?.map_or(0, |(index, _, _)| index)
            } else {
                0
            };
            let last = if high < total {
                self.view
                    .locate(high)?
                    .map_or(count - 1, |(index, _, _)| index)
            } else {
                count - 1
            };
            (first, last)
        };
        let (from, to) = if count == 0 {
            (0, 0)
        } else {
            (first.saturating_sub(1), (last + 2).min(count))
        };
        // The leaves strictly between the one before the stretch and the one at its end hold
        // only what it replaced: they leave whole, never read.
        let skips = last > first + 1;
        let (before, mut held) = self.view.span(from, if skips { first + 1 } else { to })?;
        let kept = held.len();
        let mut end = before + held.iter().map(|leaf| leaf.weight).sum::<u64>();
        if skips {
            let (after, right) = self.view.span(last, to)?;
            end = after + right.iter().map(|leaf| leaf.weight).sum::<u64>();
            held.extend(right);
        }
        let start = unsigned(signed(before) + left);
        let stop = unsigned(signed(end) + left + delta);
        let mut text = String::new();
        self.content.slice(start, stop, &mut text);
        let mut pieces = Vec::new();
        let mut rest = text.as_str();
        self.order.pieces(start, stop, &mut |first, len| {
            let cut = rest
                .char_indices()
                .nth(len as usize)
                .map_or(rest.len(), |(byte, _)| byte);
            pieces.push(Piece {
                first,
                text: &rest[..cut],
            });
            rest = &rest[cut..];
        });
        let mut leaves = Piece::leaves(&pieces);
        drop(pieces);
        // Leaves the stretch left as they were keep their place: only the changed ones are
        // replaced.
        let same = |held: &Leaf, made: &Leaf| held.key == made.key && held.bytes == made.bytes;
        let right = held.len() - kept;
        let before_edit = held
            .iter()
            .zip(&leaves)
            .take(if skips { kept } else { held.len() })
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
        self.view.replace(from, to, leaves)
    }

    /// Write the order's and the view's nodes changed since as pages: the version's tops.
    pub fn persist(&mut self, nodes: &mut dyn Nodes, hashes: &mut Hashes) -> Result<Roots, Error> {
        self.project()?;
        Ok(Roots {
            order: self.order.persist(nodes)?,
            view: self.view.persist(nodes, hashes)?,
            marks: match &mut self.rich {
                Some(rich) => rich.view.persist(nodes, hashes)?,
                None => None,
            },
        })
    }

    /// The text a version's tops name, read whole from its pages, with the container's
    /// overrides and marks; with `rich`, its mark view too.
    pub fn open(
        container: u32,
        nodes: &dyn Nodes,
        roots: &Roots,
        (overrides, marks): (Vec<Override>, Vec<Mark>),
        rich: bool,
    ) -> Result<Self, Error> {
        let order = Order::open(container, nodes, roots.order.as_ref())?;
        let view = View::open(container, nodes, roots.view.as_ref())?;
        let mut content = Rope::default();
        for leaf in view.all() {
            let text = Piece::decode(&leaf)?.text;
            content.insert(content.len(), text);
        }
        let rich = if rich {
            let view = View::open_of(container, Tree::Marks, nodes, roots.marks.as_ref())?;
            Some(Marks::open(view, &order)?)
        } else {
            None
        };
        Ok(Self {
            order,
            view,
            overrides,
            marks,
            rich,
            content,
            stretches: Vec::new(),
        })
    }

    /// Apply another writer's canonical op: an insert right after its left, a delete interval,
    /// a mark over an interval, a drop. `owner` is the writer a Head entry was written for,
    /// whose own its items are.
    pub fn apply(&mut self, op: &OpForm, tag: Tag, owner: Option<Writer>) -> Result<(), Error> {
        let op = match op {
            OpForm::Text(op) => op,
            OpForm::Mark(op) => return self.mark(&op.interval, &op.key, op.value.as_ref()),
            OpForm::Drop(runs) => {
                for (first, len) in runs {
                    self.drop_ids(first, *len, tag.seq)?;
                }
                return Ok(());
            }
            OpForm::List(_) | OpForm::Keyed(_) => {
                return Err(Error::mismatch("an op a text does not hold"))
            }
        };
        match op {
            TextOp::Insert { left, first, text } => {
                let spot = match left {
                    Some(id) => {
                        let spot = self.order.locate(id)?.ok_or_else(|| {
                            Error::mismatch("an insert after an id the text does not hold")
                        })?;
                        if !spot.run.visible() {
                            return Err(Error::mismatch(
                                "an insert after a scalar that does not render",
                            ));
                        }
                        Some(spot)
                    }
                    None => None,
                };
                let (depth, rank) = spot
                    .as_ref()
                    .map_or((0, 0), |spot| (spot.depth() + 1, spot.visible + 1));
                let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                let mut run = Run::new(*first, len, *left, depth, tag);
                if let Some(owner) = owner.filter(|owner| *owner != first.writer) {
                    run.extra().owner = Some(owner);
                }
                let cut = match &mut self.rich {
                    Some(rich) => rich.inserting(&self.order, rank)?,
                    None => Vec::new(),
                };
                self.order.insert_after(spot.as_ref(), run)?;
                if let Some(rich) = &mut self.rich {
                    rich.inserted(&self.order, rank, u64::from(len), &cut)?;
                }
                self.content.insert(rank, text);
                self.touch(rank, 0, u64::from(len));
                // The left is the run's parent, which any branch reads as its left origin, so
                // its `named` rises to the placement, as the sequencer's raise did (§8.3).
                if let Some(id) = left {
                    if let Some(spot) = self.order.locate(id)? {
                        self.order.tag(
                            spot.total,
                            spot.total + 1,
                            Lazy {
                                named: tag.seq,
                                ..Lazy::default()
                            },
                        )?;
                    }
                }
                Ok(())
            }
            TextOp::Delete(interval) => {
                let (low, high) = self.ends(&interval.first, &interval.last)?;
                self.delete(&low, &high, tag).map(|_| ())
            }
        }
    }

    fn ends(&self, first: &Id, last: &Id) -> Result<(Spot, Spot), Error> {
        let low = self
            .order
            .locate(first)?
            .ok_or_else(|| Error::mismatch("a delete of an id the text does not hold"))?;
        let high = self
            .order
            .locate(last)?
            .ok_or_else(|| Error::mismatch("a delete of an id the text does not hold"))?;
        Ok((low, high))
    }

    /// Take out the items from `low` through `high`, two reads of this version.
    fn delete(&mut self, low: &Spot, high: &Spot, tag: Tag) -> Result<(u64, u64), Error> {
        let from = low.visible;
        let to = high.visible + u64::from(high.run.visible());
        if !low.run.visible() || !high.run.visible() || to <= from {
            return Err(Error::mismatch(
                "a delete interval whose ends do not render",
            ));
        }
        if let Some(rich) = &mut self.rich {
            rich.removing(&self.order, from, to)?;
        }
        self.order.tag(
            low.total,
            high.total + 1,
            Lazy {
                delete: Some(tag),
                ..Lazy::default()
            },
        )?;
        if let Some(rich) = &mut self.rich {
            rich.removed(&self.order, from, to)?;
        }
        self.content.remove(from, to);
        self.touch(from, to - from, 0);
        Ok((from, to - from))
    }

    /// Drop ids `first..first + len` at `seq`: out of every view standing past it. They are
    /// consecutive in the order that dropped them, which may have purged runs between them that
    /// this order still holds, so each stretch of them this order holds together drops alone.
    pub fn drop_ids(&mut self, first: &Id, len: u32, seq: u64) -> Result<(), Error> {
        let mut at = 0;
        while at < len {
            let id = first.add(at);
            let spot = self
                .order
                .locate(&id)?
                .ok_or_else(|| Error::mismatch("a drop of an id the text does not hold"))?;
            let count = (spot.run.len - spot.offset).min(len - at);
            self.order.drop_run(&id, count, seq)?;
            at += count;
        }
        Ok(())
    }

    /// Mark the visible scalars `interval` names with `value` under `key`.
    fn mark(&mut self, interval: &Interval, key: &str, value: Option<&Value>) -> Result<(), Error> {
        let (low, high) = self.ends(&interval.first, &interval.last)?;
        if !low.run.visible() || !high.run.visible() || high.visible < low.visible {
            return Err(Error::mismatch("a mark interval whose ends do not render"));
        }
        let rich = self
            .rich
            .as_mut()
            .ok_or_else(|| Error::mismatch("a mark on a plain text"))?;
        rich.assign(&self.order, (low.visible, high.visible + 1), key, value)
    }

    /// Place a record's edit on `placing.writer`'s branch at the head (or on a `B` it folds into):
    /// the canonical ops it becomes, numbered on from `op`.
    pub fn place(
        &mut self,
        edit: &EditForm,
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        let edit = match edit {
            EditForm::Text(edit) => edit,
            EditForm::Mark(edit) => {
                let ends = self.ends(&edit.range.first, &edit.range.last)?;
                return self.marking(edit, &ends, placing, op);
            }
            EditForm::List(_) | EditForm::Keyed(_) => {
                return Err(Error::mismatch("an edit a text does not take"))
            }
        };
        match edit {
            TextEdit::Insert {
                left,
                right,
                first,
                text,
            } => {
                let frame =
                    Frame::standing(&self.order, placing.writer, &self.overrides, placing.pin)?;
                let spot =
                    |id: &Option<Id>| -> Result<Option<Spot>, Error> {
                        match id {
                            Some(id) => self.order.locate(id)?.map(Some).ok_or_else(|| {
                                Error::mismatch("an origin the order does not hold")
                            }),
                            None => Ok(None),
                        }
                    };
                let ends = (spot(left)?, spot(right)?);
                self.insert(&frame, ends, *first, text, placing, op)
            }
            TextEdit::Delete(range) => {
                let ends = self.ends(&range.first, &range.last)?;
                self.select(range, ends, placing, op)
            }
        }
    }

    /// Place an insert whose origins stand at `left` and `right`: the cursors a read of this
    /// version took, which integration and the insert both work from.
    fn insert(
        &mut self,
        frame: &Frame,
        (left, right): (Option<Spot>, Option<Spot>),
        first: Id,
        text: &str,
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        let placement = Integrate {
            order: &self.order,
            frame,
            base: placing.base,
        }
        .place(left.as_ref(), right.as_ref())?;
        let tag = Tag::new(placing.seq, *op);
        *op += 1;
        let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        let canon = placement.cursor.as_ref().map(Spot::id);
        let mut run = Run::new(first, len, canon, placement.depth, tag);
        if placing.own && first.writer != placing.writer {
            run.extra().owner = Some(placing.writer);
        }
        if placing.own && placement.pred != canon {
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
        let at = placement.cursor.as_ref().map_or(0, |spot| spot.total + 1);
        let cut = match &mut self.rich {
            Some(rich) => rich.inserting(&self.order, placement.rank)?,
            None => Vec::new(),
        };
        self.order.insert_after(placement.cursor.as_ref(), run)?;
        if let Some(rich) = &mut self.rich {
            rich.inserted(&self.order, placement.rank, u64::from(len), &cut)?;
        }
        self.content.insert(placement.rank, text);
        self.touch(placement.rank, 0, u64::from(len));
        if placing.names {
            let origins = [left.map(|spot| spot.id()), right.map(|spot| spot.id())];
            self.name(
                at,
                u64::from(len),
                placement.rank,
                &origins,
                under,
                placing.seq,
            )?;
        }
        Ok(vec![Placed {
            op: OpForm::Text(TextOp::Insert {
                left: canon,
                first,
                text: text.to_owned(),
            }),
            rank: placement.rank,
            len: u64::from(len),
        }])
    }

    /// A mark's range, its ends standing at `ends`, expanded into the intervals it covers here:
    /// the scalars between its ends its record knew that still render.
    fn marking(
        &mut self,
        edit: &MarkEdit,
        ends: &(Spot, Spot),
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        let frame = Frame::standing(&self.order, placing.writer, &self.overrides, placing.pin)?;
        let intervals = Resolve {
            order: &self.order,
            writer: placing.writer,
            base: placing.base,
        }
        .intervals(&frame, &ends.0, &ends.1)?;
        let mut out = Vec::with_capacity(intervals.len());
        for interval in intervals {
            *op += 1;
            let rank = self
                .order
                .locate(&interval.first)?
                .ok_or_else(|| Error::mismatch("a mark interval the text does not hold"))?
                .visible;
            let last = self
                .order
                .locate(&interval.last)?
                .ok_or_else(|| Error::mismatch("a mark interval the text does not hold"))?
                .visible;
            self.mark(&interval, &edit.key, edit.value.as_ref())?;
            out.push(Placed {
                op: OpForm::Mark(MarkOp {
                    interval,
                    key: edit.key.clone(),
                    value: edit.value.clone(),
                }),
                rank,
                len: last + 1 - rank,
            });
        }
        Ok(out)
    }

    /// A delete's range, its ends standing at `ends`, expanded into the intervals it takes out
    /// here.
    fn select(
        &mut self,
        range: &Range,
        ends: (Spot, Spot),
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        let frame = Frame::standing(&self.order, placing.writer, &self.overrides, placing.pin)?;
        let resolve = Resolve {
            order: &self.order,
            writer: placing.writer,
            base: placing.base,
        };
        let passed = if placing.own {
            resolve.passed(&frame, &ends.0, &ends.1)?
        } else {
            Vec::new()
        };
        let intervals = resolve.intervals(&frame, &ends.0, &ends.1)?;
        if !passed.is_empty() {
            let writer = placing.writer;
            let seq = placing.seq;
            for (from, to) in &passed {
                self.order.update(*from, *to, &mut |run| {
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
        let mut held = (passed.is_empty() && intervals.len() == 1).then_some(ends);
        for interval in intervals {
            let tag = Tag::new(placing.seq, *op);
            *op += 1;
            // The range's own ends stand where the read found them until a write moves them.
            let (low, high) = match held.take() {
                Some((low, high)) if low.id() == interval.first && high.id() == interval.last => {
                    (low, high)
                }
                _ => self.ends(&interval.first, &interval.last)?,
            };
            let (rank, len) = self.delete(&low, &high, tag)?;
            out.push(Placed {
                op: OpForm::Text(TextOp::Delete(interval)),
                rank,
                len,
            });
        }
        Ok(out)
    }

    /// Raise `named` to `seq` (§8.3) on what the placement at `at` can be read through: its
    /// resolved origins, the tombstones between it and the next visible item, and its override's
    /// target. Each is one lazy raise.
    fn name(
        &mut self,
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
            .seek_visible(rank + len)?
            .map_or_else(|| self.order.total(), |spot| spot.total);
        if next > gap {
            self.order.tag(gap, next, raise)?;
        }
        let target = match under {
            Some(Under::After(id)) => Some(id),
            _ => None,
        };
        for id in origins.iter().flatten().chain(target.iter()) {
            if let Some(spot) = self.order.locate(id)? {
                self.order.tag(spot.total, spot.total + 1, raise)?;
            }
        }
        Ok(())
    }

    /// Resolve a record's positional changes on this `B` (its writer's branch at `base`, its
    /// in-flight records folded), applying each as it goes: the record's edits.
    pub fn resolve(
        &mut self,
        changes: &[Change],
        placing: &Placing,
        mint: &mut Mint,
    ) -> Result<Vec<EditForm>, Error> {
        let mut out = Vec::with_capacity(changes.len());
        let mut op = 0u32;
        for (index, change) in changes.iter().enumerate() {
            match change {
                Change::Insert { rank, text } => {
                    if text.is_empty() {
                        continue;
                    }
                    let frame =
                        Frame::standing(&self.order, placing.writer, &self.overrides, placing.pin)?;
                    let ends = Resolve {
                        order: &self.order,
                        writer: placing.writer,
                        base: placing.base,
                    }
                    .gap(&frame, u64::from(*rank))?;
                    let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                    let first = mint.take(len);
                    let (left, right) =
                        (ends.0.as_ref().map(Spot::id), ends.1.as_ref().map(Spot::id));
                    self.insert(&frame, ends, first, text, placing, &mut op)?;
                    out.push(EditForm::Text(TextEdit::Insert {
                        left,
                        right,
                        first,
                        text: text.clone(),
                    }));
                }
                Change::Delete { rank, len } => {
                    if *len == 0 {
                        continue;
                    }
                    let ends = Resolve {
                        order: &self.order,
                        writer: placing.writer,
                        base: placing.base,
                    }
                    .range(u64::from(*rank), u64::from(*len))?;
                    let range = Range {
                        first: ends.0.id(),
                        last: ends.1.id(),
                        frame: u32::try_from(index).unwrap_or(u32::MAX),
                    };
                    self.select(&range, ends, placing, &mut op)?;
                    out.push(EditForm::Text(TextEdit::Delete(range)));
                }
                Change::Mark {
                    from,
                    to,
                    key,
                    value,
                    ..
                } if self.rich.is_some() => {
                    if to <= from {
                        continue;
                    }
                    let ends = Resolve {
                        order: &self.order,
                        writer: placing.writer,
                        base: placing.base,
                    }
                    .range(u64::from(*from), u64::from(to - from))?;
                    let edit = MarkEdit {
                        range: Range {
                            first: ends.0.id(),
                            last: ends.1.id(),
                            frame: u32::try_from(index).unwrap_or(u32::MAX),
                        },
                        key: key.clone(),
                        value: value.clone(),
                    };
                    self.marking(&edit, &ends, placing, &mut op)?;
                    out.push(EditForm::Mark(edit));
                }
                _ => return Err(Error::invalid("a change a text does not take")),
            }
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
