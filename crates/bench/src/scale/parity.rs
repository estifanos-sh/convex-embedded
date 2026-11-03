//! `overlay parity`: the overlay the store keeps between operations against the one a fold of
//! every pending record gives again on the same canonical version, value and root, after every
//! step of a seeded history that crosses each way an overlay moves apart from its records:
//!
//! - appends on the device's own pending records, offline, which the kept overlay takes on;
//! - another writer's entries, which move the canonical version under the pending records;
//! - the device's own records placed by its feed, merged or as Heads its run wrote otherwise,
//!   and empty Heads, so the records standing on a Head'ed one fold apart or stay out;
//! - a pending record refused, and the records that named its ids with it;
//! - a `Clock` answer, which renames every id the records from it on minted;
//! - a snapshot installed under the pending records.
//!
//! A text runs on the harness's device and deployment three times, each with every class above:
//! with short writes; with wide ones, whose snapshots install under records an earlier install
//! kept with no after-image; and with long ones, mostly offline, whose records soon weigh as much
//! as the overlay's pages, so opens read kept pages. A list of maps (a field of containers) runs
//! on the device alone. A searched text, scripted, takes another writer's insert after an item a
//! pending record took out, between an overridden run and the item its override names, and
//! audits its index against its text after each answer. Each line counts the checks, those whose
//! overlay was opened from the pages the store keeps it in, and the overlays apart, which must be
//! none.

use std::path::Path;

use sequence::{Answer, Kind};
use storage::{EmbeddedStore, Field, FieldAt, StorageError, Value};
use value::Object;

use crate::fixture::deployment::{Deployment, Intent};
use crate::fixture::device::Device;
use crate::fixture::{fresh, Random, Run};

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

fn intent(random: &mut Random, len: usize, long: u64) -> Intent {
    let rank = usize::try_from(random.next()).unwrap_or(0) % (len + 1);
    let remove = if random.next() % 3 == 0 {
        usize::try_from(random.next() % 4).unwrap_or(0)
    } else {
        0
    };
    Intent {
        rank,
        remove,
        text: "x".repeat(1 + usize::try_from(random.next() % long).unwrap_or(0)),
        ..Intent::default()
    }
}

fn pick(random: &mut Random, len: usize) -> usize {
    usize::try_from(random.next()).unwrap_or(0) % len.max(1)
}

/// The device's records it has not sent, oldest first.
fn held(store: &EmbeddedStore) -> Result<Vec<u64>, StorageError> {
    Ok(store
        .fields()
        .batch(0, usize::MAX)?
        .into_iter()
        .filter(|held| !held.answered)
        .map(|held| held.record.counter)
        .collect())
}

/// Refuse one of the device's unsent records, or answer `Clock` from it.
fn settle(store: &EmbeddedStore, random: &mut Random, clock: bool) -> Result<(), StorageError> {
    let unsent = held(store)?;
    if unsent.is_empty() {
        return Ok(());
    }
    let counter = unsent[pick(random, unsent.len())];
    if clock {
        let clock = store.fields().replica()?.clock + 1_000;
        return store.fields().settle(&Answer::Clock { counter, clock });
    }
    let record = store
        .fields()
        .batch(0, usize::MAX)?
        .into_iter()
        .find(|held| held.record.counter == counter);
    if let Some(record) = record {
        store.fields().send(&[&record.record])?;
    }
    store.fields().settle(&Answer::Rejected {
        counter,
        data: None,
    })
}

fn feed(device: &mut Device, deployment: &mut Deployment, page: usize) -> Result<(), StorageError> {
    match device.feed(deployment, page)? {
        storage::Fed::Gap { .. } | storage::Fed::Mismatch(_) => {
            device.snapshot(deployment, b"repair")?;
        }
        storage::Fed::Applied { .. } | storage::Fed::Wait(_) => {}
    }
    Ok(())
}

fn text(
    dir: &Path,
    steps: usize,
    (name, width, actions): (&str, u64, u64),
) -> Result<Tally, StorageError> {
    let mut deployment = Deployment::new();
    let mut device = Device::open(&fresh(dir, &format!("parity-text-{name}")))?;
    let mut other = Device::open(&fresh(dir, &format!("parity-text-{name}-other")))?;
    device.diverge = 5;
    device.empty = 7;
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut tally = Tally::default();
    let mut run = Run::default();
    for step in 0..steps {
        match random.next() % actions {
            0..=4 | 12.. => {
                let len = device.text()?.chars().count();
                device.write(intent(&mut random, len, width))?;
            }
            5 => {
                let len = other.text()?.chars().count();
                other.write(intent(&mut random, len, width))?;
                other.push(&mut deployment, usize::MAX)?;
            }
            6 => {
                let room = pick(&mut random, 4) + 1;
                device.push(&mut deployment, room)?;
            }
            7 | 8 => feed(&mut device, &mut deployment, 4)?,
            9 => crate::fixture::catch_up(&mut other, &mut deployment, &mut run, 16)?,
            10 => {
                let clock = random.next() % 2 == 0;
                settle(&device.store, &mut random, clock)?;
            }
            _ if step % 3 == 0 => {
                device.snapshot(&mut deployment, format!("a{step}").as_bytes())?;
            }
            _ => {}
        }
        tally.check(&device.store, &device.field)?;
        tally.check(&other.store, &other.field)?;
    }
    Ok(tally)
}

static LIST: std::sync::LazyLock<Kind> =
    std::sync::LazyLock::new(|| Kind::List(Box::new(Kind::Map(Vec::new()))));

fn list(dir: &Path, steps: usize) -> Result<Tally, StorageError> {
    let device = Device::open(&fresh(dir, "parity-list"))?;
    let fields = device.store.fields();
    let field = Field::new(
        FieldAt::new("notes", "notes|parity", "items"),
        b"notes-parity-items",
        &LIST,
    );
    fields.create(&field)?;
    let mut random = Random(0xD1B5_4A32_D192_ED03);
    let mut tally = Tally::default();
    for step in 0..steps {
        let action = random.next() % 10;
        match action {
            7 => settle(&device.store, &mut random, false)?,
            8 => settle(&device.store, &mut random, true)?,
            _ => {}
        }
        let mut items = match fields.read(&field)? {
            Value::Array(items) => items,
            _ => Vec::new(),
        };
        match action {
            0..=3 => {
                let at = pick(&mut random, items.len() + 1).min(items.len());
                let number = f64::from(u32::try_from(step).unwrap_or(u32::MAX));
                items.insert(
                    at,
                    Value::Object(Object::from([("n", Value::Float64(number))])),
                );
            }
            4 if !items.is_empty() => {
                items.remove(pick(&mut random, items.len()));
            }
            5 if items.len() > 1 => {
                let item = items.remove(pick(&mut random, items.len()));
                let at = pick(&mut random, items.len() + 1).min(items.len());
                items.insert(at, item);
            }
            6 if !items.is_empty() => {
                let at = pick(&mut random, items.len());
                if let Value::Object(item) = &mut items[at] {
                    item.insert("n", Value::Float64(-1.0));
                }
            }
            _ => {}
        }
        let counter = fields.replica()?.next;
        fields.author(counter, "m", &[(field, Value::Array(items))])?;
        tally.check(&device.store, &field)?;
    }
    Ok(tally)
}

/// docs/spec/fields/conflicts.yaml, Commutes
fn split(dir: &Path) -> Result<bool, StorageError> {
    let mut deployment = Deployment::new();
    let mut device = Device::searched(&fresh(dir, "parity-split"))?;
    let mut other = Device::open(&fresh(dir, "parity-split-other"))?;
    let mut third = Device::open(&fresh(dir, "parity-split-third"))?;
    let mut run = Run::default();
    let mut tally = Tally::default();
    let typed = |rank: usize, text: &str, remove: usize| Intent {
        rank,
        remove,
        text: text.to_owned(),
        ..Intent::default()
    };
    for (rank, text) in [(0, "a"), (1, "l"), (2, "b")] {
        other.write(typed(rank, text, 0))?;
    }
    other.push(&mut deployment, usize::MAX)?;
    crate::fixture::catch_up(&mut device, &mut deployment, &mut run, 1)?;
    crate::fixture::catch_up(&mut other, &mut deployment, &mut run, 16)?;
    device.write(typed(1, "", 1))?;
    device.write(typed(2, "p", 0))?;
    other.write(typed(3, "u", 0))?;
    other.write(typed(3, "", 1))?;
    other.write(typed(2, "", 1))?;
    other.push(&mut deployment, usize::MAX)?;
    crate::fixture::catch_up(&mut third, &mut deployment, &mut run, 16)?;
    third.write(typed(2, "x", 0))?;
    third.push(&mut deployment, usize::MAX)?;
    let (mut audits, mut drifted) = (0, 0);
    while device.seq()? < deployment.seq {
        feed(&mut device, &mut deployment, 1)?;
        tally.check(&device.store, &device.field)?;
        audits += 1;
        drifted += u64::from(!device.store.fields().audit(&device.field)?);
    }
    let pass = audits > 0 && drifted == 0 && tally.apart == 0;
    println!(
        "{}",
        super::gate(
            "overlay",
            "overlay index split",
            "index apart from the text, overlays apart (N audits)",
            (audits, audits),
            (drifted, tally.apart),
            "0",
            pass
        )
    );
    Ok(pass)
}

pub(super) fn run(dir: &Path) -> Result<bool, StorageError> {
    let mut pass = text(dir, 600, ("short", 3, 12))?.report("overlay parity text");
    pass &= text(dir, 1200, ("wide", 48, 12))?.report("overlay parity wide text");
    pass &= text(dir, 600, ("long", 200, 36))?.report("overlay parity long text");
    pass &= list(dir, 400)?.report("overlay parity list");
    pass &= split(dir)?;
    Ok(pass)
}
