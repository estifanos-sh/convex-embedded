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
//! (docs/spec/fields/log.yaml, Unrendered; `lean/Embedded/Snapshot.lean`, `removal_whole`). Of the
//! cases left, a stream of their own draws one of three more removals at that point: a second
//! member's frame standing on the first in one field and not the other, both going as the session
//! closes (`cascade_whole`); the first member's two frames, the later standing on the earlier,
//! refused in turn, after which a write of each field the row read to its end names neither
//! (log.yaml, Spent, Stated; `fall_unrefused`); or the device's own record writing both fields,
//! queued before the row waits and refused by its push answer (merge.yaml, Answered). Of the
//! cases drawing none of these, a stream of its own draws that last removal with the store losing
//! power once the record is queued, so it is a retired writer's record refused while the fresh
//! writer writes, after which a write of each field the row read to its end names no row of it
//! (log.yaml, Spent, Stated; reclaim.yaml, Fresh). The stand-in deployment refuses a write naming
//! a row its log does not hold as the deployment's `Stated` does.

use std::path::Path;

use sequence::Writer;
use sequence::fold::{Bases, Fold, Row};
use storage::Cursor;
use value::{Object, Value};

use super::Out;
use super::history::Random;
use super::paged::holds;
use super::shown::{
    Answered, HELD, Note, Sent, Shape, TITLE, committed, engine, rich, texted, unstated,
};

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
/// Of the cases left, one of the further removals is drawn this often.
const MORE: f64 = 0.75;
/// The mark of the second member's frame that stands on the first in one field.
const STANDS: &str = "X";
const STANDS_MINT: u64 = 96_000;
/// The mark of the first member's later frame, standing on its earlier one.
const LATER: &str = "V";
const LATER_MINT: u64 = 97_000;
/// The mark of the device's own record writing both fields.
const OWN: &str = "U";
/// The writer of the member's frames that go.
const GONE_BYTE: u8 = 6;
/// Of the cases drawing no removal, the device's own record refused is its retired writer's this
/// often.
const RETIRED: f64 = 0.75;

/// How the member's frame goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gone {
    /// A verdict refuses its record and the deployment logs none of its rows
    /// (docs/spec/fields/log.yaml, Spent).
    Refused,
    /// The session closes while the member still holds its rows (docs/spec/sync/peers.yaml,
    /// Closed).
    Closed,
    /// A second member's frame stands on the first in one field and not the other, and the
    /// session closes while the member holds both.
    Dependent,
    /// The member's later frame stands on its earlier one in both fields, and a verdict refuses
    /// each in turn, the earlier first, no row of either logged.
    Chained,
    /// The device's own record writing both fields, refused by its push answer.
    Own,
    /// The device's own record writing both fields, its writer retired by a power cut once it is
    /// queued, refused by its push answer.
    Retired,
}

/// The member's frame that shows in both fields and then goes.
struct Departure {
    gone: Gone,
    shown: bool,
    went: bool,
    /// The device's own record, where it is the one that goes.
    own: Vec<Sent>,
}

impl Departure {
    const fn marks(&self) -> &'static [&'static str] {
        match self.gone {
            Gone::Refused | Gone::Closed => &[GONE],
            Gone::Dependent => &[GONE, STANDS],
            Gone::Chained => &[GONE, LATER],
            Gone::Own | Gone::Retired => &[OWN],
        }
    }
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
    pub dependent: u64,
    pub chained: u64,
    pub own: u64,
    pub retired: u64,
    /// Writes after a chained refusal, each checked to name neither refused row, and after a
    /// retired writer's refusal, checked to name no row of it.
    pub after_chained: u64,
    pub after_retired: u64,
    /// What the removals cost: fold renders, log rows a fold rebuild replayed, and reads of the
    /// replica's writers.
    pub removal_renders: u64,
    pub removal_replayed: u64,
    pub removal_writers: u64,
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
        self.rose += other.rose;
        self.placed += other.placed;
        self.went += other.went;
        self.went_waiting += other.went_waiting;
        self.dependent += other.dependent;
        self.chained += other.chained;
        self.own += other.own;
        self.after_chained += other.after_chained;
        self.retired += other.retired;
        self.after_retired += other.after_retired;
        self.removal_renders += other.removal_renders;
        self.removal_replayed += other.removal_replayed;
        self.removal_writers += other.removal_writers;
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} rows of two fields ({} reads, {} leaving the row waiting at its bound over {} rounds, {} field tails answered, {} log rows in them, {} local writes while it waited, {} other writer's records, {} of them writing both fields; {} cases landing a field while the row waited, {} raising its bound; {} member frames writing both fields placed while the row waited; {} member frames writing both fields gone after showing, {} of them while the row waited: {} with a dependent frame, {} chained refusals ({} writes after them), {} own records refused, {} of them a retired writer's ({} writes after them); the removals {} renders, {} log rows replayed, {} reads of the replica's writers) (log.yaml, Unrendered; merge.yaml, Cut; peers.yaml, Placed)",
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
            self.went_waiting,
            self.dependent,
            self.chained,
            self.after_chained,
            self.own,
            self.retired,
            self.after_retired,
            self.removal_renders,
            self.removal_replayed,
            self.removal_writers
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
    /// When each of the other writer's records committed.
    stamps: Vec<u64>,
    now: u64,
    tails: u64,
    logged: u64,
    /// The row waited after the last read, and which fields filed rows since it began waiting.
    waits: bool,
    filed: [bool; 2],
    /// The other member's frame is still to place, or placed.
    peer: Option<bool>,
    /// The member's frame that goes, where the case drew one.
    going: Option<Departure>,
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
        self.stamps.push(self.now);
        Ok(())
    }

    /// The device's own record `sent` of field `field`, committed now.
    fn settle(&mut self, note: &Note, field: usize, sent: &Sent) -> Out<()> {
        self.now += 1;
        if let Some(row) = &sent.row {
            self.stated(field, row)?;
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
    fn frame(&mut self, note: &Note, spec: (&str, u64, u8), logs: bool) -> Out<bool> {
        let (filed, rows) = self.placed(note, spec, (1, 1), [&[], &[]])?;
        if !logs {
            return Ok(filed);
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
        Ok(filed)
    }

    /// `author`'s frame `turn`, writing both fields with `mark`, its rows minted from `mint` under
    /// the writer `byte` at its counter `turn`, each standing on the rows of it the store has read
    /// and on `on`'s rows of its field, placed in the store. Answers whether both rows filed, and
    /// the rows.
    fn placed(
        &self,
        note: &Note,
        (mark, mint, byte): (&str, u64, u8),
        (author, turn): (u32, u64),
        on: [&[Row]; 2],
    ) -> Out<(bool, Vec<Row>)> {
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
            for row in on[field] {
                fold.apply(row).map_err(|error| engine(&error))?;
            }
            let shown = fold.value(None).map_err(|error| engine(&error))?;
            let mint = mint + 500 * u64::try_from(field).unwrap_or(0);
            rows.push(committed(
                &mut fold,
                (&peer, turn),
                mint,
                &shape.marked(&shown, mark),
                1,
            )?);
        }
        let (table, row_id, _) = note.place();
        let frame = storage::push::Frame {
            author,
            draw: 0,
            counter: turn,
            push: turn - 1,
            stamp: turn,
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
        Ok((offered.fields == 2, rows))
    }

    /// The member's frames that go, placed while the row waits at no bound: the first, and the
    /// second member's or its own later frame where the case drew one. Answers whether every row
    /// filed.
    fn goers(&self, note: &Note, gone: Gone) -> Out<bool> {
        let (first, rows) = self.placed(note, (GONE, GONE_MINT, GONE_BYTE), (1, 1), [&[], &[]])?;
        let later = match gone {
            Gone::Dependent => {
                self.placed(
                    note,
                    (STANDS, STANDS_MINT, GONE_BYTE - 1),
                    (2, 1),
                    [std::slice::from_ref(&rows[0]), &[]],
                )?
                .0
            }
            Gone::Chained => {
                self.placed(
                    note,
                    (LATER, LATER_MINT, GONE_BYTE),
                    (1, 2),
                    [
                        std::slice::from_ref(&rows[0]),
                        std::slice::from_ref(&rows[1]),
                    ],
                )?
                .0
            }
            Gone::Refused | Gone::Closed | Gone::Own | Gone::Retired => true,
        };
        Ok(first && later)
    }

    /// `author`'s frame `turn` is refused with no row logged (docs/spec/fields/log.yaml, Spent).
    fn refuse(note: &Note, (author, turn): (u32, u64)) -> Out<()> {
        note.store
            .session()
            .retract(author, storage::Turn::new(0, turn), None)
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
        Ok(())
    }

    /// The member's frame goes, as the case drew: its record refused with no row logged, or its
    /// session closed.
    fn remove(&mut self, note: &Note) -> Out<()> {
        let Some(going) = self.going.as_mut() else {
            return Ok(());
        };
        match going.gone {
            Gone::Refused => Self::refuse(note, (1, 1))?,
            Gone::Chained => {
                Self::refuse(note, (1, 1))?;
                Self::refuse(note, (1, 2))?;
            }
            Gone::Closed | Gone::Dependent => {
                note.store
                    .session()
                    .close()
                    .map_err(super::deployment::held)?;
            }
            Gone::Own | Gone::Retired => {
                let own = going
                    .own
                    .first()
                    .ok_or_else(|| "row: the own record that goes queued no row".to_owned())?;
                note.rejected(own)?;
            }
        }
        going.went = true;
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Stated: the deployment refuses a write of `field` whose `row`
    /// names a row its log does not hold.
    fn stated(&self, field: usize, row: &Row) -> Out<()> {
        match unstated(&self.logs[field].iter().map(|(_, held)| held), row) {
            Some((writer, counter)) => Err(format!(
                "row: the deployment refuses a write of `{}`: its row names writer {}'s row \
                 {counter}, which its log never holds (log.yaml, Stated)",
                self.shapes[field].field(),
                writer.0[0]
            )),
            None => Ok(()),
        }
    }

    /// The device writes each field whose tail ended after a chained refusal, or a retired
    /// writer's: its row names no row of the refused records, for the log holds none
    /// (docs/spec/fields/log.yaml, Stated). Answers the writes.
    fn after_refused(&self, note: &mut Note, sent: &mut Vec<(usize, Sent)>) -> Out<u64> {
        let mut writes = 0;
        for field in 0..2 {
            if self.behind[field] {
                continue;
            }
            let shape = self.shapes[field];
            let written = appended(shape, &note.value_of(shape)?, sent.len());
            let put = note.put_to(shape, written)?;
            if let Some(row) = &put.row {
                self.stated(field, row)?;
            }
            sent.push((field, put));
            writes += 1;
        }
        Ok(writes)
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

    /// The note shows the deployment at the one transition `at` its held title was taken at:
    /// each of the other writer's records committed by then shows in every logged field it wrote,
    /// and none committed later shows (docs/spec/fields/merge.yaml, Holds).
    fn joined(&self, note: &Note, read: usize, at: u64) -> Out<()> {
        let values = [
            note.value_of(self.shapes[0])?,
            note.value_of(self.shapes[1])?,
        ];
        for (record, (wrote, stamp)) in self.wrote.iter().zip(&self.stamps).enumerate() {
            let mark = mark_of(record);
            for field in (0..2).filter(|field| wrote[*field]) {
                let shown = holds(self.shapes[field], &values[field], &mark);
                if shown != (*stamp <= at) {
                    return Err(format!(
                        "row held: after read {read} the title shows transition {at} and `{}` \
                         {} the other writer's record {mark} of transition {stamp}: reads {:?}",
                        self.shapes[field].field(),
                        if shown { "shows" } else { "lacks" },
                        values[field]
                    ));
                }
            }
        }
        Ok(())
    }

    /// The note is one state: each of the other writer's records shows in every field it wrote
    /// or in none, and only with every earlier one (`closed_one`).
    fn one(&self, note: &Note, read: usize) -> Out<()> {
        let values = [
            note.value_of(self.shapes[0])?,
            note.value_of(self.shapes[1])?,
        ];
        let going = self
            .going
            .as_ref()
            .filter(|going| going.shown)
            .map_or(&[][..], Departure::marks);
        let peer = (self.peer == Some(true)).then_some(PEER);
        for mark in peer.into_iter().chain(going.iter().copied()) {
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
        goes(world, note, (waits, read), counted, sent.as_deref_mut())?;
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
    note: &mut Note,
    (waits, read): (bool, usize),
    counted: &mut Rowed,
    sent: Option<&mut Vec<(usize, Sent)>>,
) -> Out<()> {
    let Some(going) = &world.going else {
        return Ok(());
    };
    if !waits && !going.shown {
        if !world.goers(note, going.gone)? {
            return Err(format!(
                "row: the member's frame that goes did not file both fields at read {read}"
            ));
        }
        for mark in going.marks() {
            let shown = [
                holds(world.shapes[0], &note.value_of(world.shapes[0])?, mark),
                holds(world.shapes[1], &note.value_of(world.shapes[1])?, mark),
            ];
            if shown != [true, true] {
                return Err(format!(
                    "row: the member's frame {mark}, placed while the row waited at no bound, \
                     shows in {shown:?} of its fields at read {read}"
                ));
            }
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
        let gone = going.gone;
        removed(world, note, counted)?;
        world.one(note, read)?;
        counted.went_waiting += 1;
        if matches!(gone, Gone::Chained | Gone::Retired)
            && let Some(sent) = sent
        {
            let writes = world.after_refused(note, sent)?;
            counted.writes += writes;
            if gone == Gone::Chained {
                counted.after_chained += writes;
            } else {
                counted.after_retired += writes;
            }
            world.one(note, read)?;
        }
    }
    Ok(())
}

/// The removal the case drew, counted with what it cost.
fn removed(world: &mut World, note: &Note, counted: &mut Rowed) -> Out<()> {
    let fields = note.store.fields();
    let before = (fields.rendered(), fields.replayed(), fields.writers());
    world.remove(note)?;
    counted.removal_renders += fields.rendered() - before.0;
    counted.removal_replayed += fields.replayed() - before.1;
    counted.removal_writers += fields.writers() - before.2;
    counted.went += 1;
    match world.going.as_ref().map(|going| going.gone) {
        Some(Gone::Dependent) => counted.dependent += 1,
        Some(Gone::Chained) => counted.chained += 1,
        Some(Gone::Own) => counted.own += 1,
        Some(Gone::Retired) => {
            counted.own += 1;
            counted.retired += 1;
        }
        _ => {}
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
        models: [a, b].map(|shape| Fold::new(shape.kind(), Fold::TOP)),
        logs: [Vec::new(), Vec::new()],
        bases: [Bases::default(), Bases::default()],
        behind: [false, false],
        pages,
        wrote: Vec::new(),
        stamps: Vec::new(),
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
        let mut more = Random::new(seed ^ 0x6d6f_7265);
        let gone = if goes.next() < GOES {
            Some(if goes.next() < 0.5 {
                Gone::Refused
            } else {
                Gone::Closed
            })
        } else if more.next() < MORE {
            Some(match more.below(3) {
                0 => Gone::Dependent,
                1 => Gone::Chained,
                _ => Gone::Own,
            })
        } else {
            (Random::new(seed ^ 0x7274_7264).next() < RETIRED).then_some(Gone::Retired)
        };
        if let Some(gone) = gone {
            if !matches!(gone, Gone::Own | Gone::Retired) {
                note.store
                    .session()
                    .open(0)
                    .map_err(super::deployment::held)?;
            }
            world.going = Some(Departure {
                gone,
                shown: false,
                went: false,
                own: Vec::new(),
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
    if let Some(going) = world.going.as_mut()
        && matches!(going.gone, Gone::Own | Gone::Retired)
    {
        let writes = [a, b].map(|shape| {
            note.value_of(shape)
                .map(|value| (shape, shape.marked(&value, OWN)))
        });
        let [first, second] = writes;
        going.own = note.put_both([first?, second?])?;
        going.shown = true;
        if going.gone == Gone::Retired {
            note = note.cut()?;
        }
        world.one(&note, 0)?;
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
        removed(&mut world, &note, counted)?;
        world.one(&note, READS)?;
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
        if let Some(going) = world.going.as_ref().filter(|going| going.shown) {
            for mark in going.marks() {
                if holds(shape, &read, mark) {
                    return Err(format!(
                        "row: the gone {mark} stays in `{}`: reads {read:?}",
                        shape.field()
                    ));
                }
            }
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
        models: [a, b].map(|shape| Fold::new(shape.kind(), Fold::TOP)),
        logs: [Vec::new(), Vec::new()],
        bases: [Bases::default(), Bases::default()],
        behind: [false, false],
        pages,
        wrote: Vec::new(),
        stamps: Vec::new(),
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

/// What the held case drew and counted.
#[derive(Default)]
pub(super) struct Held {
    pub cases: u64,
    pub reads: u64,
    pub rounds: u64,
    pub records: u64,
    pub taken: u64,
    pub withheld: u64,
    pub pinned: u64,
    pub closed: u64,
    /// The based cases, by the held field's kind in `HELD`, and those writing over a record of
    /// the device's own still pending.
    pub based: [u64; 4],
    pub based_pending: u64,
    /// The based cases whose store reopened between the filing and the write, by kind, and those
    /// over an own record pending.
    pub reopened: [u64; 4],
    pub reopened_pending: u64,
    /// The stale cases: a count written after a reopen by a client handed a landing token before
    /// it, and the other writer's landings kept past the device's own pending record.
    pub stale: u64,
    pub stale_landings: u64,
    /// The older cases, by the held field's kind in `HELD`: a set, map or list written after a
    /// reopen by a client handed a token before another writer's landings, and those landings.
    pub older: [u64; 3],
    pub older_landings: u64,
}

impl Held {
    pub(super) fn add(&mut self, other: &Self) {
        self.cases += other.cases;
        self.reads += other.reads;
        self.rounds += other.rounds;
        self.records += other.records;
        self.taken += other.taken;
        self.withheld += other.withheld;
        self.pinned += other.pinned;
        self.closed += other.closed;
        for (based, other) in self.based.iter_mut().zip(other.based) {
            *based += other;
        }
        self.based_pending += other.based_pending;
        for (reopened, other) in self.reopened.iter_mut().zip(other.reopened) {
            *reopened += other;
        }
        self.reopened_pending += other.reopened_pending;
        self.stale += other.stale;
        self.stale_landings += other.stale_landings;
        for (older, other) in self.older.iter_mut().zip(other.older) {
            *older += other;
        }
        self.older_landings += other.older_landings;
    }

    pub(super) fn line(&self) -> String {
        format!(
            "{} rows of two logged fields and a held one ({} reads, {} rounds, {} other writer's records; {} held answers taken, {} reads leaving one untaken while the row waited below it, {} taken answers filed unrendered until the row reached them, {} closed notes showing a later answer at once); {} written from a document whose view waited filed unrendered (set {}, map {}, list {}, count {}; {} over an own record pending), every member the unrendered transition added kept (merge.yaml, Holds; log.yaml, Unrendered; base.yaml, Device); {} written after the store reopened while the view waited filed (set {}, map {}, list {}, count {}; {} over an own record pending), the member kept (base.yaml, Restart); {} counts written after a reopen from a token handed before it, over an own record pending and {} landings of another writer's kept past it, adding one increment and none of theirs again (base.yaml, Restart); {} written after a reopen from a token handed before {} landings of another writer's (set {}, map {}, list {}), each refused EMBEDDED_PENDING and every landed member kept (base.yaml, Restart)",
            self.cases,
            self.reads,
            self.rounds,
            self.records,
            self.taken,
            self.withheld,
            self.pinned,
            self.closed,
            self.based.iter().sum::<u64>(),
            self.based[0],
            self.based[1],
            self.based[2],
            self.based[3],
            self.based_pending,
            self.reopened.iter().sum::<u64>(),
            self.reopened[0],
            self.reopened[1],
            self.reopened[2],
            self.reopened[3],
            self.reopened_pending,
            self.stale,
            self.stale_landings,
            self.older.iter().sum::<u64>(),
            self.older_landings,
            self.older[0],
            self.older[1],
            self.older[2]
        )
    }
}

/// The transition the note's held title shows, `t<n>`.
fn title_of(note: &Note) -> Out<Option<u64>> {
    let (table, row, _) = note.place();
    let Some(Value::Object(doc)) = note
        .store
        .doc()
        .image(&table, &row)
        .map_err(|error| error.to_string())?
    else {
        return Err("row held: the note is gone".to_owned());
    };
    Ok(match doc.get(TITLE) {
        Some(Value::String(title)) => title.strip_prefix('t').and_then(|at| at.parse().ok()),
        _ => None,
    })
}

/// The held title as the store first holds it, the value the row shows.
fn seeded(note: &Note) -> Out<()> {
    let (table, row, _) = note.place();
    let name = storage::reference(&table, &row, TITLE);
    note.store
        .fields()
        .held(std::slice::from_ref(&name), |holds| {
            let seed = Value::String("t0".to_owned());
            holds.fields.insert(
                name.clone(),
                storage::held::Field::seed(&sequence::Kind::Text, Some(&seed), &name)?,
            );
            holds.places.insert(
                name.clone(),
                storage::HeldPlace {
                    table: table.clone(),
                    row: row.clone(),
                    name: TITLE.to_owned(),
                },
            );
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// The held title's chunk answer at the transition `at`, standing for the deployment's title
/// then, taken as the driver takes it: left untaken while the note waits at a bound below `at`
/// (docs/spec/fields/merge.yaml, Holds). Answers whether it was taken.
fn take(note: &Note, at: u64) -> Out<bool> {
    let (table, row, _) = note.place();
    let name = storage::reference(&table, &row, TITLE);
    let ts = i64::try_from(at).unwrap_or(i64::MAX);
    let names = [name.clone()];
    let fields = note.store.fields();
    if fields
        .waiting(&names, ts)
        .map_err(|error| error.to_string())?
        .contains(&name)
    {
        return Ok(false);
    }
    fields
        .transition(&names, ts, |holds| {
            let seed = Value::String(format!("t{at}"));
            holds.fields.insert(
                name.clone(),
                storage::held::Field::seed(&sequence::Kind::Text, Some(&seed), &name)?,
            );
            holds.places.insert(
                name.clone(),
                storage::HeldPlace {
                    table: table.clone(),
                    row: row.clone(),
                    name: TITLE.to_owned(),
                },
            );
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok(true)
}

/// docs/spec/fields/merge.yaml, Holds: a note of two logged fields and a held title, the title's
/// chunk read answering at every transition another writer's record commits, the logged fields
/// read as `row` reads them. After every read the note shows one transition: the title's, every
/// record committed by it in each logged field it wrote and none later, so neither the title nor
/// the logged fields stand ahead of the other; every answer the note left untaken is taken once
/// the note settles (principles.Events); and once the note's page closes, a later answer shows at
/// once ([`closed`]).
fn held_case(dir: &Path, seed: u32, counted: &mut Held) -> Out<()> {
    let mut random = Random::new(seed ^ 0x6865_6c64);
    let a = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let b = Shape::ALL[(a as usize + 1 + random.below(2)) % Shape::ALL.len()];
    let mut note = Note::new(dir, seed, a)?;
    note.titled("t0")?;
    let pages = [1 + random.below(2), 1 + random.below(4)];
    let mut world = World {
        shapes: [a, b],
        models: [a, b].map(|shape| Fold::new(shape.kind(), Fold::TOP)),
        logs: [Vec::new(), Vec::new()],
        bases: [Bases::default(), Bases::default()],
        behind: [false, false],
        pages,
        wrote: Vec::new(),
        stamps: Vec::new(),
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
    world.read(&mut note, &mut random, true)?;
    seeded(&note)?;
    let total = 4 + random.below(MARKS.len() - 3);
    let mut shown: Option<u64> = None;
    let mut answer = None;
    let mut waited = false;
    for read in 0..READS {
        if world.wrote.len() < total && random.next() < COMMITS {
            for _ in 0..(1 + random.below(3)).min(total - world.wrote.len()) {
                world.commit(&mut random, false)?;
            }
        }
        let waits = world.read(&mut note, &mut random, false)?;
        counted.reads += 1;
        counted.rounds += u64::from(waits && !waited);
        waited = waits;
        if shown != Some(world.now) {
            answer = Some(world.now);
        }
        if let Some(at) = answer {
            if take(&note, at)? {
                counted.taken += 1;
                shown = Some(at);
                answer = None;
                counted.pinned += u64::from(title_of(&note)? != Some(at));
            } else {
                counted.withheld += 1;
            }
        }
        if let Some(at) = title_of(&note)?.filter(|_| shown.is_some()) {
            world.joined(&note, read, at)?;
        }
        if world.wrote.len() == total
            && world.settled(&note)?
            && answer.is_none()
            && title_of(&note)? == Some(world.now)
        {
            counted.records += u64::try_from(world.wrote.len()).unwrap_or(0);
            counted.cases += 1;
            return closed(&mut world, &mut note, &mut random, counted);
        }
    }
    Err(format!(
        "row held: the note did not settle in {READS} reads: title {:?}, an answer at {answer:?} untaken, now {} (bounds {:?})",
        title_of(&note)?,
        world.now,
        note.follows()?
            .iter()
            .map(|follow| follow.bound)
            .collect::<Vec<_>>()
    ))
}

/// The settled note's page closed, so no read follows its logged fields, and the held title then
/// answers at a later transition: it shows at once, for no read would ever end a round pinned
/// for it (principles.Events; docs/spec/fields/merge.yaml, Holds).
fn closed(world: &mut World, note: &mut Note, random: &mut Random, counted: &mut Held) -> Out<()> {
    note.unfollowed(world.shapes[0])?;
    note.unfollowed(world.shapes[1])?;
    world.commit(random, false)?;
    let at = world.now;
    if !take(note, at)? {
        return Err(format!(
            "row held: the closed note left the title's answer at {at} untaken"
        ));
    }
    let title = title_of(note)?;
    if title != Some(at) {
        return Err(format!(
            "row held: the closed note's title shows {title:?} after its answer at {at}: no read \
             follows the logged fields that would end a round pinned there"
        ));
    }
    counted.closed += 1;
    Ok(())
}

/// Seed `seed`'s note of two logged fields and a held one: what it counted, and its failure.
/// `reopened` runs only the cases whose store reopens before the write.
pub(super) fn held(seed: u32, reopened: bool) -> (Held, Option<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-held-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Held::default();
    let (based, reopen) = (dir.join("based"), dir.join("reopened"));
    if let Err(error) =
        std::fs::create_dir_all(&based).and_then(|()| std::fs::create_dir_all(&reopen))
    {
        return (counted, Some(format!("row held: threw {error}")));
    }
    let stale = dir.join("stale");
    if let Err(error) = std::fs::create_dir_all(&stale) {
        return (counted, Some(format!("row held: threw {error}")));
    }
    let older = dir.join("older");
    if let Err(error) = std::fs::create_dir_all(&older) {
        return (counted, Some(format!("row held: threw {error}")));
    }
    let failed = if reopened {
        based_case(&reopen, seed, &mut counted, true)
            .and_then(|()| stale_case(&stale, seed, &mut counted))
            .and_then(|()| older_case(&older, seed, &mut counted))
            .err()
    } else {
        held_case(&dir, seed, &mut counted)
            .and_then(|()| based_case(&based, seed, &mut counted, false))
            .and_then(|()| based_case(&reopen, seed, &mut counted, true))
            .and_then(|()| stale_case(&stale, seed, &mut counted))
            .and_then(|()| older_case(&older, seed, &mut counted))
            .err()
    };
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}

/// docs/spec/fields/base.yaml, Restart: a held count with a record of the device's own pending,
/// moved by one to three transitions of another writer, which its store keeps past that record.
/// The store reopens, and a client handed the store's landing token before it writes the count
/// from the document it read: the write is diffed at the state that token names, so it adds its
/// one increment and authors none of the other writer's again.
fn stale_case(dir: &Path, seed: u32, counted: &mut Held) -> Out<()> {
    let mut random = Random::new(seed ^ 0x7374_616c);
    let which = 3;
    let shape = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let landings = 1 + random.below(3);
    let (mut note, name) = held_note(dir, seed, shape, which)?;
    let (field, ..) = HELD[which];
    note.put_held(field, held_added(which, &note.field_of(field)?, PENDING))?;
    let mut members = vec![PENDING];
    for _ in 0..landings {
        held_land(&note, &name, which, THEIRS)?;
        members.push(THEIRS);
    }
    let shown = note.field_of(field)?;
    if !held_holds(which, &shown, &members) {
        return Err(format!(
            "row held: the stale case's `{field}` shows {shown:?} before the reopen, not {members:?}"
        ));
    }
    let handed = note
        .store
        .fields()
        .landed()
        .map_err(|error| error.to_string())?;
    note = note.reopened()?;
    note.put_held_at(
        field,
        held_added(which, &shown, MINE),
        (Some(handed), "count"),
    )?;
    members.push(MINE);
    let (view, _) = note
        .store
        .fields()
        .held(&[], |holds| {
            holds
                .fields
                .get_mut(&name)
                .ok_or_else(|| storage::StorageError::Invariant("the held field".to_owned()))?
                .read()
        })
        .map_err(|error| error.to_string())?;
    if !held_holds(which, &view, &members) {
        return Err(format!(
            "row held: `{field}`'s view is {view:?} after a write from a token handed before the \
             reopen, not the count of {members:?}: the write re-authored the other writer's \
             increments, its base read before the landings its store kept \
             (docs/spec/fields/base.yaml, Restart)"
        ));
    }
    counted.stale += 1;
    counted.stale_landings += u64::try_from(landings).unwrap_or(u64::MAX);
    Ok(())
}

/// Seed `seed`'s older case alone: what it counted, and its failure.
pub(super) fn older(seed: u32) -> (Held, Option<String>) {
    let dir = std::env::temp_dir()
        .join("device-harness")
        .join(format!("twin-older-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    let mut counted = Held::default();
    let failed = std::fs::create_dir_all(&dir)
        .map_err(|error| format!("row held: threw {error}"))
        .and_then(|()| older_case(&dir, seed, &mut counted))
        .err();
    std::fs::remove_dir_all(&dir).ok();
    (counted, failed)
}

/// docs/spec/fields/base.yaml, Restart: a held set, map or list with a record of the device's own
/// pending, which a client reads at the store's landing token; one to three transitions of another
/// writer then land through the store, each taking a token past it, and the store reopens. The
/// client writes the field from the document it read, the value its declared argument: the token
/// names a state before the landings the field reopened past, which the device no longer holds,
/// so the write is refused `EMBEDDED_PENDING` and every member the landings added stays. Diffed
/// at the sequence the field reopened at, it would take them out, a lost update.
fn older_case(dir: &Path, seed: u32, counted: &mut Held) -> Out<()> {
    let mut random = Random::new(seed ^ 0x6f6c_6472);
    let which = random.below(3) % 3;
    let shape = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let landings = 1 + random.below(3);
    let (mut note, name) = held_note(dir, seed, shape, which)?;
    let (field, ..) = HELD[which];
    note.put_held(field, held_added(which, &note.field_of(field)?, PENDING))?;
    let read = note.field_of(field)?;
    let handed = note
        .store
        .fields()
        .landed()
        .map_err(|error| error.to_string())?;
    let mut members = vec![PENDING];
    for theirs in THEIRS_EACH.iter().copied().take(landings) {
        held_land(&note, &name, which, theirs)?;
        members.push(theirs);
    }
    let landed = note
        .store
        .fields()
        .landed()
        .map_err(|error| error.to_string())?;
    if landed < handed + u64::try_from(landings).unwrap_or(u64::MAX) {
        return Err(format!(
            "row held: the older case's {landings} landings took the store's tokens {handed} to \
             {landed}, not one each"
        ));
    }
    let shown = note.field_of(field)?;
    if !held_holds(which, &shown, &members) {
        return Err(format!(
            "row held: the older case's `{field}` shows {shown:?} before the reopen, not {members:?}"
        ));
    }
    note = note.reopened()?;
    let written = note.put_held_at(
        field,
        held_added(which, &read, MINE),
        (Some(handed), "members"),
    );
    let (view, _) = note
        .store
        .fields()
        .held(&[], |holds| {
            holds
                .fields
                .get_mut(&name)
                .ok_or_else(|| storage::StorageError::Invariant("the held field".to_owned()))?
                .read()
        })
        .map_err(|error| error.to_string())?;
    if !held_holds(which, &view, &members) {
        return Err(format!(
            "row held: `{field}`'s view is {view:?} after a write from a token handed before \
             {landings} landings the field reopened past, not {members:?}: diffed at the sequence \
             it reopened at, the write took out what those landings added, a lost update \
             (docs/spec/fields/base.yaml, Restart)"
        ));
    }
    match written {
        Err(refused) if refused.contains(PENDING_TEXT) => {}
        Err(refused) => {
            return Err(format!(
                "row held: the older case's write threw {refused}, not EMBEDDED_PENDING"
            ));
        }
        Ok(()) => {
            return Err(format!(
                "row held: the older case's write from a token before the landings `{field}` \
                 reopened past committed, not refused EMBEDDED_PENDING"
            ));
        }
    }
    if let Some(older) = counted.older.get_mut(which) {
        *older += 1;
    }
    counted.older_landings += u64::try_from(landings).unwrap_or(u64::MAX);
    Ok(())
}

/// Seed `seed`'s note whose held field at `which` the store holds started at its first value:
/// the note, and the field's reference.
fn held_note(dir: &Path, seed: u32, shape: Shape, which: usize) -> Out<(Note, String)> {
    let note = Note::new(dir, seed, shape)?;
    let (field, ..) = HELD[which];
    note.paged_with(field, held_first(which))?;
    let (table, row, _) = note.place();
    let name = storage::reference(&table, &row, field);
    note.store
        .fields()
        .held(std::slice::from_ref(&name), |holds| {
            let mut held =
                storage::held::Field::seed(&held_kind(which), Some(&held_first(which)), &name)?;
            held.started();
            holds.fields.insert(name.clone(), held);
            holds.places.insert(
                name.clone(),
                storage::HeldPlace {
                    table: table.clone(),
                    row: row.clone(),
                    name: field.to_owned(),
                },
            );
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    Ok((note, name))
}

/// Another writer's transition lands in the held field `name` through the store, taking its next
/// landing token: its record putting `member` in, folded into the head.
fn held_land(note: &Note, name: &str, which: usize, member: &str) -> Out<()> {
    note.store
        .fields()
        .held(&[name.to_owned()], |holds| {
            let held = holds
                .fields
                .get_mut(name)
                .ok_or_else(|| storage::StorageError::Invariant("the held field".to_owned()))?;
            let added = held_added(which, &held.read()?, member);
            let sequence = held.sequence();
            let record = held.write(
                &added,
                sequence,
                (7, storage::held::Mutation::default()),
                &mut || Ok(true),
            )?;
            if let Some(record) = record {
                held.fold(record)?;
            }
            Ok(())
        })
        .map(drop)
        .map_err(|error| error.to_string())
}

/// Each member another writer's landing adds in the older case, one a landing.
const THEIRS_EACH: [&str; 3] = ["b", "d", "e"];

/// What a held write refused `EMBEDDED_PENDING` throws with (`StorageError::Pending`).
const PENDING_TEXT: &str = "is not held on this device";

/// The member the other writer's transition adds, which the row keeps filed unrendered.
const THEIRS: &str = "b";
/// The member the device's record pending before that transition adds.
const PENDING: &str = "p";
/// The member the device's write from the document adds.
const MINE: &str = "c";

/// The held field of `HELD` at `which`: its kind as the store holds it.
fn held_kind(which: usize) -> sequence::Kind {
    use sequence::Kind;
    match which {
        0 => Kind::Set,
        1 => Kind::Map(Vec::new()),
        2 => Kind::List(Box::new(Kind::Value)),
        _ => Kind::Count,
    }
}

/// `value` of the held field at `which` with `member` put in: a set's or a list's member, a map's
/// key, or a count's increment (`b` two, any other one).
fn held_added(which: usize, value: &Value, member: &str) -> Value {
    match (which, value) {
        (0 | 2, Value::Array(members)) => {
            let mut members = members.clone();
            members.push(Value::String(member.to_owned()));
            Value::Array(members)
        }
        (1, Value::Object(keys)) => {
            let mut keys = keys.clone();
            keys.insert(member.to_owned(), Value::String(member.to_owned()));
            Value::Object(keys)
        }
        (_, Value::Float64(count)) => {
            Value::Float64(count + if member == THEIRS { 2.0 } else { 1.0 })
        }
        _ => held_added(which, &held_first(which), member),
    }
}

/// The held field's first value, the row's as its page carries it: a set, map or list of `a`, a
/// count of one.
fn held_first(which: usize) -> Value {
    match which {
        1 => Value::Object(Object::from([(
            "a".to_owned(),
            Value::String("a".to_owned()),
        )])),
        3 => Value::Float64(1.0),
        _ => Value::Array(vec![Value::String("a".to_owned())]),
    }
}

/// Whether `value` holds `members` and no other: a count, the first one with each one's
/// increment.
fn held_holds(which: usize, value: &Value, members: &[&str]) -> bool {
    let mut want: Vec<String> = std::iter::once("a")
        .chain(members.iter().copied())
        .map(str::to_owned)
        .collect();
    want.sort_unstable();
    let mut got: Vec<String> = match value {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => format!("{other:?}"),
            })
            .collect(),
        Value::Object(keys) => keys.iter().map(|(key, _)| key.to_owned()).collect(),
        Value::Float64(count) => {
            let expected = members.iter().fold(1.0, |sum, member| {
                sum + if *member == THEIRS { 2.0 } else { 1.0 }
            });
            return which == 3 && (*count - expected).abs() < f64::EPSILON;
        }
        _ => return false,
    };
    got.sort_unstable();
    got == want
}

/// docs/spec/fields/log.yaml, Unrendered; docs/spec/fields/base.yaml, Device: a note whose row
/// waits at a bound, its held set, map, list or count (drawn from a stream of its own) moved by
/// another writer's transition adding a member, which the row files unrendered; the device then
/// writes the field from the document it reads, half the time over a record of its own still
/// pending. The write is diffed at what the document shows, so the member stays in the view, the
/// document shows the row's one state (the device's write without that member) while the row
/// waits, and every member once the row renders. With `reopen`, from a stream of its own, the
/// store closes and opens again between the filing and the write, which keeps the state the
/// document shows (docs/spec/fields/base.yaml, Restart).
#[expect(
    clippy::too_many_lines,
    reason = "one case's landings, filing, write and checks, in the order they run"
)]
fn based_case(dir: &Path, seed: u32, counted: &mut Held, reopen: bool) -> Out<()> {
    let mut random = Random::new(seed ^ if reopen { 0x7265_6f70 } else { 0x6261_7365 });
    let which = random.below(HELD.len()) % HELD.len();
    let pending = random.next() < 0.5;
    let a = Shape::ALL[random.below(Shape::ALL.len()) % Shape::ALL.len()];
    let b = Shape::ALL[(a as usize + 1 + random.below(2)) % Shape::ALL.len()];
    let mut note = Note::new(dir, seed, a)?;
    let (field, ..) = HELD[which];
    note.paged_with(field, held_first(which))?;
    let mut world = World {
        shapes: [a, b],
        models: [a, b].map(|shape| Fold::new(shape.kind(), Fold::TOP)),
        logs: [Vec::new(), Vec::new()],
        bases: [Bases::default(), Bases::default()],
        behind: [false, false],
        pages: [1, 1],
        wrote: Vec::new(),
        stamps: Vec::new(),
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
    world.read(&mut note, &mut random, true)?;
    let (table, row, _) = note.place();
    let name = storage::reference(&table, &row, field);
    let fields = note.store.fields();
    fields
        .held(std::slice::from_ref(&name), |holds| {
            let mut held =
                storage::held::Field::seed(&held_kind(which), Some(&held_first(which)), &name)?;
            held.started();
            holds.fields.insert(name.clone(), held);
            holds.places.insert(
                name.clone(),
                storage::HeldPlace {
                    table: table.clone(),
                    row: row.clone(),
                    name: field.to_owned(),
                },
            );
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    let mut members = Vec::new();
    if pending {
        note.put_held(field, held_added(which, &note.field_of(field)?, PENDING))?;
        members.push(PENDING);
    }
    for _ in 0..3 {
        world.commit(&mut random, true)?;
    }
    if !world.read(&mut note, &mut random, true)? {
        return Err("row held: the based case's note waits at no bound".to_owned());
    }
    let shown = note.field_of(field)?;
    note.store
        .fields()
        .held(std::slice::from_ref(&name), |holds| {
            let held = holds
                .fields
                .get_mut(&name)
                .ok_or_else(|| storage::StorageError::Invariant("the held field".to_owned()))?;
            let theirs = held_added(which, &held.read()?, THEIRS);
            let sequence = held.sequence();
            let record = held.write(
                &theirs,
                sequence,
                (7, storage::held::Mutation::default()),
                &mut || Ok(true),
            )?;
            if let Some(record) = record {
                held.fold(record)?;
            }
            Ok(())
        })
        .map_err(|error| error.to_string())?;
    if note.field_of(field)? != shown {
        return Err(format!(
            "row held: `{field}` shows the other writer's transition while the row waits: {:?}",
            note.field_of(field)?
        ));
    }
    if reopen {
        note = note.reopened()?;
        if note.field_of(field)? != shown {
            return Err(format!(
                "row held: `{field}` shows {:?} after the reopen while the row waits, not {shown:?}",
                note.field_of(field)?
            ));
        }
    }
    let written = held_added(which, &shown, MINE);
    note.put_held(field, written)?;
    members.push(MINE);
    let document = note.field_of(field)?;
    if !held_holds(which, &document, &members) {
        return Err(format!(
            "row held: `{field}` shows {document:?} after the device's write while the row waits: \
             not one state, the write's members {members:?} without the unrendered transition's"
        ));
    }
    members.push(THEIRS);
    let (view, _) = note
        .store
        .fields()
        .held(&[], |holds| {
            holds
                .fields
                .get_mut(&name)
                .ok_or_else(|| storage::StorageError::Invariant("the held field".to_owned()))?
                .read()
        })
        .map_err(|error| error.to_string())?;
    if !held_holds(which, &view, &members) {
        return Err(format!(
            "row held: `{field}`'s view is {view:?} after the device's write from a document whose \
             view waited filed unrendered: it should hold {members:?}, the other writer's member \
             lost (principles.NoLoss; log.yaml, Unrendered)"
        ));
    }
    for _ in 0..READS {
        let waits = world.read(&mut note, &mut random, false)?;
        if !waits && world.settled(&note)? {
            let document = note.field_of(field)?;
            if !held_holds(which, &document, &members) {
                return Err(format!(
                    "row held: `{field}` shows {document:?} once the row rendered: it should hold \
                     {members:?}"
                ));
            }
            if reopen {
                counted.reopened[which] += 1;
                counted.reopened_pending += u64::from(pending);
            } else {
                counted.based[which] += 1;
                counted.based_pending += u64::from(pending);
            }
            return Ok(());
        }
    }
    Err(format!(
        "row held: the based case's note did not settle in {READS} reads"
    ))
}
