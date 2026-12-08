//! `bench-store twin window`: a field's window (docs/spec/fields/log.yaml, Unrendered) in the two
//! cases the drawn bursts cannot reach, hand built a seed each over every shape.
//!
//! - `unsown`: the device inserts a note, so its field is born on the seed of its value, and
//!   another start moved the row first, so the deployment's first row of the field is the seed of
//!   another value (docs/spec/fields/log.yaml, Born). The device's next record, run at head there,
//!   arrives on the field's first page beside that seed; with a second field born beside it the
//!   page waits in the window until that field's tail ends the round. Either way the field must be
//!   let go once, every answer holding (no `EMBEDDED_INVARIANT`), and a later answer of the field
//!   must hold too.
//! - `ahead`: a copy of the store wrote a row of the device's writer past its replica's last
//!   (docs/spec/sync/reclaim.yaml, Ahead), and it arrives on a page the window keeps beside an own
//!   row answered merged. A write made while the row waits must take a counter past the copy's.

use std::path::Path;

use sequence::Writer;
use sequence::fold::{Bases, Fold, Row};
use value::Value;

use super::Out;
use super::burst;
use super::history::Random;
use super::shown::{Note, Shape, committed, engine};

/// What the window cases counted.
#[derive(Default)]
pub(super) struct Windowed {
    pub(super) cases: u64,
    pub(super) unsown: u64,
    pub(super) kept: u64,
    pub(super) ahead: u64,
}

impl Windowed {
    pub(super) const fn add(&mut self, other: &Self) {
        self.cases += other.cases;
        self.unsown += other.unsown;
        self.kept += other.kept;
        self.ahead += other.ahead;
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} case(s): {} fields let go on another start's seed ({} of them on a page the window kept first), {} writes past a copy's row the window kept",
            self.cases, self.unsown, self.kept, self.ahead
        )
    }
}

/// The deployment's first row of `shape`'s field, the seed of a value other than `laid`, and the
/// deployment's fold of it.
fn other_seed(shape: Shape, random: &mut Random, laid: &Value) -> Out<(Row, Fold)> {
    for _ in 0..16 {
        let other = shape.edited(random, &shape.empty());
        if shape.compared(&other) == shape.compared(laid) {
            continue;
        }
        let mut model = Fold::new(shape.kind(), Fold::TOP);
        let row = committed(&mut model, (&Writer::deployment(), 1), 1, &other, 1)?;
        return Ok((row, model));
    }
    Err("window: no other seed drawn".to_owned())
}

fn unsown(dir: &Path, seed: u32, kept: bool, counted: &mut Windowed) -> Out<()> {
    let mut random = Random::new(seed ^ 0x756e_736f);
    let at = random.below(Shape::ALL.len()) % Shape::ALL.len();
    let (shape, second) = (Shape::ALL[at], Shape::ALL[(at + 1) % Shape::ALL.len()]);
    let laid = shape.edited(&mut random, &shape.empty());
    let mut born = vec![(shape, laid.clone())];
    if kept {
        born.push((second, second.edited(&mut random, &second.empty())));
    }
    let (mut note, insert) =
        Note::born(dir, seed.wrapping_add(u32::from(kept) << 30), shape, &born)?;
    let before = note.store.fields().let_go();
    let (sown, mut model) = other_seed(shape, &mut random, &laid)?;
    let sent = note.put(shape.edited(&mut random, &laid))?;
    note.hosted(insert)?;
    let writer = note.writer()?;
    let head = model.value(None).map_err(|error| engine(&error))?;
    let wrote = shape.edited(&mut random, &head);
    let mut frontier = model.frontier();
    frontier.raise(writer, sent.dot.saturating_sub(1));
    let ops = model
        .write(
            None,
            (&writer, sent.dot),
            (&Writer::head(writer, sent.dot), 0),
            &wrote,
        )
        .map_err(|error| engine(&error))?;
    let own = Row {
        writer,
        counter: sent.dot,
        stamp: 2,
        frontier,
        ops,
    };
    note.replaced(&sent)?;
    note.feed_answered(&[(&sown, false), (&own, false)], false)
        .map_err(|error| format!("unsown: the first page: {error}"))?;
    if kept {
        note.feed_to(second, &mut Bases::default(), &[], false)
            .map_err(|error| format!("unsown: the round's last tail: {error}"))?;
    }
    note.feed_answered(&[], false)
        .map_err(|error| format!("unsown: a later answer: {error}"))?;
    let let_go = note.store.fields().let_go() - before;
    if let_go != 1 {
        return Err(format!(
            "unsown: the field stood on another start's seed and was let go {let_go} times"
        ));
    }
    counted.unsown += 1;
    counted.kept += u64::from(kept);
    Ok(())
}

fn ahead(dir: &Path, seed: u32, counted: &mut Windowed) -> Out<()> {
    let mut random = Random::new(seed ^ 0x6168_6561);
    let at = random.below(Shape::ALL.len()) % Shape::ALL.len();
    let shape = Shape::ALL[at];
    let mut note = Note::new(dir, seed.wrapping_add(1 << 29), shape)?;
    let laid = shape.edited(&mut random, &shape.empty());
    let (first, second) = burst::first(&mut note, &mut random, (shape, laid))?;
    let Some(row) = &first.row else {
        return Err("ahead: the first write carried no row".to_owned());
    };
    let base = Row {
        stamp: 1,
        ..row.clone()
    };
    let mut model = Fold::new(shape.kind(), Fold::TOP);
    model.apply(&base).map_err(|error| engine(&error))?;
    note.feed_answered(&[(&base, false)], false)?;
    note.feed_to(second, &mut Bases::default(), &[], false)?;
    let writer = note.writer()?;
    let sent = note.put(shape.edited(&mut random, &note.value()?))?;
    let queued = note
        .queued(&sent, shape)?
        .ok_or("ahead: the second write queued no row")?;
    let merged = Row { stamp: 2, ..queued };
    model.apply(&merged).map_err(|error| engine(&error))?;
    note.merged(&sent, 2)?;
    let copy = sent.dot + 5;
    let head = model.value(None).map_err(|error| engine(&error))?;
    let copied = committed(
        &mut model,
        (&writer, copy),
        1_000_000,
        &shape.edited(&mut random, &head),
        3,
    )?;
    note.feed_answered(&[(&merged, false), (&copied, false)], false)?;
    let (rows, waits) = note.window(shape)?;
    if rows != 2 || !waits {
        return Err(format!(
            "ahead: the page was not kept: the window holds {rows} rows, the row waits: {waits}"
        ));
    }
    let typed = note.put(shape.edited(&mut random, &note.value()?))?;
    if typed.dot <= copy {
        return Err(format!(
            "ahead: a write while the row waits took counter {}, the deployment holding the copy's {copy}",
            typed.dot
        ));
    }
    note.feed_to(second, &mut Bases::default(), &[], false)?;
    let (rows, waits) = note.window(shape)?;
    if rows != 0 || waits {
        return Err(format!(
            "ahead: the round ended and the window holds {rows} rows, the row waits: {waits}"
        ));
    }
    counted.ahead += 1;
    Ok(())
}

/// Seed `seed`'s window cases: what they counted, and their failures.
pub(super) fn window(seed: u32) -> (Windowed, Vec<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-window-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Windowed::default();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        return (counted, vec![format!("window: threw {error}")]);
    }
    let mut failed = Vec::new();
    for kept in [false, true] {
        counted.cases += 1;
        if let Err(error) = unsown(&dir, seed, kept, &mut counted) {
            failed.push(error);
        }
    }
    counted.cases += 1;
    if let Err(error) = ahead(&dir, seed, &mut counted) {
        failed.push(error);
    }
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}
