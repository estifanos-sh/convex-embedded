//! A text: an order tree of its scalars' placements and a view tree of its
//! visible scalars, leaves `0x01 ‖ scalar(first) ‖ u16be(n) ‖ lp(utf8)` of 1–256 id-consecutive
//! scalars cut at every clock that is a multiple of 256.
//!
//! - A record's insert names its left origin and its first id; its delete is a framed range.
//! - The sequencer places an insert by `integrate` on its writer's branch and writes it right after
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
use crate::id::{ID, Id, Writer};
use crate::op::Change;
#[cfg(feature = "bench")]
use crate::shared::ARC;

use super::aliases::Aliases;
use super::codec::Writers;
use super::frame::{Frame, Override};
use super::held::{Held, Track};
use super::integrate::{FOLD, Own};
use super::lane::Lane;
use super::marks::{MarkEdit, MarkOp, Marks};
use super::mint::Mint;
use super::ops::{EditForm, OpForm};
use super::order::{Child, Order, Spot};
use super::resolve::{Interval, Range, Resolve};
use super::rope::Rope;
use super::run::Run;
use super::store::{Key, Nodes, Tree};
use super::stretches::{Stretches, Taken};
use super::summary::Lazy;
use super::tag::Tag;
use super::view::{Hashes, Item, Leaf, View};

/// A scalar run a leaf holds at most, and the clocks leaves are cut at.
pub(super) const LEAF: u64 = 256;

/// A text edit as a record carries it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextEdit {
    Insert {
        left: Option<Id>,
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
    /// Order-tree nodes its placement's descents stepped onto: its cost, for the cost report.
    #[cfg(feature = "bench")]
    pub visits: u64,
}

/// How an edit is placed: on whose branch, against what base, at what seq, whether the edit is
/// that writer's own (so it leaves overrides and own-authored-delete marks), and whether its
/// placement raises the `named` watermark (only where collection reads it). `pin` is the record's
/// floor: the lowest base among its writer's records pending when it was authored, itself included.
/// Its branch holds only the writer's overrides placed past it, so the branch a record is resolved
/// and placed on is a function of the record, whichever side reads it and however each side's
/// expiry (by the replica's pin, never above a pending record's floor) has run.
#[derive(Clone, Copy, Debug)]
pub struct Placing {
    pub writer: Writer,
    pub base: u64,
    pub pin: u64,
    pub seq: u64,
    pub own: bool,
    pub names: bool,
}

/// A text's overrides and own-authored-delete marks, which its container index lists.
pub type Lists = (Held<Override>, Held<Mark>);

/// An own-authored-delete mark as the container's index holds it, for expiry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mark {
    pub writer: Writer,
    pub seq: u64,
    pub first: Id,
    pub last: Id,
}

impl Track for Mark {
    fn writer(&self) -> Writer {
        self.writer
    }

    fn seq(&self) -> u64 {
        self.seq
    }

    fn pin(&self) -> u64 {
        self.seq
    }

    fn names(&self) -> [Option<Id>; 2] {
        [None, None]
    }

    fn with(self, writer: Writer) -> Self {
        Self { writer, ..self }
    }
}

/// A version's tops as persisted: the order's, the view's, a rich text's mark view's and starts',
/// the field's reclaims, and the order's runs its writers placed as their own past their bases.
#[derive(Clone, Debug, Default)]
pub struct Roots {
    pub order: Option<Child>,
    pub view: Option<Item>,
    pub marks: Option<Item>,
    pub starts: Option<Item>,
    /// The field's reclaims (`Aliases`), which every author in its order is read through.
    pub aliases: Aliases,
    /// `Order::own`.
    pub own: Held<Own>,
}

impl Roots {
    /// `opt(key summary lazy) opt(item) opt(item) opt(item) aliases own`: what a snapshot's last
    /// page names its pages by.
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
        out.option(self.starts.as_ref(), &mut |out, top| top.write(out));
        self.aliases.write(&mut out);
        write_own(&self.own, &mut out);
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut reader = value::Reader::new(bytes);
        let roots = Self::read(&mut reader)?;
        reader.finish()?;
        Ok(roots)
    }

    pub fn read(reader: &mut value::Reader<'_>) -> Result<Self, value::Refusal> {
        let order = reader.option(&mut |reader| {
            Ok(Child {
                key: super::store::Key::read(reader)?,
                summary: super::summary::Summary::read(reader)?,
                lazy: Lazy::read(reader)?,
                bytes: 0,
                anchor: None,
            })
        })?;
        let view = reader.option(&mut |reader| Item::read(reader))?;
        let marks = reader.option(&mut |reader| Item::read(reader))?;
        let starts = reader.option(&mut |reader| Item::read(reader))?;
        let aliases = Aliases::read(reader)?;
        let own = read_own(reader)?;
        Ok(Self {
            order,
            view,
            marks,
            starts,
            aliases,
            own,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Text {
    pub order: Order,
    pub view: View,
    pub overrides: Held<Override>,
    pub marks: Held<Mark>,
    /// A rich text's marks; none for a plain text.
    pub rich: Option<Marks>,
    /// The visible text, by visible rank.
    content: Rope,
    stretches: Stretches,
}

/// Id-consecutive scalars, borrowed from the order or the leaf that holds them.
#[derive(Clone, Copy)]
struct Piece<'a> {
    first: Id,
    text: &'a str,
}

impl<'a> Piece<'a> {
    fn decode(leaf: &'a Leaf) -> Result<Self, Error> {
        let bytes = leaf.bytes();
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

    fn leaf(first: Id, text: &str, len: u64) -> Result<Leaf, value::Refusal> {
        let mut bytes = Grammar(Vec::with_capacity(ID + 7 + text.len()));
        bytes
            .byte(TEXT)
            .id(&first)
            .u16(u16::try_from(len).unwrap_or(u16::MAX))
            .lp(text.as_bytes());
        Leaf::new(&first.bytes()[..], &bytes.0, len, None)
    }

    /// The pieces joined where id-consecutive and cut into leaves at clocks that are
    /// multiples of 256.
    fn leaves(pieces: &[Self]) -> Result<Vec<Leaf>, Error> {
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
                        out.push(Self::leaf(start, &text, len)?);
                        text.clear();
                    }
                    open = Some((first, 0));
                }
                let room = LEAF - first.clock % LEAF;
                let (cut, taken) = rest
                    .char_indices()
                    .nth(usize::try_from(room).unwrap_or(usize::MAX))
                    .map_or_else(
                        || (rest.len(), rest.chars().count() as u64),
                        |(byte, _)| (byte, room),
                    );
                text.push_str(&rest[..cut]);
                if let Some((_, len)) = open.as_mut() {
                    *len += taken;
                }
                first = first.add(u32::try_from(taken).unwrap_or(u32::MAX));
                rest = &rest[cut..];
            }
        }
        if let Some((start, len)) = open {
            out.push(Self::leaf(start, &text, len)?);
        }
        Ok(out)
    }
}

/// A text leaf's scalars.
pub(super) fn scalars(leaf: &Leaf) -> Result<&str, Error> {
    Ok(Piece::decode(leaf)?.text)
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
            overrides: Held::default(),
            marks: Held::default(),
            rich: None,
            content: Rope::default(),
            stretches: Stretches::default(),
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

    /// The text it renders: a whole-value read, of a text read whole (`read`).
    #[cfg(feature = "bench")]
    pub fn render(&self) -> Result<String, Error> {
        self.whole()?;
        Ok(self.content.text())
    }

    /// Whether every page a walk or a projection may step onto is read: its order's, its text's
    /// (whose holes stand for its view's pages not read) and a rich text's marks'.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.order.complete()
            && self.content.complete()
            && self.rich.as_ref().is_none_or(Marks::whole)
    }

    /// Fails on a text opened at its top and not read whole since.
    fn whole(&self) -> Result<(), Error> {
        if self.content.complete() {
            Ok(())
        } else {
            Err(Error::mismatch("a text read in part, rendered whole"))
        }
    }

    /// Read every page of its view a whole-value read renders (`Text::paged`): a rich text's
    /// marks too, which their weights place without the order.
    pub fn read(&mut self, nodes: &dyn Nodes) -> Result<(), Error> {
        self.content.read(nodes)?;
        if let Some(rich) = &mut self.rich {
            rich.read(nodes)?;
        }
        Ok(())
    }

    /// The text it renders, as a rope a clone shares: read whole once [`Self::read`] ran.
    #[must_use]
    pub const fn content(&self) -> &Rope {
        &self.content
    }

    /// Its visible scalars.
    #[must_use]
    pub fn scalars(&self) -> usize {
        usize::try_from(self.content.len()).unwrap_or(usize::MAX)
    }

    /// The text it renders, as its chunks: what the write law scans, never copied whole. A text
    /// opened at its top is read whole first (`read`).
    pub fn chunks(&self) -> impl Iterator<Item = &str> + Clone {
        self.content.chunks()
    }

    /// The text it renders, as its chunks from the last.
    pub fn chunks_rev(&self) -> impl Iterator<Item = &str> + Clone {
        self.content.chunks_rev()
    }

    /// A rich text's marks as they render: each stretch `(from, to, key, value)`, by `from`, then
    /// key; none for a plain text.
    pub fn marks(&self) -> Result<Vec<super::marks::Rendered>, Error> {
        self.rich
            .as_ref()
            .map_or_else(|| Ok(Vec::new()), Marks::render)
    }

    /// The value it renders: a plain text's string, or a rich text's `{ marks, text }`, its
    /// marks `{ from, key, to, value }` by `from`, then key.
    pub fn value(&self) -> Result<Value, Error> {
        self.whole()?;
        let text = Value::String(self.content.text());
        let Some(rich) = &self.rich else {
            return Ok(text);
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "a text's ranks stay far below 2^52"
        )]
        let marks = rich
            .render()?
            .into_iter()
            .map(|(from, to, key, value)| {
                let mut mark = Object::with_capacity(4);
                mark.insert("from", Value::Float64(from as f64));
                mark.insert("key", Value::String(key));
                mark.insert("to", Value::Float64(to as f64));
                mark.insert("value", value);
                Value::Object(mark)
            })
            .collect();
        let mut out = Object::with_capacity(2);
        out.insert("marks", Value::Array(marks));
        out.insert("text", text);
        Ok(Value::Object(out))
    }

    /// Forgets the digests its pages claimed, so [`Self::root`] hashes what it holds.
    pub fn rehash(&mut self) {
        self.view.rehash();
        if let Some(rich) = &mut self.rich {
            rich.view.rehash();
        }
    }

    /// The text's view root: `H(root, 0x01 ‖ tree(L))`, or a rich text's
    /// `H(root, 0x02 ‖ tree(L) ‖ tree(marks))`.
    pub fn root(&mut self, hashes: &mut Hashes) -> Result<[u8; 32], Error> {
        self.projected(None)?;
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

    /// Steps descents onto the stretches the order changed have taken so far.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn stretches(&self) -> u64 {
        self.stretches.steps()
    }

    /// Regenerate the view over every stretch the order changed since: its canonical leaves,
    /// from the order's text, and the pages over them, each page read where its walk steps.
    pub fn project(&mut self, nodes: &dyn Nodes) -> Result<(), Error> {
        self.projected(Some(nodes))
    }

    /// [`Self::project`], a page not read failing naming it without `nodes`. A stretch that
    /// steps onto a page not read is undone, the page read and the stretch projected again, so
    /// a projection reads each page once and projects each stretch once more for each it read;
    /// on a failure the view stands as it was, every stretch still to project.
    fn projected(&mut self, nodes: Option<&dyn Nodes>) -> Result<(), Error> {
        let Some(stretches) = self.stretches.take() else {
            return Ok(());
        };
        let start = self.view.mark();
        match self.reprojected(&stretches, nodes) {
            Ok(()) => {
                self.stretches.clear(stretches);
                Ok(())
            }
            Err(error) => {
                self.view.restore(start);
                self.stretches.put(stretches);
                Err(error)
            }
        }
    }

    fn reprojected(&mut self, stretches: &Taken, nodes: Option<&dyn Nodes>) -> Result<(), Error> {
        for (low, high, left, delta) in stretches.views() {
            loop {
                let mark = self.view.mark();
                let error = match self.reproject((low, high), left, delta) {
                    Ok(()) => break,
                    Err(error) => error,
                };
                self.view.restore(mark);
                match (error, nodes) {
                    (Error::Unreached(_, miss), Some(nodes)) => self.order.reach(nodes, &miss)?,
                    (error, _) => return Err(error),
                }
            }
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
                self.view
                    .locate(low - 1)?
                    .map_or_default(|(index, _, _)| index)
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
        self.content.slice(start, stop, &mut text)?;
        let mut pieces = Vec::new();
        let mut rest = text.as_str();
        self.order.cover(start, stop, &mut |first, len| {
            let cut = rest
                .char_indices()
                .nth(len as usize)
                .map_or(rest.len(), |(byte, _)| byte);
            pieces.push(Piece {
                first,
                text: &rest[..cut],
            });
            rest = &rest[cut..];
        })?;
        let mut leaves = Piece::leaves(&pieces)?;
        drop(pieces);
        // Leaves the stretch left as they were keep their place: only the changed ones are
        // replaced.
        let same =
            |held: &Leaf, made: &Leaf| held.key() == made.key() && held.bytes() == made.bytes();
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
        self.projected(None)?;
        Ok(Roots {
            order: self.order.persist(nodes)?,
            view: self.view.persist(nodes, hashes)?,
            marks: match &mut self.rich {
                Some(rich) => rich.view.persist(nodes, hashes)?,
                None => None,
            },
            starts: match &mut self.rich {
                Some(rich) => rich.starts.persist(nodes, hashes)?,
                None => None,
            },
            aliases: self.order.aliases.clone(),
            own: self.order.own.clone(),
        })
    }

    /// Forget the pages standing in rows `gone` names, which the next persist writes again
    /// (`Order::unshare`, `View::unshare`).
    pub fn unshare(&mut self, gone: &dyn Fn(&Key) -> bool) -> bool {
        let mut changed = self.order.unshare(gone);
        changed |= self.view.unshare(gone);
        if let Some(rich) = &mut self.rich {
            changed |= rich.view.unshare(gone);
            changed |= rich.starts.unshare(gone);
        }
        changed
    }

    /// The text a version's tops name, read whole from its pages, with the container's
    /// overrides and marks; with `rich`, its mark view too.
    pub fn open(
        container: u32,
        nodes: &dyn Nodes,
        roots: &Roots,
        lists: (Held<Override>, Held<Mark>),
        rich: bool,
    ) -> Result<Self, Error> {
        let (overrides, marks) = lists;
        let mut order = Order::lazy(container, roots.order.as_ref())?;
        order.aliases = roots.aliases.clone();
        order.own = roots.own.clone();
        order.load(nodes)?;
        let view = View::open(container, nodes, roots.view.as_ref())?;
        let mut content = Rope::default();
        for leaf in view.all() {
            let text = Piece::decode(&leaf)?.text;
            content.insert(content.len(), text);
        }
        let mut text = Self {
            order,
            view,
            overrides,
            marks,
            rich: None,
            content,
            stretches: Stretches::default(),
        };
        if rich {
            let view = View::open_of(container, Tree::Marks, nodes, roots.marks.as_ref())?;
            let starts = View::open_of(container, Tree::Starts, nodes, roots.starts.as_ref())?;
            text.rich = Some(Marks::open(view, starts, true));
        }
        Ok(text)
    }

    /// [`Self::open`] with its order, its view and its text read only where a walk steps
    /// (`Order::lazy`, `View::lazy`, `Rope::hollow`), and a rich text's marks as well: an answer
    /// reads the pages its entries reach, and a whole-value read reads them all (`read`).
    pub fn paged(
        container: u32,
        nodes: &dyn Nodes,
        roots: &Roots,
        lists: (Held<Override>, Held<Mark>),
        rich: bool,
    ) -> Result<Self, Error> {
        let (overrides, marks) = lists;
        let rich = if rich {
            let view = View::lazy(container, Tree::Marks, nodes, roots.marks.as_ref())?;
            let starts = View::lazy(container, Tree::Starts, nodes, roots.starts.as_ref())?;
            Some(Marks::open(view, starts, false))
        } else {
            None
        };
        let mut order = Order::lazy(container, roots.order.as_ref())?;
        order.aliases = roots.aliases.clone();
        order.own = roots.own.clone();
        let view = View::lazy(container, Tree::View, nodes, roots.view.as_ref())?;
        let content = view
            .part()
            .map_or_else(Rope::default, |(part, len)| Rope::hollow(part, len));
        Ok(Self {
            order,
            view,
            overrides,
            marks,
            rich,
            content,
            stretches: Stretches::default(),
        })
    }

    /// `work` on this text, its order read from `nodes` wherever the work steps: on a copy while
    /// a page is unread, read in and the work done again from the start each time it steps onto
    /// one, so what it changed stands only once it ran on what it read. Whatever else `work`
    /// changes it changes again on each run. An edit never reads its view: a hole it cuts in
    /// the text stays a hole (`Rope`), so a view read in part never makes it a copy. A rich
    /// text's marks read in part are read where the work steps, as its order is.
    pub fn reach<T>(
        &mut self,
        nodes: &dyn Nodes,
        mut work: impl FnMut(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut out = None;
        self.reached(nodes, &mut |text| {
            out = Some(work(text)?);
            Ok(())
        })?;
        out.ok_or_else(|| Error::mismatch("a reach that ran no work"))
    }

    fn reached(
        &mut self,
        nodes: &dyn Nodes,
        work: &mut dyn FnMut(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        loop {
            if self.order.complete() && self.rich.as_ref().is_none_or(Marks::whole) {
                return work(self);
            }
            let mut trial = self.clone();
            match work(&mut trial) {
                Err(Error::Unreached(_, miss)) => self.order.reach(nodes, &miss)?,
                done => {
                    *self = trial;
                    return done;
                }
            }
        }
    }

    /// [`Order::file`].
    pub fn file(&self, nodes: &mut dyn Nodes) -> Result<(), Error> {
        self.order.file(nodes)
    }

    /// Before a persist that retires `keys`: [`Order::reach_rows`].
    pub fn reach_rows(&mut self, nodes: &dyn Nodes, keys: &[Key]) -> Result<(), Error> {
        self.order.reach_rows(nodes, keys)
    }

    /// Its overrides and own-authored-delete marks, as a store keeps them beside its tops: what
    /// a text opened in part cannot find without reading every run (`Lane::indexed`).
    #[must_use]
    pub fn lists(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        write_lists((&self.overrides, &self.marks), &mut out);
        out.finish()
    }

    /// The overrides and marks `lists` wrote.
    pub fn read_lists(bytes: &[u8]) -> Result<Lists, value::Refusal> {
        let mut reader = value::Reader::new(bytes);
        let lists = read_lists(&mut reader)?;
        reader.finish()?;
        Ok(lists)
    }

    /// docs/spec/fields/conflicts.yaml, Commutes
    pub fn splits(&self, op: &OpForm) -> Result<bool, Error> {
        match op {
            OpForm::Text(TextOp::Insert { left, .. }) => {
                Lane::splits(&self.order, &self.overrides, left.as_ref())
            }
            _ => Ok(false),
        }
    }

    /// Apply another writer's canonical op: an insert right after its left, a delete interval,
    /// a mark over an interval, a drop. `owner` is the writer a Head entry was written for,
    /// whose own its items are.
    pub fn apply(&mut self, op: &OpForm, tag: Tag, owner: Option<Writer>) -> Result<(), Error> {
        let op = match op {
            OpForm::Text(op) => op,
            OpForm::Mark(op) => return self.marked(op, tag),
            OpForm::Drop(runs) => {
                for (first, len) in runs {
                    self.order.drop_run(first, *len, tag.seq)?;
                }
                return Ok(());
            }
            OpForm::List(_) | OpForm::Keyed(_) => {
                return Err(Error::mismatch("an op a text does not hold"));
            }
        };
        match op {
            TextOp::Insert { left, first, text } => {
                let spot = match left {
                    Some(id) => {
                        let spot = self.order.locate(id)?.ok_or_else(|| {
                            Error::mismatch("an insert after an id the text does not hold")
                        })?;
                        if !Lane::renders(&spot, tag) {
                            return Err(Error::mismatch(
                                "an insert after a scalar that does not render",
                            ));
                        }
                        Some(spot)
                    }
                    None => None,
                };
                let (depth, rank) = spot.as_ref().map_or((0, 0), |spot| {
                    (
                        spot.depth() + 1,
                        spot.visible + u64::from(spot.run.visible()),
                    )
                });
                let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                let mut run = Run::new(*first, len, *left, depth, tag);
                if let Some(owner) = owner.filter(|owner| *owner != first.writer) {
                    run.extra().branch().owner = Some(owner);
                }
                let cut = match &mut self.rich {
                    Some(rich) => rich.inserting(rank)?,
                    None => Vec::new(),
                };
                self.order.insert_after(spot.as_ref(), run)?;
                if let Some(rich) = &mut self.rich {
                    rich.inserted(&self.order, rank, u64::from(len), cut)?;
                }
                self.content.insert(rank, text);
                self.stretches.mark(rank, 0, u64::from(len));
                // The left is the run's parent, which any branch reads as its left origin, so
                // its `named` rises to the placement, as the sequencer's raise did.
                if let Some(id) = left
                    && let Some(spot) = self.order.locate(id)?
                {
                    self.order.tag(
                        spot.total,
                        spot.total + 1,
                        Lazy {
                            named: tag.seq,
                            ..Lazy::default()
                        },
                    )?;
                }
                Ok(())
            }
            TextOp::Delete(interval) => {
                let (low, high) = self.ends(&interval.first, &interval.last)?;
                for (from, to) in Lane::placed_before(&self.order, &low, &high, tag)?
                    .into_iter()
                    .rev()
                {
                    let ends = (
                        self.order.seek_visible(from)?,
                        self.order.seek_visible(to - 1)?,
                    );
                    let (Some(low), Some(high)) = ends else {
                        return Err(Error::mismatch("a visible rank past the order"));
                    };
                    self.delete(&low, &high, tag)?;
                }
                Ok(())
            }
        }
    }

    /// A pending record of `writer` folded at `fold` that its entry placed at `seq` as `ops`:
    /// what it inserted and took out takes the entry's tags, as the record placed there would
    /// have, its overrides and own-authored-delete marks are placed at `seq`, and the marks it
    /// claimed are an entry's. Its placements stand where the fold put them, which is where the
    /// head put them.
    pub fn promote(
        &mut self,
        ops: &[(u32, &OpForm)],
        writer: Writer,
        fold: u64,
        seq: u64,
    ) -> Result<(), Error> {
        for &(index, op) in ops {
            let tag = Tag::new(seq, index);
            match op {
                OpForm::Mark(mark) => {
                    let (low, high) = self.ends(&mark.interval.first, &mark.interval.last)?;
                    let to = high.visible + u64::from(high.run.visible());
                    if let Some(rich) = &mut self.rich {
                        rich.release(&self.order, (low.visible, to), &mark.key, fold)?;
                    }
                }
                OpForm::Text(TextOp::Insert { first, text, .. }) => {
                    let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                    self.placed(*first, len, fold, tag)?;
                }
                OpForm::Text(TextOp::Delete(interval)) => self.taken(interval, fold, tag)?,
                _ => {}
            }
        }
        for held in self.overrides.take_at(writer, fold) {
            let spot = self
                .order
                .locate(&held.first)?
                .ok_or_else(|| Error::mismatch("an override the overlay does not hold"))?;
            self.overrides.push(Override {
                placed: spot.run.placed,
                ..held
            });
        }
        for mark in self.marks.take_at(writer, fold) {
            let (low, high) = self.ends(&mark.first, &mark.last)?;
            let aliases = self.order.aliases.clone();
            self.order
                .update(low.total, high.total + 1, &mut |run: &mut Run| {
                    if let Some(branch) = run
                        .extra
                        .as_mut()
                        .and_then(|extra| Arc::make_mut(extra).branched())
                    {
                        for authored in &mut branch.authored {
                            if aliases.of(authored.0) == writer && authored.1 == fold {
                                authored.1 = seq;
                            }
                        }
                    }
                    run.settle();
                })?;
            self.marks.push(Mark { seq, ..mark });
        }
        Ok(())
    }

    /// The `len` items from `first`, which the fold at `fold` placed, placed at `tag`.
    fn placed(&mut self, first: Id, len: u32, fold: u64, tag: Tag) -> Result<(), Error> {
        let mut left = len;
        let mut id = first;
        while left > 0 {
            let spot = self
                .order
                .locate(&id)?
                .ok_or_else(|| Error::mismatch("a promoted item the overlay does not hold"))?;
            let piece = (spot.run.len - spot.offset).min(left);
            if spot.run.tag(spot.offset).seq != fold {
                return Err(Error::mismatch("a promoted item its fold did not place"));
            }
            self.order.update(
                spot.total,
                spot.total + u64::from(piece),
                &mut |run: &mut Run| {
                    run.placed = tag;
                    run.stride = false;
                },
            )?;
            id = id.add(piece);
            left -= piece;
        }
        Ok(())
    }

    /// The items in `interval` the fold at `fold` took out, taken out at `tag`.
    fn taken(&mut self, interval: &Interval, fold: u64, tag: Tag) -> Result<(), Error> {
        let (low, high) = self.ends(&interval.first, &interval.last)?;
        let end = high.total + 1;
        let mut stretches: Vec<(u64, u64)> = Vec::new();
        let mut at = low.total;
        while at < end {
            let spot = self
                .order
                .seek(at)?
                .ok_or_else(|| Error::mismatch("a taken item past the order"))?;
            let stop = (at + u64::from(spot.run.len - spot.offset)).min(end);
            let mut take = |from: u64, to: u64| match stretches.last_mut() {
                Some((_, last)) if *last == from => *last = to,
                _ => stretches.push((from, to)),
            };
            let folded = |position: u64| {
                let offset = spot.offset + u32::try_from(position - at).unwrap_or(u32::MAX);
                spot.run
                    .deleted_at(offset)
                    .is_some_and(|deleted| deleted.seq == fold)
            };
            if spot.run.slope == 0 {
                if folded(at) {
                    take(at, stop);
                }
            } else {
                for position in (at..stop).filter(|position| folded(*position)) {
                    take(position, position + 1);
                }
            }
            at = stop;
        }
        for (from, to) in stretches {
            self.order.update(from, to, &mut |run: &mut Run| {
                run.deleted = Some(tag);
                run.slope = 0;
                run.settle();
            })?;
        }
        Ok(())
    }

    fn ends(&self, first: &Id, last: &Id) -> Result<(Spot, Spot), Error> {
        Lane::ends(&self.order, first, last)
    }

    /// Take out the items from `low` through `high`, two reads of this version.
    fn delete(&mut self, low: &Spot, high: &Spot, tag: Tag) -> Result<(u64, u64), Error> {
        let (from, to) = Lane::ranks(low, high)?;
        let left = match &mut self.rich {
            Some(rich) => rich.removing(&self.order, from, to)?,
            None => Vec::new(),
        };
        self.lane().take(low, high, tag, false)?;
        if let Some(rich) = &mut self.rich {
            rich.removed(&self.order, &left)?;
        }
        self.content.remove(from, to);
        self.stretches.mark(from, to - from, 0);
        Ok((from, to - from))
    }

    /// Mark the visible scalars `interval` names with `value` under `key`, as a fold with its
    /// `claim` (`Marks::assign`).
    fn mark(
        &mut self,
        interval: &Interval,
        key: &str,
        value: Option<&Value>,
        claim: u64,
    ) -> Result<(), Error> {
        let (low, high) = self.ends(&interval.first, &interval.last)?;
        if !low.run.visible() || !high.run.visible() || high.visible < low.visible {
            return Err(Error::mismatch("a mark interval whose ends do not render"));
        }
        let rich = self
            .rich
            .as_mut()
            .ok_or_else(|| Error::mismatch("a mark on a plain text"))?;
        rich.assign(
            &self.order,
            (low.visible, high.visible + 1),
            key,
            value,
            claim,
        )
    }

    /// An entry's mark: the scalars between its ends that were placed before it and still
    /// render, but where an unsequenced record folded on after it claimed the key.
    fn marked(&mut self, op: &MarkOp, tag: Tag) -> Result<(), Error> {
        let (low, high) = self.ends(&op.interval.first, &op.interval.last)?;
        if !Lane::renders(&low, tag) || !Lane::renders(&high, tag) || high.total < low.total {
            return Err(Error::mismatch("a mark interval whose ends do not render"));
        }
        let covered = Lane::placed_before(&self.order, &low, &high, tag)?;
        let rich = self
            .rich
            .as_mut()
            .ok_or_else(|| Error::mismatch("a mark on a plain text"))?;
        for range in covered {
            rich.assign(&self.order, range, &op.key, op.value.as_ref(), 0)?;
        }
        Ok(())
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
                return Err(Error::mismatch("an edit a text does not take"));
            }
        };
        match edit {
            TextEdit::Insert { left, first, text } => {
                let frame = self.lane().frame(placing)?;
                let left = match left {
                    Some(id) => Some(
                        self.order
                            .locate(id)?
                            .ok_or_else(|| Error::mismatch("an origin the order does not hold"))?,
                    ),
                    None => None,
                };
                self.insert(&frame, left, *first, text, placing, op)
            }
            TextEdit::Delete(range) => {
                let ends = self.ends(&range.first, &range.last)?;
                self.select(range, ends, placing, op)
            }
        }
    }

    fn lane(&mut self) -> Lane<'_> {
        Lane {
            order: &mut self.order,
            overrides: &mut self.overrides,
            marks: &mut self.marks,
        }
    }

    /// Place an insert whose left origin stands at `left`: the cursor a read of this version
    /// took, which integration and the insert both work from.
    fn insert(
        &mut self,
        frame: &Frame,
        left: Option<Spot>,
        first: Id,
        text: &str,
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        let placement = self.lane().integrate(frame, left.as_ref(), placing)?;
        let tag = Tag::new(placing.seq, *op);
        *op += 1;
        let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        let canon = placement.cursor.as_ref().map(Spot::id);
        let run = Run::new(first, len, canon, placement.depth, tag);
        let cut = match &mut self.rich {
            Some(rich) => rich.inserting(placement.rank)?,
            None => Vec::new(),
        };
        self.lane()
            .insert(&placement, run, left.map(|spot| spot.id()), placing)?;
        if let Some(rich) = &mut self.rich {
            rich.inserted(&self.order, placement.rank, u64::from(len), cut)?;
        }
        self.content.insert(placement.rank, text);
        self.stretches.mark(placement.rank, 0, u64::from(len));
        Ok(vec![Placed {
            #[cfg(feature = "bench")]
            visits: placement.visits,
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
        let frame = self.lane().frame(placing)?;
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
            let claim = if placing.seq >= FOLD { placing.seq } else { 0 };
            self.mark(&interval, &edit.key, edit.value.as_ref(), claim)?;
            out.push(Placed {
                #[cfg(feature = "bench")]
                visits: 0,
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
        let (intervals, passed) = self.lane().select(range, &ends, placing)?;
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
                #[cfg(feature = "bench")]
                visits: 0,
                op: OpForm::Text(TextOp::Delete(interval)),
                rank,
                len,
            });
        }
        Ok(out)
    }

    /// Resolve a record's positional changes on this `B` (its writer's branch at `base`, its
    /// in-flight records folded), applying each as it goes: the record's edits.
    pub fn resolve(
        &mut self,
        changes: Vec<Change>,
        placing: &Placing,
        mint: &mut Mint,
    ) -> Result<Vec<EditForm>, Error> {
        let mut out = Vec::with_capacity(changes.len());
        let mut op = 0u32;
        for (index, change) in (0u32..).zip(changes) {
            out.extend(self.resolve_one(index, change, placing, mint, &mut op)?);
        }
        Ok(out)
    }

    /// Resolve the record's `index`-th change, numbering its ops on from `op`: an insert's text
    /// moves into its edit.
    pub fn resolve_one(
        &mut self,
        index: u32,
        change: Change,
        placing: &Placing,
        mint: &mut Mint,
        op: &mut u32,
    ) -> Result<Option<EditForm>, Error> {
        match change {
            Change::Insert { rank, text } => {
                if text.is_empty() {
                    return Ok(None);
                }
                let frame = self.lane().frame(placing)?;
                let spot = Resolve {
                    order: &self.order,
                    writer: placing.writer,
                    base: placing.base,
                }
                .gap(u64::from(rank))?;
                let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                let first = mint.take(len);
                let left = spot.as_ref().map(Spot::id);
                self.insert(&frame, spot, first, &text, placing, op)?;
                Ok(Some(EditForm::Text(TextEdit::Insert { left, first, text })))
            }
            Change::Delete { rank, len } => {
                if len == 0 {
                    return Ok(None);
                }
                let ends = Resolve {
                    order: &self.order,
                    writer: placing.writer,
                    base: placing.base,
                }
                .range(u64::from(rank), u64::from(len))?;
                let range = Range {
                    first: ends.0.id(),
                    last: ends.1.id(),
                    frame: index,
                };
                self.select(&range, ends, placing, op)?;
                Ok(Some(EditForm::Text(TextEdit::Delete(range))))
            }
            Change::Mark {
                from,
                to,
                key,
                value,
                ..
            } if self.rich.is_some() => {
                if to <= from {
                    return Ok(None);
                }
                let ends = Resolve {
                    order: &self.order,
                    writer: placing.writer,
                    base: placing.base,
                }
                .range(u64::from(from), u64::from(to - from))?;
                let edit = MarkEdit {
                    range: Range {
                        first: ends.0.id(),
                        last: ends.1.id(),
                        frame: index,
                    },
                    key,
                    value,
                };
                self.marking(&edit, &ends, placing, op)?;
                Ok(Some(EditForm::Mark(edit)))
            }
            _ => Err(Error::invalid("a change a text does not take")),
        }
    }
}

impl TextEdit {
    pub const INSERT: u8 = 0x01;
    pub const DELETE: u8 = 0x02;

    /// `0x01 opt(left) first lp(utf8)` or `0x02 range`.
    pub fn write(&self, out: &mut value::Writer, ids: &mut Writers) {
        match self {
            Self::Insert { left, first, text } => {
                out.byte(Self::INSERT);
                ids.opt_id(out, left.as_ref());
                ids.id(out, first);
                out.str(text);
            }
            Self::Delete(range) => {
                out.byte(Self::DELETE);
                range.write(out, ids);
            }
        }
    }

    pub fn read(
        tag: u8,
        reader: &mut value::Reader<'_>,
        ids: &mut Writers,
    ) -> Result<Self, value::Refusal> {
        if tag == Self::INSERT {
            Ok(Self::Insert {
                left: ids.read_opt_id(reader)?,
                first: ids.read_id(reader)?,
                text: reader.str()?,
            })
        } else {
            Ok(Self::Delete(Range::read(reader, ids)?))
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
    pub fn write(&self, out: &mut value::Writer, ids: &mut Writers) {
        match self {
            Self::Insert { left, first, text } => {
                out.byte(TextEdit::INSERT);
                ids.opt_id(out, left.as_ref());
                ids.id(out, first);
                out.str(text);
            }
            Self::Delete(interval) => {
                out.byte(TextEdit::DELETE);
                interval.write(out, ids);
            }
        }
    }

    pub fn read(
        tag: u8,
        reader: &mut value::Reader<'_>,
        ids: &mut Writers,
    ) -> Result<Self, value::Refusal> {
        if tag == TextEdit::INSERT {
            Ok(Self::Insert {
                left: ids.read_opt_id(reader)?,
                first: ids.read_id(reader)?,
                text: reader.str()?,
            })
        } else {
            Ok(Self::Delete(Interval::read(reader, ids)?))
        }
    }
}

impl Text {
    /// The heap the text holds beside its own size, as the structures it is made of count it:
    /// its order, its chunks of text, and, once persisted, the leaves of its view with a copy of
    /// the text each holds.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        let bytes = usize::try_from(self.content.bytes()).unwrap_or(usize::MAX);
        let view = if self.view.leaves() > 0 { bytes } else { 0 };
        self.order.heap()
            + self.content.heap()
            + self.view.heap(ARC + ID + 7)
            + view
            + self.overrides.heap()
            + self.marks.heap()
            + self.stretches.heap()
            + self.rich.as_ref().map_or_default(Marks::heap)
    }
}

impl super::inline::Trees for Text {
    fn content(&mut self, limit: u64) -> Result<u64, Error> {
        self.projected(None)?;
        let mut total = self.order.content(limit);
        if total <= limit {
            total += self.view.content(limit - total)?;
        }
        if let (true, Some(rich)) = (total <= limit, &self.rich) {
            total += rich.view.content(limit - total)?;
        }
        if let (true, Some(rich)) = (total <= limit, &self.rich) {
            total += rich.starts.content(limit - total)?;
        }
        Ok(total)
    }

    fn forget(&mut self, mut into: Option<&mut dyn Nodes>) -> Result<(), Error> {
        self.order
            .forget(into.as_mut().map(|into| &mut **into as &mut dyn Nodes))?;
        self.view
            .forget(into.as_mut().map(|into| &mut **into as &mut dyn Nodes))?;
        if let Some(rich) = &mut self.rich {
            rich.view
                .forget(into.as_mut().map(|into| &mut **into as &mut dyn Nodes))?;
            rich.starts.forget(into)?;
        }
        Ok(())
    }
}

/// A sequence's overrides and own-authored-delete marks, as a store keeps them beside its tops,
/// their writers and ids one message's ([`Writers`]).
pub fn write_lists((overrides, marks): (&Held<Override>, &Held<Mark>), out: &mut value::Writer) {
    let mut ids = Writers::default();
    out.count(overrides.iter().count());
    for held in overrides.iter() {
        ids.writer(out, &held.writer);
        ids.id(out, &held.first);
        let after = match held.under {
            super::tag::Under::Start => None,
            super::tag::Under::After(id) => Some(id),
        };
        ids.opt_id(out, after.as_ref());
        held.placed.write(out);
        out.u64(held.pin);
    }
    out.count(marks.iter().count());
    for mark in marks.iter() {
        ids.writer(out, &mark.writer);
        out.u64(mark.seq);
        ids.id(out, &mark.first);
        ids.id(out, &mark.last);
    }
}

/// A version's own runs (`Order::own`), their writers and ids one message's.
pub fn write_own(own: &Held<Own>, out: &mut value::Writer) {
    let mut ids = Writers::default();
    out.count(own.len());
    for held in own.iter() {
        ids.writer(out, &held.writer);
        out.u64(held.seq);
        ids.id(out, &held.first);
        out.u32(held.len);
    }
}

/// The own runs [`write_own`] wrote.
pub fn read_own(reader: &mut value::Reader<'_>) -> Result<Held<Own>, value::Refusal> {
    let mut ids = Writers::default();
    let count = reader.count()?;
    let mut own = Vec::with_capacity(count.min(reader.rest().len()));
    for _ in 0..count {
        own.push(Own {
            writer: ids.read_writer(reader)?,
            seq: reader.u64()?,
            first: ids.read_id(reader)?,
            len: reader.u32()?,
        });
    }
    Ok(own.into_iter().collect())
}

/// The overrides and marks [`write_lists`] wrote.
pub fn read_lists(reader: &mut value::Reader<'_>) -> Result<Lists, value::Refusal> {
    let mut ids = Writers::default();
    let count = reader.count()?;
    let mut overrides = Vec::with_capacity(count.min(reader.rest().len()));
    for _ in 0..count {
        overrides.push(Override {
            writer: ids.read_writer(reader)?,
            first: ids.read_id(reader)?,
            under: ids
                .read_opt_id(reader)?
                .map_or(super::tag::Under::Start, super::tag::Under::After),
            placed: Tag::read(reader)?,
            pin: reader.u64()?,
        });
    }
    let count = reader.count()?;
    let mut marks = Vec::with_capacity(count.min(reader.rest().len()));
    for _ in 0..count {
        marks.push(Mark {
            writer: ids.read_writer(reader)?,
            seq: reader.u64()?,
            first: ids.read_id(reader)?,
            last: ids.read_id(reader)?,
        });
    }
    Ok((overrides.into_iter().collect(), marks.into_iter().collect()))
}
