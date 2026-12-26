//! docs/spec/sync/peers.yaml, Offered

use std::collections::{BTreeSet, VecDeque};
use std::ops::Bound;

use rustc_hash::FxHashMap;
use sequence::Writer;
use sequence::fold::{Frontier, Row, Second};

use super::faults::corrupt;
use super::places::at_place;
use crate::error::StorageError;
use crate::fields::{Logged, Meta};
use crate::keyspace::fields::FieldPlace;
use crate::store::Txn;

enum Judged {
    Waits(Wait),
    Known,
    Files(Box<Meta>),
}

/// docs/spec/fields/merge.yaml, Ready
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    Unlanded,
    Dot(Writer, u64),
}

type Dot = (Writer, u64);

#[derive(Clone)]
struct Offer {
    bytes: Vec<u8>,
    inserted: bool,
    wait: Option<Wait>,
}

/// docs/spec/sync/peers.yaml, Offered
#[derive(Default)]
struct Offers {
    rows: FxHashMap<Dot, Offer>,
    unshown: BTreeSet<Dot>,
    landing: BTreeSet<Dot>,
    dots: BTreeSet<(Dot, Dot)>,
}

impl Offers {
    fn keep(&mut self, dot: Dot, offer: Offer) -> Option<Offer> {
        let was = self.leave(dot);
        match offer.wait {
            None => self.unshown.insert(dot),
            Some(Wait::Unlanded) => self.landing.insert(dot),
            Some(Wait::Dot(writer, counter)) => self.dots.insert(((writer, counter), dot)),
        };
        self.rows.insert(dot, offer);
        was
    }

    fn leave(&mut self, dot: Dot) -> Option<Offer> {
        let offer = self.rows.remove(&dot)?;
        match offer.wait {
            None => self.unshown.remove(&dot),
            Some(Wait::Unlanded) => self.landing.remove(&dot),
            Some(Wait::Dot(writer, counter)) => self.dots.remove(&((writer, counter), dot)),
        };
        Some(offer)
    }

    fn waits(&self) -> bool {
        !self.landing.is_empty() || !self.dots.is_empty()
    }

    fn woken(&self, (writer, counter): Dot) -> impl Iterator<Item = Dot> {
        let least = Writer([0; sequence::WRITER]);
        let to = counter.saturating_add(1);
        self.dots
            .range(((writer, 0), (least, 0))..((writer, to), (least, 0)))
            .map(|(_, dot)| *dot)
    }

    fn answered(&self, known: Option<&Frontier>, landed: bool) -> Vec<Dot> {
        let mut answered: Vec<Dot> = if landed {
            self.landing.iter().copied().collect()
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

/// docs/spec/sync/peers.yaml, Offered; docs/spec/storage/durability.md, Cached
#[derive(Default)]
pub(in crate::store) struct Offered {
    offers: FxHashMap<FieldPlace, Offers>,
    undone: Vec<(FieldPlace, Dot, Option<Offer>)>,
}

impl Offered {
    fn keep(&mut self, place: &FieldPlace, dot: Dot, offer: Offer) {
        let was = self
            .offers
            .entry(place.clone())
            .or_default()
            .keep(dot, offer);
        self.undone.push((place.clone(), dot, was));
    }

    fn leave(&mut self, place: &FieldPlace, dot: Dot) -> Option<Offer> {
        let offers = self.offers.get_mut(place)?;
        let offer = offers.leave(dot)?;
        if offers.rows.is_empty() {
            self.offers.remove(place);
        }
        self.undone.push((place.clone(), dot, Some(offer.clone())));
        Some(offer)
    }

    fn take(&mut self, place: &FieldPlace, dots: Vec<Dot>) -> Vec<(Vec<u8>, bool)> {
        dots.into_iter()
            .filter_map(|dot| self.leave(place, dot))
            .map(|offer| (offer.bytes, offer.inserted))
            .collect()
    }

    fn woken(&mut self, place: &FieldPlace, dot: Dot) -> Vec<(Vec<u8>, bool)> {
        let woken = self
            .offers
            .get(place)
            .map_or_default(|offers| offers.woken(dot).collect());
        self.take(place, woken)
    }

    fn shown(&mut self, place: &FieldPlace, inserted: bool) -> Vec<(Vec<u8>, bool)> {
        let unshown = self
            .offers
            .get(place)
            .map_or_default(|offers| offers.unshown.iter().copied().collect());
        self.take(place, unshown)
            .into_iter()
            .map(|(bytes, _)| (bytes, inserted))
            .collect()
    }

    pub(in crate::store) const fn mark(&self) -> usize {
        self.undone.len()
    }

    pub(in crate::store) fn committed(&mut self) {
        self.undone.clear();
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub(in crate::store) fn undo(&mut self, to: usize) {
        for (place, dot, was) in self.undone.drain(to.min(self.undone.len())..).rev() {
            let offers = self.offers.entry(place.clone()).or_default();
            match was {
                Some(offer) => offers.keep(dot, offer),
                None => offers.leave(dot),
            };
            if offers.rows.is_empty() {
                self.offers.remove(&place);
            }
        }
    }
}

pub(in crate::store) type Roomed<'a> = (&'a str, &'a [Vec<u8>], &'a [Vec<u8>]);

impl Txn<'_> {
    /// docs/spec/fields/merge.yaml, Unsettled; docs/spec/fields/log.yaml, Spent; docs/spec/fields/disclosure.yaml, Absent
    fn fields_judge(
        &self,
        place: &FieldPlace,
        row: &Row,
        inserted: bool,
    ) -> Result<Judged, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let stored = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
        let meta = match stored {
            Some(meta) if meta.landed() => meta,
            None if inserted || self.fields_held_absent(place)? => Meta {
                ground: crate::fields::Ground::Landed,
                ..Meta::default()
            },
            stored => {
                if stored.is_none() {
                    self.store().fields.lock().wanted.insert(place.clone());
                }
                return Ok(Judged::Waits(Wait::Unlanded));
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
            None => Judged::Files(Box::new(meta)),
        })
    }

    /// docs/spec/fields/merge.yaml, Unsettled, Ready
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
        // docs/spec/sync/peers.yaml, Placed
        meta.rendered.get_or_insert_with(|| meta.known.clone());
        self.fields_file(
            place,
            &kind,
            meta,
            &Logged::Held(row, Second::Same),
            writer,
            dot,
        )?;
        self.driver
            .keys(&mut |keys| keys.field_meta_write(at, meta))
    }

    /// docs/spec/sync/peers.yaml, Placed, Offered
    pub(in crate::store) fn fields_logged(
        &self,
        (table, row): (&str, &str),
        fields: &[Roomed<'_>],
        inserted: bool,
    ) -> Result<bool, StorageError> {
        let mut filed = false;
        for (field, rows, taken) in fields {
            let place = (table.to_owned(), row.to_owned(), (*field).to_owned());
            filed |= self.fields_left(&place, taken)?;
            let offered = rows.iter().map(|bytes| (bytes.clone(), inserted)).collect();
            filed |= self.fields_offered(&place, offered, Some(inserted))?;
        }
        if !filed {
            return Ok(false);
        }
        let mut moved = false;
        for (_, committed) in self.fields_row((table, row), Vec::new(), None)? {
            moved |= !committed.is_empty();
        }
        self.fields_settled();
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Offered
    pub(in crate::store) fn fields_hidden(
        &self,
        (table, row): (&str, &str),
        fields: &[Roomed<'_>],
    ) -> Result<(), StorageError> {
        for (field, rows, taken) in fields {
            let place = (table.to_owned(), row.to_owned(), (*field).to_owned());
            self.fields_left(&place, taken)?;
            let mut residents = self.store().fields.lock();
            for bytes in *rows {
                let decoded =
                    Row::decode(bytes).map_err(|_| corrupt("a room frame's field row"))?;
                residents.roomed.keep(
                    &place,
                    (decoded.writer, decoded.counter),
                    Offer {
                        bytes: bytes.clone(),
                        inserted: false,
                        wait: None,
                    },
                );
            }
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Offered
    fn fields_offered(
        &self,
        place: &FieldPlace,
        offered: Vec<(Vec<u8>, bool)>,
        shown: Option<bool>,
    ) -> Result<bool, StorageError> {
        let mut work: VecDeque<(Vec<u8>, bool)> = offered.into();
        let waits = {
            let mut residents = self.store().fields.lock();
            if let Some(inserted) = shown {
                work.extend(residents.roomed.shown(place, inserted));
            }
            residents
                .roomed
                .offers
                .get(place)
                .filter(|offers| offers.waits())
                .map(|offers| !offers.landing.is_empty())
        };
        if let Some(unlanded) = waits {
            let identity = self.fields_identity();
            let at = at_place(&identity, place);
            let meta = self.driver.keys(&mut |keys| keys.field_meta_read(at))?;
            let landed = match &meta {
                Some(meta) => meta.landed(),
                None => unlanded && self.fields_held_absent(place)?,
            };
            let mut residents = self.store().fields.lock();
            let known = meta.as_ref().map(|meta| &meta.known);
            let answered = residents
                .roomed
                .offers
                .get(place)
                .map_or_default(|offers| offers.answered(known, landed));
            work.extend(residents.roomed.take(place, answered));
        }
        let mut filed = false;
        while let Some((bytes, inserted)) = work.pop_front() {
            let decoded = Row::decode(&bytes).map_err(|_| corrupt("a room frame's field row"))?;
            let dot = (decoded.writer, decoded.counter);
            match self.fields_judge(place, &decoded, inserted)? {
                Judged::Files(mut meta) => {
                    self.fields_hold(place, &mut meta, decoded)?;
                    filed = true;
                    work.extend(self.store().fields.lock().roomed.woken(place, dot));
                }
                Judged::Waits(wait) => self.store().fields.lock().roomed.keep(
                    place,
                    dot,
                    Offer {
                        bytes,
                        inserted,
                        wait: Some(wait),
                    },
                ),
                Judged::Known => {}
            }
        }
        Ok(filed)
    }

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

    /// docs/spec/sync/peers.yaml, Offered
    pub(super) fn fields_risen(
        &self,
        place: &FieldPlace,
        before: &Frontier,
        meta: &Meta,
    ) -> Result<bool, StorageError> {
        let waits = self
            .store()
            .fields
            .lock()
            .roomed
            .offers
            .get(place)
            .is_some_and(Offers::waits);
        if !waits {
            return Ok(false);
        }
        self.fields_meta_shown(place, before, meta)?;
        self.fields_offered(place, Vec::new(), None)
    }

    fn fields_meta_shown(
        &self,
        place: &FieldPlace,
        before: &Frontier,
        meta: &Meta,
    ) -> Result<(), StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let mut shown = meta.clone();
        if shown.landed() {
            shown.rendered.get_or_insert_with(|| before.clone());
        }
        self.driver
            .keys(&mut |keys| keys.field_meta_write(at, &shown))
    }

    /// docs/spec/fields/log.yaml, Spent; docs/spec/sync/peers.yaml, Offered
    fn fields_left(&self, place: &FieldPlace, taken: &[Vec<u8>]) -> Result<bool, StorageError> {
        let mut left = false;
        for bytes in taken {
            let row = Row::decode(bytes).map_err(|_| corrupt("a room frame's field row"))?;
            let dot = (row.writer, row.counter);
            self.store().fields.lock().roomed.leave(place, dot);
            left |= self.fields_withdrawn(place, dot)?;
        }
        Ok(left)
    }

    /// docs/spec/fields/log.yaml, Spent
    fn fields_withdrawn(
        &self,
        place: &FieldPlace,
        (writer, counter): (Writer, u64),
    ) -> Result<bool, StorageError> {
        let identity = self.fields_identity();
        let at = at_place(&identity, place);
        let (Some(ordinal), Some(mut meta)) = self.driver.keys(&mut |keys| {
            Ok((
                keys.field_own_read(at, &writer, counter)?,
                keys.field_meta_read(at)?,
            ))
        })?
        else {
            return Ok(false);
        };
        let Some(Logged::Held(mine, _)) = self
            .driver
            .keys(&mut |keys| keys.field_row_read(at, ordinal))?
        else {
            return Err(corrupt("a held row's entry names no held row"));
        };
        let kind = self.fields_kind(&place.0, &place.2)?;
        let own = self.fields_replica()?.writer;
        let after = meta.after(own, &mine);
        let below = mine.frontier.get(&writer);
        self.fields_answered(
            place,
            &kind,
            ordinal,
            (mine, after),
            Some(crate::types::Rejection::Rejected),
            None,
        )?;
        // docs/spec/sync/peers.yaml, Placed
        meta.rendered.get_or_insert_with(|| meta.known.clone());
        // docs/spec/fields/log.yaml, Spent; docs/spec/sync/peers.yaml, Scope
        meta.unlog(writer, counter, below);
        self.fields_unstood(at, &mut meta, (&writer, counter))?;
        self.driver
            .keys(&mut |keys| keys.field_meta_write(at, &meta))?;
        Ok(true)
    }
}

/// docs/spec/fields/merge.yaml, Ready
fn lacked(known: &Frontier, row: &Row) -> Option<(Writer, u64)> {
    row.frontier
        .entries()
        .iter()
        .find(|(writer, counter)| known.get(writer) < *counter)
        .copied()
}
