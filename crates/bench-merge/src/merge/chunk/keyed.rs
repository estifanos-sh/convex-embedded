//! Keyed values over the chunk core (build2.md §6, `sequence::chunk::keyed`): a deployment folding
//! rows of keyed ops in commit order into a directory of entry chunks, and writers that author
//! every change as a whole-value write against a head they last received, up to `stale` folds
//! old, diffed into assigns, unsets, counts, adds, removes and reaches. Each config's root is an
//! object (a count, a set, a cell and plain keys, and a nested object holding a count and a set),
//! a count, a set or a cell.
//!
//! The oracle reads intents, never the core: a count is the sum of every increment its writers
//! meant; each set member written is unique or one of three shared ones, and stands exactly when
//! the last committed write that added or removed it added it; a cell and a plain key hold the
//! last committed value; the nested object stands while a write reached it after the last
//! committed write that dropped it, its count the increments since. Every head is checked after
//! every fold, and every chunk and the directory read back from their bytes.
//!
//! The `unordered` control folds each round's rows in the reverse of their commit order while the
//! oracle reads them in commit order: it must fail. `packages/embedded/bench/walker/chunkkeyed.ts`
//! is the same harness over the TypeScript core.

use std::collections::{BTreeMap, HashMap};

use sequence::chunk::fold::{Bound, Chunks, Content, Fold};
use sequence::chunk::key::Inc;
use sequence::chunk::keyed::{self, Directory, Slots};
use sequence::chunk::map::Maps;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::router::Router;
use sequence::{Key, Kind};
use serde_json::json;
use value::{Object, Value};

use super::world::{Out, Random, fault, ratio};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Root {
    Object,
    Count,
    Set,
    Cell,
}

impl Root {
    const fn name(self) -> &'static str {
        match self {
            Self::Object => "object",
            Self::Count => "count",
            Self::Set => "set",
            Self::Cell => "cell",
        }
    }

    fn kind(self) -> Kind {
        match self {
            Self::Object => Kind::Map(vec![
                (
                    "meta".to_owned(),
                    Kind::Map(vec![
                        ("labels".to_owned(), Kind::Set),
                        ("votes".to_owned(), Kind::Count),
                    ]),
                ),
                ("n".to_owned(), Kind::Count),
                ("tags".to_owned(), Kind::Set),
                ("title".to_owned(), Kind::Cell),
            ]),
            Self::Count => Kind::Count,
            Self::Set => Kind::Set,
            Self::Cell => Kind::Cell,
        }
    }
}

pub(super) struct Config {
    root: Root,
    writers: usize,
    rounds: usize,
    stale: usize,
}

pub(super) const CONFIGS: [Config; 9] = [
    Config {
        root: Root::Object,
        writers: 10,
        rounds: 20,
        stale: 0,
    },
    Config {
        root: Root::Object,
        writers: 10,
        rounds: 20,
        stale: 3,
    },
    Config {
        root: Root::Object,
        writers: 100,
        rounds: 6,
        stale: 2,
    },
    Config {
        root: Root::Count,
        writers: 10,
        rounds: 20,
        stale: 3,
    },
    Config {
        root: Root::Count,
        writers: 100,
        rounds: 6,
        stale: 2,
    },
    Config {
        root: Root::Set,
        writers: 10,
        rounds: 20,
        stale: 3,
    },
    Config {
        root: Root::Set,
        writers: 100,
        rounds: 6,
        stale: 2,
    },
    Config {
        root: Root::Cell,
        writers: 10,
        rounds: 20,
        stale: 3,
    },
    Config {
        root: Root::Cell,
        writers: 100,
        rounds: 6,
        stale: 2,
    },
];

/// The members every writer may add or remove, beside the unique ones it adds.
const SHARED: [&str; 3] = ["x", "y", "z"];

/// A keyed chunk's bound: build3.md §9's C, and the search's, small so its containers split
/// and an unset strips across chunks.
const BOUND: Bound = Bound {
    bytes: 4096,
    chars: 4096,
    runs: Bound::RUNS,
};

const SEARCHED: Bound = Bound {
    bytes: 96,
    chars: 4096,
    runs: Bound::RUNS,
};

#[derive(Default)]
struct Store {
    slots: HashMap<Inc, Slots>,
}

impl Chunks for Store {
    fn read(&mut self, inc: Inc) -> Result<sequence::chunk::codec::Chunk, sequence::Error> {
        Err(sequence::Error::missing(format!("chunk {inc}")))
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, sequence::Error> {
        self.slots
            .get(&number)
            .cloned()
            .ok_or_else(|| sequence::Error::missing(format!("keyed chunk {number}")))
    }
}

/// A keyed container on the deployment.
struct Container {
    kind: Kind,
    bound: Bound,
    directory: Directory,
    store: Store,
    next: Inc,
    version: u32,
    documents: usize,
    ops: usize,
    splits: usize,
}

impl Container {
    fn new(kind: Kind, bound: Bound) -> Self {
        let mut store = Store::default();
        store.slots.insert(1, Slots::new(1, Vec::new()));
        Self {
            kind,
            bound,
            directory: Directory::empty(1),
            store,
            next: 1,
            version: 1,
            documents: 0,
            ops: 0,
            splits: 0,
        }
    }

    /// One fold of `rows` in the order given.
    fn fold(&mut self, rows: &[&Row]) -> Out<()> {
        let maps = Maps::default();
        let mut fold = Fold::new(Content::Keyed, Router::default(), &maps, &mut self.store)
            .keyed(self.directory.clone(), self.kind.clone());
        for row in rows {
            for op in &row.ops {
                self.ops += 1;
                fold.step(op, &[0]).map_err(fault)?;
            }
        }
        let folded = fold
            .finish(&self.bound, &mut self.next, self.version)
            .map_err(fault)?;
        self.documents += folded.documents;
        self.splits += folded.splits;
        for slots in folded.slots {
            self.store.slots.insert(slots.number, slots);
        }
        self.directory = folded.directory;
        self.version += 1;
        Ok(())
    }

    fn chunks(&self) -> Vec<&Slots> {
        self.directory
            .shelves()
            .iter()
            .filter_map(|shelf| self.store.slots.get(&shelf.number))
            .collect()
    }

    fn render(&self) -> Out<Value> {
        keyed::render(&self.kind, &self.chunks()).map_err(fault)
    }

    /// The head a writer reads: its value and the entry chunks it was rendered from, which a
    /// write against it diffs.
    fn head(&self) -> Out<(Value, Vec<Slots>)> {
        Ok((self.render()?, self.chunks().into_iter().cloned().collect()))
    }

    /// The ops that take `slots`, a head of this container, to `written`.
    fn diff(&self, slots: &[Slots], written: &Value) -> Out<Vec<Op>> {
        let slots: Vec<&Slots> = slots.iter().collect();
        keyed::diff(&self.kind, &slots, written).map_err(fault)
    }

    /// The directory's and every chunk's bytes, FNV-1a, for the ports to compare: the chunk bytes
    /// and the directory's.
    fn digest(&self, hash: &mut u32) -> Out<(usize, usize)> {
        let mut out = value::Writer::new();
        self.directory.write(&mut out).map_err(fault)?;
        let mut all = out.finish();
        let directory = all.len();
        let mut chunks = 0;
        for slots in self.chunks() {
            let encoded = slots.encode();
            chunks += encoded.len();
            all.extend(encoded);
        }
        for byte in all {
            *hash = (*hash ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
        Ok((chunks, directory))
    }

    /// Every chunk and the directory read back from their bytes to the same bytes.
    fn reread(&self) -> Out<()> {
        for slots in self.chunks() {
            let bytes = slots.encode();
            let again = Slots::decode(&bytes, slots.number)
                .map_err(|error| format!("keyed chunk {}: {error}", slots.number))?;
            if again != *slots {
                return Err(format!("keyed chunk {} read back apart", slots.number));
            }
        }
        let mut out = value::Writer::new();
        self.directory.write(&mut out).map_err(fault)?;
        let bytes = out.finish();
        let mut reader = value::Reader::new(&bytes);
        let directory =
            Directory::read(&mut reader).map_err(|error| format!("directory: {error}"))?;
        reader.finish().map_err(|error| error.to_string())?;
        if directory != self.directory {
            return Err("the directory read back apart".to_owned());
        }
        Ok(())
    }
}

/// What one write meant, as its author decided it: never read from the core.
#[derive(Clone, Default)]
struct Intent {
    count: i64,
    /// Each member it added (true) or removed (false).
    members: Vec<(String, bool)>,
    /// The cell's or `title`'s value it assigned.
    cell: Option<Value>,
    /// `a` assigned, and `b` assigned or unset.
    a: Option<Value>,
    b: Option<Toggle>,
    /// The nested object dropped; its count's increment and its set's members, each when the
    /// write changed it or wrote it where the view had none.
    dropped: bool,
    votes: Option<i64>,
    labels: Option<Vec<(String, bool)>>,
}

/// A plain key's write: its value, or unset.
#[derive(Clone)]
enum Toggle {
    Assign(Value),
    Unset,
}

/// The nested object as the oracle holds it: its count and its set, each once a write reached it.
type Meta = (Option<i64>, Option<BTreeMap<String, bool>>);

/// What the oracle expects the head to render.
#[derive(Default)]
struct Expected {
    count: i64,
    members: BTreeMap<String, bool>,
    cell: Option<Value>,
    a: Option<Value>,
    b: Option<Value>,
    meta: Option<Meta>,
    increments: usize,
}

impl Expected {
    fn commit(&mut self, intent: &Intent) {
        self.count += intent.count;
        self.increments += usize::from(intent.count != 0);
        for (member, present) in &intent.members {
            self.members.insert(member.clone(), *present);
        }
        if let Some(value) = &intent.cell {
            self.cell = Some(value.clone());
        }
        if let Some(value) = &intent.a {
            self.a = Some(value.clone());
        }
        match &intent.b {
            Some(Toggle::Assign(value)) => self.b = Some(value.clone()),
            Some(Toggle::Unset) => self.b = None,
            None => {}
        }
        if intent.dropped {
            self.meta = None;
        }
        if intent.votes.is_some() || intent.labels.is_some() {
            let (votes, labels) = self.meta.get_or_insert_with(Default::default);
            if let Some(by) = intent.votes {
                *votes = Some(votes.unwrap_or(0) + by);
            }
            if let Some(meant) = &intent.labels {
                let labels = labels.get_or_insert_with(BTreeMap::new);
                for (member, present) in meant {
                    labels.insert(member.clone(), *present);
                }
            }
        }
    }

    fn set(members: &BTreeMap<String, bool>) -> Value {
        let mut held: Vec<(Vec<u8>, Value)> = members
            .iter()
            .filter(|(_, present)| **present)
            .map(|(member, _)| {
                let value = Value::String(member.clone());
                (sequence::Key::of(&value), value)
            })
            .collect();
        held.sort_by(|a, b| a.0.cmp(&b.0));
        Value::Array(held.into_iter().map(|(_, value)| value).collect())
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "sums this harness keeps below 2^53"
    )]
    fn value(&self, root: Root) -> Value {
        match root {
            Root::Count => Value::Float64(self.count as f64),
            Root::Set => Self::set(&self.members),
            Root::Cell => self.cell.clone().unwrap_or(Value::Null),
            Root::Object => {
                let mut object = Object::new();
                if let Some(a) = &self.a {
                    object.insert("a", a.clone());
                }
                if let Some(b) = &self.b {
                    object.insert("b", b.clone());
                }
                if let Some((votes, labels)) = &self.meta {
                    let mut meta = Object::new();
                    if let Some(labels) = labels {
                        meta.insert("labels", Self::set(labels));
                    }
                    if let Some(votes) = votes {
                        meta.insert("votes", Value::Float64(*votes as f64));
                    }
                    object.insert("meta", Value::Object(meta));
                }
                object.insert("n", Value::Float64(self.count as f64));
                object.insert("tags", Self::set(&self.members));
                if let Some(title) = &self.cell {
                    object.insert("title", title.clone());
                }
                Value::Object(object)
            }
        }
    }
}

/// A writer's authoring: its own counter of unique values.
struct Author<'a> {
    random: &'a mut Random,
    fresh: &'a mut u64,
}

impl Author<'_> {
    fn fresh(&mut self) -> String {
        *self.fresh += 1;
        format!("u{}", self.fresh)
    }

    #[expect(clippy::cast_possible_wrap, reason = "below 9")]
    fn increment(&mut self) -> i64 {
        self.random.below(9) as i64 - 3
    }

    /// A set's members after a write over `view`'s: a shared one toggled, a unique one it saw
    /// removed, a unique one added and a member written twice, each by chance, so each member it
    /// meant to change it changed.
    fn members(&mut self, view: Option<&Value>, meant: &mut Vec<(String, bool)>) -> Value {
        let mut members: Vec<Value> = match view {
            Some(Value::Array(members)) => members.clone(),
            _ => Vec::new(),
        };
        if self.random.next() < 0.3 {
            let shared = SHARED[self.random.below(SHARED.len())];
            let held = members
                .iter()
                .position(|member| matches!(member, Value::String(held) if held == shared));
            if let Some(at) = held {
                members.remove(at);
                meant.push((shared.to_owned(), false));
            } else {
                members.push(Value::String(shared.to_owned()));
                meant.push((shared.to_owned(), true));
            }
        }
        let unique: Vec<usize> = members
            .iter()
            .enumerate()
            .filter(|(_, member)| {
                !matches!(member, Value::String(member) if SHARED.contains(&member.as_str()))
            })
            .map(|(at, _)| at)
            .collect();
        if !unique.is_empty() && self.random.next() < 0.3 {
            let at = unique
                .get(self.random.below(unique.len()))
                .copied()
                .unwrap_or(0);
            if let Value::String(member) = members.remove(at) {
                meant.push((member, false));
            }
        }
        if self.random.next() < 0.6 {
            let member = self.fresh();
            meant.push((member.clone(), true));
            members.push(Value::String(member));
        }
        if !members.is_empty() && self.random.next() < 0.2 {
            let at = self.random.below(members.len());
            if let Some(twice) = members.get(at).cloned() {
                members.push(twice);
            }
        }
        Value::Array(members)
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "sums this harness keeps below 2^53"
    )]
    fn count(view: Option<&Value>, by: i64) -> Value {
        let held = match view {
            Some(Value::Float64(held)) => *held,
            _ => 0.0,
        };
        Value::Float64(held + by as f64)
    }

    /// A whole value written over `view`, and what it meant.
    fn write(&mut self, root: Root, view: &Value) -> (Value, Intent) {
        let mut intent = Intent::default();
        let written = match root {
            Root::Count => {
                intent.count = self.increment();
                Self::count(Some(view), intent.count)
            }
            Root::Set => self.members(Some(view), &mut intent.members),
            Root::Cell => {
                let value = Value::String(self.fresh());
                intent.cell = Some(value.clone());
                value
            }
            Root::Object => self.object(view, &mut intent),
        };
        (written, intent)
    }

    #[expect(clippy::cast_precision_loss, reason = "a unique value below 2^53")]
    fn object(&mut self, view: &Value, intent: &mut Intent) -> Value {
        let mut object = match view {
            Value::Object(object) => object.clone(),
            _ => Object::new(),
        };
        intent.count = self.increment();
        object.insert("n", Self::count(object.get("n"), intent.count));
        let tags = self.members(object.get("tags"), &mut intent.members);
        object.insert("tags", tags);
        if self.random.next() < 0.3 {
            let title = Value::String(self.fresh());
            intent.cell = Some(title.clone());
            object.insert("title", title);
        }
        if self.random.next() < 0.3 {
            *self.fresh += 1;
            let a = Value::Float64(*self.fresh as f64);
            intent.a = Some(a.clone());
            object.insert("a", a);
        }
        if self.random.next() < 0.3 {
            if object.remove("b").is_some() {
                intent.b = Some(Toggle::Unset);
            } else {
                let b = Value::String(self.fresh());
                intent.b = Some(Toggle::Assign(b.clone()));
                object.insert("b", b);
            }
        }
        match object.remove("meta") {
            Some(_) if self.random.next() < 0.05 => intent.dropped = true,
            Some(Value::Object(mut meta)) => {
                if self.random.next() < 0.5 {
                    let by = self.increment();
                    let fresh = !meta.contains_key("votes");
                    meta.insert("votes", Self::count(meta.get("votes"), by));
                    if by != 0 || fresh {
                        intent.votes = Some(by);
                    }
                }
                if self.random.next() < 0.5 {
                    let mut meant = Vec::new();
                    let fresh = !meta.contains_key("labels");
                    let labels = self.members(meta.get("labels"), &mut meant);
                    meta.insert("labels", labels);
                    if !meant.is_empty() || fresh {
                        intent.labels = Some(meant);
                    }
                }
                object.insert("meta", Value::Object(meta));
            }
            Some(other) => {
                object.insert("meta", other);
            }
            None if self.random.next() < 0.3 => {
                let mut meta = Object::new();
                let by = self.increment();
                intent.votes = Some(by);
                meta.insert("votes", Self::count(None, by));
                let mut meant = Vec::new();
                meta.insert("labels", self.members(None, &mut meant));
                intent.labels = Some(meant);
                object.insert("meta", Value::Object(meta));
            }
            None => {}
        }
        Value::Object(object)
    }
}

/// One seed's run; answers its first fault, if any.
struct Run {
    records: usize,
    increments: usize,
    container: Container,
}

fn run(config: &Config, seed: u32, unordered: bool) -> Out<(Run, Option<String>)> {
    let mut random = Random::new(seed.wrapping_mul(2_654_435_761) ^ 0x6b65_7973);
    let mut fresh = 0;
    let mut container = Container::new(config.root.kind(), SEARCHED);
    let mut heads = vec![container.head()?];
    let mut expected = Expected::default();
    let mut records = 0;
    for round in 0..config.rounds {
        let mut written = Vec::with_capacity(config.writers);
        for _ in 0..config.writers {
            let lag = random.below(config.stale + 1).min(heads.len() - 1);
            let (view, slots) = heads.get(heads.len() - 1 - lag).cloned().ok_or("no head")?;
            let mut author = Author {
                random: &mut random,
                fresh: &mut fresh,
            };
            let (value, intent) = author.write(config.root, &view);
            let ops = container.diff(&slots, &value)?;
            let row = Row { ops };
            let again = Row::decode(&row.encode(Row::OWN).map_err(fault)?, Row::OWN)
                .map_err(|error| error.to_string())?;
            if again != row {
                return Ok((
                    Run {
                        records,
                        increments: expected.increments,
                        container,
                    },
                    Some(format!("round {round}: a row read back apart")),
                ));
            }
            written.push((row, intent));
        }
        let mut order: Vec<usize> = (0..written.len()).collect();
        for at in (1..order.len()).rev() {
            order.swap(at, random.below(at + 1));
        }
        for &at in &order {
            if let Some((_, intent)) = written.get(at) {
                expected.commit(intent);
            }
        }
        if unordered {
            order.reverse();
        }
        let rows: Vec<&Row> = order
            .iter()
            .filter_map(|&at| written.get(at).map(|(row, _)| row))
            .collect();
        records += rows.len();
        container.fold(&rows)?;
        container.reread()?;
        let head = container.render()?;
        let want = expected.value(config.root);
        if head.encode() != want.encode() {
            return Ok((
                Run {
                    records,
                    increments: expected.increments,
                    container,
                },
                Some(format!("round {round}: the head is not the oracle's")),
            ));
        }
        heads.push((head, container.chunks().into_iter().cloned().collect()));
    }
    Ok((
        Run {
            records,
            increments: expected.increments,
            container,
        },
        None,
    ))
}

/// One line a config: its failures over `seeds`, its counts and a digest of every seed's final
/// chunks and directory.
pub(super) fn search(config: &Config, seeds: u32, unordered: bool) -> serde_json::Value {
    let mut failures = 0;
    let mut first = None;
    let mut hash = 0x811c_9dc5_u32;
    let (mut records, mut ops, mut documents, mut increments, mut splits) = (0, 0, 0, 0, 0);
    let (mut chunk_bytes, mut directory_bytes) = (0, 0);
    for seed in 0..seeds {
        let Ok((run, fault)) = run(config, seed, unordered) else {
            failures += 1;
            first.get_or_insert_with(|| format!("seed {seed}: the core refused"));
            continue;
        };
        if let Some(fault) = fault {
            failures += 1;
            first.get_or_insert_with(|| format!("seed {seed}: {fault}"));
        }
        records += run.records;
        increments += run.increments;
        ops += run.container.ops;
        documents += run.container.documents;
        splits += run.container.splits;
        let Ok((chunks, directory)) = run.container.digest(&mut hash) else {
            failures += 1;
            first.get_or_insert_with(|| format!("seed {seed}: a chunk the codec refused"));
            continue;
        };
        chunk_bytes += chunks;
        directory_bytes += directory;
    }
    let mut line = json!({
        "keyed": config.root.name(),
        "writers": config.writers,
        "rounds": config.rounds,
        "stale": config.stale,
        "control": if unordered { "unordered" } else { "none" },
        "seeds": seeds,
        "failures": failures,
        "records": records,
        "ops": ops,
        "increments": increments,
        "docsAnOp": ratio(documents, ops),
        "splits": splits,
        "chunkBytes": chunk_bytes,
        "directoryBytes": directory_bytes,
        "digest": format!("{hash:08x}"),
    });
    if let (Some(first), Some(object)) = (first, line.as_object_mut()) {
        object.insert("first".to_owned(), json!(first));
    }
    line
}

/// A set of `members` seeded by one deployment write, then `rounds` rounds of `writers` writes,
/// each adding a unique member, removing one it saw, assigning `a` and incrementing `n`, against
/// heads at most one fold old: the documents an op, the count against every increment and the
/// set against every member meant.
#[expect(
    clippy::too_many_lines,
    reason = "one measured run: the seed, the rounds and their line read in order"
)]
pub(super) fn cost(members: usize, writers: usize) -> Out<serde_json::Value> {
    let rounds = 10;
    let mut random = Random::new(0x636f_7374);
    let mut container = Container::new(Root::Object.kind(), BOUND);
    let mut fresh = 0_u64;
    let mut expected = Expected::default();
    let mut seed = Object::new();
    let mut tags = Vec::with_capacity(members);
    for _ in 0..members {
        fresh += 1;
        let member = format!("u{fresh}");
        expected.members.insert(member.clone(), true);
        tags.push(Value::String(member));
    }
    seed.insert("n", Value::Float64(0.0));
    seed.insert("tags", Value::Array(tags));
    let row = Row {
        ops: container.diff(&[], &Value::Object(seed))?,
    };
    container.fold(&[&row])?;
    let (seeded_ops, seeded_documents) = (container.ops, container.documents);
    let mut heads = vec![container.head()?];
    let (mut records, mut row_bytes) = (0, 0);
    for _ in 0..rounds {
        let mut written = Vec::with_capacity(writers);
        for _ in 0..writers {
            let lag = random.below(2).min(heads.len() - 1);
            let (view, slots) = heads.get(heads.len() - 1 - lag).cloned().ok_or("no head")?;
            let Value::Object(mut object) = view else {
                return Err("an object's head that is not an object".to_owned());
            };
            let mut intent = Intent::default();
            let mut author = Author {
                random: &mut random,
                fresh: &mut fresh,
            };
            intent.count = author.increment();
            object.insert("n", Author::count(object.get("n"), intent.count));
            let Some(Value::Array(mut held)) = object.remove("tags") else {
                return Err("a head with no tags".to_owned());
            };
            let member = author.fresh();
            intent.members.push((member.clone(), true));
            if !held.is_empty() {
                let at = author.random.below(held.len());
                if let Value::String(gone) = held.remove(at) {
                    intent.members.push((gone, false));
                }
            }
            held.push(Value::String(member));
            object.insert("tags", Value::Array(held));
            *author.fresh += 1;
            #[expect(clippy::cast_precision_loss, reason = "a unique value below 2^53")]
            let a = Value::Float64(*author.fresh as f64);
            intent.a = Some(a.clone());
            object.insert("a", a);
            let ops = container.diff(&slots, &Value::Object(object))?;
            let row = Row { ops };
            row_bytes += row.encode(Row::OWN).map_err(fault)?.len();
            written.push((row, intent));
        }
        let mut order: Vec<usize> = (0..written.len()).collect();
        for at in (1..order.len()).rev() {
            order.swap(at, random.below(at + 1));
        }
        for &at in &order {
            if let Some((_, intent)) = written.get(at) {
                expected.commit(intent);
            }
        }
        let rows: Vec<&Row> = order
            .iter()
            .filter_map(|&at| written.get(at).map(|(row, _)| row))
            .collect();
        records += rows.len();
        container.fold(&rows)?;
        heads.push(container.head()?);
    }
    let head = heads.last().map_or(Value::Null, |(head, _)| head.clone());
    let want = expected.value(Root::Object);
    let (n, wanted) = match (&head, &want) {
        (Value::Object(head), Value::Object(want)) => {
            (head.get("n").cloned(), want.get("n").cloned())
        }
        _ => (None, None),
    };
    let tags = |value: &Value| match value {
        Value::Object(object) => object.get("tags").map(Value::encode),
        _ => None,
    };
    let (ops, documents) = (
        container.ops - seeded_ops,
        container.documents - seeded_documents,
    );
    let mut hash = 0x811c_9dc5_u32;
    let (chunk_bytes, directory_bytes) = container.digest(&mut hash)?;
    Ok(json!({
        "keyedcost": members,
        "writers": writers,
        "records": records,
        "ops": ops,
        "docsAnOp": ratio(documents, ops),
        "chunks": container.directory.shelves().len(),
        "chunkBytes": chunk_bytes,
        "directoryBytes": directory_bytes,
        "rowBytesARecord": ratio(row_bytes, records),
        "increments": expected.increments,
        "countExact": n.is_some() && n.map(|n| n.encode()) == wanted.map(|n| n.encode()),
        "setExact": tags(&head).is_some() && tags(&head) == tags(&want),
    }))
}

/// What a hostile or long-lived container must still answer, one line the ports print alike: a
/// count's difference read at the bound of 2^53 - 1 and past it, a nested container's key reached
/// and unset as a declared map's head while an assign of it is refused
/// (docs/spec/fields/kinds.yaml, Nesting), and a count summed past 2^53 exact, as the integer sum
/// made a float once (docs/spec/fields/conflicts.yaml, Exact).
pub(super) fn hostile() -> Out<serde_json::Value> {
    let spelled = |difference: i64| {
        let mut out = value::Writer::new();
        keyed::Edit::Count(difference).write(&mut out);
        out.finish()
    };
    let read = |difference: i64| {
        let bytes = spelled(difference);
        let mut reader = value::Reader::new(&bytes);
        keyed::Edit::read(&mut reader).is_ok()
    };
    let bound = (1_i64 << 53) - 1;
    let mut nested = Container::new(Kind::Map(vec![("t".to_owned(), Kind::Text)]), SEARCHED);
    let row = |edit: keyed::Edit| Row {
        ops: vec![Op::Keyed {
            path: vec!["t".to_owned()],
            edit,
        }],
    };
    let object = |text: Option<&str>| {
        let mut out = value::Object::new();
        if let Some(text) = text {
            out.insert("t", Value::String(text.to_owned()));
        }
        Value::Object(out)
    };
    nested.fold(&[&row(keyed::Edit::Reach)])?;
    let reached = nested.render()? == object(Some(""));
    nested.fold(&[&row(keyed::Edit::Unset)])?;
    let unset = nested.render()? == object(None);
    let refused = nested
        .fold(&[&row(keyed::Edit::Assign(Value::String("x".to_owned())))])
        .is_err();
    let mut count = Container::new(Kind::Count, SEARCHED);
    let steps = [bound, bound, 2, 1, 1, 1];
    let rows: Vec<Row> = steps
        .iter()
        .map(|difference| Row {
            ops: vec![Op::Keyed {
                path: Vec::new(),
                edit: keyed::Edit::Count(*difference),
            }],
        })
        .collect();
    for row in &rows {
        count.fold(&[row])?;
    }
    let exact: i128 = steps.iter().copied().map(i128::from).sum();
    #[expect(
        clippy::cast_precision_loss,
        reason = "the float the exact sum makes once"
    )]
    let want = exact as f64;
    let held = match count.render()? {
        Value::Float64(held) => held,
        other => return Err(format!("a count rendered {other:?}")),
    };
    let keys = keys();
    Ok(json!({
        "hostile": "keyed",
        "boundRead": read(bound),
        "negativeBoundRead": read(-bound),
        "pastBoundRead": read(bound + 1),
        "pastNegativeBoundRead": read(-bound - 1),
        "pastBoundBytes": spelled(bound + 1),
        "pastNegativeBoundBytes": spelled(-bound - 1),
        "nestedReached": reached,
        "nestedUnset": unset,
        "nestedAssignRefused": refused,
        "sumExact": held.to_bits() == want.to_bits(),
        "sum": held,
        "emptyNameRound": keys[0],
        "protoKept": keys[1],
        "minimalRound": keys[2],
        "nonMinimalRefused": keys[3],
        "pendingRefused": keys[4],
    }))
}

/// What a set member's key must answer: an empty or `__proto__` field name and each int64 read
/// back, a key spelling an int64 in more bytes than its fewest refused, and a member holding a
/// commit timestamp refused by a write (docs/spec/fields/kinds.yaml, Diff).
fn keys() -> [bool; 5] {
    let object = |fields: Vec<(&str, Value)>| {
        let mut out = value::Object::new();
        for (name, field) in fields {
            out.insert(name, field);
        }
        Value::Object(out)
    };
    let round = |value: &Value| Key::decode(&Key::of(value)).as_ref() == Some(value);
    let named = [
        object(vec![("", Value::Int64(1))]),
        object(vec![
            ("", object(vec![("", Value::Null)])),
            ("a", Value::Int64(2)),
        ]),
        Value::Array(vec![object(vec![("", Value::Null)]), Value::Int64(3)]),
    ];
    let empty_name_round = named.iter().all(round);
    let proto_kept = round(&object(vec![("__proto__", Value::Int64(1))]));
    let minimal_round = [
        i64::MIN,
        -32_769,
        -129,
        -128,
        -1,
        1,
        127,
        128,
        32_768,
        i64::MAX,
    ]
    .into_iter()
    .all(|value| round(&Value::Int64(value)));
    let non_minimal_refused = [
        &[0x09, 0x80][..],
        &[0x09, 0x00],
        &[0x0a, 0x00, 0x05],
        &[0x07, 0x7f],
        &[0x0b, 0x00, 0x00, 0x00, 0x05],
    ]
    .into_iter()
    .all(|bytes| Key::decode(bytes).is_none());
    let set = Container::new(Kind::Set, SEARCHED);
    let pending_refused = [
        Value::CommitTs,
        object(vec![("a", Value::Array(vec![Value::CommitTs]))]),
    ]
    .into_iter()
    .all(|member| set.diff(&[], &Value::Array(vec![member])).is_err());
    [
        empty_name_round,
        proto_kept,
        minimal_round,
        non_minimal_refused,
        pending_refused,
    ]
}
