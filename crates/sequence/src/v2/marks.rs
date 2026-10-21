//! Rich text marks (docs/laws/conflicts.md, Marks): a mark is a framed range of the text with a key
//! and a value; at the head one op per interval, each an assignment over the visible scalars it
//! covers.
//!
//! The mark view tree holds the maximal stretches of one key and value that render: leaves
//! `0x0A ‖ scalar(first) ‖ scalar(last) ‖ u64(len) ‖ lp(key) ‖ val(value)` keyed
//! `scalar(first) ‖ lp(key)`, ordered by the visible rank they start at, then by key. A leaf's
//! weight is how far past the stretch before it its stretch starts, so the weight before a leaf
//! places it, and each item carries how far its stretches reach (`View::stab`): the view is an
//! interval tree its pages persist. A change finds the stretches it meets by one stab of the view,
//! which reads the pages on the paths to them and the items it steps over, never every stretch or
//! every key, and no rank is read off the order; it lifts their leaves, moves the first leaf past
//! it by the scalars it adds or takes out, and lands the stretches it leaves at their (rank, key)
//! place, so the view changes O(h) pages a stretch.
//!
//! A replica's own unsequenced record folds its marks on with a claim (its fold seq) beside each
//! key it assigned, `0x0B ‖ scalar(first) ‖ scalar(last) ‖ u64(len) ‖ lp(key) ‖ u64(claim) ‖
//! opt(value)`, a
//! retraction too: a canonical entry applied after it is earlier in canonical order, so its
//! assignment leaves a claimed scalar as the record set it, and the claim is released once the
//! record's own entry lands. Only a device's overlay holds claims.

use std::sync::Arc;

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::digest::{Grammar, CLAIM, MARK};
use crate::error::Error;
use crate::id::{Id, ID};
use crate::shared::ARC;
use crate::values::Values;

use super::codec;
use super::order::Order;
use super::resolve::{Interval, Range};
use super::store::Nodes;
use super::store::Tree;
use super::view::{Leaf, View};

/// Where a leaf's key starts in its bytes: after its tag, its two scalars and its length.
const KEYED: usize = 9 + 2 * ID;

/// `0x03 range lp(key) opt(value)`: the scalars its author marked.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkEdit {
    pub range: Range,
    pub key: String,
    pub value: Option<Value>,
}

/// A mark as it renders: its scalars `from..to`, its key and its value.
pub type Rendered = (u64, u64, String, Value);

/// `0x03 interval lp(key) opt(value)`: one head interval of a mark.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkOp {
    pub interval: Interval,
    pub key: String,
    pub value: Option<Value>,
}

impl MarkEdit {
    pub const TAG: u8 = 0x03;

    pub fn write(&self, out: &mut Bytes) {
        out.byte(Self::TAG);
        self.range.write(out);
        out.str(&self.key);
        codec::opt_value(out, self.value.as_ref());
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            range: Range::read(reader)?,
            key: reader.str()?,
            value: codec::read_opt_value(reader)?,
        })
    }
}

impl MarkOp {
    pub fn write(&self, out: &mut Bytes) {
        out.byte(MarkEdit::TAG);
        self.interval.write(out);
        out.str(&self.key);
        codec::opt_value(out, self.value.as_ref());
    }

    pub fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            interval: Interval::read(reader)?,
            key: reader.str()?,
            value: codec::read_opt_value(reader)?,
        })
    }
}

/// What one key holds at a scalar: the value it renders, none when it is retracted, and the fold
/// seq of the unsequenced record that assigned it, 0 when an entry did.
#[derive(Clone, Debug)]
struct Assigned {
    value: Option<Arc<Value>>,
    claim: u64,
}

impl Assigned {
    fn same(&self, other: &Self) -> bool {
        self.claim == other.claim && same(self.value.as_deref(), other.value.as_deref())
    }
}

fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => Values::same(left, right),
        _ => false,
    }
}

/// A stretch: visible ranks `from..to` holding `held` under its key.
#[derive(Clone, Debug)]
pub struct Stretch {
    from: u64,
    to: u64,
    held: Assigned,
}

/// A key's stretches a change rewrites, by visible rank: each `from..to` and what it holds, if
/// anything.
type Piece = (u64, u64, Option<Assigned>);

/// A key's stretches an insert cuts, or a removal leaves, to land once the order holds the change.
pub type Landing = Vec<(String, Vec<Stretch>)>;

/// Leaves `from..to` of the view and the leaves replacing them, each with the rank it starts at.
type Edit = (u64, u64, Vec<(u64, Leaf)>);

/// A stretch a change meets: its leaf's index in the view, its key and its ranks.
struct Found {
    index: u64,
    key: String,
    stretch: Stretch,
}

/// A text's marks: the mark view over their stretches.
#[derive(Clone)]
pub struct Marks {
    pub view: View,
    /// Whether every page of the view is read: what a render reads (`read`).
    whole: bool,
}

impl std::fmt::Debug for Marks {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Marks")
            .field("stretches", &self.view.leaves())
            .finish_non_exhaustive()
    }
}

impl Marks {
    #[must_use]
    pub const fn new(container: u32) -> Self {
        Self {
            view: View::of(container, Tree::Marks),
            whole: true,
        }
    }

    /// The heap the marks hold beside their own size: for each stretch its leaf in the view with
    /// its name, its bytes and its value.
    #[must_use]
    pub fn heap(&self) -> usize {
        self.view.heap(ARC + 3 * ID)
    }

    /// The marks a version's mark view holds; `whole` when every page of it is read.
    #[must_use]
    pub const fn open(view: View, whole: bool) -> Self {
        Self { view, whole }
    }

    /// Whether every page of its view is read, so no walk of it steps onto a page not read.
    #[must_use]
    pub const fn whole(&self) -> bool {
        self.whole
    }

    /// Read every page of its view: what a render reads.
    pub fn read(&mut self, nodes: &dyn Nodes) -> Result<(), Error> {
        self.view.read(nodes)?;
        self.whole = true;
        Ok(())
    }

    /// The key a leaf names.
    fn key(leaf: &Leaf) -> Result<&str, Error> {
        let bytes = leaf.bytes();
        let len = bytes
            .get(KEYED..KEYED + 4)
            .and_then(|len| <[u8; 4]>::try_from(len).ok())
            .map(u32::from_be_bytes)
            .ok_or_else(|| Error::mismatch("a mark leaf with no key"))?;
        bytes
            .get(KEYED + 4..KEYED + 4 + len as usize)
            .and_then(|key| std::str::from_utf8(key).ok())
            .ok_or_else(|| Error::mismatch("a mark leaf with no key"))
    }

    /// What a leaf's stretch holds: a value, or (a claimed leaf) a value or none, and its claim.
    fn held(leaf: &Leaf) -> Result<Assigned, Error> {
        let value = match leaf.data() {
            Some(data) => Some(Arc::new(Value::decode(data).map_err(Error::Decode)?)),
            None => None,
        };
        let claim = if leaf.bytes().first() == Some(&CLAIM) {
            let len = Self::key(leaf)?.len();
            leaf.bytes()
                .get(KEYED + 4 + len..KEYED + 12 + len)
                .and_then(|claim| <[u8; 8]>::try_from(claim).ok())
                .map(u64::from_be_bytes)
                .ok_or_else(|| Error::mismatch("a claimed mark leaf with no claim"))?
        } else {
            0
        };
        if claim == 0 && value.is_none() {
            return Err(Error::mismatch("a mark leaf with no value"));
        }
        Ok(Assigned { value, claim })
    }

    /// `key`'s leaf for `stretch`, its weight none yet (`put`).
    fn leaf(order: &Order, key: &str, stretch: &Stretch) -> Result<Leaf, Error> {
        let at = |rank: u64| -> Result<Id, Error> {
            Ok(order
                .seek_visible(rank)?
                .ok_or_else(|| Error::mismatch("a stretch past the text"))?
                .id())
        };
        let first = at(stretch.from)?;
        let last = at(stretch.to - 1)?;
        let len = (stretch.to - stretch.from).to_be_bytes();
        let mut name = Grammar::default();
        name.id(&first).lp(key.as_bytes());
        let mut bytes = Grammar::default();
        let held = &stretch.held;
        if held.claim == 0 {
            bytes
                .byte(MARK)
                .id(&first)
                .id(&last)
                .raw(&len)
                .lp(key.as_bytes());
        } else {
            bytes
                .byte(CLAIM)
                .id(&first)
                .id(&last)
                .raw(&len)
                .lp(key.as_bytes())
                .raw(&held.claim.to_be_bytes())
                .byte(u8::from(held.value.is_some()));
        }
        let data = held.value.as_ref().map(|value| value.encode());
        if let Some(data) = &data {
            bytes.raw(&Values::hash(data));
        }
        Ok(Leaf::new(&name.0, &bytes.0, 0, data.as_deref()))
    }

    /// The stretches meeting visible ranks `low..high`, `key`'s alone when given, in the view's
    /// order: one stab of it, which decodes only the leaves it keeps.
    fn meeting(&self, low: u64, high: u64, key: Option<&str>) -> Result<Vec<Found>, Error> {
        let name = key.map(|key| {
            let mut name = Grammar::default();
            name.lp(key.as_bytes());
            name.0
        });
        let mut keep = |leaf: &Leaf| {
            name.as_ref()
                .is_none_or(|name| leaf.key().get(ID..) == Some(&name[..]))
        };
        self.view
            .stab((low, high), &mut keep)?
            .into_iter()
            .map(|(index, start, leaf)| {
                Ok(Found {
                    index,
                    key: Self::key(&leaf)?.to_owned(),
                    stretch: Stretch {
                        from: start,
                        to: start + View::extent(Tree::Marks, &leaf),
                        held: Self::held(&leaf)?,
                    },
                })
            })
            .collect()
    }

    /// `key`'s stretches meeting visible ranks `low..high`, in rank order.
    fn touching(&self, key: &str, low: u64, high: u64) -> Result<Vec<Found>, Error> {
        self.meeting(low, high, Some(key))
    }

    /// Where leaf `at` starts: the weight before it and its own; past the last leaf, where the
    /// last starts.
    fn start(&self, at: u64) -> Result<u64, Error> {
        Ok(match self.view.leaf(at)? {
            Some((before, leaf)) => before + leaf.weight,
            None => self.view.weight(),
        })
    }

    /// Leaves `from..to` replaced by `leaves`, each with the rank it starts at, in order: each
    /// weighed from the one before it, and the leaf after them weighed again from the last, so
    /// every other leaf keeps where it starts.
    fn put(&mut self, from: u64, to: u64, leaves: Vec<(u64, Leaf)>) -> Result<(), Error> {
        let mut last = if from == 0 { 0 } else { self.start(from - 1)? };
        let mut placed = Vec::with_capacity(leaves.len() + 1);
        for (start, mut leaf) in leaves {
            leaf.weight = start
                .checked_sub(last)
                .ok_or_else(|| Error::mismatch("a mark landing before the one ahead of it"))?;
            last = start;
            placed.push(leaf);
        }
        let mut end = to;
        if let Some((before, mut next)) = self.view.leaf(to)? {
            let weight = (before + next.weight)
                .checked_sub(last)
                .ok_or_else(|| Error::mismatch("a mark landing past the one after it"))?;
            if weight != next.weight {
                next.weight = weight;
                placed.push(next);
                end += 1;
            }
        }
        self.view.replace(from, end, placed)
    }

    /// Take the leaves of `lifted` out of the view and land `landed`, each with the rank it starts
    /// at, at its (rank, key) place: each run of neighbouring changes is one replace, the last
    /// first, so a stretch landing where one left rewrites its pages once.
    fn change(&mut self, lifted: &[Found], landed: Vec<(u64, Leaf)>) -> Result<(), Error> {
        let mut edits: Vec<Edit> = lifted
            .iter()
            .map(|found| (found.index, found.index + 1, Vec::new()))
            .collect();
        for (start, leaf) in landed {
            let at = self.view.place(start, leaf.key())?;
            edits.push((at, at, vec![(start, leaf)]));
        }
        edits.sort_by(|a, b| {
            (a.0, a.1)
                .cmp(&(b.0, b.1))
                .then_with(|| match (a.2.first(), b.2.first()) {
                    (Some(a), Some(b)) => (a.0, a.1.key()).cmp(&(b.0, b.1.key())),
                    _ => std::cmp::Ordering::Equal,
                })
        });
        let mut runs: Vec<Edit> = Vec::new();
        for (from, to, leaves) in edits {
            match runs.last_mut() {
                Some(run) if from <= run.1 => {
                    run.1 = run.1.max(to);
                    run.2.extend(leaves);
                }
                _ => runs.push((from, to, leaves)),
            }
        }
        for (from, to, leaves) in runs.into_iter().rev() {
            self.put(from, to, leaves)?;
        }
        Ok(())
    }

    /// The stretches starting at visible rank `at` or past it move by `by` scalars, the first of
    /// them weighed again: none starts within `by` of `at` when it is negative.
    fn shift(&mut self, at: u64, by: i64) -> Result<(), Error> {
        let found = match at.checked_sub(1) {
            None => self.view.leaf(0)?.map(|(_, leaf)| (0, leaf)),
            Some(before) => self
                .view
                .locate(before)?
                .map(|(index, _, leaf)| (index, leaf)),
        };
        let Some((index, mut leaf)) = found else {
            return Ok(());
        };
        leaf.weight = leaf
            .weight
            .checked_add_signed(by)
            .ok_or_else(|| Error::mismatch("a mark moved before the one ahead of it"))?;
        self.view.replace(index, index + 1, vec![leaf])
    }

    /// `pieces` in rank order with neighbours holding the same joined, the empty ones left out.
    fn stretches(mut pieces: Vec<Piece>) -> Vec<Stretch> {
        pieces.sort_by_key(|piece| piece.0);
        let mut joined: Vec<Piece> = Vec::new();
        for piece in pieces {
            if piece.1 <= piece.0 {
                continue;
            }
            match joined.last_mut() {
                Some(last)
                    if last.1 == piece.0
                        && match (&last.2, &piece.2) {
                            (None, None) => true,
                            (Some(a), Some(b)) => a.same(b),
                            _ => false,
                        } =>
                {
                    last.1 = piece.1;
                }
                _ => joined.push(piece),
            }
        }
        joined
            .into_iter()
            .filter_map(|(from, to, held)| held.map(|held| Stretch { from, to, held }))
            .collect()
    }

    /// The leaves of `landing`'s stretches, each with the rank it starts at.
    fn leaves(order: &Order, landing: &Landing) -> Result<Vec<(u64, Leaf)>, Error> {
        let mut out = Vec::new();
        for (key, stretches) in landing {
            for stretch in stretches {
                out.push((stretch.from, Self::leaf(order, key, stretch)?));
            }
        }
        Ok(out)
    }

    /// `key`'s stretches meeting visible ranks `from..to`, each cut to them.
    fn within(&self, key: &str, (from, to): (u64, u64)) -> Result<Vec<Stretch>, Error> {
        Ok(self
            .touching(key, from, to)?
            .into_iter()
            .map(|found| Stretch {
                from: found.stretch.from.max(from),
                to: found.stretch.to.min(to),
                held: found.stretch.held,
            })
            .collect())
    }

    /// `found`'s stretches by key, in key order.
    fn keyed(found: Vec<Found>, each: &mut dyn FnMut(Stretch) -> Vec<Piece>) -> Landing {
        let mut keyed: std::collections::BTreeMap<String, Vec<Piece>> =
            std::collections::BTreeMap::new();
        for found in found {
            keyed
                .entry(found.key)
                .or_default()
                .extend(each(found.stretch));
        }
        keyed
            .into_iter()
            .map(|(key, pieces)| (key, Self::stretches(pieces)))
            .collect()
    }

    /// Before scalars are inserted at visible rank `rank`: each stretch the insert
    /// lands strictly inside leaves the view, for `inserted` to land its halves. Answers them.
    pub fn inserting(&mut self, rank: u64) -> Result<Landing, Error> {
        if rank == 0 {
            return Ok(Vec::new());
        }
        let mut found = self.meeting(rank - 1, rank, None)?;
        found.retain(|found| found.stretch.to > rank);
        self.change(&found, Vec::new())?;
        Ok(found
            .into_iter()
            .map(|found| (found.key, vec![found.stretch]))
            .collect())
    }

    /// `len` scalars inserted at visible rank `rank`, unmarked: the stretches past them move
    /// along, and `cut`, the stretches `inserting` lifted, land again split around them.
    pub fn inserted(
        &mut self,
        order: &Order,
        rank: u64,
        len: u64,
        cut: Landing,
    ) -> Result<(), Error> {
        self.shift(rank, i64::try_from(len).unwrap_or(i64::MAX))?;
        let halves: Landing = cut
            .into_iter()
            .map(|(key, stretches)| {
                let mut halves = Vec::with_capacity(2 * stretches.len());
                for stretch in stretches {
                    halves.push(Stretch {
                        from: stretch.from,
                        to: rank,
                        held: stretch.held.clone(),
                    });
                    halves.push(Stretch {
                        from: rank + len,
                        to: stretch.to + len,
                        held: stretch.held,
                    });
                }
                (key, halves)
            })
            .collect();
        let leaves = Self::leaves(order, &halves)?;
        self.change(&[], leaves)
    }

    /// Before visible ranks `from..to` are taken out: the stretches they touch, or
    /// that touch them, leave the view, and those past them move back. Answers what is left of
    /// those that left, for `removed` to land.
    pub fn removing(&mut self, from: u64, to: u64) -> Result<Landing, Error> {
        let gone = to - from;
        let found = self.meeting(from.saturating_sub(1), to + 1, None)?;
        self.change(&found, Vec::new())?;
        self.shift(to, -i64::try_from(gone).unwrap_or(i64::MAX))?;
        Ok(Self::keyed(found, &mut |stretch| {
            let mut pieces = vec![(
                stretch.from,
                stretch.to.min(from),
                Some(stretch.held.clone()),
            )];
            if stretch.to > to {
                pieces.push((
                    stretch.from.max(to) - gone,
                    stretch.to - gone,
                    Some(stretch.held),
                ));
            }
            pieces
        }))
    }

    /// Visible ranks taken out, the order already without them: `left` lands.
    pub fn removed(&mut self, order: &Order, left: &Landing) -> Result<(), Error> {
        let leaves = Self::leaves(order, left)?;
        self.change(&[], leaves)
    }

    /// Visible ranks `from..to` of `order` take `value` under `key` (none retracts it): by an
    /// entry (`claim` 0) where no unsequenced record's claim stands, else as record `claim`'s
    /// fold, claimed.
    pub fn assign(
        &mut self,
        order: &Order,
        (from, to): (u64, u64),
        key: &str,
        value: Option<&Value>,
        claim: u64,
    ) -> Result<(), Error> {
        let value = value.map(|value| Arc::new(value.clone()));
        if claim != 0 {
            return self.set(order, (from, to), key, Some(&Assigned { value, claim }));
        }
        let held = value.map(|value| Assigned {
            value: Some(value),
            claim: 0,
        });
        for (low, high) in self.unclaimed((from, to), key)? {
            self.set(order, (low, high), key, held.as_ref())?;
        }
        Ok(())
    }

    /// Record `claim`'s entry landed: what it claimed under `key` in visible ranks `from..to` is
    /// an entry's.
    pub fn release(
        &mut self,
        order: &Order,
        (from, to): (u64, u64),
        key: &str,
        claim: u64,
    ) -> Result<(), Error> {
        let mut claimed: Vec<(u64, u64, Option<Arc<Value>>)> = Vec::new();
        for stretch in self.within(key, (from, to))? {
            if stretch.held.claim != claim {
                continue;
            }
            match claimed.last_mut() {
                Some((_, last, value))
                    if *last == stretch.from
                        && same(value.as_deref(), stretch.held.value.as_deref()) =>
                {
                    *last = stretch.to;
                }
                _ => claimed.push((stretch.from, stretch.to, stretch.held.value)),
            }
        }
        for (low, high, value) in claimed {
            let held = value.map(|value| Assigned {
                value: Some(value),
                claim: 0,
            });
            self.set(order, (low, high), key, held.as_ref())?;
        }
        Ok(())
    }

    /// The parts of visible ranks `from..to` where no claim stands under `key`.
    fn unclaimed(&self, (from, to): (u64, u64), key: &str) -> Result<Vec<(u64, u64)>, Error> {
        let mut out = Vec::new();
        let mut at = from;
        for stretch in self.within(key, (from, to))? {
            if stretch.held.claim == 0 {
                continue;
            }
            if stretch.from > at {
                out.push((at, stretch.from));
            }
            at = stretch.to;
        }
        if at < to {
            out.push((at, to));
        }
        Ok(out)
    }

    /// Visible ranks `from..to` of `order` hold `held` under `key` (nothing when none).
    fn set(
        &mut self,
        order: &Order,
        (from, to): (u64, u64),
        key: &str,
        held: Option<&Assigned>,
    ) -> Result<(), Error> {
        if from >= to {
            return Ok(());
        }
        let touched = self.touching(key, from.saturating_sub(1), to + 1)?;
        let mut pieces = Vec::with_capacity(1 + 2 * touched.len());
        pieces.push((from, to, held.cloned()));
        for found in &touched {
            let stretch = &found.stretch;
            pieces.push((
                stretch.from,
                stretch.to.min(from),
                Some(stretch.held.clone()),
            ));
            pieces.push((stretch.from.max(to), stretch.to, Some(stretch.held.clone())));
        }
        let landing = vec![(key.to_owned(), Self::stretches(pieces))];
        let leaves = Self::leaves(order, &landing)?;
        self.change(&touched, leaves)
    }

    /// The marks as they render: each stretch as `(from, to, key, value)`, ordered by `from`,
    /// then key, each placed by the weights before it. A view opened at its top is read whole
    /// first (`read`).
    pub fn render(&self) -> Result<Vec<Rendered>, Error> {
        if !self.whole {
            return Err(Error::mismatch("marks read in part, rendered whole"));
        }
        let mut out = Vec::new();
        let mut start = 0;
        for leaf in self.view.all() {
            start += leaf.weight;
            let Some(value) = Self::held(&leaf)?.value else {
                continue;
            };
            out.push((
                start,
                start + View::extent(Tree::Marks, &leaf),
                Self::key(&leaf)?.to_owned(),
                Arc::unwrap_or_clone(value),
            ));
        }
        out.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
        Ok(out)
    }
}
