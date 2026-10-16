//! The write law (AGENTS.md, "Fields"): the edits a written value authors against its base, per
//! kind, for the device's record and the deployment's compile alike, so model A compares bytes.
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
//! A written value that would render past a Convex document's bounds, or a record past
//! `recordCommands` edits, is refused `limitExceeded` (`Fits`). `packages/embedded/src/sequence/
//! diff.ts` is the same law, step for step.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rustc_hash::{FxHashMap, FxHashSet};

use value::{Limits, Object, Value};

use crate::error::Error;
use crate::fits::Fits;
use crate::id::{Id, Writer};
use crate::key::Key;
use crate::op::{Change, Edit, Step};
use crate::schema::Kind;
use crate::state::{Char, Container, State};
use crate::values::Values;

/// A text's base against its written value: their lengths in scalars, the scalars they share at
/// either end, and the written window between, as byte offsets into the written text. Read off
/// the base's chunks and the written text as they stand, so the write law copies neither.
struct Trim {
    old: usize,
    new: usize,
    prefix: usize,
    suffix: usize,
    from: usize,
    to: usize,
}

impl Trim {
    /// The base is its chunks from the first (`ahead`) and from the last (`behind`), so the
    /// prefix and the suffix are each read from their own end.
    fn of<'a>(
        (ahead, behind): (
            impl Iterator<Item = &'a str> + Clone,
            impl Iterator<Item = &'a str>,
        ),
        written: &str,
    ) -> Self {
        let old = ahead
            .clone()
            .map(|chunk| chunk.chars().count())
            .sum::<usize>();
        let new = written.chars().count();
        let (mut prefix, mut from) = (0, 0);
        let mut wanted = written.char_indices();
        'ahead: for chunk in ahead {
            for ch in chunk.chars() {
                match wanted.next() {
                    Some((at, held)) if held == ch => {
                        prefix += 1;
                        from = at + held.len_utf8();
                    }
                    _ => break 'ahead,
                }
            }
        }
        let room = old.min(new) - prefix;
        let (mut suffix, mut to) = (0, written.len());
        for (old, (at, new)) in behind
            .flat_map(|chunk| chunk.chars().rev())
            .zip(written.char_indices().rev())
            .take(room)
        {
            if old != new {
                break;
            }
            suffix += 1;
            to = at;
        }
        Self {
            old,
            new,
            prefix,
            suffix,
            from,
            to,
        }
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

/// What the write law reads of the base a write stands on, a container at a time by its path:
/// a field's own containers, or the old engine's projection (`State`). An absent container reads
/// as its kind's empty value.
pub trait Base {
    fn kind(&self) -> &Kind;
    /// A text's scalars, each with its id and the marks it renders.
    fn chars(&self, path: &[Step]) -> Result<Cow<'_, [Char]>, Error>;
    fn count(&self, path: &[Step]) -> f64;
    /// A cell's value, once one is assigned.
    fn cell(&self, path: &[Step]) -> Option<&Value>;
    /// A set's members, by their Convex index key.
    fn set(&self, path: &[Step]) -> Result<Cow<'_, BTreeMap<Vec<u8>, Value>>, Error>;
    /// A map's plain keys.
    fn map(&self, path: &[Step]) -> Cow<'_, Object>;
    /// The items a list holds under `parent` (`None`: the list, or a tree's root), in order.
    fn list(&self, path: &[Step], parent: Option<&Id>, each: &mut dyn FnMut(Id));
    /// A plain-value list's item's value.
    fn value(&self, path: &[Step], item: &Id) -> Option<&Value>;
    /// Whether the container at `path` renders `written`, told without building anything:
    /// `false` whenever it cannot tell cheaply, since then the law runs and finds the answer.
    fn same(&self, path: &[Step], written: &Value) -> bool;
    /// Whether item `item` of the list at `path` renders `written` but its `_id` and `children`,
    /// told as `same` is.
    fn same_item(&self, path: &[Step], item: &Id, written: &Value) -> bool;
}

impl Base for State {
    fn kind(&self) -> &Kind {
        &self.kind
    }

    fn chars(&self, path: &[Step]) -> Result<Cow<'_, [Char]>, Error> {
        Ok(match self.get(path) {
            Some(Container::Text(chars)) => Cow::Borrowed(chars.as_slice()),
            _ => Cow::Borrowed(&[]),
        })
    }

    fn count(&self, path: &[Step]) -> f64 {
        match self.get(path) {
            Some(Container::Count(count)) => *count,
            _ => 0.0,
        }
    }

    fn cell(&self, path: &[Step]) -> Option<&Value> {
        match self.get(path) {
            Some(Container::Cell(Some(value))) => Some(value),
            _ => None,
        }
    }

    fn set(&self, path: &[Step]) -> Result<Cow<'_, BTreeMap<Vec<u8>, Value>>, Error> {
        Ok(match self.get(path) {
            Some(Container::Set(members)) => Cow::Borrowed(members),
            _ => Cow::Owned(BTreeMap::new()),
        })
    }

    fn map(&self, path: &[Step]) -> Cow<'_, Object> {
        match self.get(path) {
            Some(Container::Map(plain)) => Cow::Borrowed(plain),
            _ => Cow::Owned(Object::new()),
        }
    }

    fn list(&self, path: &[Step], parent: Option<&Id>, each: &mut dyn FnMut(Id)) {
        if let Some(Container::Seq(seq)) = self.get(path) {
            for atom in seq.list(parent) {
                each(atom.id);
            }
        }
    }

    fn value(&self, path: &[Step], item: &Id) -> Option<&Value> {
        match self.get(path) {
            Some(Container::Seq(seq)) => seq.values.get(item),
            _ => None,
        }
    }

    fn same(&self, _: &[Step], _: &Value) -> bool {
        false
    }

    fn same_item(&self, _: &[Step], _: &Id, _: &Value) -> bool {
        false
    }
}

pub struct Diff<'a> {
    base: &'a dyn Base,
    writer: Writer,
    clock: u64,
    pub edits: Vec<Edit>,
}

/// A count of present slots below each slot, for the ranks a list's moves are emitted at.
struct Fenwick(Vec<i64>);

impl Fenwick {
    fn new(len: usize) -> Self {
        Self(vec![0; len + 1])
    }

    fn add(&mut self, at: usize, delta: i64) {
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

/// One list of the base (an existing parent's children) laid out for the moves into and out of
/// it: per gap between the items that stay in order, the written items that land there, then the
/// base's items there that leave or move.
struct Layout {
    slots: Fenwick,
    /// Each base child's slot.
    old: FxHashMap<Id, usize>,
    /// Each written child's slot, by its index among the written nodes.
    new: FxHashMap<usize, usize>,
    anchors: FxHashSet<Id>,
}

/// The longest strictly increasing run of `keys`, as indices into it (patience sorting, the
/// earliest tail kept on ties).
fn lis(keys: &[usize]) -> Vec<usize> {
    let mut tails: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; keys.len()];
    for (at, key) in keys.iter().enumerate() {
        let place = tails.partition_point(|tail| keys[*tail] < *key);
        before[at] = place.checked_sub(1).map(|prev| tails[prev]);
        if place == tails.len() {
            tails.push(at);
        } else {
            tails[place] = at;
        }
    }
    let mut out = Vec::new();
    let mut at = tails.last().copied();
    while let Some(index) = at {
        out.push(index);
        at = before[index];
    }
    out.reverse();
    out
}

/// The written value's shape a list's layout reads: each node's children, the node each kept id
/// is, and each base node's parent.
struct Shape<'s> {
    written: &'s Children,
    kept: &'s FxHashMap<Id, usize>,
    base_parent: &'s FxHashMap<Id, Option<Id>>,
}

/// The base's lists of one list or tree, read once: every list a reached parent holds, laid end
/// to end, and where each parent's lies.
#[derive(Default)]
struct Lists {
    ids: Vec<Id>,
    at: FxHashMap<Option<Id>, (usize, usize)>,
}

impl Lists {
    fn read(base: &dyn Base, path: &[Step], tree: bool) -> Self {
        let mut lists = Self::default();
        let mut parents: Vec<Option<Id>> = vec![None];
        while let Some(parent) = parents.pop() {
            if lists.at.contains_key(&parent) {
                continue;
            }
            let start = lists.ids.len();
            base.list(path, parent.as_ref(), &mut |id| lists.ids.push(id));
            let end = lists.ids.len();
            lists.at.insert(parent, (start, end));
            if tree {
                parents.extend(lists.ids[start..end].iter().map(|id| Some(*id)));
            }
        }
        lists
    }

    fn of(&self, parent: Option<&Id>) -> &[Id] {
        self.at
            .get(&parent.copied())
            .map_or(&[], |(start, end)| &self.ids[*start..*end])
    }
}

/// Each written node's children, by its index (the root's under `None`), laid end to end in
/// pre-order.
struct Children {
    indices: Vec<usize>,
    /// Where each parent's children start: the root's at 0, node `i`'s at `i + 1`.
    starts: Vec<usize>,
}

impl Children {
    fn of(nodes: &[Node<'_>]) -> Self {
        let slot = |parent: Option<usize>| parent.map_or(0, |at| at + 1);
        let mut starts = vec![0; nodes.len() + 2];
        for node in nodes {
            starts[slot(node.parent) + 1] += 1;
        }
        for at in 1..starts.len() {
            starts[at] += starts[at - 1];
        }
        let mut next = starts.clone();
        let mut indices = vec![0; nodes.len()];
        for (index, node) in nodes.iter().enumerate() {
            let at = &mut next[slot(node.parent)];
            indices[*at] = index;
            *at += 1;
        }
        Self { indices, starts }
    }

    fn of_parent(&self, parent: Option<usize>) -> &[usize] {
        let slot = parent.map_or(0, |at| at + 1);
        &self.indices[self.starts[slot]..self.starts[slot + 1]]
    }
}

/// A written node: its id when it names one, its parent among the written nodes, and its value.
struct Node<'v> {
    id: Option<Id>,
    parent: Option<usize>,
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
        Fits::check(base.kind(), written)?;
        let mut diff = Self {
            base,
            writer,
            clock,
            edits: Vec::new(),
        };
        diff.container(&[], written, false)?;
        if diff.edits.len() > Limits::RECORD_COMMANDS {
            return Err(Error::limit(format!(
                "a record holds more than {} commands",
                Limits::RECORD_COMMANDS
            )));
        }
        Ok(diff.edits)
    }

    /// A text field's write against its base, read as its chunks: the changes at its root.
    #[must_use]
    pub fn text_changes<'t>(
        base: (
            impl Iterator<Item = &'t str> + Clone,
            impl Iterator<Item = &'t str>,
        ),
        written: &str,
    ) -> Vec<Change> {
        Trim::of(base, written).changes(written)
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
                impl Iterator<Item = &'t str> + Clone,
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
        let trim = Trim::of(base, text);
        let (old, new, prefix, suffix) = (trim.old, trim.new, trim.prefix, trim.suffix);
        let mut changes = trim.changes(text);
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
                    changes.push(Change::Mark {
                        from: u32::try_from(from).unwrap_or(u32::MAX),
                        to: u32::try_from(to).unwrap_or(u32::MAX),
                        key: key.to_owned(),
                        value: value.cloned(),
                        covers: Vec::new(),
                    });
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
        Ok(changes)
    }

    /// The text `changes`' deletes take from `base`, in order, each against the state the
    /// changes before it left.
    #[must_use]
    pub fn removed(base: &str, changes: &[Change]) -> String {
        let byte = |text: &str, at: u32| {
            text.char_indices()
                .nth(at as usize)
                .map_or(text.len(), |(byte, _)| byte)
        };
        // A diff's changes: one delete, and an insert after it, both at its rank.
        if let [Change::Delete { rank, len }, ..] = changes {
            if changes[1..]
                .iter()
                .all(|change| matches!(change, Change::Insert { .. }))
            {
                let from = byte(base, *rank);
                let to = from + byte(&base[from..], *len);
                return base[from..to].to_owned();
            }
        }
        let mut text = base.to_owned();
        let mut removed = String::new();
        for change in changes {
            match change {
                Change::Delete { rank, len } => {
                    let from = byte(&text, *rank);
                    let to = from + byte(&text[from..], *len);
                    removed.push_str(&text[from..to]);
                    text.replace_range(from..to, "");
                }
                Change::Insert {
                    rank,
                    text: inserted,
                } => {
                    let at = byte(&text, *rank);
                    text.insert_str(at, inserted);
                }
                _ => {}
            }
        }
        removed
    }

    /// The window between a prefix and a suffix: one delete, then one insert, at its rank.
    fn window(old: usize, new: &[char], prefix: usize, suffix: usize) -> Vec<Change> {
        let rank = u32::try_from(prefix).unwrap_or(u32::MAX);
        let removed = old - prefix - suffix;
        let mut changes = Vec::new();
        if removed > 0 {
            changes.push(Change::Delete {
                rank,
                len: u32::try_from(removed).unwrap_or(u32::MAX),
            });
        }
        if new.len() - suffix > prefix {
            changes.push(Change::Insert {
                rank,
                text: new[prefix..new.len() - suffix].iter().collect(),
            });
        }
        changes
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
        let chars = |path| {
            if fresh {
                Ok(Cow::Borrowed(&[][..]))
            } else {
                base.chars(path)
            }
        };
        match kind {
            Kind::Text => {
                let chars = chars(path)?;
                let Value::String(text) = written else {
                    return Err(Error::invalid("a text field's value is a string"));
                };
                self.text(path, &chars, text);
            }
            Kind::Rich => {
                let chars = chars(path)?;
                self.rich(path, &chars, written)?;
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
                let held = if fresh {
                    Cow::Owned(BTreeMap::new())
                } else {
                    base.set(path)?
                };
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

    fn set(
        &mut self,
        path: &[Step],
        held: &BTreeMap<Vec<u8>, Value>,
        written: &Value,
    ) -> Result<(), Error> {
        let Value::Array(items) = written else {
            return Err(Error::invalid("a set's value is an array"));
        };
        let wanted: BTreeMap<Vec<u8>, &Value> =
            items.iter().map(|value| (Key::of(value), value)).collect();
        for (key, value) in held {
            if !wanted.contains_key(key) {
                self.push(
                    path,
                    Change::Remove {
                        value: value.clone(),
                    },
                );
            }
        }
        for (key, value) in wanted {
            if !held.contains_key(&key) {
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
            let Value::Object(wrote) = plain(Some(kind), written) else {
                return Ok(());
            };
            let keys: BTreeSet<&str> = held.keys().chain(wrote.keys()).collect();
            for key in keys {
                match (held.get(key), wrote.get(key)) {
                    (held, Some(value)) if held.is_none_or(|held| !Values::same(held, value)) => {
                        self.push(
                            path,
                            Change::Assign {
                                key: key.to_owned(),
                                value: value.clone(),
                            },
                        );
                    }
                    (Some(_), None) => self.push(
                        path,
                        Change::Unset {
                            key: key.to_owned(),
                        },
                    ),
                    _ => {}
                }
            }
        }
        for (key, _) in fields {
            let at = Step::child(path, Step::Key(key.clone()));
            match Values::get(written, key) {
                Some(nested) if !fresh && base.same(&at, nested) => {}
                Some(nested) => self.container(&at, nested, fresh)?,
                None if !fresh && base.cell(&at).is_some() => {
                    self.push(&at, Change::Clear);
                }
                None => {}
            }
        }
        Ok(())
    }

    fn text(&mut self, path: &[Step], chars: &[Char], written: &str) {
        let new: Vec<char> = written.chars().collect();
        let (prefix, suffix) = trim(chars, &new, |char| char.ch);
        for change in Self::window(chars.len(), &new, prefix, suffix) {
            self.push(path, change);
        }
    }

    fn rich(&mut self, path: &[Step], chars: &[Char], written: &Value) -> Result<(), Error> {
        if !matches!(written, Value::Object(_)) {
            return Err(Error::invalid("a rich text's value is { text, marks }"));
        }
        let text = Values::text(Values::get(written, "text").unwrap_or(&Value::Null));
        let new: Vec<char> = text.chars().collect();
        let (prefix, suffix) = trim(chars, &new, |char| char.ch);
        let first = self.clock;
        self.text(path, chars, text);
        let inserted = new.len() - prefix - suffix;
        // What renders after the text's edits: the base's marks where it keeps its scalars, and
        // none on what it inserts.
        let none = BTreeMap::new();
        let writer = self.writer;
        let mut ids: Vec<Id> = Vec::with_capacity(new.len());
        let mut shown: Vec<&BTreeMap<String, Value>> = Vec::with_capacity(new.len());
        for char in &chars[..prefix] {
            ids.push(char.id);
            shown.push(&char.marks);
        }
        for offset in 0..inserted as u64 {
            ids.push(Id {
                writer,
                clock: first + offset,
            });
            shown.push(&none);
        }
        for char in &chars[chars.len() - suffix..] {
            ids.push(char.id);
            shown.push(&char.marks);
        }
        let mut wanted: Vec<BTreeMap<String, Value>> = vec![BTreeMap::new(); new.len()];
        let marks = Values::get(written, "marks").map_or(&[][..], Values::items);
        for mark in marks {
            let from = index(Values::get(mark, "from"))?;
            let to = index(Values::get(mark, "to"))?.min(new.len());
            let key = Values::text(Values::get(mark, "key").unwrap_or(&Value::Null));
            let value = Values::get(mark, "value").cloned().unwrap_or(Value::Null);
            for marks in wanted.iter_mut().take(to).skip(from) {
                marks.insert(key.to_owned(), value.clone());
            }
        }
        let keys: BTreeSet<String> = shown
            .iter()
            .flat_map(|marks| marks.keys())
            .chain(wanted.iter().flat_map(BTreeMap::keys))
            .cloned()
            .collect();
        let same = |a: Option<&Value>, b: Option<&Value>| match (a, b) {
            (Some(a), Some(b)) => Values::same(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        for key in keys {
            let mut at = 0;
            while at < new.len() {
                let want = wanted[at].get(&key);
                if same(want, shown[at].get(&key)) {
                    at += 1;
                    continue;
                }
                let from = at;
                while at < new.len()
                    && same(wanted[at].get(&key), want)
                    && !same(shown[at].get(&key), want)
                {
                    at += 1;
                }
                self.push(
                    path,
                    Change::Mark {
                        from: u32::try_from(from).unwrap_or(u32::MAX),
                        to: u32::try_from(at).unwrap_or(u32::MAX),
                        key: key.clone(),
                        value: want.cloned(),
                        covers: runs(&ids[from..at]),
                    },
                );
            }
        }
        Ok(())
    }

    /// The written nodes in pre-order, each with its parent among them and the id it names: an
    /// `_id` the base holds, or for a list of plain values the base item its value's occurrence
    /// matches.
    fn nodes<'v>(
        &self,
        (path, kind): (&[Step], &Kind),
        lists: &Lists,
        written: &'v Value,
        base_parent: &FxHashMap<Id, Option<Id>>,
    ) -> Result<Vec<Node<'v>>, Error> {
        let Value::Array(items) = written else {
            return Err(Error::invalid("a list's value is an array"));
        };
        let mut nodes: Vec<Node<'v>> = Vec::with_capacity(items.len());
        if kind.plain() {
            let mut held: FxHashMap<Vec<u8>, VecDeque<Id>> = FxHashMap::default();
            for id in lists.of(None) {
                let value = self.base.value(path, id).unwrap_or(&Value::Null);
                held.entry(Key::of(value)).or_default().push_back(*id);
            }
            for value in items {
                let id = held.get_mut(&Key::of(value)).and_then(VecDeque::pop_front);
                nodes.push(Node {
                    id,
                    parent: None,
                    value,
                });
            }
            return Ok(nodes);
        }
        let tree = matches!(kind, Kind::Tree(_));
        let mut stack: Vec<(Option<usize>, &[Value], usize)> = vec![(None, items, 0)];
        while let Some((parent, items, at)) = stack.pop() {
            let Some(value) = items.get(at) else {
                continue;
            };
            stack.push((parent, items, at + 1));
            let id = match Values::get(value, "_id") {
                None => None,
                Some(Value::String(text)) => Some(
                    Id::parse(text)
                        .filter(|id| base_parent.contains_key(id))
                        .ok_or_else(|| {
                            Error::invalid(format!("an _id the field does not hold: {text}"))
                        })?,
                ),
                Some(_) => return Err(Error::invalid("an _id is the string a read gave")),
            };
            nodes.push(Node { id, parent, value });
            if tree {
                stack.push((
                    Some(nodes.len() - 1),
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
            Lists::read(self.base, path, tree)
        };
        // The base's nodes as the application read them: those its render reaches.
        let mut reach: Vec<(Option<Id>, Id)> = Vec::with_capacity(lists.ids.len());
        let mut walk: Vec<(Option<Id>, usize)> = vec![(None, 0)];
        let mut seen = FxHashSet::default();
        seen.reserve(lists.ids.len());
        while let Some((parent, at)) = walk.pop() {
            let Some(id) = lists.of(parent.as_ref()).get(at).copied() else {
                continue;
            };
            walk.push((parent, at + 1));
            if seen.insert(id) {
                reach.push((parent, id));
                if tree {
                    walk.push((Some(id), 0));
                }
            }
        }
        let base_parent: FxHashMap<Id, Option<Id>> =
            reach.iter().map(|(parent, id)| (*id, *parent)).collect();
        let nodes = self.nodes((path, kind), &lists, written, &base_parent)?;
        let mut kept: FxHashMap<Id, usize> = FxHashMap::default();
        kept.reserve(nodes.len());
        for (index, node) in nodes.iter().enumerate() {
            if let Some(id) = node.id {
                if kept.insert(id, index).is_some() {
                    return Err(Error::invalid(format!(
                        "an _id written twice: {}",
                        id.text()
                    )));
                }
            }
        }
        let written = Children::of(&nodes);
        let shape = Shape {
            written: &written,
            kept: &kept,
            base_parent: &base_parent,
        };
        let value = |node: &Node<'_>| {
            if kind.plain() {
                node.value.clone()
            } else {
                plain(item, node.value)
            }
        };
        let mut layouts: FxHashMap<Option<Id>, Layout> = FxHashMap::default();
        let mut minted: FxHashMap<usize, Id> = FxHashMap::default();
        let mut placed_under: FxHashMap<usize, u32> = FxHashMap::default();
        let writer = self.writer;
        // Parents in pre-order: the root, then each written node.
        for parent in std::iter::once(None).chain((0..nodes.len()).map(Some)) {
            let children = written.of_parent(parent);
            if children.is_empty() {
                continue;
            }
            let existing: Option<Option<Id>> = match parent {
                None => Some(None),
                Some(index) => nodes[index].id.map(Some),
            };
            // A list the value leaves as the base holds it moves, places and retracts nothing.
            if let Some(under) = existing {
                let held = lists.of(under.as_ref());
                if held.len() == children.len()
                    && held.iter().zip(children).all(|(id, at)| {
                        nodes[*at].id == Some(*id) && base_parent.get(id) == Some(&under)
                    })
                {
                    continue;
                }
            }
            let mut at = 0;
            while at < children.len() {
                let index = children[at];
                let node = &nodes[index];
                match (existing, node.id) {
                    (Some(under), None) => {
                        // Fresh items in a row: one placement.
                        let layout = Self::layout(&lists, under, &nodes, &shape, &mut layouts);
                        let slot = layout.new[&index];
                        let rank = layout.slots.before(slot);
                        let mut values = Vec::new();
                        while at < children.len() && nodes[children[at]].id.is_none() {
                            let fresh = children[at];
                            let layout = layouts
                                .get_mut(&under)
                                .ok_or_else(|| Error::mismatch("a list without a layout"))?;
                            layout.slots.add(layout.new[&fresh], 1);
                            minted.insert(
                                fresh,
                                Id {
                                    writer,
                                    clock: self.clock + values.len() as u64,
                                },
                            );
                            values.push(value(&nodes[fresh]));
                            at += 1;
                        }
                        self.push(
                            path,
                            Change::Place {
                                parent: under,
                                rank,
                                values,
                            },
                        );
                        continue;
                    }
                    (None, None) => {
                        let under = parent.and_then(|parent| minted.get(&parent).copied());
                        let rank = placed_under
                            .entry(parent.unwrap_or(usize::MAX))
                            .or_insert(0);
                        let mut values = Vec::new();
                        let first = *rank;
                        while at < children.len() && nodes[children[at]].id.is_none() {
                            let fresh = children[at];
                            minted.insert(
                                fresh,
                                Id {
                                    writer,
                                    clock: self.clock + values.len() as u64,
                                },
                            );
                            values.push(value(&nodes[fresh]));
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
                    (Some(under), Some(id)) => {
                        let from = base_parent[&id];
                        let layout = Self::layout(&lists, under, &nodes, &shape, &mut layouts);
                        if from == under && layout.anchors.contains(&id) {
                            at += 1;
                            continue;
                        }
                        let source = Self::layout(&lists, from, &nodes, &shape, &mut layouts);
                        let old = source.old[&id];
                        let rank_from = source.slots.before(old);
                        source.slots.add(old, -1);
                        let target = layouts
                            .get_mut(&under)
                            .ok_or_else(|| Error::mismatch("a list without a layout"))?;
                        let slot = target.new[&index];
                        let rank_to = target.slots.before(slot);
                        target.slots.add(slot, 1);
                        self.push(
                            path,
                            Change::Move {
                                from,
                                at: rank_from,
                                to: under,
                                rank: rank_to,
                                id,
                            },
                        );
                    }
                    (None, Some(id)) => {
                        let from = base_parent[&id];
                        let under = parent.and_then(|parent| minted.get(&parent).copied());
                        let source = Self::layout(&lists, from, &nodes, &shape, &mut layouts);
                        let old = source.old[&id];
                        let rank_from = source.slots.before(old);
                        source.slots.add(old, -1);
                        let rank = placed_under
                            .entry(parent.unwrap_or(usize::MAX))
                            .or_insert(0);
                        self.push(
                            path,
                            Change::Move {
                                from,
                                at: rank_from,
                                to: under,
                                rank: *rank,
                                id,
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
            if kept.contains_key(id) || parent.is_some_and(|parent| !kept.contains_key(&parent)) {
                continue;
            }
            let layout = Self::layout(&lists, *parent, &nodes, &shape, &mut layouts);
            let slot = layout.old[id];
            let rank = layout.slots.before(slot);
            layout.slots.add(slot, -1);
            self.push(
                path,
                Change::Retract {
                    parent: *parent,
                    rank,
                    id: *id,
                },
            );
        }
        // Each item's fields, in pre-order; a plain value has none, and an item the value leaves
        // as the base renders it changes none.
        if kind.plain() {
            return Ok(());
        }
        for (index, node) in nodes.iter().enumerate() {
            let (id, fresh) = match node.id {
                Some(id) if self.base.same_item(path, &id, node.value) => continue,
                Some(id) => (id, false),
                None => (minted[&index], true),
            };
            let at = Step::child(path, Step::Item(id));
            self.container(&at, node.value, fresh)?;
        }
        Ok(())
    }

    fn layout<'l>(
        lists: &Lists,
        parent: Option<Id>,
        nodes: &[Node<'_>],
        shape: &Shape<'_>,
        layouts: &'l mut FxHashMap<Option<Id>, Layout>,
    ) -> &'l mut Layout {
        layouts.entry(parent).or_insert_with(|| {
            let old = lists.of(parent.as_ref());
            let held: FxHashMap<Id, usize> =
                old.iter().enumerate().map(|(at, id)| (*id, at)).collect();
            let index = match parent {
                None => Some(None),
                Some(id) => shape.kept.get(&id).map(|at| Some(*at)),
            };
            let written: &[usize] = index.map_or(&[], |index| shape.written.of_parent(index));
            let base_parent = shape.base_parent;
            let staying: Vec<usize> = written
                .iter()
                .copied()
                .filter(|at| {
                    nodes[*at]
                        .id
                        .is_some_and(|id| base_parent.get(&id) == Some(&parent))
                })
                .collect();
            let keys: Vec<usize> = staying
                .iter()
                .map(|at| nodes[*at].id.map_or(0, |id| held[&id]))
                .collect();
            let anchors: FxHashSet<Id> = lis(&keys)
                .into_iter()
                .filter_map(|at| nodes[staying[at]].id)
                .collect();
            let gaps = anchors.len();
            let mut by_gap_new: Vec<Vec<usize>> = vec![Vec::new(); gaps + 1];
            let mut gap = 0;
            for at in written {
                match nodes[*at].id {
                    Some(id) if anchors.contains(&id) => gap += 1,
                    _ => by_gap_new[gap].push(*at),
                }
            }
            let mut by_gap_old: Vec<Vec<Id>> = vec![Vec::new(); gaps + 1];
            let mut order_anchor: Vec<Id> = Vec::new();
            let mut gap = 0;
            for id in old {
                if anchors.contains(id) {
                    order_anchor.push(*id);
                    gap += 1;
                } else {
                    by_gap_old[gap].push(*id);
                }
            }
            let mut slots = 0;
            let mut old_slot = FxHashMap::default();
            let mut new_slot = FxHashMap::default();
            for gap in 0..=gaps {
                for at in &by_gap_new[gap] {
                    new_slot.insert(*at, slots);
                    slots += 1;
                }
                for id in &by_gap_old[gap] {
                    old_slot.insert(*id, slots);
                    slots += 1;
                }
                if let Some(anchor) = order_anchor.get(gap) {
                    old_slot.insert(*anchor, slots);
                    slots += 1;
                }
            }
            let mut fenwick = Fenwick::new(slots);
            for slot in old_slot.values() {
                fenwick.add(*slot, 1);
            }
            Layout {
                slots: fenwick,
                old: old_slot,
                new: new_slot,
                anchors,
            }
        })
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
fn runs(ids: &[Id]) -> Vec<(Id, u32)> {
    let mut out: Vec<(Id, u32)> = Vec::new();
    for id in ids {
        match out.last_mut() {
            Some((first, count)) if first.add(*count - 1).precedes(id) => *count += 1,
            _ => out.push((*id, 1)),
        }
    }
    out
}

/// The common prefix and suffix of a text and its written value.
fn trim<T>(chars: &[T], new: &[char], ch: impl Fn(&T) -> char) -> (usize, usize) {
    let prefix = chars
        .iter()
        .zip(new)
        .take_while(|(char, written)| ch(char) == **written)
        .count();
    let suffix = chars[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(char, written)| ch(char) == **written)
        .count();
    (prefix, suffix)
}
