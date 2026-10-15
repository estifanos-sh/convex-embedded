//! A sequence container's order tree (architecture v2 §3.1): every placement, live and
//! tombstoned, in the shared order, held as a counted B-tree of runs in pre-order of the origin
//! tree. Sibling order is the sequence itself: a canonical insert goes right after its visible
//! left, which is where a newest child sits, and a purge removes a run in place, so its children
//! keep the slot inherited keys kept for them. Every node is a versioned row at its position; a
//! write path-copies the nodes it changes and pushes a lazy tag down only along that path.

use std::rc::Rc;

use crate::error::Error;
use crate::id::Id;

use super::run::Run;
use super::store::{Key, Nodes, Page, Position, Tree};
use super::summary::{Lazy, Summary};

/// Runs a leaf holds, and entries a branch holds, before it splits.
pub const CAP: usize = 32;

#[derive(Clone)]
pub struct OrderPage {
    pub position: Position,
    /// The parent node's position, which the head's upward walks follow.
    pub parent: Option<Position>,
    pub body: Body,
}

#[derive(Clone)]
pub enum Body {
    Leaf(Vec<Run>),
    Branch(Vec<Child>),
}

/// A child as its parent names it: its exact key, its summary and the tags pending over it.
#[derive(Clone, Debug)]
pub struct Child {
    pub key: Key,
    pub summary: Summary,
    pub lazy: Lazy,
}

/// One item where it stands: the items and visible items before it, its run with every tag over
/// it applied, and its offset in the run.
#[derive(Clone, Debug)]
pub struct Spot {
    pub total: u64,
    pub visible: u64,
    pub run: Run,
    pub offset: u32,
}

impl Spot {
    #[must_use]
    pub fn id(&self) -> Id {
        self.run.first.add(self.offset)
    }

    #[must_use]
    pub const fn depth(&self) -> u32 {
        self.run.depth + self.offset
    }

    /// The tag that placed the item.
    #[must_use]
    pub const fn tag(&self) -> super::tag::Tag {
        self.run.tag(self.offset)
    }

    /// The item's parent: its run's parent for the first item, the item before it otherwise.
    #[must_use]
    pub fn parent(&self) -> Option<Id> {
        if self.offset == 0 {
            self.run.parent
        } else {
            Some(self.run.first.add(self.offset - 1))
        }
    }
}

/// What a write does over a range of positions.
pub enum Act<'f> {
    /// Place runs before the position.
    Insert(Vec<Run>),
    /// Leave a tag over the range: on the covering nodes, materialized only at its ends.
    Lazy(Lazy),
    /// Change every run of the range, its ends split off.
    Update(&'f mut dyn FnMut(&mut Run)),
    Remove,
}

/// One container's order tree, by its top.
#[derive(Clone, Debug, Default)]
pub struct Order {
    pub container: u32,
    pub top: Option<Child>,
}

fn anchor(id: &Id) -> Rc<[u8]> {
    Rc::from(&id.bytes()[..])
}

fn read(nodes: &dyn Nodes, key: &Key) -> Result<Rc<Page>, Error> {
    nodes.read(key)
}

/// Push `lazy` one level down into a page's body.
fn push(body: &mut Body, lazy: &Lazy) {
    if lazy.empty() {
        return;
    }
    match body {
        Body::Leaf(runs) => {
            for run in runs {
                lazy.apply(run);
            }
        }
        Body::Branch(children) => {
            for child in children {
                child.lazy.absorb(lazy);
                child.summary = child.summary.under(lazy);
            }
        }
    }
}

/// The order page at `key`, owned by a writer about to replace it.
fn owned(nodes: &mut dyn Nodes, key: &Key) -> Result<OrderPage, Error> {
    match Page::owned(nodes.take(key)?) {
        Page::Order(page) => Ok(page),
        Page::View(_) => Err(Error::mismatch("an order key names a view page")),
    }
}

/// `items` cut into the balanced chunks `chunks` names, moved.
fn parts<T>(items: Vec<T>) -> Vec<Vec<T>> {
    let bounds = chunks(items.len());
    if bounds.len() == 1 {
        return vec![items];
    }
    let mut rest = items;
    let mut out = Vec::with_capacity(bounds.len());
    for &(start, _) in bounds.iter().rev() {
        out.push(rest.split_off(start));
    }
    out.reverse();
    out
}

fn hides(lazy: &Lazy) -> bool {
    lazy.delete.is_some() || lazy.retract.is_some()
}

/// Ensure a run starts at `at` (relative to the leaf); answers that run's index.
fn cut(runs: &mut Vec<Run>, at: u64) -> usize {
    let mut start = 0u64;
    for index in 0..runs.len() {
        let len = u64::from(runs[index].len);
        if at == start {
            return index;
        }
        if at < start + len {
            let offset = u32::try_from(at - start).unwrap_or(u32::MAX);
            let tail = runs[index].split(offset);
            runs.insert(index + 1, tail);
            return index + 1;
        }
        start += len;
    }
    runs.len()
}

fn join(runs: &mut Vec<Run>) {
    let mut index = 0;
    while index + 1 < runs.len() {
        if runs[index].joins(&runs[index + 1]) {
            let next = runs.remove(index + 1);
            runs[index].absorb(&next);
        } else {
            index += 1;
        }
    }
}

/// Balanced chunks of at most `CAP` (one chunk when it fits).
fn chunks(len: usize) -> Vec<(usize, usize)> {
    let count = len.div_ceil(CAP).max(1);
    let mut out = Vec::with_capacity(count);
    let mut start = 0;
    for chunk in 0..count {
        let end = len * (chunk + 1) / count;
        out.push((start, end));
        start = end;
    }
    out
}

impl Order {
    #[must_use]
    pub const fn new(container: u32) -> Self {
        Self {
            container,
            top: None,
        }
    }

    #[must_use]
    pub fn total(&self) -> u64 {
        self.top.as_ref().map_or(0, |top| top.summary.total)
    }

    #[must_use]
    pub fn visible(&self) -> u64 {
        self.top.as_ref().map_or(0, |top| top.summary.visible)
    }

    fn position(&self, level: u8, anchor: Rc<[u8]>) -> Position {
        Position {
            tree: Tree::Order,
            container: self.container,
            level,
            anchor,
        }
    }

    /// The item at `total`.
    pub fn seek(&self, nodes: &dyn Nodes, total: u64) -> Result<Option<Spot>, Error> {
        let Some(top) = &self.top else {
            return Ok(None);
        };
        if total >= top.summary.total {
            return Ok(None);
        }
        let mut lazy = top.lazy;
        let mut key = top.key.clone();
        let mut left = total;
        let mut visible = 0u64;
        loop {
            let page = read(nodes, &key)?;
            match &page.order()?.body {
                Body::Branch(children) => {
                    let mut found = None;
                    for child in children {
                        if left < child.summary.total {
                            found = Some(child);
                            break;
                        }
                        left -= child.summary.total;
                        if !hides(&lazy) {
                            visible += child.summary.under(&lazy).visible;
                        }
                    }
                    let child = found
                        .ok_or_else(|| Error::mismatch("an order branch short of its count"))?;
                    lazy.absorb(&child.lazy);
                    key = child.key.clone();
                }
                Body::Leaf(runs) => {
                    for run in runs {
                        let len = u64::from(run.len);
                        if left < len {
                            let mut run = run.clone();
                            lazy.apply(&mut run);
                            if run.visible() {
                                visible += left;
                            }
                            return Ok(Some(Spot {
                                total,
                                visible,
                                run,
                                offset: u32::try_from(left).unwrap_or(u32::MAX),
                            }));
                        }
                        left -= len;
                        if run.visible() && !hides(&lazy) {
                            visible += len;
                        }
                    }
                    return Err(Error::mismatch("an order leaf short of its count"));
                }
            }
        }
    }

    /// The `rank`-th visible item.
    pub fn seek_visible(&self, nodes: &dyn Nodes, rank: u64) -> Result<Option<Spot>, Error> {
        let Some(top) = &self.top else {
            return Ok(None);
        };
        if rank >= top.summary.visible {
            return Ok(None);
        }
        let mut lazy = top.lazy;
        let mut key = top.key.clone();
        let mut left = rank;
        let mut total = 0u64;
        loop {
            let page = read(nodes, &key)?;
            match &page.order()?.body {
                Body::Branch(children) => {
                    let mut found = None;
                    for child in children {
                        let visible = child.summary.under(&lazy).visible;
                        if left < visible {
                            found = Some(child);
                            break;
                        }
                        left -= visible;
                        total += child.summary.total;
                    }
                    let child = found.ok_or_else(|| {
                        Error::mismatch("an order branch short of its visible count")
                    })?;
                    lazy.absorb(&child.lazy);
                    key = child.key.clone();
                }
                Body::Leaf(runs) => {
                    for run in runs {
                        let len = u64::from(run.len);
                        if run.visible() && !hides(&lazy) {
                            if left < len {
                                let mut run = run.clone();
                                lazy.apply(&mut run);
                                return Ok(Some(Spot {
                                    total: total + left,
                                    visible: rank,
                                    run,
                                    offset: u32::try_from(left).unwrap_or(u32::MAX),
                                }));
                            }
                            left -= len;
                        }
                        total += len;
                    }
                    return Err(Error::mismatch("an order leaf short of its visible count"));
                }
            }
        }
    }

    /// Visible items before position `total`.
    pub fn visible_before(&self, nodes: &dyn Nodes, total: u64) -> Result<u64, Error> {
        Ok(match self.seek(nodes, total)? {
            Some(spot) => spot.visible,
            None => self.visible(),
        })
    }

    /// Where `id` stands, through the id index and the head's upward walk.
    pub fn locate(&self, nodes: &dyn Nodes, id: &Id) -> Result<Option<Spot>, Error> {
        let Some(top) = &self.top else {
            return Ok(None);
        };
        let Some(leaf) = nodes.piece(self.container, id)? else {
            return Ok(None);
        };
        let key = nodes
            .current(&leaf)?
            .ok_or_else(|| Error::mismatch("an indexed order leaf the store does not hold"))?;
        let page = read(nodes, &key)?;
        let page = page.order()?;
        let Body::Leaf(runs) = &page.body else {
            return Err(Error::mismatch("the id index names an order branch"));
        };
        let mut total = 0u64;
        let mut visible = 0u64;
        let mut found = None;
        for run in runs {
            if let Some(offset) = run.offset(id) {
                found = Some((run.clone(), offset));
                break;
            }
            total += u64::from(run.len);
            if run.visible() {
                visible += u64::from(run.len);
            }
        }
        let (mut run, offset) =
            found.ok_or_else(|| Error::mismatch("an indexed id its order leaf does not hold"))?;
        total += u64::from(offset);
        if run.visible() {
            visible += u64::from(offset);
        }
        let mut lazy = Lazy::default();
        let mut position = page.position.clone();
        let mut parent = page.parent.clone();
        while let Some(at) = &parent {
            let key = nodes
                .current(at)?
                .ok_or_else(|| Error::mismatch("an order parent the store does not hold"))?;
            let page = read(nodes, &key)?;
            let page = page.order()?;
            let Body::Branch(children) = &page.body else {
                return Err(Error::mismatch("an order parent that is a leaf"));
            };
            let mut before = Summary::EMPTY;
            let mut entry = None;
            for child in children {
                if child.key.position == position {
                    entry = Some(child);
                    break;
                }
                before.add(&child.summary);
            }
            let entry = entry
                .ok_or_else(|| Error::mismatch("an order parent that does not name its child"))?;
            if hides(&entry.lazy) {
                visible = 0;
            }
            lazy.absorb(&entry.lazy);
            total += before.total;
            visible += before.visible;
            position = page.position.clone();
            parent.clone_from(&page.parent);
        }
        if position != top.key.position {
            return Err(Error::mismatch("an upward walk that ends off the top"));
        }
        if hides(&top.lazy) {
            visible = 0;
        }
        lazy.absorb(&top.lazy);
        lazy.apply(&mut run);
        Ok(Some(Spot {
            total,
            visible,
            run,
            offset,
        }))
    }

    /// The first position in `from..to` whose run `hit` accepts, descending only into subtrees
    /// whose summary `test` accepts. With `starts`, a run the range enters in its middle is
    /// passed over.
    pub fn find(
        &self,
        nodes: &dyn Nodes,
        from: u64,
        to: u64,
        test: &dyn Fn(&Summary) -> bool,
        hit: &dyn Fn(&Run) -> bool,
        starts: bool,
    ) -> Result<Option<u64>, Error> {
        let Some(top) = &self.top else {
            return Ok(None);
        };
        let to = to.min(top.summary.total);
        if from >= to || !test(&top.summary) {
            return Ok(None);
        }
        Self::search(nodes, top, &Lazy::default(), 0, from, to, test, hit, starts)
    }

    #[expect(clippy::too_many_arguments, reason = "one recursive descent")]
    fn search(
        nodes: &dyn Nodes,
        child: &Child,
        outer: &Lazy,
        start: u64,
        from: u64,
        to: u64,
        test: &dyn Fn(&Summary) -> bool,
        hit: &dyn Fn(&Run) -> bool,
        starts: bool,
    ) -> Result<Option<u64>, Error> {
        let mut lazy = child.lazy;
        lazy.absorb(outer);
        let page = read(nodes, &child.key)?;
        let mut at = start;
        match &page.order()?.body {
            Body::Branch(children) => {
                for entry in children {
                    let end = at + entry.summary.total;
                    if end > from && at < to && test(&entry.summary.under(&lazy)) {
                        if let Some(found) =
                            Self::search(nodes, entry, &lazy, at, from, to, test, hit, starts)?
                        {
                            return Ok(Some(found));
                        }
                    }
                    at = end;
                    if at >= to {
                        break;
                    }
                }
            }
            Body::Leaf(runs) => {
                for run in runs {
                    let end = at + u64::from(run.len);
                    if end > from && at < to && !(starts && at < from) {
                        let found = if lazy.empty() {
                            hit(run)
                        } else {
                            let mut run = run.clone();
                            lazy.apply(&mut run);
                            hit(&run)
                        };
                        if found {
                            return Ok(Some(at.max(from)));
                        }
                    }
                    at = end;
                    if at >= to {
                        break;
                    }
                }
            }
        }
        Ok(None)
    }

    /// The end of the subtree of the item at `spot`: the first run that starts after it no
    /// deeper than it.
    pub fn end(&self, nodes: &dyn Nodes, spot: &Spot) -> Result<u64, Error> {
        let depth = spot.depth();
        Ok(self
            .find(
                nodes,
                spot.total + 1,
                self.total(),
                &|summary| summary.depth <= depth,
                &|run| run.depth <= depth,
                true,
            )?
            .unwrap_or_else(|| self.total()))
    }

    /// The first position at or after `from` that no drop took out (FIX 2's read-through).
    pub fn undropped(&self, nodes: &dyn Nodes, from: u64) -> Result<u64, Error> {
        Ok(self
            .find(
                nodes,
                from,
                self.total(),
                &|summary| summary.undropped > 0,
                &|run| run.dropped.is_none(),
                false,
            )?
            .unwrap_or_else(|| self.total()))
    }

    pub fn insert(&mut self, nodes: &mut dyn Nodes, at: u64, runs: Vec<Run>) -> Result<(), Error> {
        self.act(nodes, at, at, &mut Act::Insert(runs))
    }

    pub fn tag(
        &mut self,
        nodes: &mut dyn Nodes,
        from: u64,
        to: u64,
        lazy: Lazy,
    ) -> Result<(), Error> {
        self.act(nodes, from, to, &mut Act::Lazy(lazy))
    }

    pub fn update(
        &mut self,
        nodes: &mut dyn Nodes,
        from: u64,
        to: u64,
        change: &mut dyn FnMut(&mut Run),
    ) -> Result<(), Error> {
        self.act(nodes, from, to, &mut Act::Update(change))
    }

    pub fn remove(&mut self, nodes: &mut dyn Nodes, from: u64, to: u64) -> Result<(), Error> {
        self.act(nodes, from, to, &mut Act::Remove)
    }

    fn act(
        &mut self,
        nodes: &mut dyn Nodes,
        from: u64,
        to: u64,
        act: &mut Act<'_>,
    ) -> Result<(), Error> {
        let Some(top) = self.top.clone() else {
            if let Act::Insert(runs) = act {
                let runs = std::mem::take(runs);
                if !runs.is_empty() {
                    let out = self.leaves(nodes, None, None, runs, &[])?;
                    self.grow(nodes, out)?;
                }
            }
            return Ok(());
        };
        if let Act::Lazy(lazy) = act {
            if from == 0 && to >= top.summary.total {
                let mut top = top;
                top.lazy.absorb(lazy);
                top.summary = top.summary.under(lazy);
                self.top = Some(top);
                return Ok(());
            }
        }
        if from >= to && !matches!(act, Act::Insert(_)) {
            return Ok(());
        }
        let out = self.visit(nodes, &top, from, to, act, None)?;
        self.grow(nodes, out)
    }

    /// Make `out`, what replaced the top, the tree's top: a new branch over several, and the
    /// lone child of a branch top in its place.
    fn grow(&mut self, nodes: &mut dyn Nodes, mut out: Vec<Child>) -> Result<(), Error> {
        loop {
            match out.len() {
                0 => {
                    self.top = None;
                    return Ok(());
                }
                1 => break,
                _ => out = self.branches(nodes, None, None, out)?,
            }
        }
        let mut top = out.remove(0);
        loop {
            let page = read(nodes, &top.key)?;
            let page = page.order()?;
            match &page.body {
                Body::Branch(children) if children.len() == 1 => {
                    let mut child = children[0].clone();
                    child.lazy.absorb(&top.lazy);
                    child.summary = child.summary.under(&top.lazy);
                    nodes.take(&top.key)?;
                    child.key = Self::reparent(nodes, &child.key, None)?;
                    top = child;
                }
                _ => break,
            }
        }
        if read(nodes, &top.key)?.order()?.parent.is_some() {
            top.key = Self::reparent(nodes, &top.key, None)?;
        }
        self.top = Some(top);
        Ok(())
    }

    fn reparent(nodes: &mut dyn Nodes, key: &Key, parent: Option<&Position>) -> Result<Key, Error> {
        if read(nodes, key)?.order()?.parent.as_ref() == parent {
            return Ok(key.clone());
        }
        let mut page = owned(nodes, key)?;
        page.parent = parent.cloned();
        nodes.write(Page::Order(page))
    }

    fn visit(
        &self,
        nodes: &mut dyn Nodes,
        child: &Child,
        from: u64,
        to: u64,
        act: &mut Act<'_>,
        parent: Option<&Position>,
    ) -> Result<Vec<Child>, Error> {
        let OrderPage {
            position, mut body, ..
        } = owned(nodes, &child.key)?;
        push(&mut body, &child.lazy);
        match body {
            Body::Leaf(mut runs) => {
                let mut inserted: Vec<(Id, u32)> = Vec::new();
                let mut removed: Vec<(Id, u32)> = Vec::new();
                match act {
                    Act::Insert(new) => {
                        let at = cut(&mut runs, from);
                        inserted.extend(new.iter().map(|run| (run.first, run.len)));
                        let new = std::mem::take(new);
                        runs.splice(at..at, new);
                    }
                    Act::Lazy(lazy) => {
                        let start = cut(&mut runs, from);
                        let end = cut(&mut runs, to);
                        for run in &mut runs[start..end] {
                            lazy.apply(run);
                        }
                    }
                    Act::Update(change) => {
                        let start = cut(&mut runs, from);
                        let end = cut(&mut runs, to);
                        for run in &mut runs[start..end] {
                            change(run);
                        }
                    }
                    Act::Remove => {
                        let start = cut(&mut runs, from);
                        let end = cut(&mut runs, to);
                        removed.extend(runs.drain(start..end).map(|run| (run.first, run.len)));
                    }
                }
                join(&mut runs);
                for (first, len) in removed {
                    nodes.unindex(self.container, first, len)?;
                }
                self.leaves(nodes, Some(&position), parent, runs, &inserted)
            }
            Body::Branch(mut children) => {
                let total: u64 = children.iter().map(|child| child.summary.total).sum();
                let last = children.len().saturating_sub(1);
                let mut at = 0u64;
                let mut index = 0;
                while index < children.len() {
                    let end = at + children[index].summary.total;
                    let inside = match act {
                        Act::Insert(_) => {
                            (from >= at && from < end) || (from == total && index == last)
                        }
                        _ => end > from && at < to,
                    };
                    if !inside {
                        index += 1;
                    } else if let (Act::Lazy(lazy), true) = (&*act, from <= at && end <= to) {
                        let entry = &mut children[index];
                        entry.lazy.absorb(lazy);
                        entry.summary = entry.summary.under(lazy);
                        index += 1;
                    } else {
                        let low = from.max(at) - at;
                        let high = to.min(end).max(from.max(at)) - at;
                        let out =
                            self.visit(nodes, &children[index], low, high, act, Some(&position))?;
                        let count = out.len();
                        children.splice(index..=index, out);
                        index += count;
                    }
                    at = end;
                    if matches!(act, Act::Insert(_)) && at > from {
                        break;
                    }
                }
                self.branches(nodes, Some(&position), parent, children)
            }
        }
    }

    /// Write `runs` as one leaf, or as several when they outgrow one, keeping `position` on the
    /// one that still holds its anchor.
    fn leaves(
        &self,
        nodes: &mut dyn Nodes,
        position: Option<&Position>,
        parent: Option<&Position>,
        runs: Vec<Run>,
        inserted: &[(Id, u32)],
    ) -> Result<Vec<Child>, Error> {
        if runs.is_empty() {
            return Ok(Vec::new());
        }
        let anchor_id = position.and_then(|position| Id::decode(&position.anchor));
        let mut out = Vec::new();
        for part in parts(runs) {
            let keeps = anchor_id
                .is_some_and(|anchor_id| part.iter().any(|run| run.offset(&anchor_id).is_some()));
            let at = match (keeps, position) {
                (true, Some(position)) => position.clone(),
                _ => self.position(0, anchor(&part[0].first)),
            };
            let mut summary = Summary::EMPTY;
            for run in &part {
                summary.add(&Summary::of(run));
                let fresh = inserted.iter().any(|(first, len)| {
                    run.first.writer == first.writer
                        && run.first.clock < first.clock + u64::from(*len)
                        && first.clock < run.first.clock + u64::from(run.len)
                });
                if !keeps || fresh {
                    nodes.index(self.container, run.first, run.len, &at)?;
                }
            }
            let key = nodes.write(Page::Order(OrderPage {
                position: at,
                parent: parent.cloned(),
                body: Body::Leaf(part),
            }))?;
            out.push(Child {
                key,
                summary,
                lazy: Lazy::default(),
            });
        }
        Ok(out)
    }

    /// Write `children` as one branch, or several, keeping `position` on the one that still
    /// names its anchor's child; a branch at a new position takes its children as its own.
    fn branches(
        &self,
        nodes: &mut dyn Nodes,
        position: Option<&Position>,
        parent: Option<&Position>,
        children: Vec<Child>,
    ) -> Result<Vec<Child>, Error> {
        if children.is_empty() {
            return Ok(Vec::new());
        }
        let level = children[0].key.position.level + 1;
        let mut out = Vec::new();
        for mut part in parts(children) {
            let keeps = position.is_some_and(|position| {
                part.iter()
                    .any(|child| child.key.position.anchor == position.anchor)
            });
            let at = match (keeps, position) {
                (true, Some(position)) => position.clone(),
                _ => self.position(level, Rc::clone(&part[0].key.position.anchor)),
            };
            if !keeps {
                for child in &mut part {
                    child.key = Self::reparent(nodes, &child.key, Some(&at))?;
                }
            }
            let summary = Summary::sum(part.iter().map(|child| &child.summary));
            let key = nodes.write(Page::Order(OrderPage {
                position: at,
                parent: parent.cloned(),
                body: Body::Branch(part),
            }))?;
            out.push(Child {
                key,
                summary,
                lazy: Lazy::default(),
            });
        }
        Ok(out)
    }

    /// Every run in order, each with the tags over it applied: a whole-tree walk, for a
    /// snapshot, a reload or a harness's check.
    pub fn runs(&self, nodes: &dyn Nodes) -> Result<Vec<Run>, Error> {
        let mut out = Vec::new();
        if let Some(top) = &self.top {
            Self::collect(nodes, top, &Lazy::default(), &mut out)?;
        }
        Ok(out)
    }

    fn collect(
        nodes: &dyn Nodes,
        child: &Child,
        outer: &Lazy,
        out: &mut Vec<Run>,
    ) -> Result<(), Error> {
        let mut lazy = child.lazy;
        lazy.absorb(outer);
        let page = read(nodes, &child.key)?;
        match &page.order()?.body {
            Body::Branch(children) => {
                for entry in children {
                    Self::collect(nodes, entry, &lazy, out)?;
                }
            }
            Body::Leaf(runs) => {
                for run in runs {
                    let mut run = run.clone();
                    lazy.apply(&mut run);
                    out.push(run);
                }
            }
        }
        Ok(())
    }

    /// Every node of this version with its key, top first: what a whole-version read loads.
    pub fn nodes(&self, nodes: &dyn Nodes, out: &mut Vec<(Key, Rc<Page>)>) -> Result<(), Error> {
        let mut stack: Vec<Key> = self.top.iter().map(|top| top.key.clone()).collect();
        while let Some(key) = stack.pop() {
            let page = read(nodes, &key)?;
            if let Body::Branch(children) = &page.order()?.body {
                stack.extend(children.iter().map(|child| child.key.clone()));
            }
            out.push((key, page));
        }
        Ok(())
    }
}

impl OrderPage {
    /// `position opt(parent) (0x00 count run* | 0x01 count (key summary lazy)*)`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = value::Writer::new();
        self.position.write(&mut out);
        out.option(self.parent.as_ref(), &mut |out, parent| parent.write(out));
        match &self.body {
            Body::Leaf(runs) => {
                out.byte(0);
                out.count(runs.len());
                for run in runs {
                    run.write(&mut out);
                }
            }
            Body::Branch(children) => {
                out.byte(1);
                out.count(children.len());
                for child in children {
                    child.key.write(&mut out);
                    child.summary.write(&mut out);
                    child.lazy.write(&mut out);
                }
            }
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, value::Refusal> {
        let mut reader = value::Reader::new(bytes);
        let position = Position::read(&mut reader)?;
        let parent = reader.option(&mut |reader| Position::read(reader))?;
        let body = if reader.tag(2)? == 0 {
            let count = reader.count()?;
            let mut runs = Vec::with_capacity(count.min(CAP * 2));
            for _ in 0..count {
                runs.push(Run::read(&mut reader)?);
            }
            Body::Leaf(runs)
        } else {
            let count = reader.count()?;
            let mut children = Vec::with_capacity(count.min(CAP * 2));
            for _ in 0..count {
                children.push(Child {
                    key: Key::read(&mut reader)?,
                    summary: Summary::read(&mut reader)?,
                    lazy: Lazy::read(&mut reader)?,
                });
            }
            Body::Branch(children)
        };
        reader.finish()?;
        Ok(Self {
            position,
            parent,
            body,
        })
    }
}
