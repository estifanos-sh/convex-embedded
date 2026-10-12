//! The write law (AGENTS.md, "Fields"): the edits a written value authors against its base, per
//! kind, for the device's record and the deployment's compile alike, so model A compares bytes.
//!
//! - text: the common prefix and suffix trimmed, the window between one delete and one insert
//!   (the prototype's one hunk; the product diffs the window by Myers);
//! - rich text: the text's edits, then per key the runs whose written mark differs from what the
//!   visible rule renders after them, assigned or retracted;
//! - list and tree: per list, the items outside the longest run the base already orders (LIS)
//!   move, an item without `_id` is placed, a node under a new parent moves there, and an `_id`
//!   the value drops is retracted (a tree node with its subtree), after every move; then each
//!   item's fields as a map;
//! - map: each plain key assigned or unset, each nested key by its kind;
//! - set: the members dropped, then the members added, by member key;
//! - count: the difference; cell: the value.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::op::{Change, Edit, Id, Step};
use crate::schema::Kind;
use crate::state::{child, kind_at, Char, Container, Seq, State};
use crate::value::{unhex, Value};
use proto::Writer;

pub struct Diff<'a> {
    state: &'a State,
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
    old: HashMap<Id, usize>,
    /// Each written child's slot, by its index among the written nodes.
    new: HashMap<usize, usize>,
    anchors: BTreeSet<Id>,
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
    written: &'s HashMap<Option<usize>, Vec<usize>>,
    kept: &'s HashMap<Id, usize>,
    base_parent: &'s HashMap<Id, Option<Id>>,
}

/// A written node: its id when it names one, its parent among the written nodes, and its value.
struct Node<'v> {
    id: Option<Id>,
    parent: Option<usize>,
    value: &'v Value,
}

fn plain(item: Option<&Kind>, value: &Value) -> Value {
    let Value::Obj(fields) = value else {
        return Value::Obj(BTreeMap::new());
    };
    Value::Obj(
        fields
            .iter()
            .filter(|(key, _)| {
                *key != "_id"
                    && *key != "children"
                    && item.and_then(|kind| kind.field(key)).is_none()
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

impl<'a> Diff<'a> {
    /// The edits `written` authors against `state`'s root, minting `writer`'s clock from `clock`.
    pub fn edits(
        state: &'a State,
        written: &Value,
        writer: Writer,
        clock: u64,
    ) -> Result<Vec<Edit>, String> {
        let mut diff = Self {
            state,
            writer,
            clock,
            edits: Vec::new(),
        };
        diff.container(&[], written, false)?;
        Ok(diff.edits)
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
    fn container(&mut self, path: &[Step], written: &Value, fresh: bool) -> Result<(), String> {
        let state = self.state;
        let Some(kind) = kind_at(&state.kind, path) else {
            return Err(format!("kinds: no kind at {path:?}"));
        };
        let base = if fresh { None } else { state.get(path) };
        match kind {
            Kind::Text => {
                let chars = match base {
                    Some(Container::Text(chars)) => chars.as_slice(),
                    _ => &[],
                };
                self.text(path, chars, written.text());
            }
            Kind::Rich => {
                let chars = match base {
                    Some(Container::Text(chars)) => chars.as_slice(),
                    _ => &[],
                };
                self.rich(path, chars, written);
            }
            Kind::Count => {
                let held = match base {
                    Some(Container::Count(count)) => *count,
                    _ => 0.0,
                };
                let value = written.number();
                if value.to_bits() != held.to_bits() {
                    self.push(
                        path,
                        Change::Count {
                            delta: value - held,
                        },
                    );
                }
            }
            Kind::Cell => {
                let held = match base {
                    Some(Container::Cell(value)) => value.clone(),
                    _ => Value::Null,
                };
                if held.bytes() != written.bytes() {
                    self.push(
                        path,
                        Change::Cell {
                            value: written.clone(),
                        },
                    );
                }
            }
            Kind::Set => {
                let empty = BTreeMap::new();
                let held = match base {
                    Some(Container::Set(members)) => members,
                    _ => &empty,
                };
                let wanted: BTreeMap<Vec<u8>, &Value> = written
                    .items()
                    .iter()
                    .map(|value| (value.bytes(), value))
                    .collect();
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
            }
            Kind::Map(fields) => {
                self.map(path, kind, fields, base, written, fresh)?;
            }
            Kind::List(_) | Kind::Tree(_) => {
                let empty = Seq::default();
                let seq = match base {
                    Some(Container::Seq(seq)) => seq,
                    _ => &empty,
                };
                self.seq(path, kind, seq, written)?;
            }
        }
        Ok(())
    }

    fn map(
        &mut self,
        path: &[Step],
        kind: &Kind,
        fields: &[(String, Kind)],
        base: Option<&Container>,
        written: &Value,
        item: bool,
    ) -> Result<(), String> {
        let empty = BTreeMap::new();
        let held = match base {
            Some(Container::Map(plain)) => plain,
            _ => &empty,
        };
        if !item {
            let Value::Obj(wrote) = plain(Some(kind), written) else {
                return Ok(());
            };
            let keys: BTreeSet<&String> = held.keys().chain(wrote.keys()).collect();
            for key in keys {
                match (held.get(key), wrote.get(key)) {
                    (_, Some(value)) if held.get(key).map(Value::bytes) != Some(value.bytes()) => {
                        self.push(
                            path,
                            Change::Assign {
                                key: key.clone(),
                                value: value.clone(),
                            },
                        );
                    }
                    (Some(_), None) => self.push(path, Change::Unset { key: key.clone() }),
                    _ => {}
                }
            }
        }
        for (key, _) in fields {
            if let Some(nested) = written.get(key) {
                self.container(
                    &child(path, Step::Key(key.clone())),
                    nested,
                    item && base.is_none(),
                )?;
            }
        }
        Ok(())
    }

    fn text(&mut self, path: &[Step], chars: &[Char], written: &str) {
        let new: Vec<char> = written.chars().collect();
        let (prefix, suffix) = trim(chars, &new);
        let rank = u32::try_from(prefix).unwrap_or(u32::MAX);
        let removed = chars.len() - prefix - suffix;
        if removed > 0 {
            self.push(
                path,
                Change::Delete {
                    rank,
                    len: u32::try_from(removed).unwrap_or(u32::MAX),
                },
            );
        }
        if new.len() - suffix > prefix {
            self.push(
                path,
                Change::Insert {
                    rank,
                    text: new[prefix..new.len() - suffix].iter().collect(),
                },
            );
        }
    }

    fn rich(&mut self, path: &[Step], chars: &[Char], written: &Value) {
        let text = written.get("text").map_or("", Value::text);
        let new: Vec<char> = text.chars().collect();
        let (prefix, suffix) = trim(chars, &new);
        let first = self.clock;
        self.text(path, chars, text);
        let inserted = new.len() - prefix - suffix;
        // What renders after the text's edits: the base's marks where it keeps its scalars, and
        // the visible rule's on what it inserts.
        let inherit: BTreeMap<String, Value> = match (prefix.checked_sub(1), chars.len() - suffix) {
            (Some(before), after) if suffix > 0 => chars[before]
                .marks
                .iter()
                .filter(|(key, value)| chars[after].marks.get(*key) == Some(*value))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            _ => BTreeMap::new(),
        };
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
            shown.push(&inherit);
        }
        for char in &chars[chars.len() - suffix..] {
            ids.push(char.id);
            shown.push(&char.marks);
        }
        let mut wanted: Vec<BTreeMap<String, Value>> = vec![BTreeMap::new(); new.len()];
        for mark in written.get("marks").map_or(&[][..], Value::items) {
            let from = mark.get("from").map_or(0.0, Value::number);
            let to = mark.get("to").map_or(0.0, Value::number);
            let key = mark.get("key").map_or("", Value::text);
            let value = mark.get("value").cloned().unwrap_or(Value::Null);
            let (from, to) = (index(from), index(to).min(new.len()));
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
        for key in keys {
            let mut at = 0;
            while at < new.len() {
                let want = wanted[at].get(&key);
                if want == shown[at].get(&key) {
                    at += 1;
                    continue;
                }
                let from = at;
                while at < new.len() && wanted[at].get(&key) == want && shown[at].get(&key) != want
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
                        first: ids[from],
                        last: ids[at - 1],
                    },
                );
            }
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "the list law, parent by parent, then retractions"
    )]
    fn seq(
        &mut self,
        path: &[Step],
        kind: &Kind,
        seq: &Seq,
        written: &Value,
    ) -> Result<(), String> {
        let tree = matches!(kind, Kind::Tree(_));
        let item = kind.item();
        // The written nodes in pre-order, each with its parent among them.
        let mut nodes: Vec<Node<'_>> = Vec::new();
        let mut stack: Vec<(Option<usize>, &[Value], usize)> = vec![(None, written.items(), 0)];
        while let Some((parent, items, at)) = stack.pop() {
            let Some(value) = items.get(at) else {
                continue;
            };
            stack.push((parent, items, at + 1));
            let id = match value.get("_id") {
                Some(Value::Str(text)) => Some(
                    unhex(text)
                        .ok_or_else(|| format!("kinds: an _id that names no item ({text})"))?,
                ),
                _ => None,
            };
            nodes.push(Node { id, parent, value });
            if tree {
                stack.push((
                    Some(nodes.len() - 1),
                    value.get("children").map_or(&[][..], Value::items),
                    0,
                ));
            }
        }
        // The base's nodes as the application read them: those its render reaches.
        let mut reach: Vec<(Option<Id>, Id)> = Vec::new();
        let mut walk: Vec<(Option<Id>, usize)> = vec![(None, 0)];
        let mut seen = BTreeSet::new();
        while let Some((parent, at)) = walk.pop() {
            let Some(atom) = seq.list(parent.as_ref()).get(at) else {
                continue;
            };
            walk.push((parent, at + 1));
            if seen.insert(atom.id) {
                reach.push((parent, atom.id));
                if tree {
                    walk.push((Some(atom.id), 0));
                }
            }
        }
        let base_parent: HashMap<Id, Option<Id>> =
            reach.iter().map(|(parent, id)| (*id, *parent)).collect();
        let mut kept: HashMap<Id, usize> = HashMap::new();
        for (index, node) in nodes.iter().enumerate() {
            if let Some(id) = node.id {
                if !base_parent.contains_key(&id) || kept.insert(id, index).is_some() {
                    return Err(format!(
                        "kinds: an _id the base does not hold once ({id:?})"
                    ));
                }
            }
        }
        // Each written node's children, by its index (the root's under `None`).
        let mut written: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        for (index, node) in nodes.iter().enumerate() {
            written.entry(node.parent).or_default().push(index);
        }
        let shape = Shape {
            written: &written,
            kept: &kept,
            base_parent: &base_parent,
        };
        let mut layouts: HashMap<Option<Id>, Layout> = HashMap::new();
        let mut minted: HashMap<usize, Id> = HashMap::new();
        let mut placed_under: HashMap<usize, u32> = HashMap::new();
        let writer = self.writer;
        // Parents in pre-order: the root, then each written node.
        let parents: Vec<Option<usize>> = std::iter::once(None)
            .chain((0..nodes.len()).map(Some))
            .collect();
        for parent in parents {
            let Some(children) = written.get(&parent) else {
                continue;
            };
            let children = children.clone();
            if children.is_empty() {
                continue;
            }
            let existing: Option<Option<Id>> = match parent {
                None => Some(None),
                Some(index) => nodes[index].id.map(Some),
            };
            let mut at = 0;
            while at < children.len() {
                let index = children[at];
                let node = &nodes[index];
                match (existing, node.id) {
                    (Some(under), None) => {
                        // Fresh items in a row: one placement.
                        let layout = Self::layout(seq, under, &nodes, &shape, &mut layouts);
                        let slot = layout.new[&index];
                        let rank = layout.slots.before(slot);
                        let mut values = Vec::new();
                        while at < children.len() && nodes[children[at]].id.is_none() {
                            let fresh = children[at];
                            let layout = layouts.get_mut(&under).ok_or("kinds: no layout")?;
                            layout.slots.add(layout.new[&fresh], 1);
                            minted.insert(
                                fresh,
                                Id {
                                    writer,
                                    clock: self.clock + values.len() as u64,
                                },
                            );
                            values.push(plain(item, nodes[fresh].value));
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
                            values.push(plain(item, nodes[fresh].value));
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
                        let layout = Self::layout(seq, under, &nodes, &shape, &mut layouts);
                        if from == under && layout.anchors.contains(&id) {
                            at += 1;
                            continue;
                        }
                        let source = Self::layout(seq, from, &nodes, &shape, &mut layouts);
                        let old = source.old[&id];
                        let rank_from = source.slots.before(old);
                        source.slots.add(old, -1);
                        let target = layouts.get_mut(&under).ok_or("kinds: no layout")?;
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
                        let source = Self::layout(seq, from, &nodes, &shape, &mut layouts);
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
            let layout = Self::layout(seq, *parent, &nodes, &shape, &mut layouts);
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
        // Each item's fields, in pre-order.
        for (index, node) in nodes.iter().enumerate() {
            let (id, fresh) = match node.id {
                Some(id) => (id, false),
                None => (minted[&index], true),
            };
            let at = child(path, Step::Item(id));
            self.container(&at, node.value, fresh)?;
        }
        Ok(())
    }

    fn layout<'l>(
        seq: &Seq,
        parent: Option<Id>,
        nodes: &[Node<'_>],
        shape: &Shape<'_>,
        layouts: &'l mut HashMap<Option<Id>, Layout>,
    ) -> &'l mut Layout {
        layouts.entry(parent).or_insert_with(|| {
            let old: Vec<Id> = seq
                .list(parent.as_ref())
                .iter()
                .map(|atom| atom.id)
                .collect();
            let held: HashMap<Id, usize> =
                old.iter().enumerate().map(|(at, id)| (*id, at)).collect();
            let index = match parent {
                None => Some(None),
                Some(id) => shape.kept.get(&id).map(|at| Some(*at)),
            };
            let written: Vec<usize> = index
                .and_then(|index| shape.written.get(&index))
                .cloned()
                .unwrap_or_default();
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
            let anchors: BTreeSet<Id> = lis(&keys)
                .into_iter()
                .filter_map(|at| nodes[staying[at]].id)
                .collect();
            let gaps = anchors.len();
            let mut by_gap_new: Vec<Vec<usize>> = vec![Vec::new(); gaps + 1];
            let mut gap = 0;
            for at in &written {
                match nodes[*at].id {
                    Some(id) if anchors.contains(&id) => gap += 1,
                    _ => by_gap_new[gap].push(*at),
                }
            }
            let mut by_gap_old: Vec<Vec<Id>> = vec![Vec::new(); gaps + 1];
            let mut order_anchor: Vec<Id> = Vec::new();
            let mut gap = 0;
            for id in &old {
                if anchors.contains(id) {
                    order_anchor.push(*id);
                    gap += 1;
                } else {
                    by_gap_old[gap].push(*id);
                }
            }
            let mut slots = 0;
            let mut old_slot = HashMap::new();
            let mut new_slot = HashMap::new();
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

fn index(value: f64) -> usize {
    if value <= 0.0 {
        0
    } else {
        // The marks an application writes are integral character offsets.
        format!("{value:.0}").parse().unwrap_or(0)
    }
}

/// The common prefix and suffix of a text and its written value.
fn trim(chars: &[Char], new: &[char]) -> (usize, usize) {
    let prefix = chars
        .iter()
        .zip(new)
        .take_while(|(char, ch)| char.ch == **ch)
        .count();
    let suffix = chars[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(char, ch)| char.ch == **ch)
        .count();
    (prefix, suffix)
}
