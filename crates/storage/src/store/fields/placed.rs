//! Another member's field-log rows, carried by its frames (docs/spec/sync/peers.yaml, Placed):
//! each is filed as a pending row of its writer once every row its frontier names is known, or
//! waits on the one it lacks, and the arrival of that row wakes it alone.

use std::collections::VecDeque;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Writer;
use sequence::fold::{Frontier, Row};

use super::{at_place, corrupt};
use crate::error::StorageError;
use crate::fields::{Logged, Meta};
use crate::keyspace::fields::FieldPlace;
use crate::keyspace::session::Wait;
use crate::push::Frame;
use crate::store::Txn;
use crate::store::session::Placed;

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

impl Txn<'_> {
    /// docs/spec/sync/peers.yaml, Placed: files the field rows of `frames`, which this placement
    /// placed, and renders each field it moved once.
    pub(in crate::store) fn fields_place(
        &self,
        frames: &[&Frame],
        placed: &mut Placed,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let mut moved: Vec<FieldPlace> = Vec::new();
        for frame in frames {
            for field in &frame.fields {
                let place = (
                    field.table.clone(),
                    field.row_id.clone(),
                    field.field.clone(),
                );
                let inserted = inserts(frame, &place);
                match self.fields_offer(
                    &place,
                    (frame.author, frame.counter),
                    &field.row,
                    inserted,
                )? {
                    Offered::Filed { writer, started } => {
                        self.driver.keys(&mut |keys| {
                            keys.session_author_write(&identity, &writer, frame.author)
                        })?;
                        placed.fields += 1;
                        placed.fields += self.fields_wake(&place, vec![writer], started)?;
                        if !moved.contains(&place) {
                            moved.push(place);
                        }
                    }
                    Offered::Waits => placed.waits += 1,
                    Offered::Known => {}
                }
            }
        }
        for place in moved {
            let kind = self.fields_kind(&place.0, &place.2)?;
            if !self
                .fields_render(&place, &kind, &mut placed.flipped)?
                .is_empty()
            {
                placed.rendered.push((place.0, place.1));
            }
        }
        self.fields_settled();
        Ok(())
    }

    /// One frame's row of `place`, from `(author, counter)`: filed as its writer's pending row,
    /// as an own pending row is (docs/spec/fields/merge.yaml, Pending), once every entry of its
    /// frontier is known, its own writer's among them (Ready); else waiting on the first it
    /// lacks. A field the member has not landed waits for its landing, unless the frame inserts
    /// its row or the member's row holds none of it (docs/spec/fields/disclosure.yaml, Absent);
    /// one it does not follow it follows from here on, as a write waiting on it does.
    fn fields_offer(
        &self,
        place: &FieldPlace,
        (author, counter): (u32, u64),
        bytes: &[u8],
        inserted: bool,
    ) -> Result<Offered, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let row = Row::decode(bytes).map_err(|_| corrupt("a frame's field row"))?;
        let stored = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
        let started = stored.is_none();
        let mut meta = match stored {
            Some(meta) if meta.landed => meta,
            None if inserted || self.fields_held_absent(place)? => Meta {
                landed: true,
                ..Meta::default()
            },
            stored => {
                if stored.is_none() {
                    self.store().fields.lock().wanted.insert(place.clone());
                }
                return self.fields_waits(place, Wait::Landing, (author, counter));
            }
        };
        let (writer, dot) = (row.writer, row.counter);
        let held = self
            .driver
            .keys(&mut |keys| keys.field_own_read(at, &writer, dot))?;
        if meta.known.get(&writer) >= dot || held.is_some() {
            return Ok(Offered::Known);
        }
        if let Some((by, at_counter)) = lacked(&meta.known, &row) {
            return self.fields_waits(place, Wait::Dot(by, at_counter), (author, counter));
        }
        let kind = self.fields_kind(&place.0, &place.2)?;
        self.fields_file(place, &kind, &mut meta, &Logged::Held(row), writer, dot)?;
        self.driver
            .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
        Ok(Offered::Filed { writer, started })
    }

    fn fields_waits(
        &self,
        place: &FieldPlace,
        wait: Wait,
        (author, counter): (u32, u64),
    ) -> Result<Offered, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        self.driver
            .keys(&mut |keys| keys.session_wait_write(at, wait, author, counter))?;
        Ok(Offered::Waits)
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

    /// Files each frame row of `place` that waited on what moved: its landing, or a dot of one
    /// of `writers` it now knows. A row filed wakes the rows waiting on it in turn; one that
    /// still lacks a row waits again on that one. Answers how many it filed.
    pub(super) fn fields_wake(
        &self,
        place: &FieldPlace,
        mut writers: Vec<Writer>,
        landing: bool,
    ) -> Result<usize, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let mut queue: VecDeque<(u32, u64)> = VecDeque::new();
        if landing {
            queue.extend(self.driver.keys(&mut |keys| keys.session_wake(at, None))?);
        }
        let mut filed = 0;
        loop {
            let Some((author, counter)) = queue.pop_front() else {
                let Some(writer) = writers.pop() else {
                    return Ok(filed);
                };
                let known = self
                    .driver
                    .keys(&mut |keys| keys.field_meta_read(at))?
                    .map_or_default(|meta| meta.known.get(&writer));
                queue.extend(
                    self.driver
                        .keys(&mut |keys| keys.session_wake(at, Some((writer, known))))?,
                );
                continue;
            };
            #[cfg(feature = "bench")]
            self.store()
                .woken
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Some(frame) = self
                .driver
                .keys(&mut |keys| keys.session_frame(&identity, author, counter))?
            else {
                continue;
            };
            let Some(field) = frame.fields.iter().find(|field| {
                field.table == place.0 && field.row_id == place.1 && field.field == place.2
            }) else {
                continue;
            };
            let inserted = inserts(&frame, place);
            if let Offered::Filed { writer, started } =
                self.fields_offer(place, (author, counter), &field.row, inserted)?
            {
                self.driver
                    .keys(&mut |keys| keys.session_author_write(&identity, &writer, author))?;
                filed += 1;
                writers.push(writer);
                if started {
                    queue.extend(self.driver.keys(&mut |keys| keys.session_wake(at, None))?);
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Placed: a feed moved `place` from `before` to `meta`, landing it
    /// where `landing`; the frame rows waiting on what it brought are filed. Answers whether any
    /// was, `meta` then written and read again by the caller.
    pub(super) fn fields_risen(
        &self,
        place: &FieldPlace,
        before: &Frontier,
        meta: &Meta,
        landing: bool,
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
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        self.driver
            .keys(&mut |keys| keys.field_meta_write(at, meta))?;
        Ok(self.fields_wake(place, risen, landing)? > 0)
    }

    /// The other members' rows this member placed that its record's field row stands on, each
    /// named by its author's frame (docs/spec/sync/peers.yaml, Return): a frontier entry naming
    /// a row the member still holds pending, of a writer whose frames carried it.
    pub(in crate::store) fn fields_needs(
        &self,
        fields: &[crate::push::FieldRow],
    ) -> Result<Vec<(u32, u64)>, StorageError> {
        let identity = self.fields_identity();
        let Some(own) = self.fields_replica()?.writer else {
            return Ok(Vec::new());
        };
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
                if *writer == own {
                    continue;
                }
                let need = self.driver.keys(&mut |keys| {
                    if keys.field_own_read(at, writer, *counter)?.is_none() {
                        return Ok(None);
                    }
                    keys.session_author(&identity, writer)
                })?;
                if let Some(author) = need {
                    needs.push((author, *counter));
                }
            }
        }
        Ok(needs)
    }

    /// docs/spec/sync/peers.yaml, Closed: every other writer's pending row of `place` that
    /// `dropped` names goes, with each pending row standing on one that goes, and the field's
    /// known rows fall back below them, so its feed files them when it brings them. Answers
    /// whether any went.
    pub(super) fn fields_drop(
        &self,
        place: &FieldPlace,
        meta: &mut Meta,
        dropped: &dyn Fn(&Writer, u64) -> bool,
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let own = self.fields_replica()?.writer;
        let mut held = self.driver.keys(&mut |keys| keys.field_held_all(at))?;
        held.retain(|(writer, _, _)| Some(*writer) != own);
        held.sort_unstable_by_key(|(_, _, ordinal)| *ordinal);
        let mut low: FxHashMap<Writer, u64> = FxHashMap::default();
        let mut fallen: FxHashMap<Writer, u64> = FxHashMap::default();
        for (writer, counter, ordinal) in held {
            let logged = self
                .driver
                .keys(&mut |keys| keys.field_row_read(at, ordinal))?;
            let Some(Logged::Held(row)) = logged else {
                return Err(corrupt("a held row's entry names no held row"));
            };
            let stands = row
                .frontier
                .entries()
                .iter()
                .any(|(by, at_counter)| low.get(by).is_some_and(|low| at_counter >= low));
            if !(stands || dropped(&writer, counter)) {
                continue;
            }
            low.entry(writer).or_insert(counter);
            let below = row.frontier.get(&writer);
            fallen
                .entry(writer)
                .and_modify(|lowest| *lowest = (*lowest).min(below))
                .or_insert(below);
            self.driver.keys(&mut |keys| {
                keys.field_row_delete(at, ordinal)?;
                keys.field_own_delete(at, &writer, counter)
            })?;
        }
        if fallen.is_empty() {
            return Ok(false);
        }
        meta.known = Frontier::new(
            meta.known
                .entries()
                .iter()
                .map(|(writer, counter)| (*writer, fallen.get(writer).copied().unwrap_or(*counter)))
                .filter(|(_, counter)| *counter > 0)
                .collect(),
        );
        let key = self.fields_key(place)?;
        self.store().fields.lock().folds.remove(&key);
        self.fields_unreplaced(place)?;
        Ok(true)
    }

    /// docs/spec/sync/peers.yaml, Closed: the answer to this member's own last pending row of
    /// `place` ends each other writer's row it stood on that the answered row does not, which
    /// the deployment compiled the row without.
    pub(super) fn fields_unkept(
        &self,
        place: &FieldPlace,
        meta: &mut Meta,
        (stood, answered): (&Frontier, &Frontier),
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let Some(own) = self.fields_replica()?.writer else {
            return Ok(false);
        };
        let pending = self
            .driver
            .keys(&mut |keys| keys.field_own_after(at, &own, 0, 1))?;
        if !pending.is_empty() {
            return Ok(false);
        }
        self.fields_drop(place, meta, &|writer, counter| {
            stood.get(writer) >= counter && answered.get(writer) < counter
        })
    }

    /// docs/spec/sync/peers.yaml, Closed: each other member's row `frames` carried that the
    /// member still holds pending goes, unless this member's own last pending row of its field
    /// stands on it; then it goes at that row's answer ([`Self::fields_unkept`]).
    pub(in crate::store) fn fields_closed(&self, frames: &[Frame]) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let own = self.fields_replica()?.writer;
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
        let mut flipped = Vec::new();
        for (place, dots) in places {
            let at = at_place(&identity, &place);
            let Some(mut meta) = self.driver.keys(&mut |keys| keys.field_meta_read(at))? else {
                continue;
            };
            let last = match &own {
                Some(own) => self
                    .driver
                    .keys(&mut |keys| keys.field_own_after(at, own, 0, usize::MAX))?
                    .last()
                    .copied(),
                None => None,
            };
            let stood = match last {
                Some((_, ordinal)) => match self
                    .driver
                    .keys(&mut |keys| keys.field_row_read(at, ordinal))?
                {
                    Some(Logged::Held(row)) => row.frontier,
                    _ => return Err(corrupt("a held row's entry names no held row")),
                },
                None => Frontier::default(),
            };
            let dropped = self.fields_drop(&place, &mut meta, &|writer, counter| {
                dots.contains(&(*writer, counter)) && stood.get(writer) < counter
            })?;
            if dropped {
                self.driver
                    .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
                let kind = self.fields_kind(&place.0, &place.2)?;
                self.fields_render(&place, &kind, &mut flipped)?;
            }
        }
        Ok(())
    }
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
