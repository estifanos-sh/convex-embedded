//! Another member's field-log rows, carried by its frames (docs/spec/sync/peers.yaml, Placed):
//! each is filed as a pending row of its writer once every row its frontier names is known, or
//! waits on the one it lacks, and the arrival of that row wakes it alone.

use std::collections::{BTreeSet, VecDeque};
use std::ops::Bound;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::fold::{Frontier, Row};
use sequence::{Kind, Writer};

use super::{at_place, corrupt};
use crate::error::StorageError;
use crate::fields::{Asked, Logged, Meta, engine};
use crate::keyspace::fields::{FieldPlace, Place};
use crate::keyspace::session::{Turn, Wait};
use crate::push::Frame;
use crate::store::Txn;
use crate::store::session::{LeftHeld, Placed, PlacedHeld};
use crate::types::{CommitResult, RetainedRevision};

/// What offering one frame's row to its field did.
enum Offered {
    /// Filed under its writer's dot, the field started by it where `started`.
    Filed {
        writer: Writer,
        started: bool,
    },
    Waits,
    /// The member already holds the dot: placed, fed, settled or spent.
    Known,
}

/// What judging one frame row of a field found.
enum Judged {
    Waits(Wait),
    Known,
    /// It files over `meta`, the field started by it where `started`.
    Files(Box<Meta>, bool),
}

/// What the waits that moved placed: the commits of the plain values and held views each frame's
/// writes to a row placed, those rows, the fields its rows filed in, and how many, the held
/// records placed; the wakes and the frames' writes to a row still to try
/// (docs/spec/sync/peers.yaml, Placed).
#[derive(Default)]
pub(in crate::store) struct Woken {
    pub(in crate::store) commits: Vec<CommitResult>,
    pub(in crate::store) rows: Vec<(String, String)>,
    pub(in crate::store) moved: Vec<FieldPlace>,
    pub(in crate::store) filed: usize,
    pub(in crate::store) held: Vec<PlacedHeld>,
    wakes: Vec<(FieldPlace, Vec<Writer>, bool)>,
    pub(in crate::store) parts: VecDeque<((u32, Turn), (String, String))>,
}

/// A row's place in its writer's log: its writer and counter.
type Dot = (Writer, u64);

/// docs/spec/sync/peers.yaml, Released: the field-log rows a room offered one field that have not
/// filed, each by its dot with whether its frame inserted the row: those offered while the
/// application row did not show, and those waiting, by what each waits on, so what moves wakes
/// the rows waiting on it alone. An index entry whose row left (a verdict took it back, or it woke
/// by another) is passed over.
#[derive(Default)]
pub(in crate::store) struct Offers {
    rows: FxHashMap<Dot, (Vec<u8>, bool)>,
    unshown: BTreeSet<Dot>,
    landing: BTreeSet<Dot>,
    /// Each waiting row by the dot it lacks, then its own.
    dots: BTreeSet<(Dot, Dot)>,
}

impl Offers {
    fn keep(&mut self, dot: Dot, bytes: Vec<u8>, inserted: bool, wait: Option<Wait>) {
        self.rows.insert(dot, (bytes, inserted));
        match wait {
            None => self.unshown.insert(dot),
            Some(Wait::Landing) => self.landing.insert(dot),
            Some(Wait::Dot(writer, counter)) => self.dots.insert(((writer, counter), dot)),
        };
    }

    /// Whether a row is kept waiting on its field.
    fn waits(&self) -> bool {
        !self.landing.is_empty() || !self.dots.is_empty()
    }

    fn take(&mut self, dots: impl IntoIterator<Item = Dot>) -> Vec<(Vec<u8>, bool)> {
        dots.into_iter()
            .filter_map(|dot| self.rows.remove(&dot))
            .collect()
    }

    /// The rows kept while the application row did not show, each inserting it where `inserted`.
    fn shown(&mut self, inserted: bool) -> Vec<(Vec<u8>, bool)> {
        let unshown = std::mem::take(&mut self.unshown);
        self.take(unshown)
            .into_iter()
            .map(|(bytes, _)| (bytes, inserted))
            .collect()
    }

    /// The rows waiting on a dot of `writer` through `counter`, which the field now knows.
    fn woken(&mut self, (writer, counter): Dot) -> Vec<(Vec<u8>, bool)> {
        let least = Writer([0; sequence::WRITER]);
        let to = counter.saturating_add(1);
        let mut woken = Vec::new();
        while let Some(entry) = self
            .dots
            .range(((writer, 0), (least, 0))..((writer, to), (least, 0)))
            .next()
            .copied()
        {
            self.dots.remove(&entry);
            woken.push(entry.1);
        }
        self.take(woken)
    }

    /// The rows waiting on what a field that knows `known` answers, and those waiting on its
    /// landing where it `landed`.
    fn answered(&mut self, known: Option<&Frontier>, landed: bool) -> Vec<(Vec<u8>, bool)> {
        let mut answered = if landed {
            let landing = std::mem::take(&mut self.landing);
            self.take(landing)
        } else {
            Vec::new()
        };
        let Some(known) = known else {
            return answered;
        };
        let mut from = None;
        loop {
            let next = match from {
                None => self.dots.first(),
                Some(after) => self
                    .dots
                    .range((Bound::Excluded(after), Bound::Unbounded))
                    .next(),
            };
            let Some(&((writer, _), _)) = next else {
                return answered;
            };
            answered.extend(self.woken((writer, known.get(&writer))));
            from = Some((
                (writer, u64::MAX),
                (Writer([u8::MAX; sequence::WRITER]), u64::MAX),
            ));
        }
    }
}

/// A collaborative field's rows a room offers ([`Txn::fields_logged`]): its field, the rows to
/// file, and the rows a verdict took back.
pub(in crate::store) type Roomed<'a> = (&'a str, &'a [Vec<u8>], &'a [Vec<u8>]);

impl Txn<'_> {
    /// docs/spec/sync/peers.yaml, Placed: files the field rows each of `frames` writes to the rows
    /// its placement placed now, then everything the rows filed woke, and renders each field
    /// that moved once.
    pub(in crate::store) fn fields_place(
        &self,
        frames: &[(&Frame, Vec<(String, String)>)],
        placed: &mut Placed,
    ) -> Result<(), StorageError> {
        let mut woken = Woken::default();
        for (frame, rows) in frames {
            for row in rows {
                self.fields_row_file(frame, (&row.0, &row.1), &mut woken)?;
            }
        }
        self.fields_woken(&mut woken)?;
        placed.fields += woken.filed;
        placed.held.append(&mut woken.held);
        placed.rendered.append(&mut woken.rows);
        for row in rows_of(&woken.moved, None) {
            if self
                .fields_row((&row.0, &row.1), Vec::new())?
                .iter()
                .any(|(_, committed)| !committed.is_empty())
            {
                placed.rendered.push(row);
            }
        }
        self.fields_settled();
        Ok(())
    }

    /// Files each field row `frame` writes to `row`, which waits on nothing: a row that still
    /// lacks one waits on it alone.
    pub(in crate::store) fn fields_row_file(
        &self,
        frame: &Frame,
        row: (&str, &str),
        woken: &mut Woken,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        for field in &frame.fields {
            if (field.table.as_str(), field.row_id.as_str()) != row {
                continue;
            }
            let place = (
                field.table.clone(),
                field.row_id.clone(),
                field.field.clone(),
            );
            let inserted = inserts(frame, &place);
            if let Offered::Filed { writer, started } =
                self.fields_offer(&place, (frame.author, frame.turn()), &field.row, inserted)?
            {
                self.driver.keys(&mut |keys| {
                    keys.session_author_write(&identity, &writer, authored(frame))
                })?;
                woken.filed += 1;
                if !woken.moved.contains(&place) {
                    woken.moved.push(place.clone());
                }
                woken.wakes.push((place, vec![writer], started));
            }
        }
        Ok(())
    }

    /// The first field row `frame` writes to `row` that cannot file yet, with what it waits on.
    pub(in crate::store) fn fields_lacks(
        &self,
        frame: &Frame,
        row: (&str, &str),
    ) -> Result<Option<(FieldPlace, Wait)>, StorageError> {
        for field in &frame.fields {
            if (field.table.as_str(), field.row_id.as_str()) != row {
                continue;
            }
            let place = (
                field.table.clone(),
                field.row_id.clone(),
                field.field.clone(),
            );
            let decoded = Row::decode(&field.row).map_err(|_| corrupt("a frame's field row"))?;
            if let Judged::Waits(wait) =
                self.fields_judge(&place, &decoded, inserts(frame, &place))?
            {
                return Ok(Some((place, wait)));
            }
        }
        Ok(None)
    }

    /// One frame's row of `place`: it files as its writer's pending row, as an own pending row
    /// is (docs/spec/fields/merge.yaml, Pending), once every entry of its frontier is known, its
    /// own writer's among them (Ready); else it waits on the first it lacks, or, where that is a
    /// row the log never holds (docs/spec/fields/log.yaml, Spent), on its own row, which only the
    /// feed brings. A field the member
    /// has not landed waits for its landing, unless the frame inserts its row or the member's row
    /// holds none of it (docs/spec/fields/disclosure.yaml, Absent); one it does not follow it
    /// follows from here on, as a write waiting on it does.
    fn fields_judge(
        &self,
        place: &FieldPlace,
        row: &Row,
        inserted: bool,
    ) -> Result<Judged, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let stored = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
        let started = stored.is_none();
        let meta = match stored {
            Some(meta) if meta.landed => meta,
            None if inserted || self.fields_held_absent(place)? => Meta {
                landed: true,
                ..Meta::default()
            },
            stored => {
                if stored.is_none() {
                    self.store().fields.lock().wanted.insert(place.clone());
                }
                return Ok(Judged::Waits(Wait::Landing));
            }
        };
        let (writer, dot) = (row.writer, row.counter);
        let held = self
            .driver
            .keys(&mut |keys| keys.field_own_read(at, &writer, dot))?;
        if meta.known.get(&writer) >= dot || held.is_some() {
            return Ok(Judged::Known);
        }
        Ok(match lacked(&meta.known, row) {
            Some((by, at_counter)) if meta.unlogs(&by, at_counter) => {
                Judged::Waits(Wait::Dot(writer, dot))
            }
            Some((by, at_counter)) => Judged::Waits(Wait::Dot(by, at_counter)),
            None => Judged::Files(Box::new(meta), started),
        })
    }

    /// One frame's row of `place`, from `(author, counter)`, filed as [`Self::fields_judge`]
    /// finds it may be, or waiting on what it lacks.
    fn fields_offer(
        &self,
        place: &FieldPlace,
        (author, counter): (u32, Turn),
        bytes: &[u8],
        inserted: bool,
    ) -> Result<Offered, StorageError> {
        let row = Row::decode(bytes).map_err(|_| corrupt("a frame's field row"))?;
        let (mut meta, started) = match self.fields_judge(place, &row, inserted)? {
            Judged::Waits(wait) => {
                self.fields_waits(place, wait, (author, counter))?;
                return Ok(Offered::Waits);
            }
            Judged::Known => return Ok(Offered::Known),
            Judged::Files(meta, started) => (*meta, started),
        };
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let (writer, dot) = (row.writer, row.counter);
        self.fields_hold(place, &mut meta, row)?;
        self.driver
            .keys(&mut |keys| keys.session_unasked_write(at, &writer, dot))?;
        Ok(Offered::Filed { writer, started })
    }

    /// Files `row` in `place` as its writer's pending row over `meta`, which a judge found it may
    /// file over (docs/spec/fields/merge.yaml, Pending, Ready).
    fn fields_hold(
        &self,
        place: &FieldPlace,
        meta: &mut Meta,
        row: Row,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let (writer, dot) = (row.writer, row.counter);
        let kind = self.fields_kind(&place.0, &place.2)?;
        // docs/spec/sync/peers.yaml, Placed: it shows only when the application row renders.
        meta.rendered.get_or_insert_with(|| meta.known.clone());
        self.fields_file(place, &kind, meta, &Logged::Held(row), writer, dot)?;
        self.driver
            .keys(&mut |keys| keys.field_meta_write(at, meta))
    }

    /// docs/spec/sync/peers.yaml, Placed, Released: the field-log rows other accounts' room frames
    /// placed at the collaborative fields of the row `(table, row)` since its last render, each
    /// `(field, rows, taken)`, filed as a member's frame's rows are, as its writer's pending rows,
    /// once the field knows every row its frontier names; a row that cannot file yet is kept by
    /// what it waits on and offered again when that moves ([`Txn::fields_offered`]), a row already
    /// held is known and skipped. A row a verdict took back leaves what is kept, and is asked of
    /// the deployment's log (fields/log.yaml, Spent). Answers whether the row rendered.
    pub(in crate::store) fn fields_logged(
        &self,
        (table, row): (&str, &str),
        fields: &[Roomed<'_>],
        inserted: bool,
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let mut filed = false;
        for (field, rows, taken) in fields {
            let place = (table.to_owned(), row.to_owned(), (*field).to_owned());
            let at = at_place(&identity, &place);
            for bytes in *taken {
                let decoded =
                    Row::decode(bytes).map_err(|_| corrupt("a room frame's field row"))?;
                if let Some(offers) = self.store().fields.lock().roomed.get_mut(&place) {
                    offers.rows.remove(&(decoded.writer, decoded.counter));
                }
                self.driver.keys(&mut |keys| {
                    if keys
                        .field_own_read(at, &decoded.writer, decoded.counter)?
                        .is_some()
                    {
                        keys.session_ask_write(at, &decoded.writer, decoded.counter)?;
                    }
                    Ok(())
                })?;
            }
            let offered = rows.iter().map(|bytes| (bytes.clone(), inserted)).collect();
            filed |= self.fields_offered(&place, offered, Some(inserted))?;
        }
        if !filed {
            return Ok(false);
        }
        let mut moved = false;
        for (_, committed) in self.fields_row((table, row), Vec::new())? {
            moved |= !committed.is_empty();
        }
        self.fields_settled();
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Released: the field-log rows a room placed at the collaborative
    /// fields of a row that does not show, each `(field, rows, taken)`, kept until a render of it
    /// shows it ([`Txn::fields_logged`]), those a verdict took back leaving what is kept.
    pub(in crate::store) fn fields_hidden(
        &self,
        (table, row): (&str, &str),
        fields: &[Roomed<'_>],
    ) -> Result<(), StorageError> {
        for (field, rows, taken) in fields {
            let place = (table.to_owned(), row.to_owned(), (*field).to_owned());
            let mut residents = self.store().fields.lock();
            let offers = residents.roomed.entry(place).or_default();
            for bytes in *taken {
                let decoded =
                    Row::decode(bytes).map_err(|_| corrupt("a room frame's field row"))?;
                offers.rows.remove(&(decoded.writer, decoded.counter));
            }
            for bytes in *rows {
                let decoded =
                    Row::decode(bytes).map_err(|_| corrupt("a room frame's field row"))?;
                offers.keep(
                    (decoded.writer, decoded.counter),
                    bytes.clone(),
                    false,
                    None,
                );
            }
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: a room's field-log rows of `place`, each with whether
    /// its frame inserted the row, with the rows kept of it that what the field holds now answers
    /// (and, where its row shows, those kept while it did not, their frames inserting it where
    /// `shown` says), filed as their writers' pending rows where they may file; each row filed
    /// wakes the rows kept waiting on it, so a row standing on another writer's row offered after
    /// it files with it. Those that still wait are kept by what they wait on, so a render costs the
    /// rows it offers and those its moves wake, never every row kept. Answers whether any filed.
    fn fields_offered(
        &self,
        place: &FieldPlace,
        offered: Vec<(Vec<u8>, bool)>,
        shown: Option<bool>,
    ) -> Result<bool, StorageError> {
        let mut offers = self
            .store()
            .fields
            .lock()
            .roomed
            .remove(place)
            .unwrap_or_default();
        let mut work: VecDeque<(Vec<u8>, bool)> = offered.into();
        if let Some(inserted) = shown {
            work.extend(offers.shown(inserted));
        }
        if offers.waits() {
            let identity = self.fields_identity();
            let at = at_place(&identity, place);
            let meta = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
            let landed = match &meta {
                Some(meta) => meta.landed,
                None => !offers.landing.is_empty() && self.fields_held_absent(place)?,
            };
            work.extend(offers.answered(meta.as_ref().map(|meta| &meta.known), landed));
        }
        let mut filed = false;
        while let Some((bytes, inserted)) = work.pop_front() {
            let decoded = Row::decode(&bytes).map_err(|_| corrupt("a room frame's field row"))?;
            let dot = (decoded.writer, decoded.counter);
            match self.fields_judge(place, &decoded, inserted)? {
                Judged::Files(mut meta, _) => {
                    self.fields_hold(place, &mut meta, decoded)?;
                    filed = true;
                    work.extend(offers.woken(dot));
                }
                Judged::Waits(wait) => offers.keep(dot, bytes, inserted, Some(wait)),
                Judged::Known => {}
            }
        }
        if !offers.rows.is_empty() {
            self.store()
                .fields
                .lock()
                .roomed
                .insert(place.clone(), offers);
        }
        Ok(filed)
    }

    pub(in crate::store) fn fields_waits(
        &self,
        place: &FieldPlace,
        wait: Wait,
        (author, counter): (u32, Turn),
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        self.driver
            .keys(&mut |keys| keys.session_wait_write(at, wait, author, counter))
    }

    /// The member's row holds none of the optional field `place` names.
    fn fields_held_absent(&self, place: &FieldPlace) -> Result<bool, StorageError> {
        let runtime = self.store().runtime(&place.0)?;
        let optional = runtime
            .def
            .merge_fields
            .iter()
            .any(|def| def.field == place.2 && def.optional);
        Ok(optional
            && self
                .doc_before(&place.0, &place.1)?
                .is_some_and(|doc| doc.get(place.2.as_str()).is_none()))
    }

    /// Tries each frame whose wait moved: on a field's landing, or on a dot of a writer the field
    /// now knows. A frame's writes to the row place whole once each of its field rows there files
    /// and its author's frame before it on the row placed; one that still lacks a row waits again
    /// on that one, and its rows filed wake the frames waiting on them in turn.
    pub(in crate::store) fn fields_woken(&self, woken: &mut Woken) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        loop {
            if let Some((frame, row)) = woken.parts.pop_front() {
                self.session_row_retry(frame, (&row.0, &row.1), woken)?;
                continue;
            }
            let Some((place, writers, landing)) = woken.wakes.pop() else {
                return Ok(());
            };
            let at = at_place(&identity, &place);
            let mut frames = Vec::new();
            if landing {
                frames.extend(self.driver.keys(&mut |keys| keys.session_wake(at, None))?);
            }
            for writer in writers {
                let known = self
                    .driver
                    .keys(&mut |keys| keys.field_meta_read(at))?
                    .map_or_default(|meta| meta.known.get(&writer));
                frames.extend(
                    self.driver
                        .keys(&mut |keys| keys.session_wake(at, Some((writer, known))))?,
                );
            }
            for frame in frames {
                #[cfg(feature = "counters")]
                self.store()
                    .woken
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                woken
                    .parts
                    .push_back((frame, (place.0.clone(), place.1.clone())));
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Placed: a feed moved `place` from `before` to `meta`, landing it
    /// where `landing`; the frames waiting on what it brought are tried, each one's writes to a row
    /// placing whole, their commits joining `committed`, and every other row they filed in
    /// renders as its round allows (docs/spec/fields/log.yaml, Unrendered); `place`'s own row
    /// renders with the feed's answer. Answers whether any row of `place` filed, `meta` then
    /// written and read again by the caller.
    ///
    /// The rows a room offered that wait on what the feed brought are offered again over it
    /// (docs/spec/sync/peers.yaml, Released), the field's meta first written as the feed left it
    /// where no frame woke, so the rows that file stand over it.
    pub(super) fn fields_risen(
        &self,
        place: &FieldPlace,
        before: &Frontier,
        meta: &Meta,
        landing: bool,
        committed: &mut Vec<CommitResult>,
    ) -> Result<bool, StorageError> {
        let woke = self.fields_woke(place, before, meta, landing, committed)?;
        let waits = self
            .store()
            .fields
            .lock()
            .roomed
            .get(place)
            .is_some_and(Offers::waits);
        if !waits {
            return Ok(woke);
        }
        if !woke {
            self.fields_meta_shown(place, before, meta)?;
        }
        Ok(self.fields_offered(place, Vec::new(), None)? || woke)
    }

    /// `meta` written as the feed left it, its render still the one `before` the feed stood on.
    fn fields_meta_shown(
        &self,
        place: &FieldPlace,
        before: &Frontier,
        meta: &Meta,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let mut shown = meta.clone();
        if shown.landed {
            shown.rendered.get_or_insert_with(|| before.clone());
        }
        self.driver
            .keys(&mut |keys| keys.field_meta_write(at, &shown))
    }

    /// docs/spec/sync/peers.yaml, Placed: the frames waiting on what the feed of `place` brought,
    /// tried as [`Txn::fields_risen`] says.
    fn fields_woke(
        &self,
        place: &FieldPlace,
        before: &Frontier,
        meta: &Meta,
        landing: bool,
        committed: &mut Vec<CommitResult>,
    ) -> Result<bool, StorageError> {
        if self.session_member()?.is_none() {
            return Ok(false);
        }
        let risen: Vec<Writer> = meta
            .known
            .entries()
            .iter()
            .filter(|(writer, counter)| before.get(writer) < *counter)
            .map(|(writer, _)| *writer)
            .collect();
        if risen.is_empty() && !landing {
            return Ok(false);
        }
        self.fields_meta_shown(place, before, meta)?;
        let mut woken = Woken::default();
        woken.wakes.push((place.clone(), risen, landing));
        self.fields_woken(&mut woken)?;
        self.fields_handed(&mut woken);
        committed.append(&mut woken.commits);
        let own = woken.moved.contains(place);
        for row in rows_of(&woken.moved, Some((&place.0, &place.1))) {
            for (_, mut rendered) in self.fields_row((&row.0, &row.1), Vec::new())? {
                committed.append(&mut rendered);
            }
        }
        Ok(own)
    }

    /// docs/spec/sync/peers.yaml, Released: the held records a wait no placement answers placed
    /// (a feed's or a rejection's), kept for the driver, which holds each pending on its author's
    /// push ([`Txn::fields_placed`]).
    pub(in crate::store) fn fields_handed(&self, woken: &mut Woken) {
        if !woken.held.is_empty() {
            self.store().placed.lock().append(&mut woken.held);
        }
    }

    /// The held records [`Txn::fields_handed`] kept since this was last asked.
    pub(in crate::store) fn fields_placed(&self) -> Vec<PlacedHeld> {
        std::mem::take(&mut *self.store().placed.lock())
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room records a render `placed` in their held fields
    /// and those it saw `left`, kept for the driver's held state.
    pub(in crate::store) fn fields_roomed(
        &self,
        mut placed: Vec<PlacedHeld>,
        mut left: Vec<LeftHeld>,
    ) {
        if !placed.is_empty() {
            self.store().placed.lock().append(&mut placed);
        }
        if !left.is_empty() {
            self.store().left.lock().append(&mut left);
        }
    }

    /// The room records [`Txn::fields_roomed`] saw leave since this was last asked.
    pub(in crate::store) fn fields_left(&self) -> Vec<LeftHeld> {
        std::mem::take(&mut *self.store().left.lock())
    }

    /// docs/spec/sync/peers.yaml, Return: `writer`'s row `counter` is answered here, so an own
    /// record standing on it looks again ([`Txn::fields_answers`]).
    pub(in crate::store) fn fields_heard(
        &self,
        writer: Writer,
        counter: u64,
    ) -> Result<(), StorageError> {
        if self.session_member()?.is_some() {
            self.store().answered.lock().push((writer, counter));
        }
        Ok(())
    }

    /// The rows of other members answered since this was last asked, by author and turn.
    pub(in crate::store) fn fields_answers(&self) -> Result<Vec<(u32, Turn)>, StorageError> {
        let answered = std::mem::take(&mut *self.store().answered.lock());
        let identity = self.fields_identity();
        let mut out = Vec::with_capacity(answered.len());
        for (writer, counter) in answered {
            if let Some((author, draw, base)) = self
                .driver
                .keys(&mut |keys| keys.session_author(&identity, &writer))?
            {
                out.push((author, Turn::new(draw, base + counter)));
            }
        }
        Ok(out)
    }

    /// The other members' rows this member placed that its record's field row stands on, each
    /// named by its author's frame (docs/spec/sync/peers.yaml, Return): a frontier entry naming
    /// a row the member still holds pending, of a writer whose frames carried it.
    pub(in crate::store) fn fields_needs(
        &self,
        fields: &[crate::push::FieldRow],
    ) -> Result<Vec<(u32, Turn)>, StorageError> {
        let identity = self.fields_identity();
        if self.fields_replica()?.writer.is_none() {
            return Ok(Vec::new());
        }
        let own = self.replica_writers()?;
        let mut needs = Vec::new();
        for field in fields {
            let place = (
                field.table.clone(),
                field.row_id.clone(),
                field.field.clone(),
            );
            let at = at_place(&identity, &place);
            let row = Row::decode(&field.row).map_err(|_| corrupt("a record's field row"))?;
            for (writer, counter) in row.frontier.entries() {
                if own.contains(writer) {
                    continue;
                }
                let need = self.driver.keys(&mut |keys| {
                    if keys.field_own_read(at, writer, *counter)?.is_none() {
                        return Ok(None);
                    }
                    keys.session_author(&identity, writer)
                })?;
                if let Some((author, draw, base)) = need {
                    needs.push((author, Turn::new(draw, base + *counter)));
                }
            }
        }
        Ok(needs)
    }

    /// docs/spec/sync/peers.yaml, Closed: every other writer's pending row of `place` goes, for
    /// the session's close takes every other member's frame, a set no row of another member's
    /// stands outside (`lean/Embedded/Snapshot.lean`, `close_upward`), so a record goes from every
    /// field it wrote (`cascade_whole`); the field's known rows fall back below them, so its feed
    /// files them when it brings them. Answers whether any went.
    pub(super) fn fields_drop(
        &self,
        place: &FieldPlace,
        meta: &mut Meta,
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        // docs/spec/sync/reclaim.yaml, Fresh: a retired writer's rows are the store's own, as the
        // current writer's are, and never go with a member's.
        let own = self.replica_writers()?;
        let mut held = self.driver.keys(&mut |keys| keys.field_held_all(at))?;
        held.retain(|(writer, _, _)| !own.contains(writer));
        let mut fallen: FxHashMap<Writer, u64> = FxHashMap::default();
        for (writer, counter, ordinal) in held {
            let logged = self
                .driver
                .keys(&mut |keys| keys.field_row_read(at, ordinal))?;
            let Some(Logged::Held(row)) = logged else {
                return Err(corrupt("a held row's entry names no held row"));
            };
            let below = row.frontier.get(&writer);
            fallen
                .entry(writer)
                .and_modify(|lowest| *lowest = (*lowest).min(below))
                .or_insert(below);
            self.driver.keys(&mut |keys| {
                keys.field_row_delete(at, ordinal)?;
                keys.session_ask_delete(at, &writer, counter)?;
                keys.session_unasked_delete(at, &writer, counter)?;
                keys.field_own_delete(at, &writer, counter)
            })?;
            self.fields_heard(writer, counter)?;
        }
        if fallen.is_empty() {
            return Ok(false);
        }
        for (writer, below) in fallen {
            meta.fall(writer, below);
        }
        let key = self.fields_key(place)?;
        self.store().fields.lock().folds.remove(&key);
        self.fields_unreplaced(place)?;
        Ok(true)
    }

    /// docs/spec/fields/log.yaml, Spent: a verdict named `frame`'s record rejected, so each of its
    /// rows the member holds pending is asked of the deployment's log.
    pub(in crate::store) fn fields_rejected(&self, frame: &Frame) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        for field in &frame.fields {
            let row = Row::decode(&field.row).map_err(|_| corrupt("a frame's field row"))?;
            let place = (
                field.table.clone(),
                field.row_id.clone(),
                field.field.clone(),
            );
            self.driver.keys(&mut |keys| {
                let at = at_place(&identity, &place);
                if keys.field_own_read(at, &row.writer, row.counter)?.is_some() {
                    keys.session_ask_write(at, &row.writer, row.counter)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Spent: a link opened, or an author left the link set, so each
    /// row of another member this member holds unanswered is asked of the deployment's log, for a
    /// verdict on its record may have gone round while this member was away, or may now reach it
    /// from the deployment alone; a row the log holds or will hold answers nothing until its feed
    /// does. A row stays asked until its answer, so an ask takes only the rows filed since the
    /// last one.
    pub(in crate::store) fn fields_reasked(&self) -> Result<usize, StorageError> {
        let identity = self.fields_identity();
        self.driver.keys(&mut |keys| {
            let unasked = keys.session_unasked_take(&identity)?;
            for (place, writer, counter) in &unasked {
                let at = at_place(&identity, place);
                if keys.field_own_read(at, writer, *counter)?.is_some() {
                    keys.session_ask_write(at, writer, *counter)?;
                }
            }
            Ok(unasked.len())
        })
    }

    /// The rows asked of the deployment's log, at most `limit`: each goes at its answer.
    pub(in crate::store) fn fields_asking(&self, limit: usize) -> Result<Vec<Asked>, StorageError> {
        let identity = self.fields_identity();
        let asks = self.driver.keys(&mut |keys| keys.session_asks(&identity))?;
        Ok(asks
            .into_iter()
            .take(limit)
            .map(|(place, writer, counter)| Asked {
                field: crate::reference(&place.0, &place.1, &place.2),
                writer: value::Hex::encode(&writer.0),
                counter,
                place,
                dot: writer,
            })
            .collect())
    }

    /// docs/spec/fields/log.yaml, Spent: the deployment decided the record of each of `rows`
    /// without logging its row, on the snapshot that moved both, so each still held pending is
    /// answered refused, as a feed's refusal answers it, and its field renders.
    pub(in crate::store) fn fields_unlogged(
        &self,
        rows: &[Asked],
        flipped: &mut Vec<RetainedRevision>,
    ) -> Result<Vec<CommitResult>, StorageError> {
        let identity = self.fields_identity();
        let own = self.fields_replica()?.writer;
        let mut committed = Vec::new();
        for asked in rows {
            let at = at_place(&identity, &asked.place);
            let Some(ordinal) = self
                .driver
                .keys(&mut |keys| keys.field_own_read(at, &asked.dot, asked.counter))?
            else {
                continue;
            };
            let Some(mut meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? else {
                continue;
            };
            let Some(Logged::Held(mine)) = self
                .driver
                .keys(&mut |keys| keys.field_row_read(at, ordinal))?
            else {
                return Err(corrupt("a held row's entry names no held row"));
            };
            let kind = self.fields_kind(&asked.place.0, &asked.place.2)?;
            let deferred = self
                .driver
                .keys(&mut |keys| keys.field_deferred_read(at, &asked.dot, asked.counter))?;
            let after = meta.after(own, &mine);
            let (listed, kept) = self.fields_answered(
                &asked.place,
                &kind,
                ordinal,
                (&mine, after),
                Some(crate::types::Rejection::Rejected),
                deferred.as_ref(),
            )?;
            // docs/spec/fields/log.yaml, Spent: the log never holds the row, so the field falls
            // below it as a dropped frame's does (docs/spec/sync/peers.yaml, Closed).
            meta.unlog(asked.dot, asked.counter, mine.frontier.get(&asked.dot));
            self.fields_unstood(at, &mut meta, (&asked.dot, asked.counter))?;
            self.fields_unretire(at, own, &mut meta)?;
            self.driver
                .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
            committed.extend(listed);
            flipped.extend(kept);
            self.fields_respent(&asked.place, (asked.dot, asked.counter), &mut committed)?;
            if meta.landed {
                committed.extend(self.fields_render(&asked.place, &kind)?);
            }
        }
        Ok(committed)
    }

    /// docs/spec/fields/log.yaml, Spent: the frames whose row of `place` waits on the row `spent`,
    /// which the log never holds, tried again, so each waits on its own row's answer instead
    /// ([`Txn::fields_judge`]).
    fn fields_respent(
        &self,
        place: &FieldPlace,
        spent: Dot,
        committed: &mut Vec<CommitResult>,
    ) -> Result<(), StorageError> {
        if self.session_member()?.is_none() {
            return Ok(());
        }
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let frames = self
            .driver
            .keys(&mut |keys| keys.session_wake(at, Some(spent)))?;
        if frames.is_empty() {
            return Ok(());
        }
        let mut woken = Woken::default();
        woken.parts.extend(
            frames
                .into_iter()
                .map(|frame| (frame, (place.0.clone(), place.1.clone()))),
        );
        self.fields_woken(&mut woken)?;
        self.fields_handed(&mut woken);
        committed.append(&mut woken.commits);
        for row in rows_of(&woken.moved, Some((&place.0, &place.1))) {
            for (_, mut rendered) in self.fields_row((&row.0, &row.1), Vec::new())? {
                committed.append(&mut rendered);
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Lowered: before another writer's held rows of `place` leave the
    /// fold unanswered as written, each of `low` the least counter of a writer's that leaves, a
    /// retired own writer's among them, every own row, of the current writer or a retired one,
    /// standing on one has its queued push's row lowered below every other writer's held rows, to
    /// the highest row of that writer the log holds ([`Meta::below`]), with the argument its write
    /// took as the field's whole value as that view renders it. Where `held`, the fold being
    /// rebuilt from the log, the held row is lowered too, so it stands on no row that went.
    pub(super) fn fields_lowered(
        &self,
        place: &FieldPlace,
        kind: &Kind,
        low: &FxHashMap<Writer, u64>,
        held: bool,
    ) -> Result<(), StorageError> {
        if self.fields_replica()?.writer.is_none() {
            return Ok(());
        }
        let writers = self.replica_writers()?;
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let lowers = |writer: &Writer, row: &Row| {
            *writer != row.writer && (!writers.contains(writer) || low.contains_key(writer))
        };
        let mut standing = Vec::new();
        for own in &writers {
            for (_, ordinal) in self
                .driver
                .keys(&mut |keys| keys.field_own_after(at, own, 0, usize::MAX))?
            {
                let Some(Logged::Held(row)) = self
                    .driver
                    .keys(&mut |keys| keys.field_row_read(at, ordinal))?
                else {
                    return Err(corrupt("a held row's entry names no held row"));
                };
                if low.iter().any(|(writer, counter)| {
                    lowers(writer, &row) && row.frontier.get(writer) >= *counter
                }) {
                    standing.push((ordinal, row));
                }
            }
        }
        if standing.is_empty() {
            return Ok(());
        }
        let mut falls = FxHashMap::default();
        let records = self.fields_records()?;
        let runtime = self.store().runtime(&place.0)?;
        for (ordinal, row) in standing {
            let mut lowered = Vec::with_capacity(row.frontier.entries().len());
            for (writer, counter) in row.frontier.entries() {
                let fall = if lowers(writer, &row) {
                    self.fields_fall(at, &mut falls, writer)?
                } else {
                    None
                };
                match fall {
                    Some((first, below)) if first <= *counter => {
                        lowered.extend((below > 0).then_some((*writer, below)));
                    }
                    _ => lowered.push((*writer, *counter)),
                }
            }
            let lowered = Row {
                frontier: Frontier::new(lowered),
                ..row.clone()
            };
            if let Some(mut push) = match records.get(&(row.writer, row.counter)) {
                Some(record) => self
                    .queued_push_held(&record.mutation_id)?
                    .map(|push| (record.mutation_id.clone(), push)),
                None => None,
            }
            .filter(|(_, push)| push.counter + 1 == row.counter)
            {
                let mut wrote = false;
                for sent in &mut push.1.fields {
                    if sent.table != place.0
                        || sent.field != place.2
                        || self.fields_row_now(&sent.table, &sent.row_id)? != place.1
                    {
                        continue;
                    }
                    if Row::decode(&sent.row)
                        .map_err(|_| corrupt("a queued field row"))?
                        .frontier
                        != row.frontier
                    {
                        continue;
                    }
                    sent.row = lowered.encode();
                    if sent.argument.is_some() {
                        let mut view = lowered.frontier.clone();
                        view.raise(row.writer, row.counter);
                        let mut value = self
                            .fields_fold(place, kind, &mut |fold| Ok(fold.value(Some(&view))))?
                            .map_err(engine)?;
                        self.localize_ids(&runtime.def, &place.2, &mut value)?;
                        sent.expected = Some(value);
                    }
                    wrote = true;
                }
                if wrote {
                    self.queued_push_held_write(&push.0, &push.1)?;
                }
            }
            if held {
                self.driver.keys(&mut |keys| {
                    keys.field_row_write(at, ordinal, &Logged::Held(lowered.clone()))
                })?;
            }
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Lowered: `writer`'s first row `at` holds pending and the
    /// highest row of the writer below it the log holds, kept in `falls`: the first row's
    /// frontier names the writer's row before it, a field's counters being record dots, and that
    /// row is passed where the log never holds it ([`Meta::below`]).
    fn fields_fall(
        &self,
        at: Place<'_>,
        falls: &mut FxHashMap<Writer, Option<(u64, u64)>>,
        writer: &Writer,
    ) -> Result<Option<(u64, u64)>, StorageError> {
        if let Some(fall) = falls.get(writer) {
            return Ok(*fall);
        }
        let first = self
            .driver
            .keys(&mut |keys| keys.field_own_after(at, writer, 0, 1))?
            .first()
            .copied();
        let fall = match first {
            Some((first, ordinal)) => {
                let (Some(Logged::Held(row)), Some(meta)) = self.driver.keys(&mut |keys| {
                    Ok((keys.field_row_read(at, ordinal)?, keys.field_meta_read(at)?))
                })?
                else {
                    return Err(corrupt("a held row's entry names no held row"));
                };
                Some((first, meta.below(writer, row.frontier.get(writer))))
            }
            None => None,
        };
        falls.insert(*writer, fall);
        Ok(fall)
    }

    /// docs/spec/sync/peers.yaml, Closed: each other member's row `frames` carried that the
    /// member still holds pending goes, every field of its record with it; each own row standing
    /// on one is lowered first (docs/spec/fields/log.yaml, Lowered) and held out of the fold until
    /// its answer.
    pub(in crate::store) fn fields_closed(&self, frames: &[Frame]) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let mut places: FxHashMap<FieldPlace, FxHashSet<(Writer, u64)>> = FxHashMap::default();
        for frame in frames {
            for field in &frame.fields {
                let row = Row::decode(&field.row).map_err(|_| corrupt("a frame's field row"))?;
                places
                    .entry((
                        field.table.clone(),
                        field.row_id.clone(),
                        field.field.clone(),
                    ))
                    .or_default()
                    .insert((row.writer, row.counter));
            }
        }
        for (place, dots) in places {
            let at = at_place(&identity, &place);
            let Some(mut meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? else {
                continue;
            };
            let mut low: FxHashMap<Writer, u64> = FxHashMap::default();
            for (writer, counter) in &dots {
                if self
                    .driver
                    .keys(&mut |keys| keys.field_own_read(at, writer, *counter))?
                    .is_some()
                {
                    low.entry(*writer)
                        .and_modify(|least| *least = (*least).min(*counter))
                        .or_insert(*counter);
                }
            }
            if low.is_empty() {
                continue;
            }
            let kind = self.fields_kind(&place.0, &place.2)?;
            self.fields_lowered(&place, &kind, &low, true)?;
            if self.fields_drop(&place, &mut meta)? {
                self.driver
                    .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
                self.fields_render(&place, &kind)?;
            }
        }
        Ok(())
    }
}

/// The rows `moved` names, each once, but `but`.
fn rows_of(moved: &[FieldPlace], but: Option<(&str, &str)>) -> Vec<(String, String)> {
    let mut seen: FxHashSet<(&str, &str)> = FxHashSet::default();
    moved
        .iter()
        .map(|(table, row, _)| (table.as_str(), row.as_str()))
        .filter(|row| but != Some(*row) && seen.insert(*row))
        .map(|(table, row)| (table.to_owned(), row.to_owned()))
        .collect()
}

fn inserts(frame: &Frame, place: &FieldPlace) -> bool {
    frame
        .inserts
        .iter()
        .any(|insert| insert.table == place.0 && insert.local_id == place.1)
}

/// The first entry of `row`'s frontier the member does not know, its own writer's included
/// (docs/spec/fields/merge.yaml, Ready): a frame's row can arrive before the frame of its
/// writer's last row in the field, which its frontier names.
fn lacked(known: &Frontier, row: &Row) -> Option<(Writer, u64)> {
    row.frontier
        .entries()
        .iter()
        .find(|(writer, counter)| known.get(writer) < *counter)
        .copied()
}

/// docs/spec/sync/peers.yaml, Stamp: `frame`'s author, its draw, and the frames its draw's earlier
/// writers took, which its writer's row `counter` is the frame `base + counter` past.
pub(in crate::store) fn authored(frame: &Frame) -> (u32, u64, u64) {
    (
        frame.author,
        frame.draw,
        frame.counter.saturating_sub(frame.push.saturating_add(1)),
    )
}
