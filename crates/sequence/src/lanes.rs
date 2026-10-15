//! One writer's branch of a field, sequence by sequence (protocol §1, §4.4): each text and each list
//! of a list or tree is a lane, the walker's log of its events. Another writer's entry is its
//! canonical ops, in seq order on the prefix before it; the writer's own entry is its record as
//! authored, at the base it stood on, then the sequencer's fixups at the merged frontier.
//!
//! `integrate` folds a record into a state through those lanes, by visible rank: the device's view
//! (`canonical(S)` and its own records past `S`) and the deployment's head alike. The walker
//! places what it inserts (`FugueMax`) and drops what was already deleted; the sequencer then
//! applies the laws a position cannot: a moved item renders at its latest placement, a retracted
//! item never renders again, and (at the head only) a tree move the cycle law refuses goes back.
//! Its repairs are walker events of their own: canonical fixups at the head, and in a view
//! deletes kept with the record authored on it (`Fix`), so every later replay stands where the
//! record did.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use value::Value;

use crate::error::Error;
use crate::graph::Lv;
use crate::id::{Id, Writer};
use crate::log::{Edit as Event, Log};
use crate::op::{Canon, Change, Edit, Op, Path, Step};
use crate::schema::Kind;
use crate::state::{Container, State};
use crate::walker::{Length, Out, Walker};

/// What a lane's event inserts: a scalar and its character, or a placement of an item.
#[derive(Clone, Debug)]
pub struct Atom {
    pub id: Id,
    pub ch: char,
}

/// A view's repair kept with the record authored on it: the placement at `pos` of one list taken
/// out once the own record numbered `after` was folded into the view.
#[derive(Clone, Debug, PartialEq)]
pub struct Fix {
    pub after: u64,
    pub path: Path,
    pub parent: Option<Id>,
    pub pos: u32,
    pub retract: bool,
}

/// A replica's record as authored: what its own branch replays at its base.
#[derive(Clone, Debug)]
pub struct Own {
    pub counter: u64,
    pub base: u64,
    pub clock: u64,
    pub writer: Writer,
    pub edits: Vec<Edit>,
    pub fixes: Vec<Fix>,
    /// A text's Head edits in the v2 record form, which its writer's branch places as its own.
    pub resolved: Vec<crate::v2::Edit>,
}

/// A canonical entry as a branch reads it: its ops, the record a Head entry was written for
/// (`head_of`), and the record as its branch replays it: a merged record as authored, or a Head
/// as the deployment wrote it. Either is the branch's own when it is its writer's record.
#[derive(Clone, Debug)]
pub struct Row {
    pub seq: u64,
    pub writer: Writer,
    pub counter: u64,
    pub head_of: Option<(Writer, u64)>,
    pub ops: Vec<Canon>,
    pub own: Option<Own>,
}

impl Row {
    /// Whether the entry is `writer`'s record: merged as authored, or the Head written for it.
    #[must_use]
    pub fn of(&self, writer: Writer) -> bool {
        self.writer == writer || self.head_of.is_some_and(|(of, _)| of == writer)
    }
}

type Key = (Vec<u8>, Option<Id>);

struct Lane {
    log: Log<Atom>,
    /// The visible length at the branch's floor: the placeholder every event stands past.
    root: u32,
    frontier: Vec<Lv>,
    /// The canonical frontier after each seq that touched the lane.
    after: Vec<(u64, Vec<Lv>)>,
    /// Each own record's last event: its seq (none past the view), counter, and event.
    own: Vec<(Option<u64>, u64, Lv)>,
    walker: Option<Walker>,
}

impl Lane {
    fn push(&mut self, parents: &[Lv], event: Event<Atom>) -> Lv {
        let len = event.len();
        let start = self.log.push(parents, event);
        start + len - 1
    }

    fn at_seq(&self, seq: u64) -> Vec<Lv> {
        let at = self.after.partition_point(|(held, _)| *held <= seq);
        at.checked_sub(1)
            .map_or_else(Vec::new, |at| self.after[at].1.clone())
    }

    /// `canonical(base)` and the own records past it (through counter `upto`).
    fn version(&self, base: u64, upto: Option<u64>) -> Vec<Lv> {
        let mut heads = self.at_seq(base);
        for (seq, counter, last) in &self.own {
            if seq.is_none_or(|seq| seq > base) && upto.is_none_or(|upto| *counter <= upto) {
                heads.push(*last);
            }
        }
        self.log.history().dominators(&heads)
    }

    fn join(&mut self, last: Lv) {
        let mut heads = self.frontier.clone();
        heads.push(last);
        self.frontier = self.log.history().dominators(&heads);
    }
}

/// The record a fold is following: its base, and each lane's last event so far.
struct Cursor {
    base: u64,
    last: BTreeMap<Key, Lv>,
    edited: BTreeSet<Key>,
}

/// What a record's moves and retractions leave for the sequencer to settle.
/// Where a moved item stood: its list and the item before it.
type Left = Option<(Option<Id>, Option<Id>)>;

/// One of the sequencer's repairs, applied and emitted.
type Put<'a> = &'a mut dyn FnMut(&mut State, Canon, &mut Vec<Canon>) -> Result<(), Error>;

#[derive(Default)]
struct Settle {
    /// Items it moved, with the place each left.
    moved: Vec<(Path, Id, Left)>,
    placed: Vec<(Path, Id)>,
    retracted: Vec<(Path, Id)>,
}

/// The lane events of one edit, in order: its lane's parent and the event.
fn events(edit: &Edit, clock: &mut u64, writer: Writer) -> Vec<(Option<Id>, Event<Atom>)> {
    let mint = |clock: &mut u64| {
        let id = Id {
            writer,
            clock: *clock,
        };
        *clock += 1;
        id
    };
    match &edit.change {
        Change::Insert { rank, text } => vec![(
            None,
            Event::Insert {
                pos: *rank,
                content: text
                    .chars()
                    .map(|ch| Atom {
                        id: mint(clock),
                        ch,
                    })
                    .collect(),
            },
        )],
        Change::Delete { rank, len } => vec![(None, delete(*rank, *len))],
        Change::Place {
            parent,
            rank,
            values,
        } => vec![(
            *parent,
            Event::Insert {
                pos: *rank,
                content: values
                    .iter()
                    .map(|_| Atom {
                        id: mint(clock),
                        ch: '\0',
                    })
                    .collect(),
            },
        )],
        Change::Retract { parent, rank, .. } => vec![(*parent, delete(*rank, 1))],
        Change::Move {
            from,
            at,
            to,
            rank,
            id,
        } => vec![
            (*from, delete(*at, 1)),
            (
                *to,
                Event::Insert {
                    pos: *rank,
                    content: vec![Atom { id: *id, ch: '\0' }],
                },
            ),
        ],
        _ => Vec::new(),
    }
}

const fn delete(pos: u32, len: u32) -> Event<Atom> {
    Event::Delete {
        pos,
        len,
        forward: true,
        content: Vec::new(),
    }
}

/// A canonical op's lane event, when it is one.
fn event_of(canon: &Canon) -> Option<(Option<Id>, Event<Atom>)> {
    match &canon.op {
        Op::Insert {
            rank, first, text, ..
        } => Some((
            None,
            Event::Insert {
                pos: *rank,
                content: text
                    .chars()
                    .zip(0u32..)
                    .map(|(ch, offset)| Atom {
                        id: first.add(offset),
                        ch,
                    })
                    .collect(),
            },
        )),
        Op::Delete { rank, len, .. } => Some((None, delete(*rank, *len))),
        Op::Place {
            parent,
            rank,
            items,
            ..
        } => Some((
            *parent,
            Event::Insert {
                pos: *rank,
                content: items
                    .iter()
                    .map(|(id, _)| Atom { id: *id, ch: '\0' })
                    .collect(),
            },
        )),
        Op::Unplace {
            parent, rank, len, ..
        } => Some((*parent, delete(*rank, *len))),
        _ => None,
    }
}

pub struct Lanes<'p> {
    /// `canonical(floor − 1)`: every lane's placeholder.
    pinned: Cow<'p, State>,
    writer: Writer,
    held: BTreeMap<Key, Lane>,
    /// Events read into lanes, for the cost report.
    pub events: u64,
}

impl<'p> Lanes<'p> {
    /// A count's difference as the double its sum is.
    #[expect(
        clippy::cast_precision_loss,
        reason = "a write law difference is an integer below 2^53"
    )]
    const fn float(delta: i64) -> f64 {
        delta as f64
    }

    #[must_use]
    pub const fn new(pinned: &'p State, writer: Writer) -> Self {
        Self {
            pinned: Cow::Borrowed(pinned),
            writer,
            held: BTreeMap::new(),
            events: 0,
        }
    }

    /// Lanes that hold their placeholder state, so they outlive the state they were pinned at.
    #[must_use]
    pub const fn owned(pinned: State, writer: Writer) -> Lanes<'static> {
        Lanes {
            pinned: Cow::Owned(pinned),
            writer,
            held: BTreeMap::new(),
            events: 0,
        }
    }

    fn lane(&mut self, path: &Path, parent: Option<Id>) -> (&mut Lane, Key) {
        let key = (Step::bytes(path), parent);
        let pinned = &*self.pinned;
        let lane = self.held.entry(key.clone()).or_insert_with(|| Lane {
            log: Log::new(),
            root: pinned.len(path, parent.as_ref()),
            frontier: Vec::new(),
            after: Vec::new(),
            own: Vec::new(),
            walker: None,
        });
        (lane, key)
    }

    /// Read a canonical entry into its lanes.
    pub fn row(&mut self, row: &Row) {
        let mut touched = BTreeSet::new();
        match &row.own {
            Some(own) if row.of(self.writer) => {
                let mut cursor = Cursor {
                    base: own.base,
                    last: BTreeMap::new(),
                    edited: BTreeSet::new(),
                };
                for fix in &own.fixes {
                    self.fix_event(&mut cursor, fix);
                }
                let mut clock = own.clock;
                for edit in &own.edits {
                    for (parent, event) in events(edit, &mut clock, own.writer) {
                        self.edit_event(&mut cursor, &edit.path, parent, event);
                    }
                }
                for (key, last) in &cursor.last {
                    if let Some(lane) = self.held.get_mut(key) {
                        lane.join(*last);
                        lane.own.push((Some(row.seq), own.counter, *last));
                        touched.insert(key.clone());
                    }
                }
                for canon in row.ops.iter().filter(|canon| canon.fixup) {
                    if let Some(key) = self.chain(canon) {
                        touched.insert(key);
                    }
                }
            }
            _ => {
                for canon in &row.ops {
                    if let Some(key) = self.chain(canon) {
                        touched.insert(key);
                    }
                }
            }
        }
        for key in touched {
            if let Some(lane) = self.held.get_mut(&key) {
                lane.after.push((row.seq, lane.frontier.clone()));
            }
        }
    }

    /// A canonical op as an event on its lane's frontier.
    fn chain(&mut self, canon: &Canon) -> Option<Key> {
        let (parent, event) = event_of(canon)?;
        self.events += 1;
        let (lane, key) = self.lane(&canon.path, parent);
        let parents = lane.frontier.clone();
        let last = lane.push(&parents, event);
        lane.frontier = vec![last];
        Some(key)
    }

    fn fix_event(&mut self, cursor: &mut Cursor, fix: &Fix) -> (Key, Lv) {
        self.events += 1;
        let base = cursor.base;
        let (lane, key) = self.lane(&fix.path, fix.parent);
        let mut heads = lane.version(base, Some(fix.after));
        heads.extend(cursor.last.get(&key));
        let parents = lane.log.history().dominators(&heads);
        let last = lane.push(&parents, delete(fix.pos, 1));
        cursor.last.insert(key.clone(), last);
        (key, last)
    }

    fn edit_event(
        &mut self,
        cursor: &mut Cursor,
        path: &Path,
        parent: Option<Id>,
        event: Event<Atom>,
    ) -> (Key, Lv) {
        self.events += 1;
        let base = cursor.base;
        let (lane, key) = self.lane(path, parent);
        let parents = if cursor.edited.contains(&key) {
            cursor.last.get(&key).copied().into_iter().collect()
        } else {
            let mut heads = lane.version(base, None);
            heads.extend(cursor.last.get(&key));
            lane.log.history().dominators(&heads)
        };
        let last = lane.push(&parents, event);
        cursor.edited.insert(key.clone());
        cursor.last.insert(key.clone(), last);
        (key, last)
    }

    /// The lane's walker, replaying what it holds once, before a fold appends to it.
    fn ensure(&mut self, key: &Key) {
        if let Some(lane) = self.held.get_mut(key) {
            if lane.walker.is_none() {
                let mut scratch = Vec::new();
                lane.walker = Some(Walker::build(
                    &lane.log,
                    &lane.frontier,
                    Length::Root(lane.root),
                    &lane.frontier,
                    &mut scratch,
                ));
            }
        }
    }

    /// Advance the lane's walker over its event `last`: what it changes in the content the fold
    /// stands on.
    fn advance(&mut self, key: &Key, last: Lv) -> Vec<Out<Atom>> {
        let mut outs = Vec::new();
        if let Some(lane) = self.held.get_mut(key) {
            let Lane {
                log,
                walker,
                frontier,
                ..
            } = lane;
            if let Some(walker) = walker {
                walker.advance(log, frontier, &[last], &mut outs);
            }
            lane.join(last);
        }
        outs
    }

    /// Fold `own` into `z`, by visible rank: the head (`view` false, every op emitted with the
    /// sequencer's fixups), or a view (the fixups it makes kept in `fixes`). Ops are tagged
    /// `(order, index)`; `seq` marks the record's lanes as the writer's own when it is.
    #[expect(
        clippy::too_many_lines,
        reason = "one fold, edit by edit, then its settlement"
    )]
    #[expect(clippy::too_many_arguments, reason = "a fold's whole place")]
    pub fn integrate(
        &mut self,
        z: &mut State,
        own: &Own,
        order: u64,
        view: bool,
        mine: Option<Option<u64>>,
        emit: &mut Vec<Canon>,
        fixes: &mut Vec<Fix>,
    ) -> Result<(), Error> {
        let mut cursor = Cursor {
            base: own.base,
            last: BTreeMap::new(),
            edited: BTreeSet::new(),
        };
        let mut index = 0u32;
        let mut put = |z: &mut State, canon: Canon, emit: &mut Vec<Canon>| -> Result<(), Error> {
            z.apply(&canon, (order, index))?;
            index += 1;
            emit.push(canon);
            Ok(())
        };
        for fix in &own.fixes {
            let key = (Step::bytes(&fix.path), fix.parent);
            self.lane(&fix.path, fix.parent);
            self.ensure(&key);
            let (key, last) = self.fix_event(&mut cursor, fix);
            for out in self.advance(&key, last) {
                let canon = outcome(z, &fix.path, fix.parent, &out, fix.retract, &HashMap::new())?;
                put(z, canon, emit)?;
            }
        }
        let mut clock = own.clock;
        let mut fresh: HashMap<Id, Value> = HashMap::new();
        let mut settle = Settle::default();
        for edit in &own.edits {
            let path = &edit.path;
            if !holds(z, edit) {
                return Err(Error::mismatch(format!(
                    "an edit names what the state does not hold: {edit:?}"
                )));
            }
            match &edit.change {
                Change::Place { values, .. } => {
                    for (offset, value) in (0u64..).zip(values) {
                        let id = Id {
                            writer: own.writer,
                            clock: clock + offset,
                        };
                        fresh.insert(id, value.clone());
                        settle.placed.push((path.clone(), id));
                    }
                }
                Change::Move { id, .. } => {
                    let held = z.seq(path).and_then(|seq| {
                        let parent = seq.parent(id)?;
                        let list = seq.list(parent.as_ref());
                        let at = list.iter().position(|atom| atom.id == *id)?;
                        Some((parent, at.checked_sub(1).map(|left| list[left].id)))
                    });
                    settle.moved.push((path.clone(), *id, held));
                    settle.placed.push((path.clone(), *id));
                }
                Change::Retract { id, .. } => settle.retracted.push((path.clone(), *id)),
                _ => {}
            }
            let retract = matches!(edit.change, Change::Retract { .. });
            for (parent, event) in events(edit, &mut clock, own.writer) {
                let key = (Step::bytes(path), parent);
                self.lane(path, parent);
                self.ensure(&key);
                let (key, last) = self.edit_event(&mut cursor, path, parent, event);
                for out in self.advance(&key, last) {
                    let canon = outcome(z, path, parent, &out, retract, &fresh)?;
                    put(z, canon, emit)?;
                }
            }
            match &edit.change {
                Change::Mark {
                    key: name,
                    value,
                    covers,
                    ..
                } => {
                    for (start, end) in covered(z, path, covers) {
                        let canon = Canon {
                            path: path.clone(),
                            op: Op::Mark {
                                rank: start,
                                len: end - start,
                                key: name.clone(),
                                value: value.clone(),
                                first: z
                                    .id(path, None, start)
                                    .ok_or_else(|| Error::mismatch("a mark past the end"))?,
                                last: z
                                    .id(path, None, end - 1)
                                    .ok_or_else(|| Error::mismatch("a mark past the end"))?,
                            },
                            fixup: false,
                        };
                        put(z, canon, emit)?;
                    }
                }
                Change::Assign { key, value } => put(
                    z,
                    Canon {
                        path: path.clone(),
                        op: Op::Assign {
                            key: key.clone(),
                            value: value.clone(),
                        },
                        fixup: false,
                    },
                    emit,
                )?,
                Change::Unset { key } => put(
                    z,
                    Canon {
                        path: path.clone(),
                        op: Op::Unset { key: key.clone() },
                        fixup: false,
                    },
                    emit,
                )?,
                Change::Add { value } => put(
                    z,
                    Canon {
                        path: path.clone(),
                        op: Op::Add {
                            value: value.clone(),
                        },
                        fixup: false,
                    },
                    emit,
                )?,
                Change::Remove { value } => put(
                    z,
                    Canon {
                        path: path.clone(),
                        op: Op::Remove {
                            value: value.clone(),
                        },
                        fixup: false,
                    },
                    emit,
                )?,
                Change::Count { delta } => {
                    let held = match z.get(path) {
                        Some(Container::Count(count)) => *count,
                        _ => 0.0,
                    };
                    put(
                        z,
                        Canon {
                            path: path.clone(),
                            op: Op::Count {
                                value: held + Self::float(*delta),
                            },
                            fixup: false,
                        },
                        emit,
                    )?;
                }
                Change::Cell { value } => put(
                    z,
                    Canon {
                        path: path.clone(),
                        op: Op::Cell {
                            value: value.clone(),
                        },
                        fixup: false,
                    },
                    emit,
                )?,
                Change::Clear => put(
                    z,
                    Canon {
                        path: path.clone(),
                        op: Op::Clear,
                        fixup: false,
                    },
                    emit,
                )?,
                _ => {}
            }
        }
        // The sequencer's laws, which no position states.
        // The next placement of `id` to take out: any, or (`keep`) any but its newest. Each
        // repair reads the state the ones before it left.
        let take = |z: &State, path: &Path, id: &Id, retract: bool, keep: bool| -> Option<Op> {
            let seq = z.seq(path)?;
            let mut places = seq.places(id);
            if keep {
                let newest = places
                    .iter()
                    .copied()
                    .max_by_key(|(parent, at)| seq.list(parent.as_ref())[*at].tag);
                places.retain(|place| Some(*place) != newest);
            }
            let (parent, at) = places.into_iter().next()?;
            Some(Op::Unplace {
                parent,
                rank: u32::try_from(at).unwrap_or(u32::MAX),
                len: 1,
                first: *id,
                retract,
            })
        };
        let mut wanted: Vec<(&Path, &Id, bool, bool)> = Vec::new();
        for (path, id) in &settle.placed {
            if z.retracted.contains(id) {
                wanted.push((path, id, true, false));
            }
        }
        for (path, id) in &settle.retracted {
            wanted.push((path, id, true, false));
        }
        for (path, id, _) in &settle.moved {
            wanted.push((path, id, false, true));
        }
        for (path, id, retract, keep) in wanted {
            while let Some(op) = take(z, path, id, retract, keep) {
                self.repair(z, path, op, own.counter, view, &mut put, emit, fixes)?;
            }
        }
        if !view {
            for (path, id, left) in &settle.moved {
                let tree = matches!(Kind::at(&z.kind, path), Some(Kind::Tree(_)));
                if !tree || !cycles(z, path, id) {
                    continue;
                }
                let Some(seq) = z.seq(path) else { continue };
                let Some(parent) = seq.parent(id) else {
                    continue;
                };
                let at = seq
                    .list(parent.as_ref())
                    .iter()
                    .position(|atom| atom.id == *id)
                    .unwrap_or(0);
                let out = Op::Unplace {
                    parent,
                    rank: u32::try_from(at).unwrap_or(u32::MAX),
                    len: 1,
                    first: *id,
                    retract: false,
                };
                self.repair(z, path, out, own.counter, view, &mut put, emit, fixes)?;
                let (mut back, before) = left.unwrap_or((None, None));
                if back.is_some_and(|back| back == *id || under(z, path, &back, id)) {
                    back = None;
                }
                let rank = before
                    .and_then(|before| {
                        z.seq(path)?
                            .list(back.as_ref())
                            .iter()
                            .position(|atom| atom.id == before)
                    })
                    .map_or(0, |at| at + 1);
                let rank = u32::try_from(rank).unwrap_or(u32::MAX);
                let place = Op::Place {
                    parent: back,
                    rank,
                    left: z.left(path, back.as_ref(), rank),
                    items: vec![(*id, None)],
                };
                self.repair(z, path, place, own.counter, view, &mut put, emit, fixes)?;
            }
        }
        if let Some(seq) = mine {
            for (key, last) in &cursor.last {
                if let Some(lane) = self.held.get_mut(key) {
                    lane.own.push((seq, own.counter, *last));
                }
            }
        }
        Ok(())
    }

    /// Apply one of the sequencer's repairs, and make it a walker event on its lane.
    #[expect(clippy::too_many_arguments, reason = "a repair's whole place")]
    fn repair(
        &mut self,
        z: &mut State,
        path: &Path,
        op: Op,
        counter: u64,
        view: bool,
        put: Put<'_>,
        emit: &mut Vec<Canon>,
        fixes: &mut Vec<Fix>,
    ) -> Result<(), Error> {
        let canon = Canon {
            path: path.clone(),
            op,
            fixup: true,
        };
        let (parent, event) =
            event_of(&canon).ok_or_else(|| Error::mismatch("a repair that is no placement"))?;
        if let Op::Unplace { rank, retract, .. } = &canon.op {
            if view {
                fixes.push(Fix {
                    after: counter,
                    path: path.clone(),
                    parent,
                    pos: *rank,
                    retract: *retract,
                });
            }
        }
        put(z, canon, emit)?;
        self.events += 1;
        let (lane, key) = self.lane(path, parent);
        let parents = lane.frontier.clone();
        let last = lane.push(&parents, event);
        let mut scratch = Vec::new();
        let _ = self.advance_into(&key, last, &mut scratch);
        Ok(())
    }

    fn advance_into(&mut self, key: &Key, last: Lv, outs: &mut Vec<Out<Atom>>) -> bool {
        let Some(lane) = self.held.get_mut(key) else {
            return false;
        };
        let Lane {
            log,
            walker,
            frontier,
            ..
        } = lane;
        let done = walker
            .as_mut()
            .is_none_or(|walker| walker.advance(log, frontier, &[last], outs));
        lane.join(last);
        done
    }
}

/// Where the scalars a mark covers render in `z`: each maximal run of them that renders
/// contiguously, at visible ranks. A scalar deleted since renders nowhere, and one inserted among
/// them since is not covered.
fn covered(z: &State, path: &Path, covers: &[(Id, u32)]) -> Vec<(u32, u32)> {
    let named: HashSet<Id> = covers
        .iter()
        .flat_map(|(first, count)| (0..*count).map(|offset| first.add(offset)))
        .collect();
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (at, char) in (0u32..).zip(z.text(path)) {
        if !named.contains(&char.id) {
            continue;
        }
        match out.last_mut() {
            Some((_, end)) if *end == at => *end += 1,
            _ => out.push((at, at + 1)),
        }
    }
    out
}

/// A walker's output as the canonical op it is, its expected ids read from `z`.
fn outcome(
    z: &State,
    path: &Path,
    parent: Option<Id>,
    out: &Out<Atom>,
    retract: bool,
    fresh: &HashMap<Id, Value>,
) -> Result<Canon, Error> {
    let text = matches!(z.get(path), Some(Container::Text(_)));
    let op = match out {
        Out::Insert { pos, content } => {
            let first = content
                .first()
                .ok_or_else(|| Error::mismatch("an empty insert"))?
                .id;
            if text {
                Op::Insert {
                    rank: *pos,
                    left: z.left(path, None, *pos),
                    first,
                    text: content.iter().map(|atom| atom.ch).collect(),
                }
            } else {
                Op::Place {
                    parent,
                    rank: *pos,
                    left: z.left(path, parent.as_ref(), *pos),
                    items: content
                        .iter()
                        .map(|atom| (atom.id, fresh.get(&atom.id).cloned()))
                        .collect(),
                }
            }
        }
        Out::Delete { pos, len } => {
            let first = z.id(path, parent.as_ref(), *pos).ok_or_else(|| {
                Error::mismatch(format!(
                    "a delete past the end ({pos}+{len} of {} under {parent:?} at {path:?})",
                    z.len(path, parent.as_ref())
                ))
            })?;
            if text {
                Op::Delete {
                    rank: *pos,
                    len: *len,
                    first,
                }
            } else {
                Op::Unplace {
                    parent,
                    rank: *pos,
                    len: *len,
                    first,
                    retract,
                }
            }
        }
    };
    Ok(Canon {
        path: path.clone(),
        op,
        fixup: false,
    })
}

/// Whether `z` holds every container and item `edit` names.
fn holds(z: &State, edit: &Edit) -> bool {
    let named = match &edit.change {
        Change::Move { id, .. } | Change::Retract { id, .. } => Some(*id),
        _ => None,
    };
    let parents = match &edit.change {
        Change::Move { from, to, .. } => vec![*from, *to],
        Change::Place { parent, .. } | Change::Retract { parent, .. } => vec![*parent],
        _ => Vec::new(),
    };
    let item = |id: Id| {
        z.get(&Step::child(&edit.path, Step::Item(id))).is_some()
            || z.plain(&Step::child(&edit.path, Step::Item(id))).is_some()
    };
    z.get(&edit.path).is_some()
        && named.is_none_or(item)
        && parents.into_iter().flatten().all(|parent| {
            z.get(&Step::child(&edit.path, Step::Item(parent)))
                .is_some()
        })
}

/// Whether `node` is under `ancestor` in the tree at `path`.
fn under(z: &State, path: &Path, node: &Id, ancestor: &Id) -> bool {
    let Some(seq) = z.seq(path) else {
        return false;
    };
    let mut at = Some(*node);
    let mut steps = 0usize;
    while let Some(here) = at {
        if here == *ancestor {
            return true;
        }
        steps += 1;
        if steps > seq.at.len() + 1 {
            return true;
        }
        at = seq.parent(&here).flatten();
    }
    false
}

/// Whether `node`'s parent is the node itself or under it: the cycle its move closed.
fn cycles(z: &State, path: &Path, node: &Id) -> bool {
    let Some(parent) = z.seq(path).and_then(|seq| seq.parent(node)).flatten() else {
        return false;
    };
    under(z, path, &parent, node)
}

/// Fold a record authored on the content `z` holds, so its ranks are already `z`'s: what a push
/// does when no other writer's entry stands past its base (`B` is the head, protocol §4.2). No
/// walker runs, and there is nothing for the sequencer to settle.
#[expect(clippy::too_many_lines, reason = "one arm per change")]
pub fn direct(z: &mut State, own: &Own, order: u64, emit: &mut Vec<Canon>) -> Result<(), Error> {
    let mut index = 0u32;
    let mut clock = own.clock;
    let missing = || Error::mismatch("an edit past the end");
    for edit in &own.edits {
        let path = &edit.path;
        let mut ops: Vec<Op> = Vec::new();
        let mint = |clock: &mut u64, count: u64| {
            let id = Id {
                writer: own.writer,
                clock: *clock,
            };
            *clock += count;
            id
        };
        match &edit.change {
            Change::Insert { rank, text } => {
                let first = mint(&mut clock, text.chars().count() as u64);
                ops.push(Op::Insert {
                    rank: *rank,
                    left: z.left(path, None, *rank),
                    first,
                    text: text.clone(),
                });
            }
            Change::Delete { rank, len } => ops.push(Op::Delete {
                rank: *rank,
                len: *len,
                first: z.id(path, None, *rank).ok_or_else(missing)?,
            }),
            Change::Mark {
                from,
                to,
                key,
                value,
                ..
            } => ops.push(Op::Mark {
                rank: *from,
                len: to - from,
                key: key.clone(),
                value: value.clone(),
                first: z.id(path, None, *from).ok_or_else(missing)?,
                last: z.id(path, None, to - 1).ok_or_else(missing)?,
            }),
            Change::Place {
                parent,
                rank,
                values,
            } => {
                let first = mint(&mut clock, values.len() as u64);
                ops.push(Op::Place {
                    parent: *parent,
                    rank: *rank,
                    left: z.left(path, parent.as_ref(), *rank),
                    items: (0u32..)
                        .zip(values)
                        .map(|(offset, value)| (first.add(offset), Some(value.clone())))
                        .collect(),
                });
            }
            Change::Retract { parent, rank, id } => ops.push(Op::Unplace {
                parent: *parent,
                rank: *rank,
                len: 1,
                first: *id,
                retract: true,
            }),
            Change::Move {
                from,
                at,
                to,
                rank,
                id,
            } => {
                let canon = Canon {
                    path: path.clone(),
                    op: Op::Unplace {
                        parent: *from,
                        rank: *at,
                        len: 1,
                        first: *id,
                        retract: false,
                    },
                    fixup: false,
                };
                z.apply(&canon, (order, index))?;
                index += 1;
                emit.push(canon);
                ops.push(Op::Place {
                    parent: *to,
                    rank: *rank,
                    left: z.left(path, to.as_ref(), *rank),
                    items: vec![(*id, None)],
                });
            }
            Change::Assign { key, value } => ops.push(Op::Assign {
                key: key.clone(),
                value: value.clone(),
            }),
            Change::Unset { key } => ops.push(Op::Unset { key: key.clone() }),
            Change::Add { value } => ops.push(Op::Add {
                value: value.clone(),
            }),
            Change::Remove { value } => ops.push(Op::Remove {
                value: value.clone(),
            }),
            Change::Count { delta } => {
                let held = match z.get(path) {
                    Some(Container::Count(count)) => *count,
                    _ => 0.0,
                };
                ops.push(Op::Count {
                    value: held + Lanes::float(*delta),
                });
            }
            Change::Cell { value } => ops.push(Op::Cell {
                value: value.clone(),
            }),
            Change::Clear => ops.push(Op::Clear),
        }
        for op in ops {
            let canon = Canon {
                path: path.clone(),
                op,
                fixup: false,
            };
            z.apply(&canon, (order, index))?;
            index += 1;
            emit.push(canon);
        }
    }
    Ok(())
}
