//! Rich text marks (docs/spec/fields/conflicts.yaml, Marks): a mark is a framed range of the text
//! with a key and a value; at the head one op per interval, each an assignment over the visible
//! scalars it covers.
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
//! An assignment finds its own key's stretches by the starts, a second view tree of one leaf a
//! stretch, `0x0C ‖ lp(key) ‖ scalar(first)` keyed `lp(key) ‖ scalar(first)`, ordered by key and
//! then by the rank of the stretch's first scalar, read off the order: a stab of the mark view
//! would step over every other key's stretch reaching into its range. It holds no rank, so an
//! insert or a removal moves none of its leaves; only a stretch whose first scalar changes moves
//! its leaf, and a stretch an insert cuts in two adds its right half's.
//!
//! A replica's own unsequenced record folds its marks on with a claim (its fold seq) beside each
//! key it assigned, `0x0B ‖ scalar(first) ‖ scalar(last) ‖ u64(len) ‖ lp(key) ‖ u64(claim) ‖
//! opt(value)`, a
//! retraction too: a canonical entry applied after it is earlier in canonical order, so its
//! assignment leaves a claimed scalar as the record set it, and the claim is released once the
//! record's own entry lands. Only a device's overlay holds claims.

use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::digest::{Grammar, CLAIM, MARK, START};
use crate::error::Error;
use crate::id::{Id, ID};
#[cfg(feature = "bench")]
use crate::shared::ARC;
use crate::values::Values;

use super::codec::{self, Writers};
use super::order::Order;
use super::resolve::{Interval, Range};
use super::store::Nodes;
use super::store::Tree;
use super::view::{Data, Leaf, View};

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

    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        out.byte(Self::TAG);
        self.range.write(out, ids);
        out.str(&self.key);
        codec::opt_value(out, self.value.as_ref());
    }

    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        Ok(Self {
            range: Range::read(reader, ids)?,
            key: reader.str()?,
            value: codec::read_opt_value(reader)?,
        })
    }
}

impl MarkOp {
    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        out.byte(MarkEdit::TAG);
        self.interval.write(out, ids);
        out.str(&self.key);
        codec::opt_value(out, self.value.as_ref());
    }

    pub fn read(reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        Ok(Self {
            interval: Interval::read(reader, ids)?,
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

/// A stretch: visible ranks `from..to` holding `held` under its key, with its first and last
/// scalars where a stretch it was cut from already named them.
#[derive(Clone, Debug)]
pub struct Stretch {
    from: u64,
    to: u64,
    held: Assigned,
    first: Option<Id>,
    last: Option<Id>,
}

/// A key's stretches a change rewrites, by visible rank: each `from..to`, what it holds, if
/// anything, and its first and last scalars where known.
type Piece = (u64, u64, Option<Assigned>, Option<Id>, Option<Id>);

/// A stretch's leaf as it lands: where it starts, its key, and its first scalar, new to the
/// starts or not.
struct Landed {
    start: u64,
    leaf: Leaf,
    first: Id,
    fresh: bool,
}

/// A key's stretches an insert cuts, or a removal leaves, to land once the order holds the change.
pub type Landing = Vec<(String, Vec<Stretch>)>;

/// Leaves `from..to` of the view and the leaves replacing them, each with the rank it starts at.
type Edit = (u64, u64, Vec<(u64, Leaf)>);

/// Leaves `from..to` of the starts and the leaf replacing them, if any, with the key it names
/// and the rank its stretch starts at.
type Restart = (u64, u64, Option<Leaf>, u64);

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
    /// The stretches' first scalars by key, which an assignment finds its key's stretches by.
    pub starts: View,
    /// Whether every page of the view and the starts is read (`read`).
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
            starts: View::of(container, Tree::Starts),
            whole: true,
        }
    }

    /// The heap the marks hold beside their own size: for each stretch its leaf in the view with
    /// its name, its bytes and its value, and its leaf in the starts.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        self.view.heap(ARC + 3 * ID) + self.starts.heap(ARC + ID)
    }

    /// The marks a version's mark view and starts hold; `whole` when every page of both is read.
    #[must_use]
    pub const fn open(view: View, starts: View, whole: bool) -> Self {
        Self {
            view,
            starts,
            whole,
        }
    }

    /// Whether every page of its view and its starts is read, so no walk of them steps onto a
    /// page not read.
    #[must_use]
    pub const fn whole(&self) -> bool {
        self.whole
    }

    /// Read every page of its view, what a render reads, and of its starts.
    pub fn read(&mut self, nodes: &dyn Nodes) -> Result<(), Error> {
        self.view.read(nodes)?;
        self.starts.read(nodes)?;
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

    /// `key`'s leaf for `stretch`, from scalar `first` to `last`, its weight none yet (`put`).
    fn leaf(key: &str, stretch: &Stretch, first: &Id, last: &Id) -> Result<Leaf, value::Refusal> {
        let len = (stretch.to - stretch.from).to_be_bytes();
        let mut name = Grammar(Vec::with_capacity(ID + 4 + key.len()));
        name.id(first).lp(key.as_bytes());
        let mut bytes = Grammar(Vec::with_capacity(1 + 2 * ID + 8 + 4 + key.len() + 9 + 32));
        let held = &stretch.held;
        if held.claim == 0 {
            bytes
                .byte(MARK)
                .id(first)
                .id(last)
                .raw(&len)
                .lp(key.as_bytes());
        } else {
            bytes
                .byte(CLAIM)
                .id(first)
                .id(last)
                .raw(&len)
                .lp(key.as_bytes())
                .raw(&held.claim.to_be_bytes())
                .byte(u8::from(held.value.is_some()));
        }
        if let Some(value) = &held.value {
            bytes.raw(&Values::digest(value));
        }
        Leaf::new(&name.0, &bytes.0, 0, held.value.as_deref().map(Data::value))
    }

    /// The stretch leaf `leaf` holds, starting at visible rank `start`.
    fn stretch(start: u64, leaf: &Leaf) -> Result<Stretch, Error> {
        let scalar = |at: usize| {
            leaf.bytes()
                .get(at..at + ID)
                .and_then(Id::decode)
                .ok_or_else(|| Error::mismatch("a mark leaf with no scalars"))
        };
        Ok(Stretch {
            from: start,
            to: start + View::extent(Tree::Marks, leaf),
            held: Self::held(leaf)?,
            first: Some(scalar(1)?),
            last: Some(scalar(1 + ID)?),
        })
    }

    /// The stretches of every key meeting visible ranks `low..high`, in the view's order: one
    /// stab of it.
    fn meeting(&self, low: u64, high: u64) -> Result<Vec<Found>, Error> {
        self.view
            .stab((low, high), &mut |_| true)?
            .into_iter()
            .map(|(index, start, leaf)| {
                Ok(Found {
                    index,
                    key: Self::key(&leaf)?.to_owned(),
                    stretch: Self::stretch(start, &leaf)?,
                })
            })
            .collect()
    }

    /// The visible rank of the first scalar a starts leaf's key ends with.
    fn rank(order: &Order, entry: &[u8]) -> Result<u64, Error> {
        let id = entry
            .len()
            .checked_sub(ID)
            .and_then(|at| Id::decode(&entry[at..]))
            .ok_or_else(|| Error::mismatch("a mark start with no scalar"))?;
        Ok(order
            .locate(&id)?
            .ok_or_else(|| Error::mismatch("a mark start not in the text"))?
            .visible)
    }

    /// The key a starts leaf's key names, `lp(key)`.
    fn named(entry: &[u8]) -> &[u8] {
        &entry[..entry.len().saturating_sub(ID)]
    }

    /// `lp(key)`.
    fn name(key: &str) -> Vec<u8> {
        let mut name = Grammar::default();
        name.lp(key.as_bytes());
        name.0
    }

    /// The index in the starts of the first leaf at or past `name` (`lp(key)`) starting at
    /// `rank`: one descent, ranking only the first scalars of `name`'s own leaves it compares
    /// against.
    fn seek(&self, order: &Order, name: &[u8], rank: u64) -> Result<u64, Error> {
        self.starts.search(&mut |entry| {
            Ok(match Self::named(entry).cmp(name) {
                std::cmp::Ordering::Equal => Self::rank(order, entry)? < rank,
                named => named == std::cmp::Ordering::Less,
            })
        })
    }

    /// `key`'s stretches meeting visible ranks `low..high`, in rank order: its starts from the
    /// one before `low`, each read off the mark view where it starts, so no other key's stretch
    /// is read.
    fn touching(&self, order: &Order, key: &str, low: u64, high: u64) -> Result<Vec<Found>, Error> {
        let name = Self::name(key);
        let mut out = Vec::new();
        let from = self.seek(order, &name, low)?;
        let mut index = from.saturating_sub(1);
        self.starts.walk(index, &mut |entry| {
            let at = index;
            index += 1;
            let entry = entry.key();
            if Self::named(entry) != name.as_slice() {
                return Ok(at < from);
            }
            let start = Self::rank(order, entry)?;
            if start >= high {
                return Ok(false);
            }
            let mut placed = Grammar::default();
            placed.raw(&entry[entry.len() - ID..]).raw(&name);
            let index = self.view.place(start, &placed.0)?;
            let leaf = self
                .view
                .leaf(index)?
                .filter(|(before, leaf)| before + leaf.weight == start)
                .map(|(_, leaf)| leaf)
                .ok_or_else(|| Error::mismatch("a mark start the mark view does not hold"))?;
            let stretch = Self::stretch(start, &leaf)?;
            if stretch.to > low {
                out.push(Found {
                    index,
                    key: key.to_owned(),
                    stretch,
                });
            }
            Ok(true)
        })?;
        Ok(out)
    }

    /// `key`'s starts leaf bytes for first scalar `first`, written over `into`: `START ‖ lp(key) ‖
    /// first`, its key all but the tag.
    fn entry<'a>(into: &'a mut Grammar, key: &str, first: &Id) -> &'a [u8] {
        into.0.clear();
        into.0.reserve(1 + 4 + key.len() + ID);
        into.byte(START).lp(key.as_bytes()).id(first);
        &into.0
    }

    /// The starts after a change: the leaves of `lifted` stretches no stretch of `kept` still
    /// starts on leave, and those of `landed` stretches starting on a scalar none started on come
    /// in. Each is found by one descent while the order ranks the scalars it names, and they are
    /// spliced in at once (`View::rewrite`).
    fn restart(
        &mut self,
        order: &Order,
        lifted: &[Found],
        kept: &Landing,
        landed: &[Landed],
    ) -> Result<(), Error> {
        let carried: FxHashSet<(&str, Id)> = kept
            .iter()
            .flat_map(|(key, stretches)| {
                stretches
                    .iter()
                    .filter_map(move |stretch| Some((key.as_str(), stretch.first?)))
            })
            .collect();
        let mut edits: Vec<Restart> = Vec::new();
        let mut gone: Vec<Vec<u8>> = Vec::new();
        let mut bytes = Grammar::default();
        for found in lifted {
            let Some(first) = found.stretch.first else {
                continue;
            };
            if carried.contains(&(found.key.as_str(), first)) {
                continue;
            }
            let entry = Self::entry(&mut bytes, &found.key, &first);
            let at = self.seek(order, Self::named(&entry[1..]), found.stretch.from)?;
            edits.push((at, at + 1, None, found.stretch.from));
            gone.push(entry[1..].to_vec());
        }
        for landed in landed {
            if !landed.fresh {
                continue;
            }
            let entry = Self::entry(&mut bytes, Self::key(&landed.leaf)?, &landed.first);
            let at = self.seek(order, Self::named(&entry[1..]), landed.start)?;
            edits.push((
                at,
                at,
                Some(Leaf::new(&entry[1..], entry, 0, None)?),
                landed.start,
            ));
        }
        if edits.is_empty() {
            return Ok(());
        }
        edits.sort_by(|a, b| {
            (a.0, a.1)
                .cmp(&(b.0, b.1))
                .then_with(|| match (&a.2, &b.2) {
                    (Some(x), Some(y)) => Self::named(x.key())
                        .cmp(Self::named(y.key()))
                        .then(a.3.cmp(&b.3)),
                    _ => std::cmp::Ordering::Equal,
                })
        });
        let took = self.starts.rewrite(
            edits
                .into_iter()
                .map(|(from, to, leaf, _)| (from, to, leaf))
                .collect(),
        )?;
        let mut took: Vec<&[u8]> = took.iter().map(Leaf::key).collect();
        let mut gone: Vec<&[u8]> = gone.iter().map(Vec::as_slice).collect();
        took.sort_unstable();
        gone.sort_unstable();
        if took != gone {
            return Err(Error::mismatch("a mark start the starts do not hold"));
        }
        Ok(())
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
    fn change(&mut self, lifted: &[Found], landed: &[Landed]) -> Result<(), Error> {
        let mut edits: Vec<Edit> = lifted
            .iter()
            .map(|found| (found.index, found.index + 1, Vec::new()))
            .collect();
        for landed in landed {
            let at = self.view.place(landed.start, landed.leaf.key())?;
            edits.push((at, at, vec![(landed.start, landed.leaf.clone())]));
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
                    last.4 = piece.4;
                }
                _ => joined.push(piece),
            }
        }
        joined
            .into_iter()
            .filter_map(|(from, to, held, first, last)| {
                held.map(|held| Stretch {
                    from,
                    to,
                    held,
                    first,
                    last,
                })
            })
            .collect()
    }

    /// The leaves of `landing`'s stretches, each with the rank it starts at: an end scalar no
    /// stretch named is read off the order, once a rank.
    fn leaves(order: &Order, landing: &Landing) -> Result<Vec<Landed>, Error> {
        let mut read: FxHashMap<u64, Id> = FxHashMap::default();
        let mut at = |rank: u64| -> Result<Id, Error> {
            if let Some(id) = read.get(&rank) {
                return Ok(*id);
            }
            let id = order
                .seek_visible(rank)?
                .ok_or_else(|| Error::mismatch("a stretch past the text"))?
                .id();
            read.insert(rank, id);
            Ok(id)
        };
        let mut out = Vec::new();
        for (key, stretches) in landing {
            for stretch in stretches {
                let first = match stretch.first {
                    Some(first) => first,
                    None => at(stretch.from)?,
                };
                let last = match stretch.last {
                    Some(last) => last,
                    None => at(stretch.to - 1)?,
                };
                out.push(Landed {
                    start: stretch.from,
                    leaf: Self::leaf(key, stretch, &first, &last)?,
                    first,
                    fresh: stretch.first.is_none(),
                });
            }
        }
        Ok(out)
    }

    /// `key`'s stretches meeting visible ranks `from..to`, each cut to them.
    fn within(
        &self,
        order: &Order,
        key: &str,
        (from, to): (u64, u64),
    ) -> Result<Vec<Stretch>, Error> {
        Ok(self
            .touching(order, key, from, to)?
            .into_iter()
            .map(|found| Stretch {
                from: found.stretch.from.max(from),
                to: found.stretch.to.min(to),
                held: found.stretch.held,
                first: None,
                last: None,
            })
            .collect())
    }

    /// `found`'s stretches by key, in key order.
    fn keyed(found: &[Found], each: &mut dyn FnMut(&Stretch) -> Vec<Piece>) -> Landing {
        let mut keyed: std::collections::BTreeMap<String, Vec<Piece>> =
            std::collections::BTreeMap::new();
        for found in found {
            keyed
                .entry(found.key.clone())
                .or_default()
                .extend(each(&found.stretch));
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
        let mut found = self.meeting(rank - 1, rank)?;
        found.retain(|found| found.stretch.to > rank);
        self.change(&found, &[])?;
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
                        first: stretch.first,
                        last: None,
                    });
                    halves.push(Stretch {
                        from: rank + len,
                        to: stretch.to + len,
                        held: stretch.held,
                        first: None,
                        last: stretch.last,
                    });
                }
                (key, halves)
            })
            .collect();
        let landed = Self::leaves(order, &halves)?;
        self.change(&[], &landed)?;
        self.restart(order, &[], &Vec::new(), &landed)
    }

    /// Before visible ranks `from..to` are taken out: the stretches they touch, or
    /// that touch them, leave the view, and those past them move back. Answers what is left of
    /// those that left, for `removed` to land.
    pub fn removing(&mut self, order: &Order, from: u64, to: u64) -> Result<Landing, Error> {
        let gone = to - from;
        let found = self.meeting(from.saturating_sub(1), to + 1)?;
        self.change(&found, &[])?;
        self.shift(to, -i64::try_from(gone).unwrap_or(i64::MAX))?;
        let left = Self::keyed(&found, &mut |stretch| {
            let mut pieces = vec![(
                stretch.from,
                stretch.to.min(from),
                Some(stretch.held.clone()),
                stretch.first,
                stretch.last.filter(|_| stretch.to <= from),
            )];
            if stretch.to > to {
                pieces.push((
                    stretch.from.max(to) - gone,
                    stretch.to - gone,
                    Some(stretch.held.clone()),
                    stretch.first.filter(|_| stretch.from >= to),
                    stretch.last,
                ));
            }
            pieces
        });
        self.restart(order, &found, &left, &[])?;
        Ok(left)
    }

    /// Visible ranks taken out, the order already without them: `left` lands.
    pub fn removed(&mut self, order: &Order, left: &Landing) -> Result<(), Error> {
        let landed = Self::leaves(order, left)?;
        self.change(&[], &landed)?;
        self.restart(order, &[], &Vec::new(), &landed)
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
            return self.set(
                order,
                (from, to),
                key,
                Some(&Assigned { value, claim }),
                None,
            );
        }
        let held = value.map(|value| Assigned {
            value: Some(value),
            claim: 0,
        });
        let mut touched = Some(self.touching(order, key, from.saturating_sub(1), to + 1)?);
        let parts = Self::unclaimed(touched.as_deref().unwrap_or_default(), (from, to));
        for (low, high) in parts {
            self.set(order, (low, high), key, held.as_ref(), touched.take())?;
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
            self.set(order, (low, high), key, held.as_ref(), None)?;
        }
        Ok(())
    }

    /// The parts of visible ranks `from..to` where no claim of `touched` stands.
    fn unclaimed(touched: &[Found], (from, to): (u64, u64)) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        let mut at = from;
        for found in touched {
            let stretch = &found.stretch;
            if stretch.held.claim == 0 || stretch.to <= from || stretch.from >= to {
                continue;
            }
            if stretch.from > at {
                out.push((at, stretch.from));
            }
            at = stretch.to.min(to);
        }
        if at < to {
            out.push((at, to));
        }
        out
    }

    /// Visible ranks `from..to` of `order` hold `held` under `key` (nothing when none), `found`
    /// the stretches of `key` meeting them or beside them, when already found: those it finds
    /// past them land again as they were.
    fn set(
        &mut self,
        order: &Order,
        (from, to): (u64, u64),
        key: &str,
        held: Option<&Assigned>,
        found: Option<Vec<Found>>,
    ) -> Result<(), Error> {
        if from >= to {
            return Ok(());
        }
        let touched = match found {
            Some(found) => found,
            None => self.touching(order, key, from.saturating_sub(1), to + 1)?,
        };
        let mut pieces = Vec::with_capacity(1 + 2 * touched.len());
        pieces.push((from, to, held.cloned(), None, None));
        for found in &touched {
            let stretch = &found.stretch;
            pieces.push((
                stretch.from,
                stretch.to.min(from),
                Some(stretch.held.clone()),
                stretch.first,
                stretch.last.filter(|_| stretch.to <= from),
            ));
            pieces.push((
                stretch.from.max(to),
                stretch.to,
                Some(stretch.held.clone()),
                stretch.first.filter(|_| stretch.from >= to),
                stretch.last,
            ));
        }
        let landing = vec![(key.to_owned(), Self::stretches(pieces))];
        let landed = Self::leaves(order, &landing)?;
        self.change(&touched, &landed)?;
        self.restart(order, &touched, &landing, &landed)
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
