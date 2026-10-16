//! Rich text marks (architecture v2 §4.2): a mark is a framed range of the text with a key and a
//! value; at the head one op per interval, each an assignment over the visible scalars it covers.
//!
//! Per key, a run tree of segments over the visible scalars (each a length and a value or none)
//! holds what renders, so an assignment, an insert and a delete are each a split, replace and
//! join of O(log n) runs, and no op scans the text. The mark view tree is its stretches: leaves
//! `0x0A ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ val(value)` keyed `scalar(first) ‖ lp(key)`,
//! ordered by (key, rank), the maximal stretches of one key and value that render (protocol §2.5).
//! Each change lifts the leaves of the stretches it touches and lands those it leaves, at their
//! (key, rank) place, so the view changes O(h) pages an interval. Ordered by key first, a key's
//! stretches lie together in rank order, so the stretch holding a rank is found by one search of
//! the view, which is what a lazily loaded view (`v2/marks.ts`) reads instead of every stretch.

use std::collections::BTreeMap;
use std::sync::Arc;

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::digest::{Grammar, MARK};
use crate::error::Error;
use crate::id::{Id, ID};
use crate::tree::{At, Total, Tree as Runs, Unit, Write};
use crate::values::Values;

use super::codec;
use super::order::Order;
use super::resolve::{Interval, Range};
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

/// Visible scalars a subtree of segments covers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Scalars(u64);

impl Total for Scalars {
    const ZERO: Self = Self(0);

    fn add(&mut self, other: &Self) {
        self.0 += other.0;
    }

    fn items(&self) -> u64 {
        self.0
    }
}

/// Visible scalars in a row that render one key's one value, or none.
#[derive(Clone, Debug)]
pub struct Segment {
    len: u32,
    value: Option<Arc<Value>>,
}

fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => Values::same(left, right),
        _ => false,
    }
}

impl Unit for Segment {
    type Key = u64;
    type Sum = Scalars;
    type Tag = ();
    type Layout = crate::shared::Shared;
    const CAP: usize = 64;
    const TAGGED: bool = false;
    const INDEXED: bool = false;

    fn key(&self) -> u64 {
        0
    }

    fn last(&self) -> u64 {
        0
    }

    fn len(&self) -> u32 {
        self.len
    }

    fn offset(&self, _key: &u64) -> Option<u32> {
        None
    }

    fn split(&mut self, at: u32) -> Self {
        let tail = Self {
            len: self.len - at,
            value: self.value.clone(),
        };
        self.len = at;
        tail
    }

    fn continues(&self, next: &Self) -> bool {
        same(self.value.as_deref(), next.value.as_deref())
    }

    fn absorb(&mut self, next: &Self) {
        self.len += next.len;
    }

    fn sum(&self) -> Scalars {
        Scalars(u64::from(self.len))
    }
}

/// A stretch: visible ranks `from..to` rendering `value` under its key.
struct Stretch {
    from: u64,
    to: u64,
    value: Arc<Value>,
}

/// Segments in a row: their visible ranks `from..to` and their value.
type Span = (u64, u64, Option<Arc<Value>>);

/// A text's marks: each key's segments, and the mark view over their stretches.
#[derive(Clone)]
pub struct Marks {
    keys: BTreeMap<String, Runs<Segment>>,
    pub view: View,
}

impl std::fmt::Debug for Marks {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Marks")
            .field("keys", &self.keys.keys().collect::<Vec<_>>())
            .field("stretches", &self.view.leaves())
            .finish_non_exhaustive()
    }
}

fn count(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl Marks {
    #[must_use]
    pub fn new(container: u32) -> Self {
        Self {
            keys: BTreeMap::new(),
            view: View::of(container, Tree::Marks),
        }
    }

    /// The marks a version's mark view holds, its segments rebuilt from its stretches, which
    /// `order` places.
    pub fn open(view: View, order: &Order) -> Result<Self, Error> {
        let mut by_key: BTreeMap<String, Vec<(u64, u64, Arc<Value>)>> = BTreeMap::new();
        for leaf in view.all() {
            let (first, last, key) = Self::decode(&leaf)?;
            let value = Self::value(&leaf)?;
            let from = Self::rank(order, &first)?;
            let to = Self::rank(order, &last)? + 1;
            by_key
                .entry(key)
                .or_default()
                .push((from, to, Arc::new(value)));
        }
        let visible = order.visible();
        let mut keys = BTreeMap::new();
        for (key, mut stretches) in by_key {
            stretches.sort_by_key(|(from, _, _)| *from);
            let mut runs = Runs::new();
            let mut at = 0;
            for (from, to, value) in stretches {
                Self::append(&mut runs, from.saturating_sub(at), None);
                Self::append(&mut runs, to.saturating_sub(from), Some(value));
                at = to;
            }
            Self::append(&mut runs, visible.saturating_sub(at), None);
            keys.insert(key, runs);
        }
        Ok(Self { keys, view })
    }

    fn append(runs: &mut Runs<Segment>, len: u64, value: Option<Arc<Value>>) {
        if len > 0 {
            let place = Self::place(runs, runs.total().items());
            runs.insert(
                place,
                Segment {
                    len: count(len),
                    value,
                },
            );
        }
    }

    /// The insertion point before visible rank `rank` of `runs`.
    fn place(runs: &Runs<Segment>, rank: u64) -> At {
        if rank == 0 {
            return runs.start();
        }
        runs.seek(&|sum| sum.0, rank - 1)
            .map_or_else(|| runs.start(), |found| runs.after(found.at))
    }

    /// The first scalar, last scalar and key a leaf names.
    fn decode(leaf: &Leaf) -> Result<(Id, Id, String), Error> {
        let bytes = &leaf.bytes;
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
        Ok((first, last, key.to_owned()))
    }

    fn value(leaf: &Leaf) -> Result<Value, Error> {
        let data = leaf
            .data
            .as_deref()
            .ok_or_else(|| Error::mismatch("a mark leaf with no value"))?;
        Value::decode(data).map_err(Error::Decode)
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
        bytes
            .byte(MARK)
            .id(&first)
            .id(&last)
            .lp(key.as_bytes())
            .value(&stretch.value);
        Ok(Leaf {
            key: Arc::from(name.0),
            weight: 1,
            bytes: Arc::from(bytes.0),
            data: Some(Arc::from(stretch.value.encode())),
        })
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
            let before = match held.as_str().cmp(key) {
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

    /// The segments of `runs` holding visible ranks `from..to`, those in a row of one value
    /// joined, each whole.
    fn spans(runs: &Runs<Segment>, from: u64, to: u64) -> Vec<Span> {
        let mut held: Vec<Span> = Vec::new();
        let mut at = from;
        runs.each(&|sum| sum.0, (from, to), &mut |unit, (), skip, take| {
            let start = at - u64::from(skip);
            let end = start + u64::from(unit.len);
            at = start + u64::from(skip) + u64::from(take);
            match held.last_mut() {
                Some((_, last, value))
                    if *last == start && same(value.as_deref(), unit.value.as_deref()) =>
                {
                    *last = end;
                }
                _ => held.push((start, end, unit.value.clone())),
            }
        });
        held
    }

    /// `key`'s stretches touching visible ranks `from..to` (and the ranks beside them), each
    /// whole.
    fn stretches(&self, key: &str, from: u64, to: u64) -> Vec<Stretch> {
        let Some(runs) = self.keys.get(key) else {
            return Vec::new();
        };
        let total = runs.total().items();
        let mut held = Self::spans(runs, from.saturating_sub(1).min(total), (to + 1).min(total));
        // A stretch the window's edge cuts runs on through segments of other leaves.
        while let Some((start, _, value)) = held.first().cloned() {
            if start == 0 || value.is_none() {
                break;
            }
            match Self::spans(runs, start - 1, start).first() {
                Some((at, _, prior)) if same(prior.as_deref(), value.as_deref()) => {
                    held[0].0 = *at;
                }
                _ => break,
            }
        }
        while let Some((_, end, value)) = held.last().cloned() {
            if end >= total || value.is_none() {
                break;
            }
            match Self::spans(runs, end, end + 1).first() {
                Some((_, last, next)) if same(next.as_deref(), value.as_deref()) => {
                    if let Some(held) = held.last_mut() {
                        held.1 = *last;
                    }
                }
                _ => break,
            }
        }
        held.into_iter()
            .filter_map(|(from, to, value)| value.map(|value| Stretch { from, to, value }))
            .collect()
    }

    /// Take `key`'s stretches touching `from..to` out of the view.
    fn lift(&mut self, order: &Order, key: &str, from: u64, to: u64) -> Result<(), Error> {
        for stretch in self.stretches(key, from, to) {
            let at = self.index(order, stretch.from, key)?;
            self.view.replace(at, at + 1, Vec::new())?;
        }
        Ok(())
    }

    /// Put `key`'s stretches touching `from..to` into the view, each at its (key, rank).
    fn land(&mut self, order: &Order, key: &str, from: u64, to: u64) -> Result<(), Error> {
        for stretch in self.stretches(key, from, to) {
            let leaf = Self::leaf(order, key, &stretch)?;
            let at = self.index(order, stretch.from, key)?;
            self.view.replace(at, at, vec![leaf])?;
        }
        Ok(())
    }

    /// Before scalars are inserted at visible rank `rank` of `order`: the stretches the insert
    /// cuts leave the view, for `inserted` to land their halves. Answers their keys.
    pub fn inserting(&mut self, order: &Order, rank: u64) -> Result<Vec<String>, Error> {
        let mut cut = Vec::new();
        if rank == 0 {
            return Ok(cut);
        }
        let keys: Vec<String> = self.keys.keys().cloned().collect();
        for key in keys {
            let inside = self
                .stretches(&key, rank, rank)
                .iter()
                .any(|stretch| stretch.from < rank && rank < stretch.to);
            if inside {
                self.lift(order, &key, rank, rank)?;
                cut.push(key);
            }
        }
        Ok(cut)
    }

    /// `len` scalars inserted at visible rank `rank`, unmarked; `cut` the keys `inserting`
    /// lifted, whose halves land again.
    pub fn inserted(
        &mut self,
        order: &Order,
        rank: u64,
        len: u64,
        cut: &[String],
    ) -> Result<(), Error> {
        for runs in self.keys.values_mut() {
            let place = Self::place(runs, rank);
            runs.insert(
                place,
                Segment {
                    len: count(len),
                    value: None,
                },
            );
        }
        for key in cut {
            self.land(order, key, rank, rank + len)?;
        }
        Ok(())
    }

    /// Before visible ranks `from..to` of `order` are taken out: the stretches they touch, or
    /// that touch them, leave the view, for `removed` to land what is left of them.
    pub fn removing(&mut self, order: &Order, from: u64, to: u64) -> Result<(), Error> {
        let keys: Vec<String> = self.keys.keys().cloned().collect();
        for key in keys {
            self.lift(order, &key, from, to)?;
        }
        Ok(())
    }

    /// Visible ranks `from..to` taken out, the order already without them.
    pub fn removed(&mut self, order: &Order, from: u64, to: u64) -> Result<(), Error> {
        let keys: Vec<String> = self.keys.keys().cloned().collect();
        for key in keys {
            if let Some(runs) = self.keys.get_mut(&key) {
                runs.write(from, to, &mut Write::Remove);
            }
            self.land(order, &key, from, from)?;
        }
        Ok(())
    }

    /// Visible ranks `from..to` of `order` take `value` under `key` (none retracts it).
    pub fn assign(
        &mut self,
        order: &Order,
        (from, to): (u64, u64),
        key: &str,
        value: Option<&Value>,
    ) -> Result<(), Error> {
        if from >= to {
            return Ok(());
        }
        if !self.keys.contains_key(key) {
            let mut runs = Runs::new();
            Self::append(&mut runs, order.visible(), None);
            self.keys.insert(key.to_owned(), runs);
        }
        self.lift(order, key, from, to)?;
        let value = value.map(|value| Arc::new(value.clone()));
        if let Some(runs) = self.keys.get_mut(key) {
            runs.write(
                from,
                to,
                &mut Write::Change(&mut |segment: &mut Segment| {
                    segment.value.clone_from(&value);
                }),
            );
        }
        self.land(order, key, from, to)
    }

    /// The marks as they render: each stretch as `(from, to, key, value)`, ordered by `from`,
    /// then key.
    pub fn render(&self, order: &Order) -> Result<Vec<Rendered>, Error> {
        let mut out = self.stretched(order)?;
        out.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
        Ok(out)
    }

    /// Every stretch in the view's (key, rank) order.
    fn stretched(&self, order: &Order) -> Result<Vec<(u64, u64, String, Value)>, Error> {
        let mut out = Vec::new();
        for leaf in self.view.all() {
            let (first, last, key) = Self::decode(&leaf)?;
            let value = Self::value(&leaf)?;
            out.push((
                Self::rank(order, &first)?,
                Self::rank(order, &last)? + 1,
                key,
                value,
            ));
        }
        Ok(out)
    }
}
