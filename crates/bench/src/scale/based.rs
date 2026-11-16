//! `based [dir] [pack]`: ten writers type into one text the device holds landed. Nine reach the
//! device through its feed; the device writes the whole text its client read some feed rows
//! earlier, its call naming the landing it read at (docs/spec/fields/base.yaml, Device), then at
//! once the next keystroke from what that write showed (Shown), and once naming none, as a call of
//! no client's answers does. Every keystroke inserts a character no other does, or deletes one, so
//! the deployment's text names each insert once unless it was deleted: lost, duplicated and
//! resurrected characters are counted. Each device write's lens rows moved (`work.excluded`) are
//! counted beside the feed rows its window held.
//!
//! - `waited`: the window's rows arrive in a tail that waits for more, filed and counted in the
//!   store's landing but not yet shown, and the client is handed that landing.
//! - `unshown`: a write whose fold renders past Depth, so its document holds the argument, then
//!   the client's next write from it (`fold.rs`).
//! - `writers`: the steps a write's base takes (rows walked back, entries looked up) at 10 and 100
//!   writers, the window one row of each other writer at most: held linear in the writers.
//! - `reopened`, with the bench application's `pack`: the landing the core hands its host after
//!   its store instance ended and reopened under it, against the store's own (`reopen.rs`), and
//!   what two clients sharing a watch are released while it owes a run (`released.rs`).

#![expect(
    clippy::cast_precision_loss,
    reason = "a harness's small counts as a report's means"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sequence::fold::{Fold, Row};
use sequence::{Kind, Writer};
use storage::Value;
use value::Object;

use super::fielded::{failed, Failed};
use super::fold::{stamped, Device, Sent, BODY, NOTES};
use crate::fixture::Random;

const WRITERS: u8 = 10;
const WRITES: usize = 600;
/// The most feed rows that land between the device's read and its write.
const WINDOW: u64 = 9;
/// The writes each size of the `writers` gate makes.
const SCALED: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    /// A call naming no landing, diffed at the store.
    Store,
    /// A call naming the landing its client read at, the window's rows fed after the read.
    Handed,
    /// The window's rows filed in a tail that waits before the read, unshown when it is handed.
    Waited,
}

#[derive(Default)]
struct Counted {
    lost: usize,
    duplicated: usize,
    resurrected: usize,
    writes: u64,
    window: u64,
    excluded: u64,
    based: u64,
}

struct Typists {
    device: Device,
    model: Fold,
    counters: BTreeMap<u8, u64>,
    stamp: u64,
    next: u32,
    inserted: BTreeSet<char>,
    deleted: BTreeSet<char>,
    random: Random,
    writers: u8,
}

impl Typists {
    fn open(dir: &Path, label: &str, writers: u8) -> Result<Self, Failed> {
        let mut device = Device::open_on(dir, label, NOTES, BODY)?;
        let mut patch = Object::new();
        patch.insert(BODY, Value::String("a".to_owned()));
        let sent = device.put(patch)?;
        device.merged(&sent)?;
        let mut typists = Self {
            device,
            model: Fold::new(Kind::Text, Fold::TOP),
            counters: BTreeMap::new(),
            stamp: 0,
            next: 0,
            inserted: BTreeSet::new(),
            deleted: BTreeSet::new(),
            random: Random(0x9E37_79B9_7F4A_7C15),
            writers,
        };
        let row = typists.own(sent.row.as_ref())?;
        let (table, id, field) = typists.device.place();
        typists
            .device
            .store
            .fields()
            .grant_all(&[(table, id, field, "cap".to_owned(), 0)])?;
        typists.device.feed(vec![(&row, false)])?;
        Ok(typists)
    }

    fn own(&mut self, row: Option<&Row>) -> Result<Row, Failed> {
        let row = row.ok_or_else(|| failed("a write carried no row"))?;
        self.stamp += 1;
        let row = stamped(row, self.stamp);
        self.model.apply(&row).map_err(failed)?;
        Ok(row)
    }

    fn text(value: Option<Value>) -> String {
        match value {
            Some(Value::String(text)) => text,
            _ => String::new(),
        }
    }

    /// One keystroke into `text`: a fresh character inserted, or one of its own deleted.
    fn typed(&mut self, text: &str) -> String {
        let mut chars: Vec<char> = text.chars().collect();
        let pick = self.random.next();
        if !chars.is_empty() && pick % 5 == 0 {
            let at = usize::try_from(pick / 5).unwrap_or(0) % chars.len();
            self.deleted.insert(chars.remove(at));
        } else {
            self.next += 1;
            let typed = char::from_u32(0x4E00 + self.next).unwrap_or('?');
            self.inserted.insert(typed);
            let at = usize::try_from(pick / 5).unwrap_or(0) % (chars.len() + 1);
            chars.insert(at, typed);
        }
        chars.into_iter().collect()
    }

    /// One keystroke of another writer, sequenced on the deployment: the row its feed carries.
    fn theirs(&mut self) -> Result<Row, Failed> {
        let by = 1 + u8::try_from(self.random.next() % u64::from(self.writers - 1)).unwrap_or(0);
        let writer = Writer([by; sequence::WRITER]);
        let counter = self.counters.entry(by).or_default();
        *counter += 1;
        let counter = *counter;
        let head = Self::text(Some(self.model.value(None).map_err(failed)?));
        let written = Value::String(self.typed(&head));
        let frontier = self.model.frontier();
        let ops = self
            .model
            .write(None, (&writer, counter), (&writer, counter << 24), &written)
            .map_err(failed)?;
        self.stamp += 1;
        let row = Row {
            writer,
            counter,
            stamp: self.stamp,
            frontier,
            ops,
        };
        self.model
            .settle(&writer, counter, self.stamp)
            .map_err(failed)?;
        Ok(row)
    }

    fn excluded(&self) -> Result<u64, Failed> {
        Ok(self
            .device
            .store
            .fields()
            .work(&self.device.place())?
            .excluded)
    }

    fn fed(&mut self, rows: &[Row], more: bool) -> Result<(), Failed> {
        self.device
            .page(rows.iter().map(|row| (row, false)).collect(), more)?;
        Ok(())
    }

    fn mine(&mut self, case: Case, most: u64, counted: &mut Counted) -> Result<(), Failed> {
        let window = self.random.next() % (most + 1);
        let mut rows = Vec::new();
        for _ in 0..window {
            rows.push(self.theirs()?);
        }
        if case == Case::Waited {
            self.fed(&rows, true)?;
        }
        let landed = self.device.store.fields().landed()?;
        let seen = Self::text(self.device.value()?);
        if case != Case::Waited {
            for row in &rows {
                self.fed(std::slice::from_ref(row), false)?;
            }
        }
        let mut patch = Object::new();
        let written = self.typed(&seen);
        patch.insert(BODY, Value::String(written));
        let before = self.excluded()?;
        let based = self.device.store.fields().based();
        let sent = if case == Case::Store {
            self.device.put(patch)?
        } else {
            self.device.handed(patch, landed)?
        };
        counted.based += self.device.store.fields().based() - based;
        counted.excluded += self.excluded()?.saturating_sub(before);
        counted.window += window;
        counted.writes += 1;
        let next = if case == Case::Store {
            None
        } else {
            Some(self.next(counted)?)
        };
        for sent in std::iter::once(sent).chain(next) {
            self.device.merged(&sent)?;
            let row = self.own(sent.row.as_ref())?;
            self.device.feed(vec![(&row, false)])?;
        }
        Ok(())
    }

    /// The client's next keystroke, made from what the write before showed it, before any feed
    /// or answer reaches the device (docs/spec/fields/base.yaml, Shown).
    fn next(&mut self, counted: &mut Counted) -> Result<Sent, Failed> {
        let landed = self.device.store.fields().landed()?;
        let seen = Self::text(self.device.value()?);
        let mut patch = Object::new();
        patch.insert(BODY, Value::String(self.typed(&seen)));
        counted.writes += 1;
        self.device.handed(patch, landed)
    }

    fn counted(&mut self, mut counted: Counted) -> Result<Counted, Failed> {
        let text = Self::text(Some(self.model.value(None).map_err(failed)?));
        let mut seen: BTreeMap<char, usize> = BTreeMap::new();
        for typed in text.chars() {
            *seen.entry(typed).or_default() += 1;
        }
        for typed in &self.inserted {
            match (
                self.deleted.contains(typed),
                seen.get(typed).copied().unwrap_or(0),
            ) {
                (false, 0) => counted.lost += 1,
                (true, 1..) => counted.resurrected += 1,
                (_, 2..) => counted.duplicated += 1,
                _ => {}
            }
        }
        let device = Self::text(self.device.value()?);
        if device != text {
            return Err(failed("the device's text is apart from the deployment's"));
        }
        Ok(counted)
    }
}

fn typed(dir: &Path, case: Case, writers: u8, keystrokes: usize) -> Result<Counted, Failed> {
    let label = match case {
        Case::Store => "based-store",
        Case::Handed => "based-handed",
        Case::Waited => "based-waited",
    };
    let most = if writers == WRITERS {
        WINDOW
    } else {
        u64::from(writers - 1)
    };
    let mut typists = Typists::open(dir, &format!("{label}-{writers}"), writers)?;
    let mut counted = Counted::default();
    for _ in 0..keystrokes {
        typists.mine(case, most, &mut counted)?;
    }
    typists.counted(counted)
}

fn report(name: &str, writers: u8, counted: &Counted) {
    let made = counted.writes.max(1) as f64;
    println!(
        "based: {name}: {} writes at {writers} writers: {} lost, {} duplicated, {} resurrected; \
         window {:.2} feed rows a write; lens rows moved {:.2} a write; base steps {:.2} a write",
        counted.writes,
        counted.lost,
        counted.duplicated,
        counted.resurrected,
        counted.window as f64 / made,
        counted.excluded as f64 / made,
        counted.based as f64 / made,
    );
}

const fn exact(counted: &Counted) -> bool {
    counted.lost == 0 && counted.duplicated == 0 && counted.resurrected == 0
}

/// The steps a declared write's base takes as the writers grow tenfold, the window up to one row
/// of each other writer.
fn writers(dir: &Path) -> Result<bool, Failed> {
    let small = typed(dir, Case::Handed, 10, SCALED)?;
    report("writers", 10, &small);
    let large = typed(dir, Case::Handed, 100, SCALED)?;
    report("writers", 100, &large);
    let per = |counted: &Counted| counted.based / counted.writes.max(1);
    let linear = super::linear(
        "base",
        "based: a declared write's base",
        "steps a write",
        10,
        per(&small),
        per(&large),
    );
    Ok(linear && exact(&small) && exact(&large))
}

pub(super) fn run(dir: &Path, pack: Option<&str>) -> Result<bool, Failed> {
    let store = typed(dir, Case::Store, WRITERS, WRITES)?;
    report("diffed at the store", WRITERS, &store);
    let handed = typed(dir, Case::Handed, WRITERS, WRITES)?;
    report("diffed at the landing handed", WRITERS, &handed);
    let waited = typed(dir, Case::Waited, WRITERS, WRITES)?;
    report("waited: the window filed unshown", WRITERS, &waited);
    let mut held = exact(&handed) && exact(&waited);
    held &= writers(dir)?;
    held &= super::fold::unshown(dir)? == 0;
    if let Some(pack) = pack {
        held &= reopened(dir, pack)?;
    }
    Ok(held)
}

#[cfg(not(feature = "device"))]
fn reopened(_: &Path, _: &str) -> Result<bool, Failed> {
    Err(failed(
        "`based` with a pack needs the bench's device feature",
    ))
}

#[cfg(feature = "device")]
fn reopened(dir: &Path, pack: &str) -> Result<bool, Failed> {
    let landed = super::reopen::landed(&dir.join("based-reopened"), pack).map_err(failed)?;
    let released = super::released::run(dir, pack).map_err(failed)?;
    Ok(landed && released)
}
