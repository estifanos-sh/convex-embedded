//! Rich text marks (docs/laws/conflicts.md, Marks): a mark is a framed range of the text with a key
//! and a value; at the head one op per interval, each an assignment over the visible scalars it
//! covers.
//!
//! The mark view tree holds the maximal stretches of one key and value that render: leaves
//! `0x0A ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ val(value)` keyed `scalar(first) ‖ lp(key)`,
//! ordered by (key, rank). Ordered by key first, a key's stretches lie together in rank order, so
//! the stretch of a key holding a rank is found by one search of the view, and a change finds the
//! stretches it meets by one search for each key the view holds, its keys found by a search past
//! each (`keys`): a view opened at its top (`View::lazy`) reads the pages those searches step
//! onto, never every stretch, and no rank is read until a change asks for it. Each change lifts the
//! leaves of the stretches it touches and lands those it leaves, at their (key, rank) place, so
//! the view changes O(h) pages an interval.
//!
//! A replica's own unsequenced record folds its marks on with a claim (its fold seq) beside each
//! key it assigned, `0x0B ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ u64(claim) ‖ opt(value)`, a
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

/// A text's marks: the mark view over their stretches, and the keys it holds once a change asked.
#[derive(Clone)]
pub struct Marks {
    pub view: View,
    /// Every key a stretch is held under, by its bytes, once a change asked: a key whose last
    /// stretch left stays, its search finding none.
    keys: Option<Vec<Arc<str>>>,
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
    pub fn new(container: u32) -> Self {
        Self {
            view: View::of(container, Tree::Marks),
            keys: Some(Vec::new()),
            whole: true,
        }
    }

    /// The heap the marks hold beside their own size: for each stretch its leaf in the view with
    /// its name, its bytes and its value, and the keys.
    #[must_use]
    pub fn heap(&self) -> usize {
        self.view.heap(ARC + 3 * ID)
            + self.keys.as_ref().map_or(0, |keys| {
                keys.iter().map(|key| ARC + key.len()).sum::<usize>()
            })
    }

    /// The marks a version's mark view holds; `whole` when every page of it is read.
    #[must_use]
    pub const fn open(view: View, whole: bool) -> Self {
        Self {
            view,
            keys: None,
            whole,
        }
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

    /// Every key the view holds, by its bytes: from the first leaf, each next key found by one
    /// search past the last, so `k` keys read `k` searches of the view, never every stretch.
    fn keys(&mut self) -> Result<Vec<Arc<str>>, Error> {
        if let Some(keys) = &self.keys {
            return Ok(keys.clone());
        }
        let mut keys: Vec<Arc<str>> = Vec::new();
        let (mut at, count) = (0, self.view.leaves());
        while at < count {
            let key: Arc<str> = Arc::from(self.key(at)?);
            let (mut low, mut high) = (at + 1, count);
            while low < high {
                let middle = low + (high - low) / 2;
                if *self.key(middle)? <= *key {
                    low = middle + 1;
                } else {
                    high = middle;
                }
            }
            keys.push(key);
            at = low;
        }
        self.keys = Some(keys.clone());
        Ok(keys)
    }

    /// The key of leaf `at`.
    fn key(&self, at: u64) -> Result<String, Error> {
        let (_, leaf) = self
            .view
            .leaf(at)?
            .ok_or_else(|| Error::mismatch("a mark leaf past the view"))?;
        Ok(Self::decode(&leaf)?.2.to_owned())
    }

    /// `key` holds a stretch: a key the keys found do not hold joins them.
    fn known(&mut self, key: &str) {
        if let Some(keys) = &mut self.keys {
            if let Err(at) = keys.binary_search_by(|held| (**held).cmp(key)) {
                keys.insert(at, Arc::from(key));
            }
        }
    }

    /// The first scalar, last scalar and key a leaf names.
    fn decode(leaf: &Leaf) -> Result<(Id, Id, &str), Error> {
        let bytes = leaf.bytes();
        let id = |at: usize| {
            bytes
                .get(at..at + ID)
                .and_then(Id::decode)
                .ok_or_else(|| Error::mismatch("a mark leaf with no scalar"))
        };
        let first = id(1)?;
        let last = id(1 + ID)?;
        let at = 1 + 2 * ID;
        let len = bytes
            .get(at..at + 4)
            .and_then(|len| <[u8; 4]>::try_from(len).ok())
            .map(u32::from_be_bytes)
            .ok_or_else(|| Error::mismatch("a mark leaf with no key"))?;
        let end = at + 4 + len as usize;
        let key = bytes
            .get(at + 4..end)
            .and_then(|key| std::str::from_utf8(key).ok())
            .ok_or_else(|| Error::mismatch("a mark leaf with no key"))?;
        Ok((first, last, key))
    }

    /// What a leaf's stretch holds: a value, or (a claimed leaf) a value or none, and its claim.
    fn held(leaf: &Leaf) -> Result<Assigned, Error> {
        let value = match leaf.data() {
            Some(data) => Some(Arc::new(Value::decode(data).map_err(Error::Decode)?)),
            None => None,
        };
        let claim = if leaf.bytes().first() == Some(&CLAIM) {
            let at = 1 + 2 * ID;
            let len = leaf
                .bytes()
                .get(at..at + 4)
                .and_then(|len| <[u8; 4]>::try_from(len).ok())
                .map_or(0, |len| u32::from_be_bytes(len) as usize);
            leaf.bytes()
                .get(at + 4 + len..at + 12 + len)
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

    fn rank(order: &Order, id: &Id) -> Result<u64, Error> {
        Ok(order
            .locate(id)?
            .ok_or_else(|| Error::mismatch("a mark on a scalar the text does not hold"))?
            .visible)
    }

    fn leaf(order: &Order, key: &str, stretch: &Stretch) -> Result<Leaf, Error> {
        let at = |rank: u64| -> Result<Id, Error> {
            Ok(order
                .seek_visible(rank)?
                .ok_or_else(|| Error::mismatch("a stretch past the text"))?
                .id())
        };
        let first = at(stretch.from)?;
        let last = at(stretch.to - 1)?;
        let mut name = Grammar::default();
        name.id(&first).lp(key.as_bytes());
        let mut bytes = Grammar::default();
        let held = &stretch.held;
        if held.claim == 0 {
            bytes.byte(MARK).id(&first).id(&last).lp(key.as_bytes());
        } else {
            bytes
                .byte(CLAIM)
                .id(&first)
                .id(&last)
                .lp(key.as_bytes())
                .raw(&held.claim.to_be_bytes())
                .byte(u8::from(held.value.is_some()));
        }
        let data = held.value.as_ref().map(|value| value.encode());
        if let Some(data) = &data {
            bytes.raw(&Values::hash(data));
        }
        Ok(Leaf::new(&name.0, &bytes.0, 1, data.as_deref()))
    }

    /// The view's first leaf at or after (`key`, `rank`): keys by their bytes, ranks read off
    /// `order` by each leaf's first scalar, which places even one taken out since (its rank the
    /// visible ones before it).
    fn index(&self, order: &Order, rank: u64, key: &str) -> Result<u64, Error> {
        let (mut low, mut high) = (0, self.view.leaves());
        while low < high {
            let middle = low + (high - low) / 2;
            let (_, leaf) = self
                .view
                .leaf(middle)?
                .ok_or_else(|| Error::mismatch("a mark leaf past the view"))?;
            let (first, _, held) = Self::decode(&leaf)?;
            let before = match held.cmp(key) {
                std::cmp::Ordering::Less => true,
                std::cmp::Ordering::Greater => false,
                std::cmp::Ordering::Equal => Self::rank(order, &first)? < rank,
            };
            if before {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low)
    }

    /// `key`'s stretches meeting visible ranks `low..high`, and where in the view they start.
    fn touching(
        &self,
        order: &Order,
        key: &str,
        low: u64,
        high: u64,
    ) -> Result<(u64, Vec<Stretch>), Error> {
        let mut start = self.index(order, low, key)?;
        let mut out = Vec::new();
        if start > 0 {
            let stretch = self.stretch(order, key, start - 1)?;
            if let Some(stretch) = stretch.filter(|stretch| stretch.to > low) {
                start -= 1;
                out.push(stretch);
            }
        }
        let mut at = start + out.len() as u64;
        while at < self.view.leaves() {
            match self.stretch(order, key, at)? {
                Some(stretch) if stretch.from < high => out.push(stretch),
                _ => break,
            }
            at += 1;
        }
        Ok((start, out))
    }

    /// Leaf `at`'s stretch, ranked on `order`, when it is `key`'s.
    fn stretch(&self, order: &Order, key: &str, at: u64) -> Result<Option<Stretch>, Error> {
        let (_, leaf) = self
            .view
            .leaf(at)?
            .ok_or_else(|| Error::mismatch("a mark leaf past the view"))?;
        let (first, last, held) = Self::decode(&leaf)?;
        if held != key {
            return Ok(None);
        }
        Ok(Some(Stretch {
            from: Self::rank(order, &first)?,
            to: Self::rank(order, &last)? + 1,
            held: Self::held(&leaf)?,
        }))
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

    /// Put `key`'s `stretches` into the view, each at its (key, rank).
    fn land(&mut self, order: &Order, key: &str, stretches: &[Stretch]) -> Result<(), Error> {
        for stretch in stretches {
            let leaf = Self::leaf(order, key, stretch)?;
            let at = self.index(order, stretch.from, key)?;
            self.view.replace(at, at, vec![leaf])?;
        }
        if !stretches.is_empty() {
            self.known(key);
        }
        Ok(())
    }

    /// Take `key`'s `stretches`, which start at leaf `start` of the view, out of it.
    fn lift(&mut self, start: u64, stretches: &[Stretch]) -> Result<(), Error> {
        self.view
            .replace(start, start + stretches.len() as u64, Vec::new())
    }

    /// `key`'s stretches meeting visible ranks `from..to`, each cut to them.
    fn within(
        &self,
        order: &Order,
        key: &str,
        (from, to): (u64, u64),
    ) -> Result<Vec<Stretch>, Error> {
        let (_, stretches) = self.touching(order, key, from, to)?;
        Ok(stretches
            .into_iter()
            .map(|stretch| Stretch {
                from: stretch.from.max(from),
                to: stretch.to.min(to),
                held: stretch.held,
            })
            .collect())
    }

    /// Before scalars are inserted at visible rank `rank` of `order`: each stretch the insert
    /// lands strictly inside leaves the view, for `inserted` to land its halves. Answers them.
    pub fn inserting(&mut self, order: &Order, rank: u64) -> Result<Landing, Error> {
        let mut cut = Vec::new();
        if rank == 0 {
            return Ok(cut);
        }
        for key in self.keys()? {
            let (start, mut stretches) = self.touching(order, &key, rank - 1, rank)?;
            stretches.retain(|stretch| stretch.to > rank);
            if stretches.is_empty() {
                continue;
            }
            self.lift(start, &stretches)?;
            cut.push((key.to_string(), stretches));
        }
        Ok(cut)
    }

    /// `len` scalars inserted at visible rank `rank`, unmarked; `cut` the stretches `inserting`
    /// lifted, which land again split around them.
    pub fn inserted(
        &mut self,
        order: &Order,
        rank: u64,
        len: u64,
        cut: Landing,
    ) -> Result<(), Error> {
        for (key, stretches) in cut {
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
            self.land(order, &key, &halves)?;
        }
        Ok(())
    }

    /// Before visible ranks `from..to` of `order` are taken out: the stretches they touch, or
    /// that touch them, leave the view. Answers what is left of them, for `removed` to land.
    pub fn removing(&mut self, order: &Order, from: u64, to: u64) -> Result<Landing, Error> {
        let low = from.saturating_sub(1);
        let gone = to - from;
        let mut left = Vec::new();
        for key in self.keys()? {
            let (start, stretches) = self.touching(order, &key, low, to + 1)?;
            if stretches.is_empty() {
                continue;
            }
            self.lift(start, &stretches)?;
            let mut pieces = Vec::with_capacity(2 * stretches.len());
            for stretch in stretches {
                pieces.push((
                    stretch.from,
                    stretch.to.min(from),
                    Some(stretch.held.clone()),
                ));
                if stretch.to > to {
                    pieces.push((
                        stretch.from.max(to) - gone,
                        stretch.to - gone,
                        Some(stretch.held),
                    ));
                }
            }
            left.push((key.to_string(), Self::stretches(pieces)));
        }
        Ok(left)
    }

    /// Visible ranks taken out, the order already without them: `left` lands.
    pub fn removed(&mut self, order: &Order, left: Landing) -> Result<(), Error> {
        for (key, stretches) in left {
            self.land(order, &key, &stretches)?;
        }
        Ok(())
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
        for (low, high) in self.unclaimed(order, (from, to), key)? {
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
        for stretch in self.within(order, key, (from, to))? {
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
    fn unclaimed(
        &self,
        order: &Order,
        (from, to): (u64, u64),
        key: &str,
    ) -> Result<Vec<(u64, u64)>, Error> {
        let mut out = Vec::new();
        let mut at = from;
        for stretch in self.within(order, key, (from, to))? {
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
        let (start, touched) = self.touching(order, key, from.saturating_sub(1), to + 1)?;
        let mut pieces = Vec::with_capacity(1 + 2 * touched.len());
        pieces.push((from, to, held.cloned()));
        for stretch in &touched {
            pieces.push((
                stretch.from,
                stretch.to.min(from),
                Some(stretch.held.clone()),
            ));
            pieces.push((stretch.from.max(to), stretch.to, Some(stretch.held.clone())));
        }
        let stretches = Self::stretches(pieces);
        let leaves = stretches
            .iter()
            .map(|stretch| Self::leaf(order, key, stretch))
            .collect::<Result<Vec<_>, Error>>()?;
        self.view
            .replace(start, start + touched.len() as u64, leaves)?;
        if !stretches.is_empty() {
            self.known(key);
        }
        Ok(())
    }

    /// The marks as they render: each stretch as `(from, to, key, value)`, ordered by `from`,
    /// then key. A view opened at its top is read whole first (`read`).
    pub fn render(&self, order: &Order) -> Result<Vec<Rendered>, Error> {
        if !self.whole {
            return Err(Error::mismatch("marks read in part, rendered whole"));
        }
        let mut out = self.stretched(order)?;
        out.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
        Ok(out)
    }

    /// Every stretch that renders, in the view's (key, rank) order.
    fn stretched(&self, order: &Order) -> Result<Vec<(u64, u64, String, Value)>, Error> {
        let mut out = Vec::new();
        for leaf in self.view.all() {
            let (first, last, key) = Self::decode(&leaf)?;
            let Some(value) = Self::held(&leaf)?.value else {
                continue;
            };
            let value = Arc::unwrap_or_clone(value);
            out.push((
                Self::rank(order, &first)?,
                Self::rank(order, &last)? + 1,
                key.to_owned(),
                value,
            ));
        }
        Ok(out)
    }
}
