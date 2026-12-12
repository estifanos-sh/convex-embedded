//! `bench-store twin inserts [inserts]`: the `inserts` product check hand built, which a drawn
//! history cannot reach (its calls are never cut and its lists stay under a chunk's bound). A
//! device inserts `inserts` items one after another, each after the last, into a list nested in
//! an object (writing the id it minted for the row, the deployment filing each row under its
//! hosted id: `Ran::More`), a tree nested in an object, or a list of objects, the field's one
//! container. Its push lane sends a call every `every` inserts while the device writes on, and
//! the call's room ends after `room` records: the rest go first in the next call as minted
//! (`Verdict::NotRun`). One call's fold re-keys the container past the bound more than once, so
//! its answer carries the map of a chunk made and retired since the device's version, which
//! reaches the container through the map that made it (docs/spec/fields/log.yaml, Repointed). The
//! device's view must read after every answer, and every device's view be the deployment's, every
//! item in it once. `twin rekeyed [from] [count]`: each seed's drawn case alone, which every
//! history also runs.

use std::collections::{BTreeSet, HashSet};

use remote::held::{Answer, Call, Chunks, Delivery, Verdict};
use storage::held::Mutation;
use value::{Object, Value};

use super::deployment::{Deployment, Judge, Ran, held};
use super::drain::{broke, landed, mint, none, refusals, scratch, since};
use super::history::Random;
use super::ids::{hosted, written};
use super::{Device, NAME, Out};

/// A Convex id's length: past the chunk bound in bytes at about 130 items, as the live check's.
const ID: usize = 32;
/// A drawn block's id and every object item's `k`: one call's 64 records past twice the chunk
/// bound in bytes, so its fold cuts a chunk it made again.
const TOKEN: usize = 160;

/// The shapes `twin inserts` runs, each a call every `every` inserts (0: once, after the last)
/// and its room.
const SHAPES: [(usize, usize); 6] = [(1, 64), (8, 5), (40, 33), (100, 64), (0, 64), (0, 40)];
/// A drawn case's least inserts and how many more it draws, and its shapes: those whose calls
/// carry a chain of maps in every nest.
const DRAWN: (usize, usize) = (100, 61);
const CHAINED: [(usize, usize); 4] = [(40, 33), (100, 64), (0, 64), (0, 40)];

/// Where the inserted items stand: a plain-value list nested in an object, a tree of objects
/// nested in an object, or a list of objects that is the field's one container.
#[derive(Clone, Copy)]
enum Nest {
    Blocks,
    Nodes,
    Items,
}

impl Nest {
    const ALL: [Self; 3] = [Self::Blocks, Self::Nodes, Self::Items];

    const fn name(self) -> &'static str {
        match self {
            Self::Blocks => "list in an object",
            Self::Nodes => "tree in an object",
            Self::Items => "list of objects",
        }
    }

    fn schema(self) -> sequence::Kind {
        use sequence::Kind;
        let item = || Box::new(Kind::Map(Vec::new()));
        match self {
            Self::Blocks => Kind::Map(vec![(
                "blocks".to_owned(),
                Kind::List(Box::new(Kind::Value)),
            )]),
            Self::Nodes => Kind::Map(vec![("nodes".to_owned(), Kind::Tree(item()))]),
            Self::Items => Kind::List(item()),
        }
    }

    fn empty(self) -> Value {
        match self {
            Self::Blocks | Self::Nodes => Value::Object(Object::with_capacity(0)),
            Self::Items => Value::Array(Vec::new()),
        }
    }

    fn items(self, view: &Value) -> Vec<Value> {
        let held = match (self, view) {
            (Self::Blocks, Value::Object(body)) => body.get("blocks"),
            (Self::Nodes, Value::Object(body)) => body.get("nodes"),
            (Self::Items, items) => Some(items),
            _ => None,
        };
        match held {
            Some(Value::Array(items)) => items.clone(),
            _ => Vec::new(),
        }
    }

    /// Each item's own token: a block's id, an object's `k`.
    fn tokens(self, view: &Value) -> Vec<String> {
        self.items(view)
            .iter()
            .map(|item| match item {
                Value::String(id) => id.clone(),
                Value::Object(fields) => match fields.get("k") {
                    Some(Value::String(k)) => k.clone(),
                    _ => "?".to_owned(),
                },
                _ => "?".to_owned(),
            })
            .collect()
    }

    /// The device writes item `at` after the last: a tree's node under the node a quarter of the
    /// way down.
    fn insert(self, device: &mut Device, at: usize, width: usize) -> Out<()> {
        let view = device.read()?;
        if let Self::Blocks = self {
            let mut next = self.tokens(&view);
            next.push(minted(at, width));
            written(device, &next)?;
            return Ok(());
        }
        let mut items = self.items(&view);
        let mut item = Object::with_capacity(2);
        item.insert("k", Value::String(minted(at, TOKEN)));
        if let Self::Nodes = self
            && at > 0
            && let Some(Value::Object(parent)) = items.get((at - 1) / 4)
            && let Some(id) = parent.get("_id")
        {
            item.insert("parent", id.clone());
        }
        items.push(Value::Object(item));
        let next = match self {
            Self::Items => Value::Array(items),
            _ => Value::Object(Object::from([("nodes".to_owned(), Value::Array(items))])),
        };
        let field = device.field()?;
        let version = field.sequence();
        let counter = field
            .write(&next, version, (0, Mutation::default()), &mut || Ok(true))
            .map_err(held)?
            .ok_or("the insert changed nothing")?;
        device.queue.push(counter);
        device.persist()
    }
}

fn minted(at: usize, width: usize) -> String {
    format!("m{at:0>width$}", width = width - 1)
}

/// What the cases counted.
#[derive(Default)]
pub(super) struct Rekeyed {
    pub cases: u64,
    /// Cases by [`Nest`].
    pub nests: [u64; 3],
    pub commits: u64,
    pub cut: u64,
    /// Answers carrying a map of an incarnation made and retired since the device's version, and
    /// the cases none of whose answers did.
    pub chained: u64,
    pub unchained: u64,
}

impl Rekeyed {
    pub(super) fn add(&mut self, other: &Self) {
        self.cases += other.cases;
        for (held, more) in self.nests.iter_mut().zip(other.nests) {
            *held += more;
        }
        self.commits += other.commits;
        self.cut += other.cut;
        self.chained += other.chained;
        self.unchained += other.unchained;
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} re-keyed insert cases ({} list in an object, {} tree in an object, {} list of objects; {} commits, {} records cut), {} answers carrying a map of a chunk made and retired since the device's version, {} cases none did (log.yaml, Repointed)",
            self.cases,
            self.nests[0],
            self.nests[1],
            self.nests[2],
            self.commits,
            self.cut,
            self.chained,
            self.unchained
        )
    }
}

/// Whether `chunks` carries a map of an incarnation made and retired since `since`: one another
/// map of the answer made, both made past the device's version.
fn chained(chunks: &Chunks, since: Option<u32>) -> bool {
    let Chunks::Started {
        landing: Delivery::Chunks { maps, .. },
        ..
    } = chunks
    else {
        return false;
    };
    let fresh = |at: u32| since.is_none_or(|since| at > since);
    let made: HashSet<_> = maps
        .iter()
        .filter(|map| fresh(map.at))
        .flat_map(|map| map.entries.iter().map(|entry| entry.inc))
        .collect();
    maps.iter()
        .any(|map| fresh(map.at) && made.contains(&map.inc))
}

/// A call the deployment ran, its answer not yet landed: the records past `room` not run.
struct Flight {
    call: Call,
    verdicts: Vec<Verdict>,
    version: u32,
    chunks: Chunks,
    chained: bool,
}

fn flown(
    nest: Nest,
    device: &mut Device,
    deployment: &mut Deployment,
    room: usize,
) -> Out<Option<Flight>> {
    let Some(call) = mint(device, deployment, true)? else {
        return Ok(None);
    };
    let ran = call.records.len().min(room);
    let author = (device.index, device.writer.tie());
    let records = (&call.records[..ran], call.pairs.as_slice());
    let mut verdicts = match nest {
        Nest::Blocks => deployment
            .push(
                author,
                records,
                (&|_| Judge::Runs, &|_| Ran::More, &i64::unsigned_abs),
                &mut |_, value| hosted(value),
            )?
            .ran()?,
        Nest::Nodes | Nest::Items => deployment
            .push(
                author,
                records,
                (&|_| Judge::Runs, &|_| Ran::As, &i64::unsigned_abs),
                &mut |_, expected| expected.clone(),
            )?
            .ran()?,
    };
    verdicts.resize(call.records.len(), Verdict::NotRun);
    let at = since(device);
    let chunks = deployment.chunks(device.writer, device.index, at)?;
    Ok(Some(Flight {
        call,
        verdicts,
        version: deployment.version,
        chained: chained(&chunks, at),
        chunks,
    }))
}

/// The device lands `flight`'s answer, its records not run first in the next call: how many.
fn answered(device: &mut Device, flight: Flight, counted: &mut Rekeyed) -> Out<usize> {
    let index = device.index;
    counted.chained += u64::from(flight.chained);
    let kept: Vec<i64> = flight
        .call
        .records
        .iter()
        .zip(&flight.verdicts)
        .filter(|(_, verdict)| **verdict == Verdict::NotRun)
        .map(|((_, counter, _), _)| *counter)
        .collect();
    let settled = device
        .held
        .answer(
            &mut device.fields,
            Answer::Ran {
                ts: u64::from(flight.version),
                verdicts: flight.verdicts,
                chunks: vec![(NAME.to_owned(), flight.chunks)],
            },
        )
        .map_err(|error| broke(index, "answer", &error))?;
    device.at = device.at.max(flight.version);
    let cut = kept.len();
    device.queue.splice(0..0, kept);
    device.persist()?;
    none(&refusals(&settled))?;
    device
        .read()
        .map_err(|error| format!("its view at {}: {error}", device.at))?;
    Ok(cut)
}

/// A case of `inserts` items `width` long (an object's `k` always [`TOKEN`]).
fn shape(
    nest: Nest,
    (inserts, width): (usize, usize),
    (every, room): (usize, usize),
    counted: &mut Rekeyed,
) -> Out<String> {
    let every = if every == 0 { inserts } else { every };
    let dir = scratch("inserts");
    std::fs::remove_dir_all(&dir).ok();
    let schema = nest.schema();
    let empty = nest.empty();
    let mut deployment = Deployment::new(schema.clone(), NAME, empty.clone());
    let mut writer = Device::new(&schema, &empty, 1, &dir)?;
    let mut reader = Device::new(&schema, &empty, 2, &dir)?;
    deployment.name(1, writer.writer.tie());
    deployment.name(2, reader.writer.tie());
    none(&landed(&mut writer, &deployment)?)?;
    none(&landed(&mut reader, &deployment)?)?;
    let before = counted.chained;
    let mut flight: Option<Flight> = None;
    let mut cut = 0usize;
    for at in 0..inserts {
        nest.insert(&mut writer, at, width)
            .map_err(|error| format!("insert {at}: {error}"))?;
        if (at + 1) % every != 0 {
            continue;
        }
        if let Some(flying) = flight.take() {
            cut += answered(&mut writer, flying, counted)
                .map_err(|error| format!("the answer at insert {at}: {error}"))?;
        }
        flight = flown(nest, &mut writer, &mut deployment, room)
            .map_err(|error| format!("the call at insert {at}: {error}"))?;
    }
    if let Some(flying) = flight.take() {
        cut += answered(&mut writer, flying, counted)
            .map_err(|error| format!("the last answer: {error}"))?;
    }
    while !writer.queue.is_empty() {
        let flying = flown(nest, &mut writer, &mut deployment, room)?.ok_or("no call")?;
        cut += answered(&mut writer, flying, counted)
            .map_err(|error| format!("a drain's answer: {error}"))?;
    }
    none(&landed(&mut writer, &deployment)?)?;
    none(&landed(&mut reader, &deployment)?)?;
    let row = deployment.render()?;
    for device in [&mut writer, &mut reader] {
        let view = device
            .read()
            .map_err(|error| format!("d{}'s view: {error}", device.index))?;
        if view != row {
            return Err(format!(
                "d{}'s view is not the row: {} items against {}",
                device.index,
                nest.items(&view).len(),
                nest.items(&row).len()
            ));
        }
    }
    let held = nest.tokens(&row);
    let distinct: BTreeSet<&String> = held.iter().collect();
    if held.len() != inserts || distinct.len() != inserts {
        return Err(format!(
            "the row holds {} of {inserts} items, {} distinct",
            held.len(),
            distinct.len()
        ));
    }
    drop((writer, reader));
    std::fs::remove_dir_all(&dir).ok();
    counted.cases += 1;
    if let Some(held) = counted.nests.get_mut(nest as usize) {
        *held += 1;
    }
    counted.commits += u64::from(deployment.version);
    counted.cut += cut as u64;
    counted.unchained += u64::from(counted.chained == before);
    Ok(format!(
        "{} commits, {} incarnations, {cut} records cut, {} answers chained",
        deployment.version,
        deployment.incarnations(),
        counted.chained - before
    ))
}

/// Every nest and shape once: whether each held.
pub(super) fn inserts(inserts: usize) -> bool {
    let mut held = true;
    let mut counted = Rekeyed::default();
    for nest in Nest::ALL {
        for (every, room) in SHAPES {
            let said =
                shape(nest, (inserts, ID), (every, room), &mut counted).unwrap_or_else(|error| {
                    held = false;
                    error
                });
            let every = if every == 0 { inserts } else { every };
            println!(
                "inserts: {}, {inserts} inserts, a call every {every}, room {room}: {said}",
                nest.name()
            );
        }
    }
    println!("inserts: {}", counted.line());
    held
}

/// Seed `seed`'s drawn case, from a stream of its own: a nest, a count of inserts and a shape
/// whose calls carry a chain of maps; what it counted, and its failure.
pub(super) fn rekeyed(seed: u32) -> (Rekeyed, Option<String>) {
    let mut random = Random::new(seed ^ 0x7265_6b79);
    let nest = Nest::ALL[random.below(Nest::ALL.len()) % Nest::ALL.len()];
    let inserts = DRAWN.0 + random.below(DRAWN.1);
    let (every, room) = CHAINED[random.below(CHAINED.len()) % CHAINED.len()];
    let mut counted = Rekeyed::default();
    let failed = shape(nest, (inserts, TOKEN), (every, room), &mut counted)
        .err()
        .map(|error| {
            let every = if every == 0 { inserts } else { every };
            format!(
                "rekeyed: {}, {inserts} inserts, a call every {every}, room {room}: {error}",
                nest.name()
            )
        });
    (counted, failed)
}
