//! A field's visible identity-bearing state (protocol R1): every container at its path, with the
//! ids of what renders, and the canonical ops applied to it by visible rank, each checked against
//! the ids it expects. Beside what renders it keeps only what the sequencer's laws read: which items
//! were retracted, and each placement's tag (the order its entry and op ran in), which picks the
//! placement that wins when two moves of one item meet.
//!
//! A rich text's marks are kept per scalar as they render. A scalar an insert places takes, per
//! key, the value both its visible neighbours render, and no other: the visible rule, which the
//! device predicts exactly because it reads only what renders.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::op::{path_bytes, Canon, Id, Op, Path, Step};
use crate::schema::Kind;
use crate::value::{hex, Value};

/// The order a placement was made in: its entry's seq (or, in a device's view, past every seq,
/// its record's counter) and its op's index.
pub type Tag = (u64, u32);

/// Tags of a view's own records stand past every canonical seq.
pub const VIEW: u64 = 1 << 62;

#[derive(Clone, Debug)]
pub struct Atom {
    pub id: Id,
    pub tag: Tag,
}

#[derive(Clone, Debug)]
pub struct Char {
    pub id: Id,
    pub ch: char,
    pub marks: BTreeMap<String, Value>,
}

/// A list's items, or a tree's nodes under each parent (`None`: the list, or the root).
#[derive(Clone, Debug, Default)]
pub struct Seq {
    pub lists: BTreeMap<Option<Id>, Vec<Atom>>,
    /// Each placed item's lists, one per visible placement: one, except while a merge settles.
    pub at: HashMap<Id, Vec<Option<Id>>>,
}

impl Seq {
    #[must_use]
    pub fn list(&self, parent: Option<&Id>) -> &[Atom] {
        self.lists.get(&parent.copied()).map_or(&[], Vec::as_slice)
    }

    /// Every visible placement of `id`: its list and index.
    #[must_use]
    pub fn places(&self, id: &Id) -> Vec<(Option<Id>, usize)> {
        let mut out = Vec::new();
        let mut parents = self.at.get(id).cloned().unwrap_or_default();
        parents.sort();
        parents.dedup();
        for parent in parents {
            for (index, atom) in self.list(parent.as_ref()).iter().enumerate() {
                if atom.id == *id {
                    out.push((parent, index));
                }
            }
        }
        out
    }

    /// The parent a node is placed under, when it is placed once.
    #[must_use]
    pub fn parent(&self, id: &Id) -> Option<Option<Id>> {
        match self.at.get(id).map(Vec::as_slice) {
            Some([parent]) => Some(*parent),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Container {
    Text(Vec<Char>),
    Seq(Seq),
    Map(BTreeMap<String, Value>),
    Set(BTreeMap<Vec<u8>, Value>),
    Count(f64),
    Cell(Value),
}

impl Container {
    fn new(kind: &Kind) -> Self {
        match kind {
            Kind::Text | Kind::Rich => Self::Text(Vec::new()),
            Kind::List(_) | Kind::Tree(_) => Self::Seq(Seq {
                lists: BTreeMap::new(),
                at: HashMap::new(),
            }),
            Kind::Map(_) => Self::Map(BTreeMap::new()),
            Kind::Set => Self::Set(BTreeMap::new()),
            Kind::Count => Self::Count(0.0),
            Kind::Cell => Self::Cell(Value::Null),
        }
    }
}

#[derive(Clone, Debug)]
pub struct State {
    pub kind: Kind,
    pub boxes: BTreeMap<Vec<u8>, Container>,
    pub retracted: HashSet<Id>,
}

/// The kind at `path` under `kind`.
#[must_use]
pub fn kind_at<'a>(kind: &'a Kind, path: &[Step]) -> Option<&'a Kind> {
    let mut kind = kind;
    for step in path {
        kind = match step {
            Step::Key(key) => kind.field(key)?,
            Step::Item(_) => kind.item()?,
        };
    }
    Some(kind)
}

#[must_use]
pub fn child(path: &[Step], step: Step) -> Path {
    let mut out = path.to_vec();
    out.push(step);
    out
}

fn mismatch(what: &str, path: &[Step]) -> String {
    format!("kinds: an op's expected id does not hold ({what} at {path:?})")
}

impl State {
    #[must_use]
    pub fn new(kind: Kind) -> Self {
        let mut state = Self {
            kind,
            boxes: BTreeMap::new(),
            retracted: HashSet::new(),
        };
        let kind = state.kind.clone();
        state.create(&[], &kind);
        state
    }

    fn create(&mut self, path: &[Step], kind: &Kind) {
        self.boxes.insert(path_bytes(path), Container::new(kind));
        if let Kind::Map(fields) = kind {
            for (key, nested) in fields {
                self.create(&child(path, Step::Key(key.clone())), nested);
            }
        }
    }

    #[must_use]
    pub fn get(&self, path: &[Step]) -> Option<&Container> {
        self.boxes.get(&path_bytes(path))
    }

    #[must_use]
    pub fn text(&self, path: &[Step]) -> &[Char] {
        match self.get(path) {
            Some(Container::Text(chars)) => chars,
            _ => &[],
        }
    }

    #[must_use]
    pub fn seq(&self, path: &[Step]) -> Option<&Seq> {
        match self.get(path) {
            Some(Container::Seq(seq)) => Some(seq),
            _ => None,
        }
    }

    /// The visible length of a text, or of one list of a list or tree.
    #[must_use]
    pub fn len(&self, path: &[Step], parent: Option<&Id>) -> u32 {
        let len = match self.get(path) {
            Some(Container::Text(chars)) => chars.len(),
            Some(Container::Seq(seq)) => seq.list(parent).len(),
            _ => 0,
        };
        u32::try_from(len).unwrap_or(u32::MAX)
    }

    /// The id at visible rank `rank` of a text or of one list.
    #[must_use]
    pub fn id(&self, path: &[Step], parent: Option<&Id>, rank: u32) -> Option<Id> {
        match self.get(path) {
            Some(Container::Text(chars)) => chars.get(rank as usize).map(|char| char.id),
            Some(Container::Seq(seq)) => seq.list(parent).get(rank as usize).map(|atom| atom.id),
            _ => None,
        }
    }

    /// The id left of rank `rank`, as an insert there expects it.
    #[must_use]
    pub fn left(&self, path: &[Step], parent: Option<&Id>, rank: u32) -> Option<Id> {
        rank.checked_sub(1)
            .and_then(|left| self.id(path, parent, left))
    }

    /// Apply a canonical op, its expected ids checked first.
    #[expect(clippy::too_many_lines, reason = "one arm per op")]
    pub fn apply(&mut self, canon: &Canon, tag: Tag) -> Result<(), String> {
        let path = &canon.path;
        let key = path_bytes(path);
        let mut created: Vec<(Id, Value)> = Vec::new();
        let mut retract: Vec<Id> = Vec::new();
        let tree = matches!(kind_at(&self.kind, path), Some(Kind::Tree(_)));
        let Some(container) = self.boxes.get_mut(&key) else {
            return Err(format!(
                "kinds: no container at {path:?} for {:?}",
                canon.op
            ));
        };
        match (&canon.op, container) {
            (
                Op::Insert {
                    rank,
                    left,
                    first,
                    text,
                },
                Container::Text(chars),
            ) => {
                let at = *rank as usize;
                if at > chars.len() || *left != at.checked_sub(1).map(|left| chars[left].id) {
                    return Err(mismatch("insert", path));
                }
                let inherit: BTreeMap<String, Value> = match (at.checked_sub(1), chars.get(at)) {
                    (Some(before), Some(after)) => chars[before]
                        .marks
                        .iter()
                        .filter(|(key, value)| after.marks.get(*key) == Some(*value))
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect(),
                    _ => BTreeMap::new(),
                };
                let fresh: Vec<Char> = text
                    .chars()
                    .zip(0u32..)
                    .map(|(ch, offset)| Char {
                        id: first.add(offset),
                        ch,
                        marks: inherit.clone(),
                    })
                    .collect();
                chars.splice(at..at, fresh);
            }
            (Op::Delete { rank, len, first }, Container::Text(chars)) => {
                let at = *rank as usize;
                if at + *len as usize > chars.len() || chars[at].id != *first {
                    return Err(mismatch("delete", path));
                }
                chars.drain(at..at + *len as usize);
            }
            (
                Op::Mark {
                    rank,
                    len,
                    key,
                    value,
                    first,
                    last,
                },
                Container::Text(chars),
            ) => {
                let at = *rank as usize;
                let end = at + *len as usize;
                if *len == 0
                    || end > chars.len()
                    || chars[at].id != *first
                    || chars[end - 1].id != *last
                {
                    return Err(mismatch("mark", path));
                }
                for char in &mut chars[at..end] {
                    match value {
                        Some(value) => char.marks.insert(key.clone(), value.clone()),
                        None => char.marks.remove(key),
                    };
                }
            }
            (
                Op::Place {
                    parent,
                    rank,
                    left,
                    items,
                },
                Container::Seq(seq),
            ) => {
                let list = seq.lists.entry(*parent).or_default();
                let at = *rank as usize;
                if at > list.len() || *left != at.checked_sub(1).map(|left| list[left].id) {
                    return Err(mismatch("place", path));
                }
                list.splice(at..at, items.iter().map(|(id, _)| Atom { id: *id, tag }));
                for (id, value) in items {
                    seq.at.entry(*id).or_default().push(*parent);
                    if let Some(value) = value {
                        created.push((*id, value.clone()));
                    }
                }
            }
            (
                Op::Unplace {
                    parent,
                    rank,
                    len,
                    first,
                    retract: retracts,
                },
                Container::Seq(seq),
            ) => {
                let list = seq.lists.entry(*parent).or_default();
                let at = *rank as usize;
                let end = at + *len as usize;
                if end > list.len() || list[at].id != *first {
                    return Err(mismatch("unplace", path));
                }
                let gone: Vec<Id> = list.drain(at..end).map(|atom| atom.id).collect();
                for id in gone {
                    if let Some(parents) = seq.at.get_mut(&id) {
                        if let Some(index) = parents.iter().position(|held| held == parent) {
                            parents.remove(index);
                        }
                        if parents.is_empty() {
                            seq.at.remove(&id);
                        }
                    }
                    if *retracts {
                        retract.push(id);
                    }
                }
                if tree {
                    let mut at = 0;
                    while at < retract.len() {
                        let parent = Some(retract[at]);
                        retract.extend(seq.list(parent.as_ref()).iter().map(|atom| atom.id));
                        at += 1;
                    }
                }
            }
            (Op::Assign { key, value }, Container::Map(fields)) => {
                fields.insert(key.clone(), value.clone());
            }
            (Op::Unset { key }, Container::Map(fields)) => {
                fields.remove(key);
            }
            (Op::Add { value }, Container::Set(members)) => {
                members.insert(value.bytes(), value.clone());
            }
            (Op::Remove { value }, Container::Set(members)) => {
                members.remove(&value.bytes());
            }
            (Op::Count { value }, Container::Count(count)) => *count = *value,
            (Op::Cell { value }, Container::Cell(cell)) => *cell = value.clone(),
            _ => return Err(format!("kinds: an op of another kind at {path:?}")),
        }
        self.retracted.extend(retract);
        if !created.is_empty() {
            let Some(item) = kind_at(&self.kind, path).and_then(Kind::item).cloned() else {
                return Err(format!("kinds: items placed outside a list at {path:?}"));
            };
            for (id, value) in created {
                let at = child(path, Step::Item(id));
                self.create(&at, &item);
                if let (Some(Container::Map(fields)), Value::Obj(plain)) =
                    (self.boxes.get_mut(&path_bytes(&at)), value)
                {
                    fields.extend(plain);
                }
            }
        }
        Ok(())
    }

    /// The value an application reads at `path`.
    #[must_use]
    pub fn render(&self, path: &[Step]) -> Value {
        let Some(kind) = kind_at(&self.kind, path) else {
            return Value::Null;
        };
        match (kind, self.get(path)) {
            (Kind::Text, Some(Container::Text(chars))) => {
                Value::Str(chars.iter().map(|char| char.ch).collect())
            }
            (Kind::Rich, Some(Container::Text(chars))) => {
                let mut marks = Vec::new();
                for (from, to, key, value) in mark_runs(chars) {
                    let mut fields = BTreeMap::new();
                    fields.insert("from".to_owned(), Value::Num(f64::from(from)));
                    fields.insert("to".to_owned(), Value::Num(f64::from(to)));
                    fields.insert("key".to_owned(), Value::Str(key));
                    fields.insert("value".to_owned(), value);
                    marks.push(Value::Obj(fields));
                }
                let mut fields = BTreeMap::new();
                fields.insert(
                    "text".to_owned(),
                    Value::Str(chars.iter().map(|char| char.ch).collect()),
                );
                fields.insert("marks".to_owned(), Value::Arr(marks));
                Value::Obj(fields)
            }
            (Kind::List(_), Some(Container::Seq(seq))) => Value::Arr(
                seq.list(None)
                    .iter()
                    .map(|atom| self.item(path, &atom.id))
                    .collect(),
            ),
            (Kind::Tree(_), Some(Container::Seq(seq))) => {
                let mut seen = HashSet::new();
                Value::Arr(self.nodes(path, seq, None, &mut seen))
            }
            (Kind::Map(fields), Some(Container::Map(plain))) => {
                let mut out = plain.clone();
                for (key, _) in fields {
                    out.insert(
                        key.clone(),
                        self.render(&child(path, Step::Key(key.clone()))),
                    );
                }
                Value::Obj(out)
            }
            (Kind::Set, Some(Container::Set(members))) => {
                Value::Arr(members.values().cloned().collect())
            }
            (Kind::Count, Some(Container::Count(count))) => Value::Num(*count),
            (Kind::Cell, Some(Container::Cell(value))) => value.clone(),
            _ => Value::Null,
        }
    }

    fn item(&self, path: &[Step], id: &Id) -> Value {
        let mut value = self.render(&child(path, Step::Item(*id)));
        if let Value::Obj(fields) = &mut value {
            fields.insert("_id".to_owned(), Value::Str(hex(id)));
        }
        value
    }

    fn nodes(
        &self,
        path: &[Step],
        seq: &Seq,
        parent: Option<&Id>,
        seen: &mut HashSet<Id>,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        for atom in seq.list(parent) {
            if !seen.insert(atom.id) {
                continue;
            }
            let mut node = self.item(path, &atom.id);
            let children = self.nodes(path, seq, Some(&atom.id), seen);
            if let Value::Obj(fields) = &mut node {
                fields.insert("children".to_owned(), Value::Arr(children));
            }
            out.push(node);
        }
        out
    }
}

/// A rich text's marks as they render: per key, each maximal run of visible scalars with one
/// value, as `(from, to, key, value)` ordered by `from`, then key.
#[must_use]
pub fn mark_runs(chars: &[Char]) -> Vec<(u32, u32, String, Value)> {
    let keys: BTreeSet<&String> = chars.iter().flat_map(|char| char.marks.keys()).collect();
    let mut runs = Vec::new();
    for key in keys {
        let mut open: Option<(usize, &Value)> = None;
        for (at, char) in chars.iter().enumerate() {
            let here = char.marks.get(key);
            match (open, here) {
                (Some((_, value)), Some(next)) if value == next => {}
                (Some((from, value)), _) => {
                    runs.push((from, at, key.clone(), value.clone()));
                    open = here.map(|next| (at, next));
                }
                (None, Some(next)) => open = Some((at, next)),
                (None, None) => {}
            }
        }
        if let Some((from, value)) = open {
            runs.push((from, chars.len(), key.clone(), value.clone()));
        }
    }
    runs.sort_by(|a, b| (a.0, &a.2).cmp(&(b.0, &b.2)));
    runs.into_iter()
        .map(|(from, to, key, value)| {
            (
                u32::try_from(from).unwrap_or(u32::MAX),
                u32::try_from(to).unwrap_or(u32::MAX),
                key,
                value,
            )
        })
        .collect()
}
