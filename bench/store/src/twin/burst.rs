//! The live `revisions` and `kinds` checks' keystrokes as one seeded field-log case: the device
//! types record after record into one field while two other writers type into it too, each over
//! the log as far as it has read it; the deployment answers each record in queue order, merged,
//! run at head under its dot, or refused (docs/spec/fields/merge.yaml, Answered); and the feed
//! brings the log in pages at drawn points, a page the store waits on asked again from its cursor.
//! Every store call must hold, a refused record's archive included (docs/spec/mutations/revisions.yaml,
//! Shown), and the note must read as the deployment's once everything is answered and fed.
//!
//! `BURST_STEPS`, `BURST_OWN`, `BURST_THEIRS`, `BURST_ANSWERS`, `BURST_REFUSED`, `BURST_HEAD`,
//! `BURST_EARLY`, `BURST_MORE`, `BURST_ROUND`, `BURST_BLANK` and `BURST_UNWRITTEN` override the
//! draws, to isolate one interleaving: `BURST_BLANK` (0.2) types a record into the second field
//! alone, so the device's counters in the case's field skip, as in the live `kinds` check, whose
//! records each write one field; `BURST_UNWRITTEN` (0.3) answers a refusal as a committed run
//! that did not write the field, which refuses only that row (docs/spec/fields/log.yaml, Written);
//! `BURST_EARLY` (0.3) feeds a record's row before its answer lands, which a driver does when the
//! two race, so a page stops at an own row whose answer has not landed; `BURST_MORE` (0.3) ends a
//! page short of the log with more to come, and `BURST_ROUND` (0.3) holds the row's round open by
//! a second field of the note, landed by the device's first record, whose tail says `more` until
//! a later feed step ends it, its tail otherwise read with each page: either way the row waits
//! across pages that answer the device's records while the device types, so those pages wait
//! unfiled in the field's window until the row renders (docs/spec/fields/log.yaml, Unrendered).

use std::collections::VecDeque;
use std::path::Path;

use sequence::Writer;
use sequence::fold::{Bases, Fold, Op, Row};
use storage::Fed;
use value::Value;

use super::Out;
use super::history::Random;
use super::shown::{Note, Sent, Shape, engine};

/// Another device: its replica of the log as far as it read it, its writer and next counter, and
/// the clock it mints from.
struct Other {
    replica: Fold,
    read: usize,
    writer: Writer,
    counter: u64,
    clock: u64,
}

/// What a burst drew and counted.
#[derive(Default)]
pub(super) struct Burst {
    pub(super) cases: u64,
    pub(super) records: u64,
    pub(super) merged: u64,
    pub(super) replaced: u64,
    pub(super) refused: u64,
    pub(super) theirs: u64,
    pub(super) early: u64,
    pub(super) more: u64,
    pub(super) rounds: u64,
    pub(super) blank: u64,
    pub(super) unwritten: u64,
    /// The most rows a field's window kept at once.
    pub(super) window: u64,
}

/// The chance of each step and answer a case draws.
struct Draws {
    steps: usize,
    own: f64,
    theirs: f64,
    answers: f64,
    refused: f64,
    head: f64,
    early: f64,
    more: f64,
    round: f64,
    blank: f64,
    unwritten: f64,
}

impl Draws {
    fn new() -> Self {
        let knob = |name: &str, or: f64| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(or)
        };
        Self {
            steps: std::env::var("BURST_STEPS")
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(60),
            own: knob("BURST_OWN", 0.35),
            theirs: knob("BURST_THEIRS", 0.2),
            answers: knob("BURST_ANSWERS", 0.25),
            refused: knob("BURST_REFUSED", 0.2),
            head: knob("BURST_HEAD", 0.35),
            early: knob("BURST_EARLY", 0.3),
            more: knob("BURST_MORE", 0.3),
            round: knob("BURST_ROUND", 0.3),
            blank: knob("BURST_BLANK", 0.2),
            unwritten: knob("BURST_UNWRITTEN", 0.3),
        }
    }
}

fn minted(ops: &[Op]) -> u64 {
    ops.iter().map(Op::minted).sum()
}

struct Case {
    note: Note,
    shape: Shape,
    model: Fold,
    log: Vec<(Row, bool)>,
    fed: usize,
    pending: VecDeque<(Sent, bool)>,
    others: Vec<Other>,
    stamp: u64,
    random: Random,
    writer: Writer,
    draws: Draws,
    /// The note's second field, and whether its tail holds the row's round open.
    second: Shape,
    round: bool,
    window: u64,
}

impl Case {
    /// docs/spec/fields/log.yaml, Unrendered: a window stands only while its row waits, so the
    /// feed answer that ends the round files it whole.
    fn watched(&mut self) -> Out<()> {
        let (rows, waits) = self.note.window(self.shape)?;
        if rows > 0 && !waits {
            return Err(format!(
                "burst: the window keeps {rows} rows of a row that no longer waits"
            ));
        }
        self.window = self.window.max(rows);
        Ok(())
    }

    /// The next `count` rows of the log as one feed page, the last of its answer unless `more`,
    /// taken as fed once the store applied it whole.
    fn feed(&mut self, count: usize, more: bool) -> Out<()> {
        let end = (self.fed + count).min(self.log.len());
        if end == self.fed {
            return Ok(());
        }
        let page = self.log[self.fed..end].to_vec();
        let marked: Vec<(&Row, bool)> = page.iter().map(|(row, refused)| (row, *refused)).collect();
        let fed = self.note.feed_answered(&marked, more)?;
        if !self.round {
            self.note
                .feed_to(self.second, &mut Bases::default(), &[], false)?;
        }
        match fed {
            Fed::Applied { stalled: false, .. } => self.fed = end,
            Fed::Applied { stalled: true, .. } => {
                return Err("burst: the store stalled a page".to_owned());
            }
            Fed::Wait(_) | Fed::Unseeded => {}
        }
        self.watched()
    }

    fn type_own(&mut self, counted: &mut Burst) -> Out<()> {
        let shown = self.note.value()?;
        if self.draws.blank > 0.0 && self.random.next() < self.draws.blank {
            let other = self.note.value_of(self.second)?;
            let value = self.second.edited(&mut self.random, &other);
            let sent = self.note.put_to(self.second, value)?;
            self.pending.push_back((sent, true));
            counted.records += 1;
            return Ok(());
        }
        let value = self.shape.edited(&mut self.random, &shown);
        let sent = self
            .note
            .put(value.clone())
            .map_err(|error| format!("{error}; the note showed {shown:?}, the write {value:?}"))?;
        self.pending.push_back((sent, false));
        counted.records += 1;
        Ok(())
    }

    fn type_other(&mut self, at: usize, counted: &mut Burst) -> Out<()> {
        let Some(other) = self.others.get_mut(at) else {
            return Ok(());
        };
        let read = other.read + self.random.below(self.log.len() - other.read + 1);
        for (row, refused) in &self.log[other.read..read] {
            if row.writer == other.writer {
                continue;
            }
            if *refused {
                other.replica.spend(&row.writer, row.counter)
            } else {
                other.replica.apply(row)
            }
            .map_err(|error| engine(&error))?;
        }
        other.read = read;
        let seen = other.replica.value(None).map_err(|error| engine(&error))?;
        let value = self.shape.edited(&mut self.random, &seen);
        let frontier = other.replica.frontier();
        let ops = other
            .replica
            .write(
                None,
                (&other.writer, other.counter),
                (&other.writer, other.clock),
                &value,
            )
            .map_err(|error| engine(&error))?;
        if ops.is_empty() {
            return other
                .replica
                .replace(&other.writer, other.counter, None)
                .map_err(|error| engine(&error));
        }
        self.stamp += 1;
        let row = Row {
            writer: other.writer,
            counter: other.counter,
            stamp: self.stamp,
            frontier,
            ops,
        };
        other
            .replica
            .settle(&other.writer, other.counter, self.stamp)
            .map_err(|error| engine(&error))?;
        other.clock += minted(&row.ops) + 1;
        other.counter += 1;
        self.model.apply(&row).map_err(|error| engine(&error))?;
        self.log.push((row, false));
        counted.theirs += 1;
        Ok(())
    }

    /// The log's row of the answered record fed before its answer lands, when the draw says so.
    fn raced(&mut self, counted: &mut Burst) -> Out<()> {
        if self.random.next() >= self.draws.early {
            return Ok(());
        }
        counted.early += 1;
        self.feed(self.log.len() - self.fed, false)
    }

    /// The front record's answer: refused, logged empty and refused; merged, its queued row
    /// logged as sent; or run at head under its dot, minted under its Head writer, as the
    /// deployment does where the queued row no longer fits.
    fn answer(&mut self, counted: &mut Burst) -> Out<()> {
        let Some((sent, blank)) = self.pending.pop_front() else {
            return Ok(());
        };
        let queued = self.note.queued(&sent, self.shape)?;
        let roll = self.random.next();
        self.stamp += 1;
        let stamp = self.stamp;
        let Some(queued) = queued else {
            if blank {
                counted.blank += 1;
                if roll < self.draws.refused {
                    return self.note.rejected(&sent);
                }
            }
            return self.note.merged(&sent, stamp);
        };
        if roll < self.draws.refused {
            self.model
                .spend(&self.writer, sent.dot)
                .map_err(|error| engine(&error))?;
            self.log.push((
                Row {
                    stamp,
                    ops: Vec::new(),
                    ..queued
                },
                true,
            ));
            self.raced(counted)?;
            counted.refused += 1;
            if self.draws.unwritten > 0.0 && self.random.next() < self.draws.unwritten {
                counted.unwritten += 1;
                return self.note.unwritten(&sent, stamp, self.shape);
            }
            return self.note.rejected(&sent);
        }
        let merged = Row { stamp, ..queued };
        if roll >= self.draws.head && self.model.apply(&merged).is_ok() {
            self.log.push((merged, false));
            self.raced(counted)?;
            counted.merged += 1;
            return self.note.merged(&sent, stamp);
        }
        let seen = self.model.value(None).map_err(|error| engine(&error))?;
        let wrote = self.shape.edited(&mut self.random, &seen);
        let mut frontier = self.model.frontier();
        frontier.raise(self.writer, sent.dot.saturating_sub(1));
        let ops = self
            .model
            .write(
                None,
                (&self.writer, sent.dot),
                (&Writer::head(self.writer, sent.dot), 0),
                &wrote,
            )
            .map_err(|error| engine(&error))?;
        self.model
            .settle(&self.writer, sent.dot, stamp)
            .map_err(|error| engine(&error))?;
        self.log.push((
            Row {
                writer: self.writer,
                counter: sent.dot,
                stamp,
                frontier,
                ops,
            },
            false,
        ));
        self.raced(counted)?;
        counted.replaced += 1;
        self.note.replaced(&sent)
    }

    fn step(&mut self, counted: &mut Burst) -> Out<()> {
        let roll = self.random.next();
        let draws = &self.draws;
        if roll < draws.own {
            self.type_own(counted)
        } else if roll < draws.own + draws.theirs {
            let at = self.random.below(self.others.len());
            self.type_other(at, counted)
        } else if roll < draws.own + draws.theirs + draws.answers {
            self.answer(counted)
        } else {
            if self.round && self.random.next() < 0.5 {
                self.round = false;
                self.note
                    .feed_to(self.second, &mut Bases::default(), &[], false)?;
                return self.watched();
            }
            if !self.round && self.random.next() < self.draws.round {
                self.note
                    .feed_to(self.second, &mut Bases::default(), &[], true)?;
                self.round = true;
                counted.rounds += 1;
            }
            let count = 1 + self.random.below(3);
            let more = self.random.next() < self.draws.more && self.fed + count < self.log.len();
            counted.more += u64::from(more);
            self.feed(count, more)
        }
    }
}

/// The device's first record, writing the case's field `value` and the note's second field,
/// merged at stamp 1 and the second field's row fed, so both fields land. Answers the record's
/// send of the case's field, and the second field.
pub(super) fn first(
    note: &mut Note,
    random: &mut Random,
    (shape, value): (Shape, Value),
) -> Out<(Sent, Shape)> {
    let at = Shape::ALL
        .iter()
        .position(|each| each.field() == shape.field())
        .unwrap_or(0);
    let second = Shape::ALL[(at + 1) % Shape::ALL.len()];
    let written = second.edited(random, &second.empty());
    let mut sent = note
        .put_both([(shape, value), (second, written)])?
        .into_iter();
    let (Some(first), Some(landing)) = (sent.next(), sent.next()) else {
        return Err("burst: the first write sent no record".to_owned());
    };
    note.merged(&first, 1)?;
    let Some(landed) = &landing.row else {
        return Err("burst: the second field's first write carried no row".to_owned());
    };
    note.feed_to(
        second,
        &mut Bases::default(),
        &[&Row {
            stamp: 1,
            ..landed.clone()
        }],
        false,
    )?;
    Ok((first, second))
}

fn case(dir: &Path, seed: u32, counted: &mut Burst) -> Out<()> {
    let mut random = Random::new(seed ^ 0x6275_7273);
    let shape = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let mut note = Note::new(dir, seed.wrapping_add(3 << 30), shape)?;
    let mut model = Fold::new(shape.kind(), Fold::TOP);
    let mut value = shape.empty();
    for _ in 0..=random.below(6) {
        value = shape.edited(&mut random, &value);
    }
    let (first, second) = first(&mut note, &mut random, (shape, value))?;
    let writer = note.writer()?;
    let Some(row) = &first.row else {
        return Err("burst: the first write carried no row".to_owned());
    };
    let base = Row {
        stamp: 1,
        ..row.clone()
    };
    model.apply(&base).map_err(|error| engine(&error))?;
    let others = [7_u8, 9]
        .into_iter()
        .map(|byte| Other {
            replica: Fold::new(shape.kind(), Fold::TOP),
            read: 0,
            writer: Writer([byte; sequence::WRITER]),
            counter: 1,
            clock: 1,
        })
        .collect();
    let mut case = Case {
        note,
        shape,
        model,
        log: vec![(base, false)],
        fed: 0,
        pending: VecDeque::new(),
        others,
        stamp: 1,
        random,
        writer,
        draws: Draws::new(),
        second,
        round: false,
        window: 0,
    };
    case.feed(1, false)?;
    for step in 0..case.draws.steps {
        case.step(counted)
            .map_err(|error| format!("burst seed {seed} step {step}: {error}"))?;
    }
    while !case.pending.is_empty() {
        case.answer(counted)
            .map_err(|error| format!("burst seed {seed} answering: {error}"))?;
    }
    if case.round {
        case.round = false;
        case.note
            .feed_to(case.second, &mut Bases::default(), &[], false)?;
    }
    for _ in 0..2 {
        case.feed(case.log.len() - case.fed, false)
            .map_err(|error| format!("burst seed {seed} last feed: {error}"))?;
    }
    if case.fed < case.log.len() {
        return Err(format!(
            "burst seed {seed}: the store applied {} of the log's {} rows",
            case.fed,
            case.log.len()
        ));
    }
    let (rows, _) = case.note.window(shape)?;
    if rows > 0 {
        return Err(format!(
            "burst seed {seed}: the window keeps {rows} rows once the log is fed"
        ));
    }
    counted.window = counted.window.max(case.window);
    let want = case.model.value(None).map_err(|error| engine(&error))?;
    let read = case.note.value()?;
    if shape.compared(&read) != shape.compared(&want) {
        return Err(format!(
            "burst seed {seed}: the note's head: read {read:?}, the deployment's {want:?}"
        ));
    }
    counted.cases += 1;
    Ok(())
}

/// Seed `seed`'s burst: what it counted, and its failure.
pub(super) fn burst(seed: u32) -> (Burst, Option<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-burst-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Burst::default();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        return (counted, Some(format!("burst: threw {error}")));
    }
    let failed = case(&dir, seed, &mut counted).err();
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}

impl Burst {
    pub(super) const fn add(&mut self, other: &Self) {
        self.cases += other.cases;
        self.records += other.records;
        self.merged += other.merged;
        self.replaced += other.replaced;
        self.refused += other.refused;
        self.theirs += other.theirs;
        self.early += other.early;
        self.more += other.more;
        self.rounds += other.rounds;
        self.blank += other.blank;
        self.unwritten += other.unwritten;
        if other.window > self.window {
            self.window = other.window;
        }
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} case(s), {} records ({} merged, {} run at head, {} refused, {} fed before their answer), {} rows by other writers, {} pages with more to come, {} rounds held open by the second field, {} records of the second field alone, {} refused as a run that did not write the field, a window keeping {} rows at most",
            self.cases,
            self.records,
            self.merged,
            self.replaced,
            self.refused,
            self.early,
            self.theirs,
            self.more,
            self.rounds,
            self.blank,
            self.unwritten,
            self.window
        )
    }
}
