//! The write law (docs/spec/fields/kinds.yaml, Diff): the edits a written value authors against its
//! base, per kind, for the device's record and the deployment's compile alike, so model A compares
//! bytes.
//!
//! - text: the common prefix and suffix trimmed, the window between one delete and one insert;
//! - rich text: the text's edits, then per key the runs whose written mark differs from what the
//!   base renders after them (an inserted scalar renders none), assigned or retracted over the
//!   scalars they cover;
//! - list and tree: per list, the items outside the longest run the base already orders (LIS)
//!   move, an item without `_id` is placed, a node under a new parent moves there, and an `_id`
//!   the value drops is retracted (a tree node with its subtree), after every move; then each
//!   item's fields as a map;
//! - a list of plain values: each value is its own identity, the k-th written occurrence of a
//!   value the k-th the base holds (by Convex's index key), then the list law over them;
//! - map: each plain key assigned or unset, each nested key by its kind;
//! - set: the members dropped, then the members added, by Convex's index key;
//! - count: the difference, an integer; cell: the value, and a nested cell's key the value drops
//!   clears it.
//!
//! A written value that would render past a Convex document's bounds is refused `limitExceeded`
//! (`Fits`); `recordCommands` bounds a device's record, not a diff. `packages/embedded/src/
//! sequence/diff.ts` is the same law, step for step.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;

use rustc_hash::FxHashMap;

use value::{Object, Value};

use crate::error::Error;
use crate::fits::Fits;
use crate::id::{Id, Writer};
use crate::key::Key;
use crate::op::{Change, Edit, Step};
use crate::schema::Kind;
use crate::v2::{Leaf, Set};
use crate::values::Values;

/// A text's base against its written value: their lengths in scalars, the scalars they share at
/// either end, the written window between, as byte offsets into the written text, and the
/// written text's JSON length (`Fits`). Read off the base's chunks and the written text as they
/// stand, so the write law copies neither, and the written text is walked once.
struct Trim {
    old: usize,
    new: usize,
    prefix: usize,
    suffix: usize,
    from: usize,
    to: usize,
    json: usize,
}

impl Trim {
    /// The base is its length in scalars and its chunks from the first (`ahead`) and from the
    /// last (`behind`), so the prefix and the suffix are each read from their own end.
    fn of(
        (old, ahead, behind): (
            usize,
            impl Iterator<Item = char>,
            impl Iterator<Item = char>,
        ),
        written: &str,
    ) -> Self {
        let (mut prefix, mut from, mut json) = (0, 0, 2);
        let mut wanted = written.char_indices();
        for ch in ahead {
            match wanted.next() {
                Some((at, held)) if held == ch => {
                    prefix += 1;
                    from = at + held.len_utf8();
                    json += Fits::scalar(held);
                }
                _ => break,
            }
        }
        let rest = &written[from..];
        let (mut suffix, mut to) = (0, written.len());
        for (old, (at, new)) in behind.zip(rest.char_indices().rev()).take(old - prefix) {
            if old != new {
                break;
            }
            suffix += 1;
            to = from + at;
            json += Fits::scalar(new);
        }
        let mut new = prefix + suffix;
        for ch in written[from..to].chars() {
            new += 1;
            json += Fits::scalar(ch);
        }
        Self {
            old,
            new,
            prefix,
            suffix,
            from,
            to,
            json,
        }
    }

    fn chunked<'a>(
        (old, ahead, behind): (
            usize,
            impl Iterator<Item = &'a str>,
            impl Iterator<Item = &'a str>,
        ),
        written: &str,
    ) -> Self {
        let behind = behind.flat_map(|chunk| chunk.chars().rev());
        Self::of((old, ahead.flat_map(str::chars), behind), written)
    }

    /// The window between the shared ends: one delete of the base's scalars there, then one
    /// insert of the written ones, at the prefix's rank.
    fn changes(&self, written: &str) -> Vec<Change> {
        let rank = u32::try_from(self.prefix).unwrap_or(u32::MAX);
        let removed = self.old - self.prefix - self.suffix;
        let mut changes = Vec::new();
        if removed > 0 {
            changes.push(Change::Delete {
                rank,
                len: u32::try_from(removed).unwrap_or(u32::MAX),
            });
        }
        if self.to > self.from {
            changes.push(Change::Insert {
                rank,
                text: written[self.from..self.to].to_owned(),
            });
        }
        changes
    }
}

/// A mark run the write law emits: its scalars `from..to`, its key and its written value.
type Marked<'v> = (usize, usize, &'v str, Option<Value>);

/// One mark key's values over a text, as disjoint stretches by their start: each `[from, to)`
/// with its value, a later paint over an earlier one.
#[derive(Default)]
struct Paint(BTreeMap<usize, (usize, Value)>);

impl Paint {
    fn paint(&mut self, from: usize, to: usize, value: &Value) {
        if from >= to {
            return;
        }
        let mut hit: Vec<usize> = self
            .0
            .range(..from)
            .next_back()
            .filter(|(_, (end, _))| *end > from)
            .map(|(start, _)| *start)
            .into_iter()
            .collect();
        hit.extend(self.0.range(from..to).map(|(start, _)| *start));
        for start in hit {
            if let Some((end, held)) = self.0.remove(&start) {
                if start < from {
                    self.0.insert(start, (from, held.clone()));
                }
                if end > to {
                    self.0.insert(to, (end, held));
                }
            }
        }
        self.0.insert(from, (to, value.clone()));
    }

    fn at(&self, at: usize) -> Option<&Value> {
        self.0
            .range(..=at)
            .next_back()
            .filter(|(_, (end, _))| *end > at)
            .map(|(_, (_, value))| value)
    }
}

pub trait Prose {
    fn scalars(&self) -> usize;
    fn ahead(&self) -> Box<dyn Iterator<Item = char> + '_>;
    fn behind(&self) -> Box<dyn Iterator<Item = char> + '_>;
    fn marks(&self) -> Result<Vec<crate::v2::Rendered>, Error>;
    fn pieces(&self, from: u64, to: u64, each: &mut dyn FnMut(Id, u32));
}

impl Prose for crate::v2::Text {
    fn scalars(&self) -> usize {
        Self::scalars(self)
    }

    fn ahead(&self) -> Box<dyn Iterator<Item = char> + '_> {
        Box::new(self.chunks().flat_map(str::chars))
    }

    fn behind(&self) -> Box<dyn Iterator<Item = char> + '_> {
        Box::new(self.chunks_rev().flat_map(|chunk| chunk.chars().rev()))
    }

    fn marks(&self) -> Result<Vec<crate::v2::Rendered>, Error> {
        Self::marks(self)
    }

    fn pieces(&self, from: u64, to: u64, each: &mut dyn FnMut(Id, u32)) {
        self.order.pieces(from, to, each);
    }
}

/// What the write law reads of the base a write stands on, a container at a time by its path:
/// a field's own containers, or the old engine's projection (`State`). An absent container reads
/// as its kind's empty value.
pub trait Base {
    fn kind(&self) -> &Kind;
    /// Whether it holds every container its value renders (`Field::whole`).
    fn whole(&self) -> bool {
        true
    }
    /// A text: its chunks, its marks as they render and the ids of its visible scalars, read
    /// where the write touches them; none when the base holds no text there.
    fn text(&self, path: &[Step]) -> Option<&dyn Prose>;
    fn count(&self, path: &[Step]) -> f64;
    /// A cell's value, once one is assigned.
    fn cell(&self, path: &[Step]) -> Option<&Value>;
    /// A set's member leaves in key order, each named by the member's Convex index key.
    fn set(&self, path: &[Step]) -> Result<Vec<Leaf>, Error>;
    /// A map's plain keys.
    fn map(&self, path: &[Step]) -> Cow<'_, Object>;
    /// The items a list holds under `parent` (`None`: the list, or a tree's root), in order.
    fn list(&self, path: &[Step], parent: Option<&Id>, each: &mut dyn FnMut(Id));
    /// The values a plain-value list renders, in the order `list` gives its items.
    fn values(&self, path: &[Step], each: &mut dyn FnMut(Value));
    /// Whether the container at `path` renders `written`, told without building anything:
    /// `false` whenever it cannot tell cheaply, since then the law runs and finds the answer.
    fn same(&self, path: &[Step], written: &Value) -> bool;
    /// Whether item `item` of the list at `path` renders `written` but its `_id` and `children`,
    /// told as `same` is.
    fn same_item(&self, path: &[Step], item: &Id, written: &Value) -> bool;
    /// docs/spec/fields/kinds.yaml, Unwritten
    fn unreached(&self, _: &[Step]) -> bool {
        false
    }
    /// docs/spec/fields/kinds.yaml, Omitted
    fn unset(&self, _: &[Step]) -> Option<bool> {
        None
    }
    /// docs/spec/fields/log.yaml, Removed
    fn removed(&self) -> bool {
        false
    }
}

pub struct Diff<'a> {
    base: &'a dyn Base,
    writer: Writer,
    clock: u64,
    own: Range<u64>,
    pub edits: Vec<Edit>,
}

/// A count of present slots below each slot, for the ranks a list's moves are emitted at.
struct Fenwick(Vec<i32>);

impl Fenwick {
    fn new(len: usize) -> Self {
        Self(vec![0; len + 1])
    }

    fn add(&mut self, at: usize, delta: i32) {
        let mut at = at + 1;
        while at < self.0.len() {
            self.0[at] += delta;
            at += at.isolate_lowest_one();
        }
    }

    /// Present slots before `at`.
    fn before(&self, at: usize) -> u32 {
        let mut sum = 0;
        let mut at = at;
        while at > 0 {
            sum += self.0[at];
            at -= at.isolate_lowest_one();
        }
        u32::try_from(sum).unwrap_or(0)
    }
}

/// No item: the root of a list or tree among the base's items, or no node among the written.
const NONE: u32 = u32::MAX;

/// The base's lists of one list or tree laid out for the moves into and out of them, one per
/// list a move or retraction touches: per gap between the items that stay in order, the written
/// items that land there, then the base's items there that leave or move. A slot is kept by item
/// and by written node, so every list shares one table of each.
#[derive(Default)]
struct Layouts {
    /// Each laid-out list's present slots, by its parent.
    by: FxHashMap<u32, Fenwick>,
    /// Each base item's slot in the list of its parent (`Shape::parent`).
    old: Vec<u32>,
    /// Each written node's slot in the list it lands in.
    new: Vec<u32>,
    /// The items each list keeps in order, marked under their parent.
    anchor: Vec<bool>,
    /// Scratch by item: a position or slot in the list being laid out.
    at: Vec<u32>,
}

/// The longest strictly increasing run of `keys`, as indices into it (patience sorting, the
/// earliest tail kept on ties).
fn lis(keys: &[u32]) -> Vec<u32> {
    let mut tails: Vec<u32> = Vec::with_capacity(keys.len());
    let mut before: Vec<u32> = vec![NONE; keys.len()];
    for (at, key) in keys.iter().enumerate() {
        let place = tails.partition_point(|tail| keys[*tail as usize] < *key);
        before[at] = place.checked_sub(1).map_or(NONE, |prev| tails[prev]);
        let at = u32::try_from(at).unwrap_or(NONE);
        if place == tails.len() {
            tails.push(at);
        } else {
            tails[place] = at;
        }
    }
    let mut out = Vec::with_capacity(tails.len());
    let mut at = tails.last().copied().unwrap_or(NONE);
    while at != NONE {
        out.push(at);
        at = before[at as usize];
    }
    out.reverse();
    out
}

/// The written value's shape a list's layout reads, by item and by written node: each node's
/// children, the node each kept item is, and each reached item's parent.
struct Shape<'s> {
    written: &'s Children,
    kept: &'s [u32],
    parent: &'s [u32],
    reached: &'s [bool],
}

impl Shape<'_> {
    /// Whether the base's render reaches `item` under `parent`.
    fn under(&self, item: u32, parent: u32) -> bool {
        self.reached[item as usize] && self.parent[item as usize] == parent
    }
}

/// Each id of `Lists::ids` by its index, an open-addressed table of those indices: four bytes a
/// slot at most half full, where a map would hold every id again.
#[derive(Default)]
struct Index(Vec<u32>);

impl Index {
    fn slot(id: &Id, mask: usize) -> usize {
        let mut hasher = rustc_hash::FxHasher::default();
        std::hash::Hash::hash(id, &mut hasher);
        usize::try_from(std::hash::Hasher::finish(&hasher)).unwrap_or(0) & mask
    }

    /// Room for `count` ids without growing.
    fn size(&mut self, count: usize) {
        self.0 = vec![NONE; (2 * count + 2).next_power_of_two()];
    }

    fn find(&self, ids: &[Id], id: &Id) -> Option<u32> {
        if self.0.is_empty() {
            return None;
        }
        let mask = self.0.len() - 1;
        let mut at = Self::slot(id, mask);
        loop {
            match self.0[at] {
                NONE => return None,
                item if ids[item as usize] == *id => return Some(item),
                _ => at = (at + 1) & mask,
            }
        }
    }

    /// The index of `id`, pushed onto `ids` when it holds none.
    fn intern(&mut self, ids: &mut Vec<Id>, id: Id) -> u32 {
        if self.0.len() < 2 * (ids.len() + 1) {
            self.size(ids.len() + 1);
            let mask = self.0.len() - 1;
            for (item, held) in ids.iter().enumerate() {
                let mut at = Self::slot(held, mask);
                while self.0[at] != NONE {
                    at = (at + 1) & mask;
                }
                self.0[at] = u32::try_from(item).unwrap_or(NONE);
            }
        }
        let mask = self.0.len() - 1;
        let mut at = Self::slot(&id, mask);
        loop {
            match self.0[at] {
                NONE => {
                    let item = u32::try_from(ids.len()).unwrap_or(NONE);
                    self.0[at] = item;
                    ids.push(id);
                    return item;
                }
                item if ids[item as usize] == id => return item,
                _ => at = (at + 1) & mask,
            }
        }
    }
}

/// The base's lists of one list or tree, read once: each item named by its index in `ids`, and
/// every list a reached parent holds laid end to end as those indices, with where each parent's
/// lies.
#[derive(Default)]
struct Lists {
    ids: Vec<Id>,
    index: Index,
    items: Vec<u32>,
    /// Where each item's own list lies in `items`, once read: a tree's alone, since a list's
    /// items hold none.
    at: Vec<Option<(u32, u32)>>,
    root: Option<(u32, u32)>,
}

impl Lists {
    /// `hint`: about how many items the base holds, the written value's count.
    fn read(base: &dyn Base, path: &[Step], tree: bool, hint: usize) -> Self {
        let mut lists = Self::default();
        lists.ids.reserve(hint);
        lists.index.size(hint);
        lists.items.reserve(hint);
        if tree {
            lists.at.reserve(hint);
        }
        let mut parents: Vec<u32> = vec![NONE];
        while let Some(parent) = parents.pop() {
            if lists.span(parent).is_some() {
                continue;
            }
            let start = lists.items.len();
            let named = lists.id(parent);
            let Self {
                ids,
                index,
                items,
                at,
                ..
            } = &mut lists;
            base.list(path, named.as_ref(), &mut |id| {
                let item = index.intern(ids, id);
                if tree && at.len() < ids.len() {
                    at.push(None);
                }
                items.push(item);
            });
            let span = Some((
                u32::try_from(start).unwrap_or(NONE),
                u32::try_from(lists.items.len()).unwrap_or(NONE),
            ));
            if parent == NONE {
                lists.root = span;
            } else {
                lists.at[parent as usize] = span;
            }
            if tree {
                parents.extend(lists.of(parent).iter().copied());
            }
        }
        lists
    }

    fn span(&self, parent: u32) -> Option<(u32, u32)> {
        if parent == NONE {
            self.root
        } else {
            self.at.get(parent as usize).copied().flatten()
        }
    }

    fn of(&self, parent: u32) -> &[u32] {
        self.span(parent).map_or(&[], |(start, end)| {
            &self.items[start as usize..end as usize]
        })
    }

    /// The id item `item` is, none for the root.
    fn id(&self, item: u32) -> Option<Id> {
        self.ids.get(item as usize).copied()
    }
}

/// Each written node's children, by its index (the root's under `NONE`), laid end to end in
/// pre-order.
struct Children {
    indices: Vec<u32>,
    /// Where each parent's children start: the root's at 0, node `i`'s at `i + 1`.
    starts: Vec<u32>,
}

impl Children {
    fn slot(parent: u32) -> usize {
        if parent == NONE {
            0
        } else {
            parent as usize + 1
        }
    }

    /// Each parent's count summed into where its children end, then the nodes placed last to
    /// first, each moving its parent's end back, so every parent's entry ends at its start.
    fn of(nodes: &[Node<'_>]) -> Self {
        let mut starts = vec![0u32; nodes.len() + 2];
        for node in nodes {
            starts[Self::slot(node.parent)] += 1;
        }
        for at in 1..starts.len() {
            starts[at] += starts[at - 1];
        }
        let mut indices = vec![0u32; nodes.len()];
        for (index, node) in nodes.iter().enumerate().rev() {
            let at = &mut starts[Self::slot(node.parent)];
            *at -= 1;
            indices[*at as usize] = u32::try_from(index).unwrap_or(NONE);
        }
        Self { indices, starts }
    }

    fn of_parent(&self, parent: u32) -> &[u32] {
        let slot = Self::slot(parent);
        &self.indices[self.starts[slot] as usize..self.starts[slot + 1] as usize]
    }
}

/// A written node: the base item it names (`NONE` for one it places), its parent among the
/// written nodes (`NONE` for the root), and its value.
struct Node<'v> {
    id: u32,
    parent: u32,
    value: &'v Value,
}

/// An item's plain fields: its value but `_id`, `children` and the keys its kind declares nested.
fn plain(item: Option<&Kind>, value: &Value) -> Value {
    let Value::Object(fields) = value else {
        return Value::Object(Object::new());
    };
    Value::Object(
        fields
            .iter()
            .filter(|(key, _)| {
                *key != "_id"
                    && *key != "children"
                    && item.and_then(|kind| kind.field(key)).is_none()
            })
            .map(|(key, value)| (key, value.clone()))
            .collect(),
    )
}

impl<'a> Diff<'a> {
    /// The edits `written` authors against `base`'s root, minting `writer`'s clock from `clock`.
    pub fn edits(
        base: &'a dyn Base,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Vec<Edit>, Error> {
        Self::named(base, written, writer, clock, clock..clock)
    }

    /// `edits` of a value that already names the ids `own` of `writer`'s, which it places again:
    /// docs/spec/fields/log.yaml, Unlanded.
    pub fn named(
        base: &'a dyn Base,
        written: &Value,
        writer: Writer,
        clock: u64,
        own: Range<u64>,
    ) -> Result<Vec<Edit>, Error> {
        Fits::check(base.kind(), written)?;
        if !base.whole() {
            return Err(Error::mismatch("a diff against a field not restored whole"));
        }
        let mut diff = Self {
            base,
            writer,
            clock,
            own,
            edits: Vec::new(),
        };
        let empty = base.kind().empty();
        match &empty {
            Some(empty) if matches!(written, Value::Null) => {
                diff.container(&[], empty, false)?;
                if !base.removed() {
                    diff.push(&Step::presence(), Change::Clear);
                }
            }
            _ => {
                diff.container(&[], written, false)?;
                if empty.is_some_and(|empty| Values::same(written, &empty))
                    && (base.removed() || base.unreached(&[]))
                {
                    diff.push(&Step::presence(), Change::Cell { value: Value::Null });
                }
            }
        }
        Ok(diff.edits)
    }

    /// A text field's write against its base, read as its chunks: the changes at its root, or
    /// `limitExceeded` for a text past the document bound (`Fits`).
    pub fn text_changes<'t>(
        base: (
            usize,
            impl Iterator<Item = &'t str>,
            impl Iterator<Item = &'t str>,
        ),
        written: &str,
    ) -> Result<Vec<Change>, Error> {
        let trim = Trim::chunked(base, written);
        Fits::text(trim.json)?;
        Ok(trim.changes(written))
    }

    /// A rich text's write against its base's rendering `{ text, marks }`: the text's window,
    /// then per key in byte order each maximal run of the written text whose written mark
    /// differs from what renders there after the window (the base's mark on a kept scalar, none
    /// on an inserted one), as the per-scalar law (`rich`) has it, computed over the marks'
    /// stretches so it costs the text once and the marks a logarithm each. The base is its
    /// text's chunks and its marks as they render, each `(from, to, key, value)`.
    pub fn rich_changes<'t>(
        (base, held): (
            (
                usize,
                impl Iterator<Item = &'t str>,
                impl Iterator<Item = &'t str>,
            ),
            &[crate::v2::Rendered],
        ),
        written: &Value,
    ) -> Result<Vec<Change>, Error> {
        Fits::check(&Kind::Rich, written)?;
        if !matches!(written, Value::Object(_)) {
            return Err(Error::invalid("a rich text's value is { text, marks }"));
        }
        let text = Values::text(Values::get(written, "text").unwrap_or(&Value::Null));
        let trim = Trim::chunked(base, text);
        let mut changes = trim.changes(text);
        for (from, to, key, value) in Self::marked(&trim, held, written)? {
            changes.push(Change::Mark {
                from: u32::try_from(from).unwrap_or(u32::MAX),
                to: u32::try_from(to).unwrap_or(u32::MAX),
                key: key.to_owned(),
                value,
                covers: Vec::new(),
            });
        }
        Ok(changes)
    }

    /// Per key in byte order, each maximal run of the written text whose written mark differs
    /// from what renders there after `trim`'s window (the base's mark on a kept scalar, none on
    /// an inserted one): `(from, to, key, value)`, computed over the marks' stretches so it
    /// costs the marks a logarithm each, never the text.
    fn marked<'v>(
        trim: &Trim,
        held: &'v [crate::v2::Rendered],
        written: &'v Value,
    ) -> Result<Vec<Marked<'v>>, Error> {
        let (old, new, prefix, suffix) = (trim.old, trim.new, trim.prefix, trim.suffix);
        let mut shown: BTreeMap<&str, Paint> = BTreeMap::new();
        for (from, to, key, value) in held {
            let at = |rank: u64| usize::try_from(rank).unwrap_or(usize::MAX);
            let (from, to) = (at(*from), at(*to));
            let paint = shown.entry(key.as_str()).or_default();
            if from < prefix {
                paint.paint(from, to.min(prefix), value);
            }
            let kept = old - suffix;
            if to > kept {
                let shift = |at: usize| at + new - old;
                paint.paint(shift(from.max(kept)), shift(to), value);
            }
        }
        let mut wanted: BTreeMap<&str, Paint> = BTreeMap::new();
        for mark in marks(written) {
            let from = index(Values::get(mark, "from"))?;
            let to = index(Values::get(mark, "to"))?.min(new);
            let key = Values::text(Values::get(mark, "key").unwrap_or(&Value::Null));
            let value = Values::get(mark, "value").cloned().unwrap_or(Value::Null);
            wanted.entry(key).or_default().paint(from, to, &value);
        }
        let none = Paint::default();
        let keys: BTreeSet<&str> = shown.keys().chain(wanted.keys()).copied().collect();
        let same = |a: Option<&Value>, b: Option<&Value>| match (a, b) {
            (Some(a), Some(b)) => Values::same(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        let mut out = Vec::new();
        for key in keys {
            let (has, want) = (
                shown.get(key).unwrap_or(&none),
                wanted.get(key).unwrap_or(&none),
            );
            let mut cuts: BTreeSet<usize> = BTreeSet::from([0, new]);
            for (from, (to, _)) in has.0.iter().chain(&want.0) {
                cuts.insert((*from).min(new));
                cuts.insert((*to).min(new));
            }
            let mut run: Option<(usize, usize, Option<&Value>)> = None;
            let mut flush = |run: &mut Option<(usize, usize, Option<&Value>)>| {
                if let Some((from, to, value)) = run.take() {
                    out.push((from, to, key, value.cloned()));
                }
            };
            let cuts: Vec<usize> = cuts.into_iter().collect();
            for pair in cuts.windows(2) {
                let (from, to) = (pair[0], pair[1]);
                let wants = want.at(from);
                if same(wants, has.at(from)) {
                    flush(&mut run);
                    continue;
                }
                match &mut run {
                    Some((_, end, value)) if same(*value, wants) => *end = to,
                    _ => {
                        flush(&mut run);
                        run = Some((from, to, wants));
                    }
                }
            }
            flush(&mut run);
        }
        Ok(out)
    }

    fn push(&mut self, path: &[Step], change: Change) {
        let edit = Edit {
            path: path.to_vec(),
            change,
        };
        self.clock += edit.minted();
        self.edits.push(edit);
    }

    /// `fresh`: the container of an item this record places, which the base lacks.
    fn container(&mut self, path: &[Step], written: &Value, fresh: bool) -> Result<(), Error> {
        let base = self.base;
        let Some(kind) = Kind::at(base.kind(), path) else {
            return Err(Error::invalid(format!("no field is declared at {path:?}")));
        };
        let held = if fresh { None } else { base.text(path) };
        match kind {
            Kind::Text => {
                let Value::String(text) = written else {
                    return Err(Error::invalid("a text field's value is a string"));
                };
                for change in Self::trim(held, text).changes(text) {
                    self.push(path, change);
                }
            }
            Kind::Rich => {
                self.rich(path, held, written)?;
            }
            Kind::Count => {
                let held = if fresh { 0.0 } else { base.count(path) };
                self.count(path, held, written)?;
            }
            Kind::Cell => {
                // A nested cell renders absent until assigned; a field's own renders null.
                let held = match (fresh, base.cell(path)) {
                    (false, Some(value)) => Some(value),
                    _ if path.is_empty() => Some(&Value::Null),
                    _ => None,
                };
                if held.is_none_or(|held| !Values::same(held, written)) {
                    self.push(
                        path,
                        Change::Cell {
                            value: written.clone(),
                        },
                    );
                }
            }
            Kind::Set => {
                let held = if fresh { Vec::new() } else { base.set(path)? };
                self.set(path, &held, written)?;
            }
            Kind::Map(fields) => {
                self.map(path, kind, fields, fresh, written)?;
            }
            Kind::List(_) | Kind::Tree(_) => {
                self.seq(path, kind, fresh, written)?;
            }
            Kind::Value => {}
        }
        Ok(())
    }

    fn count(&mut self, path: &[Step], held: f64, written: &Value) -> Result<(), Error> {
        let Value::Float64(value) = written else {
            return Err(Error::invalid("a count's value is a number"));
        };
        let delta = value - held;
        if delta.fract() != 0.0 || delta.abs() >= 9_007_199_254_740_992.0 {
            return Err(Error::invalid(
                "a count changes by an integer: the written value less the base",
            ));
        }
        if delta != 0.0 {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "an integer below 2^53, checked above"
            )]
            let delta = delta as i64;
            self.push(path, Change::Count { delta });
        }
        Ok(())
    }

    fn set(&mut self, path: &[Step], held: &[Leaf], written: &Value) -> Result<(), Error> {
        let Value::Array(items) = written else {
            return Err(Error::invalid("a set's value is an array"));
        };
        let mut arena = Vec::new();
        let mut spans = Vec::with_capacity(items.len());
        for (at, item) in items.iter().enumerate() {
            let start = arena.len();
            Key::write(item, &mut arena);
            spans.push((start, arena.len(), at));
        }
        spans.sort_unstable_by(|left, right| {
            arena[left.0..left.1]
                .cmp(&arena[right.0..right.1])
                .then(left.2.cmp(&right.2))
        });
        let mut wanted: Vec<(&[u8], &Value)> = Vec::with_capacity(spans.len());
        for (start, end, at) in spans {
            let key = &arena[start..end];
            if wanted.last().is_some_and(|(last, _)| *last == key) {
                wanted.pop();
            }
            wanted.push((key, &items[at]));
        }
        let mut next = 0;
        for leaf in held {
            while next < wanted.len() && wanted[next].0 < leaf.key() {
                next += 1;
            }
            if wanted.get(next).is_none_or(|(key, _)| *key != leaf.key()) {
                self.push(
                    path,
                    Change::Remove {
                        value: Set::decode(leaf)?,
                    },
                );
            }
        }
        let mut leaves = held.iter().peekable();
        for (key, value) in wanted {
            while leaves.next_if(|leaf| leaf.key() < key).is_some() {}
            if leaves.peek().is_none_or(|leaf| leaf.key() != key) {
                self.push(
                    path,
                    Change::Add {
                        value: value.clone(),
                    },
                );
            }
        }
        Ok(())
    }

    fn assign(&mut self, path: &[Step], key: &str, value: &Value) {
        self.push(
            path,
            Change::Assign {
                key: key.to_owned(),
                value: value.clone(),
            },
        );
    }

    /// `fresh`: the map of an item this record places, whose plain fields its placement carries.
    fn map(
        &mut self,
        path: &[Step],
        kind: &Kind,
        fields: &[(String, Kind)],
        fresh: bool,
        written: &Value,
    ) -> Result<(), Error> {
        if !matches!(written, Value::Object(_)) {
            return Err(Error::invalid("a map's value is an object"));
        }
        let base = self.base;
        if !fresh {
            let held = base.map(path);
            let Value::Object(wrote) = written else {
                return Ok(());
            };
            let mut wrote = wrote
                .iter()
                .filter(|(key, _)| *key != "_id" && *key != "children" && kind.field(key).is_none())
                .peekable();
            let mut held = held
                .iter()
                .filter(|(key, _)| kind.field(key).is_none() || Values::get(written, key).is_none())
                .peekable();
            loop {
                let order = match (held.peek(), wrote.peek()) {
                    (None, None) => break,
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (Some((old, _)), Some((new, _))) => old.cmp(new),
                };
                match order {
                    Ordering::Less => {
                        if let Some((key, _)) = held.next() {
                            self.push(
                                path,
                                Change::Unset {
                                    key: key.to_owned(),
                                },
                            );
                        }
                    }
                    Ordering::Equal => {
                        if let (Some((_, old)), Some((key, new))) = (held.next(), wrote.next()) {
                            if !Values::same(old, new) {
                                self.assign(path, key, new);
                            }
                        }
                    }
                    Ordering::Greater => {
                        if let Some((key, new)) = wrote.next() {
                            self.assign(path, key, new);
                        }
                    }
                }
            }
        }
        for (key, declared) in fields {
            let at = Step::child(path, Step::Key(key.clone()));
            match Values::get(written, key) {
                Some(nested) if !fresh && base.same(&at, nested) => {}
                Some(nested) => {
                    self.container(&at, nested, fresh)?;
                    if let Some(empty) = declared.empty() {
                        if Values::same(nested, &empty)
                            && (base.unreached(&at) || base.unset(&at) == Some(true))
                        {
                            self.assign(path, key, &empty);
                        }
                    }
                }
                None if fresh => {}
                None if base.cell(&at).is_some() => {
                    self.push(&at, Change::Clear);
                }
                None => {
                    if let (Some(unset), Some(empty)) = (base.unset(&at), declared.empty()) {
                        self.container(&at, &empty, false)?;
                        if !unset && base.map(path).get(key).is_none() {
                            self.push(
                                path,
                                Change::Unset {
                                    key: key.to_owned(),
                                },
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The base text's window against `written`: read off its chunks, or an empty base's.
    fn trim(text: Option<&dyn Prose>, written: &str) -> Trim {
        match text {
            Some(text) => Trim::of((text.scalars(), text.ahead(), text.behind()), written),
            None => Trim::of((0, std::iter::empty(), std::iter::empty()), written),
        }
    }

    fn rich(
        &mut self,
        path: &[Step],
        text: Option<&dyn Prose>,
        written: &Value,
    ) -> Result<(), Error> {
        if !matches!(written, Value::Object(_)) {
            return Err(Error::invalid("a rich text's value is { text, marks }"));
        }
        let typed = Values::text(Values::get(written, "text").unwrap_or(&Value::Null));
        let trim = Self::trim(text, typed);
        let first = self.clock;
        for change in trim.changes(typed) {
            self.push(path, change);
        }
        let held = match text {
            Some(text) => text.marks()?,
            None => Vec::new(),
        };
        let inserted = trim.new - trim.prefix - trim.suffix;
        let writer = self.writer;
        for (from, to, key, value) in Self::marked(&trim, &held, written)? {
            // The scalars it covers, as the text renders after the window: the base's kept on
            // either side of it, read off the order, and the ones it inserts, minted from `first`.
            let mut covers = Covers::default();
            let rank = |at: usize| u64::try_from(at).unwrap_or(u64::MAX);
            if from < trim.prefix {
                if let Some(text) = text {
                    text.pieces(rank(from), rank(to.min(trim.prefix)), &mut |id, len| {
                        covers.push(id, len);
                    });
                }
            }
            let (low, high) = (from.max(trim.prefix), to.min(trim.prefix + inserted));
            if low < high {
                let at = u64::try_from(low - trim.prefix).unwrap_or(u64::MAX);
                covers.push(
                    Id {
                        writer,
                        clock: first + at,
                    },
                    u32::try_from(high - low).unwrap_or(u32::MAX),
                );
            }
            let kept = trim.new - trim.suffix;
            if to > kept {
                if let Some(text) = text {
                    let back = |at: usize| rank(at + trim.old - trim.new);
                    text.pieces(back(from.max(kept)), back(to), &mut |id, len| {
                        covers.push(id, len);
                    });
                }
            }
            self.push(
                path,
                Change::Mark {
                    from: u32::try_from(from).unwrap_or(u32::MAX),
                    to: u32::try_from(to).unwrap_or(u32::MAX),
                    key: key.to_owned(),
                    value,
                    covers: covers.0,
                },
            );
        }
        Ok(())
    }

    /// How many nodes `written` holds: a list's items, or a tree's nodes at every depth.
    fn nodes_in(kind: &Kind, written: &Value) -> usize {
        let tree = matches!(kind, Kind::Tree(_));
        let mut count = 0;
        let mut stack = vec![written];
        while let Some(value) = stack.pop() {
            for item in Values::items(value) {
                count += 1;
                if tree {
                    if let Some(children) = Values::get(item, "children") {
                        stack.push(children);
                    }
                }
            }
        }
        count
    }

    /// The written nodes in pre-order, each with its parent among them and the base item it
    /// names: an `_id` the base's render reaches, or for a list of plain values the base item its
    /// value's occurrence matches.
    fn nodes<'v>(
        &self,
        (path, kind): (&[Step], &Kind),
        lists: &Lists,
        written: &'v Value,
        reached: &[bool],
    ) -> Result<Vec<Node<'v>>, Error> {
        let Value::Array(items) = written else {
            return Err(Error::invalid("a list's value is an array"));
        };
        let mut nodes: Vec<Node<'v>> = Vec::with_capacity(items.len());
        if kind.plain() {
            let mut held: FxHashMap<Vec<u8>, VecDeque<u32>> = FxHashMap::default();
            let listed = lists.of(NONE);
            let mut base = listed.iter();
            // The values written where the base holds them, from the front, name the base's items
            // there: every value's occurrence past them is the one counted from the start.
            let mut front = 0;
            let mut trimming = true;
            let (mut left, mut right) = (Vec::new(), Vec::new());
            self.base.values(path, &mut |value| {
                let Some(item) = base.next() else {
                    return;
                };
                if trimming {
                    if let Some(written) = items.get(front) {
                        left.clear();
                        Key::write(&value, &mut left);
                        right.clear();
                        Key::write(written, &mut right);
                        if left == right {
                            front += 1;
                            return;
                        }
                    }
                    trimming = false;
                }
                held.entry(Key::of(&value)).or_default().push_back(*item);
            });
            for (at, value) in items.iter().enumerate() {
                let id = match listed.get(at) {
                    Some(item) if at < front => *item,
                    _ => held
                        .get_mut(&Key::of(value))
                        .and_then(VecDeque::pop_front)
                        .unwrap_or(NONE),
                };
                nodes.push(Node {
                    id,
                    parent: NONE,
                    value,
                });
            }
            return Ok(nodes);
        }
        let tree = matches!(kind, Kind::Tree(_));
        let mut stack: Vec<(u32, &[Value], usize)> = vec![(NONE, items, 0)];
        while let Some((parent, items, at)) = stack.pop() {
            let Some(value) = items.get(at) else {
                continue;
            };
            stack.push((parent, items, at + 1));
            let id = match Values::get(value, "_id") {
                None => NONE,
                Some(Value::String(text)) => match Id::parse(text) {
                    Some(id) if id.writer == self.writer && self.own.contains(&id.clock) => NONE,
                    id => id
                        .and_then(|id| lists.index.find(&lists.ids, &id))
                        .filter(|item| reached[*item as usize])
                        .ok_or_else(|| {
                            Error::invalid(format!("an _id the field does not hold: {text}"))
                        })?,
                },
                Some(_) => return Err(Error::invalid("an _id is the string a read gave")),
            };
            nodes.push(Node { id, parent, value });
            if tree {
                stack.push((
                    u32::try_from(nodes.len() - 1).unwrap_or(NONE),
                    Values::get(value, "children").map_or(&[][..], Values::items),
                    0,
                ));
            }
        }
        Ok(nodes)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the list law, parent by parent, then retractions"
    )]
    fn seq(
        &mut self,
        path: &[Step],
        kind: &Kind,
        fresh: bool,
        written: &Value,
    ) -> Result<(), Error> {
        let tree = matches!(kind, Kind::Tree(_));
        let item = kind.item();
        let lists = if fresh {
            Lists::default()
        } else {
            Lists::read(self.base, path, tree, Self::nodes_in(kind, written))
        };
        // The base's items as the application read them: those its render reaches, each under
        // the parent it is first reached under.
        let count = lists.ids.len();
        let mut reach: Vec<(u32, u32)> = Vec::with_capacity(count);
        let mut reached = vec![false; count];
        let mut parents = vec![NONE; count];
        let mut walk: Vec<(u32, usize)> = vec![(NONE, 0)];
        while let Some((parent, at)) = walk.pop() {
            let Some(id) = lists.of(parent).get(at).copied() else {
                continue;
            };
            walk.push((parent, at + 1));
            if !reached[id as usize] {
                reached[id as usize] = true;
                parents[id as usize] = parent;
                reach.push((parent, id));
                if tree {
                    walk.push((id, 0));
                }
            }
        }
        let nodes = self.nodes((path, kind), &lists, written, &reached)?;
        let mut kept = vec![NONE; count];
        for (index, node) in nodes.iter().enumerate() {
            if node.id != NONE {
                if kept[node.id as usize] != NONE {
                    let id = lists.id(node.id).map_or_else(String::new, |id| id.text());
                    return Err(Error::invalid(format!("an _id written twice: {id}")));
                }
                kept[node.id as usize] = u32::try_from(index).unwrap_or(NONE);
            }
        }
        let written = Children::of(&nodes);
        let shape = Shape {
            written: &written,
            kept: &kept,
            parent: &parents,
            reached: &reached,
        };
        let value = |node: &Node<'_>| {
            if kind.plain() {
                node.value.clone()
            } else {
                plain(item, node.value)
            }
        };
        let mut layouts = Layouts::default();
        let mut minted: FxHashMap<u32, Id> = FxHashMap::default();
        let mut placed_under: FxHashMap<u32, u32> = FxHashMap::default();
        let writer = self.writer;
        let missing = || Error::mismatch("a list without a layout");
        // Parents in pre-order: the root, then each written node.
        for parent in std::iter::once(NONE).chain(0..u32::try_from(nodes.len()).unwrap_or(NONE)) {
            let children = written.of_parent(parent);
            if children.is_empty() {
                continue;
            }
            let existing: Option<u32> = if parent == NONE {
                Some(NONE)
            } else {
                Some(nodes[parent as usize].id).filter(|id| *id != NONE)
            };
            // A list the value leaves as the base holds it moves, places and retracts nothing.
            if let Some(under) = existing {
                let held = lists.of(under);
                if held.len() == children.len()
                    && held
                        .iter()
                        .zip(children)
                        .all(|(id, at)| nodes[*at as usize].id == *id && shape.under(*id, under))
                {
                    continue;
                }
            }
            let mut at = 0;
            while at < children.len() {
                let index = children[at];
                let node = &nodes[index as usize];
                match (existing, node.id) {
                    (Some(under), NONE) => {
                        // Fresh items in a row: one placement.
                        layouts.lay(&lists, under, &nodes, &shape);
                        let slots = layouts.by.get_mut(&under).ok_or_else(missing)?;
                        let rank = slots.before(layouts.new[index as usize] as usize);
                        let mut values = Vec::new();
                        while at < children.len() && nodes[children[at] as usize].id == NONE {
                            let fresh = children[at];
                            slots.add(layouts.new[fresh as usize] as usize, 1);
                            minted.insert(
                                fresh,
                                Id {
                                    writer,
                                    clock: self.clock + values.len() as u64,
                                },
                            );
                            values.push(value(&nodes[fresh as usize]));
                            at += 1;
                        }
                        self.push(
                            path,
                            Change::Place {
                                parent: lists.id(under),
                                rank,
                                values,
                            },
                        );
                        continue;
                    }
                    (None, NONE) => {
                        let under = minted.get(&parent).copied();
                        let rank = placed_under.entry(parent).or_insert(0);
                        let mut values = Vec::new();
                        let first = *rank;
                        while at < children.len() && nodes[children[at] as usize].id == NONE {
                            let fresh = children[at];
                            minted.insert(
                                fresh,
                                Id {
                                    writer,
                                    clock: self.clock + values.len() as u64,
                                },
                            );
                            values.push(value(&nodes[fresh as usize]));
                            at += 1;
                        }
                        *rank += u32::try_from(values.len()).unwrap_or(0);
                        self.push(
                            path,
                            Change::Place {
                                parent: under,
                                rank: first,
                                values,
                            },
                        );
                        continue;
                    }
                    (Some(under), id) => {
                        let from = parents[id as usize];
                        layouts.lay(&lists, under, &nodes, &shape);
                        if from == under && layouts.anchor[id as usize] {
                            at += 1;
                            continue;
                        }
                        layouts.lay(&lists, from, &nodes, &shape);
                        let old = layouts.old[id as usize] as usize;
                        let source = layouts.by.get_mut(&from).ok_or_else(missing)?;
                        let rank_from = source.before(old);
                        source.add(old, -1);
                        let slot = layouts.new[index as usize] as usize;
                        let target = layouts.by.get_mut(&under).ok_or_else(missing)?;
                        let rank_to = target.before(slot);
                        target.add(slot, 1);
                        self.push(
                            path,
                            Change::Move {
                                from: lists.id(from),
                                at: rank_from,
                                to: lists.id(under),
                                rank: rank_to,
                                id: lists.id(id).ok_or_else(missing)?,
                            },
                        );
                    }
                    (None, id) => {
                        let from = parents[id as usize];
                        let under = minted.get(&parent).copied();
                        layouts.lay(&lists, from, &nodes, &shape);
                        let old = layouts.old[id as usize] as usize;
                        let source = layouts.by.get_mut(&from).ok_or_else(missing)?;
                        let rank_from = source.before(old);
                        source.add(old, -1);
                        let rank = placed_under.entry(parent).or_insert(0);
                        self.push(
                            path,
                            Change::Move {
                                from: lists.id(from),
                                at: rank_from,
                                to: under,
                                rank: *rank,
                                id: lists.id(id).ok_or_else(missing)?,
                            },
                        );
                        *rank += 1;
                    }
                }
                at += 1;
            }
        }
        // Retractions, after every move: each dropped node whose parent stays.
        for (parent, id) in &reach {
            if kept[*id as usize] != NONE || (*parent != NONE && kept[*parent as usize] == NONE) {
                continue;
            }
            layouts.lay(&lists, *parent, &nodes, &shape);
            let slot = layouts.old[*id as usize] as usize;
            let slots = layouts.by.get_mut(parent).ok_or_else(missing)?;
            let rank = slots.before(slot);
            slots.add(slot, -1);
            self.push(
                path,
                Change::Retract {
                    parent: lists.id(*parent),
                    rank,
                    id: lists.id(*id).ok_or_else(missing)?,
                },
            );
        }
        // Each item's fields, in pre-order; a plain value has none, and an item the value leaves
        // as the base renders it changes none.
        if kind.plain() {
            return Ok(());
        }
        for (index, node) in nodes.iter().enumerate() {
            let index = u32::try_from(index).unwrap_or(NONE);
            let (id, fresh) = match lists.id(node.id) {
                Some(id) if self.base.same_item(path, &id, node.value) => continue,
                Some(id) => (id, false),
                None => (minted.get(&index).copied().ok_or_else(missing)?, true),
            };
            let at = Step::child(path, Step::Item(id));
            self.container(&at, node.value, fresh)?;
        }
        Ok(())
    }
}

impl Layouts {
    /// Lays out the list `parent` holds in the base, once: per gap between the items it keeps in
    /// order (the longest run the value keeps, `lis`), the written items there, the base's items
    /// there, then the gap's anchor.
    fn lay(&mut self, lists: &Lists, parent: u32, nodes: &[Node<'_>], shape: &Shape<'_>) {
        if self.by.contains_key(&parent) {
            return;
        }
        if self.old.is_empty() {
            self.old = vec![0; lists.ids.len()];
            self.anchor = vec![false; lists.ids.len()];
            self.at = vec![0; lists.ids.len()];
            self.new = vec![0; nodes.len()];
        }
        let old = lists.of(parent);
        let index = if parent == NONE {
            Some(NONE)
        } else {
            Some(shape.kept[parent as usize]).filter(|index| *index != NONE)
        };
        let written: &[u32] = index.map_or(&[], |index| shape.written.of_parent(index));
        // The items the value keeps where the base holds them, counted from either end, extend
        // every increasing run of the items between, and `lis` over the whole list picks them
        // with its pick over the items between, so only those are ranked.
        let held = |at: &u32, item: &u32| {
            let id = nodes[*at as usize].id;
            id == *item && shape.under(id, parent)
        };
        let front = written
            .iter()
            .zip(old)
            .take_while(|(at, item)| held(at, item))
            .count();
        let back = written[front..]
            .iter()
            .rev()
            .zip(old[front..].iter().rev())
            .take_while(|(at, item)| held(at, item))
            .count();
        for item in old[..front].iter().chain(&old[old.len() - back..]) {
            self.anchor[*item as usize] = true;
        }
        for (at, item) in (front..).zip(&old[front..old.len() - back]) {
            self.at[*item as usize] = u32::try_from(at).unwrap_or(NONE);
        }
        let between = &written[front..written.len() - back];
        let mut staying: Vec<u32> = Vec::with_capacity(between.len());
        staying.extend(between.iter().copied().filter(|at| {
            let id = nodes[*at as usize].id;
            id != NONE && shape.under(id, parent)
        }));
        let keys: Vec<u32> = staying
            .iter()
            .map(|at| self.at[nodes[*at as usize].id as usize])
            .collect();
        for at in lis(&keys) {
            self.anchor[nodes[staying[at as usize] as usize].id as usize] = true;
        }
        let Self {
            old: old_slot,
            new: new_slot,
            anchor,
            ..
        } = self;
        // An anchor of this list: one the value keeps in order under it, which only this list
        // marks.
        let anchored = |item: u32| anchor[item as usize] && shape.under(item, parent);
        let mut slots = Fenwick::new(old.len() + written.len());
        let mut slot = 0u32;
        let (mut new_at, mut old_at) = (0, 0);
        loop {
            while let Some(at) = written.get(new_at) {
                new_at += 1;
                let id = nodes[*at as usize].id;
                if id != NONE && anchored(id) {
                    break;
                }
                new_slot[*at as usize] = slot;
                slot += 1;
            }
            let mut closed = false;
            while let Some(item) = old.get(old_at) {
                old_at += 1;
                closed = anchored(*item);
                slots.add(slot as usize, 1);
                if shape.under(*item, parent) {
                    old_slot[*item as usize] = slot;
                }
                slot += 1;
                if closed {
                    break;
                }
            }
            if !closed {
                break;
            }
        }
        self.by.insert(parent, slots);
    }
}

/// A mark's character offset: a nonnegative integral number.
/// A rich text value's marks.
fn marks(value: &Value) -> &[Value] {
    Values::get(value, "marks").map_or(&[][..], Values::items)
}

fn index(value: Option<&Value>) -> Result<usize, Error> {
    match value {
        Some(Value::Float64(number))
            if *number >= 0.0 && number.fract() == 0.0 && *number < 4_294_967_296.0 =>
        {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a nonnegative integer below 2^32, checked above"
            )]
            Ok(*number as usize)
        }
        _ => Err(Error::invalid(
            "a mark's from and to are character offsets: nonnegative integers",
        )),
    }
}

/// Scalars as runs of consecutive ids: each run's first id and its length.
/// Scalars as runs of consecutive ids, each joined onto the run before it when it continues it.
#[derive(Default)]
struct Covers(Vec<(Id, u32)>);

impl Covers {
    fn push(&mut self, first: Id, len: u32) {
        if len == 0 {
            return;
        }
        match self.0.last_mut() {
            Some((start, count)) if start.add(*count - 1).precedes(&first) => *count += len,
            _ => self.0.push((first, len)),
        }
    }
}
