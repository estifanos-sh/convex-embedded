//! A row whose two collaborative fields land through separate feed pages
//! (docs/spec/fields/log.yaml, Unrendered; docs/spec/fields/merge.yaml, Cut): each seed draws a
//! note's two fields of different kinds, both landed, and another writer's records, most writing
//! both fields and the rest one, committing while the device reads. Each read names what the
//! store hands the driver for the note's fields, and the stand-in deployment answers each named
//! field's tail through the bound it names or the read's snapshot, a page of at most a drawn
//! number of rows a field, so one field answers its last page while the other still says `more`,
//! and records commit between reads past the snapshot the first page read at. A field neither
//! behind nor bound is left out of an answer this often, as a read the device's own record
//! asked carries that field's tail alone. After every answer the note is one state: a record
//! writing both fields shows in both or in neither, and a writer's later record only with its
//! earlier ones (`lean/Embedded/Snapshot.lean`, `closed_one`, `rendered_cut`). Between answers
//! the device writes a field whose tail ended while the row still waits, the state its handler
//! read; once every record settles the note reads as the deployment's head with every one of the
//! other writer's marks in it (principles.NoLoss). In a drawn share of cases the second field
//! lands only once the row waits on the first's backlog, by its own record's answer at a later
//! stamp than the pinned bound, after another writer's record writing both fields past that
//! bound, so it joins the round past the bound holding that record and the bound rises to it, the
//! first field read on to it. In a drawn share of cases the store is a session member, and once
//! the row waits with one field's tail having filed rows of the round and the other's none, another
//! member's frame writing both fields, standing on rows the store holds, places: its rows file
//! in both fields and show in both or in neither until the round renders them
//! (docs/spec/sync/peers.yaml, Placed). In a drawn share of the cases no such frame places in,
//! drawn from a stream of its own, the store is a session member, another member's frame writing
//! both fields places while the row waits at no bound and shows in both, and once the row waits
//! with one field's tail having filed rows of the round and the other's none, the frame goes: its
//! record refused with no row logged, or its session closed while the member still holds it. It
//! shows in both fields or in neither after every read, and in neither once the row settles
//! (docs/spec/fields/log.yaml, Unrendered; `lean/Embedded/Snapshot.lean`, `removal_whole`).

use std::path::Path;

use sequence::Writer;
use sequence::fold::{Bases, Fold, Row};
use storage::Cursor;
use value::{Object, Value};

use super::Out;
use super::history::Random;
use super::paged::holds;
use super::shown::{Answered, Note, Sent, Shape, committed, engine, rich, texted};

/// The other writer's marks, one a record; no write of the device's holds a capital.
const MARKS: [&str; 10] = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"];
/// The mint the other writer's rows start from, apart from the device's.
const MINT: u64 = 70_000;
/// A record writes both fields this often, one otherwise.
const BOTH: f64 = 0.7;
/// A field neither behind nor bound is left out of an answer this often.
const PARTIAL: f64 = 0.3;
/// A record commits between two reads this often.
const COMMITS: f64 = 0.5;
/// The device writes a field whose tail ended between two reads, while the row waits, this often.
const WRITES: f64 = 0.5;
/// Reads past which a case that has not settled is red.
const READS: usize = 400;
/// The second field lands while the row waits this often.
const LATE: f64 = 0.3;
/// The store is a session member and another member's frame writes both fields while the row
/// waits this often.
const PEERED: f64 = 0.5;
/// The other member's mark.
const PEER: &str = "Z";
/// The mint the other member's rows start from.
const PEER_MINT: u64 = 90_000;
/// Of the cases no frame places in, the store is a session member whose other member's frame
/// shows in both fields and then goes this often.
const GOES: f64 = 0.5;
/// The mark of the member's frame that goes.
const GONE: &str = "Y";
/// The mint the rows of the frame that goes start from.
const GONE_MINT: u64 = 95_000;

/// How the member's frame goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gone {
    /// A verdict refuses its record and the deployment logs none of its rows
    /// (docs/spec/fields/log.yaml, Spent).
    Refused,
    /// The session closes while the member still holds its rows (docs/spec/sync/peers.yaml,
    /// Closed).
    Closed,
}

/// The member's frame that shows in both fields and then goes.
struct Going {
    gone: Gone,
    shown: bool,
    went: bool,
}

/// The other writer's mark of its record `at`: one of `MARKS` for the first ten, then a bracketed
/// number no other mark contains.
fn mark_of(at: usize) -> String {
    MARKS
        .get(at)
        .map_or_else(|| format!("[Q{at:05}]"), |mark| (*mark).to_owned())
}

/// What the case drew and counted.
#[derive(Default)]
pub(super) struct Rowed {
    pub cases: u64,
    pub reads: u64,
    pub waited: u64,
    pub writes: u64,
    pub records: u64,
    pub both: u64,
    pub rounds: u64,
    pub tails: u64,
    pub logged: u64,
    pub late: u64,
    pub rose: u64,
    pub placed: u64,
    pub went: u64,
    pub went_waiting: u64,
}

impl Rowed {
    pub(super) fn add(&mut self, other: &Self) {
        self.cases += other.cases;
        self.reads += other.reads;
        self.waited += other.waited;
        self.writes += other.writes;
        self.records += other.records;
        self.both += other.both;
        self.rounds += other.rounds;
        self.tails += other.tails;
        self.logged += other.logged;
        self.late += other.late;
        self.rose += other.rose;
        self.placed += other.placed;
        self.went += other.went;
        self.went_waiting += other.went_waiting;
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} rows of two fields ({} reads, {} leaving the row waiting at its bound over {} rounds, {} field tails answered, {} log rows in them, {} local writes while it waited, {} other writer's records, {} of them writing both fields; {} cases landing a field while the row waited, {} raising its bound; {} member frames writing both fields placed while the row waited; {} member frames writing both fields gone after showing, {} of them while the row waited) (log.yaml, Unrendered; merge.yaml, Cut; peers.yaml, Placed)",
            self.cases,
            self.reads,
            self.waited,
            self.rounds,
            self.tails,
            self.logged,
            self.writes,
            self.records,
            self.both,
            self.late,
            self.rose,
            self.placed,
            self.went,
            self.went_waiting
        )
    }
}

/// The deployment's log of the note's two fields and what the device read of them.
struct World {
    shapes: [Shape; 2],
    models: [Fold; 2],
    logs: [Vec<(u64, Row)>; 2],
    bases: [Bases; 2],
    behind: [bool; 2],
    pages: [usize; 2],
    wrote: Vec<[bool; 2]>,
    now: u64,
    tails: u64,
    logged: u64,
    /// The row waited after the last read, and which fields filed rows since it began waiting.
    waits: bool,
    filed: [bool; 2],
    /// The other member's frame is still to place, or placed.
    peer: Option<bool>,
    /// The member's frame that goes, where the case drew one.
    going: Option<Going>,
}

impl World {
    /// Another writer's next record, committed now, writing both fields where `both`, else the
    /// fields drawn.
    fn commit(&mut self, random: &mut Random, both: bool) -> Out<()> {
        let at = self.wrote.len();
        let mark = mark_of(at);
        let mark = mark.as_str();
        let wrote = if both || random.next() < BOTH {
            [true, true]
        } else if random.next() < 0.5 {
            [true, false]
        } else {
            [false, true]
        };
        self.now += 1;
        let other = Writer([9; sequence::WRITER]);
        let counter = u64::try_from(at).unwrap_or(u64::MAX) + 1;
        for (field, writes) in wrote.iter().enumerate() {
            if !writes {
                continue;
            }
            let shape = self.shapes[field];
            let model = &mut self.models[field];
            let head = model.value(None).map_err(|error| engine(&error))?;
            let mint = MINT * counter + 500 * u64::try_from(field).unwrap_or(0);
            let row = committed(
                model,
                (&other, counter),
                mint,
                &shape.marked(&head, mark),
                self.now,
            )?;
            self.logs[field].push((self.now, row));
        }
        self.wrote.push(wrote);
        Ok(())
    }

    /// The device's own record `sent` of field `field`, committed now.
    fn settle(&mut self, note: &Note, field: usize, sent: &Sent) -> Out<()> {
        self.now += 1;
        if let Some(row) = &sent.row {
            let logged = Row {
                stamp: self.now,
                ..row.clone()
            };
            self.models[field]
                .apply(&logged)
                .map_err(|error| engine(&error))?;
            self.logs[field].push((self.now, logged));
        }
        note.merged(sent, self.now)
    }

    /// One `rows` read at the current snapshot: each field the device names answered through its
    /// bound or the snapshot. Answers whether the row waits at a bound after it.
    fn read(&mut self, note: &mut Note, random: &mut Random, first: bool) -> Out<bool> {
        let follows = note.follows()?;
        let now = i64::try_from(self.now).unwrap_or(i64::MAX);
        if !self.waits {
            self.filed = [false; 2];
        }
        let mut answered = Vec::with_capacity(2);
        for (field, bases) in self.bases.iter_mut().enumerate() {
            let shape = self.shapes[field];
            let Some(follow) = follows
                .iter()
                .find(|follow| follow.place.2 == shape.field())
            else {
                continue;
            };
            let named =
                first || self.behind[field] || follow.bound.is_some() || random.next() >= PARTIAL;
            if !named {
                continue;
            }
            let up_to = follow.bound.map_or(now, |bound| bound.min(now));
            let after = follow.cursor.map_or(i64::MIN, |cursor| cursor.ts);
            let unread: Vec<&(u64, Row)> = self.logs[field]
                .iter()
                .filter(|(ts, _)| {
                    let ts = i64::try_from(*ts).unwrap_or(i64::MAX);
                    ts > after && ts <= up_to
                })
                .collect();
            let page = self.pages[field];
            let more = unread.len() > page;
            let taken: Vec<&(u64, Row)> = unread.into_iter().take(page).collect();
            self.tails += 1;
            self.logged += u64::try_from(taken.len()).unwrap_or(u64::MAX);
            let cursor = taken.last().map_or(follow.cursor, |(ts, _)| {
                Some(Cursor {
                    ts: i64::try_from(*ts).unwrap_or(i64::MAX),
                    seq: 0,
                })
            });
            self.behind[field] = more;
            self.filed[field] |= !taken.is_empty();
            answered.push(Answered {
                shape,
                bases,
                rows: taken.into_iter().map(|(_, row)| row).collect(),
                cursor,
                more,
                up_to,
            });
        }
        if !answered.is_empty() {
            note.tails(answered)?;
        }
        self.waits = note.follows()?.iter().any(|follow| follow.bound.is_some());
        Ok(self.waits)
    }

    /// Another member's frame writing both fields, each row standing on the rows of it the store
    /// has read, placed in the store and then logged by the deployment
    /// (docs/spec/sync/peers.yaml, Placed). Answers whether both rows filed.
    fn peer(&mut self, note: &Note) -> Out<bool> {
        let filed = self.frame(note, (PEER, PEER_MINT, 7), true)?;
        self.peer = Some(true);
        Ok(filed)
    }

    /// A member's frame writing both fields with `mark`, its rows minted from `mint` under the
    /// writer `byte`, each standing on the rows of it the store has read, placed in the store and,
    /// where `logs`, logged by the deployment. Answers whether both rows filed.
    fn frame(&mut self, note: &Note, (mark, mint, byte): (&str, u64, u8), logs: bool) -> Out<bool> {
        let follows = note.follows()?;
        let peer = Writer([byte; sequence::WRITER]);
        let mut rows = Vec::with_capacity(2);
        for (field, shape) in self.shapes.iter().enumerate() {
            let read = follows
                .iter()
                .find(|follow| follow.place.2 == shape.field())
                .and_then(|follow| follow.cursor)
                .map_or(i64::MIN, |cursor| cursor.ts);
            let mut fold = Fold::new(shape.kind(), Fold::TOP);
            for (ts, row) in &self.logs[field] {
                if i64::try_from(*ts).unwrap_or(i64::MAX) <= read {
                    fold.apply(row).map_err(|error| engine(&error))?;
                }
            }
            let shown = fold.value(None).map_err(|error| engine(&error))?;
            let mint = mint + 500 * u64::try_from(field).unwrap_or(0);
            rows.push(committed(
                &mut fold,
                (&peer, 1),
                mint,
                &shape.marked(&shown, mark),
                1,
            )?);
        }
        let (table, row_id, _) = note.place();
        let frame = storage::push::Frame {
            author: 1,
            draw: 0,
            counter: 1,
            push: 0,
            stamp: 1,
            needs: Vec::new(),
            inserts: Vec::new(),
            fields: self
                .shapes
                .iter()
                .zip(&rows)
                .map(|(shape, row)| storage::push::FieldRow {
                    table: table.clone(),
                    row_id: row_id.clone(),
                    field: shape.field().to_owned(),
                    row: Row {
                        stamp: sequence::fold::PENDING,
                        ..row.clone()
                    }
                    .encode(),
                    digest: String::new(),
                    argument: None,
                    expected: None,
                })
                .collect(),
            held: Vec::new(),
            writer: Some(peer.0.to_vec()),
            succeeds: None,
            images: Vec::new(),
            unset: Vec::new(),
        };
        let offered = note
            .store
            .session()
            .place(&[frame], &[], &[])
            .map_err(super::deployment::held)?;
        if !logs {
            return Ok(offered.fields == 2);
        }
        self.now += 1;
        for (field, row) in rows.into_iter().enumerate() {
            let logged = Row {
                stamp: self.now,
                ..row
            };
            self.models[field]
                .apply(&logged)
                .map_err(|error| engine(&error))?;
            self.logs[field].push((self.now, logged));
        }
        Ok(offered.fields == 2)
    }

    /// The member's frame goes, as the case drew: its record refused with no row logged, or its
    /// session closed.
    fn remove(&mut self, note: &Note) -> Out<()> {
        let Some(going) = self.going.as_mut() else {
            return Ok(());
        };
        match going.gone {
            Gone::Refused => {
                note.store
                    .session()
                    .retract(1, storage::Turn::new(0, 1), None)
                    .map_err(super::deployment::held)?;
                let asked = note
                    .store
                    .fields()
                    .asking(64)
                    .map_err(super::deployment::held)?;
                if asked.is_empty() {
                    return Err("row: the refused frame's rows were not asked".to_owned());
                }
                note.store
                    .fields()
                    .unlogged(&asked)
                    .map_err(super::deployment::held)?;
            }
            Gone::Closed => {
                note.store
                    .session()
                    .close()
                    .map_err(super::deployment::held)?;
            }
        }
        going.went = true;
        Ok(())
    }

    /// Whether every field read its log to the end and the row waits at no bound.
    fn settled(&self, note: &Note) -> Out<bool> {
        let follows = note.follows()?;
        for (field, shape) in self.shapes.iter().enumerate() {
            let Some(follow) = follows
                .iter()
                .find(|follow| follow.place.2 == shape.field())
            else {
                return Ok(false);
            };
            let last = self.logs[field]
                .last()
                .map_or(i64::MIN, |(ts, _)| i64::try_from(*ts).unwrap_or(i64::MAX));
            if self.behind[field]
                || follow.bound.is_some()
                || follow.cursor.map_or(i64::MIN, |cursor| cursor.ts) < last
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The note is one state: each of the other writer's records shows in every field it wrote
    /// or in none, and only with every earlier one (`closed_one`).
    fn one(&self, note: &Note, read: usize) -> Out<()> {
        let values = [
            note.value_of(self.shapes[0])?,
            note.value_of(self.shapes[1])?,
        ];
        let framed = [
            (self.peer == Some(true)).then_some(PEER),
            self.going
                .as_ref()
                .and_then(|going| going.shown.then_some(GONE)),
        ];
        for mark in framed.into_iter().flatten() {
            let shown = [
                holds(self.shapes[0], &values[0], mark),
                holds(self.shapes[1], &values[1], mark),
            ];
            if shown[0] != shown[1] {
                return Err(format!(
                    "row: after read {read} the other member's frame {mark} shows in one field \
                     of the row and not the other: `{}` reads {:?}, `{}` reads {:?}",
                    self.shapes[0].field(),
                    values[0],
                    self.shapes[1].field(),
                    values[1]
                ));
            }
        }
        let mut earlier_out: Option<String> = None;
        for (at, wrote) in self.wrote.iter().enumerate() {
            let mark = mark_of(at);
            let mark = mark.as_str();
            let shown: Vec<bool> = (0..2)
                .filter(|field| wrote[*field])
                .map(|field| holds(self.shapes[field], &values[field], mark))
                .collect();
            let all = shown.iter().all(|shown| *shown);
            if !all && shown.iter().any(|shown| *shown) {
                return Err(format!(
                    "row: after read {read} the other writer's record {mark} shows in one field \
                     of the row and not the other: `{}` reads {:?}, `{}` reads {:?}",
                    self.shapes[0].field(),
                    values[0],
                    self.shapes[1].field(),
                    values[1]
                ));
            }
            if all && let Some(out) = earlier_out {
                return Err(format!(
                    "row: after read {read} the other writer's record {mark} shows without its \
                     earlier record {out}: `{}` reads {:?}, `{}` reads {:?}",
                    self.shapes[0].field(),
                    values[0],
                    self.shapes[1].field(),
                    values[1]
                ));
            }
            if !all {
                earlier_out.get_or_insert_with(|| mark.to_owned());
            }
        }
        Ok(())
    }
}

/// `value` with one char, key or item put in, never taking out what another writer wrote.
fn appended(shape: Shape, value: &Value, typed: usize) -> Value {
    let put = char::from(b'a' + u8::try_from(typed % 26).unwrap_or_default()).to_string();
    match (shape, value) {
        (Shape::Rich, _) => rich(&format!("{}{put}", texted(value))),
        (Shape::Object, Value::Object(keys)) => {
            let mut keys = keys.clone();
            #[expect(clippy::cast_precision_loss, reason = "a count below 2^52")]
            keys.insert("a".to_owned(), Value::Float64(typed as f64));
            Value::Object(keys)
        }
        (Shape::Items, Value::Array(items)) => {
            let mut items = items.clone();
            items.push(Value::Object(Object::from([(
                "text".to_owned(),
                Value::String(put),
            )])));
            Value::Array(items)
        }
        _ => appended(shape, &shape.empty(), typed),
    }
}

/// Reads until the row settles, the note one state after each, the device writing into `sent`
/// while the row waits where it is given.
fn drain(
    world: &mut World,
    note: &mut Note,
    random: &mut Random,
    (counted, total): (&mut Rowed, usize),
    mut sent: Option<&mut Vec<(usize, Sent)>>,
) -> Out<()> {
    let mut waited = false;
    for read in 0..READS {
        let waits = world.read(note, random, read == 0)?;
        counted.reads += 1;
        counted.rounds += u64::from(waits && !waited);
        waited = waits;
        world.one(note, read)?;
        if waits
            && world.peer == Some(false)
            && world.filed.iter().filter(|filed| **filed).count() == 1
        {
            if !world.peer(note)? {
                return Err(format!(
                    "row: the other member's frame, standing on rows the store holds, did not \
                     file both fields at read {read}"
                ));
            }
            world.one(note, read)?;
            counted.placed += 1;
        }
        goes(world, note, (waits, read), counted)?;
        if waits {
            counted.waited += 1;
            let ended: Vec<usize> = (0..2).filter(|field| !world.behind[*field]).collect();
            // The device's write would stand on the frame that goes, and its row, lowered when the
            // frame goes (docs/spec/fields/log.yaml, Lowered), is not the one the deployment logs.
            let standing = world
                .going
                .as_ref()
                .is_some_and(|going| going.shown && !going.went);
            if let Some(sent) = sent.as_deref_mut()
                && !standing
                && !ended.is_empty()
                && random.next() < WRITES
            {
                let field = ended[random.below(ended.len()) % ended.len()];
                let shape = world.shapes[field];
                let written = appended(shape, &note.value_of(shape)?, sent.len());
                let put = note.put_to(shape, written.clone())?;
                if shape.compared(&put.shown) != shape.compared(&written) {
                    return Err(format!(
                        "row: a write of `{}` while the row waited showed {:?}, it wrote {written:?}",
                        shape.field(),
                        put.shown
                    ));
                }
                sent.push((field, put));
                counted.writes += 1;
            }
        }
        if world.wrote.len() < total && random.next() < COMMITS {
            world.commit(random, false)?;
        }
        if world.wrote.len() == total && world.settled(note)? {
            return Ok(());
        }
    }
    Err(format!(
        "row: the row did not settle in {READS} reads (bounds {:?})",
        note.follows()?
            .iter()
            .map(|follow| follow.bound)
            .collect::<Vec<_>>()
    ))
}

/// The member's frame that goes: placed while the row waits at no bound, where it shows in both
/// fields, and gone once the row waits with one field having filed rows of the round and the other
/// none.
fn goes(
    world: &mut World,
    note: &Note,
    (waits, read): (bool, usize),
    counted: &mut Rowed,
) -> Out<()> {
    let Some(going) = &world.going else {
        return Ok(());
    };
    if !waits && !going.shown {
        if !world.frame(note, (GONE, GONE_MINT, 6), false)? {
            return Err(format!(
                "row: the member's frame that goes did not file both fields at read {read}"
            ));
        }
        let shown = [
            holds(world.shapes[0], &note.value_of(world.shapes[0])?, GONE),
            holds(world.shapes[1], &note.value_of(world.shapes[1])?, GONE),
        ];
        if shown != [true, true] {
            return Err(format!(
                "row: the member's frame {GONE}, placed while the row waited at no bound, shows \
                 in {shown:?} of its fields at read {read}"
            ));
        }
        if let Some(going) = world.going.as_mut() {
            going.shown = true;
        }
        world.one(note, read)?;
    } else if waits
        && going.shown
        && !going.went
        && world.filed.iter().filter(|filed| **filed).count() == 1
    {
        world.remove(note)?;
        world.one(note, read)?;
        counted.went += 1;
        counted.went_waiting += 1;
    }
    Ok(())
}

/// The field `field`'s first record, its answer landing the field.
fn land(world: &mut World, note: &mut Note, random: &mut Random, field: usize) -> Out<()> {
    let shape = world.shapes[field];
    let first = note.put_to(shape, shape.edited(random, &shape.empty()))?;
    if first.row.is_none() {
        return Err(format!(
            "row: `{}`'s first write carried no row",
            shape.field()
        ));
    }
    world.settle(note, field, &first)
}

/// The second field lands by its own record's answer once the row waits on the first's backlog,
/// after another writer's record of both fields past the pinned bound.
fn late(world: &mut World, note: &mut Note, random: &mut Random, counted: &mut Rowed) -> Out<()> {
    let a = world.shapes[0];
    for typed in 0..2 + random.below(2) {
        let put = note.put_to(a, appended(a, &note.value_of(a)?, typed))?;
        world.settle(note, 0, &put)?;
    }
    world.pages[0] = 1;
    world.read(note, random, true)?;
    let pinned = bound_of(note, a)?;
    if pinned.is_none() {
        return Err("row: the first field's backlog left the row waiting at no bound".to_owned());
    }
    world.commit(random, true)?;
    land(world, note, random, 1)?;
    world.read(note, random, true)?;
    world.one(note, 0)?;
    counted.late += 1;
    counted.rose += u64::from(bound_of(note, a)? > pinned);
    Ok(())
}

/// The bound the device's next read names for `shape`'s field.
fn bound_of(note: &Note, shape: Shape) -> Out<Option<i64>> {
    Ok(note
        .follows()?
        .iter()
        .find(|follow| follow.place.2 == shape.field())
        .and_then(|follow| follow.bound))
}

#[expect(
    clippy::too_many_lines,
    reason = "one case's draws, landings, drains and checks, in the order they run"
)]
fn case(dir: &Path, seed: u32, counted: &mut Rowed) -> Out<()> {
    let mut random = Random::new(seed ^ 0x726f_7773);
    let a = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let b = Shape::ALL[(a as usize + 1 + random.below(2)) % Shape::ALL.len()];
    let mut note = Note::new(dir, seed, a)?;
    let small = 1 + random.below(2);
    let large = 3 + random.below(3);
    let pages = if random.next() < 0.5 {
        [small, large]
    } else {
        [large, small]
    };
    let mut world = World {
        shapes: [a, b],
        models: [
            Fold::new(a.kind(), Fold::TOP),
            Fold::new(b.kind(), Fold::TOP),
        ],
        logs: [Vec::new(), Vec::new()],
        bases: [Bases::default(), Bases::default()],
        behind: [false, false],
        pages,
        wrote: Vec::new(),
        now: 0,
        tails: 0,
        logged: 0,
        waits: false,
        filed: [false; 2],
        peer: None,
        going: None,
    };
    if Random::new(seed ^ 0x7065_6572).next() < PEERED {
        note.store
            .session()
            .open(0)
            .map_err(super::deployment::held)?;
        world.peer = Some(false);
    } else {
        let mut goes = Random::new(seed ^ 0x676f_6e65);
        if goes.next() < GOES {
            note.store
                .session()
                .open(0)
                .map_err(super::deployment::held)?;
            world.going = Some(Going {
                gone: if goes.next() < 0.5 {
                    Gone::Refused
                } else {
                    Gone::Closed
                },
                shown: false,
                went: false,
            });
        }
    }
    let late_draw = random.next() < LATE;
    land(&mut world, &mut note, &mut random, 0)?;
    if late_draw {
        late(&mut world, &mut note, &mut random, counted)?;
    } else {
        land(&mut world, &mut note, &mut random, 1)?;
    }
    let total = 4 + random.below(MARKS.len() - 3);
    for _ in 0..2 + random.below(2) {
        world.commit(&mut random, false)?;
    }
    let mut sent = Vec::new();
    drain(
        &mut world,
        &mut note,
        &mut random,
        (counted, total),
        Some(&mut sent),
    )?;
    if world
        .going
        .as_ref()
        .is_some_and(|going| going.shown && !going.went)
    {
        world.remove(&note)?;
        world.one(&note, READS)?;
        counted.went += 1;
    }
    for (field, put) in &sent {
        world.settle(&note, *field, put)?;
    }
    drain(&mut world, &mut note, &mut random, (counted, total), None)?;
    for (field, shape) in [a, b].into_iter().enumerate() {
        let want = world.models[field]
            .value(None)
            .map_err(|error| engine(&error))?;
        let read = note.value_of(shape)?;
        if shape.compared(&read) != shape.compared(&want) {
            return Err(format!(
                "row: `{}` reads {read:?}, the deployment's head {want:?}",
                shape.field()
            ));
        }
        if world.going.as_ref().is_some_and(|going| going.shown) && holds(shape, &read, GONE) {
            return Err(format!(
                "row: the gone member's {GONE} stays in `{}`: reads {read:?}",
                shape.field()
            ));
        }
        if world.peer == Some(true) && !holds(shape, &read, PEER) {
            return Err(format!(
                "row: the other member's {PEER} is lost from `{}`: reads {read:?}",
                shape.field()
            ));
        }
        for (at, wrote) in world.wrote.iter().enumerate() {
            if wrote[field] && !holds(shape, &read, &mark_of(at)) {
                return Err(format!(
                    "row: the other writer's {} is lost from `{}`: reads {read:?} ({} local writes)",
                    mark_of(at),
                    shape.field(),
                    sent.len()
                ));
            }
        }
    }
    counted.records += u64::try_from(world.wrote.len()).unwrap_or(0);
    counted.both += u64::try_from(
        world
            .wrote
            .iter()
            .filter(|wrote| wrote[0] && wrote[1])
            .count(),
    )
    .unwrap_or(0);
    counted.tails += world.tails;
    counted.logged += world.logged;
    counted.cases += 1;
    Ok(())
}

/// Seed `seed`'s row of two fields: what it counted, and its failure.
pub(super) fn row(seed: u32) -> (Rowed, Option<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-row-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Rowed::default();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        return (counted, Some(format!("row: threw {error}")));
    }
    let failed = case(&dir, seed, &mut counted).err();
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}

/// What a sustained burst counted: the rounds the row waited at a pinned
/// bound, the reads each took, the backlog `b` behind its bound when it pinned, and the records
/// committed past the bound by the read that rendered it.
#[derive(Default)]
pub(super) struct Burst {
    pub reads: u64,
    pub records: u64,
    pub rounds: u64,
    pub round_reads: u64,
    pub most_reads: u64,
    pub backlog: u64,
    pub most_backlog: u64,
    pub most_needed: u64,
    pub over_needed: u64,
    pub past: u64,
    pub most_past: u64,
    pub renders: u64,
    pub unended: u64,
}

impl Burst {
    pub(super) fn line(&self, rate: f64, pages: [usize; 2]) -> String {
        #[expect(clippy::cast_precision_loss, reason = "counts below 2^52")]
        let mean = |sum: u64, n: u64| if n == 0 { 0.0 } else { sum as f64 / n as f64 };
        format!(
            "burst {rate} records a read, pages {pages:?}: {} reads, {} records, {} renders checked one state; {} rounds, reads a round mean {:.2} most {}; backlog b at the pin mean {:.2} most {}; most reads a round needed by ceil(b/page) {}, rounds past it {}; records past the bound at render mean {:.2} most {}; {} rounds unended at the cap",
            self.reads,
            self.records,
            self.renders,
            self.rounds,
            mean(self.round_reads, self.rounds),
            self.most_reads,
            mean(self.backlog, self.rounds),
            self.most_backlog,
            self.most_needed,
            self.over_needed,
            mean(self.past, self.rounds),
            self.most_past,
            self.unended,
        )
    }
}

/// The log rows of each field past its cursor through `bound`, the reads they need at `pages`.
fn behind_bound(world: &World, note: &Note) -> Out<(u64, u64)> {
    let follows = note.follows()?;
    let (mut rows, mut needed) = (0u64, 0u64);
    for (field, shape) in world.shapes.iter().enumerate() {
        let Some(follow) = follows
            .iter()
            .find(|follow| follow.place.2 == shape.field())
        else {
            continue;
        };
        let Some(bound) = follow.bound else {
            continue;
        };
        let after = follow.cursor.map_or(i64::MIN, |cursor| cursor.ts);
        let count = world.logs[field]
            .iter()
            .filter(|(ts, _)| {
                let ts = i64::try_from(*ts).unwrap_or(i64::MAX);
                ts > after && ts <= bound
            })
            .count();
        let page = world.pages[field].max(1);
        rows += u64::try_from(count).unwrap_or(0);
        needed = needed.max(u64::try_from(count.div_ceil(page)).unwrap_or(0));
    }
    Ok((rows, needed))
}

/// Another writer commits `rate` records a read, on average, for `reads` reads, while the device
/// reads the row at pages of `pages` rows a field: each round from the read that pins a bound to
/// the read that renders the row is counted, and the row is checked one state at each render
/// (`lean/Embedded/Snapshot.lean`, `pinned_ends`: a round ends within its backlog's pages, at any
/// rate). An object field takes a key a record, so a seed drawing one stops at Convex's 1,024
/// fields.
pub(super) fn burst(
    seed: u32,
    rate: f64,
    pages: [usize; 2],
    reads: usize,
) -> (Burst, Option<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-burst-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Burst::default();
    if let Err(error) = std::fs::create_dir_all(&dir) {
        return (counted, Some(format!("burst: threw {error}")));
    }
    let failed = bursted(&dir, seed, rate, pages, reads, &mut counted).err();
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}

fn bursted(
    dir: &Path,
    seed: u32,
    rate: f64,
    pages: [usize; 2],
    reads: usize,
    counted: &mut Burst,
) -> Out<()> {
    let mut random = Random::new(seed ^ 0x6275_7273);
    let a = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let b = Shape::ALL[(a as usize + 1 + random.below(2)) % Shape::ALL.len()];
    let mut note = Note::new(dir, seed, a)?;
    let mut world = World {
        shapes: [a, b],
        models: [
            Fold::new(a.kind(), Fold::TOP),
            Fold::new(b.kind(), Fold::TOP),
        ],
        logs: [Vec::new(), Vec::new()],
        bases: [Bases::default(), Bases::default()],
        behind: [false, false],
        pages,
        wrote: Vec::new(),
        now: 0,
        tails: 0,
        logged: 0,
        waits: false,
        filed: [false; 2],
        peer: None,
        going: None,
    };
    land(&mut world, &mut note, &mut random, 0)?;
    land(&mut world, &mut note, &mut random, 1)?;
    let mut owed = 0.0;
    let mut round: Option<(u64, i64, u64)> = None;
    for read in 0..reads {
        owed += rate;
        while owed >= 1.0 {
            world.commit(&mut random, false)?;
            owed -= 1.0;
        }
        let waits = world.read(&mut note, &mut random, read == 0)?;
        counted.reads += 1;
        if round.is_none() && waits {
            let (rows, needed) = behind_bound(&world, &note)?;
            counted.rounds += 1;
            counted.backlog += rows;
            counted.most_backlog = counted.most_backlog.max(rows);
            counted.most_needed = counted.most_needed.max(needed);
            let bound = note
                .follows()?
                .iter()
                .filter_map(|follow| follow.bound)
                .max()
                .unwrap_or(i64::MIN);
            round = Some((needed, bound, 0));
        }
        if let Some((needed, bound, took)) = round.as_mut() {
            *took += 1;
            if !waits {
                counted.round_reads += *took;
                counted.most_reads = counted.most_reads.max(*took);
                counted.over_needed += u64::from(*took > *needed + 1);
                let mut past: Vec<u64> = world
                    .logs
                    .iter()
                    .flatten()
                    .map(|(ts, _)| *ts)
                    .filter(|ts| i64::try_from(*ts).unwrap_or(i64::MAX) > *bound)
                    .collect();
                past.sort_unstable();
                past.dedup();
                let past = u64::try_from(past.len()).unwrap_or(0);
                counted.past += past;
                counted.most_past = counted.most_past.max(past);
                round = None;
            }
        }
        if !waits {
            world.one(&note, read)?;
            counted.renders += 1;
        }
    }
    counted.unended += u64::from(round.is_some());
    counted.records = u64::try_from(world.wrote.len()).unwrap_or(0);
    Ok(())
}
