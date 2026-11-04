//! A field: its schema's containers, each held by a handle its path
//! resolves to once, and nested in its parent's slot by its root. A map's nested keys are made with
//! the map, and a list item's or tree node's map with the placement that first places the item,
//! kept for the field's life whether the item renders or not. A container that changes marks the
//! slots above it up to the field's root; a root read rehashes only those, deepest first.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
#[cfg(feature = "bench")]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use value::{Object, Value};

use crate::digest::{Digest, Grammar};
use crate::error::{Error, Miss};
use crate::id::{Id, Writer, ID};
use crate::op::{Change, Edit as Positional, Path, Step};
use crate::schema::Kind;
#[cfg(feature = "bench")]
use crate::shared::ARC;
use crate::shared::{Map as _, Slab as _, Slots, Sorted};
use crate::values::Values;

use super::held::Held;
use super::inline::Inline;
use super::integrate::FOLD;
use super::keyed::{KeyedEdit, Map, Set};
use super::list::{Climb, Filing, List, Settle};
use super::mint::Mint;
use super::ops::{Edit, EditForm, Op, OpForm};
#[cfg(feature = "bench")]
use super::run::Run;
use super::shapes::{Shapes, NONE};
use super::store::{Key, Nodes, Tree, BUDGET};
use super::tag::Tag;
use super::text::{Placed, Placing, Roots, Text};
use super::view::{Entered, Hashes, View};

/// A container's content.
#[derive(Clone, Debug)]
pub enum Container {
    Text(Box<Text>),
    List(Box<List>),
    Map(Box<Map>),
    Set(Box<Set>),
    /// Beside it, the seq of the newest fold that added to it (`keyed`), 0 for none.
    Count(f64, u64),
    /// `None` until assigned: its map renders the key only once it is. Beside it, the seq of the
    /// fold that claimed it (`keyed`), 0 for none.
    Cell(Option<Value>, u64),
}

/// The slot a container fills in its parent: a map's key, or a list item's or tree node's.
#[derive(Clone, Debug)]
enum Link {
    /// A nested key, by its place in its map's shape.
    Key(u32),
    Item(Id),
}

#[derive(Clone, Debug)]
struct Node {
    /// Its schema position (`Shapes`).
    shape: u32,
    body: Container,
    parent: Option<(u32, Link)>,
    /// A map's nested keys' containers, in its shape's order; `NONE` for a plain value's.
    keys: Box<[u32]>,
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

/// The most data bytes a directory's leaves held just after a persist, in the pages it made or
/// changed and in those it read as they stand (`View::resident`), which the bench reads and
/// resets.
#[cfg(feature = "bench")]
pub static RESIDENT: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];

/// The magnitude within which an integer `f64` sum is exact in any order.
const EXACT: f64 = 9_007_199_254_740_992.0;

/// A field's containers in tables a clone shares, so a version or a `B` costs a count.
#[derive(Clone, Debug)]
pub struct Field {
    shapes: Arc<Shapes>,
    nodes: Slots<Node>,
    /// Each list item's or tree node's container, by its list's handle and its id.
    items: Sorted<(u32, Id), u32>,
    /// The next page container a container or a tree's sibling list writes its pages under:
    /// handles differ across replicas and reopens, page containers never change.
    next: u32,
    /// Whether a tree it holds reads its sibling lists and runs from the directory where a lookup
    /// steps (`List::page`), so directory pages may stand unread.
    paged: bool,
    /// Every container and sibling list by path, with the tops its pages are read from.
    directory: View,
    /// The sequence containers that may hold a tombstone, a dropped run, an override or an
    /// own-authored-delete mark: joined by a change, left once collection or expiry finds one
    /// holding none, so they visit what history holds, never every container.
    history: Sorted<u32, ()>,
    /// Each writer's sequence containers that may hold its overrides or own-authored-delete marks:
    /// joined by its own placement, left once its expiry finds one holding none.
    holding: Sorted<(Writer, u32), ()>,
    /// The containers changed since they were last written.
    changed: Sorted<u32, ()>,
    /// The sequence containers whose order is read in part, by its page container: what a walk
    /// stepping onto an unread page names (`Error::Unreached`).
    lazy: Sorted<u32, u32>,
    /// The list items whose containers an open left in their directory entries, unread:
    /// restored once a walk names the item (`Miss::Entry`), a render reads it (`Self::read`,
    /// for one holding a text or a list) or the value is read whole (`Self::whole`). Only an
    /// item holding no map's or set's rows and no history waits: every other item's entries the
    /// store keeps named beside the tops (`Self::lists`), restored at open. None while none
    /// waits, so a field read whole allocates no table for it.
    unread: Option<Arc<Waiting>>,
}

/// The items an open read in part left in the directory: every item of each list of `lists`
/// whose entries the directory holds, but those `read`, whose entries a walk took up.
#[derive(Clone, Debug, Default)]
struct Waiting {
    lists: Sorted<u32, ()>,
    read: Sorted<(u32, Id), ()>,
}

/// A directory entry's first byte: a container's tops, a sibling list's, or a tree's run of
/// placement keys.
const CONTAINER: u8 = 0;
const SIBLING_ENTRY: u8 = 1;
const RUN_ENTRY: u8 = 2;
/// A map's or set's entry form: the tops of its rows, or its leaves.
const ROWS: u8 = 0;
const LEAVES: u8 = 1;
/// The byte after a list's path in a sibling list's directory key, and in a run's: every key
/// past a list's path sorts before the one byte past them both.
const SIBLING: u8 = 2;
const RUN: u8 = 3;
const PAST: u8 = 4;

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
            shapes: Arc::new(Shapes::new(kind)),
            nodes: Slots::default(),
            items: Sorted::default(),
            next: 0,
            paged: false,
            directory: View::of(0, Tree::Directory),
            history: Sorted::default(),
            holding: Sorted::default(),
            changed: Sorted::default(),
            lazy: Sorted::default(),
            unread: None,
        };
        field.create(if matches!(kind, Kind::Value) { NONE } else { 0 }, None)?;
        Ok(field)
    }

    /// Make the container of schema position `shape`, and a map's nested keys with it.
    fn create(&mut self, shape: u32, parent: Option<(u32, Link)>) -> Result<Option<u32>, Error> {
        if shape == NONE {
            return Ok(None);
        }
        let shapes = Arc::clone(&self.shapes);
        let held = shapes.get(shape);
        let handle = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
        let page = self.next;
        self.next += 1;
        let body = Self::body(&held.kind, page, &held.nested)?;
        self.link(handle, parent.as_ref());
        self.nodes.push(Node {
            shape,
            body,
            parent,
            keys: vec![NONE; held.children.len()].into_boxed_slice(),
            dirty: true,
            unsaved: true,
            root: [0; 32],
            shown: OnceLock::new(),
            inline: false,
        });
        self.changed.insert(handle, ());
        for index in &*held.declared {
            let child = held.children.get(*index as usize).copied().unwrap_or(NONE);
            self.create(child, Some((handle, Link::Key(*index))))?;
        }
        Ok(Some(handle))
    }

    /// A fresh container's content.
    fn body(kind: &Kind, page: u32, nested: &Arc<[(Arc<str>, u8)]>) -> Result<Container, Error> {
        Ok(match kind {
            Kind::Value | Kind::Text => Container::Text(Box::new(Text::new(page))),
            Kind::Rich => Container::Text(Box::new(Text::rich(page))),
            Kind::List(item) => Container::List(Box::new(List::new(
                page,
                false,
                matches!(**item, Kind::Value),
            ))),
            Kind::Tree(_) => Container::List(Box::new(List::new(page, true, false))),
            Kind::Map(_) => Container::Map(Box::new(Map::new(page, Arc::clone(nested))?)),
            Kind::Set => Container::Set(Box::new(Set::new(page))),
            Kind::Count => Container::Count(0.0, 0),
            Kind::Cell => Container::Cell(None, 0),
        })
    }

    /// File container `handle` in the slot it fills in its parent.
    fn link(&mut self, handle: u32, parent: Option<&(u32, Link)>) {
        match parent {
            Some((above, Link::Key(index))) => {
                if let Some(key) = self.node(*above).keys.get_mut(*index as usize) {
                    *key = handle;
                }
            }
            Some((above, Link::Item(item))) => self.items.insert((*above, *item), handle),
            None => {}
        }
    }

    /// Container `handle`'s kind's tag.
    fn tag(&self, handle: u32) -> u8 {
        self.shapes.get(self.held(handle).shape).kind.tag()
    }

    /// Container `handle`'s path: its parents' slots, from the field's root.
    fn path(&self, handle: u32) -> Path {
        let mut steps = Vec::new();
        let mut at = handle;
        while let Some((above, link)) = &self.held(at).parent {
            steps.push(match link {
                Link::Key(index) => Step::Key(
                    self.shapes.get(self.held(*above).shape).nested[*index as usize]
                        .0
                        .to_string(),
                ),
                Link::Item(item) => Step::Item(*item),
            });
            at = *above;
        }
        steps.reverse();
        steps
    }

    /// The container at `path`: a step at a time, a map's key or a list's item.
    fn handle(&self, path: &[Step]) -> Result<u32, Error> {
        self.container(path)?
            .ok_or_else(|| Error::mismatch("a container the field does not hold"))
    }

    /// The container at `path`, none when the field does not hold it.
    fn container(&self, path: &[Step]) -> Result<Option<u32>, Error> {
        let mut at = 0;
        for step in path {
            let next = match step {
                Step::Key(key) => {
                    let node = self.held(at);
                    self.shapes
                        .get(node.shape)
                        .key(key)
                        .and_then(|index| node.keys.get(index).copied())
                        .filter(|handle| *handle != NONE)
                }
                Step::Item(item) => self.item(at, item)?,
            };
            let Some(next) = next else {
                return Ok(None);
            };
            at = next;
        }
        Ok(Some(at))
    }

    /// The container of list `handle`'s item `item`, none for an item that has none.
    fn item(&self, handle: u32, item: &Id) -> Result<Option<u32>, Error> {
        let key = (handle, *item);
        if let Some((_, at)) = self.items.below(&key).filter(|(held, _)| *held == key) {
            return Ok(Some(at));
        }
        if self.waits(handle, *item) {
            return Err(Error::unreached(handle, Miss::Entry(*item)));
        }
        Ok(None)
    }

    fn held(&self, handle: u32) -> &Node {
        &self.nodes[handle as usize]
    }

    fn node(&mut self, handle: u32) -> &mut Node {
        &mut self.nodes[handle as usize]
    }

    /// Mark `handle` changed, and the slot it fills in each container above it.
    fn touch(&mut self, handle: u32) {
        if matches!(
            self.held(handle).body,
            Container::Text(_) | Container::List(_)
        ) {
            self.history.insert(handle, ());
        }
        let mut at = Some(handle);
        while let Some(handle) = at {
            if self.shapes.get(self.held(handle).shape).lists {
                break;
            }
            let node = self.node(handle);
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
            self.changed.insert(handle, ());
            let Some((above, link)) = parent else { break };
            match (&mut self.node(above).body, &link) {
                (Container::Map(map), Link::Key(index)) => map.touch(*index),
                (Container::List(list), Link::Item(item)) => list.touch(item),
                _ => {}
            }
            if !first && self.held(above).dirty && self.held(above).unsaved {
                break;
            }
            at = Some(above);
        }
    }

    /// `handle` changed since it was last written.
    fn save(&mut self, handle: u32) {
        self.node(handle).unsaved = true;
        self.changed.insert(handle, ());
    }

    /// `placing`'s writer may hold overrides or own-authored-delete marks in `handle` once it
    /// placed there.
    fn hold(&mut self, handle: u32, placing: &Placing) {
        if placing.own {
            self.holding.insert((placing.writer, handle), ());
        }
    }

    /// The handles in `set`, in order.
    fn handles(set: &Sorted<u32, ()>) -> Vec<u32> {
        set.all().map(|entry| entry.0).collect()
    }

    /// Whether sequence container `handle` holds no tombstone, dropped run, override or mark.
    fn settled(&self, handle: u32) -> bool {
        let clear = |order: &super::order::Order, overrides: &Held<_>, marks: &Held<_>| {
            order.total() == order.visible() && overrides.is_empty() && marks.is_empty()
        };
        match &self.held(handle).body {
            Container::Text(text) => clear(&text.order, &text.overrides, &text.marks),
            Container::List(list) => list.settled(),
            _ => true,
        }
    }

    /// Make the containers of fresh items list `handle` placed, their plain fields from their
    /// values.
    fn items(&mut self, handle: u32, fresh: Vec<(Id, Value)>) -> Result<(), Error> {
        if fresh.is_empty() {
            return Ok(());
        }
        let Some(shape) = self.shapes.get(self.held(handle).shape).item else {
            return Err(Error::mismatch("items placed outside a list"));
        };
        for (item, value) in fresh {
            let Some(made) = self.create(shape, Some((handle, Link::Item(item))))? else {
                continue;
            };
            if let (Container::Map(map), Value::Object(fields)) = (&mut self.node(made).body, value)
            {
                for (key, value) in fields {
                    map.assign(&key, value)?;
                }
            }
        }
        Ok(())
    }

    /// Apply a keyed edit, a fold's under its `claim` (its seq, past `FOLD`), an entry's (`claim`
    /// 0) leaving a slot a fold claimed (docs/spec/fields/conflicts.yaml, Claimed); a count's is its
    /// difference, which any order sums alike while every count it passes is an integer within
    /// 2^53: an entry applied after a fold's past that refuses, so the overlay is folded again.
    fn keyed(body: &mut Container, edit: &KeyedEdit, claim: u64) -> Result<(), Error> {
        match (body, edit) {
            (Container::Map(map), KeyedEdit::Assign { .. } | KeyedEdit::Unset { .. }) => {
                map.apply(edit, claim)
            }
            (Container::Set(set), KeyedEdit::Add { .. } | KeyedEdit::Remove { .. }) => {
                set.apply(edit, claim)
            }
            (Container::Count(count, held), KeyedEdit::Count { value }) => {
                let sum = *count + value;
                if claim == 0 && *held > 0 && [*count, *value, sum].iter().any(|n| n.abs() > EXACT)
                {
                    return Err(Error::mismatch("a count no order sums exactly"));
                }
                *count = sum;
                if claim > 0 {
                    *held = claim;
                }
                Ok(())
            }
            (Container::Cell(cell, held), KeyedEdit::Cell { .. } | KeyedEdit::Clear) => {
                if claim == 0 && *held > 0 {
                    return Ok(());
                }
                *cell = match edit {
                    KeyedEdit::Cell { value } => Some(value.clone()),
                    _ => None,
                };
                *held = claim;
                Ok(())
            }
            _ => Err(Error::mismatch("a keyed op its container does not take")),
        }
    }

    /// The claim a fold placed at `placing` holds a keyed slot by: its seq, none at the head.
    const fn claim(placing: &Placing) -> u64 {
        if placing.seq >= FOLD {
            placing.seq
        } else {
            0
        }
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
                Self::keyed(body, edit, Self::claim(placing))?;
                *op += 1;
                vec![Placed {
                    #[cfg(feature = "bench")]
                    visits: 0,
                    op: OpForm::Keyed(edit.clone()),
                    rank: 0,
                    len: 0,
                }]
            }
            _ => return Err(Error::mismatch("an edit its container does not take")),
        };
        self.touch(handle);
        self.hold(handle, placing);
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
            let path = self.path(handle);
            let Container::List(list) = &mut self.node(handle).body else {
                continue;
            };
            let placed = list.settle(&settle, placing, op)?;
            if !placed.is_empty() {
                self.touch(handle);
                self.hold(handle, placing);
            }
            out.extend(placed.into_iter().map(|placed| (path.clone(), placed)));
        }
        Ok(())
    }

    /// Resolve a record's positional changes on this `B` (its writer's branch at `base`, its
    /// in-flight records folded), applying each as it goes: the record's edits.
    pub fn resolve(
        &mut self,
        changes: Vec<Positional>,
        placing: &Placing,
        mint: &mut Mint,
    ) -> Result<Vec<Edit>, Error> {
        let mut op = 0u32;
        let mut settles: BTreeMap<u32, Settle> = BTreeMap::new();
        let mut out = Vec::with_capacity(changes.len());
        for (index, Positional { path, change }) in (0u32..).zip(changes) {
            let handle = self.handle(&path)?;
            let form = match &mut self.node(handle).body {
                Container::Text(text) => text.resolve_one(index, change, placing, mint, &mut op)?,
                Container::List(list) => {
                    let settle = settles.entry(handle).or_default();
                    match list.resolve(index, &change, placing, (mint, &mut op), settle)? {
                        Some((edit, fresh)) => {
                            self.items(handle, fresh)?;
                            Some(EditForm::List(edit))
                        }
                        None => None,
                    }
                }
                body => {
                    let edit = Self::change(change)?;
                    Self::keyed(body, &edit, Self::claim(placing))?;
                    op += 1;
                    Some(EditForm::Keyed(edit))
                }
            };
            self.touch(handle);
            self.hold(handle, placing);
            if let Some(form) = form {
                out.push(Edit { path, form });
            }
        }
        let mut scratch = Vec::new();
        self.settle(settles, placing, &mut op, &mut scratch)?;
        Ok(out)
    }

    fn change(change: Change) -> Result<KeyedEdit, Error> {
        Ok(match change {
            Change::Assign { key, value } => KeyedEdit::Assign { key, value },
            Change::Unset { key } => KeyedEdit::Unset { key },
            Change::Add { value } => KeyedEdit::Add { value },
            Change::Remove { value } => KeyedEdit::Remove { value },
            Change::Count { delta } => KeyedEdit::Count {
                value: float(delta),
            },
            Change::Cell { value } => KeyedEdit::Cell { value },
            Change::Clear => KeyedEdit::Clear,
            _ => return Err(Error::invalid("a change a keyed container does not take")),
        })
    }

    /// docs/spec/fields/conflicts.yaml, Commutes
    pub fn splits(&self, op: &Op) -> Result<bool, Error> {
        let Some(handle) = self.container(&op.path)? else {
            return Ok(false);
        };
        match (&self.held(handle).body, &op.form) {
            (Container::Text(text), form) => text.splits(form),
            (Container::List(list), OpForm::List(form)) => list.splits(form),
            _ => Ok(false),
        }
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
                Self::keyed(body, edit, 0)?;
            }
            _ => return Err(Error::mismatch("an op its container does not take")),
        }
        self.touch(handle);
        Ok(())
    }

    /// A pending record of `writer` folded at `fold` that its entry placed at `seq` as `ops`:
    /// each container it wrote promotes what the fold placed there to the entry's tags
    /// (`Text::promote`, `List::promote`) and releases the slots it claimed (`keyed`). A container
    /// the fold placed apart from the entry is a mismatch, which a fold again answers.
    pub fn promote(
        &mut self,
        ops: &[Op],
        writer: Writer,
        fold: u64,
        seq: u64,
    ) -> Result<(), Error> {
        let mut by: BTreeMap<u32, Vec<(u32, &OpForm)>> = BTreeMap::new();
        for (index, op) in (0u32..).zip(ops) {
            by.entry(self.handle(&op.path)?)
                .or_default()
                .push((index, &op.form));
        }
        for (handle, forms) in by {
            match &mut self.node(handle).body {
                Container::Text(text) => text.promote(&forms, writer, fold, seq)?,
                Container::List(list) => list.promote(&forms, writer, fold, seq)?,
                body => {
                    for (_, form) in forms {
                        let OpForm::Keyed(edit) = form else {
                            return Err(Error::mismatch("an op its container does not take"));
                        };
                        match (&mut *body, edit) {
                            (
                                Container::Map(map),
                                KeyedEdit::Assign { key, .. } | KeyedEdit::Unset { key },
                            ) => map.release(key, fold)?,
                            (
                                Container::Set(set),
                                KeyedEdit::Add { value } | KeyedEdit::Remove { value },
                            ) => set.release(value, fold)?,
                            (Container::Cell(_, claim) | Container::Count(_, claim), _)
                                if *claim == fold =>
                            {
                                *claim = 0;
                            }
                            _ => {}
                        }
                    }
                }
            }
            self.touch(handle);
        }
        Ok(())
    }

    /// Forget every page `gone` names that a container stores under, so the next persist writes
    /// it again: the pages a checkpoint of the version this one was cloned from retired.
    pub fn unshare(&mut self, gone: &dyn Fn(&Key) -> bool) {
        for handle in 0..u32::try_from(self.nodes.len()).unwrap_or(u32::MAX) {
            let changed = match &mut self.node(handle).body {
                Container::Text(text) => text.unshare(gone),
                Container::List(list) => list.unshare(gone),
                Container::Map(map) => map.view.unshare(gone),
                Container::Set(set) => set.view.unshare(gone),
                Container::Count(..) | Container::Cell(..) => false,
            };
            if changed {
                self.save(handle);
            }
        }
        self.directory.unshare(gone);
    }

    /// The field's view root.
    pub fn root(&mut self, hashes: &mut Hashes) -> Result<[u8; 32], Error> {
        self.rooted(0, hashes)
    }

    /// Forgets every digest and root its pages and directory claimed, so [`Self::root`] hashes
    /// what it holds: an installed snapshot's root is checked against its content.
    pub fn rehash(&mut self) {
        for handle in 0..u32::try_from(self.nodes.len()).unwrap_or(u32::MAX) {
            let node = self.node(handle);
            node.dirty = true;
            match &mut node.body {
                Container::Text(text) => text.rehash(),
                Container::Map(map) => map.view.rehash(),
                Container::Set(set) => set.view.rehash(),
                Container::List(list) => list.rehash(),
                Container::Count(..) | Container::Cell(..) => {}
            }
            let Some((above, link)) = node.parent.clone() else {
                continue;
            };
            match (&mut self.node(above).body, &link) {
                (Container::Map(map), Link::Key(index)) => map.touch(*index),
                (Container::List(list), Link::Item(item)) => list.touch(item),
                _ => {}
            }
        }
    }

    /// A slot's bytes for a container: `0x01 ‖ kind ‖ root`.
    fn slot(&mut self, handle: u32, hashes: &mut Hashes) -> Result<Vec<u8>, Error> {
        let root = self.rooted(handle, hashes)?;
        let mut bytes = Grammar::default();
        bytes.byte(1).byte(self.tag(handle)).raw(&root);
        Ok(bytes.0)
    }

    fn rooted(&mut self, handle: u32, hashes: &mut Hashes) -> Result<[u8; 32], Error> {
        if !self.held(handle).dirty {
            return Ok(self.held(handle).root);
        }
        let root = match &self.held(handle).body {
            Container::List(list) => {
                let mut slots = HashMap::new();
                let mut walk = list.stale();
                list.climb(&mut walk)?;
                for item in walk.nodes {
                    match self.item(handle, &item) {
                        Ok(Some(child)) => {
                            slots.insert(item, self.slot(child, hashes)?);
                        }
                        Ok(None) => {}
                        // An item waiting in the directory holds what it held when its leaf was
                        // built: a node whose children changed reads its slot off that leaf.
                        Err(waiting @ Error::Unreached(_, Miss::Entry(_))) => {
                            let Container::List(list) = &self.held(handle).body else {
                                return Err(Error::mismatch("a list that is not one"));
                            };
                            slots.insert(item, list.slotted(&item)?.ok_or(waiting)?);
                        }
                        Err(error) => return Err(error),
                    }
                }
                let Container::List(list) = &mut self.node(handle).body else {
                    return Err(Error::mismatch("a list that is not one"));
                };
                list.root(&slots, hashes)?
            }
            Container::Map(map) => {
                let mut slots = Vec::new();
                for index in map.stale() {
                    let child = self
                        .held(handle)
                        .keys
                        .get(index as usize)
                        .copied()
                        .filter(|child| *child != NONE)
                        .ok_or_else(|| Error::mismatch("a nested key the map does not hold"))?;
                    slots.push((index, self.slot(child, hashes)?));
                }
                let Container::Map(map) = &mut self.node(handle).body else {
                    return Err(Error::mismatch("a map that is not one"));
                };
                map.root(&slots, hashes)?
            }
            Container::Text(_) | Container::Set(_) | Container::Count(..) | Container::Cell(..) => {
                let tag = self.tag(handle);
                match &mut self.node(handle).body {
                    Container::Text(text) => text.root(hashes)?,
                    Container::Set(set) => set.root(hashes),
                    Container::Count(count, _) => {
                        let mut parts = Grammar::default();
                        parts.byte(tag).byte(0).value(&Value::Float64(*count));
                        Digest::root(&parts.0)
                    }
                    Container::Cell(Some(value), _) => {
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

    /// Purge every dropped run no record standing at or past `pin` can read, in every
    /// sequence container.
    pub fn purge(&mut self, pin: u64) -> Result<(), Error> {
        for handle in Self::handles(&self.history) {
            let purged = match &mut self.node(handle).body {
                Container::Text(text) => text.purge(pin)?,
                Container::List(list) => list.collect(pin)?,
                _ => false,
            };
            if purged {
                self.save(handle);
            }
            if self.settled(handle) {
                self.history.remove(&handle, &handle);
            }
        }
        Ok(())
    }

    /// The drops collection allows at the head, one op a sequence container: every scalar or
    /// placement taken out (deleted, or retracted) at or below both `floor` and `low` (the
    /// oldest base a queued record stands on), in a run no placement past the floor names; by
    /// path, for a handle is the order a version restored or made its container in.
    #[cfg(feature = "bench")]
    pub fn drops(&self, floor: u64, low: u64) -> Result<Vec<Op>, Error> {
        let mut out = Vec::new();
        for handle in Self::handles(&self.history) {
            let node = self.held(handle);
            let orders: Vec<&super::order::Order> = match &node.body {
                Container::Text(text) => vec![&text.order],
                Container::List(list) => list.history().map(|sibling| &sibling.order).collect(),
                _ => continue,
            };
            let mut runs = Vec::new();
            for order in orders {
                let mut at = 0;
                while let Some(found) = order.find(
                    at,
                    order.total(),
                    &|summary| summary.due <= floor,
                    &|run| {
                        run.dropped.is_none()
                            && run.named <= floor
                            && run.taken().is_some_and(|taken| taken <= floor.min(low))
                    },
                    false,
                )? {
                    let spot = order
                        .seek(found)?
                        .ok_or_else(|| Error::mismatch("a tombstone past the order"))?;
                    if let Some((from, to)) = Self::taken(&spot.run, floor.min(low)) {
                        let from = from.max(spot.offset);
                        if to > from {
                            runs.push((spot.run.first.add(from), to - from));
                        }
                    }
                    at = found + u64::from(spot.run.len - spot.offset);
                }
            }
            if !runs.is_empty() {
                out.push(Op {
                    path: self.path(handle),
                    form: OpForm::Drop(runs),
                });
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// The offsets of `run` taken out at or below `bound`: all of a run retracted by then, else
    /// those its delete reached by then, which its slope makes a prefix or a suffix.
    #[cfg(feature = "bench")]
    fn taken(run: &Run, bound: u64) -> Option<(u32, u32)> {
        if run.retracted().is_some_and(|tag| tag.seq <= bound) {
            return Some((0, run.len));
        }
        let deleted = run.deleted?;
        let reach = |offset: u64| u32::try_from(offset).unwrap_or(u32::MAX).min(run.len);
        let (from, to) = match run.slope {
            0 => (0, if deleted.seq <= bound { run.len } else { 0 }),
            1 => (0, reach((bound + 1).saturating_sub(deleted.seq))),
            _ => (reach(deleted.seq.saturating_sub(bound)), run.len),
        };
        (to > from).then_some((from, to))
    }

    /// Every override the sequence containers hold, as its writer and the floor it was placed
    /// on, and the writer of every own-authored-delete mark.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn frames(&self) -> (Vec<(Writer, u64)>, Vec<Writer>) {
        let (mut overrides, mut marks) = (Vec::new(), Vec::new());
        for handle in Self::handles(&self.history) {
            match &self.held(handle).body {
                Container::Text(text) => {
                    overrides.extend(text.overrides.iter().map(|held| (held.writer, held.pin)));
                    marks.extend(text.marks.iter().map(|mark| mark.writer));
                }
                Container::List(list) => {
                    for sibling in list.history() {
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
        for handle in Self::handles(&self.history) {
            match &self.held(handle).body {
                Container::Text(text) => out += text.order.total() - text.order.visible(),
                Container::List(list) => {
                    for sibling in list.history() {
                        out += sibling.order.total() - sibling.order.visible();
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Clear `writer`'s overrides and own-authored-delete marks its pin `pin` has reached, in every
    /// sequence container.
    pub fn expire(&mut self, writer: Writer, pin: u64) -> Result<usize, Error> {
        let mut gone = 0;
        let held: Vec<u32> = self
            .holding
            .range((writer, 0), (writer, u32::MAX))
            .map(|entry| entry.0 .1)
            .collect();
        for handle in held {
            let (here, holds) = match &mut self.node(handle).body {
                Container::Text(text) => {
                    let reached = text
                        .overrides
                        .of(writer)
                        .next()
                        .is_some_and(|held| held.placed.seq <= pin)
                        || text
                            .marks
                            .of(writer)
                            .next()
                            .is_some_and(|mark| mark.seq <= pin)
                        || text
                            .order
                            .own
                            .of(writer)
                            .next()
                            .is_some_and(|own| own.seq <= pin);
                    let here = if reached {
                        text.expire(writer, pin)?
                    } else {
                        0
                    };
                    (
                        here,
                        text.overrides.of(writer).next().is_some()
                            || text.marks.of(writer).next().is_some()
                            || text.order.own.of(writer).next().is_some(),
                    )
                }
                Container::List(list) => {
                    let here = list.expire(writer, pin)?;
                    (here, list.keeps(writer))
                }
                _ => (0, false),
            };
            if here > 0 {
                self.save(handle);
            }
            if !holds {
                self.holding.remove(&(writer, handle), &(writer, handle));
            }
            gone += here;
        }
        Ok(gone)
    }

    /// A reclaim (docs/spec/sync/reclaim.yaml, Aliases): the fresh writer `to` takes `from`'s frame
    /// in every sequence container.
    pub fn reclaim(&mut self, from: Writer, to: Writer) {
        for handle in 0..u32::try_from(self.nodes.len()).unwrap_or(u32::MAX) {
            match &mut self.node(handle).body {
                Container::Text(text) => text.reclaim(from, to),
                Container::List(list) => list.reclaim(from, to),
                _ => continue,
            }
            self.save(handle);
        }
        let moved: Vec<u32> = self
            .holding
            .range((from, 0), (from, u32::MAX))
            .map(|entry| entry.0 .1)
            .collect();
        self.holding.remove(&(from, 0), &(from, u32::MAX));
        for handle in moved {
            self.holding.insert((to, handle), ());
        }
    }

    /// A container's directory key: its path's steps, `0x00 lp(key) | 0x01 item`, with no count
    /// before them, so a container's entry sorts right before its descendants' and its sibling
    /// lists', and a list's new item files beside the entries it changes.
    fn entry(path: &[Step], out: &mut value::Writer) {
        for step in path {
            match step {
                Step::Key(key) => {
                    out.byte(0);
                    out.str(key);
                }
                Step::Item(id) => {
                    out.byte(1);
                    out.raw(&id.bytes());
                }
            }
        }
    }

    /// The path a directory key names, up to the end, a sibling list's `0x02` or a run's `0x03`,
    /// into `path`.
    fn unkeyed(key: &mut value::Reader<'_>, path: &mut Vec<Step>) -> Result<(), Error> {
        path.clear();
        while key.rest().first().is_some_and(|byte| *byte < SIBLING) {
            path.push(match key.tag(2)? {
                0 => Step::Key(key.str()?),
                _ => Step::Item(super::codec::read_key_id(key)?),
            });
        }
        Ok(())
    }

    /// A directory key's first item step: where it starts, its item and where it ends.
    fn first_item(key: &[u8]) -> Result<Option<(usize, Id, usize)>, Error> {
        let mut reader = value::Reader::new(key);
        while reader.rest().first().is_some_and(|byte| *byte < SIBLING) {
            let start = reader.at();
            if reader.tag(2)? == 0 {
                reader.text()?;
            } else {
                let item = super::codec::read_key_id(&mut reader)?;
                return Ok(Some((start, item, reader.at())));
            }
        }
        Ok(None)
    }

    /// The slot the container a directory key names fills and its schema position, the key's
    /// steps walked against the containers held, up to its end, a sibling list's `0x02` or a
    /// run's `0x03`.
    fn located(&self, key: &mut value::Reader<'_>) -> Result<(Option<(u32, Link)>, u32), Error> {
        let mut parent: Option<(u32, Link)> = None;
        while key.rest().first().is_some_and(|byte| *byte < SIBLING) {
            let above = match &parent {
                None => 0,
                Some((up, link)) => self.child(*up, link)?,
            };
            let link = match key.tag(2)? {
                0 => Link::Key(
                    self.shapes
                        .get(self.held(above).shape)
                        .key(key.text()?)
                        .and_then(|index| u32::try_from(index).ok())
                        .ok_or_else(|| {
                            Error::mismatch("a directory entry the schema does not hold")
                        })?,
                ),
                _ => Link::Item(super::codec::read_key_id(key)?),
            };
            parent = Some((above, link));
        }
        let at = self.position(parent.as_ref())?;
        Ok((parent, at))
    }

    /// The container filling `link` in container `above`.
    fn child(&self, above: u32, link: &Link) -> Result<u32, Error> {
        match link {
            Link::Key(index) => self
                .held(above)
                .keys
                .get(*index as usize)
                .copied()
                .filter(|child| *child != NONE),
            Link::Item(item) => self.item(above, item)?,
        }
        .ok_or_else(|| Error::mismatch("a container the field does not hold"))
    }

    /// The container a directory key names: the field's own for a key of no steps.
    fn resolved(&self, key: &[u8]) -> Result<u32, Error> {
        match self.located(&mut value::Reader::new(key))?.0 {
            None => Ok(0),
            Some((above, link)) => self.child(above, &link),
        }
    }

    /// A sibling list's directory key: its list's key, then `0x02 ‖ opt(parent)`.
    fn sibling(path: &[Step], parent: Option<Id>) -> Vec<u8> {
        let mut out = value::Writer::new();
        Self::entry(path, &mut out);
        out.byte(SIBLING);
        out.option(parent.as_ref(), &mut |out, id| out.raw(&id.bytes()));
        out.finish()
    }

    /// A tree's run of placement keys' directory key: its list's key, then `0x03 ‖ first`.
    fn run(path: &[Step], first: &Id) -> Vec<u8> {
        let mut out = value::Writer::new();
        Self::entry(path, &mut out);
        out.byte(RUN);
        out.raw(&first.bytes());
        out.finish()
    }

    /// Set each directory entry `key` to its `data`, one filed `once` only when the directory
    /// does not hold it, and delete each of no data: the entries that stand together in the
    /// directory, held or new, replaced as one run, so a run of fresh containers rebuilds the
    /// pages it lands in once rather than once an entry.
    fn enter(
        &mut self,
        nodes: &dyn Nodes,
        mut entries: Vec<(Vec<u8>, Option<Vec<u8>>, bool)>,
    ) -> Result<(), Error> {
        entries.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let mut runs: Vec<(u64, u64, Vec<super::view::Leaf>)> = Vec::new();
        for (key, data, once) in entries {
            let (at, held) = self.seek(nodes, &key)?;
            if (once || data.is_none()) && held == data.is_some() {
                continue;
            }
            let entry = data
                .map(|data| {
                    super::view::Leaf::new(&key, &key, 1, Some(super::view::Data::bytes(&data)))
                })
                .transpose()?;
            let to = at + u64::from(held);
            match runs.last_mut() {
                Some((_, end, leaves)) if *end == at => {
                    *end = to;
                    leaves.extend(entry);
                }
                _ => runs.push((at, to, entry.into_iter().collect())),
            }
        }
        for (from, to, leaves) in runs.into_iter().rev() {
            // A directory with entries waiting may hold pages not read: a replace that steps onto
            // one leaves it as it stood, as the copy it ran on is dropped, the page read, and it
            // runs again. With none waiting and no tree paged every page was read at open.
            if self.unread.is_none() && !self.paged {
                self.directory.replace(from, to, leaves)?;
                continue;
            }
            loop {
                let mut trial = self.directory.clone();
                match trial.replace(from, to, leaves.clone()) {
                    Err(Error::Unreached(_, Miss::Page(row))) => row.read(nodes)?,
                    done => {
                        done?;
                        self.directory = trial;
                        break;
                    }
                }
            }
        }
        Ok(())
    }

    /// Write every container's pages changed since, its stale slots rebuilt first, and file each
    /// one's tops in the directory: the field's tops, `opt(directory item) u32(next)`. A
    /// directory entry is `0x00 ‖ kind ‖ tops` for a container (a text's roots and pages; a map's
    /// or set's `0x01 ‖ opt(digest) ‖ leaves` or `0x00 ‖ roots`; a count's `f64`; a cell's
    /// `opt(value)`; nothing for a list), keyed by its path, and `0x01 ‖ roots ‖ pages` for a
    /// list's or tree's sibling list, keyed by its list's path, `0x02` and its parent node. A
    /// container's or sibling list's trees are its entry's while their level-0 pages hold at most
    /// `BUDGET` bytes, a map's or set's as its leaves (`View::write_leaves`), a text's or sibling
    /// list's as pages (`Inline::persist`), and rows at the store's version past it, so the
    /// directory's rows pack small containers as they pack its entries.
    pub fn persist(
        &mut self,
        nodes: &mut dyn Nodes,
        hashes: &mut Hashes,
    ) -> Result<Vec<u8>, Error> {
        self.root(hashes)?;
        let mut entries = Vec::new();
        let changed = Self::handles(&self.changed);
        self.changed = Sorted::default();
        for handle in changed {
            if !self.held(handle).unsaved {
                continue;
            }
            let path = self.path(handle);
            let tag = self.tag(handle);
            let next = &mut self.next;
            let node = &mut self.nodes[handle as usize];
            node.unsaved = false;
            let mut data = value::Writer::new();
            data.byte(CONTAINER);
            data.byte(tag);
            let view = |item: Option<super::view::Item>| Roots {
                view: item,
                ..Roots::default()
            };
            let held = node.inline;
            let mut paged = |trees: &mut View, data: &mut value::Writer| {
                if trees.content(BUDGET)? <= BUDGET {
                    trees.forget(if held { None } else { Some(&mut *nodes) })?;
                    data.byte(LEAVES);
                    trees.write_leaves(data, hashes);
                    return Ok::<_, Error>(true);
                }
                if held {
                    trees.forget(None)?;
                }
                if trees.container == u32::MAX {
                    trees.container = *next;
                    *next += 1;
                }
                data.byte(ROWS);
                data.raw(&view(trees.persist(nodes, hashes)?).encode());
                Ok(false)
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
                        entries.push((Self::sibling(&path, parent), Some(tops.finish()), false));
                    }
                    let (runs, retired) = list.entries();
                    for (first, len, parent) in runs {
                        let mut run = value::Writer::new();
                        run.byte(RUN_ENTRY);
                        run.u32(len);
                        run.option(parent.as_ref(), &mut |out, id| out.raw(&id.bytes()));
                        entries.push((Self::run(&path, &first), Some(run.finish()), false));
                    }
                    for first in retired {
                        entries.push((Self::run(&path, &first), None, false));
                    }
                }
                Container::Map(map) => node.inline = paged(&mut map.view, &mut data)?,
                Container::Set(set) => node.inline = paged(&mut set.view, &mut data)?,
                Container::Count(count, claim) => {
                    data.f64(*count);
                    if *claim > 0 {
                        data.u64(*claim);
                    }
                }
                Container::Cell(cell, claim) => {
                    data.option(cell.as_ref(), &mut |out, value| {
                        value.write(out);
                    });
                    if *claim > 0 {
                        data.u64(*claim);
                    }
                }
            }
            // A list's entry is its kind alone, which never changes once filed.
            let once = matches!(node.body, Container::List(_));
            let mut key = value::Writer::new();
            Self::entry(&path, &mut key);
            entries.push((key.finish(), Some(data.finish()), once));
        }
        self.enter(&*nodes, entries)?;
        let top = self.persist_directory(nodes, hashes)?;
        let mut out = value::Writer::new();
        out.option(top.as_ref(), &mut |out, top| top.write(out));
        out.u32(self.next);
        Ok(out.finish())
    }

    /// Write the directory's changed pages, each keeping its leaves' data only while an entry on
    /// it waits there (docs/engineering/size.yaml, Resident): its top item.
    fn persist_directory(
        &mut self,
        nodes: &mut dyn Nodes,
        hashes: &mut Hashes,
    ) -> Result<Option<super::view::Item>, Error> {
        let mut directory = std::mem::take(&mut self.directory);
        let top = if self.unread.is_none() && !self.paged {
            directory.persist_as(nodes, hashes, None)
        } else {
            directory.persist_as(nodes, hashes, Some(&|key| self.pending(key)))
        };
        self.directory = directory;
        #[cfg(feature = "bench")]
        {
            let (written, read) = self.directory.resident();
            RESIDENT[0].fetch_max(written, Ordering::Relaxed);
            RESIDENT[1].fetch_max(read, Ordering::Relaxed);
        }
        top
    }

    /// The field of `kind` its tops name, read whole from its pages: every container its
    /// directory holds, made under its path, then every sibling list into its list.
    pub fn open(kind: &Kind, nodes: &dyn Nodes, tops: &[u8]) -> Result<Self, Error> {
        let mut field = Self::opened(kind, nodes, tops, None)?;
        field.index();
        Ok(field)
    }

    /// [`Self::open`] with each list's order and each text's order, view and marks whose pages
    /// are rows read only where a walk steps (`reach`), its overrides and marks the ones `lists`
    /// holds ([`Self::lists`]); a tree's are read whole.
    pub fn lazy(kind: &Kind, nodes: &dyn Nodes, tops: &[u8], lists: &[u8]) -> Result<Self, Error> {
        let mut reader = value::Reader::new(lists);
        let mut held = BTreeMap::new();
        for _ in 0..reader.count()? {
            let container = reader.u32()?;
            held.insert(container, super::text::read_lists(&mut reader)?);
        }
        let groups = (0..reader.count()?)
            .map(|_| reader.bytes())
            .collect::<Result<Vec<_>, _>>()?;
        reader.finish()?;
        let mut field = Self::opened(kind, nodes, tops, Some(&mut held))?;
        for group in groups {
            let Some((start, item, _)) = Self::first_item(&group)? else {
                let mut key = value::Reader::new(&group);
                let mut path = Vec::new();
                Self::unkeyed(&mut key, &mut path)?;
                if key.byte()? != SIBLING {
                    return Err(Error::mismatch("a listed group of no item or sibling list"));
                }
                let parent = key.option(&mut |key| super::codec::read_key_id(key))?;
                key.finish()?;
                let handle = field.handle(&path)?;
                if let Container::List(list) = &field.held(handle).body {
                    if list.paged() && !list.restored(parent) {
                        let miss = Miss::List(parent);
                        field.page_in(nodes, handle, &miss, Some(&mut held))?;
                    }
                }
                continue;
            };
            let list = field.resolved(group.get(..start).unwrap_or_default())?;
            field.read_items(nodes, list, &[item], Some(&mut held))?;
        }
        field.index();
        Ok(field)
    }

    /// Every sequence container's overrides and own-authored-delete marks, by its order's page
    /// container, then the directory key of each list item an open restores
    /// ([`Self::groups`]), as a store keeps them beside the field's tops for [`Self::lazy`]:
    /// `count (u32(container) lists)* count lp(key)*`.
    #[must_use]
    pub fn lists(&self) -> Vec<u8> {
        let mut held = Vec::new();
        for handle in Self::handles(&self.history) {
            match &self.held(handle).body {
                Container::Text(text) if !text.overrides.is_empty() || !text.marks.is_empty() => {
                    held.push((text.order.container, (&text.overrides, &text.marks)));
                }
                Container::List(list) => held.extend(list.lists()),
                _ => {}
            }
        }
        let mut out = value::Writer::new();
        out.count(held.len());
        for (container, lists) in held {
            out.u32(container);
            super::text::write_lists(lists, &mut out);
        }
        let groups = self.groups();
        out.count(groups.len());
        for group in &groups {
            out.bytes(group);
        }
        out.finish()
    }

    /// The directory key of every list item holding a map's or set's rows, or a text or a list
    /// that may hold history (a tombstone, a dropped run, an override or an own-authored-delete
    /// mark), and of every sibling list of a tree no item holds that may hold history: an open
    /// read in part restores those ([`Self::lazy`]), so expiry and collection reach every
    /// container that holds history, and every other item and sibling list waits in the
    /// directory.
    /// Each is restored in any field that holds one, so the restored containers name them all.
    fn groups(&self) -> BTreeSet<Vec<u8>> {
        let mut out = BTreeSet::new();
        for handle in 0..u32::try_from(self.nodes.len()).unwrap_or(u32::MAX) {
            let mut at = handle;
            let mut item = false;
            while let Some((above, link)) = &self.held(at).parent {
                item |= matches!(link, Link::Item(_));
                at = *above;
            }
            let node = self.held(handle);
            if let (Container::List(list), false) = (&node.body, item) {
                if list.tree {
                    let path = self.path(handle);
                    for sibling in list.history().filter(|sibling| sibling.parent.is_some()) {
                        out.insert(Self::sibling(&path, sibling.parent));
                    }
                }
            }
            let standing = !item
                || match &node.body {
                    Container::Count(..) | Container::Cell(..) => true,
                    Container::Map(_) | Container::Set(_) => node.inline,
                    Container::Text(_) | Container::List(_) => self.settled(handle),
                };
            if standing {
                continue;
            }
            let path = self.path(handle);
            if let Some(at) = path.iter().position(|step| matches!(step, Step::Item(_))) {
                let mut key = value::Writer::new();
                Self::entry(path.get(..=at).unwrap_or_default(), &mut key);
                out.insert(key.finish());
            }
        }
        out
    }

    /// `work` on this field, each order read in part read from `nodes` wherever the work steps,
    /// as [`Text::reach`]: on a copy while a page is unread, read in and the work done again from
    /// the start each time it steps onto one.
    pub fn reach<T>(
        &mut self,
        nodes: &dyn Nodes,
        mut work: impl FnMut(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let mut out = None;
        self.reached(nodes, &mut |field| {
            out = Some(work(field)?);
            Ok(())
        })?;
        out.ok_or_else(|| Error::mismatch("a reach that ran no work"))
    }

    fn reached(
        &mut self,
        nodes: &dyn Nodes,
        work: &mut dyn FnMut(&mut Self) -> Result<(), Error>,
    ) -> Result<(), Error> {
        loop {
            if self.lazy.is_empty() && self.unread.is_none() {
                return work(self);
            }
            let mut trial = self.clone();
            match work(&mut trial) {
                Err(Error::Unreached(container, miss)) => {
                    self.fill_order(nodes, container, &miss)?;
                }
                done => {
                    *self = trial;
                    return done;
                }
            }
        }
    }

    /// `work` on this field for each step of `0..count` in turn, as [`Self::reach`] does one: a
    /// step that fails with a mismatch leaves the field as it stood before that step. One copy
    /// taken before a run of steps stands for all of them, so the pages they change are copied
    /// once, not once a step; a step that steps onto an unread page or does not hold returns the
    /// field to that copy and places the run's held steps again, and a new run starts there, so
    /// each step is placed at most twice.
    pub fn reach_each(
        &mut self,
        nodes: &dyn Nodes,
        count: usize,
        work: &mut dyn FnMut(&mut Self, usize) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let mut held = Vec::with_capacity(count);
        let mut start = self.clone();
        let mut run = 0;
        while held.len() < count {
            let at = held.len();
            match work(self, at) {
                Ok(()) => held.push(true),
                Err(error @ (Error::Unreached(..) | Error::Mismatch(_))) => {
                    *self = start;
                    if let Error::Unreached(container, miss) = &error {
                        self.fill_order(nodes, *container, miss)?;
                    }
                    for again in run..at {
                        if held.get(again).copied().unwrap_or(false) {
                            self.reached(nodes, &mut |field| work(field, again))?;
                        }
                    }
                    if matches!(error, Error::Mismatch(_)) {
                        held.push(false);
                    }
                    start = self.clone();
                    run = held.len();
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    /// Read in what `miss` names in the order of page container `container`, which leaves the
    /// lazy containers once read whole.
    fn fill_order(&mut self, nodes: &dyn Nodes, container: u32, miss: &Miss) -> Result<(), Error> {
        if let Miss::Entry(item) = miss {
            // A root reads each stale item of the list in turn: they are restored together, so
            // it walks again once, not once an item.
            let mut walk = match &self.held(container).body {
                Container::List(list) => list.stale(),
                _ => Climb::default(),
            };
            // A paged tree's stale items climb to their parents through runs, sibling lists and
            // order pages it may not have read yet: each is read in, and the climb goes on.
            loop {
                let step = match &self.held(container).body {
                    Container::List(list) => list.climb(&mut walk),
                    _ => Ok(()),
                };
                match step {
                    Err(Error::Unreached(held, missed)) => self.fill_order(nodes, held, &missed)?,
                    done => break done?,
                }
            }
            let mut items = vec![*item];
            items.extend(walk.nodes);
            return self.read_items(nodes, container, &items, None);
        }
        if let Miss::Placement(_) | Miss::List(_) = miss {
            let handle = self
                .lazy
                .below(&container)
                .filter(|(held, _)| *held == container)
                .map(|(_, handle)| handle)
                .ok_or_else(|| Error::mismatch("a tree the field does not hold"))?;
            self.page_in(nodes, handle, miss, None)?;
            if let Miss::Placement(key) = miss {
                self.climb(nodes, handle, key)?;
            }
            return Ok(());
        }
        let handle = self
            .lazy
            .below(&container)
            .filter(|(held, _)| *held == container)
            .map(|(_, handle)| handle)
            .ok_or_else(|| Error::mismatch("an order the field does not hold"))?;
        let complete = match &mut self.node(handle).body {
            Container::Text(text) => {
                text.order.reach(nodes, miss)?;
                text.complete()
            }
            Container::List(list) => {
                list.reach(container, nodes, miss)?;
                list.lazy().all(|held| held != container)
            }
            _ => return Err(Error::mismatch("an order in a container that holds none")),
        };
        if complete {
            self.lazy.remove(&container, &container);
        }
        Ok(())
    }

    /// Whether list `list`'s item `item` may wait in the directory: its list's items wait, and
    /// no walk took up its entries yet.
    fn waits(&self, list: u32, item: Id) -> bool {
        let key = (list, item);
        self.unread.as_ref().is_some_and(|unread| {
            unread
                .lists
                .below(&list)
                .is_some_and(|(held, ())| held == list)
                && unread.read.below(&key).is_none_or(|(held, ())| held != key)
        })
    }

    /// Whether directory key `key` names an entry a walk may read from the directory again: a
    /// waiting item's, or a paged tree's run or sibling list not restored. A key it cannot place
    /// is kept.
    fn pending(&self, key: &[u8]) -> bool {
        match Self::first_item(key) {
            Ok(Some((start, item, _))) => {
                return self.unread.is_some()
                    && key
                        .get(..start)
                        .and_then(|list| self.resolved(list).ok())
                        .is_none_or(|list| self.waits(list, item));
            }
            Ok(None) => {}
            Err(_) => return true,
        }
        if !self.paged {
            return false;
        }
        let mut reader = value::Reader::new(key);
        let mut path = Vec::new();
        if Self::unkeyed(&mut reader, &mut path).is_err() {
            return true;
        }
        let sibling = match reader.rest() {
            [RUN, ..] => None,
            [SIBLING, ..] => {
                let parent = reader
                    .byte()
                    .and_then(|_| reader.option(&mut |reader| super::codec::read_key_id(reader)));
                let Ok(parent) = parent else {
                    return true;
                };
                Some(parent)
            }
            _ => return false,
        };
        let Ok(handle) = self.handle(&path) else {
            return true;
        };
        match (&self.held(handle).body, sibling) {
            (Container::List(list), Some(parent)) => list.paged() && !list.restored(parent),
            (Container::List(list), None) => list.paged(),
            _ => false,
        }
    }

    /// Restore the containers list `list`'s items `items` hold from their directory entries, and
    /// the sibling lists they hold, with the overrides and marks `lists` holds for them.
    fn read_items(
        &mut self,
        nodes: &dyn Nodes,
        list: u32,
        items: &[Id],
        lists: Option<&mut BTreeMap<u32, super::text::Lists>>,
    ) -> Result<(), Error> {
        // An item waits only while its containers hold no history (`Self::groups`), so one a walk
        // restores holds no overrides or marks and its orders open at their tops.
        let mut quiet = BTreeMap::new();
        let mut lists = lists.or(Some(&mut quiet));
        let mut prefix = value::Writer::new();
        Self::entry(&self.path(list), &mut prefix);
        let mut prefix = prefix.finish();
        let base = prefix.len();
        let mut siblings = Vec::new();
        let mut path = Vec::new();
        let from = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
        for item in items {
            if !self.waits(list, *item) {
                continue;
            }
            if let Some(unread) = &mut self.unread {
                Arc::make_mut(unread).read.insert((list, *item), ());
            }
            prefix.truncate(base);
            prefix.push(1);
            prefix.extend_from_slice(&item.bytes());
            let (mut at, _) = self.seek(nodes, &prefix)?;
            while let Some((_, entry)) = Self::paging(nodes, &mut || self.directory.leaf(at))? {
                if !entry.key().starts_with(&prefix) {
                    break;
                }
                self.entered_at(
                    nodes,
                    &entry,
                    &mut siblings,
                    &mut path,
                    lists.as_deref_mut(),
                )?;
                at += 1;
            }
        }
        self.siblings(nodes, siblings, lists)?;
        self.aliased(from);
        Ok(())
    }

    /// Every container from handle `from` on that a list item holds reads its authors through
    /// the reclaims of the list holding the item (docs/spec/sync/reclaim.yaml, Directory): a reclaim
    /// reaches the containers the field holds, never an entry waiting in the directory, so a
    /// container restored from one (`Self::read_items`, or a version read whole) takes them from
    /// its list. A list is restored before what its items hold, so each list read from took its own
    /// first.
    fn aliased(&mut self, from: u32) {
        for handle in from..u32::try_from(self.nodes.len()).unwrap_or(u32::MAX) {
            if !matches!(
                self.held(handle).body,
                Container::Text(_) | Container::List(_)
            ) {
                continue;
            }
            let mut at = handle;
            let list = loop {
                match &self.held(at).parent {
                    Some((above, Link::Item(_))) => break Some(*above),
                    Some((above, Link::Key(_))) => at = *above,
                    None => break None,
                }
            };
            let Some(Container::List(list)) = list.map(|list| &self.held(list).body) else {
                continue;
            };
            let aliases = list.aliases().clone();
            match &mut self.node(handle).body {
                Container::Text(text) => text.order.aliases = aliases,
                Container::List(list) => list.alias(&aliases),
                _ => {}
            }
        }
    }

    /// Read every list view an open left in rows (`View::lazy`), and the directory's pages while
    /// list items wait there, restoring each waiting item a render cannot read off its entries:
    /// what renders the whole value reads every item it holds.
    pub fn read(&mut self, nodes: &dyn Nodes) -> Result<(), Error> {
        if self.paged {
            self.paged = false;
            let paged: Vec<u32> = self
                .lazy
                .all()
                .map(|(_, handle)| *handle)
                .filter(|handle| {
                    matches!(&self.held(*handle).body, Container::List(list) if list.paged())
                })
                .collect();
            for handle in paged {
                self.unpage(nodes, handle)?;
            }
        }
        if let Some(unread) = &self.unread {
            self.directory.read(nodes)?;
            let lists: Vec<u32> = if Self::deferred(&self.shapes.get(0).kind) {
                unread
                    .lists
                    .all()
                    .map(|(list, ())| *list)
                    .filter(|list| match &self.shapes.get(self.held(*list).shape).kind {
                        Kind::List(item) => Self::sequenced(item),
                        _ => true,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            for list in lists {
                let items = self.waiting(nodes, list, false)?;
                if !items.is_empty() {
                    self.read_items(nodes, list, &items, None)?;
                }
            }
        }
        let lazy: Vec<(u32, u32)> = self.lazy.all().copied().collect();
        for (container, handle) in lazy {
            let complete = match &mut self.node(handle).body {
                Container::List(list) => {
                    list.read(nodes)?;
                    list.lazy().all(|held| held != container)
                }
                Container::Text(text) => {
                    text.read(nodes)?;
                    text.complete()
                }
                _ => continue,
            };
            if complete {
                self.lazy.remove(&container, &container);
            }
        }
        Ok(())
    }

    /// Restore every list item's containers an open left in the directory, and read every list
    /// view it left in rows: what reads the whole value (a render, the diff a write is taken
    /// against) holds every container.
    pub fn whole(&mut self, nodes: &dyn Nodes) -> Result<(), Error> {
        self.read(nodes)?;
        let Some(unread) = &self.unread else {
            return Ok(());
        };
        let lists: Vec<u32> = unread.lists.all().map(|(list, ())| *list).collect();
        for list in lists {
            let items = self.waiting(nodes, list, true)?;
            self.read_items(nodes, list, &items, None)?;
        }
        self.unread = None;
        Ok(())
    }

    /// List `list`'s items whose entries the directory holds: every one, or with `all` unset
    /// only those holding a container that does not stand in its entries (a text, a list, a
    /// map's or set's rows), which a render cannot read off them.
    fn waiting(&self, nodes: &dyn Nodes, list: u32, all: bool) -> Result<Vec<Id>, Error> {
        let mut prefix = value::Writer::new();
        Self::entry(&self.path(list), &mut prefix);
        let mut prefix = prefix.finish();
        prefix.push(1);
        let (mut at, _) = self.seek(nodes, &prefix)?;
        let mut items: Vec<Id> = Vec::new();
        while let Some((_, entry)) = Self::paging(nodes, &mut || self.directory.leaf(at))? {
            if !entry.key().starts_with(&prefix) {
                break;
            }
            at += 1;
            let Some((_, item, _)) = Self::first_item(entry.key())? else {
                continue;
            };
            if items.last() == Some(&item) || (!all && Self::standing(entry.data())) {
                continue;
            }
            items.push(item);
        }
        Ok(items)
    }

    /// Whether `kind` holds a text, a list or a tree: what an item may hold that waits in the
    /// directory but does not stand in its entries.
    fn sequenced(kind: &Kind) -> bool {
        match kind {
            Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_) => true,
            Kind::Map(fields) => fields.iter().any(|(_, kind)| Self::sequenced(kind)),
            Kind::Set | Kind::Count | Kind::Cell | Kind::Value => false,
        }
    }

    /// Whether `kind` declares a list whose items may hold what `sequenced` names, or a tree.
    fn deferred(kind: &Kind) -> bool {
        match kind {
            Kind::List(item) => Self::sequenced(item),
            Kind::Tree(_) => true,
            Kind::Map(fields) => fields.iter().any(|(_, kind)| Self::deferred(kind)),
            Kind::Text | Kind::Rich | Kind::Set | Kind::Count | Kind::Cell | Kind::Value => false,
        }
    }

    /// Whether directory entry data `data` names a container that stands in its entry alone: a
    /// map's or set's leaves, a count, a cell.
    fn standing(data: Option<&[u8]>) -> bool {
        let Some([CONTAINER, tag, rest @ ..]) = data else {
            return false;
        };
        match *tag {
            tag if tag == Kind::Count.tag() || tag == Kind::Cell.tag() => true,
            tag if tag == Kind::Set.tag() || tag == Kind::Map(Vec::new()).tag() => {
                rest.first() == Some(&LEAVES)
            }
            _ => false,
        }
    }

    /// Before a persist that retires `keys`, which this field may share with the version that
    /// retired them: [`Order::reach_rows`] on every order read in part.
    pub fn reach_rows(&mut self, nodes: &dyn Nodes, keys: &[Key]) -> Result<(), Error> {
        let lazy: Vec<(u32, u32)> = self.lazy.all().copied().collect();
        for (container, handle) in lazy {
            let complete = match &mut self.node(handle).body {
                Container::Text(text) => {
                    text.reach_rows(nodes, keys)?;
                    text.complete()
                }
                Container::List(list) => {
                    list.reach_rows(nodes, keys)?;
                    list.lazy().all(|held| held != container)
                }
                _ => continue,
            };
            if complete {
                self.lazy.remove(&container, &container);
            }
        }
        Ok(())
    }

    /// File every order leaf's runs where its last page stands (`Order::file`): a field read
    /// whole from pages no persist of it wrote, as a snapshot's are.
    pub fn file(&self, nodes: &mut dyn Nodes) -> Result<(), Error> {
        for node in self.nodes.all().filter(|node| !node.inline) {
            match &node.body {
                Container::Text(text) => text.file(nodes)?,
                Container::List(list) => list.file(nodes)?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether `kind` declares a list or a tree anywhere: only their items wait in a directory.
    fn listed(kind: &Kind) -> bool {
        match kind {
            Kind::List(_) | Kind::Tree(_) => true,
            Kind::Map(fields) => fields.iter().any(|(_, kind)| Self::listed(kind)),
            Kind::Text | Kind::Rich | Kind::Set | Kind::Count | Kind::Cell | Kind::Value => false,
        }
    }

    /// The field its tops name: read whole, every container its directory holds made under its
    /// path, then every sibling list into its list; or, given `lists` (`Self::lazy`), its
    /// directory read where a walk steps (`View::lazy`), every list item's entries left there
    /// unread, so an open reads a page a level for each container outside a list's items.
    fn opened(
        kind: &Kind,
        nodes: &dyn Nodes,
        tops: &[u8],
        mut lists: Option<&mut BTreeMap<u32, super::text::Lists>>,
    ) -> Result<Self, Error> {
        let mut reader = value::Reader::new(tops);
        let top = reader.option(&mut |reader| super::view::Item::read(reader))?;
        let next = reader.u32()?;
        reader.finish()?;
        // A field whose kind declares no list reads every entry at open, so its directory opens
        // whole.
        let waits = lists.is_some() && Self::listed(kind);
        let directory = if waits {
            View::lazy(0, Tree::Directory, nodes, top.as_ref())?
        } else {
            View::open_of(0, Tree::Directory, nodes, top.as_ref())?
        };
        let mut field = Self {
            shapes: Arc::new(Shapes::new(kind)),
            nodes: Slots::default(),
            items: Sorted::default(),
            next,
            paged: false,
            directory,
            history: Sorted::default(),
            holding: Sorted::default(),
            changed: Sorted::default(),
            lazy: Sorted::default(),
            unread: None,
        };
        let mut siblings = Vec::new();
        let mut path = Vec::new();
        let mut at = 0;
        while let Some((_, entry)) = Self::paging(nodes, &mut || field.directory.leaf(at))? {
            if waits {
                if let Some((start, _, _)) = Self::first_item(entry.key())? {
                    // A list's items' keys are its path then `0x01`: the next entry not an item's
                    // is the first at its path then `0x02`, a sibling list's.
                    let list = entry.key().get(..start).unwrap_or_default();
                    let container = field.resolved(list)?;
                    let unread = field.unread.get_or_insert_with(Arc::default);
                    Arc::make_mut(unread).lists.insert(container, ());
                    let mut past = list.to_vec();
                    past.push(SIBLING);
                    at = field.seek(nodes, &past)?.0;
                    continue;
                }
            }
            if waits {
                if let Some(past) = field.skips(&entry)? {
                    at = field.seek(nodes, &past)?.0;
                    continue;
                }
            }
            at += 1;
            field.entered_at(
                nodes,
                &entry,
                &mut siblings,
                &mut path,
                lists.as_deref_mut(),
            )?;
        }
        field.siblings(nodes, siblings, lists)?;
        field.aliased(0);
        Ok(field)
    }

    /// A tree opened at its tops restores its root list alone: at its first other sibling list's
    /// entry, or its first run's, it reads every other from the directory where a lookup steps
    /// (`List::page`), and an open goes on past its entries, at the key this answers.
    fn skips(&mut self, entry: &super::view::Leaf) -> Result<Option<Vec<u8>>, Error> {
        if entry
            .data()
            .is_none_or(|data| data.first() == Some(&CONTAINER))
        {
            return Ok(None);
        }
        let mut key = value::Reader::new(entry.key());
        while key.rest().first().is_some_and(|byte| *byte < SIBLING) {
            if key.tag(2)? == 0 {
                key.text()?;
            } else {
                super::codec::read_key_id(&mut key)?;
            }
        }
        let start = key.at();
        let paged = match key.rest() {
            [RUN, ..] => true,
            [SIBLING, rest @ ..] => rest.first().is_some_and(|tag| *tag != 0),
            _ => false,
        };
        if !paged {
            return Ok(None);
        }
        let mut path = Vec::new();
        Self::unkeyed(&mut value::Reader::new(entry.key()), &mut path)?;
        let handle = self.handle(&path)?;
        let container = match &mut self.node(handle).body {
            Container::List(list) if list.tree => {
                list.page();
                list.container
            }
            _ => return Ok(None),
        };
        self.lazy.insert(container, handle);
        self.paged = true;
        let mut past = entry.key().get(..start).unwrap_or_default().to_vec();
        past.push(PAST);
        Ok(Some(past))
    }

    /// Read in what `miss` names in paged tree `handle` from the directory: the sibling list
    /// under a node, restored at its tops, or the run filing which list holds a placement.
    fn page_in(
        &mut self,
        nodes: &dyn Nodes,
        handle: u32,
        miss: &Miss,
        lists: Option<&mut BTreeMap<u32, super::text::Lists>>,
    ) -> Result<(), Error> {
        let path = self.path(handle);
        match miss {
            Miss::List(parent) => {
                let key = Self::sibling(&path, *parent);
                let (at, held) = self.seek(nodes, &key)?;
                let entry = if held {
                    Self::paging(nodes, &mut || self.directory.leaf(at))?
                } else {
                    None
                };
                let next = &mut self.next;
                let Container::List(list) = &mut self.nodes[handle as usize].body else {
                    return Err(Error::mismatch("a sibling list of no list"));
                };
                let Some((_, entry)) = entry else {
                    list.missing(*parent);
                    return Ok(());
                };
                let data = entry
                    .data()
                    .and_then(|data| data.strip_prefix(&[SIBLING_ENTRY]))
                    .ok_or_else(|| Error::mismatch("a sibling entry of no tops"))?;
                let mut tops = value::Reader::new(data);
                let roots = Roots::read(&mut tops)?;
                let inline = Inline::read(&mut tops)?;
                tops.finish()?;
                // A sibling list holding overrides or marks was restored at open (`Self::lists`),
                // so one read here holds none but those `lists` names.
                let held = roots
                    .order
                    .as_ref()
                    .and_then(|top| {
                        lists.and_then(|lists| lists.remove(&top.key.position.container))
                    })
                    .unwrap_or_default();
                list.restore(*parent, nodes, (&roots, inline), next, Some(held))?;
                for container in list.lazy() {
                    self.lazy.insert(container, handle);
                }
                Ok(())
            }
            Miss::Placement(key) => {
                let mut prefix = Self::run(&path, key);
                let (at, held) = self.seek(nodes, &prefix)?;
                prefix.truncate(prefix.len() - ID);
                let entry = match at.checked_sub(u64::from(!held)) {
                    Some(at) => Self::paging(nodes, &mut || self.directory.leaf(at))?,
                    None => None,
                };
                let run = match entry {
                    Some((_, entry)) => match entry.key().strip_prefix(&prefix[..]) {
                        Some(first) => Some(Self::filed(first, entry.data())?),
                        None => None,
                    },
                    None => None,
                };
                let Container::List(list) = &mut self.node(handle).body else {
                    return Err(Error::mismatch("a run of no list"));
                };
                list.found(key, run);
                Ok(())
            }
            _ => Err(Error::mismatch("a directory miss of no tree")),
        }
    }

    /// Read in, from paged tree `handle`'s directory and its orders' pages, the path from
    /// placement `key`'s node to its root (`List::climb`): a walk that looks a node up in a tree
    /// walks its ancestors next, so the work it reaches runs again once, not once a level.
    fn climb(&mut self, nodes: &dyn Nodes, handle: u32, key: &Id) -> Result<(), Error> {
        let mut walk = Climb::placed(*key);
        loop {
            let Container::List(list) = &self.held(handle).body else {
                return Err(Error::mismatch("a climb of no tree"));
            };
            match list.climb(&mut walk) {
                Err(Error::Unreached(container, miss)) => match miss {
                    Miss::Placement(_) | Miss::List(_) => {
                        self.page_in(nodes, handle, &miss, None)?;
                    }
                    miss => self.fill_order(nodes, container, &miss)?,
                },
                done => return done,
            }
        }
    }

    /// The run of placement keys a run's directory entry files: its first, read off its key past
    /// `0x03`, its length and the list holding it.
    fn filed(first: &[u8], data: Option<&[u8]>) -> Result<Filing, Error> {
        let first = Id::decode(first).ok_or_else(|| Error::mismatch("a run keyed by no id"))?;
        let data = data
            .and_then(|data| data.strip_prefix(&[RUN_ENTRY]))
            .ok_or_else(|| Error::mismatch("a run's entry of no run"))?;
        let mut reader = value::Reader::new(data);
        let len = reader.u32()?;
        let parent = reader.option(&mut |reader| super::codec::read_key_id(reader))?;
        reader.finish()?;
        Ok((first, len, parent))
    }

    /// Read every sibling list and run paged tree `handle` leaves in the directory: what renders
    /// the whole value reads every node.
    fn unpage(&mut self, nodes: &dyn Nodes, handle: u32) -> Result<(), Error> {
        let mut prefix = value::Writer::new();
        Self::entry(&self.path(handle), &mut prefix);
        let prefix = prefix.finish();
        let mut from = prefix.clone();
        from.push(SIBLING);
        let (mut at, _) = self.seek(nodes, &from)?;
        let mut siblings = Vec::new();
        while let Some((_, entry)) = Self::paging(nodes, &mut || self.directory.leaf(at))? {
            at += 1;
            let Some(rest) = entry.key().strip_prefix(&prefix[..]) else {
                break;
            };
            match rest.split_first() {
                Some((&SIBLING, parent)) => {
                    let parent = value::Reader::new(parent)
                        .option(&mut |reader| super::codec::read_key_id(reader))?;
                    siblings.push(parent);
                }
                Some((&RUN, first)) => {
                    let (first, len, parent) = Self::filed(first, entry.data())?;
                    if let Container::List(list) = &mut self.node(handle).body {
                        list.keyed(first, len, parent);
                    }
                }
                _ => break,
            }
        }
        for parent in siblings {
            let restored = match &self.held(handle).body {
                Container::List(list) => list.restored(parent),
                _ => true,
            };
            if !restored {
                self.page_in(nodes, handle, &Miss::List(parent), None)?;
            }
        }
        if let Container::List(list) = &mut self.node(handle).body {
            list.unpage();
        }
        Ok(())
    }

    /// Restore the container directory entry `entry` names, or keep its sibling list in
    /// `siblings` for [`Self::siblings`], once every container is made.
    fn entered_at(
        &mut self,
        nodes: &dyn Nodes,
        entry: &super::view::Leaf,
        siblings: &mut Vec<(Path, Option<Id>, Roots, Option<Inline>)>,
        path: &mut Path,
        lists: Option<&mut BTreeMap<u32, super::text::Lists>>,
    ) -> Result<(), Error> {
        let data = entry
            .data()
            .ok_or_else(|| Error::mismatch("a directory entry with no tops"))?;
        let mut key = value::Reader::new(entry.key());
        match data.split_first() {
            Some((&CONTAINER, rest)) => {
                let slot = self.located(&mut key)?;
                key.finish()?;
                self.restore(nodes, slot, rest, lists)
            }
            Some((&RUN_ENTRY, _)) => {
                Self::unkeyed(&mut key, path)?;
                if key.byte()? != RUN {
                    return Err(Error::mismatch("a run's entry keyed by no list"));
                }
                let (first, len, parent) = Self::filed(key.rest(), Some(data))?;
                let handle = self.handle(path)?;
                let Container::List(list) = &mut self.node(handle).body else {
                    return Err(Error::mismatch("a run's entry of no list"));
                };
                list.keyed(first, len, parent);
                Ok(())
            }
            Some((&SIBLING_ENTRY, rest)) => {
                Self::unkeyed(&mut key, path)?;
                if key.byte()? != SIBLING {
                    return Err(Error::mismatch("a sibling entry keyed by no list"));
                }
                let parent = key.option(&mut |key| super::codec::read_key_id(key))?;
                key.finish()?;
                let mut tops = value::Reader::new(rest);
                let roots = Roots::read(&mut tops)?;
                let inline = Inline::read(&mut tops)?;
                tops.finish()?;
                siblings.push((path.clone(), parent, roots, inline));
                Ok(())
            }
            _ => Err(Error::mismatch("a directory entry of no kind")),
        }
    }

    /// Each sibling list `siblings` names restored into its list, its order read in part with
    /// the overrides and marks `lists` holds for it.
    fn siblings(
        &mut self,
        nodes: &dyn Nodes,
        siblings: Vec<(Path, Option<Id>, Roots, Option<Inline>)>,
        mut lists: Option<&mut BTreeMap<u32, super::text::Lists>>,
    ) -> Result<(), Error> {
        for (path, parent, roots, inline) in siblings {
            let handle = self.handle(&path)?;
            let next = &mut self.next;
            let Container::List(list) = &mut self.nodes[handle as usize].body else {
                return Err(Error::mismatch("a sibling entry of no list"));
            };
            let held = lists.as_deref_mut().map(|lists| {
                roots
                    .order
                    .as_ref()
                    .and_then(|top| lists.remove(&top.key.position.container))
                    .unwrap_or_default()
            });
            list.restore(parent, nodes, (&roots, inline), next, held)?;
            for container in list.lazy() {
                self.lazy.insert(container, handle);
            }
        }
        Ok(())
    }

    /// `read` on the directory, each row it steps into read from `nodes` and the read run again:
    /// a directory read in part reads its pages where a lookup steps.
    fn paging<T>(
        nodes: &dyn Nodes,
        read: &mut dyn FnMut() -> Result<T, Error>,
    ) -> Result<T, Error> {
        loop {
            match read() {
                Err(Error::Unreached(_, Miss::Page(row))) => row.read(nodes)?,
                done => return done,
            }
        }
    }

    /// Where directory key `key` stands, and whether the directory holds it: one descent, a page
    /// a level (`View::search`).
    fn seek(&self, nodes: &dyn Nodes, key: &[u8]) -> Result<(u64, bool), Error> {
        let at = Self::paging(nodes, &mut || {
            self.directory.search(&mut |held| Ok(held < key))
        })?;
        let held = Self::paging(nodes, &mut || self.directory.leaf(at))?
            .is_some_and(|(_, leaf)| leaf.key() == key);
        Ok((at, held))
    }

    /// File every sequence container an open finds holding history, and each writer whose
    /// overrides or own-authored-delete marks it holds.
    fn index(&mut self) {
        for handle in 0..u32::try_from(self.nodes.len()).unwrap_or(u32::MAX) {
            let mut writers = BTreeSet::new();
            match &self.held(handle).body {
                Container::Text(text) => {
                    writers.extend(text.overrides.iter().map(|held| held.writer));
                    writers.extend(text.marks.iter().map(|mark| mark.writer));
                    writers.extend(text.order.own.iter().map(|own| own.writer));
                }
                Container::List(list) => writers.extend(list.holders()),
                _ => continue,
            }
            if !self.settled(handle) {
                self.history.insert(handle, ());
            }
            for writer in writers {
                self.holding.insert((writer, handle), ());
            }
        }
    }

    /// A container a directory entry names: `kind ‖ tops`, and for a text, map or set the pages
    /// the entry holds, at `path`, under the container its path's prefix names, which the
    /// directory's order (shorter paths first) made already.
    fn restore(
        &mut self,
        nodes: &dyn Nodes,
        (parent, at): (Option<(u32, Link)>, u32),
        data: &[u8],
        lists: Option<&mut BTreeMap<u32, super::text::Lists>>,
    ) -> Result<(), Error> {
        let shapes = Arc::clone(&self.shapes);
        let shape = shapes.get(at);
        let kind = &shape.kind;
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
        let mut leaves = false;
        let body = match kind {
            Kind::Text | Kind::Rich => {
                let roots = Self::paged(&mut reader, &mut inline)?;
                let nodes = Self::source(nodes, inline.as_ref());
                let container = roots
                    .order
                    .as_ref()
                    .map(|top| top.key.position.container)
                    .or_else(|| roots.view.as_ref().and_then(super::view::Item::container))
                    .unwrap_or_else(&mut fresh);
                let text = Self::text(
                    nodes,
                    &roots,
                    (container, inline.is_none(), matches!(kind, Kind::Rich)),
                    lists,
                )?;
                if !text.complete() {
                    self.lazy.insert(
                        container,
                        u32::try_from(self.nodes.len()).unwrap_or(u32::MAX),
                    );
                }
                Container::Text(Box::new(text))
            }
            Kind::List(item) => Container::List(Box::new(List::new(
                fresh(),
                false,
                matches!(**item, Kind::Value),
            ))),
            Kind::Tree(_) => Container::List(Box::new(List::new(fresh(), true, false))),
            Kind::Map(_) => Container::Map(Box::new(Map::open(
                Self::viewed(nodes, &mut reader, &mut leaves)?,
                Arc::clone(&shape.nested),
            )?)),
            Kind::Set => Container::Set(Box::new(Set::open(Self::viewed(
                nodes,
                &mut reader,
                &mut leaves,
            )?))),
            Kind::Count => {
                let count = reader.f64()?;
                let claim = if reader.rest().is_empty() {
                    0
                } else {
                    reader.u64()?
                };
                Container::Count(count, claim)
            }
            Kind::Cell => {
                let cell = reader.option(&mut |reader| value::Value::read(reader))?;
                let claim = if reader.rest().is_empty() {
                    0
                } else {
                    reader.u64()?
                };
                Container::Cell(cell, claim)
            }
            Kind::Value => return Err(Error::mismatch("a directory entry for a plain value")),
        };
        let handle = u32::try_from(self.nodes.len()).unwrap_or(u32::MAX);
        self.link(handle, parent.as_ref());
        self.nodes.push(Node {
            shape: at,
            body,
            parent,
            keys: vec![NONE; shape.children.len()].into_boxed_slice(),
            dirty: true,
            unsaved: false,
            root: [0; 32],
            shown: OnceLock::new(),
            inline: inline.is_some() || leaves,
        });
        Ok(())
    }

    /// The schema position of the container filling `parent`'s slot.
    fn position(&self, parent: Option<&(u32, Link)>) -> Result<u32, Error> {
        match parent {
            None => Some(0),
            Some((above, Link::Key(index))) => self
                .shapes
                .get(self.held(*above).shape)
                .children
                .get(*index as usize)
                .copied(),
            Some((above, Link::Item(_))) => self.shapes.get(self.held(*above).shape).item,
        }
        .filter(|at| *at != NONE)
        .ok_or_else(|| Error::mismatch("a directory entry the schema does not hold"))
    }

    /// A text's, map's or set's tops and the pages its entry holds.
    fn text(
        nodes: &dyn Nodes,
        roots: &Roots,
        (container, paged, rich): (u32, bool, bool),
        lists: Option<&mut BTreeMap<u32, super::text::Lists>>,
    ) -> Result<Text, Error> {
        if let (Some(lists), true) = (lists, paged) {
            let held = lists.remove(&container).unwrap_or_default();
            return Text::paged(container, nodes, roots, held, rich);
        }
        let mut text = Text::open(
            container,
            nodes,
            roots,
            (Held::default(), Held::default()),
            rich,
        )?;
        let (overrides, marks) = super::lane::Lane::indexed(&text.order)?;
        text.overrides = overrides;
        text.marks = marks;
        Ok(text)
    }

    fn paged(reader: &mut value::Reader<'_>, inline: &mut Option<Inline>) -> Result<Roots, Error> {
        let roots = Roots::read(reader)?;
        *inline = Inline::read(reader)?;
        reader.finish()?;
        Ok(roots)
    }

    /// A map's or set's view from its entry: the leaves the entry holds, which take a page
    /// container only once they are written as rows (`leaves` set), or the tops of its rows.
    fn viewed(
        nodes: &dyn Nodes,
        reader: &mut value::Reader<'_>,
        leaves: &mut bool,
    ) -> Result<View, Error> {
        if reader.byte()? == LEAVES {
            let view = View::read_leaves(u32::MAX, Tree::View, reader)?;
            reader.finish()?;
            *leaves = true;
            return Ok(view);
        }
        let roots = Roots::read(reader)?;
        reader.finish()?;
        let container = roots
            .view
            .as_ref()
            .and_then(super::view::Item::container)
            .ok_or_else(|| Error::mismatch("a map's or set's rows with no top"))?;
        View::open(container, nodes, roots.view.as_ref())
    }

    /// Where a container's pages are read: its entry's, or the store's.
    fn source<'a>(nodes: &'a dyn Nodes, inline: Option<&'a Inline>) -> &'a dyn Nodes {
        match inline {
            Some(inline) => inline,
            None => nodes,
        }
    }

    /// The value the field renders: a whole-value read. A list item an open left in the
    /// directory renders from its entries there, never restored.
    pub fn value(&self) -> Result<Value, Error> {
        self.render(0, 0, 0)
    }

    /// What the container at directory key `key`, of schema position `at`, renders read off its
    /// entry and those under it, as `render` renders it restored: none for an entry the directory
    /// does not hold, or a cell never assigned. Only a container standing in its entries (a map's
    /// or set's leaves, a count, a cell) waits there, so no other kind is met.
    fn entered(
        &self,
        key: &mut Vec<u8>,
        at: u32,
        depth: usize,
        room: usize,
    ) -> Result<Option<Value>, Error> {
        let (index, held) = super::keyed::find(&self.directory, key, super::keyed::whole)?;
        let entry = match self.directory.leaf(index)? {
            Some((_, entry)) if held => entry,
            _ => return Ok(None),
        };
        let shape = self.shapes.get(at);
        let Some((&CONTAINER, [tag, rest @ ..])) = entry.data().and_then(<[u8]>::split_first)
        else {
            return Err(Error::mismatch("a waiting item's entry of no container"));
        };
        if *tag != shape.kind.tag() {
            return Err(Error::mismatch("a directory entry of another kind"));
        }
        let mut reader = value::Reader::new(rest);
        let mut leaves = |each: &mut Entered<'_>| {
            if reader.byte()? != LEAVES {
                return Err(Error::mismatch("a waiting item's container in rows"));
            }
            View::entered(&mut reader, each)
        };
        Ok(Some(match &shape.kind {
            Kind::Map(_) => {
                Self::fits(depth, 1)?;
                let mut plain = Object::new();
                leaves(&mut |key, data| Map::plain_of(&shape.nested, (key, data), &mut plain))?;
                for (_, value) in &plain {
                    Self::fits(depth + 1, value.nesting())?;
                }
                let mut out = Object::with_capacity(plain.len() + shape.nested.len() + room);
                for (key, value) in plain.entries() {
                    out.insert(Arc::clone(key), value.clone());
                }
                let base = key.len();
                for ((name, _), child) in shape.nested.iter().zip(&*shape.children) {
                    // A key step as `entry` spells it.
                    key.push(0);
                    value::Writer::varint(key, u64::try_from(name.len()).unwrap_or(u64::MAX));
                    key.extend_from_slice(name.as_bytes());
                    let value = self.entered(key, *child, depth + 1, 0)?;
                    key.truncate(base);
                    if let Some(value) = value {
                        out.insert(Arc::clone(name), value);
                    }
                }
                Value::Object(out)
            }
            Kind::Set => {
                let mut members = Vec::new();
                leaves(&mut |_, data| {
                    members.extend(Set::member(data)?);
                    Ok(())
                })?;
                let members = Value::Array(members);
                Self::fits(depth, members.nesting())?;
                members
            }
            Kind::Count => Value::Float64(reader.f64()?),
            Kind::Cell => match reader.option(&mut |reader| Value::read(reader))? {
                Some(value) => {
                    Self::fits(depth, value.nesting())?;
                    value
                }
                None => return Ok(None),
            },
            _ => {
                return Err(Error::mismatch(
                    "a waiting item's container that holds pages",
                ))
            }
        }))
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

    /// The value container `handle` renders, nested `depth` levels down; a map's with `room` for
    /// the fields its list adds (an item's `_id`, a node's `children`).
    fn render(&self, handle: u32, depth: usize, room: usize) -> Result<Value, Error> {
        let node = self.held(handle);
        let plain = |value: Value| -> Result<Value, Error> {
            Self::fits(depth, value.nesting())?;
            Ok(value)
        };
        Ok(match &node.body {
            Container::Text(text) => plain(text.value()?)?,
            Container::List(list) if list.plain => {
                let mut out = Vec::with_capacity(list.count(None));
                let mut decoded = Ok(());
                list.values(
                    None,
                    &mut |data| match data.map(Value::decode).transpose() {
                        Ok(value) => out.push(value.unwrap_or(Value::Null)),
                        Err(error) => decoded = Err(error),
                    },
                );
                decoded.map_err(Error::from)?;
                plain(Value::Array(out))?
            }
            Container::List(list) if list.tree => {
                Self::fits(depth, 1)?;
                let mut seen = std::collections::HashSet::with_capacity(
                    list.siblings()
                        .map(|sibling| usize::try_from(sibling.view.leaves()).unwrap_or_default())
                        .sum(),
                );
                Value::Array(self.forest(handle, list, None, &mut seen, depth + 1)?)
            }
            Container::List(list) => {
                Self::fits(depth, 1)?;
                let items = list.items(None);
                let mut out = Vec::with_capacity(items.len());
                let mut prefix = None;
                for item in &items {
                    out.push(self.rendered(handle, item, (depth + 1, 1), &mut prefix)?);
                }
                Value::Array(out)
            }
            Container::Map(map) => {
                Self::fits(depth, 1)?;
                for (_, value) in &map.plain {
                    Self::fits(depth + 1, value.nesting())?;
                }
                let mut out = Object::with_capacity(map.plain.len() + node.keys.len() + room);
                for (key, value) in map.plain.entries() {
                    out.insert(Arc::clone(key), value.clone());
                }
                for ((key, _), child) in map.nested.iter().zip(&*node.keys) {
                    if *child == NONE || matches!(self.held(*child).body, Container::Cell(None, _))
                    {
                        continue;
                    }
                    out.insert(Arc::clone(key), self.render(*child, depth + 1, 0)?);
                }
                Value::Object(out)
            }
            Container::Set(set) => plain(Value::Array(set.members()?))?,
            Container::Count(count, _) => Value::Float64(*count),
            Container::Cell(value, _) => plain(value.clone().unwrap_or(Value::Null))?,
        })
    }

    /// A list item or tree node as it renders at `depth`: its map and its `_id`, with `room`
    /// for the fields its list adds besides. An item waiting in the directory renders from its
    /// entries, keyed under `prefix`, its list's directory key, spelled once a list's render
    /// meets one.
    fn rendered(
        &self,
        handle: u32,
        item: &Id,
        (depth, room): (usize, usize),
        prefix: &mut Option<Vec<u8>>,
    ) -> Result<Value, Error> {
        let mut value = match self.item(handle, item) {
            Ok(Some(child)) => self.render(child, depth, room)?,
            Ok(None) => return Err(Error::mismatch("an item with no container")),
            Err(Error::Unreached(_, Miss::Entry(_))) => {
                let key = prefix.get_or_insert_with(|| {
                    let mut key = value::Writer::new();
                    Self::entry(&self.path(handle), &mut key);
                    key.finish()
                });
                let base = key.len();
                key.push(1);
                key.extend_from_slice(&item.bytes());
                let at = self
                    .shapes
                    .get(self.held(handle).shape)
                    .item
                    .ok_or_else(|| Error::mismatch("a list whose items have no shape"))?;
                let value = self.entered(key, at, depth, room);
                key.truncate(base);
                value?.ok_or_else(|| Error::mismatch("a waiting item with no entry"))?
            }
            Err(error) => return Err(error),
        };
        if let Value::Object(fields) = &mut value {
            fields.insert(Arc::clone(&self.shapes.id), Value::String(item.text()));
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
        let items = list.items(parent);
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            if !seen.insert(item) {
                continue;
            }
            let mut node = self.rendered(handle, &item, (depth, 2), &mut None)?;
            Self::fits(depth + 1, 1)?;
            let children = self.forest(handle, list, Some(item), seen, depth + 2)?;
            if let Value::Object(fields) = &mut node {
                fields.insert(Arc::clone(&self.shapes.children), Value::Array(children));
            }
            out.push(node);
        }
        Ok(out)
    }

    /// The list or tree at `path`.
    #[cfg(feature = "bench")]
    pub fn list(&self, path: &[Step]) -> Result<&List, Error> {
        match &self.held(self.handle(path)?).body {
            Container::List(list) => Ok(list),
            _ => Err(Error::mismatch("a container that is no list")),
        }
    }
}

impl Field {
    /// What container `handle` renders, kept once read: none for one that holds a list.
    fn shown(&self, handle: u32) -> Option<&Value> {
        let node = self.held(handle);
        if self.shapes.get(node.shape).lists {
            return None;
        }
        if let Some(shown) = node.shown.get() {
            return Some(shown);
        }
        let rendered = self.render(handle, 0, 0).ok()?;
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
        &self.shapes.get(0).kind
    }

    fn whole(&self) -> bool {
        self.unread.is_none()
    }

    fn text(&self, path: &[Step]) -> Option<&dyn crate::diff::Prose> {
        match self.handle(path).map(|handle| &self.held(handle).body) {
            Ok(Container::Text(text)) => Some(&**text),
            _ => None,
        }
    }

    fn count(&self, path: &[Step]) -> f64 {
        match self.handle(path).map(|handle| &self.held(handle).body) {
            Ok(Container::Count(count, _)) => *count,
            _ => 0.0,
        }
    }

    fn cell(&self, path: &[Step]) -> Option<&Value> {
        match self.handle(path).map(|handle| &self.held(handle).body) {
            Ok(Container::Cell(cell, _)) => cell.as_ref(),
            _ => None,
        }
    }

    fn set(&self, path: &[Step]) -> Result<Vec<super::view::Leaf>, Error> {
        match self.handle(path).map(|handle| &self.held(handle).body) {
            Ok(Container::Set(set)) => set.live(),
            _ => Ok(Vec::new()),
        }
    }

    fn map(&self, path: &[Step]) -> Cow<'_, Object> {
        match self.handle(path).map(|handle| &self.held(handle).body) {
            Ok(Container::Map(map)) => Cow::Borrowed(&map.plain),
            _ => Cow::Owned(Object::new()),
        }
    }

    fn list(&self, path: &[Step], parent: Option<&Id>, each: &mut dyn FnMut(Id)) {
        if let Ok(Container::List(list)) = self.handle(path).map(|handle| &self.held(handle).body) {
            list.each(parent.copied(), each);
        }
    }

    fn values(&self, path: &[Step], each: &mut dyn FnMut(Value)) {
        if let Ok(Container::List(list)) = self.handle(path).map(|handle| &self.held(handle).body) {
            list.values(None, &mut |data| {
                each(
                    data.and_then(|data| Value::decode(data).ok())
                        .unwrap_or(Value::Null),
                );
            });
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
            .and_then(|list| self.item(list, item).ok().flatten())
            .and_then(|handle| self.shown(handle))
            .is_some_and(|shown| same_item(shown, written))
    }
}

impl Field {
    /// Its directory's height, its leaves one.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn height(&self) -> u8 {
        self.directory.height()
    }

    /// The heap the field holds beside its own size, counted from the containers it holds and the
    /// tables that find them: each container with its keys, its body and what the body owns.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        let nodes: usize = self
            .nodes
            .all()
            .map(|node| {
                node.keys.len() * size_of::<u32>()
                    + match &node.body {
                        Container::Text(text) => size_of::<Text>() + text.heap(),
                        Container::List(list) => size_of::<List>() + list.heap(),
                        Container::Map(map) => size_of::<Map>() + map.heap(),
                        Container::Set(set) => size_of::<Set>() + set.heap(),
                        Container::Cell(value, _) => value.as_ref().map_or(0, Value::size),
                        Container::Count(..) => 0,
                    }
            })
            .sum();
        nodes
            + self.nodes.heap()
            + self.items.heap()
            + self.history.heap()
            + self.holding.heap()
            + self.changed.heap()
            + self.lazy.heap()
            + self.directory.heap(ARC + ID)
            + ARC
            + size_of::<Shapes>()
    }
}
