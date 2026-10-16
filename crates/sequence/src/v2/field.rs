//! A field (architecture v2 §4.7): its schema's containers, each held by a handle its path
//! resolves to once, and nested in its parent's slot by its root. A map's nested keys are made with
//! the map, and a list item's or tree node's map with the placement that first places the item,
//! kept for the field's life whether the item renders or not. A container that changes marks the
//! slots above it up to the field's root; a root read rehashes only those, deepest first.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use value::{Object, Value};

use crate::digest::{Digest, Grammar};
use crate::error::Error;
use crate::id::{Id, Writer};
use crate::op::{Change, Edit as Positional, Path, Step};
use crate::schema::Kind;
use crate::shared::{Map as _, Slab as _, Slots, Sorted};

use super::keyed::{KeyedEdit, Map, Set};
use super::list::{List, Settle};
use super::mint::Mint;
use super::ops::{Edit, EditForm, Op, OpForm};
use super::store::Nodes;
use super::tag::Tag;
use super::text::{Placed, Placing, Text};
use super::view::Hashes;

/// A container's content.
#[derive(Clone, Debug)]
pub enum Container {
    Text(Box<Text>),
    List(Box<List>),
    Map(Map),
    Set(Set),
    Count(f64),
    /// `None` until assigned: its map renders the key only once it is.
    Cell(Option<Value>),
}

/// The slot a container fills in its parent: a map's key, or a list item's or tree node's.
#[derive(Clone, Debug)]
enum Link {
    Key(String),
    Item(Id),
}

#[derive(Clone, Debug)]
struct Node {
    path: Path,
    kind: Arc<Kind>,
    body: Container,
    parent: Option<(u32, Link)>,
    /// A map's nested keys' containers.
    keys: BTreeMap<String, u32>,
    /// Changed since its root was last read, and so every container above it.
    dirty: bool,
    root: [u8; 32],
}

/// A field's containers in tables a clone shares, so a version or a `B` costs a count.
#[derive(Clone, Debug)]
pub struct Field {
    pub kind: Kind,
    nodes: Slots<Node>,
    /// Each list item's or tree node's container, by its list's handle and its id.
    items: Sorted<(u32, Id), u32>,
    /// The next page container a tree's sibling list takes: past every handle.
    spare: u32,
}

/// A count's difference as the double its sum is.
#[expect(
    clippy::cast_precision_loss,
    reason = "a write law difference is an integer below 2^53"
)]
const fn float(delta: i64) -> f64 {
    delta as f64
}

impl Field {
    pub fn new(kind: &Kind) -> Result<Self, Error> {
        let mut field = Self {
            kind: kind.clone(),
            nodes: Slots::default(),
            items: Sorted::default(),
            spare: 1 << 31,
        };
        field.create(&[], kind, None)?;
        Ok(field)
    }

    /// Make the container `kind` declares at `path`, and a map's nested keys with it.
    fn create(
        &mut self,
        path: &[Step],
        kind: &Kind,
        parent: Option<(u32, Link)>,
    ) -> Result<Option<u32>, Error> {
        let handle = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
        let body = match kind {
            Kind::Value => return Ok(None),
            Kind::Text => Container::Text(Box::new(Text::new(handle))),
            Kind::Rich => Container::Text(Box::new(Text::rich(handle))),
            Kind::List(item) => Container::List(Box::new(List::new(
                handle,
                false,
                matches!(**item, Kind::Value),
            ))),
            Kind::Tree(_) => Container::List(Box::new(List::new(handle, true, false))),
            Kind::Map(fields) => Container::Map(Map::new(
                handle,
                fields
                    .iter()
                    .map(|(key, kind)| (key.clone(), kind.tag()))
                    .collect(),
            )?),
            Kind::Set => Container::Set(Set::new(handle)),
            Kind::Count => Container::Count(0.0),
            Kind::Cell => Container::Cell(None),
        };
        match &parent {
            Some((above, Link::Key(key))) => {
                self.node(*above).keys.insert(key.clone(), handle);
            }
            Some((above, Link::Item(item))) => self.items.insert((*above, *item), handle),
            None => {}
        }
        self.nodes.push(Node {
            path: path.to_vec(),
            kind: Arc::new(kind.clone()),
            body,
            parent,
            keys: BTreeMap::new(),
            dirty: true,
            root: [0; 32],
        });
        if let Kind::Map(fields) = kind {
            for (key, nested) in fields {
                self.create(
                    &Step::child(path, Step::Key(key.clone())),
                    nested,
                    Some((handle, Link::Key(key.clone()))),
                )?;
            }
        }
        Ok(Some(handle))
    }

    /// The container at `path`: a step at a time, a map's key or a list's item.
    fn handle(&self, path: &[Step]) -> Result<u32, Error> {
        let mut at = 0;
        for step in path {
            let next = match step {
                Step::Key(key) => self.held(at).keys.get(key).copied(),
                Step::Item(item) => self.item(at, item),
            };
            at = next.ok_or_else(|| Error::mismatch("a container the field does not hold"))?;
        }
        Ok(at)
    }

    /// The container of list `handle`'s item `item`.
    fn item(&self, handle: u32, item: &Id) -> Option<u32> {
        self.items
            .below(&(handle, *item))
            .filter(|(key, _)| *key == (handle, *item))
            .map(|(_, at)| at)
    }

    fn held(&self, handle: u32) -> &Node {
        &self.nodes[handle as usize]
    }

    fn node(&mut self, handle: u32) -> &mut Node {
        &mut self.nodes[handle as usize]
    }

    /// The container at `path`.
    pub fn body(&mut self, path: &[Step]) -> Result<&mut Container, Error> {
        let handle = self.handle(path)?;
        Ok(&mut self.node(handle).body)
    }

    /// Mark `handle` changed, and the slot it fills in each container above it.
    fn touch(&mut self, handle: u32) {
        let mut at = Some(handle);
        while let Some(handle) = at {
            let node = self.node(handle);
            let first = !node.dirty;
            node.dirty = true;
            let parent = node.parent.clone();
            let Some((above, link)) = parent else { break };
            match (&mut self.node(above).body, &link) {
                (Container::Map(map), Link::Key(key)) => map.touch(key),
                (Container::List(list), Link::Item(item)) => list.touch(item),
                _ => {}
            }
            if !first && self.held(above).dirty {
                break;
            }
            at = Some(above);
        }
    }

    /// Make the containers of fresh items list `handle` placed, their plain fields from their
    /// values.
    fn items(&mut self, handle: u32, fresh: Vec<(Id, Value)>) -> Result<(), Error> {
        if fresh.is_empty() {
            return Ok(());
        }
        let (path, kind) = {
            let node = self.held(handle);
            (node.path.clone(), node.kind.item().cloned())
        };
        let Some(kind) = kind else {
            return Err(Error::mismatch("items placed outside a list"));
        };
        for (item, value) in fresh {
            let at = Step::child(&path, Step::Item(item));
            let Some(made) = self.create(&at, &kind, Some((handle, Link::Item(item))))? else {
                continue;
            };
            if let (Container::Map(map), Value::Object(fields)) = (&mut self.node(made).body, value)
            {
                for (key, value) in fields {
                    map.apply(&KeyedEdit::Assign {
                        key: key.to_string(),
                        value,
                    })?;
                }
            }
        }
        Ok(())
    }

    /// Apply a keyed edit; a count's is its difference (`record`) or the count it reaches.
    fn keyed(body: &mut Container, edit: &KeyedEdit, record: bool) -> Result<KeyedEdit, Error> {
        Ok(match (body, edit) {
            (Container::Map(map), KeyedEdit::Assign { .. } | KeyedEdit::Unset { .. }) => {
                map.apply(edit)?;
                edit.clone()
            }
            (Container::Set(set), KeyedEdit::Add { .. } | KeyedEdit::Remove { .. }) => {
                set.apply(edit)?;
                edit.clone()
            }
            (Container::Count(count), KeyedEdit::Count { value }) => {
                *count = if record { *count + value } else { *value };
                KeyedEdit::Count { value: *count }
            }
            (Container::Cell(cell), KeyedEdit::Cell { value }) => {
                *cell = Some(value.clone());
                edit.clone()
            }
            (Container::Cell(cell), KeyedEdit::Clear) => {
                *cell = None;
                edit.clone()
            }
            _ => return Err(Error::mismatch("a keyed op its container does not take")),
        })
    }

    /// Place a record's edits on `placing.writer`'s branch at the head (or on a `B` they fold
    /// into), its ids minted from `mint`, then the laws its placements leave: the canonical ops
    /// they become, each at its container's path.
    pub fn place(
        &mut self,
        edits: &[Edit],
        placing: &Placing,
        mint: &mut Mint,
    ) -> Result<Vec<(Path, Placed)>, Error> {
        let mut op = 0u32;
        let mut settles: BTreeMap<u32, Settle> = BTreeMap::new();
        let mut out = Vec::new();
        for edit in edits {
            let handle = self.handle(&edit.path)?;
            let placed = self.one(handle, &edit.form, placing, (mint, &mut op), &mut settles)?;
            out.extend(placed.into_iter().map(|placed| (edit.path.clone(), placed)));
        }
        self.settle(settles, placing, &mut op, &mut out)?;
        Ok(out)
    }

    fn one(
        &mut self,
        handle: u32,
        form: &EditForm,
        placing: &Placing,
        (mint, op): (&mut Mint, &mut u32),
        settles: &mut BTreeMap<u32, Settle>,
    ) -> Result<Vec<Placed>, Error> {
        let placed = match (&mut self.node(handle).body, form) {
            (Container::Text(text), EditForm::Text(_) | EditForm::Mark(_)) => {
                if let EditForm::Text(super::text::TextEdit::Insert {
                    first, text: utf8, ..
                }) = form
                {
                    let minted = mint.take(u32::try_from(utf8.chars().count()).unwrap_or(0));
                    if minted != *first {
                        return Err(Error::mismatch("an insert off the record's mint walk"));
                    }
                }
                text.place(form, placing, op)?
            }
            (Container::List(list), EditForm::List(edit)) => {
                let settle = settles.entry(handle).or_default();
                let (placed, fresh) = list.place(edit, placing, (mint, op), settle)?;
                self.items(handle, fresh)?;
                placed
            }
            (body, EditForm::Keyed(edit)) => {
                let reached = Self::keyed(body, edit, true)?;
                *op += 1;
                vec![Placed {
                    scanned: 0,
                    op: OpForm::Keyed(reached),
                    rank: 0,
                    len: 0,
                }]
            }
            _ => return Err(Error::mismatch("an edit its container does not take")),
        };
        self.touch(handle);
        Ok(placed)
    }

    fn settle(
        &mut self,
        settles: BTreeMap<u32, Settle>,
        placing: &Placing,
        op: &mut u32,
        out: &mut Vec<(Path, Placed)>,
    ) -> Result<(), Error> {
        for (handle, settle) in settles {
            let path = self.node(handle).path.clone();
            let Container::List(list) = &mut self.node(handle).body else {
                continue;
            };
            let placed = list.settle(&settle, placing, op)?;
            if !placed.is_empty() {
                self.touch(handle);
            }
            out.extend(placed.into_iter().map(|placed| (path.clone(), placed)));
        }
        Ok(())
    }

    /// Resolve a record's positional changes on this `B` (its writer's branch at `base`, its
    /// in-flight records folded), applying each as it goes: the record's edits.
    pub fn resolve(
        &mut self,
        changes: &[Positional],
        placing: &Placing,
        mint: &mut Mint,
    ) -> Result<Vec<Edit>, Error> {
        let mut op = 0u32;
        let mut settles: BTreeMap<u32, Settle> = BTreeMap::new();
        let mut out = Vec::with_capacity(changes.len());
        for (index, change) in (0u32..).zip(changes) {
            let handle = self.handle(&change.path)?;
            let form = match &mut self.node(handle).body {
                Container::Text(text) => {
                    text.resolve_one(index, &change.change, placing, mint, &mut op)?
                }
                Container::List(list) => {
                    let settle = settles.entry(handle).or_default();
                    match list.resolve(index, &change.change, placing, (mint, &mut op), settle)? {
                        Some((edit, fresh)) => {
                            self.items(handle, fresh)?;
                            Some(EditForm::List(edit))
                        }
                        None => None,
                    }
                }
                body => {
                    let edit = Self::change(&change.change)?;
                    Self::keyed(body, &edit, true)?;
                    op += 1;
                    Some(EditForm::Keyed(edit))
                }
            };
            self.touch(handle);
            if let Some(form) = form {
                out.push(Edit {
                    path: change.path.clone(),
                    form,
                });
            }
        }
        let mut scratch = Vec::new();
        self.settle(settles, placing, &mut op, &mut scratch)?;
        Ok(out)
    }

    fn change(change: &Change) -> Result<KeyedEdit, Error> {
        Ok(match change {
            Change::Assign { key, value } => KeyedEdit::Assign {
                key: key.clone(),
                value: value.clone(),
            },
            Change::Unset { key } => KeyedEdit::Unset { key: key.clone() },
            Change::Add { value } => KeyedEdit::Add {
                value: value.clone(),
            },
            Change::Remove { value } => KeyedEdit::Remove {
                value: value.clone(),
            },
            Change::Count { delta } => KeyedEdit::Count {
                value: float(*delta),
            },
            Change::Cell { value } => KeyedEdit::Cell {
                value: value.clone(),
            },
            Change::Clear => KeyedEdit::Clear,
            _ => return Err(Error::invalid("a change a keyed container does not take")),
        })
    }

    /// Apply another writer's canonical op under `tag`. `owner` is the writer a Head entry was
    /// written for, whose own its items are.
    pub fn apply(&mut self, op: &Op, tag: Tag, owner: Option<Writer>) -> Result<(), Error> {
        let handle = self.handle(&op.path)?;
        match (&mut self.node(handle).body, &op.form) {
            (Container::Text(text), form) => text.apply(form, tag, owner)?,
            (Container::List(list), OpForm::List(form)) => {
                let fresh = list.apply(form, tag, owner)?;
                self.items(handle, fresh)?;
            }
            (body, OpForm::Keyed(edit)) => {
                Self::keyed(body, edit, false)?;
            }
            _ => return Err(Error::mismatch("an op its container does not take")),
        }
        self.touch(handle);
        Ok(())
    }

    /// The field's view root.
    pub fn root(&mut self, hashes: &mut Hashes) -> Result<[u8; 32], Error> {
        self.rooted(0, hashes)
    }

    /// A slot's bytes for a container: `0x01 ‖ kind ‖ root`.
    fn slot(&mut self, handle: u32, hashes: &mut Hashes) -> Result<Vec<u8>, Error> {
        let root = self.rooted(handle, hashes)?;
        let mut bytes = Grammar::default();
        bytes.byte(1).byte(self.held(handle).kind.tag()).raw(&root);
        Ok(bytes.0)
    }

    fn rooted(&mut self, handle: u32, hashes: &mut Hashes) -> Result<[u8; 32], Error> {
        if !self.held(handle).dirty {
            return Ok(self.held(handle).root);
        }
        let root = match &self.held(handle).body {
            Container::List(list) => {
                let mut slots = HashMap::new();
                for item in list.stale()? {
                    if let Some(child) = self.item(handle, &item) {
                        slots.insert(item, self.slot(child, hashes)?);
                    }
                }
                let Container::List(list) = &mut self.node(handle).body else {
                    return Err(Error::mismatch("a list that is not one"));
                };
                list.root(&slots, hashes)?
            }
            Container::Map(map) => {
                let mut slots = HashMap::new();
                for key in map.stale() {
                    let child = self
                        .held(handle)
                        .keys
                        .get(&key)
                        .copied()
                        .ok_or_else(|| Error::mismatch("a nested key the map does not hold"))?;
                    slots.insert(key, self.slot(child, hashes)?);
                }
                let Container::Map(map) = &mut self.node(handle).body else {
                    return Err(Error::mismatch("a map that is not one"));
                };
                map.root(&slots, hashes)?
            }
            Container::Text(_) | Container::Set(_) | Container::Count(_) | Container::Cell(_) => {
                let tag = self.held(handle).kind.tag();
                match &mut self.node(handle).body {
                    Container::Text(text) => text.root(hashes)?,
                    Container::Set(set) => set.root(hashes),
                    Container::Count(count) => {
                        let mut parts = Grammar::default();
                        parts.byte(tag).byte(0).value(&Value::Float64(*count));
                        Digest::root(&parts.0)
                    }
                    Container::Cell(Some(value)) => {
                        let mut parts = Grammar::default();
                        parts.byte(tag).byte(0).value(value);
                        Digest::root(&parts.0)
                    }
                    _ => [0; 32],
                }
            }
        };
        let node = self.node(handle);
        node.dirty = false;
        node.root = root;
        Ok(root)
    }

    /// Clear `writer`'s overrides and FIX 4 marks its pin `pin` has reached (§3.5), in every
    /// sequence container.
    pub fn expire(&mut self, writer: Writer, pin: u64) -> Result<usize, Error> {
        let mut gone = 0;
        for handle in 0..self.nodes.len() {
            let held = match &self.nodes[handle].body {
                Container::Text(text) => {
                    text.overrides
                        .iter()
                        .any(|held| held.writer == writer && held.placed.seq <= pin)
                        || text
                            .marks
                            .iter()
                            .any(|mark| mark.writer == writer && mark.seq <= pin)
                }
                Container::List(_) => true,
                _ => false,
            };
            if !held {
                continue;
            }
            gone += match &mut self.nodes[handle].body {
                Container::Text(text) => text.expire(writer, pin)?,
                Container::List(list) => list.expire(writer, pin)?,
                _ => 0,
            };
        }
        Ok(gone)
    }

    /// A reclaim (§3.5): the fresh writer `to` takes `from`'s frame in every sequence container.
    pub fn reattribute(&mut self, from: Writer, to: Writer) -> Result<(), Error> {
        for handle in 0..self.nodes.len() {
            if !matches!(
                self.nodes[handle].body,
                Container::Text(_) | Container::List(_)
            ) {
                continue;
            }
            match &mut self.nodes[handle].body {
                Container::Text(text) => text.reattribute(from, to)?,
                Container::List(list) => list.reattribute(from, to)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Write every container's pages changed since as rows at the store's version, its stale
    /// slots rebuilt first.
    pub fn persist(&mut self, nodes: &mut dyn Nodes, hashes: &mut Hashes) -> Result<(), Error> {
        self.root(hashes)?;
        for handle in 0..self.nodes.len() {
            let spare = &mut self.spare;
            let node = &mut self.nodes[handle];
            match &mut node.body {
                Container::Text(text) => {
                    text.persist(nodes, hashes)?;
                }
                Container::List(list) => list.persist(nodes, hashes, spare)?,
                Container::Map(map) => {
                    map.view.persist(nodes, hashes)?;
                }
                Container::Set(set) => {
                    set.view.persist(nodes, hashes)?;
                }
                Container::Count(_) | Container::Cell(_) => {}
            }
        }
        Ok(())
    }

    /// The value the field renders: a whole-value read.
    pub fn value(&self) -> Result<Value, Error> {
        self.render(0)
    }

    fn render(&self, handle: u32) -> Result<Value, Error> {
        let node = self.held(handle);
        Ok(match &node.body {
            Container::Text(text) => text.value()?,
            Container::List(list) if list.plain => Value::Array(
                list.items(None)
                    .iter()
                    .map(|item| list.value(item).cloned().unwrap_or(Value::Null))
                    .collect(),
            ),
            Container::List(list) if list.tree => {
                let mut seen = std::collections::HashSet::new();
                Value::Array(self.forest(handle, list, None, &mut seen)?)
            }
            Container::List(list) => {
                let mut out = Vec::new();
                for item in list.items(None) {
                    out.push(self.rendered(handle, &item)?);
                }
                Value::Array(out)
            }
            Container::Map(map) => {
                let mut out: Object = map
                    .plain
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.clone()))
                    .collect();
                for (key, child) in &node.keys {
                    if matches!(self.held(*child).body, Container::Cell(None)) {
                        continue;
                    }
                    out.insert(key.as_str(), self.render(*child)?);
                }
                Value::Object(out)
            }
            Container::Set(set) => Value::Array(set.members()?),
            Container::Count(count) => Value::Float64(*count),
            Container::Cell(value) => value.clone().unwrap_or(Value::Null),
        })
    }

    /// A list item or tree node as it renders: its map and its `_id`.
    fn rendered(&self, handle: u32, item: &Id) -> Result<Value, Error> {
        let child = self
            .item(handle, item)
            .ok_or_else(|| Error::mismatch("an item with no container"))?;
        let mut value = self.render(child)?;
        if let Value::Object(fields) = &mut value {
            fields.insert("_id", Value::String(item.text()));
        }
        Ok(value)
    }

    /// The nodes list `parent` renders, each with its children: a walk that visits each node
    /// once, so a cycle a view holds still ends.
    fn forest(
        &self,
        handle: u32,
        list: &List,
        parent: Option<Id>,
        seen: &mut std::collections::HashSet<Id>,
    ) -> Result<Vec<Value>, Error> {
        let mut out = Vec::new();
        for item in list.items(parent) {
            if !seen.insert(item) {
                continue;
            }
            let mut node = self.rendered(handle, &item)?;
            let children = self.forest(handle, list, Some(item), seen)?;
            if let Value::Object(fields) = &mut node {
                fields.insert("children", Value::Array(children));
            }
            out.push(node);
        }
        Ok(out)
    }

    /// The list or tree at `path`, to collect.
    pub fn list_mut(&mut self, path: &[Step]) -> Result<&mut List, Error> {
        let handle = self.handle(path)?;
        match &mut self.node(handle).body {
            Container::List(list) => Ok(list),
            _ => Err(Error::mismatch("a container that is no list")),
        }
    }

    /// The list or tree at `path`.
    pub fn list(&self, path: &[Step]) -> Result<&List, Error> {
        match &self.held(self.handle(path)?).body {
            Container::List(list) => Ok(list),
            _ => Err(Error::mismatch("a container that is no list")),
        }
    }
}
