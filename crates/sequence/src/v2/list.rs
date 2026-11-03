//! Lists, trees and their moves (docs/spec/fields/conflicts.yaml, Placements): each sibling list (a
//! list's one, a tree's one per parent node) is an order tree of placements and a view tree of the
//! items they render, `0x03 ‖ item(id) ‖ slot` for a list and `0x04 ‖ item(id) ‖ slot ‖
//! tree(children)` for a tree node. A placement is keyed by its item's id (a first placement) or by
//! the id its move minted, a moved item's placements chained in placement order (`next`) from its
//! first, which names its newest (`latest`). A retraction tags its placements lazily
//! (`retractTag`); a tree node's flag is its newest placement's, and a descendant is retracted only
//! when a law reads it.
//!
//! The sequencer's laws run once a record's edits have placed: a moved item keeps its newest
//! placement alone, and at the head alone an item placed again after it was retracted is taken
//! out, an item a retraction named that a concurrent move placed elsewhere is taken out there, and
//! a tree move that closes a cycle is put back where it stood (the cycle law). A `B`'s fold is a
//! view, placed at seqs past `FOLD`, which keeps what those head laws repair: their reads walk a
//! subtree, which no entry applied to a fold in place could repeat (docs/spec/fields/conflicts.yaml,
//! Fix).

use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};
#[cfg(feature = "bench")]
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use value::{Domain, Reader, Refusal, Value, Writer as Bytes};

use crate::digest::{Digest, Grammar};
use crate::error::{Error, Miss};
use crate::id::{Id, Writer, ID};
use crate::op::Change;
#[cfg(feature = "bench")]
use crate::shared::ARC;
use crate::shared::{Map as _, Slab as _, Slots, Sorted};

use super::aliases::Aliases;
use super::codec::{self, Writers};
use super::frame::Override;
use super::held::Held;
use super::inline::Inline;
use super::integrate::FOLD;
use super::lane::Lane;
use super::mint::Mint;
use super::ops::OpForm;
use super::order::{Order, Spot};
use super::resolve::{Interval, Range, Resolve};
use super::run::Run;
use super::store::Tree;
use super::tag::Tag;
use super::text::{Lists, Mark, Placed, Placing, Roots};
use super::view::{Data, Hashes, Leaf, View};

/// A list or tree edit as a record carries it.
#[derive(Clone, Debug, PartialEq)]
pub enum ListEdit {
    /// `0x04 opt(parent) opt(leftKey) count value*`: items minted in order.
    Place {
        parent: Option<Id>,
        left: Option<Id>,
        values: Vec<Value>,
    },
    /// `0x05 range`: the placements rendering between its ends.
    Retract(Range),
    /// `0x07 item leaves opt(parent) opt(leftKey) opt(value)`: its new placement's key is
    /// minted, never written; a plain item carries its value.
    Move {
        item: Id,
        leaves: Id,
        parent: Option<Id>,
        left: Option<Id>,
        value: Option<Value>,
    },
}

/// What a placement places: a fresh item and its value (a plain value, or a map item's plain
/// fields), or an existing item, which a move or the cycle law places again, and a plain one's
/// value.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Value(Value),
    Item(Id, Option<Value>),
}

/// A list or tree op as a canonical entry carries it.
#[derive(Clone, Debug, PartialEq)]
pub enum ListOp {
    /// `0x04 opt(parent) opt(left) count (key (0x00 value | 0x01 item opt(value)))*`: right after
    /// `left`, each placement keyed by its own key.
    Place {
        parent: Option<Id>,
        left: Option<Id>,
        items: Vec<(Id, Content)>,
    },
    /// `0x05 interval`: one head interval of a retraction.
    Retract(Interval),
    /// `0x06 target flags`: a placement taken out.
    Unplace {
        target: Id,
        retract: bool,
        fixup: bool,
    },
}

impl ListEdit {
    pub const PLACE: u8 = 0x04;
    pub const RETRACT: u8 = 0x05;
    pub const UNPLACE: u8 = 0x06;
    pub const MOVE: u8 = 0x07;

    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        match self {
            Self::Place {
                parent,
                left,
                values,
            } => {
                out.byte(Self::PLACE);
                ids.opt_id(out, parent.as_ref());
                ids.opt_id(out, left.as_ref());
                out.count(values.len());
                for value in values {
                    value.write(out);
                }
            }
            Self::Retract(range) => {
                out.byte(Self::RETRACT);
                range.write(out, ids);
            }
            Self::Move {
                item,
                leaves,
                parent,
                left,
                value,
            } => {
                out.byte(Self::MOVE);
                ids.id(out, item);
                ids.id(out, leaves);
                ids.opt_id(out, parent.as_ref());
                ids.opt_id(out, left.as_ref());
                codec::opt_value(out, value.as_ref());
            }
        }
    }

    pub fn read(tag: u8, reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        match tag {
            Self::PLACE => {
                let parent = ids.read_opt_id(reader)?;
                let left = ids.read_opt_id(reader)?;
                let count = reader.count()?;
                let mut values = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    values.push(Value::read(reader)?);
                }
                Ok(Self::Place {
                    parent,
                    left,
                    values,
                })
            }
            Self::RETRACT => Ok(Self::Retract(Range::read(reader, ids)?)),
            _ => Ok(Self::Move {
                item: ids.read_id(reader)?,
                leaves: ids.read_id(reader)?,
                parent: ids.read_opt_id(reader)?,
                left: ids.read_opt_id(reader)?,
                value: codec::read_opt_value(reader)?,
            }),
        }
    }

    /// The ids it mints: a placed item each, and a move's new placement.
    #[must_use]
    pub fn minted(&self) -> u64 {
        match self {
            Self::Place { values, .. } => values.len() as u64,
            Self::Move { .. } => 1,
            Self::Retract(_) => 0,
        }
    }
}

impl ListOp {
    pub fn write(&self, out: &mut Bytes, ids: &mut Writers) {
        match self {
            Self::Place {
                parent,
                left,
                items,
            } => {
                out.byte(ListEdit::PLACE);
                ids.opt_id(out, parent.as_ref());
                ids.opt_id(out, left.as_ref());
                out.count(items.len());
                for (key, content) in items {
                    ids.id(out, key);
                    match content {
                        Content::Value(value) => {
                            out.byte(0);
                            value.write(out);
                        }
                        Content::Item(item, value) => {
                            out.byte(1);
                            ids.id(out, item);
                            codec::opt_value(out, value.as_ref());
                        }
                    }
                }
            }
            Self::Retract(interval) => {
                out.byte(ListEdit::RETRACT);
                interval.write(out, ids);
            }
            Self::Unplace {
                target,
                retract,
                fixup,
            } => {
                out.byte(ListEdit::UNPLACE);
                ids.id(out, target);
                out.byte(u8::from(*retract) | (u8::from(*fixup) << 1));
            }
        }
    }

    pub fn read(tag: u8, reader: &mut Reader<'_>, ids: &mut Writers) -> Result<Self, Refusal> {
        match tag {
            ListEdit::PLACE => {
                let parent = ids.read_opt_id(reader)?;
                let left = ids.read_opt_id(reader)?;
                let count = reader.count()?;
                let mut items = Vec::with_capacity(count.min(256));
                for _ in 0..count {
                    let key = ids.read_id(reader)?;
                    let content = match reader.tag(2)? {
                        0 => Content::Value(Value::read(reader)?),
                        _ => Content::Item(ids.read_id(reader)?, codec::read_opt_value(reader)?),
                    };
                    items.push((key, content));
                }
                Ok(Self::Place {
                    parent,
                    left,
                    items,
                })
            }
            ListEdit::RETRACT => Ok(Self::Retract(Interval::read(reader, ids)?)),
            _ => {
                let target = ids.read_id(reader)?;
                let at = reader.at();
                let flags = reader.byte()?;
                if flags > 3 {
                    return Err(reader.refusal_at(at, "unplace flags"));
                }
                Ok(Self::Unplace {
                    target,
                    retract: flags & 1 == 1,
                    fixup: flags & 2 == 2,
                })
            }
        }
    }
}

/// A sibling list a persist wrote: its parent, its tops and the pages its entry holds.
pub type Persisted = (Option<Id>, Roots, Option<Inline>);

/// One sibling list: its placements' order tree with its writers' overrides and own-authored-delete
/// marks, and the view tree of the items they render.
#[derive(Clone, Debug)]
pub struct Sibling {
    /// The node it is the children of; none for a list, or a tree's root list.
    pub parent: Option<Id>,
    pub order: Order,
    pub view: View,
    pub overrides: Held<Override>,
    pub marks: Held<Mark>,
    /// Whether its directory entry holds its pages (`Inline`).
    pub inline: bool,
    /// The pages its entry held when restored, its order read from them where a walk steps
    /// (`Order::lazy`) until a persist reads the rest.
    pages: Option<Arc<Inline>>,
    /// Whether its view was opened at its top from rows (`View::lazy`) and not since read whole:
    /// a walk reads the pages it steps into.
    partial: bool,
}

impl super::inline::Trees for Sibling {
    fn content(&mut self, limit: u64) -> Result<u64, Error> {
        // A view read in part stands in rows, as it was opened from, as an order read in part does.
        if self.partial {
            return Ok(u64::MAX);
        }
        let total = self.order.content(limit);
        if total > limit {
            return Ok(total);
        }
        Ok(total + self.view.content(limit - total)?)
    }

    fn forget(&mut self, mut into: Option<&mut dyn super::store::Nodes>) -> Result<(), Error> {
        self.order.forget(
            into.as_mut()
                .map(|into| &mut **into as &mut dyn super::store::Nodes),
        )?;
        self.view.forget(into)
    }
}

impl Sibling {
    /// A list whose pages take their container when first written (`u32::MAX` until then).
    fn new(container: u32, parent: Option<Id>) -> Self {
        Self {
            parent,
            order: Order::new(container),
            view: View::new(container),
            overrides: Held::default(),
            marks: Held::default(),
            inline: false,
            pages: None,
            partial: false,
        }
    }

    fn lane(&mut self) -> Lane<'_> {
        Lane {
            order: &mut self.order,
            overrides: &mut self.overrides,
            marks: &mut self.marks,
        }
    }
}

/// A run of placement keys as a tree's directory files it: its first, its length and the list
/// holding it.
pub type Filing = (Id, u32, Option<Id>);

/// Where a moved item stood at the head before its move: its list and the item before it there.
pub type Left = Option<(Option<Id>, Option<Id>)>;

/// Fresh items a placement made, with their values: none for a plain list, whose items make no
/// container and whose values its leaves hold.
pub type Fresh = Vec<(Id, Value)>;

/// What a record's edits leave for the laws: the items it placed (fresh and moved), those a
/// retraction named that render elsewhere, the items it moved with where each stood, the
/// placements a move found live beside the one it left, and the items it moved that were
/// retracted already.
#[derive(Clone, Debug, Default)]
pub struct Settle {
    placed: Vec<Id>,
    retracted: Vec<Id>,
    moved: Vec<(Id, Left)>,
    older: Vec<(Id, Id)>,
    /// Moved items that were retracted before the move placed them again.
    prior: Vec<Id>,
}

/// One placement as the laws read it: its list, its visible rank there, its key and its tag.
#[derive(Clone, Copy, Debug)]
struct Live {
    parent: Option<Id>,
    rank: u64,
    key: Id,
    tag: Tag,
}

/// A list or a tree. Every table it keeps is one a clone shares (`Slots`, `Sorted`), so a
/// version or a `B` costs a count, not the list.
#[derive(Clone, Debug)]
pub struct List {
    pub container: u32,
    pub tree: bool,
    /// Items are plain values, each its own identity, rather than maps.
    pub plain: bool,
    /// Sibling lists, and each one's slot by parent node: a list's one is `None`, a tree's root
    /// list too.
    lists: Slots<Sibling>,
    siblings: Sorted<Option<Id>, u32>,
    /// The sibling lists, by slot, that may hold a tombstone, a dropped run, an override or a
    /// mark: joined when one is taken out or placed on a writer's own branch, left once
    /// collection finds one holding none, so the sweeps visit what history holds, never every
    /// list.
    history: Sorted<u32, ()>,
    /// Each writer's sibling lists, by slot, holding its overrides or own-authored-delete marks:
    /// left once its expiry finds one holding none.
    holding: Sorted<(Writer, u32), ()>,
    /// A tree's runs of placement keys, none for a list, which files none.
    runs: Option<Arc<Runs>>,
    /// Items whose leaf must be rebuilt before a root is read.
    stale: Sorted<Id, ()>,
    /// Sibling lists changed since they were last written.
    unsaved: Sorted<Option<Id>, ()>,
    /// The field's reclaims, which every sibling list's order reads its authors through.
    aliases: Aliases,
}

/// A tree's runs of placement keys and how it reads them.
#[derive(Clone, Debug, Default)]
struct Runs {
    /// Each run read or filed, by its first: its length and the list holding it. The runs are
    /// filed in the field's directory, read where a lookup steps while the tree is `paged`.
    keys: Sorted<Id, (u32, Option<Id>)>,
    /// The runs filed since the tree was last written, and the firsts of those a purge retired,
    /// which a persist files in its directory and deletes there.
    unfiled: Sorted<Id, (u32, Option<Id>)>,
    retired: Sorted<Id, ()>,
    /// Opened at its tops (`Field::lazy`): a sibling list or a run of keys not held here is read
    /// from the directory, where `absent` and `unheld` name those it found it holds none of.
    paged: bool,
    absent: Sorted<Option<Id>, ()>,
    unheld: Sorted<Id, ()>,
}

impl Runs {
    #[cfg(feature = "bench")]
    fn heap(&self) -> usize {
        size_of::<Self>()
            + self.keys.heap()
            + self.unfiled.heap()
            + self.retired.heap()
            + self.absent.heap()
            + self.unheld.heap()
    }
}

/// The parent lookups the walks from a tree's nodes to its roots took (`List::stale`,
/// `List::climb`), which the bench reads.
#[cfg(feature = "bench")]
pub static CLIMBED: AtomicU64 = AtomicU64::new(0);

/// The nodes a walk to a tree's roots reached: those it started from, then each one's parent,
/// once; `at` the first whose parent it has not looked up, and `key` a placement whose node it
/// starts from once looked up.
#[derive(Debug, Default)]
pub struct Climb {
    pub nodes: Vec<Id>,
    seen: HashSet<Id>,
    at: usize,
    key: Option<Id>,
}

impl Climb {
    /// A walk from the node placement `key` places, none for a placement the list does not hold.
    #[must_use]
    pub fn placed(key: Id) -> Self {
        Self {
            key: Some(key),
            ..Self::default()
        }
    }

    fn reached(&mut self, node: Id) {
        if self.seen.insert(node) {
            self.nodes.push(node);
        }
    }
}

/// An item's leaf before its slot is known, holding a plain item's value encoded: rebuilt, as
/// every stale leaf, when a root is read.
fn pending(item: &Id, value: Option<&Value>) -> Result<Leaf, value::Refusal> {
    Leaf::new(&item.bytes()[..], &[], 1, value.map(Data::value))
}

impl List {
    /// The heap the list holds beside its own size: its sibling lists with their orders, views
    /// and held entries, the tables that find them and the items in them, and a plain list's
    /// values. An item's leaf names it and holds its slot's bytes, and a plain value's too: the
    /// one place a plain list holds its values.
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn heap(&self) -> usize {
        let leaf = ARC + ID + 1 + ID + 32;
        let siblings: usize = self
            .siblings()
            .map(|sibling| {
                sibling.order.heap()
                    + sibling.view.heap(leaf)
                    + sibling.overrides.heap()
                    + sibling.marks.heap()
            })
            .sum();
        self.lists.heap()
            + siblings
            + self.siblings.heap()
            + self.history.heap()
            + self.holding.heap()
            + self.runs.as_deref().map_or(0, Runs::heap)
            + self.stale.heap()
            + self.unsaved.heap()
            + self.aliases.heap()
    }

    #[must_use]
    pub fn new(container: u32, tree: bool, plain: bool) -> Self {
        let mut list = Self {
            container,
            tree,
            plain,
            lists: Slots::default(),
            siblings: Sorted::default(),
            history: Sorted::default(),
            holding: Sorted::default(),
            runs: tree.then(Arc::default),
            stale: Sorted::default(),
            unsaved: Sorted::default(),
            aliases: Aliases::default(),
        };
        list.unsaved.insert(None, ());
        list.siblings.insert(None, 0);
        list.lists.push(Sibling::new(container, None));
        list
    }

    /// The list holding placement `key`: a list's one for a list, which files no keys, so its
    /// order alone answers whether it holds `key`.
    pub fn holder(&self, key: &Id) -> Result<Option<Id>, Error> {
        if !self.tree {
            return Ok(None);
        }
        Ok(self.run(key)?.2)
    }

    /// The run of placement keys holding `key`: its first, its length and its list.
    fn run(&self, key: &Id) -> Result<Filing, Error> {
        let Some(runs) = self.runs.as_deref() else {
            return Err(Error::mismatch("a placement the list does not hold"));
        };
        if let Some((first, (len, parent))) = runs.keys.below(key).filter(|(first, (len, _))| {
            first.writer == key.writer && key.clock < first.clock + u64::from(*len)
        }) {
            return Ok((first, len, parent));
        }
        if runs.paged && runs.unheld.below(key).is_none_or(|(held, ())| held != *key) {
            return Err(Error::unreached(self.container, Miss::Placement(*key)));
        }
        Err(Error::mismatch("a placement the list does not hold"))
    }

    /// A tree's runs, to change: its own once a clone shared them.
    fn runs(&mut self) -> Option<&mut Runs> {
        self.runs.as_mut().map(Arc::make_mut)
    }

    /// File a run of placement keys under the list holding it: a tree's, whose lists `holder`
    /// tells apart, filed in its field's directory by the next persist.
    fn index(&mut self, first: Id, len: u32, parent: Option<Id>) {
        if let Some(runs) = self.runs() {
            runs.keys.insert(first, (len, parent));
            runs.unfiled.insert(first, (len, parent));
            runs.retired.remove(&first, &first);
        }
    }

    /// Take placements `first..first + len`, which a purge took out of one sibling list, out of
    /// the runs filing them: each run they cover leaves, and what it holds past them is filed
    /// again.
    fn unindex(&mut self, first: &Id, len: u32) -> Result<(), Error> {
        if self.runs.is_none() {
            return Ok(());
        }
        let end = first.clock + u64::from(len);
        let mut at = *first;
        while at.clock < end {
            let (held, count, parent) = self.run(&at)?;
            let past = held.clock + u64::from(count);
            if let Some(runs) = self.runs() {
                runs.keys.remove(&held, &held);
                runs.unfiled.remove(&held, &held);
                runs.retired.insert(held, ());
            }
            if held.clock < first.clock {
                let before = u32::try_from(first.clock - held.clock).unwrap_or(u32::MAX);
                self.index(held, before, parent);
            }
            if past > end {
                let after = u32::try_from(past - end).unwrap_or(u32::MAX);
                self.index(
                    Id {
                        writer: first.writer,
                        clock: end,
                    },
                    after,
                    parent,
                );
            }
            at = Id {
                writer: first.writer,
                clock: past,
            };
        }
        Ok(())
    }

    /// The runs a persist files in the directory since the list was last written, and the
    /// firsts of those it deletes there.
    pub fn entries(&mut self) -> (Vec<Filing>, Vec<Id>) {
        if self
            .runs
            .as_deref()
            .is_none_or(|runs| runs.unfiled.len() + runs.retired.len() == 0)
        {
            return (Vec::new(), Vec::new());
        }
        let Some(runs) = self.runs() else {
            return (Vec::new(), Vec::new());
        };
        let unfiled = std::mem::take(&mut runs.unfiled)
            .all()
            .map(|(first, (len, parent))| (*first, *len, *parent))
            .collect();
        let retired = std::mem::take(&mut runs.retired)
            .all()
            .map(|(first, ())| *first)
            .collect();
        (unfiled, retired)
    }

    /// The run of keys the directory files for a placement a lookup asked of a paged tree
    /// (`Miss::Placement`), held from now on (`Self::keyed`), or with none the placement known
    /// held by no list.
    pub fn found(&mut self, key: &Id, run: Option<Filing>) {
        if let Some((first, len, parent)) = run {
            self.keyed(first, len, parent);
        }
        if self.run(key).is_err() {
            if let Some(runs) = self.runs() {
                runs.unheld.insert(*key, ());
            }
        }
    }

    /// Whether the list was opened at its tops and reads its sibling lists and runs from the
    /// directory where a lookup steps.
    #[must_use]
    pub fn paged(&self) -> bool {
        self.runs.as_deref().is_some_and(|runs| runs.paged)
    }

    /// Read the sibling lists and runs from the directory where a lookup steps (`Field::lazy`).
    pub fn page(&mut self) {
        if let Some(runs) = self.runs() {
            runs.paged = true;
        }
    }

    /// Every sibling list and run was read from the directory: none is looked up there again.
    pub fn unpage(&mut self) {
        if self.paged() {
            if let Some(runs) = self.runs() {
                runs.paged = false;
            }
        }
    }

    /// The directory holds no sibling list under `parent` (`Miss::List`).
    pub fn missing(&mut self, parent: Option<Id>) {
        if let Some(runs) = self.runs() {
            runs.absent.insert(parent, ());
        }
    }

    /// Whether the list holds a sibling list under `parent`, restored.
    #[must_use]
    pub fn restored(&self, parent: Option<Id>) -> bool {
        self.slot(parent).is_some()
    }

    fn slot(&self, parent: Option<Id>) -> Option<usize> {
        self.siblings
            .below(&parent)
            .filter(|(held, _)| *held == parent)
            .map(|(_, slot)| slot as usize)
    }

    /// The slot of the sibling list under `parent`, none when the list holds none: of a paged
    /// tree, one not restored is read from the directory first.
    fn find(&self, parent: Option<Id>) -> Result<Option<usize>, Error> {
        let slot = self.slot(parent);
        if slot.is_none()
            && self.runs.as_deref().is_some_and(|runs| {
                runs.paged
                    && runs
                        .absent
                        .below(&parent)
                        .is_none_or(|(held, ())| held != parent)
            })
        {
            return Err(Error::unreached(self.container, Miss::List(parent)));
        }
        Ok(slot)
    }

    fn sibling(&mut self, parent: Option<Id>) -> Result<&mut Sibling, Error> {
        let slot = self.made(parent)?;
        Ok(&mut self.lists[slot])
    }

    /// The slot of the sibling list under `parent`, made when the list holds none, and marked
    /// changed.
    fn made(&mut self, parent: Option<Id>) -> Result<usize, Error> {
        let found = self.find(parent)?;
        self.unsaved.insert(parent, ());
        Ok(if let Some(slot) = found {
            slot
        } else {
            let container = if parent.is_none() {
                self.container
            } else {
                u32::MAX
            };
            let mut made = Sibling::new(container, parent);
            made.order.aliases = self.aliases.clone();
            let slot = self.lists.push(made);
            self.siblings
                .insert(parent, u32::try_from(slot).unwrap_or(u32::MAX));
            slot
        })
    }

    /// Whether sibling list `sibling` holds no tombstone, dropped run, override or mark.
    fn clear(sibling: &Sibling) -> bool {
        sibling.order.total() == sibling.order.visible()
            && sibling.overrides.is_empty()
            && sibling.marks.is_empty()
    }

    /// Whether sibling list `sibling` holds `writer`'s overrides or own-authored-delete marks.
    fn kept(sibling: &Sibling, writer: Writer) -> bool {
        sibling.overrides.of(writer).next().is_some()
            || sibling.marks.of(writer).next().is_some()
            || sibling.order.own.of(writer).next().is_some()
    }

    /// File sibling list `slot` in `history` while it holds anything a sweep reads, and in
    /// `holding` under `writer` while it holds that writer's overrides or marks.
    fn note(&mut self, slot: usize, writer: Option<Writer>) {
        let sibling = &self.lists[slot];
        let at = u32::try_from(slot).unwrap_or(u32::MAX);
        let held = writer.filter(|writer| Self::kept(sibling, *writer));
        if !Self::clear(sibling) {
            self.history.insert(at, ());
        }
        if let Some(writer) = held {
            self.holding.insert((writer, at), ());
        }
    }

    /// The slots `holding` files under `writer`, or with none every slot `history` holds.
    fn filed(&self, writer: Option<Writer>) -> Vec<u32> {
        match writer {
            Some(writer) => self
                .holding
                .range((writer, 0), (writer, u32::MAX))
                .map(|entry| entry.0 .1)
                .collect(),
            None => self.history.all().map(|entry| entry.0).collect(),
        }
    }

    fn held(&self, parent: Option<Id>) -> Result<&Sibling, Error> {
        self.find(parent)?
            .map(|slot| &self.lists[slot])
            .ok_or_else(|| Error::mismatch("a list the tree does not hold"))
    }

    /// The sibling list under `parent` (the root list for none).
    #[must_use]
    pub fn list(&self, parent: Option<Id>) -> Option<&Sibling> {
        self.slot(parent).map(|slot| &self.lists[slot])
    }

    /// The value of the plain item rendering at visible rank `rank` of list `parent`, decoded
    /// from its leaf, which alone holds it.
    fn shown(&self, parent: Option<Id>, rank: u64) -> Result<Option<Value>, Error> {
        let leaf = self.held(parent)?.view.leaf(rank)?;
        leaf.and_then(|(_, leaf)| leaf.data().map(Value::decode))
            .transpose()
            .map_err(Error::from)
    }

    /// A plain item's value where its newest placement renders.
    fn value(&self, item: &Id) -> Result<Option<Value>, Error> {
        let (parent, spot) = self.tail(item)?;
        if !spot.run.visible() {
            return Ok(None);
        }
        self.shown(parent, spot.visible)
    }

    /// A plain item a placement places again, and the value it carries: its leaf left the view
    /// when the move took it, so it is the move's (each record that moves a plain item carries
    /// it), or else the value of its placement that still renders.
    fn carry(&self, item: Id, value: Option<&Value>) -> Result<Option<Value>, Error> {
        if !self.plain {
            return Ok(None);
        }
        match value {
            Some(value) => Ok(Some(value.clone())),
            None => self.value(&item),
        }
    }

    /// Each value plain list `parent` renders, in order, as its leaves hold them.
    pub fn values(&self, parent: Option<Id>, each: &mut dyn FnMut(Option<&[u8]>)) {
        if let Some(sibling) = self.list(parent) {
            sibling.view.each(&mut |leaf| each(leaf.data()));
        }
    }

    /// Placement `key`, where it stands, and its list.
    fn spot(&self, key: &Id) -> Result<(Option<Id>, Spot), Error> {
        let parent = self.holder(key)?;
        let spot = self
            .held(parent)?
            .order
            .locate(key)?
            .ok_or_else(|| Error::mismatch("a placement the list does not hold"))?;
        Ok((parent, spot))
    }

    /// The item a placement places.
    #[must_use]
    pub fn item(spot: &Spot) -> Id {
        spot.run
            .extra
            .as_ref()
            .and_then(|extra| extra.item)
            .map_or_else(|| spot.id(), |item| item.add(spot.offset))
    }

    /// Whether the list holds `item`'s first placement.
    pub fn holds(&self, item: &Id) -> Result<bool, Error> {
        Ok(found(self.tail(item))?.is_some())
    }

    /// `item`'s newest placement, where it stands, and its list.
    fn tail(&self, item: &Id) -> Result<(Option<Id>, Spot), Error> {
        let (parent, first) = self.spot(item)?;
        match first.run.extra.as_ref().and_then(|extra| extra.latest) {
            Some(latest) => self.spot(&latest),
            None => Ok((parent, first)),
        }
    }

    /// The node `item` renders under: its newest placement's list's, while that placement
    /// renders; none at a root.
    fn parent(&self, item: &Id) -> Result<Option<Id>, Error> {
        if !self.holds(item)? {
            return Ok(None);
        }
        let (parent, spot) = self.tail(item)?;
        Ok(parent.filter(|_| spot.run.visible()))
    }

    /// Walk a tree's `walk` on to the roots, each node's parent looked up once, through the
    /// placements that render: a list's walk holds its stale items alone. A lookup that steps
    /// onto what a paged tree has not read fails, and the walk, once that is read in, goes on
    /// from the node it stood at (`Field::climb`, `Field::fill_order`).
    pub fn climb(&self, walk: &mut Climb) -> Result<(), Error> {
        if !self.tree {
            return Ok(());
        }
        if let Some(key) = walk.key {
            if let Some((_, spot)) = found(self.spot(&key))? {
                walk.reached(Self::item(&spot));
            }
            walk.key = None;
        }
        while let Some(item) = walk.nodes.get(walk.at).copied() {
            #[cfg(feature = "bench")]
            CLIMBED.fetch_add(1, Ordering::Relaxed);
            if let Some(parent) = self.parent(&item)? {
                walk.reached(parent);
            }
            walk.at += 1;
        }
        Ok(())
    }

    /// Whether `node` stands under `ancestor`, or on a cycle, through the placements that render.
    fn under(&self, node: &Id, ancestor: &Id) -> Result<bool, Error> {
        let mut seen = HashSet::new();
        let mut at = Some(*node);
        while let Some(here) = at {
            if here == *ancestor || !seen.insert(here) {
                return Ok(true);
            }
            at = self.parent(&here)?;
        }
        Ok(false)
    }

    /// Whether `item` is retracted, and by which flag: its newest placement's own, or a
    /// node's above it whose flag is newer than every placement on the way up to it.
    pub fn retracted(&self, item: &Id) -> Result<Option<Tag>, Error> {
        let (mut parent, spot) = self.tail(item)?;
        if let Some(flag) = spot.run.retracted() {
            return Ok(Some(flag));
        }
        if !self.tree || !spot.run.visible() {
            return Ok(None);
        }
        let mut link = spot.tag();
        let mut seen = HashSet::from([*item]);
        while let Some(node) = parent {
            if !seen.insert(node) {
                break;
            }
            // A node collection took out was retracted past every record's reach, and
            // every node under it with it.
            if !self.holds(&node)? {
                return Ok(Some(Tag::default()));
            }
            let (above, held) = self.tail(&node)?;
            if let Some(flag) = held.run.retracted() {
                return Ok((link < flag).then_some(flag));
            }
            if !held.run.visible() {
                break;
            }
            link = link.max(held.tag());
            parent = above;
        }
        Ok(None)
    }

    /// An item's map changed: its leaf names the map's root.
    pub fn touch(&mut self, item: &Id) {
        self.stale.insert(*item, ());
    }

    /// Forgets the digests its pages claimed and every leaf they hold, so the next root rebuilds
    /// each item's leaf and hashes what the list holds.
    pub fn rehash(&mut self) {
        for at in 0..self.lists.len() {
            self.lists[at].view.rehash();
        }
        let mut items = Vec::new();
        for sibling in self.siblings() {
            sibling.view.each(&mut |leaf| {
                if let Some(item) = Id::decode(leaf.key()) {
                    items.push(item);
                }
            });
        }
        for item in items {
            self.stale.insert(item, ());
        }
    }

    /// A list's view changed: its parent node's leaf holds the list's tree.
    fn touched(&mut self, parent: Option<Id>) {
        if let (true, Some(node)) = (self.tree, parent) {
            self.stale.insert(node, ());
        }
    }

    /// Show `items` from visible rank `rank` of list `parent`, a plain one's leaves holding the
    /// values `values` encodes.
    fn show(
        &mut self,
        parent: Option<Id>,
        rank: u64,
        items: &[Id],
        values: &mut dyn Iterator<Item = Option<&Value>>,
    ) -> Result<(), Error> {
        let plain = self.plain;
        let leaves = items
            .iter()
            .map(|item| {
                let value = values.next().flatten().filter(|_| plain);
                pending(item, value)
            })
            .collect::<Result<_, _>>()?;
        self.sibling(parent)?.view.replace(rank, rank, leaves)?;
        for item in items {
            self.stale.insert(*item, ());
        }
        self.touched(parent);
        Ok(())
    }

    fn hide(&mut self, parent: Option<Id>, from: u64, to: u64) -> Result<(), Error> {
        let slot = self.made(parent)?;
        self.lists[slot].view.replace(from, to, Vec::new())?;
        self.note(slot, None);
        self.touched(parent);
        Ok(())
    }

    /// Chain placement `key` onto `item`'s placements: its newest so far names it next, and its
    /// first names it newest.
    fn link(&mut self, item: &Id, key: &Id) -> Result<(), Error> {
        let (parent, prev) = self.tail(item)?;
        let order = &mut self.sibling(parent)?.order;
        order.update(prev.total, prev.total + 1, &mut |run| {
            run.extra().next = Some(*key);
        })?;
        let (parent, first) = self.spot(item)?;
        let order = &mut self.sibling(parent)?.order;
        order.update(first.total, first.total + 1, &mut |run| {
            run.extra().latest = Some(*key);
        })?;
        Ok(())
    }

    fn origin(&self, parent: Option<Id>, id: Option<&Id>) -> Result<Option<Spot>, Error> {
        match id {
            Some(id) => {
                let sibling = self.held(parent)?;
                sibling
                    .order
                    .locate(id)?
                    .map(Some)
                    .ok_or_else(|| Error::mismatch("an origin the list does not hold"))
            }
            None => Ok(None),
        }
    }

    /// Place a run on `placing.writer`'s branch of list `parent` whose left origin is `left`:
    /// fresh items `first..` with `values`, or (`item`) one placement of an existing item keyed
    /// `first`.
    fn arrive(
        &mut self,
        parent: Option<Id>,
        left: Option<Id>,
        first: Id,
        content: Arrival<'_>,
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Placed, Error> {
        let carried = match &content {
            Arrival::Item(item, value, None) => self.carry(*item, *value)?,
            Arrival::Item(_, _, Some(leaf)) => leaf.data().map(Value::decode).transpose()?,
            Arrival::Values(_) => None,
        };
        self.sibling(parent)?;
        let origin = self.origin(parent, left.as_ref())?;
        let sibling = self.sibling(parent)?;
        let frame = sibling.lane().frame(placing)?;
        let placement = sibling.lane().integrate(&frame, origin.as_ref(), placing)?;
        let tag = Tag::new(placing.seq, *op);
        *op += 1;
        let canon = placement.cursor.as_ref().map(Spot::id);
        let len = match &content {
            Arrival::Values(values) => u32::try_from(values.len()).unwrap_or(u32::MAX),
            Arrival::Item(..) => 1,
        };
        let mut run = Run::new(first, len, canon, placement.depth, tag);
        if let Arrival::Item(item, ..) = &content {
            run.extra().item = Some(*item);
        }
        sibling.lane().insert(&placement, run, left, placing)?;
        if placing.own {
            let slot = self.made(parent)?;
            self.note(slot, Some(placing.writer));
        }
        self.index(first, len, parent);
        let op = match content {
            Arrival::Values(values) => {
                let items: Vec<Id> = (0..len).map(|offset| first.add(offset)).collect();
                self.show(parent, placement.rank, &items, &mut values.iter().map(Some))?;
                items
                    .iter()
                    .zip(values)
                    .map(|(item, value)| (*item, Content::Value(value.clone())))
                    .collect()
            }
            Arrival::Item(item, _, leaf) => {
                self.link(&item, &first)?;
                if let Some(leaf) = leaf {
                    let rank = placement.rank;
                    self.sibling(parent)?.view.replace(rank, rank, vec![leaf])?;
                    self.touched(parent);
                } else {
                    let mut value = std::iter::once(carried.as_ref());
                    self.show(parent, placement.rank, &[item], &mut value)?;
                }
                vec![(first, Content::Item(item, carried))]
            }
        };
        Ok(Placed {
            #[cfg(feature = "bench")]
            visits: placement.visits,
            op: OpForm::List(ListOp::Place {
                parent,
                left: canon,
                items: op,
            }),
            rank: placement.rank,
            len: u64::from(len),
        })
    }

    /// Take placement `key` out under `tag` when it renders: a move's source, a superseded
    /// placement or a retracted item's.
    fn unplace(
        &mut self,
        key: &Id,
        (retract, fixup): (bool, bool),
        tag: Tag,
    ) -> Result<Option<Placed>, Error> {
        let (parent, spot) = self.spot(key)?;
        if !spot.run.visible() {
            return Ok(None);
        }
        self.sibling(parent)?
            .lane()
            .take(&spot, &spot, tag, retract)?;
        self.hide(parent, spot.visible, spot.visible + 1)?;
        Ok(Some(Placed {
            #[cfg(feature = "bench")]
            visits: 0,
            op: OpForm::List(ListOp::Unplace {
                target: *key,
                retract,
                fixup,
            }),
            rank: spot.visible,
            len: 1,
        }))
    }

    /// Where `item` stands before a move takes it (the cycle law puts it back there), and a live
    /// placement of it other than `leaves`, which the move leaves to the laws.
    fn standing(&self, item: &Id, leaves: &Id) -> Result<(Left, Option<Id>), Error> {
        let (parent, spot) = self.spot(leaves)?;
        let (parent, live, other) = if spot.run.visible() {
            (parent, Some(spot), None)
        } else {
            let (parent, tail) = self.tail(item)?;
            if tail.run.visible() {
                let key = tail.id();
                (parent, Some(tail), Some(key))
            } else {
                (parent, None, None)
            }
        };
        let left = match live {
            Some(spot) => {
                let before = if spot.visible == 0 {
                    None
                } else {
                    self.held(parent)?
                        .order
                        .seek_visible(spot.visible - 1)?
                        .map(|spot| Self::item(&spot))
                };
                Some((parent, before))
            }
            None => None,
        };
        Ok((left, other))
    }

    /// The step of a move that takes `item` from `leaves`: its op and the leaf it took, when
    /// `leaves` still renders.
    fn leave(
        &mut self,
        item: &Id,
        leaves: &Id,
        placing: &Placing,
        op: &mut u32,
        settle: &mut Settle,
    ) -> Result<Option<(Placed, Leaf)>, Error> {
        let (parent, spot) = self.spot(leaves)?;
        if Self::item(&spot) != *item {
            return Err(Error::mismatch("a move from a placement of another item"));
        }
        if placing.seq < FOLD && self.retracted(item)?.is_some() {
            settle.prior.push(*item);
        }
        let (left, other) = self.standing(item, leaves)?;
        settle.moved.push((*item, left));
        if let Some(other) = other {
            settle.older.push((*item, other));
        }
        if !spot.run.visible() {
            return Ok(None);
        }
        let leaf = self.held(parent)?.view.leaf(spot.visible)?;
        let tag = Tag::new(placing.seq, *op);
        *op += 1;
        let placed = self.unplace(leaves, (false, false), tag)?;
        Ok(placed.zip(leaf.map(|(_, leaf)| leaf)))
    }

    /// A retraction's range, expanded at this list into its intervals, each taken out with its
    /// subtree's flag; an item the range named that a concurrent move placed elsewhere is left to
    /// the laws.
    fn retract(
        &mut self,
        range: &Range,
        placing: &Placing,
        op: &mut u32,
        settle: &mut Settle,
    ) -> Result<Vec<Placed>, Error> {
        let parent = self.holder(&range.first)?;
        let sibling = self.sibling(parent)?;
        let ends = Lane::ends(&sibling.order, &range.first, &range.last)?;
        let (intervals, passed) = sibling.lane().select(range, &ends, placing)?;
        if placing.own {
            let slot = self.made(parent)?;
            self.note(slot, Some(placing.writer));
        }
        let mut moved = Vec::new();
        for (from, to) in passed {
            for at in from..to {
                let spot = self
                    .held(parent)?
                    .order
                    .seek(at)?
                    .ok_or_else(|| Error::mismatch("a passed placement past the order"))?;
                moved.push((spot.id(), Self::item(&spot)));
            }
        }
        let mut out = Vec::with_capacity(intervals.len());
        for interval in intervals {
            let tag = Tag::new(placing.seq, *op);
            *op += 1;
            let sibling = self.sibling(parent)?;
            let (low, high) = Lane::ends(&sibling.order, &interval.first, &interval.last)?;
            let (from, to) = Lane::ranks(&low, &high)?;
            sibling.lane().take(&low, &high, tag, true)?;
            self.hide(parent, from, to)?;
            out.push(Placed {
                #[cfg(feature = "bench")]
                visits: 0,
                op: OpForm::List(ListOp::Retract(interval)),
                rank: from,
                len: to - from,
            });
        }
        if placing.seq < FOLD {
            for (key, item) in moved {
                if self.renders_elsewhere(&key, placing.writer)? {
                    settle.retracted.push(item);
                }
            }
        }
        Ok(out)
    }

    /// Whether the item placed at `key`, which the record's `B` rendered there and another
    /// entry took out since, renders now at a placement no record of `writer` made: its
    /// placements after `key` are the moves that took it, none of them the writer's own.
    fn renders_elsewhere(&self, key: &Id, writer: Writer) -> Result<bool, Error> {
        let (_, spot) = self.spot(key)?;
        let mut next = spot.run.extra.as_ref().and_then(|extra| extra.next);
        let mut last = spot;
        while let Some(key) = next {
            let (_, spot) = self.spot(&key)?;
            if self.aliases.of(spot.run.author()) == writer {
                return Ok(false);
            }
            next = spot.run.extra.as_ref().and_then(|extra| extra.next);
            last = spot;
        }
        Ok(last.run.visible())
    }

    /// Every placement of `item` that renders, ordered by list and rank: its newest, and the
    /// live ones a move found beside the one it left (`older`, each once).
    fn live(&self, item: &Id, older: &[Id]) -> Result<Vec<Live>, Error> {
        let tail = self.tail(item)?.1.id();
        let keys = std::iter::once(tail).chain(older.iter().copied().filter(|key| *key != tail));
        let mut out = Vec::new();
        for key in keys {
            let (parent, spot) = self.spot(&key)?;
            if spot.run.visible() {
                out.push(Live {
                    parent,
                    rank: spot.visible,
                    key,
                    tag: spot.tag(),
                });
            }
        }
        out.sort_by_key(|held| (held.parent, held.rank));
        Ok(out)
    }

    /// The laws a record's placements leave (docs/spec/fields/conflicts.yaml, Placements): its moved
    /// items' superseded placements taken out, and at the head its placements of retracted items
    /// and the other placements of the items it retracted taken out with their subtrees, and a tree
    /// move that closes a cycle put back where it stood.
    pub fn settle(
        &mut self,
        settle: &Settle,
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        let prior: HashSet<Id> = settle.prior.iter().copied().collect();
        let mut older: HashMap<Id, Vec<Id>> = HashMap::new();
        for (item, key) in &settle.older {
            older.entry(*item).or_default().push(*key);
        }
        for keys in older.values_mut() {
            keys.sort_unstable();
            keys.dedup();
        }
        let mut wanted: Vec<(Id, bool, bool)> = Vec::new();
        if placing.seq < FOLD {
            for item in &settle.placed {
                if prior.contains(item) || self.retracted(item)?.is_some() {
                    wanted.push((*item, true, false));
                }
            }
            wanted.extend(settle.retracted.iter().map(|item| (*item, true, false)));
        }
        wanted.extend(settle.moved.iter().map(|(item, _)| (*item, false, true)));
        // A law run again for an item finds nothing left to take out: each runs once.
        let mut ran = HashSet::with_capacity(wanted.len());
        let mut out = Vec::new();
        for (item, retract, keep) in wanted {
            if !ran.insert((item, retract, keep)) {
                continue;
            }
            let others = older.get(&item).map_or(&[][..], Vec::as_slice);
            loop {
                let mut live = self.live(&item, others)?;
                if keep {
                    if let Some(newest) = live.iter().map(|held| held.tag).max() {
                        live.retain(|held| held.tag != newest);
                    }
                }
                let Some(first) = live.first() else { break };
                let tag = Tag::new(placing.seq, *op);
                *op += 1;
                out.extend(self.unplace(&first.key, (retract, true), tag)?);
            }
        }
        if self.tree && placing.seq < FOLD {
            for (item, left) in &settle.moved {
                out.extend(self.cycle(item, *left, placing, op)?);
            }
        }
        Ok(out)
    }

    /// The cycle law (head only): a moved node whose new parent stands under it is taken out and
    /// put back after the node it stood after, under its old parent (the root when that parent
    /// now stands under it).
    fn cycle(
        &mut self,
        item: &Id,
        left: Left,
        placing: &Placing,
        op: &mut u32,
    ) -> Result<Vec<Placed>, Error> {
        let live = self.live(item, &[])?;
        let [held] = live.as_slice() else {
            return Ok(Vec::new());
        };
        let Some(parent) = held.parent else {
            return Ok(Vec::new());
        };
        if parent != *item && !self.under(&parent, item)? {
            return Ok(Vec::new());
        }
        let key = held.key;
        let mut out = Vec::new();
        let tag = Tag::new(placing.seq, *op);
        *op += 1;
        out.extend(self.unplace(&key, (false, true), tag)?);
        let (mut back, before) = left.unwrap_or((None, None));
        if let Some(node) = back {
            if node == *item || self.under(&node, item)? {
                back = None;
            }
        }
        let cursor = match before {
            Some(before) => {
                let (parent, spot) = self.tail(&before)?;
                (parent == back && spot.run.visible()).then_some(spot)
            }
            None => None,
        };
        let tag = Tag::new(placing.seq, *op);
        *op += 1;
        let revert = Id {
            writer: Writer::revert(&key),
            clock: 0,
        };
        let rank = cursor.as_ref().map_or(0, |spot| spot.visible + 1);
        let canon = cursor.as_ref().map(Spot::id);
        let depth = cursor.as_ref().map_or(0, |spot| spot.depth() + 1);
        let mut run = Run::new(revert, 1, canon, depth, tag);
        run.extra().item = Some(*item);
        self.sibling(back)?
            .order
            .insert_after(cursor.as_ref(), run)?;
        self.index(revert, 1, back);
        self.link(item, &revert)?;
        self.show(back, rank, &[*item], &mut std::iter::empty())?;
        out.push(Placed {
            #[cfg(feature = "bench")]
            visits: 0,
            op: OpForm::List(ListOp::Place {
                parent: back,
                left: canon,
                items: vec![(revert, Content::Item(*item, None))],
            }),
            rank,
            len: 1,
        });
        Ok(out)
    }

    /// Place a record's edit on `placing.writer`'s branch at the head (or on a `B` it folds
    /// into), its ids minted from `mint`: the canonical ops it becomes, numbered on from `op`,
    /// and the fresh items it placed with their values.
    pub fn place(
        &mut self,
        edit: &ListEdit,
        placing: &Placing,
        (mint, op): (&mut Mint, &mut u32),
        settle: &mut Settle,
    ) -> Result<(Vec<Placed>, Fresh), Error> {
        match edit {
            ListEdit::Place {
                parent,
                left,
                values,
            } => {
                let first = mint.take(u32::try_from(values.len()).unwrap_or(u32::MAX));
                let placed =
                    self.arrive(*parent, *left, first, Arrival::Values(values), placing, op)?;
                settle
                    .placed
                    .extend((0u32..).zip(values).map(|(offset, _)| first.add(offset)));
                let fresh: Fresh = if self.plain {
                    Vec::new()
                } else {
                    (0u32..)
                        .zip(values)
                        .map(|(offset, value)| (first.add(offset), value.clone()))
                        .collect()
                };
                Ok((vec![placed], fresh))
            }
            ListEdit::Retract(range) => Ok((self.retract(range, placing, op, settle)?, Vec::new())),
            ListEdit::Move {
                item,
                leaves,
                parent,
                left,
                value,
            } => {
                let key = mint.take(1);
                let (mut out, leaf) = match self.leave(item, leaves, placing, op, settle)? {
                    Some((placed, leaf)) => (vec![placed], Some(leaf)),
                    None => (Vec::new(), None),
                };
                out.push(self.arrive(
                    *parent,
                    *left,
                    key,
                    Arrival::Item(*item, value.as_ref(), leaf),
                    placing,
                    op,
                )?);
                settle.placed.push(*item);
                Ok((out, Vec::new()))
            }
        }
    }

    /// Resolve one positional change on this `B` (its writer's branch at `base`, its in-flight
    /// records folded), applying it as it goes: its edit, and the fresh items it placed.
    pub fn resolve(
        &mut self,
        index: u32,
        change: &Change,
        placing: &Placing,
        (mint, op): (&mut Mint, &mut u32),
        settle: &mut Settle,
    ) -> Result<Option<(ListEdit, Fresh)>, Error> {
        let edit = match change {
            Change::Place {
                parent,
                rank,
                values,
            } => {
                if values.is_empty() {
                    return Ok(None);
                }
                let left = self.gap(*parent, u64::from(*rank), placing)?;
                ListEdit::Place {
                    parent: *parent,
                    left,
                    values: values.clone(),
                }
            }
            Change::Retract { parent, rank, id } => {
                let spot = self.at(*parent, u64::from(*rank))?;
                if Self::item(&spot) != *id {
                    return Err(Error::invalid("a retraction of an item not at its rank"));
                }
                ListEdit::Retract(Range {
                    first: spot.id(),
                    last: spot.id(),
                    frame: index,
                })
            }
            Change::Move {
                from,
                at,
                to,
                rank,
                id,
            } => {
                let spot = self.at(*from, u64::from(*at))?;
                if Self::item(&spot) != *id {
                    return Err(Error::invalid("a move of an item not at its rank"));
                }
                let leaves = spot.id();
                let key = mint.take(1);
                let value = if self.plain {
                    self.shown(*from, u64::from(*at))?
                } else {
                    None
                };
                let leaf = self
                    .leave(id, &leaves, placing, op, settle)?
                    .map(|(_, leaf)| leaf);
                let left = self.gap(*to, u64::from(*rank), placing)?;
                self.arrive(
                    *to,
                    left,
                    key,
                    Arrival::Item(*id, value.as_ref(), leaf),
                    placing,
                    op,
                )?;
                settle.placed.push(*id);
                return Ok(Some((
                    ListEdit::Move {
                        item: *id,
                        leaves,
                        parent: *to,
                        left,
                        value,
                    },
                    Vec::new(),
                )));
            }
            _ => return Err(Error::invalid("a change a list does not take")),
        };
        let (_, fresh) = self.place(&edit, placing, (mint, op), settle)?;
        Ok(Some((edit, fresh)))
    }

    /// The item at visible rank `rank` of list `parent`.
    fn at(&self, parent: Option<Id>, rank: u64) -> Result<Spot, Error> {
        self.held(parent)?
            .order
            .seek_visible(rank)?
            .ok_or_else(|| Error::invalid("a rank past the list's end"))
    }

    /// The left origin of a placement at visible rank `rank` of list `parent`.
    fn gap(
        &mut self,
        parent: Option<Id>,
        rank: u64,
        placing: &Placing,
    ) -> Result<Option<Id>, Error> {
        let sibling = self.sibling(parent)?;
        let left = Resolve {
            order: &sibling.order,
            writer: placing.writer,
            base: placing.base,
        }
        .gap(rank)?;
        Ok(left.map(|spot| spot.id()))
    }

    /// docs/spec/fields/conflicts.yaml, Commutes
    pub fn splits(&self, op: &ListOp) -> Result<bool, Error> {
        let ListOp::Place { parent, left, .. } = op else {
            return Ok(false);
        };
        let Some(slot) = self.find(*parent)? else {
            return Ok(false);
        };
        let sibling = &self.lists[slot];
        Lane::splits(&sibling.order, &sibling.overrides, left.as_ref())
    }

    /// Apply another writer's canonical op, on the head or on a version with pending records
    /// folded on (docs/spec/fields/base.yaml, Device). `owner` is the writer a Head entry
    /// was written for, whose own its placements are. Answers the fresh items it placed with
    /// their values.
    pub fn apply(&mut self, op: &ListOp, tag: Tag, owner: Option<Writer>) -> Result<Fresh, Error> {
        match op {
            ListOp::Place {
                parent,
                left,
                items,
            } => self.put(*parent, *left, items, tag, owner),
            ListOp::Retract(interval) => {
                let parent = self.holder(&interval.first)?;
                let sibling = self.sibling(parent)?;
                let (low, high) = Lane::ends(&sibling.order, &interval.first, &interval.last)?;
                if !Lane::renders(&low, tag) || !Lane::renders(&high, tag) || high.total < low.total
                {
                    return Err(Error::mismatch(
                        "a selection interval whose ends do not render",
                    ));
                }
                let covered = Lane::placed_before(&sibling.order, &low, &high, tag)?;
                for (from, to) in covered.into_iter().rev() {
                    let sibling = self.sibling(parent)?;
                    let ends = (
                        sibling.order.seek_visible(from)?,
                        sibling.order.seek_visible(to - 1)?,
                    );
                    let (Some(low), Some(high)) = ends else {
                        return Err(Error::mismatch("a visible rank past the order"));
                    };
                    sibling.lane().take(&low, &high, tag, true)?;
                    self.hide(parent, from, to)?;
                }
                Ok(Vec::new())
            }
            ListOp::Unplace {
                target, retract, ..
            } => {
                let (parent, spot) = self.spot(target)?;
                if spot.run.visible() {
                    self.unplace(target, (*retract, false), tag)?;
                } else if Lane::renders(&spot, tag) {
                    // A fold took it out since: the entry took it first.
                    let list = self.made(parent)?;
                    self.lists[list].lane().take(&spot, &spot, tag, *retract)?;
                    self.note(list, None);
                } else {
                    return Err(Error::mismatch(
                        "an unplace of a placement that does not render",
                    ));
                }
                Ok(Vec::new())
            }
        }
    }

    /// A pending record of `writer` folded at `fold` that its entry placed at `seq` as `ops`, each
    /// with its index in the entry: what it placed and took out takes the entry's tags, and its
    /// overrides and own-authored-delete marks are placed at `seq`, as the record placed there
    /// would have. What the entry did that the fold did not (a head law, a cycle put back) is a
    /// mismatch, which a fold again answers.
    pub fn promote(
        &mut self,
        ops: &[(u32, &OpForm)],
        writer: Writer,
        fold: u64,
        seq: u64,
    ) -> Result<(), Error> {
        let mut lists = BTreeSet::new();
        for &(index, op) in ops {
            let tag = Tag::new(seq, index);
            let OpForm::List(op) = op else {
                return Err(Error::mismatch("an op a list does not hold"));
            };
            match op {
                ListOp::Place { parent, items, .. } => {
                    lists.insert(*parent);
                    for (key, _) in items {
                        self.placed(*parent, key, fold, tag)?;
                    }
                }
                ListOp::Retract(interval) => {
                    let parent = self.holder(&interval.first)?;
                    lists.insert(parent);
                    self.retaken(parent, interval, fold, tag)?;
                }
                ListOp::Unplace {
                    target, retract, ..
                } => {
                    let (parent, spot) = self.spot(target)?;
                    lists.insert(parent);
                    let taken = if *retract {
                        spot.run.retracted()
                    } else {
                        spot.run.deleted
                    };
                    if spot.run.visible() || taken.is_none_or(|taken| taken.seq != fold) {
                        return Err(Error::mismatch(
                            "a promoted placement its fold did not take",
                        ));
                    }
                    let retract = *retract;
                    self.sibling(parent)?.order.update(
                        spot.total,
                        spot.total + 1,
                        &mut |run: &mut Run| {
                            if retract {
                                run.extra().branch().retracted = Some(tag);
                            } else {
                                run.deleted = Some(tag);
                            }
                            run.settle();
                        },
                    )?;
                }
            }
        }
        for parent in lists {
            let list = self.made(parent)?;
            let sibling = &mut self.lists[list];
            for held in sibling.overrides.take_at(writer, fold) {
                let spot = sibling
                    .order
                    .locate(&held.first)?
                    .ok_or_else(|| Error::mismatch("an override the overlay does not hold"))?;
                sibling.overrides.push(Override {
                    placed: spot.run.placed,
                    ..held
                });
            }
            for mark in sibling.marks.take_at(writer, fold) {
                let (low, high) = Lane::ends(&sibling.order, &mark.first, &mark.last)?;
                let aliases = sibling.order.aliases.clone();
                sibling
                    .order
                    .update(low.total, high.total + 1, &mut |run: &mut Run| {
                        if let Some(branch) = run
                            .extra
                            .as_mut()
                            .and_then(|extra| Arc::make_mut(extra).branched())
                        {
                            for authored in &mut branch.authored {
                                if aliases.of(authored.0) == writer && authored.1 == fold {
                                    authored.1 = seq;
                                }
                            }
                        }
                        run.settle();
                    })?;
                sibling.marks.push(Mark { seq, ..mark });
            }
            self.note(list, Some(writer));
        }
        Ok(())
    }

    /// Placement `key` of list `parent`, which the fold at `fold` placed, placed at `tag`.
    fn placed(&mut self, parent: Option<Id>, key: &Id, fold: u64, tag: Tag) -> Result<(), Error> {
        let order = &mut self.sibling(parent)?.order;
        let spot = order
            .locate(key)?
            .ok_or_else(|| Error::mismatch("a promoted placement the overlay does not hold"))?;
        if spot.run.tag(spot.offset).seq != fold {
            return Err(Error::mismatch(
                "a promoted placement its fold did not place",
            ));
        }
        order.update(spot.total, spot.total + 1, &mut |run: &mut Run| {
            run.placed = tag;
            run.stride = false;
        })
    }

    /// The placements of `interval` the fold at `fold` retracted, retracted at `tag`; one placed
    /// no later than the fold that still renders the entry took and the fold did not.
    fn retaken(
        &mut self,
        parent: Option<Id>,
        interval: &Interval,
        fold: u64,
        tag: Tag,
    ) -> Result<(), Error> {
        let order = &mut self.sibling(parent)?.order;
        let (low, high) = Lane::ends(order, &interval.first, &interval.last)?;
        let end = high.total + 1;
        let mut stretches: Vec<(u64, u64)> = Vec::new();
        let mut at = low.total;
        while at < end {
            let spot = order
                .seek(at)?
                .ok_or_else(|| Error::mismatch("a retracted placement past the order"))?;
            let stop = (at + u64::from(spot.run.len - spot.offset)).min(end);
            if spot.run.visible() && spot.run.tag(spot.offset).seq <= fold {
                return Err(Error::mismatch("a retraction its fold did not take"));
            }
            if spot.run.retracted().is_some_and(|taken| taken.seq == fold) {
                match stretches.last_mut() {
                    Some((_, last)) if *last == at => *last = stop,
                    _ => stretches.push((at, stop)),
                }
            }
            at = stop;
        }
        for (from, to) in stretches {
            order.update(from, to, &mut |run: &mut Run| {
                run.extra().branch().retracted = Some(tag);
                run.settle();
            })?;
        }
        Ok(())
    }

    /// Forget the pages standing in rows `gone` names, in every sibling list, which the next
    /// persist writes again. Answers whether it forgot any.
    pub fn unshare(&mut self, gone: &dyn Fn(&super::store::Key) -> bool) -> bool {
        let mut changed = false;
        for at in 0..self.lists.len() {
            let sibling = &mut self.lists[at];
            let mut here = sibling.order.unshare(gone);
            here |= sibling.view.unshare(gone);
            if here {
                let parent = sibling.parent;
                self.unsaved.insert(parent, ());
                changed = true;
            }
        }
        changed
    }

    /// A canonical placement: right after `left`, as its newest child.
    fn put(
        &mut self,
        parent: Option<Id>,
        left: Option<Id>,
        items: &[(Id, Content)],
        tag: Tag,
        owner: Option<Writer>,
    ) -> Result<Fresh, Error> {
        let mut cursor = match left {
            Some(id) => {
                let spot = self.sibling(parent)?.order.locate(&id)?.ok_or_else(|| {
                    Error::mismatch("a placement after a key the list does not hold")
                })?;
                if !Lane::renders(&spot, tag) {
                    return Err(Error::mismatch(
                        "a placement after a key that does not render",
                    ));
                }
                Some(spot)
            }
            None => None,
        };
        let mut fresh = Vec::new();
        let mut at = 0;
        while at < items.len() {
            let (key, content) = &items[at];
            let mut carried = None;
            if let Content::Item(item, value) = content {
                if self.tail(item)?.1.tag().seq >= FOLD {
                    // A fold moved it since, which keeps its newest placement: the fold's.
                    return Err(Error::mismatch("a placement of an item a fold moved"));
                }
                carried = self.carry(*item, value.as_ref())?;
            }
            let mut len = 1u32;
            if let Content::Value(_) = content {
                while let Some((next, Content::Value(_))) = items.get(at + len as usize) {
                    if !key.add(len - 1).precedes(next) {
                        break;
                    }
                    len += 1;
                }
            }
            let rank = cursor
                .as_ref()
                .map_or(0, |spot| spot.visible + u64::from(spot.run.visible()));
            let depth = cursor.as_ref().map_or(0, |spot| spot.depth() + 1);
            let mut run = Run::new(*key, len, cursor.as_ref().map(Spot::id), depth, tag);
            if let Some(owner) = owner.filter(|owner| *owner != key.writer) {
                run.extra().branch().owner = Some(owner);
            }
            if let Content::Item(item, _) = content {
                run.extra().item = Some(*item);
            }
            let named = cursor.as_ref().map(|spot| spot.total);
            let order = &mut self.sibling(parent)?.order;
            order.insert_after(cursor.as_ref(), run)?;
            // The left is the run's parent, which any branch reads as its left origin, so its
            // `named` rises to the placement, as the sequencer's raise did.
            if let Some(total) = named {
                order.tag(
                    total,
                    total + 1,
                    super::summary::Lazy {
                        named: tag.seq,
                        ..super::summary::Lazy::default()
                    },
                )?;
            }
            self.index(*key, len, parent);
            match content {
                Content::Item(item, _) => {
                    self.link(item, key)?;
                    let mut value = std::iter::once(carried.as_ref());
                    self.show(parent, rank, &[*item], &mut value)?;
                }
                Content::Value(_) => {
                    let placed: Vec<Id> = (0..len).map(|offset| key.add(offset)).collect();
                    let run = items.get(at..at + len as usize).unwrap_or_default();
                    let mut values = run.iter().map(|(_, content)| match content {
                        Content::Value(value) => Some(value),
                        Content::Item(..) => None,
                    });
                    self.show(parent, rank, &placed, &mut values)?;
                    for (offset, (_, content)) in (0..len).zip(run) {
                        if let (false, Content::Value(value)) = (self.plain, content) {
                            fresh.push((key.add(offset), value.clone()));
                        }
                    }
                }
            }
            let last = key.add(len - 1);
            cursor = self.sibling(parent)?.order.locate(&last)?;
            at += len as usize;
        }
        Ok(fresh)
    }

    /// A walk from every stale item: what a root rebuilds once [`Self::climb`] takes it to the
    /// roots, in a tree every node above one, whose leaf holds its children's tree.
    #[must_use]
    pub fn stale(&self) -> Climb {
        let mut walk = Climb::default();
        for (item, ()) in self.stale.all() {
            walk.reached(*item);
        }
        walk
    }

    /// The node depth of `item` in a tree: its ancestors through placements that render.
    fn depth(&self, item: &Id) -> Result<u64, Error> {
        let mut seen = HashSet::new();
        let mut at = *item;
        let mut depth = 0;
        while let Some(parent) = self.parent(&at)? {
            if !seen.insert(parent) {
                break;
            }
            depth += 1;
            at = parent;
        }
        Ok(depth)
    }

    /// The slot bytes the leaf `item` renders holds, none while it holds none: a leaf a root
    /// rebuilt is `tag ‖ item ‖ slot`, a tree's with its children's tree after it.
    pub fn slotted(&self, item: &Id) -> Result<Option<Vec<u8>>, Error> {
        let Some((parent, spot)) = found(self.tail(item))? else {
            return Ok(None);
        };
        if !spot.run.visible() {
            return Ok(None);
        }
        let Some((_, leaf)) = self.held(parent)?.view.leaf(spot.visible)? else {
            return Ok(None);
        };
        let children = if self.tree { 32 } else { 0 };
        let bytes = leaf.bytes();
        let held = bytes
            .get(1 + ID..bytes.len().saturating_sub(children))
            .filter(|held| !held.is_empty() && bytes.get(1..=ID) == Some(&item.bytes()[..]));
        Ok(held.map(<[u8]>::to_vec))
    }

    /// Rebuild every stale leaf from its slot (`slots`: each item's slot bytes, `0x00 ‖ val(v)`
    /// or `0x01 ‖ kind ‖ root`), a tree's deepest first, each node's leaf over its children's
    /// tree; then the list's root, `H(root, tag ‖ tree(L))`.
    pub fn root(
        &mut self,
        slots: &HashMap<Id, Vec<u8>>,
        hashes: &mut Hashes,
    ) -> Result<[u8; 32], Error> {
        let mut heap = BinaryHeap::new();
        for &(item, ()) in std::mem::take(&mut self.stale).all() {
            let depth = if self.tree { self.depth(&item)? } else { 0 };
            heap.push((depth, item));
        }
        let mut done = HashSet::new();
        while let Some((depth, item)) = heap.pop() {
            if !done.insert(item) || !self.holds(&item)? {
                continue;
            }
            let (parent, spot) = self.tail(&item)?;
            if !spot.run.visible() {
                continue;
            }
            let held = if self.plain {
                self.held(parent)?.view.leaf(spot.visible)?
            } else {
                None
            };
            let data = held.as_ref().and_then(|(_, leaf)| leaf.data());
            let mut bytes = Grammar::default();
            bytes.byte(if self.tree { 0x04 } else { 0x03 }).id(&item);
            if let Some(slot) = slots.get(&item) {
                bytes.raw(slot);
            } else if let Some(data) = data {
                bytes.byte(0).raw(&Domain::VISIBLE_VALUE.hash(data));
            } else {
                bytes.byte(0).value(&Value::Null);
            }
            if self.tree {
                let children = match self.find(Some(item))? {
                    Some(at) => self.lists[at].view.digest(hashes),
                    None => Digest::tree(None),
                };
                bytes.raw(&children);
            }
            let leaf = Leaf::new(&item.bytes()[..], &bytes.0, 1, data.map(Data::bytes))?;
            self.sibling(parent)?
                .view
                .replace(spot.visible, spot.visible + 1, vec![leaf])?;
            if let (true, Some(node)) = (self.tree, parent) {
                if !done.contains(&node) {
                    heap.push((depth.saturating_sub(1), node));
                }
            }
        }
        let root = self.slot(None).unwrap_or(0);
        let tree = self.lists[root].view.digest(hashes);
        let mut parts = Grammar::default();
        parts.byte(if self.tree { 0x04 } else { 0x03 }).raw(&tree);
        Ok(Digest::root(&parts.0))
    }

    /// A reclaim (docs/spec/sync/reclaim.yaml, Directory) of every sibling list: `Lane::reclaim`, and
    /// the lists made later read it too.
    pub fn reclaim(&mut self, from: Writer, to: Writer) {
        for slot in 0..self.lists.len() {
            self.lists[slot].lane().reclaim(from, to);
            self.unsaved.insert(self.lists[slot].parent, ());
        }
        for at in self.filed(Some(from)) {
            self.holding.insert((to, at), ());
        }
        self.holding.remove(&(from, 0), &(from, u32::MAX));
        self.aliases = self.aliases.add(from, to);
    }

    /// The field's reclaims as this list holds them.
    #[must_use]
    pub const fn aliases(&self) -> &Aliases {
        &self.aliases
    }

    /// Every sibling list reads its authors through `aliases`: the reclaims of the list whose
    /// item holds this one (`Field::aliased`).
    pub fn alias(&mut self, aliases: &Aliases) {
        for slot in 0..self.lists.len() {
            self.lists[slot].order.aliases = aliases.clone();
        }
        self.aliases = aliases.clone();
    }

    /// Every sibling list.
    pub fn siblings(&self) -> impl Iterator<Item = &Sibling> {
        (0..self.lists.len()).map(|slot| &self.lists[slot])
    }

    /// The sibling lists that may hold a tombstone, a dropped run, an override or a mark, by
    /// parent: every other one holds none. A slot is the order a version restored or made its
    /// list in, which a paged tree's reads decide, so it never orders what a sweep returns.
    pub fn history(&self) -> impl Iterator<Item = &Sibling> {
        let mut held: Vec<&Sibling> = self
            .history
            .all()
            .map(|entry| &self.lists[entry.0 as usize])
            .collect();
        held.sort_unstable_by_key(|sibling| sibling.parent);
        held.into_iter()
    }

    /// Whether no sibling list holds a tombstone, dropped run, override or mark, as the last
    /// collection found them.
    #[must_use]
    pub fn settled(&self) -> bool {
        self.history.all().next().is_none()
    }

    /// Drop placements `first..first + len` at head seq `seq`, each stretch of them one sibling
    /// list holds together on its own.
    pub fn drop_ids(&mut self, first: &Id, len: u32, seq: u64) -> Result<(), Error> {
        let parent = self.holder(first)?;
        let order = &mut self.sibling(parent)?.order;
        let mut at = 0;
        while at < len {
            let id = first.add(at);
            let spot = order
                .locate(&id)?
                .ok_or_else(|| Error::mismatch("a drop of a placement the list does not hold"))?;
            let count = (spot.run.len - spot.offset).min(len - at);
            order.drop_run(&id, count, seq)?;
            at += count;
        }
        Ok(())
    }

    /// Purge dropped placements `first..first + len`, one run of one sibling list. An item's
    /// first placement that names its newest is kept while that placement stands undropped: it
    /// is how the item is found.
    pub fn purge(&mut self, first: &Id, len: u32) -> Result<bool, Error> {
        let (parent, spot) = self.spot(first)?;
        if let Some(latest) = spot.run.extra.as_ref().and_then(|extra| extra.latest) {
            if found(self.spot(&latest))?.is_some_and(|(_, tail)| tail.run.dropped.is_none()) {
                return Ok(false);
            }
        }
        self.sibling(parent)?.order.purge(first, len)?;
        self.unindex(first, len)?;
        Ok(true)
    }

    /// Purge, in every sibling list history holds, each dropped run no record standing at or past
    /// `pin` can read, but an item's first placement that names its newest while that stands; a
    /// list it leaves holding nothing leaves history.
    pub fn collect(&mut self, pin: u64) -> Result<bool, Error> {
        let mut purged = false;
        for at in self.filed(None) {
            let slot = at as usize;
            let parent = self.lists[slot].parent;
            let mut from = 0;
            loop {
                let held = &self.lists[slot];
                let found = held.order.purgeable(from, pin, &held.overrides)?;
                let Some((next, ready)) = found else { break };
                from = next;
                if let Some((first, len)) = ready {
                    if self.purge(&first, len)? {
                        self.unsaved.insert(parent, ());
                        purged = true;
                    } else {
                        from = next + u64::from(len);
                    }
                }
            }
            if Self::clear(&self.lists[slot]) {
                self.history.remove(&at, &at);
            }
        }
        Ok(purged)
    }

    /// The writers whose overrides, marks or own runs a sibling list holds.
    pub fn holders(&self) -> impl Iterator<Item = Writer> + '_ {
        let mut last = None;
        self.holding.all().filter_map(move |entry| {
            let writer = entry.0 .0;
            (last.replace(writer) != Some(writer)).then_some(writer)
        })
    }

    /// Whether any sibling list holds `writer`'s overrides, own-authored-delete marks or own runs,
    /// as its last expiry found them.
    #[must_use]
    pub fn keeps(&self, writer: Writer) -> bool {
        self.holding
            .range((writer, 0), (writer, u32::MAX))
            .next()
            .is_some()
    }

    /// Clear `writer`'s overrides and own-authored-delete marks its pin `pin` has reached, in the
    /// sibling lists `holding` files under it.
    pub fn expire(&mut self, writer: Writer, pin: u64) -> Result<usize, Error> {
        let mut gone = 0;
        for at in self.filed(Some(writer)) {
            let slot = at as usize;
            let held = &self.lists[slot];
            let reached = held
                .overrides
                .of(writer)
                .next()
                .is_some_and(|held| held.placed.seq <= pin)
                || held
                    .marks
                    .of(writer)
                    .next()
                    .is_some_and(|mark| mark.seq <= pin)
                || held
                    .order
                    .own
                    .of(writer)
                    .next()
                    .is_some_and(|own| own.seq <= pin);
            if reached {
                gone += self.lists[slot].lane().expire(writer, pin)?;
                self.unsaved.insert(self.lists[slot].parent, ());
            }
            if !Self::kept(&self.lists[slot], writer) {
                self.holding.remove(&(writer, at), &(writer, at));
            }
        }
        Ok(gone)
    }

    /// Write every sibling list's pages changed since, into its directory entry or as rows at
    /// the store's version (`Inline::persist`): each list's tops and the pages its entry holds,
    /// by its parent. A list first written takes its pages' container from `next`, so no two
    /// containers of a field write at one position.
    pub fn persist(
        &mut self,
        nodes: &mut dyn super::store::Nodes,
        hashes: &mut Hashes,
        next: &mut u32,
    ) -> Result<Vec<Persisted>, Error> {
        let mut out = Vec::new();
        for &(parent, ()) in std::mem::take(&mut self.unsaved).all() {
            let Some(slot) = self.slot(parent) else {
                continue;
            };
            let sibling = &mut self.lists[slot];
            if let Some(pages) = sibling.pages.take() {
                sibling.order.load(&*pages)?;
            }
            if sibling.order.container == u32::MAX {
                sibling.order.container = *next;
                sibling.view.container = *next;
                *next += 1;
            }
            let aliases = &self.aliases;
            let held = sibling.inline;
            let (roots, inline) = Inline::persist(nodes, held, sibling, &mut |sibling, into| {
                Ok(Roots {
                    order: sibling.order.persist(into)?,
                    view: sibling.view.persist(into, hashes)?,
                    marks: None,
                    starts: None,
                    aliases: aliases.clone(),
                    own: sibling.order.own.clone(),
                })
            })?;
            sibling.inline = inline.is_some();
            out.push((parent, roots, inline));
        }
        Ok(out)
    }

    /// A sibling list a persisted version holds, under `parent`, with its writers' overrides and
    /// marks; a plain list's values stay in its leaves; its pages are `inline`'s while its
    /// directory entry holds them. Given its overrides and marks as the store kept them
    /// (`lists`), a list's order whose pages are rows is read only where a walk steps
    /// (`Order::lazy`, `Field::reach`); else it is read whole and they are read off its runs.
    /// Every sibling list reads its authors through the field's reclaims as the root list's
    /// entry holds them, which a sibling list restored later than a reclaim also takes: a reclaim
    /// writes again only the sibling lists restored.
    pub fn restore(
        &mut self,
        parent: Option<Id>,
        nodes: &dyn super::store::Nodes,
        (roots, inline): (&Roots, Option<Inline>),
        next: &mut u32,
        lists: Option<Lists>,
    ) -> Result<(), Error> {
        let held = inline.is_some();
        let nodes: &dyn super::store::Nodes = match &inline {
            Some(inline) => inline,
            None => nodes,
        };
        let container = roots
            .order
            .as_ref()
            .map(|top| top.key.position.container)
            .or_else(|| roots.view.as_ref().and_then(super::view::Item::container))
            .unwrap_or_else(|| {
                *next += 1;
                *next - 1
            });
        let lazy = lists;
        let mut order = match lazy {
            Some(_) => Order::lazy(container, roots.order.as_ref())?,
            None => Order::open(container, nodes, roots.order.as_ref())?,
        };
        if parent.is_none() {
            self.aliases = roots.aliases.clone();
        }
        order.aliases = self.aliases.clone();
        order.own = roots.own.clone();
        // A view in rows is read where a walk steps; one in the entry is read with it.
        let partial = lazy.is_some() && !held && roots.view.is_some();
        let view = if partial {
            View::lazy(container, Tree::View, nodes, roots.view.as_ref())?
        } else {
            View::open(container, nodes, roots.view.as_ref())?
        };
        let (overrides, marks) = match lazy {
            Some(lists) => lists,
            None => Lane::indexed(&order)?,
        };
        let writers: BTreeSet<Writer> = overrides
            .iter()
            .map(|held| held.writer)
            .chain(marks.iter().map(|mark| mark.writer))
            .chain(order.own.iter().map(|own| own.writer))
            .collect();
        // A lazy order reads its pages from the entry's until it is read whole: only they stay.
        let pages = inline.filter(|_| !order.complete()).map(|mut inline| {
            inline.keep(super::store::Tree::Order);
            Arc::new(inline)
        });
        let sibling = Sibling {
            parent,
            order,
            view,
            overrides,
            marks,
            inline: held,
            pages,
            partial,
        };
        self.unsaved.remove(&parent, &parent);
        let slot = if let Some(slot) = self.slot(parent) {
            self.lists[slot] = sibling;
            slot
        } else {
            let slot = self.lists.push(sibling);
            self.siblings
                .insert(parent, u32::try_from(slot).unwrap_or(u32::MAX));
            slot
        };
        self.note(slot, None);
        let at = u32::try_from(slot).unwrap_or(u32::MAX);
        for writer in writers {
            self.holding.insert((writer, at), ());
        }
        Ok(())
    }

    /// The sibling lists whose order or view is read in part, by their page containers, and a
    /// paged tree's own, under which it names a sibling list or a run it reads from the
    /// directory.
    pub fn lazy(&self) -> impl Iterator<Item = u32> + '_ {
        self.siblings()
            .filter(|sibling| !sibling.order.complete() || sibling.partial)
            .map(|sibling| sibling.order.container)
            .chain(self.paged().then_some(self.container))
    }

    /// A run of keys a directory entry files: held from now on, but where the list filed or
    /// retired a run at its first since it was written, which is the one it holds.
    pub fn keyed(&mut self, first: Id, len: u32, parent: Option<Id>) {
        let Some(runs) = self.runs() else {
            return;
        };
        let kept = runs
            .unfiled
            .below(&first)
            .is_some_and(|(held, _)| held == first)
            || runs
                .retired
                .below(&first)
                .is_some_and(|(held, ())| held == first);
        if !kept {
            runs.keys.insert(first, (len, parent));
        }
    }

    /// Read every view page not read yet: a whole-value read renders every item.
    pub fn read(&mut self, nodes: &dyn super::store::Nodes) -> Result<(), Error> {
        for slot in 0..self.lists.len() {
            let sibling = &mut self.lists[slot];
            if sibling.partial {
                sibling.view.read(nodes)?;
                sibling.partial = false;
            }
        }
        Ok(())
    }

    /// Read in what `miss` names in the order of page container `container`
    /// ([`Order::reach`]).
    pub fn reach(
        &mut self,
        container: u32,
        nodes: &dyn super::store::Nodes,
        miss: &Miss,
    ) -> Result<(), Error> {
        for slot in 0..self.lists.len() {
            let sibling = &mut self.lists[slot];
            if sibling.order.container == container {
                let source: &dyn super::store::Nodes = match &sibling.pages {
                    Some(pages) => &**pages,
                    None => nodes,
                };
                sibling.order.reach(source, miss)?;
                if sibling.order.complete() {
                    sibling.pages = None;
                }
                return Ok(());
            }
        }
        Err(Error::mismatch("an order the list does not hold"))
    }

    /// Before a persist that retires `keys`: [`Order::reach_rows`] on every order read in part.
    pub fn reach_rows(
        &mut self,
        nodes: &dyn super::store::Nodes,
        keys: &[super::store::Key],
    ) -> Result<(), Error> {
        for slot in 0..self.lists.len() {
            // An entry's pages are no rows a checkpoint retires.
            if !self.lists[slot].order.complete() && self.lists[slot].pages.is_none() {
                self.lists[slot].order.reach_rows(nodes, keys)?;
            }
        }
        Ok(())
    }

    /// [`Order::file`], for every sibling list whose pages are rows.
    pub fn file(&self, nodes: &mut dyn super::store::Nodes) -> Result<(), Error> {
        for sibling in self.siblings().filter(|sibling| !sibling.inline) {
            sibling.order.file(nodes)?;
        }
        Ok(())
    }

    /// Each sibling list holding overrides or own-authored-delete marks: its page container and
    /// them.
    pub fn lists(&self) -> impl Iterator<Item = (u32, (&Held<Override>, &Held<Mark>))> {
        self.history()
            .filter(|sibling| !sibling.overrides.is_empty() || !sibling.marks.is_empty())
            .map(|sibling| {
                (
                    sibling.order.container,
                    (&sibling.overrides, &sibling.marks),
                )
            })
    }

    /// Each item `parent` holds, in order, read without building a list of them.
    pub fn each(&self, parent: Option<Id>, each: &mut dyn FnMut(Id)) {
        if let Some(sibling) = self.list(parent) {
            sibling.view.each(&mut |leaf| {
                if let Some(id) = Id::decode(leaf.key()) {
                    each(id);
                }
            });
        }
    }

    /// How many items list `parent` renders.
    #[must_use]
    pub fn count(&self, parent: Option<Id>) -> usize {
        self.list(parent).map_or(0, |sibling| {
            usize::try_from(sibling.view.leaves()).unwrap_or_default()
        })
    }

    /// The items list `parent` renders, in order.
    #[must_use]
    pub fn items(&self, parent: Option<Id>) -> Vec<Id> {
        self.list(parent).map_or_else(Vec::new, |sibling| {
            let mut out = Vec::with_capacity(self.count(parent));
            sibling
                .view
                .each(&mut |leaf| out.extend(Id::decode(leaf.key())));
            out
        })
    }
}

/// What `outcome` found: none when it found nothing, but a page not read yet, which its owner
/// reads before it asks again.
fn found<T>(outcome: Result<T, Error>) -> Result<Option<T>, Error> {
    match outcome {
        Ok(found) => Ok(Some(found)),
        Err(unreached @ Error::Unreached(..)) => Err(unreached),
        Err(_) => Ok(None),
    }
}

/// What a placement places: fresh items' values, or an existing item, with the leaf it rendered
/// where a move took it, which renders it unchanged where it lands.
enum Arrival<'a> {
    Values(&'a [Value]),
    Item(Id, Option<&'a Value>, Option<Leaf>),
}
