//! A field (architecture v2 §4.7): its schema's containers, each held by a handle its path
//! resolves to once, and nested in its parent's slot by its root. A map's nested keys are made with
//! the map, and a list item's or tree node's map with the placement that first places the item,
//! kept for the field's life whether the item renders or not. A container that changes marks the
//! slots above it up to the field's root; a root read rehashes only those, deepest first.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use value::{Object, Value};

use crate::digest::{Digest, Grammar};
use crate::error::Error;
use crate::id::{Id, Writer};
use crate::op::{Change, Edit as Positional, Path, Step};
use crate::schema::Kind;
use crate::shared::{Map as _, Slab as _, Slots, Sorted};
use crate::values::Values;

use super::aliases::Aliases;
use super::inline::Inline;
use super::keyed::{KeyedEdit, Map, Set};
use super::list::{List, Settle};
use super::mint::Mint;
use super::ops::{Edit, EditForm, Op, OpForm};
use super::store::{Nodes, Tree};
use super::tag::Tag;
use super::text::{Placed, Placing, Roots, Text};
use super::view::{Hashes, View};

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
    /// Changed since it was last written, and so every container above it.
    unsaved: bool,
    root: [u8; 32],
    /// What it renders, kept once read while it holds no list: a write compares the value it
    /// wrote there with it (`Base::same`), so an item it leaves as it was costs no diff.
    shown: OnceLock<Value>,
    /// Whether its directory entry holds its pages (`Inline`).
    inline: bool,
}

/// A field's containers in tables a clone shares, so a version or a `B` costs a count.
#[derive(Clone, Debug)]
pub struct Field {
    pub kind: Kind,
    nodes: Slots<Node>,
    /// Each list item's or tree node's container, by its list's handle and its id.
    items: Sorted<(u32, Id), u32>,
    /// The next page container a container or a tree's sibling list writes its pages under:
    /// handles differ across replicas and reopens, page containers never change.
    next: u32,
    /// Every container and sibling list by path, with the tops its pages are read from.
    directory: View,
}

/// A directory entry's first byte: a container's tops, or a sibling list's.
const CONTAINER: u8 = 0;
const SIBLING_ENTRY: u8 = 1;
/// The byte after a list's path in a sibling list's directory key.
const SIBLING: u8 = 2;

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
            next: 0,
            directory: View::of(0, Tree::Directory),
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
        if matches!(kind, Kind::Value) {
            return Ok(None);
        }
        let handle = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
        let page = self.next;
        self.next += 1;
        let body = match kind {
            Kind::Value | Kind::Text => Container::Text(Box::new(Text::new(page))),
            Kind::Rich => Container::Text(Box::new(Text::rich(page))),
            Kind::List(item) => Container::List(Box::new(List::new(
                page,
                false,
                matches!(**item, Kind::Value),
            ))),
            Kind::Tree(_) => Container::List(Box::new(List::new(page, true, false))),
            Kind::Map(fields) => Container::Map(Map::new(page, Self::nested(fields))?),
            Kind::Set => Container::Set(Set::new(page)),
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
            unsaved: true,
            root: [0; 32],
            shown: OnceLock::new(),
            inline: false,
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

    fn nested(fields: &[(String, Kind)]) -> BTreeMap<String, u8> {
        fields
            .iter()
            .map(|(key, kind)| (key.clone(), kind.tag()))
            .collect()
    }

    /// Mark `handle` changed, and the slot it fills in each container above it.
    fn touch(&mut self, handle: u32) {
        let mut at = Some(handle);
        while let Some(handle) = at {
            let node = self.node(handle);
            if holds_list(&node.kind) {
                break;
            }
            node.shown = OnceLock::new();
            at = node.parent.as_ref().map(|(above, _)| *above);
        }
        let mut at = Some(handle);
        while let Some(handle) = at {
            let node = self.node(handle);
            let first = !node.dirty || !node.unsaved;
            node.dirty = true;
            node.unsaved = true;
            let parent = node.parent.clone();
            let Some((above, link)) = parent else { break };
            match (&mut self.node(above).body, &link) {
                (Container::Map(map), Link::Key(key)) => map.touch(key),
                (Container::List(list), Link::Item(item)) => list.touch(item),
                _ => {}
            }
            if !first && self.held(above).dirty && self.held(above).unsaved {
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
            (Container::List(list), OpForm::Drop(runs)) => {
                for (first, len) in runs {
                    list.drop_ids(first, *len, tag.seq)?;
                }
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

    /// Purge every dropped run no record standing at or past `pin` can read (§8.3), in every
    /// sequence container.
    pub fn purge(&mut self, pin: u64) -> Result<(), Error> {
        for handle in 0..self.nodes.len() {
            let dropped = match &self.nodes[handle].body {
                Container::Text(text) => text.order.dropped()?,
                Container::List(list) => {
                    let mut any = false;
                    for sibling in list.siblings() {
                        any |= sibling.order.dropped()?;
                    }
                    any
                }
                _ => false,
            };
            if !dropped {
                continue;
            }
            let purged = match &mut self.nodes[handle].body {
                Container::Text(text) => text.purge(pin)?,
                Container::List(list) => list.collect(pin)?,
                _ => false,
            };
            if purged {
                self.nodes[handle].unsaved = true;
            }
        }
        Ok(())
    }

    /// The drops §8.2 allows at the head, one op a sequence container: every scalar or
    /// placement taken out (deleted, or retracted) at or below both `floor` and `low` (the
    /// oldest base a queued record stands on), in a run no placement past the floor names.
    pub fn drops(&self, floor: u64, low: u64) -> Result<Vec<Op>, Error> {
        let mut out = Vec::new();
        for handle in 0..self.nodes.len() {
            let node = &self.nodes[handle];
            let orders: Vec<&super::order::Order> = match &node.body {
                Container::Text(text) => vec![&text.order],
                Container::List(list) => list.siblings().map(|sibling| &sibling.order).collect(),
                _ => continue,
            };
            let mut runs = Vec::new();
            for order in orders {
                for run in order.runs()? {
                    let retracted = run.retracted();
                    if run.named > floor
                        || run.dropped.is_some()
                        || (run.deleted.is_none() && retracted.is_none())
                    {
                        continue;
                    }
                    let mut start: Option<u32> = None;
                    for offset in 0..=run.len {
                        let removed = match (run.deleted_at(offset), retracted) {
                            (Some(deleted), Some(flag)) => Some(deleted.min(flag)),
                            (deleted, flag) => deleted.or(flag),
                        };
                        let take = offset < run.len
                            && removed.is_some_and(|tag| tag.seq <= floor && tag.seq <= low);
                        match (take, start) {
                            (true, None) => start = Some(offset),
                            (false, Some(from)) => {
                                runs.push((run.first.add(from), offset - from));
                                start = None;
                            }
                            _ => {}
                        }
                    }
                }
            }
            if !runs.is_empty() {
                out.push(Op {
                    path: node.path.clone(),
                    form: OpForm::Drop(runs),
                });
            }
        }
        Ok(out)
    }

    /// Every override the sequence containers hold, as its writer and the floor it was placed
    /// on, and the writer of every own-authored-delete mark.
    #[must_use]
    pub fn frames(&self) -> (Vec<(Writer, u64)>, Vec<Writer>) {
        let (mut overrides, mut marks) = (Vec::new(), Vec::new());
        for handle in 0..self.nodes.len() {
            match &self.nodes[handle].body {
                Container::Text(text) => {
                    overrides.extend(text.overrides.iter().map(|held| (held.writer, held.pin)));
                    marks.extend(text.marks.iter().map(|mark| mark.writer));
                }
                Container::List(list) => {
                    for sibling in list.siblings() {
                        overrides
                            .extend(sibling.overrides.iter().map(|held| (held.writer, held.pin)));
                        marks.extend(sibling.marks.iter().map(|mark| mark.writer));
                    }
                }
                _ => {}
            }
        }
        (overrides, marks)
    }

    /// The placements and scalars every sequence container holds that no longer render.
    #[must_use]
    pub fn tombstones(&self) -> u64 {
        let mut out = 0;
        for handle in 0..self.nodes.len() {
            match &self.nodes[handle].body {
                Container::Text(text) => out += text.order.total() - text.order.visible(),
                Container::List(list) => {
                    for sibling in list.siblings() {
                        out += sibling.order.total() - sibling.order.visible();
                    }
                }
                _ => {}
            }
        }
        out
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
            let here = match &mut self.nodes[handle].body {
                Container::Text(text) => text.expire(writer, pin)?,
                Container::List(list) => list.expire(writer, pin)?,
                _ => 0,
            };
            if here > 0 {
                self.nodes[handle].unsaved = true;
            }
            gone += here;
        }
        Ok(gone)
    }

    /// A reclaim (§3.5): the fresh writer `to` takes `from`'s frame in every sequence container.
    pub fn reclaim(&mut self, from: Writer, to: Writer) {
        for handle in 0..self.nodes.len() {
            let node = &mut self.nodes[handle];
            match &mut node.body {
                Container::Text(text) => text.reclaim(from, to),
                Container::List(list) => list.reclaim(from, to),
                _ => continue,
            }
            node.unsaved = true;
        }
    }

    /// A sibling list's directory key: its list's path, then `0x02 ‖ opt(parent)`.
    fn sibling(path: &[Step], parent: Option<Id>) -> Vec<u8> {
        let mut out = value::Writer::new();
        Step::write(path, &mut out);
        out.byte(SIBLING);
        out.option(parent.as_ref(), &mut |out, id| out.raw(&id.bytes()));
        out.finish()
    }

    /// Set the directory's entry `key` to `data`.
    fn file(&mut self, key: Vec<u8>, data: Vec<u8>) -> Result<(), Error> {
        let (at, held) = super::keyed::find(&self.directory, &key, super::keyed::whole)?;
        let mut entry = super::keyed::leaf(key.clone(), key);
        entry.data = Some(Arc::from(data));
        self.directory
            .replace(at, at + u64::from(held), vec![entry])
    }

    /// Write every container's pages changed since, its stale slots rebuilt first, and file each
    /// one's tops in the directory: the field's tops, `opt(directory item) u32(next)`. A
    /// directory entry is `0x00 ‖ kind ‖ tops` for a container (a text's roots and pages; a map's
    /// or set's view and pages; a count's `f64`; a cell's `opt(value)`; nothing for a list),
    /// keyed by its path, and `0x01 ‖ roots ‖ pages` for a list's or tree's sibling list, keyed
    /// by its list's path, `0x02` and its parent node. A text's, map's, set's or sibling list's
    /// pages are its entry's while its level-0 pages hold at most `BUDGET` bytes, and rows at the
    /// store's version past it (`Inline::persist`), so the directory's rows pack small
    /// containers as they pack its entries.
    pub fn persist(
        &mut self,
        nodes: &mut dyn Nodes,
        hashes: &mut Hashes,
    ) -> Result<Vec<u8>, Error> {
        self.root(hashes)?;
        let mut entries = Vec::new();
        for handle in 0..self.nodes.len() {
            if !self.nodes[handle].unsaved {
                continue;
            }
            let next = &mut self.next;
            let node = &mut self.nodes[handle];
            node.unsaved = false;
            let mut data = value::Writer::new();
            data.byte(CONTAINER);
            data.byte(node.kind.tag());
            let view = |item: Option<super::view::Item>| Roots {
                order: None,
                view: item,
                marks: None,
                aliases: Aliases::default(),
            };
            let held = node.inline;
            let mut paged = |trees: &mut View, data: &mut value::Writer| {
                let (item, inline) = Inline::persist(nodes, held, trees, &mut |trees, into| {
                    trees.persist(into, hashes)
                })?;
                data.raw(&view(item).encode());
                Inline::write(data, inline.as_ref());
                Ok::<_, Error>(inline.is_some())
            };
            match &mut node.body {
                Container::Text(text) => {
                    let (roots, inline) =
                        Inline::persist(nodes, held, &mut **text, &mut |text, into| {
                            text.persist(into, hashes)
                        })?;
                    data.raw(&roots.encode());
                    Inline::write(&mut data, inline.as_ref());
                    node.inline = inline.is_some();
                }
                Container::List(list) => {
                    for (parent, roots, inline) in list.persist(nodes, hashes, next)? {
                        let mut tops = value::Writer::new();
                        tops.byte(SIBLING_ENTRY);
                        tops.raw(&roots.encode());
                        Inline::write(&mut tops, inline.as_ref());
                        entries.push((Self::sibling(&node.path, parent), tops.finish()));
                    }
                }
                Container::Map(map) => node.inline = paged(&mut map.view, &mut data)?,
                Container::Set(set) => node.inline = paged(&mut set.view, &mut data)?,
                Container::Count(count) => data.f64(*count),
                Container::Cell(cell) => data.option(cell.as_ref(), &mut |out, value| {
                    value.write(out);
                }),
            }
            entries.push((Step::bytes(&node.path), data.finish()));
        }
        for (key, data) in entries {
            self.file(key, data)?;
        }
        let top = self.directory.persist(nodes, hashes)?;
        let mut out = value::Writer::new();
        out.option(top.as_ref(), &mut |out, top| top.write(out));
        out.u32(self.next);
        Ok(out.finish())
    }

    /// The field of `kind` its tops name, read whole from its pages: every container its
    /// directory holds, made under its path, then every sibling list into its list.
    pub fn open(kind: &Kind, nodes: &dyn Nodes, tops: &[u8]) -> Result<Self, Error> {
        let mut reader = value::Reader::new(tops);
        let top = reader.option(&mut |reader| super::view::Item::read(reader))?;
        let next = reader.u32()?;
        reader.finish()?;
        let directory = View::open_of(0, Tree::Directory, nodes, top.as_ref())?;
        let mut field = Self {
            kind: kind.clone(),
            nodes: Slots::default(),
            items: Sorted::default(),
            next,
            directory,
        };
        let entries = field.directory.all();
        let mut siblings = Vec::new();
        for entry in &entries {
            let data = entry
                .data
                .as_deref()
                .ok_or_else(|| Error::mismatch("a directory entry with no tops"))?;
            let mut key = value::Reader::new(&entry.key);
            let path = Step::read(&mut key)?;
            match data.split_first() {
                Some((&CONTAINER, rest)) => {
                    key.finish()?;
                    field.restore(nodes, path, rest)?;
                }
                Some((&SIBLING_ENTRY, rest)) => {
                    if key.byte()? != SIBLING {
                        return Err(Error::mismatch("a sibling entry keyed by no list"));
                    }
                    let parent = key.option(&mut |key| super::codec::read_id(key))?;
                    key.finish()?;
                    let mut tops = value::Reader::new(rest);
                    let roots = Roots::read(&mut tops)?;
                    let inline = Inline::read(&mut tops)?;
                    tops.finish()?;
                    siblings.push((path, parent, roots, inline));
                }
                _ => return Err(Error::mismatch("a directory entry of no kind")),
            }
        }
        for (path, parent, roots, inline) in siblings {
            let handle = field.handle(&path)?;
            let next = &mut field.next;
            let Container::List(list) = &mut field.nodes[handle as usize].body else {
                return Err(Error::mismatch("a sibling entry of no list"));
            };
            list.restore(parent, nodes, &roots, inline.as_ref(), next)?;
        }
        Ok(field)
    }

    /// A container a directory entry names: `kind ‖ tops`, and for a text, map or set the pages
    /// the entry holds, at `path`, under the container its path's prefix names, which the
    /// directory's order (shorter paths first) made already.
    fn restore(&mut self, nodes: &dyn Nodes, path: Path, data: &[u8]) -> Result<(), Error> {
        let kind = Kind::at(&self.kind, &path)
            .cloned()
            .ok_or_else(|| Error::mismatch("a directory entry the schema does not hold"))?;
        let (tag, rest) = data
            .split_first()
            .ok_or_else(|| Error::mismatch("a directory entry with no kind"))?;
        if *tag != kind.tag() {
            return Err(Error::mismatch("a directory entry of another kind"));
        }
        let mut fresh = || {
            self.next += 1;
            self.next - 1
        };
        let mut reader = value::Reader::new(rest);
        let mut inline = None;
        let body = match &kind {
            Kind::Text | Kind::Rich => {
                let roots = Self::paged(&mut reader, &mut inline)?;
                let nodes = Self::source(nodes, inline.as_ref());
                let container = roots
                    .order
                    .as_ref()
                    .map(|top| top.key.position.container)
                    .or_else(|| roots.view.as_ref().and_then(super::view::Item::container))
                    .unwrap_or_else(&mut fresh);
                let mut text = Text::open(
                    container,
                    nodes,
                    &roots,
                    (Vec::new(), Vec::new()),
                    matches!(kind, Kind::Rich),
                )?;
                let (overrides, marks) = super::lane::Lane::indexed(&text.order)?;
                text.overrides = overrides;
                text.marks = marks;
                Container::Text(Box::new(text))
            }
            Kind::List(item) => Container::List(Box::new(List::new(
                fresh(),
                false,
                matches!(**item, Kind::Value),
            ))),
            Kind::Tree(_) => Container::List(Box::new(List::new(fresh(), true, false))),
            Kind::Map(fields) => Container::Map(Map::open(
                Self::viewed(nodes, &mut reader, &mut inline, &mut fresh)?,
                Self::nested(fields),
            )?),
            Kind::Set => Container::Set(Set::open(Self::viewed(
                nodes,
                &mut reader,
                &mut inline,
                &mut fresh,
            )?)),
            Kind::Count => Container::Count(reader.f64()?),
            Kind::Cell => Container::Cell(reader.option(&mut |reader| value::Value::read(reader))?),
            Kind::Value => return Err(Error::mismatch("a directory entry for a plain value")),
        };
        let handle = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
        let parent = match path.split_last() {
            None => None,
            Some((step, above)) => {
                let above = self.handle(above)?;
                Some(match step {
                    Step::Key(key) => {
                        self.node(above).keys.insert(key.clone(), handle);
                        (above, Link::Key(key.clone()))
                    }
                    Step::Item(item) => {
                        self.items.insert((above, *item), handle);
                        (above, Link::Item(*item))
                    }
                })
            }
        };
        self.nodes.push(Node {
            path,
            kind: Arc::new(kind),
            body,
            parent,
            keys: BTreeMap::new(),
            dirty: true,
            unsaved: false,
            root: [0; 32],
            shown: OnceLock::new(),
            inline: inline.is_some(),
        });
        Ok(())
    }

    /// A text's, map's or set's tops and the pages its entry holds.
    fn paged(reader: &mut value::Reader<'_>, inline: &mut Option<Inline>) -> Result<Roots, Error> {
        let roots = Roots::read(reader)?;
        *inline = Inline::read(reader)?;
        reader.finish()?;
        Ok(roots)
    }

    /// A map's or set's view, read from its entry's pages or the store's; one with no pages takes
    /// its container from `fresh`.
    fn viewed(
        nodes: &dyn Nodes,
        reader: &mut value::Reader<'_>,
        inline: &mut Option<Inline>,
        fresh: &mut dyn FnMut() -> u32,
    ) -> Result<View, Error> {
        let roots = Self::paged(reader, inline)?;
        let container = roots
            .view
            .as_ref()
            .and_then(super::view::Item::container)
            .unwrap_or_else(fresh);
        View::open(
            container,
            Self::source(nodes, inline.as_ref()),
            roots.view.as_ref(),
        )
    }

    /// Where a container's pages are read: its entry's, or the store's.
    fn source<'a>(nodes: &'a dyn Nodes, inline: Option<&'a Inline>) -> &'a dyn Nodes {
        match inline {
            Some(inline) => inline,
            None => nodes,
        }
    }

    /// The value the field renders: a whole-value read.
    pub fn value(&self) -> Result<Value, Error> {
        self.render(0, 0)
    }

    /// Whether a value of nesting `nesting` fits at `depth`: a render that crosses Convex's bound
    /// on a value's nesting, which merges of writes each within it can reach, is refused
    /// `limitExceeded`, measured as it renders, so a deep tree's walk also stops there.
    fn fits(depth: usize, nesting: usize) -> Result<(), Error> {
        if depth + nesting > value::Limits::VALUE_NESTING {
            return Err(Error::limit(format!(
                "a collaborative value nested past {} levels",
                value::Limits::VALUE_NESTING
            )));
        }
        Ok(())
    }

    /// The value container `handle` renders, nested `depth` levels down.
    fn render(&self, handle: u32, depth: usize) -> Result<Value, Error> {
        let node = self.held(handle);
        let plain = |value: Value| -> Result<Value, Error> {
            Self::fits(depth, value.nesting())?;
            Ok(value)
        };
        Ok(match &node.body {
            Container::Text(text) => plain(text.value()?)?,
            Container::List(list) if list.plain => plain(Value::Array(
                list.items(None)
                    .iter()
                    .map(|item| list.value(item).cloned().unwrap_or(Value::Null))
                    .collect(),
            ))?,
            Container::List(list) if list.tree => {
                Self::fits(depth, 1)?;
                let mut seen = std::collections::HashSet::new();
                Value::Array(self.forest(handle, list, None, &mut seen, depth + 1)?)
            }
            Container::List(list) => {
                Self::fits(depth, 1)?;
                let mut out = Vec::new();
                for item in list.items(None) {
                    out.push(self.rendered(handle, &item, depth + 1)?);
                }
                Value::Array(out)
            }
            Container::Map(map) => {
                Self::fits(depth, 1)?;
                let mut out = Object::new();
                for (key, value) in &map.plain {
                    Self::fits(depth + 1, value.nesting())?;
                    out.insert(key.as_str(), value.clone());
                }
                for (key, child) in &node.keys {
                    if matches!(self.held(*child).body, Container::Cell(None)) {
                        continue;
                    }
                    out.insert(key.as_str(), self.render(*child, depth + 1)?);
                }
                Value::Object(out)
            }
            Container::Set(set) => plain(Value::Array(set.members()?))?,
            Container::Count(count) => Value::Float64(*count),
            Container::Cell(value) => plain(value.clone().unwrap_or(Value::Null))?,
        })
    }

    /// A list item or tree node as it renders at `depth`: its map and its `_id`.
    fn rendered(&self, handle: u32, item: &Id, depth: usize) -> Result<Value, Error> {
        let child = self
            .item(handle, item)
            .ok_or_else(|| Error::mismatch("an item with no container"))?;
        let mut value = self.render(child, depth)?;
        if let Value::Object(fields) = &mut value {
            fields.insert("_id", Value::String(item.text()));
        }
        Ok(value)
    }

    /// The nodes list `parent` renders at `depth`, each with its children: a walk that visits
    /// each node once, so a cycle a view holds still ends.
    fn forest(
        &self,
        handle: u32,
        list: &List,
        parent: Option<Id>,
        seen: &mut std::collections::HashSet<Id>,
        depth: usize,
    ) -> Result<Vec<Value>, Error> {
        let mut out = Vec::new();
        for item in list.items(parent) {
            if !seen.insert(item) {
                continue;
            }
            let mut node = self.rendered(handle, &item, depth)?;
            Self::fits(depth + 1, 1)?;
            let children = self.forest(handle, list, Some(item), seen, depth + 2)?;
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

/// Whether `kind` holds a list or a tree: what it renders then costs its items, so it is never
/// kept whole.
fn holds_list(kind: &Kind) -> bool {
    match kind {
        Kind::List(_) | Kind::Tree(_) => true,
        Kind::Map(fields) => fields.iter().any(|(_, kind)| holds_list(kind)),
        _ => false,
    }
}

impl Field {
    /// What container `handle` renders, kept once read: none for one that holds a list.
    fn shown(&self, handle: u32) -> Option<&Value> {
        let node = self.held(handle);
        if holds_list(&node.kind) {
            return None;
        }
        if let Some(shown) = node.shown.get() {
            return Some(shown);
        }
        let rendered = self.render(handle, 0).ok()?;
        Some(node.shown.get_or_init(|| rendered))
    }
}

/// Whether `written`, an item's value, holds what `shown` renders: its `_id` and `children`
/// are the list's, never the item's own.
fn same_item(shown: &Value, written: &Value) -> bool {
    let (Value::Object(shown), Value::Object(written)) = (shown, written) else {
        return false;
    };
    let mut held = 0;
    for (key, value) in written.iter() {
        if key == "_id" || key == "children" {
            continue;
        }
        held += 1;
        if !shown
            .get(key)
            .is_some_and(|shown| Values::same(shown, value))
        {
            return false;
        }
    }
    held == shown.len()
}

impl crate::diff::Base for Field {
    fn kind(&self) -> &Kind {
        &self.kind
    }

    fn chars(&self, path: &[Step]) -> Result<Cow<'_, [crate::diff::Char]>, Error> {
        match self.handle(path).map(|handle| &self.held(handle).body) {
            Ok(Container::Text(text)) => Ok(Cow::Owned(text.chars()?)),
            _ => Ok(Cow::Borrowed(&[])),
        }
    }

    fn count(&self, path: &[Step]) -> f64 {
        match self.handle(path).map(|handle| &self.held(handle).body) {
            Ok(Container::Count(count)) => *count,
            _ => 0.0,
        }
    }

    fn cell(&self, path: &[Step]) -> Option<&Value> {
        match self.handle(path).map(|handle| &self.held(handle).body) {
            Ok(Container::Cell(cell)) => cell.as_ref(),
            _ => None,
        }
    }

    fn set(&self, path: &[Step]) -> Result<Cow<'_, BTreeMap<Vec<u8>, Value>>, Error> {
        Ok(Cow::Owned(
            match self.handle(path).map(|handle| &self.held(handle).body) {
                Ok(Container::Set(set)) => set
                    .members()?
                    .into_iter()
                    .map(|member| (crate::key::Key::of(&member), member))
                    .collect(),
                _ => BTreeMap::new(),
            },
        ))
    }

    fn map(&self, path: &[Step]) -> Cow<'_, Object> {
        Cow::Owned(
            match self.handle(path).map(|handle| &self.held(handle).body) {
                Ok(Container::Map(map)) => map
                    .plain
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.clone()))
                    .collect(),
                _ => Object::new(),
            },
        )
    }

    fn list(&self, path: &[Step], parent: Option<&Id>, each: &mut dyn FnMut(Id)) {
        if let Ok(Container::List(list)) = self.handle(path).map(|handle| &self.held(handle).body) {
            list.each(parent.copied(), each);
        }
    }

    fn value(&self, path: &[Step], item: &Id) -> Option<&Value> {
        match self.handle(path).map(|handle| &self.held(handle).body) {
            Ok(Container::List(list)) => list.value(item),
            _ => None,
        }
    }

    fn same(&self, path: &[Step], written: &Value) -> bool {
        self.handle(path)
            .ok()
            .and_then(|handle| self.shown(handle))
            .is_some_and(|shown| Values::same(shown, written))
    }

    fn same_item(&self, path: &[Step], item: &Id, written: &Value) -> bool {
        self.handle(path)
            .ok()
            .and_then(|list| self.item(list, item))
            .and_then(|handle| self.shown(handle))
            .is_some_and(|shown| same_item(shown, written))
    }
}

impl Field {
    /// Its containers: one per path it holds.
    #[must_use]
    pub fn containers(&self) -> usize {
        self.nodes.len()
    }

    /// An estimate of the heap the field holds once decoded, for a store that weighs what it
    /// keeps resident against one budget: `NODE` a container, as the device harness's memory
    /// mode measures them, and each text container's own weight beside it.
    #[must_use]
    pub fn weight(&self) -> usize {
        (0..self.nodes.len())
            .map(|handle| {
                Self::NODE
                    + match &self.nodes[handle].body {
                        Container::Text(text) => text.weight(),
                        _ => 0,
                    }
            })
            .sum()
    }

    /// A container's heap beside its body's contents: its node, path, view and directory leaf.
    pub const NODE: usize = 2304;
}
