//! Gate G1 for every kind but a text (architecture v2 §11, wave 3): the v2 field run beside the
//! oracle deployment (`sim::Deployment`, the old engine's `Lanes` and `State`), record for record.
//! The oracle decides each push; the candidate builds the record's `B` from the version at its
//! base and its writer's records folded on, resolves the oracle's settled record on it, places it
//! at the head, and is checked:
//!
//! - its `B` renders the oracle's;
//! - its canonical ops, ranked where they applied, are the oracle's, and its head renders the
//!   oracle's head;
//! - a follower that applies only its ops reaches its root and its rendering;
//! - while no move has made the two engines' ids part, its root is the oracle's (a tree's grammar
//!   is v2's own, so a tree's is not);
//! - (G4) in a tree, every item it holds is retracted exactly when the oracle's eager set holds
//!   it, and the flags it holds are no more than that set.
//!
//! A v2 move mints its placement's key from the record's clock (D11), which the old engine does
//! not, so the two engines' ids part at a writer's first move: the candidate keeps each oracle id's
//! v2 id and reads the oracle's records, ops and values through it.

use std::collections::{BTreeMap, HashMap, HashSet};

use sequence::v2::{
    known, Content, Field, Frame, Hashes, KeyedEdit, ListOp, Memory, Mint, Op, OpForm, Order,
    Placed, Placing, Tag, TextOp, FOLD,
};
use sequence::{Canon, Change, Edit, Id, Kind, Op as Old, Own, Path, Step, Writer};
use value::{Object, Value};

/// A page store that keeps each page as its bytes decode, and counts the pages whose bytes do
/// not come back the same.
#[derive(Default)]
struct Coded {
    memory: Memory,
    differ: u64,
}

impl sequence::v2::Nodes for Coded {
    fn read(
        &self,
        key: &sequence::v2::Key,
    ) -> Result<std::sync::Arc<sequence::v2::Page>, sequence::Error> {
        self.memory.read(key)
    }

    fn write(&mut self, page: sequence::v2::Page) -> Result<sequence::v2::Key, sequence::Error> {
        let bytes = page.encode();
        let read = match &page {
            sequence::v2::Page::Order(_) => {
                sequence::v2::OrderPage::decode(&bytes).map(sequence::v2::Page::Order)
            }
            sequence::v2::Page::View(_) => {
                sequence::v2::ViewPage::decode(&bytes).map(sequence::v2::Page::View)
            }
        };
        match read {
            Ok(read) if read.encode() == bytes => self.memory.write(read),
            _ => {
                self.differ += 1;
                self.memory.write(page)
            }
        }
    }

    fn retire(&mut self, key: &sequence::v2::Key) -> Result<(), sequence::Error> {
        self.memory.retire(key)
    }
}

/// A merged record as the candidate keeps it for later folds.
#[derive(Clone)]
struct Folded {
    base: u64,
    pin: u64,
    seq: u64,
    writer: Writer,
    clock: u64,
    edits: Vec<sequence::v2::Edit>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Gates {
    pub(crate) placements: u64,
    pub(crate) b_checked: u64,
    pub(crate) b_mismatches: u64,
    pub(crate) mismatches: u64,
    pub(crate) renders: u64,
    pub(crate) follower: u64,
    pub(crate) oracle_roots: u64,
    pub(crate) oracle_root_mismatches: u64,
    pub(crate) errors: u64,
    pub(crate) expired: u64,
    pub(crate) drops: u64,
    pub(crate) purges: u64,
    pub(crate) kept: u64,
    /// Pages the reopens wrote, and reopened fields that did not hold what the head did.
    pub(crate) pages: u64,
    pub(crate) reopens: u64,
    pub(crate) reopen_differ: u64,
    pub(crate) retraction_checks: u64,
    pub(crate) wrong: u64,
    pub(crate) flags_max: u64,
    pub(crate) eager_max: u64,
    pub(crate) flag_breaks: u64,
    /// Placements whose ops parted from the oracle's in the documented divergence
    /// (`Candidate::relocated`), after which the history is held to v2's own laws alone.
    pub(crate) exempt: u64,
    pub(crate) ops: u64,
    pub(crate) op_bytes: u64,
    pub(crate) scans: u64,
    pub(crate) firsts: BTreeMap<&'static str, String>,
}

impl Gates {
    fn fail(&mut self, kind: &'static str, what: String) {
        self.firsts.entry(kind).or_insert(what);
    }
}

/// One canonical op as both engines are compared on: where it applied, by rank.
#[derive(Clone, Debug, PartialEq)]
enum Ranked {
    Insert {
        path: Path,
        rank: u64,
        first: Id,
        text: String,
    },
    Delete {
        path: Path,
        rank: u64,
        len: u64,
    },
    Mark {
        path: Path,
        rank: u64,
        len: u64,
        key: String,
        value: Option<Value>,
    },
    Place {
        path: Path,
        parent: Option<Id>,
        rank: u64,
        items: Vec<(Id, Option<Value>)>,
    },
    Unplace {
        path: Path,
        parent: Option<Id>,
        rank: u64,
        len: u64,
        retract: bool,
    },
    Keyed {
        path: Path,
        edit: Vec<u8>,
    },
}

pub(crate) struct Candidate {
    kind: Kind,
    head: Field,
    follower: Field,
    versions: BTreeMap<u64, Field>,
    folded: BTreeMap<(Writer, u64), Folded>,
    /// Each oracle id's v2 id, and back.
    ids: HashMap<Id, Id>,
    back: HashMap<Id, Id>,
    /// What each writer's earlier records' moves minted past the old engine's clock.
    offsets: HashMap<Writer, u64>,
    parted: bool,
    tree: bool,
    /// The head parted from the oracle's in the documented divergence: oracle checks stop.
    diverged: bool,
    /// Every run a writer's override has relocated at the head, by its writer and first item.
    relocations: HashSet<(Writer, Id)>,
    /// The newest seq placed.
    seq: u64,
    /// Each placed row's base, for the drop rule's `low`.
    bases: Vec<u64>,
    /// The pages the head's reopens wrote, every version kept, each through its codec.
    store: Coded,
    hashes: Hashes,
    pub(crate) gates: Gates,
    pub(crate) spent: crate::Spent,
    /// One line per placement, collection and expiry (`kinds v2`), which `bench/walker.ts kinds
    /// v2` prints the same.
    pub(crate) trace: Option<Vec<String>>,
}

fn mapped(ids: &HashMap<Id, Id>, id: &Id) -> Id {
    ids.get(id).copied().unwrap_or(*id)
}

fn path(ids: &HashMap<Id, Id>, path: &[Step]) -> Path {
    path.iter()
        .map(|step| match step {
            Step::Item(id) => Step::Item(mapped(ids, id)),
            Step::Key(key) => Step::Key(key.clone()),
        })
        .collect()
}

/// `value` with every `_id` it renders read through `ids`.
fn renamed(value: &Value, ids: &HashMap<Id, Id>) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(|item| renamed(item, ids)).collect()),
        Value::Object(fields) => {
            let mut out = Object::new();
            for (key, held) in fields {
                let held = match (key, held) {
                    ("_id", Value::String(text)) => match Id::parse(text) {
                        Some(id) => Value::String(mapped(ids, &id).text()),
                        None => held.clone(),
                    },
                    _ => renamed(held, ids),
                };
                out.insert(key, held);
            }
            Value::Object(out)
        }
        _ => value.clone(),
    }
}

fn keyed(edit: &KeyedEdit) -> Vec<u8> {
    let mut out = value::Writer::new();
    edit.write(&mut out);
    out.finish()
}

impl Candidate {
    pub(crate) fn new(kind: &Kind) -> Result<Self, String> {
        let head = Field::new(kind).map_err(|error| error.to_string())?;
        let mut versions = BTreeMap::new();
        versions.insert(0, head.clone());
        Ok(Self {
            kind: kind.clone(),
            follower: head.clone(),
            head,
            versions,
            folded: BTreeMap::new(),
            ids: HashMap::new(),
            back: HashMap::new(),
            offsets: HashMap::new(),
            parted: false,
            tree: Self::has_tree(kind),
            diverged: false,
            relocations: HashSet::new(),
            seq: 0,
            bases: Vec::new(),
            store: Coded::default(),
            hashes: Hashes::default(),
            gates: Gates::default(),
            spent: crate::Spent::default(),
            trace: None,
        })
    }

    fn has_tree(kind: &Kind) -> bool {
        match kind {
            Kind::Tree(_) => true,
            Kind::List(item) => Self::has_tree(item),
            Kind::Map(fields) => fields.iter().any(|(_, kind)| Self::has_tree(kind)),
            _ => false,
        }
    }

    /// A record's floor: the lowest base among it and its writer's records its `B` folds.
    fn floor(&self, writer: Writer, base: u64, counter: u64) -> u64 {
        self.folded
            .range((writer, 0)..(writer, counter))
            .filter(|((held, _), folded)| *held == writer && folded.seq > base)
            .map(|(_, folded)| folded.base)
            .min()
            .unwrap_or(base)
            .min(base)
    }

    fn base(&self, writer: Writer, base: u64, counter: u64) -> Result<Field, String> {
        let (_, version) = self
            .versions
            .range(..=base)
            .next_back()
            .ok_or("no version at or below the base")?;
        let mut field = version.clone();
        for (&(held, held_counter), folded) in self.folded.range((writer, 0)..(writer, counter)) {
            if held != writer || folded.seq <= base {
                continue;
            }
            let placing = Placing {
                writer,
                base: folded.base,
                pin: folded.pin,
                seq: FOLD + held_counter,
                own: true,
                names: false,
            };
            let mut mint = Mint::new(folded.writer, folded.clock);
            field
                .place(&folded.edits, &placing, &mut mint)
                .map_err(|error| format!("fold: {error}"))?;
        }
        Ok(field)
    }

    /// The record's changes in v2 ids, and the ids its mint walk gives the oracle's fresh ones.
    fn changes(&mut self, own: &Own, clock: u64) -> (Vec<Edit>, u64) {
        let mut old = own.clock;
        let mut new = clock;
        let mut moves = 0;
        for edit in &own.edits {
            match &edit.change {
                Change::Insert { text, .. } => {
                    for _ in text.chars() {
                        self.name(
                            Id {
                                writer: own.writer,
                                clock: old,
                            },
                            Id {
                                writer: own.writer,
                                clock: new,
                            },
                        );
                        old += 1;
                        new += 1;
                    }
                }
                Change::Place { values, .. } => {
                    for _ in values {
                        self.name(
                            Id {
                                writer: own.writer,
                                clock: old,
                            },
                            Id {
                                writer: own.writer,
                                clock: new,
                            },
                        );
                        old += 1;
                        new += 1;
                    }
                }
                Change::Move { .. } => {
                    new += 1;
                    moves += 1;
                }
                _ => {}
            }
        }
        let ids = &self.ids;
        let edits = own
            .edits
            .iter()
            .map(|edit| Edit {
                path: path(ids, &edit.path),
                change: match &edit.change {
                    Change::Place {
                        parent,
                        rank,
                        values,
                    } => Change::Place {
                        parent: parent.map(|id| mapped(ids, &id)),
                        rank: *rank,
                        values: values.clone(),
                    },
                    Change::Retract { parent, rank, id } => Change::Retract {
                        parent: parent.map(|id| mapped(ids, &id)),
                        rank: *rank,
                        id: mapped(ids, id),
                    },
                    Change::Move {
                        from,
                        at,
                        to,
                        rank,
                        id,
                    } => Change::Move {
                        from: from.map(|id| mapped(ids, &id)),
                        at: *at,
                        to: to.map(|id| mapped(ids, &id)),
                        rank: *rank,
                        id: mapped(ids, id),
                    },
                    change => change.clone(),
                },
            })
            .collect();
        (edits, moves)
    }

    fn name(&mut self, old: Id, new: Id) {
        if old != new {
            self.parted = true;
        }
        self.ids.insert(old, new);
        self.back.insert(new, old);
    }

    /// One push the oracle decided: `own` its settled record, `b` the value its `B` rendered,
    /// its entry's seq, ops and root, and the oracle's head after it and its retracted items.
    #[expect(clippy::too_many_arguments, reason = "the oracle's push, whole")]
    #[expect(
        clippy::too_many_lines,
        reason = "a placement and its checks, end to end"
    )]
    pub(crate) fn push(
        &mut self,
        writer: Writer,
        counter: u64,
        base: u64,
        own: &Own,
        b: &Value,
        entry: (u64, &[Canon], [u8; 32], bool),
        oracle: (&Value, &HashSet<Id>),
    ) {
        let (seq, ops, root, headed) = entry;
        self.gates.placements += 1;
        let offset = if own.writer == writer {
            self.offsets.get(&writer).copied().unwrap_or(0)
        } else {
            0
        };
        let clock = own.clock + offset;
        let (changes, moves) = self.changes(own, clock);
        if own.writer == writer {
            *self.offsets.entry(writer).or_default() += moves;
        }
        let floor = self.floor(writer, base, counter);
        let placing = Placing {
            writer,
            base,
            pin: floor,
            seq: FOLD + counter,
            own: true,
            names: false,
        };
        let (usage, resolved) = crate::HEAP.measure(|| -> Result<_, String> {
            let mut b = self.base(writer, base, counter)?;
            let mut mint = Mint::new(own.writer, clock);
            let edits = b
                .resolve(&changes, &placing, &mut mint)
                .map_err(|error| format!("resolve: {error}"))?;
            Ok((b, edits))
        });
        let edits = match resolved {
            Ok((_, edits)) => {
                self.gates.b_checked += 1;
                let rendered = self
                    .base(writer, base, counter)
                    .ok()
                    .and_then(|field| field.value().ok())
                    .map(|value| renamed(&value, &self.back));
                if !self.diverged && rendered.as_ref() != Some(b) {
                    self.gates.b_mismatches += 1;
                    self.gates.fail(
                        "b",
                        format!("B of {counter} at {base}: {rendered:?} oracle {b:?}"),
                    );
                }
                edits
            }
            Err(error) => {
                // Once parted, the oracle's records stand on its own head, not v2's.
                if !self.diverged {
                    self.gates.errors += 1;
                    self.gates.fail("error", format!("push {counter}: {error}"));
                }
                Vec::new()
            }
        };
        let placing = Placing {
            writer,
            base,
            pin: floor,
            seq,
            own: true,
            names: true,
        };
        let mut mint = Mint::new(own.writer, clock);
        let before = self.head.clone();
        if let Some(path) = self.list_path() {
            if let Ok(list) = before.list(&path) {
                for sibling in list.siblings() {
                    for held in &sibling.overrides {
                        self.relocations.insert((held.writer, held.first));
                    }
                }
            }
        }
        let head = &mut self.head;
        let (placing_usage, placed) =
            crate::HEAP.measure(|| head.place(&edits, &placing, &mut mint));
        let mut usage = usage;
        usage.blocks += placing_usage.blocks;
        usage.allocated += placing_usage.allocated;
        self.spent.add(usage);
        let placed = match placed {
            Ok(placed) => placed,
            Err(error) => {
                self.gates.errors += 1;
                self.gates
                    .fail("error", format!("place {counter}: {error}"));
                Vec::new()
            }
        };
        self.folded.insert(
            (writer, counter),
            Folded {
                base,
                pin: floor,
                seq,
                writer: own.writer,
                clock,
                edits,
            },
        );
        for (path, held) in &placed {
            let mut bytes = value::Writer::new();
            Op {
                path: path.clone(),
                form: held.op.clone(),
            }
            .write(&mut bytes);
            self.gates.ops += 1;
            self.gates.op_bytes += bytes.finish().len() as u64;
            self.gates.scans += held.scanned;
        }
        let ours = self.ranked(&placed);
        let oracles = self.coalesce(ops);
        if !self.diverged && ours != oracles && self.relocated(&before, writer, base, floor) {
            self.diverged = true;
            self.gates.exempt += 1;
            self.gates
                .fail("exempt", format!("placement of {counter} at {seq}"));
        }
        if !self.diverged && ours != oracles {
            self.gates.mismatches += 1;
            self.gates.fail(
                "ops",
                format!("placement of {counter} at {seq}: v2 {ours:?} oracle {oracles:?}"),
            );
        }
        let rendered = self.head.value().map(|value| renamed(&value, &self.back));
        if !self.diverged && rendered.as_ref().ok() != Some(oracle.0) {
            self.gates.renders += 1;
            self.gates.fail(
                "render",
                format!("head after {seq}: {rendered:?} oracle {:?}", oracle.0),
            );
        }
        let owner = headed.then_some(writer);
        for (index, (path, placed)) in (0u32..).zip(&placed) {
            let op = Op {
                path: path.clone(),
                form: placed.op.clone(),
            };
            if let Err(error) = self.follower.apply(&op, Tag::new(seq, index), owner) {
                self.gates.errors += 1;
                self.gates
                    .fail("error", format!("follower at {seq}: {error} ({op:?})"));
            }
        }
        let rooted = self.head.root(&mut self.hashes);
        if let Some(trace) = &mut self.trace {
            let mut bytes = value::Writer::new();
            for (path, placed) in &placed {
                Op {
                    path: path.clone(),
                    form: placed.op.clone(),
                }
                .write(&mut bytes);
            }
            let value = self
                .head
                .value()
                .map_or_else(|_| Vec::new(), |value| value.encode());
            trace.push(format!(
                "v2 seq={seq} ops={} root={} value={}",
                crate::sim::short(&bytes.finish()),
                rooted
                    .as_ref()
                    .map_or_else(|_| "error".to_owned(), |root| crate::sim::short(root)),
                crate::sim::short(&value)
            ));
        }
        let follows = self.follower.root(&mut Hashes::default());
        match (&rooted, &follows) {
            (Ok(ours), Ok(followed)) if ours == followed => {}
            _ => {
                self.gates.follower += 1;
                self.gates.fail(
                    "follower",
                    format!(
                        "follower root after {seq} ({:?}): edits {:?} ops {:?}; head {:?}, follower {:?}",
                        headed,
                        self.folded.get(&(writer, counter)).map(|folded| folded.edits.clone()),
                        placed.iter().map(|(path, placed)| (path.clone(), placed.op.clone())).collect::<Vec<_>>(),
                        rooted.as_ref().ok(),
                        follows.as_ref().ok()
                    ),
                );
            }
        }
        if self.follower.value().ok() != self.head.value().ok() {
            self.gates.follower += 1;
            self.gates
                .fail("follower", format!("follower render after {seq}"));
        }
        if !self.parted && !self.tree && !self.diverged {
            self.gates.oracle_roots += 1;
            if rooted.ok() != Some(root) {
                self.gates.oracle_root_mismatches += 1;
                self.gates.fail("root", format!("oracle root after {seq}"));
            }
        }
        if self.tree && seq % 8 == 0 && !self.diverged {
            self.retractions(oracle.1);
        }
        self.seq = seq;
        self.bases.push(base);
        self.versions.insert(seq, self.head.clone());
    }

    /// The head written to pages (the pages changed since its last reopen, at the head's seq)
    /// and opened from them again, as a reopened store opens its field: the reopened field
    /// must render, root and hold its lists as the head did, and it carries on as the head.
    pub(crate) fn reopen(&mut self) {
        self.gates.reopens += 1;
        self.store.memory.stamp(self.seq);
        let (_, writes) = self.store.memory.counts();
        let mut hashes = Hashes::default();
        let tops = match self.head.persist(&mut self.store, &mut hashes) {
            Ok(tops) => tops,
            Err(error) => {
                self.gates.errors += 1;
                self.gates.fail("error", format!("persist: {error}"));
                return;
            }
        };
        let pages = self.store.memory.counts().1 - writes;
        self.gates.pages += pages;
        self.gates.reopen_differ += std::mem::take(&mut self.store.differ);
        let mut opened = match Field::open(&self.kind, &self.store, &tops) {
            Ok(opened) => opened,
            Err(error) => {
                self.gates.reopen_differ += 1;
                self.gates
                    .fail("reopen", format!("open at {}: {error}", self.seq));
                return;
            }
        };
        let same = opened.value().ok() == self.head.value().ok()
            && opened.root(&mut Hashes::default()).ok()
                == self.head.root(&mut Hashes::default()).ok()
            && self.list_path().is_none_or(|path| {
                let runs = |field: &Field| {
                    field.list(&path).ok().map(|list| {
                        list.siblings()
                            .map(|sibling| {
                                (
                                    sibling.parent,
                                    (sibling.order.runs().ok(), sibling.overrides.len()),
                                )
                            })
                            .collect::<BTreeMap<_, _>>()
                    })
                };
                runs(&opened) == runs(&self.head)
            });
        if let Some(trace) = &mut self.trace {
            let projected = self.head.project().map_or_else(
                |_| "error".to_owned(),
                |state| crate::sim::short(&sequence::Pager::default().root(&state)),
            );
            trace.push(format!(
                "v2 reopen seq={} tops={} pages={pages} projected={projected} same={same}",
                self.seq,
                crate::sim::short(&tops)
            ));
        }
        if same {
            self.head = opened;
        } else {
            self.gates.reopen_differ += 1;
            self.gates.fail(
                "reopen",
                format!("a reopen at {} holds otherwise", self.seq),
            );
        }
    }

    /// The list or tree a schema holds, where it does.
    fn list_path(&self) -> Option<Path> {
        match &self.kind {
            Kind::List(_) | Kind::Tree(_) => Some(Vec::new()),
            _ => self.tree_path(),
        }
    }

    /// Drop every placement a move or a law took out that §8.2 allows at the head (its removal
    /// at or below the floor and every queued base, and no placement past the floor naming it),
    /// then purge every dropped run the floor and its `named` watermark have passed that no
    /// override carries or names (FIX 3). A retracted placement is a tombstone from its
    /// retraction (§8.6): past the floor and every queued base no record can place its item.
    pub(crate) fn collect(&mut self, floor: u64) {
        let Some(path) = self.list_path() else { return };
        let head = self.seq + 1;
        let low = self
            .bases
            .iter()
            .skip(usize::try_from(floor).unwrap_or(0))
            .copied()
            .min()
            .unwrap_or(u64::MAX);
        self.dropped(head, floor, low);
        let Ok(list) = self.head.list(&path) else {
            return;
        };
        let mut drops: Vec<(Id, u32)> = Vec::new();
        let mut purges: Vec<(Id, u32)> = Vec::new();
        for sibling in list.siblings() {
            let Ok(runs) = sibling.order.runs() else {
                self.gates.errors += 1;
                return;
            };
            let mut overridden: HashSet<Id> = HashSet::new();
            for held in &sibling.overrides {
                overridden.insert(held.first);
                if let sequence::v2::Under::After(id) = held.under {
                    overridden.insert(id);
                }
            }
            for run in runs {
                if run.named > floor {
                    continue;
                }
                let retracted = run.retracted();
                match (run.deleted.or(retracted), run.dropped) {
                    (Some(_), None) => {
                        let mut start: Option<u32> = None;
                        for offset in 0..=run.len {
                            let removed = match (run.deleted_at(offset), retracted) {
                                (Some(deleted), Some(flag)) => Some(deleted.min(flag)),
                                (deleted, flag) => deleted.or(flag),
                            };
                            let take = offset < run.len
                                && removed.is_some_and(|removed| {
                                    removed.seq <= floor && removed.seq <= low
                                });
                            match (take, start) {
                                (true, None) => start = Some(offset),
                                (false, Some(from)) => {
                                    drops.push((run.first.add(from), offset - from));
                                    start = None;
                                }
                                _ => {}
                            }
                        }
                    }
                    (_, Some(dropped))
                        if dropped <= floor
                            && !(0..run.len)
                                .any(|offset| overridden.contains(&run.first.add(offset))) =>
                    {
                        purges.push((run.first, run.len));
                    }
                    _ => {}
                }
            }
        }
        let Ok(list) = self.head.list_mut(&path) else {
            return;
        };
        let before = (self.gates.drops, self.gates.purges, self.gates.kept);
        for (first, len) in drops {
            if let Err(error) = list.drop_ids(&first, len, head) {
                self.gates.errors += 1;
                self.gates.fail("error", format!("drop: {error}"));
            }
            self.gates.drops += u64::from(len);
        }
        for (first, len) in purges {
            match list.purge(&first, len) {
                Ok(true) => self.gates.purges += 1,
                Ok(false) => self.gates.kept += 1,
                Err(error) => {
                    self.gates.errors += 1;
                    self.gates.fail("error", format!("purge: {error}"));
                }
            }
        }
        if let Some(trace) = &mut self.trace {
            trace.push(format!(
                "v2 collect head={head} floor={floor} drops={} purges={} kept={}",
                self.gates.drops - before.0,
                self.gates.purges - before.1,
                self.gates.kept - before.2
            ));
        }
        self.versions.insert(head, self.head.clone());
    }

    /// The drops `Field::drops` allows at the head, applied to a copy of it and purged at the
    /// head: their ops, the tombstones left, and the frames the copy holds.
    fn dropped(&mut self, head: u64, floor: u64, low: u64) {
        let Some(trace) = &mut self.trace else { return };
        let mut copy = self.head.clone();
        let outcome = (|| -> Result<(Vec<u8>, u64), sequence::Error> {
            let mut bytes = value::Writer::new();
            for (index, op) in (0u32..).zip(copy.drops(floor, low)?) {
                op.write(&mut bytes);
                copy.apply(&op, Tag::new(head, index), None)?;
            }
            copy.purge(head)?;
            Ok((bytes.finish(), copy.tombstones()))
        })();
        let (overrides, marks) = copy.frames();
        match outcome {
            Ok((bytes, tombstones)) => trace.push(format!(
                "v2 drops head={head} ops={} tombstones={tombstones}/{} frames={}/{}",
                crate::sim::short(&bytes),
                self.head.tombstones(),
                overrides.len(),
                marks.len()
            )),
            Err(error) => {
                self.gates.errors += 1;
                self.gates.fail("error", format!("drops: {error}"));
            }
        }
    }

    /// Expire each writer's overrides and FIX 4 marks its pin has reached.
    pub(crate) fn expire(&mut self, pins: &HashMap<Writer, u64>) {
        let before = self.gates.expired;
        for (writer, pin) in pins {
            match self.head.expire(*writer, *pin) {
                Ok(gone) => self.gates.expired += gone as u64,
                Err(error) => {
                    self.gates.errors += 1;
                    self.gates.fail("error", format!("expiry: {error}"));
                }
            }
        }
        if let Some(trace) = &mut self.trace {
            trace.push(format!(
                "v2 expire seq={} gone={}",
                self.seq,
                self.gates.expired - before
            ));
        }
        self.versions.insert(self.seq, self.head.clone());
    }

    /// The gates' counts, as `kinds v2` ends a history's trace.
    pub(crate) fn summary(&self) -> String {
        let g = &self.gates;
        format!(
            "v2 end placements={} b={}/{} ops={} renders={} follower={} roots={}/{} errors={} expired={} drops={} purges={} kept={} reopens={}/{} g4={}/{} flags={}/{} breaks={} exempt={}",
            g.placements,
            g.b_checked - g.b_mismatches,
            g.b_checked,
            g.mismatches,
            g.renders,
            g.follower,
            g.oracle_roots - g.oracle_root_mismatches,
            g.oracle_roots,
            g.errors,
            g.expired,
            g.drops,
            g.purges,
            g.kept,
            g.reopens - g.reopen_differ,
            g.reopens,
            g.retraction_checks - g.wrong,
            g.retraction_checks,
            g.flags_max,
            g.eager_max,
            g.flag_breaks,
            g.exempt
        )
    }

    /// Whether a gate failed: what `kinds v2` fails a history on.
    pub(crate) fn failed(&self) -> bool {
        let g = &self.gates;
        g.b_mismatches
            + g.mismatches
            + g.renders
            + g.follower
            + g.oracle_root_mismatches
            + g.errors
            + g.wrong
            + g.flag_breaks
            + g.reopen_differ
            > 0
    }

    /// G4: every item a tree holds against the oracle's eager retracted set.
    fn retractions(&mut self, eager: &HashSet<Id>) {
        let Some(path) = self.tree_path() else { return };
        let Ok(list) = self.head.list(&path) else {
            return;
        };
        let mut flags = 0u64;
        for (old, new) in &self.ids {
            if !list.holds(new) || list.orphan(new).unwrap_or(true) {
                continue;
            }
            self.gates.retraction_checks += 1;
            match list.retracted(new) {
                Ok(lazy) => {
                    if lazy.is_some() != eager.contains(old) {
                        self.gates.wrong += 1;
                        self.gates.fail(
                            "g4",
                            format!("{old:?}: lazy {lazy:?}, eager {}", eager.contains(old)),
                        );
                    }
                }
                Err(error) => {
                    self.gates.errors += 1;
                    self.gates.fail("error", format!("retracted: {error}"));
                }
            }
            flags += u64::from(list.flagged(new).unwrap_or(false));
        }
        let eager = eager.len() as u64;
        self.gates.flags_max = self.gates.flags_max.max(flags);
        self.gates.eager_max = self.gates.eager_max.max(eager);
        if flags > eager {
            self.gates.flag_breaks += 1;
        }
    }

    fn tree_path(&self) -> Option<Path> {
        match &self.kind {
            Kind::Tree(_) => Some(Vec::new()),
            Kind::Map(fields) => fields
                .iter()
                .find(|(_, kind)| matches!(kind, Kind::Tree(_)))
                .map(|(key, _)| vec![Step::Key(key.clone())]),
            _ => None,
        }
    }

    fn parent(&self, path: &[Step], key: &Id) -> Option<Id> {
        self.head
            .list(path)
            .ok()
            .and_then(|list| list.holder(key).ok())
            .flatten()
    }

    fn ranked(&self, placed: &[(Path, Placed)]) -> Vec<Ranked> {
        let mut out: Vec<Ranked> = Vec::new();
        for (path, held) in placed {
            let ranked = match &held.op {
                OpForm::Text(TextOp::Insert { first, text, .. }) => Ranked::Insert {
                    path: path.clone(),
                    rank: held.rank,
                    first: *first,
                    text: text.clone(),
                },
                OpForm::Text(TextOp::Delete(_)) => Ranked::Delete {
                    path: path.clone(),
                    rank: held.rank,
                    len: held.len,
                },
                OpForm::Mark(op) => Ranked::Mark {
                    path: path.clone(),
                    rank: held.rank,
                    len: held.len,
                    key: op.key.clone(),
                    value: op.value.clone(),
                },
                OpForm::List(ListOp::Place { parent, items, .. }) => Ranked::Place {
                    path: path.clone(),
                    parent: *parent,
                    rank: held.rank,
                    items: items
                        .iter()
                        .map(|(key, content)| match content {
                            Content::Value(value) => (*key, Some(value.clone())),
                            Content::Item(item) => (*item, None),
                        })
                        .collect(),
                },
                OpForm::List(ListOp::Unplace {
                    target, retract, ..
                }) => Ranked::Unplace {
                    path: path.clone(),
                    parent: self.parent(path, target),
                    rank: held.rank,
                    len: held.len,
                    retract: *retract,
                },
                OpForm::List(ListOp::Retract(interval)) => Ranked::Unplace {
                    path: path.clone(),
                    parent: self.parent(path, &interval.first),
                    rank: held.rank,
                    len: held.len,
                    retract: true,
                },
                OpForm::Keyed(edit) => Ranked::Keyed {
                    path: path.clone(),
                    edit: keyed(edit),
                },
                OpForm::Drop(_) => continue,
            };
            Self::join(&mut out, ranked);
        }
        out
    }

    /// Consecutive deletes at one rank as one, as the old engine's walker emits them.
    fn join(out: &mut Vec<Ranked>, ranked: Ranked) {
        if let (
            Some(Ranked::Delete {
                path: held,
                rank,
                len,
            }),
            Ranked::Delete {
                path,
                rank: at,
                len: more,
            },
        ) = (out.last_mut(), &ranked)
        {
            if held == path && rank == at {
                *len += more;
                return;
            }
        }
        out.push(ranked);
    }

    fn coalesce(&self, ops: &[Canon]) -> Vec<Ranked> {
        let ids = &self.ids;
        let mut out: Vec<Ranked> = Vec::new();
        for canon in ops {
            let at = path(ids, &canon.path);
            let ranked = match &canon.op {
                Old::Insert {
                    rank, first, text, ..
                } => Ranked::Insert {
                    path: at,
                    rank: u64::from(*rank),
                    first: mapped(ids, first),
                    text: text.clone(),
                },
                Old::Delete { rank, len, .. } => Ranked::Delete {
                    path: at,
                    rank: u64::from(*rank),
                    len: u64::from(*len),
                },
                Old::Mark {
                    rank,
                    len,
                    key,
                    value,
                    ..
                } => Ranked::Mark {
                    path: at,
                    rank: u64::from(*rank),
                    len: u64::from(*len),
                    key: key.clone(),
                    value: value.clone(),
                },
                Old::Place {
                    parent,
                    rank,
                    items,
                    ..
                } => Ranked::Place {
                    path: at,
                    parent: parent.map(|id| mapped(ids, &id)),
                    rank: u64::from(*rank),
                    items: items
                        .iter()
                        .map(|(id, value)| (mapped(ids, id), value.clone()))
                        .collect(),
                },
                Old::Unplace {
                    parent,
                    rank,
                    len,
                    retract,
                    ..
                } => Ranked::Unplace {
                    path: at,
                    parent: parent.map(|id| mapped(ids, &id)),
                    rank: u64::from(*rank),
                    len: u64::from(*len),
                    retract: *retract,
                },
                Old::Assign { key, value } => Ranked::Keyed {
                    path: at,
                    edit: keyed(&KeyedEdit::Assign {
                        key: key.clone(),
                        value: value.clone(),
                    }),
                },
                Old::Unset { key } => Ranked::Keyed {
                    path: at,
                    edit: keyed(&KeyedEdit::Unset { key: key.clone() }),
                },
                Old::Add { value } => Ranked::Keyed {
                    path: at,
                    edit: keyed(&KeyedEdit::Add {
                        value: value.clone(),
                    }),
                },
                Old::Remove { value } => Ranked::Keyed {
                    path: at,
                    edit: keyed(&KeyedEdit::Remove {
                        value: value.clone(),
                    }),
                },
                Old::Count { value } => Ranked::Keyed {
                    path: at,
                    edit: keyed(&KeyedEdit::Count { value: *value }),
                },
                Old::Cell { value } => Ranked::Keyed {
                    path: at,
                    edit: keyed(&KeyedEdit::Cell {
                        value: value.clone(),
                    }),
                },
                Old::Clear => Ranked::Keyed {
                    path: at,
                    edit: keyed(&KeyedEdit::Clear),
                },
            };
            Self::join(&mut out, ranked);
        }
        out
    }

    /// Every sibling list's runs in the run codec, beside the placements' ops and scans.
    pub(crate) fn size(&self) -> String {
        let mut runs = Vec::new();
        if let Some(path) = self.list_path() {
            if let Ok(list) = self.head.list(&path) {
                for sibling in list.siblings() {
                    runs.extend(sibling.order.runs().unwrap_or_default());
                }
            }
        }
        let g = &self.gates;
        crate::size(&runs, (g.ops, g.op_bytes, g.scans))
    }

    /// Whether `writer`'s branch at floor `pin` reads a concurrent foreign item's right origin
    /// otherwise than the shared order does because the shared order's is a run of the writer's
    /// own that an override relocates: the divergence from the old walker documented under
    /// "coordinator: authored origins", whose placements the oracle gate exempts.
    fn relocated(&self, head: &Field, writer: Writer, base: u64, pin: u64) -> bool {
        let Some(path) = self.list_path() else {
            return false;
        };
        let Ok(list) = head.list(&path) else {
            return false;
        };
        list.siblings().any(|sibling| {
            let order = &sibling.order;
            let Ok(frame) = Frame::standing(order, writer, &sibling.overrides, pin) else {
                return false;
            };
            (0..frame.total()).any(|at| {
                shifted(order, &frame, at, writer, base, &self.relocations).unwrap_or(false)
            })
        })
    }

    pub(crate) fn hashes(&self) -> Hashes {
        self.hashes
    }
}

/// Whether the item at branch position `at` is a concurrent foreign one whose right origin, read
/// as `Integrate` reads it off the branch or as the shared order does, is a run of `writer`'s own
/// that an override relocates or has relocated (`relocations`): where it stood when the item
/// entered the writer's lane is not where it stands now.
fn shifted(
    order: &Order,
    frame: &Frame,
    at: u64,
    writer: Writer,
    base: u64,
    relocations: &HashSet<(Writer, Id)>,
) -> Result<bool, sequence::Error> {
    let Some(spot) = frame.seek(order, at)? else {
        return Ok(false);
    };
    if known(spot.tag().seq, spot.run.author(), base, writer) {
        return Ok(false);
    }
    let total = frame.total();
    let mut end = frame.end(order, at, spot.depth())?;
    while end < total {
        let Some(next) = frame.seek(order, end)? else {
            break;
        };
        if next.tag() <= spot.tag() {
            break;
        }
        end = frame.end(order, end, next.depth())?;
    }
    let branch = frame.undropped(order, end)?;
    let Some(shared) = order.seek(spot.total)? else {
        return Ok(false);
    };
    let mut end = order.end(&shared)?;
    while end < order.total() {
        let Some(next) = order.seek(end)? else {
            break;
        };
        if next.tag() <= shared.tag() {
            break;
        }
        end = order.end(&next)?;
    }
    let right = order.undropped(end)?;
    let own = |spot: Option<sequence::v2::Spot>| {
        spot.is_some_and(|spot| {
            spot.run.author() == writer
                && (spot.run.under().is_some() || relocations.contains(&(writer, spot.run.first)))
        })
    };
    Ok(own(order.seek(right)?) || own(frame.seek(order, branch)?))
}
