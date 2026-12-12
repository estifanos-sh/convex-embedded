//! The held field as its store keeps it (wmint2.md C4): the head's chunks under their router and
//! maps, each pending record's row (its anchors and chars while unsent, its minted row once a
//! call keyed it), the writer's counter and index. Opening it places the head, then the minted
//! rows by key, then the unsent records in counter order after their anchors: the order the live
//! view held.

use sequence::Writer;
use sequence::chunk::ChosenSet;
use sequence::chunk::codec::{self, Chunk, Names};
use sequence::chunk::key::Run;
use sequence::chunk::map::Maps;
use sequence::chunk::op::{Op, Row};
use sequence::chunk::router::Router;
use sequence::chunk::text::{Seg, Span, Text};
use value::{Reader, Refusal, Writer as Bytes};

use super::owners::Owners;
use super::record::{
    Anchor, Delete, Emptied, Insert, Mutation, Pair, Phase, Record, Stage, Target, Version,
};
use super::view::{Cell, Handle, State, inc_of, lost};
use super::{Arrived, Chars};
use crate::error::StorageError;

/// A pending record as its row holds it: its anchors and chars while unsent, its row once
/// minted.
#[derive(Clone, Debug)]
pub struct Kept {
    pub counter: i64,
    pub mutation: Mutation,
    /// Whether its call emptied the field, by a write of the kind's empty value or a removal
    /// (docs/spec/fields/log.yaml, Removed).
    pub emptied: Emptied,
    pub inserts: Vec<(Anchor, String)>,
    pub deletes: Vec<Target>,
    pub minted: Option<Minted>,
    /// The chars of its minted row a folded delete took from the view before the row's own
    /// answer came: its insert was refused (commit order), the answer not yet landed.
    pub gone: Vec<u32>,
    /// The landing sequence its commit took.
    pub sequence: u64,
    /// docs/spec/mutations/revisions.yaml, Shown: its image, once a record before it left the
    /// view.
    pub image: Option<String>,
}

/// A kept record's minted row, sent again byte for byte after a crash past the call's fence.
#[derive(Clone, Debug)]
pub struct Minted {
    pub row: Vec<Op>,
    /// The writer its row was minted under.
    pub writer: Option<Writer>,
    /// The pair its row keyed against.
    pub pair: Pair,
    /// docs/spec/fields/log.yaml, Prepared
    pub retracted: bool,
}

/// docs/spec/mutations/revisions.yaml, Shown: a landing kept while a record written before it is
/// pending, by the keys the view's handles stood for, so an open places it again: the runs of
/// cells it placed, and the runs it took out of the head with their chars, which an open places
/// back as gaps by their keys.
#[derive(Clone, Debug)]
pub struct Remnant {
    pub sequence: u64,
    pub placed: Vec<Span>,
    pub removed: Vec<(Span, String)>,
}

#[derive(Clone, Debug)]
pub struct Saved {
    pub router: Router,
    pub chunks: Vec<Chunk>,
    pub maps: Maps,
    pub records: Vec<Kept>,
    pub offs: i64,
    pub counter: i64,
    pub own: Option<u32>,
    pub owners: Owners,
    pub raw: Option<value::Value>,
    /// The digest of the value the head was seeded from ([`Chars::origin`]).
    pub origin: Option<u128>,
    /// docs/spec/fields/log.yaml, Reseeded
    pub control: Option<Version>,
    pub sequence: u64,
    /// docs/spec/fields/base.yaml, Restart
    pub token: u64,
    /// docs/spec/fields/base.yaml, Restart
    pub shown: Option<u64>,
    pub landings: Vec<Remnant>,
}

impl Chars {
    /// The anchor an insert's first char follows, as that cell stands.
    fn anchor(&self, after: Option<Handle>) -> Result<Anchor, StorageError> {
        let Some(handle) = after else {
            return Ok(Anchor::Start);
        };
        Ok(match self.cell(handle)?.0 {
            Cell::Keyed { run, off } => Anchor::Key(run, off),
            Cell::Local { record, index } => Anchor::Local(record, index),
        })
    }

    /// The cells a delete names as they stand; a cell the head no longer holds is none.
    fn targets(&self, delete: &Delete, out: &mut Vec<Target>) -> Result<(), StorageError> {
        for k in 0..delete.len {
            let handle = delete.handle + k;
            let Ok((piece, _)) = self.view.piece(handle) else {
                continue;
            };
            let gap = piece.state() == State::Gap;
            match self.cell(handle)?.0 {
                Cell::Keyed { .. } if gap => {}
                Cell::Keyed { run, off } => {
                    if let Some(Target::Key(last, from, len)) = out.last_mut()
                        && *last == run
                        && *from + i64::try_from(*len).unwrap_or(0) == off
                    {
                        *len += 1;
                        continue;
                    }
                    out.push(Target::Key(run, off, 1));
                }
                Cell::Local { record, index } => {
                    out.push(Target::Local(record, index, 1));
                }
            }
        }
        Ok(())
    }

    /// The pending record `counter`'s row.
    pub fn kept(&self, counter: i64, record: &Record) -> Result<Kept, StorageError> {
        let mut inserts = Vec::with_capacity(record.inserts().len());
        if record.stage.phase() == Phase::Local {
            for insert in record.inserts() {
                inserts.push((
                    self.anchor(insert.after())?,
                    self.view.text(insert.handle, insert.len),
                ));
            }
        }
        let mut gone = Vec::new();
        if record.stage.phase() != Phase::Local {
            for (index, insert) in record.indexed() {
                for k in 0..insert.len {
                    let shown = self
                        .view
                        .piece(insert.handle + k)
                        .is_ok_and(|(piece, _)| piece.state() != State::Gap);
                    if !shown {
                        gone.push(index + k);
                    }
                }
            }
        }
        let mut deletes = Vec::new();
        for delete in record.deletes() {
            self.targets(delete, &mut deletes)?;
        }
        Ok(Kept {
            counter,
            mutation: record.mutation().clone(),
            emptied: record.emptied,
            inserts,
            deletes,
            minted: (record.stage.phase() != Phase::Local).then(|| Minted {
                row: record.row().to_vec(),
                writer: record.writer(),
                pair: record.pair(),
                retracted: record.stage.retracted(),
            }),
            gone,
            sequence: record.sequence,
            image: self.images.get(&counter).cloned(),
        })
    }

    /// The keyed runs of the `cells` that stand in the view, each with its chars when `chars`.
    fn keyed(&self, cells: &[(Handle, u32)], chars: bool, out: &mut Vec<(Span, String)>) {
        for (first, len) in cells {
            let mut handle = *first;
            let end = first + len;
            while handle < end {
                let Ok((piece, item)) = self.view.piece(handle) else {
                    handle += 1;
                    continue;
                };
                let n = (piece.len - item).min(end - handle);
                if let Some((run, off)) = self.view.key(piece) {
                    let off = off + i64::from(item);
                    let text = if chars {
                        self.view.text(handle, n)
                    } else {
                        String::new()
                    };
                    match out.last_mut() {
                        Some((span, held))
                            if span.run == *run
                                && span.off + i64::try_from(span.len).unwrap_or(i64::MAX)
                                    == off =>
                        {
                            span.len += n as usize;
                            held.push_str(&text);
                        }
                        _ => out.push((
                            Span {
                                run: Run::clone(run),
                                off,
                                len: n as usize,
                            },
                            text,
                        )),
                    }
                }
                handle += n;
            }
        }
    }

    /// The landing kept at `sequence` as its store holds it.
    pub(super) fn landing(&self, sequence: u64, arrived: &Arrived) -> Remnant {
        let mut placed = Vec::new();
        self.keyed(&arrived.placed, false, &mut placed);
        let mut removed = Vec::new();
        self.keyed(&arrived.hid, true, &mut removed);
        Remnant {
            sequence,
            placed: placed.into_iter().map(|(span, _)| span).collect(),
            removed,
        }
    }

    /// Each run the landings kept in its store took out back as gaps holding their chars, hidden
    /// once, before the unsent records are placed, so a record that took out a char a landing took
    /// out too hides it again, as the live field did.
    fn gaps(&mut self, landings: &[Remnant]) -> Result<(), StorageError> {
        for landing in landings {
            for (span, text) in &landing.removed {
                let mut chars = text.chars();
                for piece in self.current_of(span)? {
                    let part: String = chars.by_ref().take(piece.len).collect();
                    let mut cells = Vec::new();
                    let seg = Seg::new(Run::clone(&piece.run), piece.off, part.clone());
                    self.view.place_into(&seg, State::Gap, &mut cells)?;
                    let mut part = part.chars();
                    for (first, len) in cells {
                        let shown: Vec<char> = part.by_ref().take(len as usize).collect();
                        if self.view.piece(first)?.0.state() != State::Gap {
                            continue;
                        }
                        self.view.change(first, len as usize, &mut |cell| {
                            let from = (cell.first - first) as usize;
                            let text: String =
                                shown.iter().skip(from).take(cell.len as usize).collect();
                            cell.set_text(&text);
                            cell.hidden = cell.hidden.max(1);
                        })?;
                        for handle in first..first + len {
                            self.dead.first(handle, (landing.sequence, None));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The landings kept in its store placed again, their gaps already back: each landing's placed
    /// and taken-out cells by their keys as they stand now, and each past the state its document
    /// shows retained, its placed cells unseen by a base at that state
    /// (docs/spec/fields/base.yaml, Restart).
    fn arrive(&mut self, landings: &[Remnant]) -> Result<(), StorageError> {
        for landing in landings {
            let mut arrived = Arrived::default();
            for (spans, cells) in [
                (
                    landing.placed.iter().collect::<Vec<_>>(),
                    &mut arrived.placed,
                ),
                (
                    landing.removed.iter().map(|(span, _)| span).collect(),
                    &mut arrived.hid,
                ),
            ] {
                for span in spans {
                    for piece in self.current_of(span)? {
                        let mut k = 0;
                        while k < piece.len {
                            let off = piece.off + i64::try_from(k).map_err(|_| lost("length"))?;
                            let Some(keyed) = self.view.held(&piece.run, off)? else {
                                k += 1;
                                continue;
                            };
                            let rest = usize::try_from(keyed.rest).map_err(|_| lost("length"))?;
                            let run = (piece.len - k).min(rest + 1);
                            let n = u32::try_from(run).map_err(|_| lost("length"))?;
                            match cells.last_mut() {
                                Some((first, len)) if *first + *len == keyed.handle => *len += n,
                                _ => cells.push((keyed.handle, n)),
                            }
                            k += run;
                        }
                    }
                }
            }
            if self.shown_at.is_some_and(|shown| landing.sequence > shown) {
                self.retained
                    .entry(landing.sequence)
                    .or_default()
                    .inserted
                    .extend(arrived.placed.iter().copied());
            }
            self.arrived.insert(landing.sequence, arrived);
        }
        Ok(())
    }

    /// The bytes of a pending record's row (`kept = zig(counter) lp(mutation id) u64(time bits)
    /// bool(removed) uv(inserts) (anchor lp(text))* uv(deletes) target* opt(lp(row) opt(writer) pair) uv(gone)
    /// u32* u64(sequence) opt(lp(image))`, a `pair` being `opt(u64 u64)` for its control's version, then for its row's, then
    /// `opt(raw 16)` for its seed's digest).
    pub fn encode(&self, counter: i64, record: &Record) -> Result<Vec<u8>, StorageError> {
        self.kept(counter, record)?.encode()
    }

    /// The field as its store would hold it now.
    pub fn save(&self) -> Result<Saved, StorageError> {
        let mut chunks: Vec<Chunk> = Vec::new();
        for piece in self.view.pieces() {
            let (Some((run, off)), State::Head) = (self.view.key(piece), piece.state()) else {
                continue;
            };
            let inc = inc_of(run)?;
            let seg = Seg::new(Run::clone(run), off, piece.text().to_owned());
            match chunks.last_mut() {
                Some(chunk) if chunk.inc == inc => chunk.text.segs.push(seg),
                _ => chunks.push(Chunk::new(inc, Text::new(vec![seg]))),
            }
        }
        let mut records = Vec::with_capacity(self.records.len());
        for (counter, record) in self.records.iter() {
            records.push(self.kept(counter, record)?);
        }
        Ok(Saved {
            router: self.view.router.clone(),
            chunks,
            maps: self.maps.clone(),
            records,
            offs: self.offs,
            counter: self.counter,
            own: self.own,
            owners: self.owners.clone(),
            raw: self.raw.as_deref().cloned(),
            origin: self.origin,
            control: self.control,
            sequence: self.sequence,
            token: self.token,
            shown: self.shown_at,
            landings: self
                .arrived
                .iter()
                .map(|(sequence, arrived)| self.landing(*sequence, arrived))
                .collect(),
        })
    }

    fn current_of(&self, span: &Span) -> Result<Vec<Span>, StorageError> {
        let span = Span {
            run: self.named(&span.run),
            off: span.off,
            len: span.len,
        };
        self.maps
            .current(&span, u32::MAX, &mut ChosenSet::default())
            .map_err(crate::fields::engine)
    }

    /// The field its store held: the head, the minted rows by key, then the unsent records after
    /// their anchors, in counter order.
    pub fn open(saved: &Saved) -> Result<Self, StorageError> {
        let mut field = Self::install(saved.router.clone(), &saved.chunks, saved.maps.clone())?;
        field.offs = saved.offs;
        field.counter = saved.counter;
        field.own = saved.own;
        field.owners.clone_from(&saved.owners);
        field.tie = saved.owners.writer.map_or_default(|writer| writer.tie());
        field.raw = saved.raw.clone().map(Box::new);
        field.origin = saved.origin;
        field.control = saved.control;
        field.gaps(&saved.landings)?;
        for kept in &saved.records {
            let mut record = Record::new(kept.mutation.clone());
            record.emptied = kept.emptied;
            record.sequence = kept.sequence;
            if let Some(minted) = &kept.minted {
                field.place_row(&mut record, &minted.row)?;
                record.stage =
                    Stage::kept(minted.retracted, true).ok_or_else(|| lost("kept stage"))?;
                let carried = record.carried();
                carried.row.clone_from(&minted.row);
                carried.writer = minted.writer;
                carried.pair = minted.pair;
                for index in &kept.gone {
                    let handle = record.handle(*index).ok_or_else(|| lost("gone char"))?;
                    field.view.remove(handle, 1)?;
                }
            } else {
                field.view.room(
                    kept.inserts
                        .iter()
                        .map(|(_, text)| text.chars().count())
                        .sum(),
                )?;
                for (anchor, text) in &kept.inserts {
                    let after = field.after(anchor)?;
                    let items = match after {
                        None => 0,
                        Some(handle) => field.view.locate(handle)? + 1,
                    };
                    let handle = field.view.place_local(items, text)?;
                    record.push_insert(Insert::new(
                        after,
                        u32::try_from(text.chars().count()).map_err(|_| lost("length"))?,
                        handle,
                    ));
                }
            }
            for target in &kept.deletes {
                field.hide(&mut record, target)?;
            }
            field.unsaved.named(kept);
            if let Some(image) = &kept.image {
                field.images.insert(kept.counter, image.clone());
            }
            field.records.push(kept.counter, record)?;
        }
        field.sequence = saved.sequence;
        field.shown_at = saved.shown;
        (field.token, field.opened) = (saved.token, saved.token);
        field.arrive(&saved.landings)?;
        field
            .unsaved
            .stored(field.counter, (field.shown_at, field.token, field.control));
        Ok(field)
    }

    fn after(&mut self, anchor: &Anchor) -> Result<Option<Handle>, StorageError> {
        match anchor {
            Anchor::Start => Ok(None),
            Anchor::Key(run, off) => {
                let span = Span {
                    run: Run::clone(run),
                    off: *off,
                    len: 1,
                };
                let current = self.current_of(&span)?;
                let first = current.first().ok_or_else(|| lost("anchor"))?;
                match self.view.held(&first.run, first.off)? {
                    Some(keyed) => Ok(Some(keyed.handle)),
                    None => Ok(Some(self.view.place_gap(&first.run, first.off)?)),
                }
            }
            Anchor::Local(record, index) => {
                let handle = self
                    .records
                    .get(record)
                    .and_then(|record| record.handle(*index))
                    .ok_or_else(|| lost("anchor's record"))?;
                Ok(Some(handle))
            }
        }
    }

    /// Places a minted row's own chars by their keys, as they stand.
    fn place_row(&mut self, record: &mut Record, row: &[Op]) -> Result<(), StorageError> {
        for op in row {
            let Op::Insert { spans, text } = op else {
                continue;
            };
            let mut rest = text.as_str();
            let (mut first, mut len) = (None, 0u32);
            for span in spans {
                let cut = sequence::chunk::text::byte(rest, span.len);
                let (head, tail) = rest.split_at(cut);
                rest = tail;
                let mut from = head;
                for piece in self.current_of(span)? {
                    let cut = sequence::chunk::text::byte(from, piece.len);
                    let (part, after) = from.split_at(cut);
                    from = after;
                    let seg = Seg::new(Run::clone(&piece.run), piece.off, part.to_owned());
                    self.view.place(&seg, State::Own)?;
                    for k in 0..piece.len {
                        let off = piece.off + i64::try_from(k).map_err(|_| lost("length"))?;
                        let keyed = self
                            .view
                            .held(&piece.run, off)?
                            .ok_or_else(|| lost("minted char"))?;
                        let expected = first.map(|first: Handle| first + len);
                        if let Some(handle) = first.filter(|_| expected != Some(keyed.handle)) {
                            record.push_insert(Insert::new(None, len, handle));
                            first = None;
                            len = 0;
                        }
                        first.get_or_insert(keyed.handle);
                        len += 1;
                    }
                }
            }
            if let Some(handle) = first {
                record.push_insert(Insert::new(None, len, handle));
            }
        }
        Ok(())
    }

    fn hide(&mut self, record: &mut Record, target: &Target) -> Result<(), StorageError> {
        match target {
            Target::Key(run, off, len) => {
                let span = Span {
                    run: Run::clone(run),
                    off: *off,
                    len: usize::try_from(*len).map_err(|_| lost("length"))?,
                };
                for piece in self.current_of(&span)? {
                    let mut k = 0;
                    while k < piece.len {
                        let off = piece.off + i64::try_from(k).map_err(|_| lost("length"))?;
                        let Some(keyed) = self.view.held(&piece.run, off)? else {
                            k += 1;
                            continue;
                        };
                        let rest = usize::try_from(keyed.rest).map_err(|_| lost("length"))?;
                        let run = (piece.len - k).min(rest + 1);
                        self.view
                            .change(keyed.handle, run, &mut |piece| piece.hidden += 1)?;
                        let len = u32::try_from(run).map_err(|_| lost("length"))?;
                        record.push_delete(Delete {
                            handle: keyed.handle,
                            len,
                            target: Target::Key(Run::clone(&piece.run), off, u64::from(len)),
                        });
                        k += run;
                    }
                }
            }
            Target::Local(of, index, len) => {
                let len = u32::try_from(*len).map_err(|_| lost("length"))?;
                let mut k = 0;
                while k < len {
                    let deleted = self
                        .records
                        .get(of)
                        .ok_or_else(|| lost("deleted local char"))?;
                    let handle = deleted
                        .handle(index + k)
                        .ok_or_else(|| lost("deleted local char"))?;
                    let run = (k..len)
                        .zip(handle..)
                        .take_while(|(at, cell)| deleted.handle(index + at) == Some(*cell))
                        .count();
                    let run = u32::try_from(run).map_err(|_| lost("length"))?;
                    self.view.change(
                        handle,
                        usize::try_from(run).map_err(|_| lost("length"))?,
                        &mut |piece| piece.hidden += 1,
                    )?;
                    record.push_delete(Delete {
                        handle,
                        len: run,
                        target: Target::Local(*of, index + k, u64::from(run)),
                    });
                    k += run;
                }
            }
        }
        Ok(())
    }
}

impl Kept {
    pub fn encode(&self) -> Result<Vec<u8>, StorageError> {
        let mut out = Bytes::new();
        out.i64(self.counter);
        out.str(&self.mutation.id);
        out.u64(self.mutation.time.to_bits());
        out.byte(
            self.emptied
                .flags(self.minted.as_ref().is_some_and(|minted| minted.retracted)),
        );
        out.count(self.inserts.len());
        for (anchor, text) in &self.inserts {
            match anchor {
                Anchor::Start => out.u32(0),
                Anchor::Key(run, off) => {
                    out.u32(1);
                    key(&mut out, run, *off, 1)?;
                }
                Anchor::Local(record, index) => {
                    out.u32(2);
                    out.i64(*record);
                    out.u32(*index);
                }
            }
            out.str(text);
        }
        out.count(self.deletes.len());
        for target in &self.deletes {
            match target {
                Target::Key(run, off, len) => {
                    out.u32(0);
                    key(&mut out, run, *off, *len)?;
                }
                Target::Local(record, index, len) => {
                    out.u32(1);
                    out.i64(*record);
                    out.u32(*index);
                    out.u64(*len);
                }
            }
        }
        match &self.minted {
            None => out.bool(false),
            Some(minted) => {
                out.bool(true);
                out.bytes(
                    &Row {
                        ops: minted.row.clone(),
                    }
                    .encode(Row::OWN, None)
                    .map_err(crate::fields::engine)?,
                );
                match &minted.writer {
                    None => out.bool(false),
                    Some(writer) => {
                        out.bool(true);
                        out.raw(&writer.0);
                    }
                }
                for version in [minted.pair.control, minted.pair.row] {
                    match version {
                        None => out.bool(false),
                        Some(version) => {
                            out.bool(true);
                            out.u64(version.counter);
                            out.u64(version.nonce);
                        }
                    }
                }
                match minted.pair.seed {
                    None => out.bool(false),
                    Some(seed) => {
                        out.bool(true);
                        out.raw(&seed.to_be_bytes());
                    }
                }
            }
        }
        out.count(self.gone.len());
        for index in &self.gone {
            out.u32(*index);
        }
        out.u64(self.sequence);
        out.option(self.image.as_ref(), &mut |out, image| out.str(image));
        Ok(out.finish())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let counter = reader.i64()?;
        let mutation = Mutation {
            id: reader.str()?,
            time: f64::from_bits(reader.u64()?),
        };
        let at = reader.at();
        let (emptied, retracted) = Emptied::unflag(reader.byte()?)
            .ok_or_else(|| reader.refusal_at(at, "a kept record's removal"))?;
        let n = reader.count()?;
        let mut inserts = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            let anchor = match reader.u32()? {
                0 => Anchor::Start,
                1 => {
                    let span = read_key(&mut reader)?;
                    Anchor::Key(span.run, span.off)
                }
                2 => Anchor::Local(reader.i64()?, reader.u32()?),
                _ => return Err(reader.refusal_at(reader.at(), "a kept insert's anchor")),
            };
            inserts.push((anchor, reader.str()?));
        }
        let n = reader.count()?;
        let mut deletes = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            deletes.push(match reader.u32()? {
                0 => {
                    let span = read_key(&mut reader)?;
                    Target::Key(
                        span.run,
                        span.off,
                        u64::try_from(span.len).unwrap_or(u64::MAX),
                    )
                }
                1 => Target::Local(reader.i64()?, reader.u32()?, reader.u64()?),
                _ => return Err(reader.refusal_at(reader.at(), "a kept delete's target")),
            });
        }
        let minted = if reader.bool()? {
            let row = Row::decode(reader.slice()?, Row::OWN, None)?.ops;
            let writer = if reader.bool()? {
                Some(Writer(reader.array()?))
            } else {
                None
            };
            let control = version(&mut reader)?;
            let keyed = version(&mut reader)?;
            let seed = if reader.bool()? {
                Some(u128::from_be_bytes(reader.array()?))
            } else {
                None
            };
            let pair = Pair {
                control,
                row: keyed,
                seed,
            };
            Some(Minted {
                row,
                writer,
                pair,
                retracted,
            })
        } else if retracted {
            return Err(reader.refusal_at(at, "a kept record's retraction"));
        } else {
            None
        };
        let n = reader.count()?;
        let mut gone = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            gone.push(reader.u32()?);
        }
        let sequence = reader.u64()?;
        let image = reader.option(&mut |reader| reader.str())?;
        reader.finish()?;
        Ok(Self {
            counter,
            mutation,
            emptied,
            inserts,
            deletes,
            minted,
            gone,
            sequence,
            image,
        })
    }

    /// The earlier records whose local chars it names.
    pub(super) fn locals(&self) -> impl Iterator<Item = i64> + '_ {
        let anchors = self.inserts.iter().filter_map(|(anchor, _)| match anchor {
            Anchor::Local(record, _) => Some(*record),
            Anchor::Start | Anchor::Key(..) => None,
        });
        let targets = self.deletes.iter().filter_map(|target| match target {
            Target::Local(record, ..) => Some(*record),
            Target::Key(..) => None,
        });
        anchors.chain(targets)
    }
}

fn version(reader: &mut Reader<'_>) -> Result<Option<Version>, Refusal> {
    if !reader.bool()? {
        return Ok(None);
    }
    let counter = reader.u64()?;
    Ok(Some(Version {
        counter,
        nonce: reader.u64()?,
    }))
}

fn read_key(reader: &mut Reader<'_>) -> Result<Span, Refusal> {
    let at = reader.at();
    codec::read_spans(reader, &mut Names::stored())?
        .pop()
        .ok_or_else(|| reader.refusal_at(at, "a kept key"))
}

fn key(out: &mut Bytes, run: &Run, off: i64, len: u64) -> Result<(), StorageError> {
    codec::spans(
        out,
        &[Span {
            run: Run::clone(run),
            off,
            len: usize::try_from(len).unwrap_or(usize::MAX),
        }],
        &mut Names::stored(),
    )
    .map_err(crate::fields::engine)
}

impl Remnant {
    /// Its bytes: `u64(sequence) uv(placed) key* uv(removed) (key lp(chars))*`.
    pub fn encode(&self) -> Result<Vec<u8>, StorageError> {
        let mut out = Bytes::new();
        out.u64(self.sequence);
        out.count(self.placed.len());
        for span in &self.placed {
            key(&mut out, &span.run, span.off, span.len as u64)?;
        }
        out.count(self.removed.len());
        for (span, text) in &self.removed {
            key(&mut out, &span.run, span.off, span.len as u64)?;
            out.str(text);
        }
        Ok(out.finish())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let sequence = reader.u64()?;
        let n = reader.count()?;
        let mut placed = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            placed.push(read_key(&mut reader)?);
        }
        let n = reader.count()?;
        let mut removed = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            let span = read_key(&mut reader)?;
            removed.push((span, reader.str()?));
        }
        reader.finish()?;
        Ok(Self {
            sequence,
            placed,
            removed,
        })
    }
}
