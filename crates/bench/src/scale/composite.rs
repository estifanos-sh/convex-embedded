//! `composite`: a field of each composite kind (a map, a set, a count, a list of maps, and a tree
//! for parity) with records pending on a real device store, against the merge harness's
//! deployment on the v2 field (`merge::sim`):
//!
//! - `<kind> remote apply` / `<kind> own apply`: an answer page and the field's next read with `n`
//!   records pending, the device's writes holding the value to at most 64 keys, members or items
//!   (a list's past 64 move its last item first) so the read's own cost stays the same at both
//!   `n`: another writer's 32 entries apart from where the pending records write, or
//!   the device's own oldest record placed, each in allocations and peak bytes. The peak is held
//!   linear as `pending read`'s is (`store.rs`), since the answer folds every pending record. The
//!   read after the answer reads no order page (docs/spec/storage/fields/open.md, Tops).
//! - `<kind> own apply pages` (a list and a map): the order pages that answer reads at 2,000 and
//!   20,000 records pending, where both hold the list's orders as rows: flat, for a field's orders
//!   open at their tops and read only the pages its entries reach (`Field::lazy`).
//! - `<list> open edit` (a list of maps, of plain values, of maps holding a text or a rich
//!   text): another writer's edit of one item answered on a field of 800 and 8,000 items opened
//!   cold, in allocations, peak bytes and pages read: flat, for an item waits in the directory
//!   until a walk names it (`Field::lazy`).
//! - `item <text> open edit` (a plain or a rich text): another writer's edit in the middle of a
//!   text of 50,000 and 500,000 characters held by one item of a list of eight, opened cold:
//!   flat, for the item's text opens at its tops and reads the pages the edit reaches
//!   (`Text::paged`). The value the device then reads must be the deployment's.
//! - `tree open edit` (a tree of eight children a node): one node's edit on 800 and 8,000, flat,
//!   for a tree opens at its root list and a lookup reads the runs and sibling lists on the path
//!   from the node to its root (`List::page`).
//! - `list of texts with history open edit` (each item's text holding a tombstone): one item's
//!   edit on 800 and 8,000, linear, for an item holding history is restored at open.
//! - `overlay parity <kind> remote`: the overlay the store keeps between operations against a fold
//!   of every pending record on the same canonical version, after every step of a seeded history
//!   of the device's writes, another writer's, the device's pushes (merged, and as Heads its run
//!   wrote otherwise), its feed, refusals and `Clock` answers. None may be apart.
//! - `reclaim wait`: the value a list of texts renders before a reclaim and after it, opened cold
//!   with the item its moved record edits waiting in the directory
//!   (docs/spec/sync/reclaim.yaml, Directory).
//! - `retire wait <list of texts | tree>`: the kept overlay, read whole after each of 48 answers
//!   that edit an item's text or a tree's sibling list waiting in the directory on both versions
//!   while each answer's checkpoint retires their rows: a fold of the pending records again, and
//!   every row it reads still standing.
//! - `answer wait <list of texts | tree of texts>`: eight items or roots each holding a text, held
//!   canonical and opened cold with every one waiting in the directory, then another writer's edit
//!   of each in turn, answered alone on the field the store keeps resident: every answer applies,
//!   and the value then read is the deployment's. A tree's stale roots climb through sibling lists
//!   still waiting (docs/spec/storage/fields/overlay.md, Waiting).
//! - `strip wait <list of texts | tree>`: small items or sibling lists, several to a directory
//!   page, opened cold, the device's own records placed one after another while the next waits:
//!   every answer applies and reads as a fold of the pending records, its checkpoint's pages
//!   keeping the data of every entry still waiting on them.
//! - `wide wait tree of texts`: four roots of 192 children written by interleaved records, so each
//!   sibling list's order spans pages read only where a walk steps; three children of one record
//!   edited a page: every answer applies.
//! - `climb depth`: one answer of an edit of the deepest node of a chain of 3 and 30 nodes opened
//!   cold, in parent lookups: linear, for a climb to the roots goes on from where it stepped onto
//!   what it had not read, never from its start.
//! - `discard keep`: a copy of a list of 4,000 values persisted into a store its writes never
//!   reach, as an overlay's weighed persist is dropped, then the list's own persist: the list
//!   opened from its store must hold what it does (a copy's persist sets no row on a page the
//!   list shares).
//! - `resident wait written` / `read` (reported): the most directory leaf bytes an answer holds
//!   after a persist, in the pages it wrote and those it read, for 4 and 40 items of a page each
//!   edited in turn (docs/engineering/size.yaml, Resident).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::Ordering;

use sequence::{Answer, Entry, Kind, Own, Writer};
use storage::{EmbeddedStore, Fed, Field, FieldAt, StorageError, Value};
use value::Object;

use crate::fixture::device::Device;
use crate::fixture::{fresh, Random};
use crate::merge::sim::{self, Deployment};
use crate::HEAP;

fn engine(error: &sequence::Error) -> StorageError {
    StorageError::Invariant(format!("the harness's deployment: {error}"))
}

fn number(at: usize) -> Value {
    Value::Float64(f64::from(u32::try_from(at).unwrap_or(u32::MAX)))
}

/// A composite kind the harness drives: the device's write `at` and another writer's.
struct Shape {
    name: &'static str,
    kind: Kind,
    mine: fn(&Value, usize) -> Value,
    theirs: fn(&Value, usize) -> Value,
    /// A seeded write of either writer, for parity: they collide on keys, members and items.
    random: fn(&Value, &mut Random) -> Value,
}

fn object(value: &Value) -> Object {
    match value {
        Value::Object(fields) => fields.clone(),
        _ => Object::new(),
    }
}

fn items(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    }
}

fn pick(random: &mut Random, len: usize) -> usize {
    usize::try_from(random.next()).unwrap_or(0) % len.max(1)
}

fn keyed(value: &Value, key: &str, at: usize) -> Value {
    let mut fields = object(value);
    fields.insert(key, number(at));
    Value::Object(fields)
}

fn map_random(value: &Value, random: &mut Random) -> Value {
    let mut fields = object(value);
    let key = format!("k{}", random.next() % 6);
    match random.next() % 6 {
        0 => {
            fields.remove(&key);
        }
        1 => {
            let score = match fields.get("score") {
                Some(Value::Float64(score)) => *score,
                _ => 0.0,
            };
            let delta = f64::from(u32::try_from(random.next() % 5).unwrap_or(0)) - 2.0;
            fields.insert("score", Value::Float64(score + delta));
        }
        2 => {
            let mut tags = items(fields.get("tags").unwrap_or(&Value::Null));
            let tag = Value::String(format!("t{}", random.next() % 4));
            if let Some(at) = tags.iter().position(|held| *held == tag) {
                tags.remove(at);
            } else {
                tags.push(tag);
            }
            fields.insert("tags", Value::Array(tags));
        }
        3 => {
            let mut body = match fields.get("body") {
                Some(Value::String(body)) => body.clone(),
                _ => String::new(),
            };
            let len = body.chars().count();
            let at = pick(random, len + 1).min(len);
            let byte = body.char_indices().nth(at).map_or(body.len(), |(at, _)| at);
            if random.next() % 3 == 0 && len > 0 {
                let end = body
                    .char_indices()
                    .nth(at + 1)
                    .map_or(body.len(), |(end, _)| end);
                body.replace_range(byte..end, "");
            } else {
                body.insert(
                    byte,
                    char::from(b'a' + u8::try_from(random.next() % 26).unwrap_or(0)),
                );
            }
            fields.insert("body", Value::String(body));
        }
        _ => {
            fields.insert(
                key.as_str(),
                number(usize::try_from(random.next() % 100).unwrap_or(0)),
            );
        }
    }
    Value::Object(fields)
}

fn set_random(value: &Value, random: &mut Random) -> Value {
    let mut members = items(value);
    let member = number(usize::try_from(random.next() % 8).unwrap_or(0));
    if let Some(at) = members.iter().position(|held| *held == member) {
        members.remove(at);
    } else {
        members.push(member);
    }
    Value::Array(members)
}

fn count_random(value: &Value, random: &mut Random) -> Value {
    let held = match value {
        Value::Float64(count) => *count,
        _ => 0.0,
    };
    Value::Float64(held + f64::from(u32::try_from(random.next() % 7).unwrap_or(0)) - 3.0)
}

fn list_random(value: &Value, random: &mut Random) -> Value {
    let mut items = items(value);
    match random.next() % 8 {
        0..=2 => {
            let at = pick(random, items.len() + 1).min(items.len());
            let n = number(usize::try_from(random.next() % 1000).unwrap_or(0));
            items.insert(at, Value::Object(Object::from([("n", n)])));
        }
        3 if !items.is_empty() => {
            items.remove(pick(random, items.len()));
        }
        4 | 5 if items.len() > 1 => {
            let item = items.remove(pick(random, items.len()));
            let at = pick(random, items.len() + 1).min(items.len());
            items.insert(at, item);
        }
        _ if !items.is_empty() => {
            let at = pick(random, items.len());
            if let Value::Object(item) = &mut items[at] {
                let n = number(usize::try_from(random.next() % 1000).unwrap_or(0));
                item.insert("n", n);
            }
        }
        _ => {}
    }
    Value::Array(items)
}

/// Every node of a tree value, as the path of indexes reaching it.
fn nodes(items: &[Value], above: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    for (at, item) in items.iter().enumerate() {
        above.push(at);
        out.push(above.clone());
        if let Value::Object(node) = item {
            if let Some(Value::Array(children)) = node.get("children") {
                nodes(children, above, out);
            }
        }
        above.pop();
    }
}

/// The sibling list at `path` (the root's for an empty one): the children of the node there.
fn siblings<'a>(items: &'a mut Vec<Value>, path: &[usize]) -> Option<&'a mut Vec<Value>> {
    let Some((first, rest)) = path.split_first() else {
        return Some(items);
    };
    let Value::Object(node) = items.get_mut(*first)? else {
        return None;
    };
    if !matches!(node.get("children"), Some(Value::Array(_))) {
        node.insert("children", Value::Array(Vec::new()));
    }
    match node.get_mut("children") {
        Some(Value::Array(children)) => siblings(children, rest),
        _ => None,
    }
}

fn tree_random(value: &Value, random: &mut Random) -> Value {
    let mut items = items(value);
    let mut all = Vec::new();
    nodes(&items, &mut Vec::new(), &mut all);
    let choice = random.next() % 6;
    if all.is_empty() || choice < 2 {
        let parent = if all.is_empty() || random.next() % 3 == 0 {
            Vec::new()
        } else {
            all[pick(random, all.len())].clone()
        };
        if let Some(list) = siblings(&mut items, &parent) {
            let at = pick(random, list.len() + 1).min(list.len());
            list.insert(
                at,
                Value::Object(Object::from([("children", Value::Array(Vec::new()))])),
            );
        }
        return Value::Array(items);
    }
    let path = all[pick(random, all.len())].clone();
    let Some((index, parent)) = path.split_last() else {
        return Value::Array(items);
    };
    let Some(held) = siblings(&mut items, parent) else {
        return Value::Array(items);
    };
    let node = held.remove(*index);
    if choice == 2 {
        return Value::Array(items);
    }
    let mut rest = Vec::new();
    nodes(&items, &mut Vec::new(), &mut rest);
    let target = if rest.is_empty() || random.next() % 3 == 0 {
        Vec::new()
    } else {
        rest[pick(random, rest.len())].clone()
    };
    if let Some(list) = siblings(&mut items, &target) {
        let at = pick(random, list.len() + 1).min(list.len());
        list.insert(at, node);
    }
    Value::Array(items)
}

fn shapes() -> Vec<Shape> {
    let item = || Kind::Map(vec![("n".to_owned(), Kind::Count)]);
    vec![
        Shape {
            name: "map",
            kind: Kind::Map(vec![
                ("body".to_owned(), Kind::Text),
                ("score".to_owned(), Kind::Count),
                ("tags".to_owned(), Kind::Set),
            ]),
            mine: |value, at| keyed(value, &format!("d{}", at % 64), at),
            theirs: |value, at| keyed(value, &format!("o{}", at % 64), at),
            random: map_random,
        },
        Shape {
            name: "set",
            kind: Kind::Set,
            mine: |value, at| {
                let mut members = items(value);
                let member = number(at % 64);
                if let Some(at) = members.iter().position(|held| *held == member) {
                    members.remove(at);
                } else {
                    members.push(member);
                }
                Value::Array(members)
            },
            theirs: |value, at| {
                let mut members = items(value);
                members.push(Value::String(format!("o{at}")));
                Value::Array(members)
            },
            random: set_random,
        },
        Shape {
            name: "count",
            kind: Kind::Count,
            mine: |value, _| match value {
                Value::Float64(count) => Value::Float64(count + 1.0),
                _ => number(1),
            },
            theirs: |value, _| match value {
                Value::Float64(count) => Value::Float64(count + 2.0),
                _ => number(2),
            },
            random: count_random,
        },
        Shape {
            name: "list",
            kind: Kind::List(Box::new(item())),
            mine: |value, at| {
                let mut items = items(value);
                if items.len() < 64 {
                    items.push(Value::Object(Object::from([("n", number(at))])));
                } else {
                    items.rotate_right(1);
                }
                Value::Array(items)
            },
            theirs: |value, at| {
                let mut items = items(value);
                items.insert(0, Value::Object(Object::from([("n", number(at))])));
                Value::Array(items)
            },
            random: list_random,
        },
        Shape {
            name: "tree",
            kind: Kind::Tree(Box::new(Kind::Map(Vec::new()))),
            mine: |value, _| tree_random(value, &mut Random(5)),
            theirs: |value, _| tree_random(value, &mut Random(9)),
            random: tree_random,
        },
    ]
}

/// A device holding one field of `shape`'s kind beside the deployment's head, another writer on
/// the same deployment, and the log of entries the deployment placed.
struct Bench {
    device: Device,
    field: Field<'static>,
    deployment: Deployment,
    other: sim::Device,
    log: Vec<Entry>,
    /// The device's records the deployment placed: never refused nor re-minted after.
    sent: std::collections::BTreeSet<u64>,
}

impl Bench {
    fn open(dir: &Path, label: &str, kind: &Kind) -> Result<Self, StorageError> {
        let kind: &'static Kind = Box::leak(Box::new(kind.clone()));
        let device = Device::open(&fresh(dir, label))?;
        let field = Field::new(
            FieldAt::new("notes", "notes|composite", "items"),
            b"notes-composite-items",
            kind,
        );
        device.store.fields().create(&field)?;
        Ok(Self {
            device,
            field,
            deployment: Deployment::new(kind.clone()).map_err(|error| engine(&error))?,
            other: sim::Device::new(kind, Writer::replica("other"))
                .map_err(|error| engine(&error))?,
            log: Vec::new(),
            sent: std::collections::BTreeSet::new(),
        })
    }

    fn store(&self) -> &EmbeddedStore {
        &self.device.store
    }

    /// The device's handler writes `write` on its overlay: one record, unless it changes nothing.
    fn write(&self, write: &dyn Fn(&Value) -> Value) -> Result<(), StorageError> {
        let fields = self.store().fields();
        let written = write(&fields.read(&self.field)?);
        let counter = fields.replica()?.next;
        fields.author(counter, "m", &[(self.field, written)])?;
        Ok(())
    }

    /// The other writer's handler writes `write` on its overlay, and pushes it at once.
    fn theirs(&mut self, write: &dyn Fn(&Value) -> Value) -> Result<(), StorageError> {
        let other = &mut self.other;
        let from = usize::try_from(other.seq).unwrap_or(usize::MAX);
        for entry in self.log.get(from..).unwrap_or(&[]) {
            let written = self.deployment.written(entry.seq);
            other
                .receive(entry, written)
                .map_err(|error| engine(&error))?;
        }
        let Some(record) = other.author(write).map_err(|error| engine(&error))? else {
            return Ok(());
        };
        let pin = other.floor(record.counter);
        let (_, entry) = self
            .deployment
            .push(other.writer, &record, pin, write)
            .map_err(|error| engine(&error))?;
        let written = self.deployment.written(entry.seq).cloned();
        other
            .receive(&entry, written.as_ref())
            .map_err(|error| engine(&error))?;
        self.deployment.pin(other.writer, other.pin());
        self.log.push(entry);
        Ok(())
    }

    /// Push the device's oldest unsent record, its run writing `run` on the deployment's `B`.
    fn push(&mut self, run: &dyn Fn(&Value) -> Value) -> Result<bool, StorageError> {
        let fields = self.device.store.fields();
        let replica = fields.replica()?;
        let Some(held) = fields.batch(0, usize::MAX)?.into_iter().find(|held| {
            !held.answered
                && !self.sent.contains(&held.record.counter)
                && held
                    .record
                    .fields
                    .first()
                    .is_some_and(|write| write.field == self.field.name)
        }) else {
            return Ok(false);
        };
        fields.send(&[&held.record])?;
        let local = held.record.counter;
        self.sent.insert(local);
        let mut record = held.record;
        record.counter = local - replica.base;
        let floor = held.floors.first().copied().unwrap_or(0);
        // A run whose write names what its `B` does not hold writes nothing there: an empty Head.
        let (outcome, entry) = match self
            .deployment
            .push(self.device.writer, &record, floor, run)
        {
            Ok(pushed) => pushed,
            Err(_) => self
                .deployment
                .push(self.device.writer, &record, floor, &Value::clone)
                .map_err(|error| engine(&error))?,
        };
        self.log.push(entry);
        fields.settle(&match outcome {
            sim::Outcome::Merge => Answer::Merge { counter: local },
            sim::Outcome::Head => Answer::Head { counter: local },
        })?;
        let pin = fields.pin(&self.field)?.unwrap_or(0);
        self.deployment.pin(self.device.writer, pin);
        Ok(true)
    }

    /// Push the device's oldest unsent record, its run writing what the record wrote: its own
    /// entry, which the canonical version places and the overlay promotes where its fold stands.
    fn place(&mut self) -> Result<(), StorageError> {
        let fields = self.store().fields();
        let unsent = fields
            .batch(0, usize::MAX)?
            .into_iter()
            .find(|held| !held.answered && !self.sent.contains(&held.record.counter));
        if let Some(held) = unsent {
            let shown = fields
                .images(&self.field, &[held.record.counter])?
                .into_iter()
                .next()
                .flatten();
            self.push(&|value| shown.clone().unwrap_or_else(|| value.clone()))?;
        }
        Ok(())
    }

    /// The log entries past what the device holds, at most `page`, with their Heads.
    fn page(&self, page: usize) -> Result<(&[Entry], BTreeMap<u64, Own>), StorageError> {
        let seq = usize::try_from(self.store().fields().seq(&self.field)?).unwrap_or(usize::MAX);
        let entries = &self.log[seq.min(self.log.len())..(seq + page).min(self.log.len())];
        let heads = entries
            .iter()
            .filter_map(|entry| {
                self.deployment
                    .written(entry.seq)
                    .map(|own| (entry.seq, own.clone()))
            })
            .collect();
        Ok((entries, heads))
    }

    /// The bench on its store closed and opened again: every field it holds opens cold.
    fn reopen(self) -> Result<Self, StorageError> {
        let path = self.device.path.clone();
        let Self {
            device,
            field,
            deployment,
            other,
            log,
            sent,
        } = self;
        drop(device);
        Ok(Self {
            device: Device::reopened(&path)?,
            field,
            deployment,
            other,
            log,
            sent,
        })
    }

    fn feed(&mut self, page: usize) -> Result<Fed, StorageError> {
        let (entries, heads) = self.page(page)?;
        let fed = self
            .store()
            .fields()
            .answer(&self.field, entries, &heads, None, None, None)?;
        let pin = self.store().fields().pin(&self.field)?.unwrap_or(0);
        self.deployment.pin(self.device.writer, pin);
        Ok(fed)
    }
}

/// What an answer page and the next read cost a field with `n` records pending.
struct Applied {
    /// The answer page and the read after it, in allocations.
    blocks: u64,
    /// Their peak bytes.
    peak: u64,
    /// The order pages the answer read.
    pages: u64,
    /// The order pages the read read.
    read: u64,
}

/// What an answer page and the next read cost a field of `shape` with `n` records pending: another
/// writer's 32 entries, or (`own`) the device's own oldest record placed.
fn apply(
    dir: &Path,
    shape: &Shape,
    n: usize,
    own: bool,
    salt: usize,
) -> Result<Applied, StorageError> {
    let label = if own { "own" } else { "other" };
    let mut bench = Bench::open(
        dir,
        &format!("scale-composite-{}-{label}-{n}-{salt}", shape.name),
        &shape.kind,
    )?;
    for at in 0..n {
        bench.write(&|value| (shape.mine)(value, at))?;
    }
    if own {
        bench.push(&|value| (shape.mine)(value, 0))?;
    } else {
        for at in 0..32 {
            bench.theirs(&|value| (shape.theirs)(value, at))?;
        }
    }
    let fields = bench.store().fields();
    fields.read(&bench.field)?;
    let (entries, heads) = bench.page(32)?;
    let maintenance = bench.store().maintenance();
    let mut counted = [(0, 0); 3];
    let (usage, read) = HEAP.measure(|| -> Result<Value, StorageError> {
        counted[0] = maintenance.pages();
        match fields.answer(&bench.field, entries, &heads, None, None, None)? {
            Fed::Applied { .. } => {}
            fed => return Err(StorageError::Invariant(format!("an answer page: {fed:?}"))),
        }
        counted[1] = maintenance.pages();
        let read = fields.read(&bench.field);
        counted[2] = maintenance.pages();
        read
    });
    read?;
    Ok(Applied {
        blocks: usage.blocks,
        peak: usage.peak,
        pages: counted[1].0 - counted[0].0,
        read: counted[2].0 - counted[1].0,
    })
}

/// What one edit costs a field of `n` items, opened cold: a list of items (another writer's,
/// placed in records of `batch`, fed `page` records an answer) the device holds canonical, then
/// another writer's edit of the middle item answered. With `rich` an item's `s` is a rich text.
fn opened(
    dir: &Path,
    (name, kind): (&str, &Kind),
    n: usize,
    (batch, page, rich): (usize, usize, bool),
) -> Result<Applied, StorageError> {
    // Each item carries 48 bytes besides its number, so at both sizes the list's pages are rows
    // rather than its directory entry's and the two measure the same shape; a rich item 8, so
    // the value stays within Convex's bound at `10n`.
    let item = move |at: usize| {
        let s = if rich {
            rich_text(&format!("{at:08}"))
        } else {
            Value::String(format!("{at:048}"))
        };
        Value::Object(Object::from([("n", number(at)), ("s", s)]))
    };
    let writes: Vec<Write> = (0..n)
        .step_by(batch)
        .map(|held| -> Write {
            let to = (held + batch).min(n);
            Box::new(move |value: &Value| {
                let mut items = items(value);
                items.extend((held..to).map(item));
                Value::Array(items)
            })
        })
        .collect();
    cold(
        dir,
        (&format!("scale-composite-open-{name}-{n}"), kind),
        &writes,
        page,
        &|value| {
            let mut items = items(value);
            if let Some(Value::Object(fields)) = items.get_mut(n / 2) {
                fields.insert("n", number(n + 1));
            }
            Value::Array(items)
        },
    )
}

/// A rich text value holding `text`, its first four characters bold.
fn rich_text(text: &str) -> Value {
    let mark = Object::from([
        ("from", Value::Float64(0.0)),
        ("key", Value::String("b".to_owned())),
        ("to", Value::Float64(4.0)),
        ("value", Value::Boolean(true)),
    ]);
    Value::Object(Object::from([
        ("marks", Value::Array(vec![Value::Object(mark)])),
        ("text", Value::String(text.to_owned())),
    ]))
}

/// One write of another writer's handler.
type Write = Box<dyn Fn(&Value) -> Value>;

/// What one edit costs a field of `kind`, opened cold: another writer's `writes`, each its own
/// record, fed `page` records an answer until the device holds them canonical, then its `edit`
/// answered.
fn cold(
    dir: &Path,
    (label, kind): (&str, &Kind),
    writes: &[Write],
    page: usize,
    edit: &dyn Fn(&Value) -> Value,
) -> Result<Applied, StorageError> {
    let mut bench = Bench::open(dir, label, kind)?;
    for write in writes {
        bench.theirs(write.as_ref())?;
    }
    while usize::try_from(bench.store().fields().seq(&bench.field)?).unwrap_or(usize::MAX)
        < bench.log.len()
    {
        match bench.feed(page)? {
            Fed::Applied { .. } => {}
            fed => return Err(StorageError::Invariant(format!("a feed: {fed:?}"))),
        }
    }
    bench.theirs(edit)?;
    let fields = bench.store().fields();
    let (entries, heads) = bench.page(32)?;
    let maintenance = bench.store().maintenance();
    let before = maintenance.pages();
    let (usage, fed) =
        HEAP.measure(|| fields.answer(&bench.field, entries, &heads, None, None, None));
    let after = maintenance.pages();
    match fed? {
        Fed::Applied { .. } => {}
        fed => {
            return Err(StorageError::Invariant(format!(
                "the edit's answer: {fed:?}"
            )))
        }
    }
    let held = fields.read(&bench.field)?;
    let canonical = bench
        .other
        .overlay()
        .and_then(|field| field.value())
        .map_err(|error| engine(&error))?;
    if held != canonical {
        return Err(StorageError::Invariant(format!(
            "{label}: the device reads another value than the deployment's"
        )));
    }
    Ok(Applied {
        blocks: usage.blocks,
        peak: usage.peak,
        pages: after.0 + after.1 - before.0 - before.1,
        read: 0,
    })
}

/// The path of tree node `at` in a tree each of whose nodes holds eight children: the first
/// eight are roots, and node `at`'s parent is node `at / 8 - 1`.
fn tree_path(at: usize) -> Vec<usize> {
    if at < 8 {
        return vec![at];
    }
    let mut path = tree_path(at / 8 - 1);
    path.push(at % 8);
    path
}

/// One edit of a tree of `n` nodes of eight children each, placed 50 a record.
fn tree_opened(dir: &Path, n: usize) -> Result<Applied, StorageError> {
    let kind = Kind::Tree(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)])));
    let writes: Vec<Write> = (0..n)
        .step_by(50)
        .map(|held| -> Write {
            let to = (held + 50).min(n);
            Box::new(move |value: &Value| {
                let mut items = items(value);
                for at in held..to {
                    let path = tree_path(at);
                    if let Some((_, parent)) = path.split_last() {
                        if let Some(list) = siblings(&mut items, parent) {
                            list.push(Value::Object(Object::from([("n", number(at))])));
                        }
                    }
                }
                Value::Array(items)
            })
        })
        .collect();
    cold(
        dir,
        (&format!("scale-composite-open-tree-{n}"), &kind),
        &writes,
        1,
        &|value| {
            let mut items = items(value);
            let path = tree_path(n / 2);
            if let Some((last, parent)) = path.split_last() {
                if let Some(Value::Object(node)) =
                    siblings(&mut items, parent).and_then(|list| list.get_mut(*last))
                {
                    node.insert("n", number(n + 1));
                }
            }
            Value::Array(items)
        },
    )
}

/// One edit in the middle of a text of `len` characters held by the middle item of a list of
/// eight, a rich text with `rich`.
fn text_opened(dir: &Path, len: usize, rich: bool) -> Result<Applied, StorageError> {
    let text = if rich { Kind::Rich } else { Kind::Text };
    let kind = Kind::List(Box::new(Kind::Map(vec![
        ("n".to_owned(), Kind::Count),
        ("s".to_owned(), text),
    ])));
    let body = move |len: usize, at: usize| {
        let mut text: String = (0..len)
            .map(|at| char::from(b'a' + u8::try_from(at % 26).unwrap_or(0)))
            .collect();
        if at <= len {
            text.insert(at, 'X');
        }
        if rich {
            rich_text(&text)
        } else {
            Value::String(text)
        }
    };
    let writes: Vec<Write> = vec![Box::new(move |_: &Value| {
        Value::Array(
            (0..8)
                .map(|at| {
                    let s = if at == 4 {
                        body(len, usize::MAX)
                    } else {
                        body(8, usize::MAX)
                    };
                    Value::Object(Object::from([("n", number(at)), ("s", s)]))
                })
                .collect(),
        )
    })];
    cold(
        dir,
        (
            &format!("scale-composite-open-text-{}-{len}", u8::from(rich)),
            &kind,
        ),
        &writes,
        1,
        &|value| {
            let mut items = items(value);
            if let Some(Value::Object(fields)) = items.get_mut(4) {
                fields.insert("s", body(len, len / 2));
            }
            Value::Array(items)
        },
    )
}

/// One edit of a list of `n` items holding texts, each of which another writer's later record
/// cut a character from, so each holds a tombstone.
fn history_opened(dir: &Path, n: usize) -> Result<Applied, StorageError> {
    let kind = Kind::List(Box::new(Kind::Map(vec![
        ("n".to_owned(), Kind::Count),
        ("s".to_owned(), Kind::Text),
    ])));
    let mut writes: Vec<Write> = Vec::new();
    for held in (0..n).step_by(50) {
        let to = (held + 50).min(n);
        writes.push(Box::new(move |value: &Value| {
            let mut items = items(value);
            items.extend((held..to).map(|at| {
                Value::Object(Object::from([
                    ("n", number(at)),
                    ("s", Value::String(format!("{at:048}"))),
                ]))
            }));
            Value::Array(items)
        }));
    }
    for held in (0..n).step_by(50) {
        let to = (held + 50).min(n);
        writes.push(Box::new(move |value: &Value| {
            let mut items = items(value);
            for at in held..to {
                if let Some(Value::Object(fields)) = items.get_mut(at) {
                    fields.insert("s", Value::String(format!("{at:047}")));
                }
            }
            Value::Array(items)
        }));
    }
    cold(
        dir,
        (&format!("scale-composite-open-history-{n}"), &kind),
        &writes,
        1,
        &|value| {
            let mut items = items(value);
            if let Some(Value::Object(fields)) = items.get_mut(n / 2) {
                fields.insert("n", number(n + 1));
            }
            Value::Array(items)
        },
    )
}

/// The open-cost gates: one edit's answer on a field of `n` and `10n` items, opened cold. An
/// item holding a text costs more commands, so its records hold fewer items, and each answer
/// feeds one, so the steps the canonical version logs past its checkpoint are the same at both
/// sizes.
fn open_cost(dir: &Path) -> Result<bool, StorageError> {
    let mut pass = true;
    let texts = |text: Kind| {
        Kind::List(Box::new(Kind::Map(vec![
            ("n".to_owned(), Kind::Count),
            ("s".to_owned(), text),
        ])))
    };
    let kinds = [
        (
            "list of maps",
            Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)]))),
            (200, 32, false),
        ),
        ("list", Kind::List(Box::new(Kind::Value)), (200, 32, false)),
        ("list of texts", texts(Kind::Text), (50, 1, false)),
        ("list of rich texts", texts(Kind::Rich), (50, 1, true)),
    ];
    for (name, kind, shape) in kinds {
        let small = opened(dir, (name, &kind), 800, shape)?;
        let large = opened(dir, (name, &kind), 8_000, shape)?;
        let gate = format!("{name} open edit");
        pass &= super::flat(2, &gate, "allocations", 800, small.blocks, large.blocks);
        let peak = format!("{gate} peak");
        pass &= super::flat(2, &peak, "peak bytes", 800, small.peak, large.peak);
        let pages = format!("{gate} pages");
        pass &= super::flat(2, &pages, "pages read", 800, small.pages, large.pages);
    }
    let texts: [(&str, bool); 2] = [
        ("item text open edit", false),
        ("item rich text open edit", true),
    ];
    for (gate, rich) in texts {
        let small = text_opened(dir, 50_000, rich)?;
        let large = text_opened(dir, 500_000, rich)?;
        pass &= super::flat(2, gate, "allocations", 50_000, small.blocks, large.blocks);
        let peak = format!("{gate} peak");
        pass &= super::flat(2, &peak, "peak bytes", 50_000, small.peak, large.peak);
        let pages = format!("{gate} pages");
        pass &= super::flat(2, &pages, "pages read", 50_000, small.pages, large.pages);
    }
    let small = tree_opened(dir, 800)?;
    let large = tree_opened(dir, 8_000)?;
    let gate = "tree open edit";
    pass &= super::flat(2, gate, "allocations", 800, small.blocks, large.blocks);
    let peak = format!("{gate} peak");
    pass &= super::flat(2, &peak, "peak bytes", 800, small.peak, large.peak);
    let pages = format!("{gate} pages");
    pass &= super::flat(2, &pages, "pages read", 800, small.pages, large.pages);
    // A list's items whose texts hold history are restored at open (docs/spec/storage/fields/open.md, History):
    // held linear until they wait as list items do.
    let small = history_opened(dir, 800)?;
    let large = history_opened(dir, 8_000)?;
    let gate = "list of texts with history open edit";
    pass &= super::linear(2, gate, "allocations", 800, small.blocks, large.blocks);
    let peak = format!("{gate} peak");
    pass &= super::linear(2, &peak, "peak bytes", 800, small.peak, large.peak);
    let pages = format!("{gate} pages");
    pass &= super::linear(2, &pages, "pages read", 800, small.pages, large.pages);
    Ok(pass)
}

/// `value` with its first item's text `s` holding `text`: the item it holds, or a fresh one.
fn texted(value: &Value, text: &str) -> Value {
    let mut item = items(value)
        .first()
        .map_or_else(|| Object::from([("n", number(0))]), object);
    item.insert("s", Value::String(text.to_owned()));
    Value::Array(vec![Value::Object(item)])
}

/// A reclaim reaches a list item waiting in the directory (docs/spec/sync/reclaim.yaml, Directory):
/// the device authors `a`, settled, then `aX` and `aYX`, the first of them settled, so the item's
/// text holds no history and waits once the store opens again; the reclaim then moves `aYX`, whose
/// `B` is below `X`, to the fresh writer, which must still read `X` as its own run. The value
/// rendered before the reclaim and after it, opened cold, must be one.
fn reclaim_wait(dir: &Path) -> Result<bool, StorageError> {
    let kind = Kind::List(Box::new(Kind::Map(vec![
        ("n".to_owned(), Kind::Count),
        ("s".to_owned(), Kind::Text),
    ])));
    let mut bench = Bench::open(dir, "scale-composite-reclaim-wait", &kind)?;
    let settle = |bench: &mut Bench, text: &'static str| -> Result<(), StorageError> {
        bench.push(&|value| texted(value, text))?;
        while usize::try_from(bench.store().fields().seq(&bench.field)?).unwrap_or(usize::MAX)
            < bench.log.len()
        {
            match bench.feed(32)? {
                Fed::Applied { .. } => {}
                fed => return Err(StorageError::Invariant(format!("a feed: {fed:?}"))),
            }
        }
        Ok(())
    };
    bench.write(&|value| texted(value, "a"))?;
    settle(&mut bench, "a")?;
    bench.write(&|value| texted(value, "aX"))?;
    bench.write(&|value| texted(value, "aYX"))?;
    settle(&mut bench, "aX")?;
    let before = bench.store().fields().read(&bench.field)?;
    let Bench { device, field, .. } = bench;
    let path = device.path.clone();
    drop(device);
    // The store opens again under other entropy: under its own it would mint its replica id again.
    let mut inputs = crate::fixture::inputs::Inputs::open(&path)?;
    inputs.entropy[0] ^= 1;
    let store = EmbeddedStore::open(&path, "selector", "identity", inputs.entropy, inputs.now)?;
    store
        .migration()
        .prepare(&crate::fixture::device::schema())?;
    store.replica().rotate()?;
    let after = store.fields().read(&field)?;
    let pass = before == after;
    if !pass {
        let apart = format!("reclaim wait: before {before:?}, after {after:?}");
        eprintln!("{apart}");
    }
    println!(
        "{}",
        super::gate(
            "overlay",
            "reclaim wait",
            "values apart across a reclaim",
            (1, 1),
            (u64::from(!pass), u64::from(!pass)),
            "0",
            pass
        )
    );
    Ok(pass)
}

/// Each answer of another writer's edit of one more item of a list or tree of texts opened cold, on the
/// field the store keeps resident: the items not edited yet still wait in the directory the
/// answers before wrote. The answers that failed or read apart from the deployment's value.
fn answer_wait(dir: &Path, tree: bool) -> Result<bool, StorageError> {
    const ITEMS: usize = 8;
    let (name, kind) = if tree {
        ("tree of texts", Kind::Tree(Box::new(texts())))
    } else {
        ("list of texts", Kind::List(Box::new(texts())))
    };
    let label = format!("scale-composite-answer-wait-{}", u8::from(tree));
    let mut bench = Bench::open(dir, &label, &kind)?;
    bench.theirs(&|_| {
        Value::Array(
            (0..ITEMS)
                .map(|at| {
                    Value::Object(Object::from([
                        ("n", number(at)),
                        ("s", Value::String(format!("{at:03000}"))),
                    ]))
                })
                .collect(),
        )
    })?;
    retire_feed(&mut bench)?;
    let mut bench = bench.reopen()?;
    // The device's own record, never sent, keeps the field's overlay resident between answers.
    bench.write(&|value| retire_edit(value, false, (0, 0), ('D', 40)))?;
    let edit = |value: &Value, round: usize| {
        retire_edit(value, false, (round % ITEMS, round * 7), ('X', 2_000))
    };
    let answered = answers(&mut bench, (3 * ITEMS, 1), &edit)?;
    if let Some(first) = &answered.first {
        eprintln!("answer wait {name}: {first}");
    }
    let pass = answered.apart == 0;
    println!(
        "{}",
        super::gate(
            "overlay",
            &format!("answer wait {name}"),
            "answers failed or apart (N answers)",
            (3 * ITEMS as u64, 3 * ITEMS as u64),
            (answered.apart, answered.apart),
            "0",
            pass
        )
    );
    Ok(pass)
}

/// What a run of answers met: how many failed or read apart from a fold of the pending records,
/// the first of them, and the most directory leaf bytes an answer held after a persist in the
/// pages it wrote.
struct Answered {
    apart: u64,
    first: Option<String>,
    resident: u64,
    /// The most an answer held in directory pages it read as they stand.
    read: u64,
}

/// Another writer's `edit`s `per * round..per * (round + 1)` of each round in `0..rounds`, each
/// round's answered in one page on the field the store keeps resident, then read and checked
/// against a fold of the pending records.
fn answers(
    bench: &mut Bench,
    (rounds, per): (usize, usize),
    edit: &dyn Fn(&Value, usize) -> Value,
) -> Result<Answered, StorageError> {
    let mut answered = Answered {
        apart: 0,
        first: None,
        resident: 0,
        read: 0,
    };
    for round in 0..rounds {
        for at in per * round..per * (round + 1) {
            bench.theirs(&|value| edit(value, at))?;
        }
        for resident in &sequence::v2::RESIDENT {
            resident.store(0, Ordering::Relaxed);
        }
        let fed = bench.feed(32);
        let [written, read] = &sequence::v2::RESIDENT;
        answered.resident = answered.resident.max(written.load(Ordering::Relaxed));
        answered.read = answered.read.max(read.load(Ordering::Relaxed));
        let read = fed.and_then(|fed| match fed {
            Fed::Applied { .. } => bench.store().fields().read(&bench.field),
            fed => Err(StorageError::Invariant(format!("an answer: {fed:?}"))),
        });
        let parity = read.and_then(|_| bench.store().fields().parity(&bench.field));
        match parity {
            Ok(parity) => {
                if parity.kept != parity.folded {
                    answered.apart += 1;
                    answered
                        .first
                        .get_or_insert_with(|| format!("round {round}: a value apart"));
                }
            }
            Err(error) => {
                answered.apart += 1;
                answered
                    .first
                    .get_or_insert_with(|| format!("round {round}: {error}"));
                break;
            }
        }
    }
    Ok(answered)
}

/// A tree node of `kind` `Map { n, s }`: numbered `at`, its text `s`.
fn texted_node(at: usize, s: &str) -> Value {
    Value::Object(Object::from([
        ("n", number(at)),
        ("s", Value::String(s.to_owned())),
    ]))
}

/// `value` with the node at `path` of a tree, or the item at `[at]` of a list, given `count` of
/// `mark` at the end of its text.
fn node_edit(value: &Value, path: &[usize], (mark, count): (char, usize)) -> Value {
    let mut items = items(value);
    if let Some((last, parent)) = path.split_last() {
        if let Some(Value::Object(node)) =
            siblings(&mut items, parent).and_then(|list| list.get_mut(*last))
        {
            let mut text = match node.get("s") {
                Some(Value::String(text)) => text.clone(),
                _ => String::new(),
            };
            text.extend(std::iter::repeat_n(mark, count));
            node.insert("s", Value::String(text));
        }
    }
    Value::Array(items)
}

/// A node or item of a count `n` and a text `s`.
fn texts() -> Kind {
    Kind::Map(vec![
        ("n".to_owned(), Kind::Count),
        ("s".to_owned(), Kind::Text),
    ])
}

/// `value` with the child numbered `n` of tree root `root` given `count` of `mark` at the end of
/// its text.
fn child_edit(value: &Value, (root, n): (usize, usize), mark: (char, usize)) -> Value {
    let mut items = items(value);
    let at = siblings(&mut items, &[root]).and_then(|list| {
        list.iter().position(
            |child| matches!(child, Value::Object(node) if node.get("n") == Some(&number(n))),
        )
    });
    match at {
        Some(at) => node_edit(&Value::Array(items), &[root, at], mark),
        None => Value::Array(items),
    }
}

/// A tree of texts opened cold whose roots' sibling lists are long and written by interleaved
/// records, so each one's order spans several pages and is read only where a walk steps: then
/// another writer's edits of three children one record placed far apart under one root, answered
/// in one page on the field the store keeps resident. The first child's climb files the run of
/// keys all three share, so the second's stale climb, at the third's restore, finds its run and
/// sibling list read and steps onto an order page not read yet
/// (docs/spec/storage/fields/overlay.md, Waiting).
fn wide_wait(dir: &Path) -> Result<bool, StorageError> {
    const ROOTS: usize = 4;
    const PASSES: usize = 8;
    const ADDED: usize = 24;
    const ROUNDS: usize = 8;
    let mut bench = Bench::open(
        dir,
        "scale-composite-wide-wait",
        &Kind::Tree(Box::new(texts())),
    )?;
    bench.theirs(&|_| Value::Array((0..ROOTS).map(|at| texted_node(at, "root")).collect()))?;
    for pass in 0..PASSES {
        for root in 0..ROOTS {
            bench.theirs(&|value| {
                let mut items = items(value);
                if let Some(list) = siblings(&mut items, &[root]) {
                    for added in 0..ADDED {
                        let at = (added * (pass + 1)).min(list.len());
                        list.insert(at, texted_node(pass * ADDED + added, "child"));
                    }
                }
                Value::Array(items)
            })?;
        }
    }
    // Later records move the writer's pin past the seed's, so collection finds the children's
    // texts holding no history and leaves them waiting in the directory.
    for _ in 0..2 {
        bench.theirs(&|value| node_edit(value, &[ROOTS - 1], ('R', 1)))?;
    }
    retire_feed(&mut bench)?;
    let mut bench = bench.reopen()?;
    bench.write(&|value| child_edit(value, (0, 0), ('D', 4)))?;
    // The last record's children, which every earlier one's interleave, three a round.
    let edit = |value: &Value, at: usize| {
        let (round, nth) = (at / 3, at % 3);
        let child = (PASSES - 3) * ADDED + (round + nth * ADDED / 3) % ADDED;
        child_edit(value, (round % ROOTS, child), ('X', 2))
    };
    let answered = answers(&mut bench, (ROUNDS, 3), &edit)?;
    if let Some(first) = &answered.first {
        eprintln!("wide wait: {first}");
    }
    let pass = answered.apart == 0;
    println!(
        "{}",
        super::gate(
            "overlay",
            "wide wait tree of texts",
            "answers failed or apart (N answers)",
            (ROUNDS as u64, ROUNDS as u64),
            (answered.apart, answered.apart),
            "0",
            pass
        )
    );
    Ok(pass)
}

/// The parent lookups one answer takes on a tree of texts opened cold that is one chain of
/// `depth` nodes, another writer's edit of its deepest node's text: the node's climb to its root,
/// and its stale ancestors', each level read in where the walk steps.
fn climb_cost(dir: &Path, depth: usize) -> Result<u64, StorageError> {
    let label = format!("scale-composite-climb-{depth}");
    let mut bench = Bench::open(dir, &label, &Kind::Tree(Box::new(texts())))?;
    bench.theirs(&|_| {
        let mut node = texted_node(depth, "leaf");
        for at in (0..depth.saturating_sub(1)).rev() {
            let Value::Object(mut fields) = texted_node(at, "node") else {
                continue;
            };
            fields.insert("children", Value::Array(vec![node]));
            node = Value::Object(fields);
        }
        Value::Array(vec![node])
    })?;
    retire_feed(&mut bench)?;
    let mut bench = bench.reopen()?;
    bench.theirs(&|value| node_edit(value, &vec![0; depth], ('X', 2)))?;
    let before = sequence::v2::CLIMBED.load(Ordering::Relaxed);
    let fed = bench.feed(32)?;
    let climbed = sequence::v2::CLIMBED.load(Ordering::Relaxed) - before;
    if !matches!(fed, Fed::Applied { .. }) {
        return Err(StorageError::Invariant(format!("{label}: {fed:?}")));
    }
    let held = bench.store().fields().read(&bench.field)?;
    let canonical = bench
        .other
        .overlay()
        .and_then(|field| field.value())
        .map_err(|error| engine(&error))?;
    if held != canonical {
        return Err(StorageError::Invariant(format!(
            "{label}: the device reads another value than the deployment's"
        )));
    }
    Ok(climbed)
}

/// The most directory leaf bytes an answer holds after a persist in the pages it wrote, for a
/// list of `n` items opened cold, each holding a text of about a directory page: another writer's
/// edit of each item in turn, each answered alone while the device's own record keeps an overlay.
/// A written page keeps its leaves' data only while an entry on it waits.
fn resident_wait(dir: &Path, n: usize) -> Result<Answered, StorageError> {
    let label = format!("scale-composite-resident-{n}");
    let mut bench = Bench::open(dir, &label, &Kind::List(Box::new(texts())))?;
    bench.theirs(&|_| {
        Value::Array(
            (0..n)
                .map(|at| texted_node(at, &format!("{at:020000}")))
                .collect(),
        )
    })?;
    retire_feed(&mut bench)?;
    let mut bench = bench.reopen()?;
    bench.write(&|value| node_edit(value, &[0], ('D', 4)))?;
    let edit = |value: &Value, round: usize| node_edit(value, &[round], ('X', 2));
    answers(&mut bench, (n, 1), &edit)
}

/// A list of texts, or a tree whose roots hold four children each, small enough that the
/// directory holds several items' or sibling lists' entries a page, opened cold: the device's own
/// records of one item's text or child after another, each placed while the next is pending, so
/// each answer places the device's own entry and checkpoints the canonical version while the
/// pending record's item still waits on a page it writes (docs/spec/storage/fields/overlay.md,
/// Waiting).
fn strip_wait(dir: &Path, tree: bool) -> Result<bool, StorageError> {
    const ITEMS: usize = 8;
    const ROUNDS: usize = 3 * ITEMS;
    let (name, kind) = if tree {
        ("tree", Kind::Tree(Box::new(texts())))
    } else {
        ("list of texts", Kind::List(Box::new(texts())))
    };
    let label = format!("scale-composite-strip-wait-{}", u8::from(tree));
    let mut bench = Bench::open(dir, &label, &kind)?;
    bench.theirs(&|_| {
        Value::Array(
            (0..ITEMS)
                .map(|at| {
                    let Value::Object(mut node) = texted_node(at, &format!("{at:0100}")) else {
                        return Value::Null;
                    };
                    if tree {
                        let children = (0..4).map(|child| texted_node(child, "c")).collect();
                        node.insert("children", Value::Array(children));
                    }
                    Value::Object(node)
                })
                .collect(),
        )
    })?;
    retire_feed(&mut bench)?;
    let mut bench = bench.reopen()?;
    let edit = |value: &Value, round: usize| {
        let at = round % ITEMS;
        if tree {
            node_edit(value, &[at, round % 4], ('D', 2))
        } else {
            node_edit(value, &[at], ('D', 2))
        }
    };
    bench.write(&|value| edit(value, 0))?;
    let mut tally = Tally::default();
    for round in 0..ROUNDS {
        bench.write(&|value| edit(value, round + 1))?;
        bench.place()?;
        let parity = retire_feed(&mut bench)
            .and_then(|_| bench.store().fields().read(&bench.field))
            .and_then(|_| bench.store().fields().parity(&bench.field));
        match parity {
            Ok(parity) => {
                tally.checks += 1;
                if parity.kept != parity.folded {
                    tally.apart += 1;
                    tally
                        .first
                        .get_or_insert_with(|| format!("round {round}: a value apart"));
                }
            }
            Err(error) => {
                tally.apart += 1;
                tally
                    .first
                    .get_or_insert_with(|| format!("round {round}: {error}"));
                break;
            }
        }
    }
    if let Some(first) = &tally.first {
        eprintln!("strip wait {name}: {first}");
    }
    let pass = tally.apart == 0;
    println!(
        "{}",
        super::gate(
            "overlay",
            &format!("strip wait {name}"),
            "answers failed or apart (N answers)",
            (ROUNDS as u64, ROUNDS as u64),
            (tally.apart, tally.apart),
            "0",
            pass
        )
    );
    Ok(pass)
}

/// A persist weighed and dropped: it reads the store's rows and its own, and writes only its own.
struct Weighed<'a> {
    under: &'a sequence::v2::Memory,
    own: sequence::v2::Memory,
}

impl sequence::v2::Nodes for Weighed<'_> {
    fn read(
        &self,
        key: &sequence::v2::Key,
    ) -> Result<std::sync::Arc<sequence::v2::Page>, sequence::Error> {
        self.own.read(key).or_else(|_| self.under.read(key))
    }

    fn write(&mut self, page: sequence::v2::Page) -> Result<sequence::v2::Key, sequence::Error> {
        self.own.write(page)
    }

    fn retire(&mut self, key: &sequence::v2::Key) -> Result<(), sequence::Error> {
        self.own.retire(key)
    }
}

/// A copy of a field persisted into a store its writes never reach, as an overlay's persist
/// weighed and dropped (`keep_overlay`): the field's own next persist, into the store it reads,
/// must still write every page it changed, so the field opened from that store holds what it
/// does. Its list's view and order span pages enough that an edit near its start and one near its
/// end change pages apart.
fn discard_keep() -> Result<bool, String> {
    const ITEMS: u64 = 4_000;
    let kind = Kind::List(Box::new(Kind::Value));
    let mut field = sequence::v2::Field::new(&kind).map_err(|error| error.to_string())?;
    let typist = super::costs::typist();
    let id = |clock| sequence::Id {
        writer: typist,
        clock,
    };
    let place = |field: &mut sequence::v2::Field, at: u64, left: Option<u64>| {
        let edits = super::costs::edit(
            Vec::new(),
            sequence::v2::ListEdit::Place {
                parent: None,
                left: left.map(id),
                values: vec![number(usize::try_from(at).unwrap_or(0))],
            },
        );
        super::costs::place(field, at + 1, at, &edits)
    };
    for at in 0..ITEMS {
        place(&mut field, at, at.checked_sub(1))?;
    }
    let mut store = sequence::v2::Memory::new();
    store.stamp(1);
    field
        .persist(&mut store, &mut sequence::v2::Hashes::default())
        .map_err(|error| error.to_string())?;
    place(&mut field, ITEMS, Some(10))?;
    field
        .root(&mut sequence::v2::Hashes::default())
        .map_err(|error| error.to_string())?;
    let mut weighed = field.clone();
    let mut dropped = Weighed {
        under: &store,
        own: sequence::v2::Memory::new(),
    };
    dropped.own.stamp(2);
    weighed
        .persist(&mut dropped, &mut sequence::v2::Hashes::default())
        .map_err(|error| error.to_string())?;
    drop((weighed, dropped));
    place(&mut field, ITEMS + 1, Some(ITEMS - 10))?;
    store.stamp(2);
    let tops = field
        .persist(&mut store, &mut sequence::v2::Hashes::default())
        .map_err(|error| error.to_string())?;
    let held = field.value().map_err(|error| error.to_string())?;
    let opened = sequence::v2::Field::open(&kind, &store, &tops)
        .and_then(|opened| opened.value())
        .map_err(|error| error.to_string());
    let apart = match &opened {
        Ok(value) => u64::from(*value != held),
        Err(error) => {
            eprintln!("discard keep: {error}");
            1
        }
    };
    let pass = apart == 0;
    println!(
        "{}",
        super::gate(
            "overlay",
            "discard keep",
            "fields apart after a dropped copy's persist",
            (ITEMS, ITEMS),
            (apart, apart),
            "0",
            pass
        )
    );
    Ok(pass)
}

/// The waiting gates: answers on fields opened cold whose entries wait in the directory.
fn waits(dir: &Path) -> Result<bool, StorageError> {
    let mut pass = answer_wait(dir, false)?;
    pass &= answer_wait(dir, true)?;
    pass &= strip_wait(dir, false)?;
    pass &= strip_wait(dir, true)?;
    pass &= wide_wait(dir)?;
    let small = climb_cost(dir, 3)?;
    let large = climb_cost(dir, 30)?;
    pass &= super::linear("overlay", "climb depth", "parent lookups", 3, small, large);
    let small = resident_wait(dir, 4)?;
    let large = resident_wait(dir, 40)?;
    for (n, answered) in [(4, &small), (40, &large)] {
        if let Some(first) = &answered.first {
            eprintln!("resident wait {n}: {first}");
        }
    }
    pass &= small.apart == 0 && large.apart == 0;
    // Memory is reported, never gated (docs/engineering/size.yaml, Resident).
    for (name, held) in [
        ("resident wait written", (small.resident, large.resident)),
        ("resident wait read", (small.read, large.read)),
    ] {
        println!(
            "{}",
            super::gate(
                "overlay",
                name,
                "directory leaf bytes",
                (4, 40),
                held,
                "reported",
                true
            )
        );
    }
    Ok(pass)
}

/// One node of a tree, or item of a list, numbered `at`.
fn numbered(at: usize) -> Value {
    Value::Object(Object::from([("n", number(at))]))
}

/// The field `retire wait` starts from, held canonical: a list of eight items whose texts hold
/// 3,000 characters each, or a tree of four roots of 200 children each.
fn retire_seeded(dir: &Path, tree: bool) -> Result<Bench, StorageError> {
    let kind = if tree {
        Kind::Tree(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)])))
    } else {
        Kind::List(Box::new(Kind::Map(vec![
            ("n".to_owned(), Kind::Count),
            ("s".to_owned(), Kind::Text),
        ])))
    };
    let label = format!("scale-composite-retire-wait-{}", u8::from(tree));
    let mut bench = Bench::open(dir, &label, &kind)?;
    if tree {
        for root in 0..4 {
            bench.theirs(&|value| {
                let mut items = items(value);
                items.push(numbered(root));
                Value::Array(items)
            })?;
            for held in (0..200).step_by(50) {
                bench.theirs(&|value| {
                    let mut items = items(value);
                    if let Some(list) = siblings(&mut items, &[root]) {
                        list.extend((held..held + 50).map(numbered));
                    }
                    Value::Array(items)
                })?;
            }
        }
    } else {
        bench.theirs(&|_| {
            Value::Array(
                (0..8)
                    .map(|at| {
                        let text: String = (0..3_000)
                            .map(|at| char::from(b'a' + u8::try_from(at % 26).unwrap_or(0)))
                            .collect();
                        Value::Object(Object::from([
                            ("n", number(at)),
                            ("s", Value::String(text)),
                        ]))
                    })
                    .collect(),
            )
        })?;
    }
    retire_feed(&mut bench)?;
    Ok(bench)
}

/// Every entry the device does not hold yet, an answer each: the device's own records placed.
fn retire_feed(bench: &mut Bench) -> Result<u64, StorageError> {
    let mut placed = 0;
    while usize::try_from(bench.store().fields().seq(&bench.field)?).unwrap_or(usize::MAX)
        < bench.log.len()
    {
        match bench.feed(1)? {
            Fed::Applied { own, .. } => placed += u64::try_from(own.len()).unwrap_or(0),
            fed => return Err(StorageError::Invariant(format!("a feed: {fed:?}"))),
        }
    }
    Ok(placed)
}

/// `value` with container `at` (an item's text, or a root's children) given `count` of `mark`,
/// or of nodes, at `offset`.
fn retire_edit(
    value: &Value,
    tree: bool,
    (at, offset): (usize, usize),
    (mark, count): (char, usize),
) -> Value {
    let mut items = items(value);
    if tree {
        if let Some(list) = siblings(&mut items, &[at]) {
            let offset = offset % (list.len() + 1);
            for _ in 0..count {
                list.insert(offset, numbered(offset));
            }
        }
    } else if let Some(Value::Object(fields)) = items.get_mut(at) {
        let mut text = match fields.get("s") {
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        };
        let offset = offset % (text.len() + 1);
        text.insert_str(offset, &mark.to_string().repeat(count));
        fields.insert("s", Value::String(text));
    }
    Value::Array(items)
}

/// A container waiting in the directory on both versions while the canonical one checkpoints
/// (docs/spec/storage/fields/overlay.md, Waiting; docs/spec/storage/fields/checkpoints.md, Weight):
/// a list of texts of eight items, each 3,000 characters, or a tree of four roots of 200 children
/// each, held canonical; the device's records pending in one text or sibling list, never sent; then
/// another writer's edits of that container and of one no record touches, each answered alone, so
/// each answer opens both versions with every item or sibling list waiting, and the canonical
/// version checkpoints and retires their pages while the kept overlay names them. After each answer
/// the overlay the store keeps, read whole, must be a fold of the pending records again, and no row
/// it reads may be gone.
fn retire_wait(dir: &Path, tree: bool) -> Result<bool, StorageError> {
    let name = if tree { "tree" } else { "list of texts" };
    let mut bench = retire_seeded(dir, tree)?;
    let edit = |value: &Value, at, offset, mark| retire_edit(value, tree, (at, offset), mark);
    let mut tally = Tally::default();
    let mut checkpoints = std::collections::BTreeSet::new();
    let mut own = 0u64;
    for round in 0..48 {
        bench.write(&|value| edit(value, 1, round, ('D', 40)))?;
        bench.theirs(&|value| edit(value, 1, round * 37 + 11, ('X', 1)))?;
        bench.theirs(&|value| edit(value, 2, round * 53 + 7, ('Y', 1)))?;
        // Every sixth round the device's oldest record is placed as it wrote it: its own entry,
        // which the canonical version places and the overlay promotes where its fold stands.
        if round % 6 == 5 {
            bench.place()?;
        }
        match retire_feed(&mut bench) {
            Ok(placed) => own += placed,
            Err(error) => {
                tally.apart += 1;
                tally
                    .first
                    .get_or_insert_with(|| format!("round {round}: {error}"));
                break;
            }
        }
        match bench.store().fields().parity(&bench.field) {
            Ok(parity) => {
                checkpoints.insert(parity.checkpoint);
                tally.checks += 1;
                tally.stored += u64::from(parity.stored);
                if parity.kept != parity.folded {
                    tally.apart += 1;
                    tally.first.get_or_insert_with(|| {
                        format!("round {round}: the kept overlay apart from the fold")
                    });
                }
            }
            Err(error) => {
                tally.apart += 1;
                tally
                    .first
                    .get_or_insert_with(|| format!("round {round}: {error}"));
                break;
            }
        }
    }
    let checkpoints = u64::try_from(checkpoints.len()).unwrap_or(u64::MAX);
    // The history must reach what it names: checkpoints retiring rows, the kept overlay read
    // from its pages, and the device's own entries placed.
    let reached = tally.stored > 0 && checkpoints > 2 && own > 0;
    if let Some(first) = &tally.first {
        eprintln!("retire wait {name}: {first}");
    }
    if !reached {
        eprintln!(
            "retire wait {name}: {} kept, {checkpoints} checkpoints, {own} own entries",
            tally.stored
        );
    }
    let pass = tally.apart == 0 && reached;
    println!(
        "{}",
        super::gate(
            "overlay",
            &format!("retire wait {name}"),
            "overlays apart or unread (N checks, M checkpoints)",
            (tally.checks, checkpoints),
            (tally.apart, tally.apart),
            "0",
            pass
        )
    );
    Ok(pass)
}

#[derive(Default)]
struct Tally {
    checks: u64,
    stored: u64,
    apart: u64,
    first: Option<String>,
}

impl Tally {
    fn check(&mut self, store: &EmbeddedStore, field: &Field<'_>) -> Result<(), StorageError> {
        let parity = store.fields().parity(field)?;
        self.checks += 1;
        self.stored += u64::from(parity.stored);
        if parity.kept != parity.folded {
            self.apart += 1;
            self.first.get_or_insert_with(|| {
                format!(
                    "check {}: kept {:?}, folded {:?}",
                    self.checks, parity.kept.0, parity.folded.0
                )
            });
        }
        Ok(())
    }

    fn report(&self, name: &str) -> bool {
        if let Some(first) = &self.first {
            eprintln!("{name}: {first}");
        }
        let pass = self.apart == 0 && self.stored > 0;
        println!(
            "{}",
            super::gate(
                "overlay",
                name,
                "overlays apart (N checks, M from kept pages)",
                (self.checks, self.stored),
                (self.apart, self.apart),
                "0",
                pass
            )
        );
        pass
    }
}

/// Refuse one of the device's unsent records, or answer `Clock` from it.
fn settle(bench: &Bench, random: &mut Random, clock: bool) -> Result<(), StorageError> {
    let store = bench.store();
    let unsent: Vec<_> = store
        .fields()
        .batch(0, usize::MAX)?
        .into_iter()
        .filter(|held| !held.answered && !bench.sent.contains(&held.record.counter))
        .collect();
    if unsent.is_empty() {
        return Ok(());
    }
    let held = &unsent[pick(random, unsent.len())];
    let counter = held.record.counter;
    // A `Clock` answer says the deployment admitted nothing from its record on, so it may name
    // only a record past every one sent.
    if clock && bench.sent.last().is_none_or(|last| counter > *last) {
        let clock = store.fields().replica()?.clock + 1_000;
        return store.fields().settle(&Answer::Clock { counter, clock });
    }
    store.fields().send(&[&held.record])?;
    store.fields().settle(&Answer::Rejected {
        counter,
        data: None,
    })
}

fn parity(dir: &Path, shape: &Shape, steps: usize, seed: u64) -> Result<Tally, StorageError> {
    let mut bench = Bench::open(
        dir,
        &format!("parity-composite-{}-{seed}", shape.name),
        &shape.kind,
    )?;
    let mut random = Random(seed);
    let mut tally = Tally::default();
    for _ in 0..steps {
        match random.next() % 12 {
            0..=3 => {
                let seed = random.next() | 1;
                bench.write(&|value| (shape.random)(value, &mut Random(seed)))?;
            }
            4 | 5 => {
                let seed = random.next() | 1;
                bench.theirs(&|value| (shape.random)(value, &mut Random(seed)))?;
            }
            6 | 7 => {
                // The run writes what the device wrote, read on `B`, unless it diverges: a Head.
                let diverge = random.next() % 4 == 0;
                let seed = random.next() | 1;
                let fields = bench.store().fields();
                let held = fields
                    .batch(0, usize::MAX)?
                    .into_iter()
                    .find(|held| !held.answered && !bench.sent.contains(&held.record.counter));
                let Some(held) = held else { continue };
                let shown = fields
                    .images(&bench.field, &[held.record.counter])?
                    .into_iter()
                    .next()
                    .flatten();
                bench.push(&|value| match (&shown, diverge) {
                    (Some(shown), false) => shown.clone(),
                    _ => (shape.random)(value, &mut Random(seed)),
                })?;
            }
            8..=9 => match bench.feed(1 + pick(&mut random, 6))? {
                fed @ (Fed::Gap { .. } | Fed::Mismatch(_)) => {
                    tally
                        .first
                        .get_or_insert_with(|| format!("a feed did not hold: {fed:?}"));
                    tally.apart += 1;
                }
                Fed::Applied { .. } | Fed::Wait(_) => {}
            },
            10 => settle(&bench, &mut random, false)?,
            _ => settle(&bench, &mut random, true)?,
        }
        tally.check(bench.store(), &bench.field)?;
    }
    Ok(tally)
}

/// The store names an own apply's pages are counted under.
const SALTS: usize = 4;

/// Every kind's gates, in `shapes` order or, with `reverse`, last to first.
pub(super) fn run(dir: &Path, reverse: bool) -> Result<bool, StorageError> {
    let blocks = "allocations";
    let mut pass = discard_keep().map_err(StorageError::Invariant)?;
    pass &= waits(dir)?;
    pass &= reclaim_wait(dir)?;
    pass &= retire_wait(dir, false)?;
    pass &= retire_wait(dir, true)?;
    let mut shapes = shapes();
    if reverse {
        shapes.reverse();
    }
    for shape in shapes {
        if shape.name != "tree" {
            for (own, gate) in [(false, "remote apply"), (true, "own apply")] {
                let name = format!("{} {gate}", shape.name);
                let small = apply(dir, &shape, 500, own, 0)?;
                let large = apply(dir, &shape, 5_000, own, 0)?;
                pass &= super::flat(2, &name, blocks, 500, small.blocks, large.blocks);
                let peak = format!("{name} peak");
                pass &= super::linear(2, &peak, "peak bytes", 500, small.peak, large.peak);
                let read = format!("{name} read order pages");
                pass &= super::none(2, &read, "order pages read", 500, small.read, large.read);
            }
        }
        if matches!(shape.name, "list" | "map") {
            // Past 500 records a list's orders are rows rather than its directory's entry, so
            // the pages an answer reaches are counted where both sizes hold them as rows. The
            // store's name seeds its replica id, which decides where the device's items fall in
            // the order's pages, so each size runs under several and the most any reads is gated.
            let (mut pages, mut read) = ((0, 0), (0, 0));
            for salt in 0..SALTS {
                let small = apply(dir, &shape, 2_000, true, salt)?;
                let large = apply(dir, &shape, 20_000, true, salt)?;
                pages = (pages.0.max(small.pages), pages.1.max(large.pages));
                read = (read.0.max(small.read), read.1.max(large.read));
            }
            let name = format!("{} own apply pages", shape.name);
            pass &= super::flat(2, &name, "order pages read", 2_000, pages.0, pages.1);
            let name = format!("{} own apply read order pages", shape.name);
            pass &= super::none(2, &name, "order pages read", 2_000, read.0, read.1);
        }
        let mut tally = Tally::default();
        for seed in 1..=8u64 {
            let run = parity(dir, &shape, 300, seed.wrapping_mul(0x9E37_79B9_7F4A_7C15))?;
            tally.checks += run.checks;
            tally.stored += run.stored;
            tally.apart += run.apart;
            if tally.first.is_none() {
                tally.first = run.first.map(|first| format!("seed {seed}: {first}"));
            }
        }
        pass &= tally.report(&format!("overlay parity {} remote", shape.name));
    }
    pass &= open_cost(dir)?;
    Ok(pass)
}
