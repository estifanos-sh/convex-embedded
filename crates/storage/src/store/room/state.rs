//! docs/spec/sync/peers.yaml, Room, Headed, Chained, Carried, Scope; docs/spec/storage/durability.md,
//! Marker, Savepoint

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::{Author, Era, Header, Marks, Reference, Scope};

use super::cell::Cell;
use super::claims::Claims;
use super::fork::Conviction;
use super::frame::{Cited, Composed, Frame, Held, Hold, Sign, Snapshots};
use super::key::{CellKey, FrameId, Op, RowKey, UnitKey};
use super::log::Log;
use super::members::Departed;
use super::render::Change;
use super::tops::Tops;
use super::work::{FENCES, count};

/// docs/spec/sync/peers.yaml, Chained, Forked
#[derive(Default)]
pub(super) struct Chain {
    pub(super) turn: u32,
    pub(super) prev: Option<Reference>,
    pub(super) digest: [u8; 32],
    /// docs/spec/storage/durability.md, Marker
    pub(super) fenced: u32,
}

/// docs/spec/sync/peers.yaml, Room
pub struct Room {
    pub(super) me: Author,
    /// docs/spec/sync/peers.yaml, Room
    pub(super) scope: Scope,
    pub(super) own: Chain,
    pub(super) log: Log,
    pub(super) frames: BTreeMap<FrameId, Held>,
    pub(super) cited: BTreeMap<[u8; 32], Cited>,
    /// docs/spec/sync/peers.yaml, Carried
    pub(super) principals: BTreeMap<([u8; 17], u64), FrameId>,
    pub(super) ahead: BTreeSet<(u32, u32, Author, u32)>,
    pub(super) refused: Vec<FrameId>,
    pub(super) unsettled: BTreeSet<FrameId>,
    /// docs/spec/sync/peers.yaml, Observed
    pub(super) unheld: BTreeSet<(u64, [u8; 32], Author, Author, u32)>,
    pub(super) cells: BTreeMap<CellKey, Cell>,
    /// docs/spec/sync/peers.yaml, Marked, Departed
    pub(super) index: BTreeSet<(UnitKey, Author, u32, u32)>,
    /// docs/spec/sync/peers.yaml, Marked
    pub(super) units: BTreeMap<UnitKey, Marks>,
    pub(super) tops: BTreeMap<Era, Tops>,
    pub(super) removed: BTreeSet<Departed>,
    /// docs/spec/sync/peers.yaml, Room
    pub(super) deletes: BTreeMap<[u8; 32], (u32, Vec<u8>)>,
    /// docs/spec/sync/peers.yaml, Forked
    pub(super) cuts: BTreeMap<Author, Conviction>,
    pub(super) proved: BTreeSet<Author>,
    /// docs/spec/sync/peers.yaml, Committed
    pub(super) moved: BTreeSet<CellKey>,
    /// docs/spec/sync/peers.yaml, Walked
    pub(super) changes: BTreeMap<CellKey, BTreeMap<Op, Change>>,
    /// docs/spec/sync/peers.yaml, Superseded
    pub(super) claims: Claims,
}

impl Room {
    #[must_use]
    pub fn new(me: Author, scope: Scope) -> Self {
        Self {
            me,
            scope,
            own: Chain::default(),
            log: Log::Fresh { successions: 0 },
            frames: BTreeMap::new(),
            cited: BTreeMap::new(),
            principals: BTreeMap::new(),
            ahead: BTreeSet::new(),
            refused: Vec::new(),
            unsettled: BTreeSet::new(),
            unheld: BTreeSet::new(),
            cells: BTreeMap::new(),
            index: BTreeSet::new(),
            units: BTreeMap::new(),
            tops: BTreeMap::new(),
            removed: BTreeSet::new(),
            deletes: BTreeMap::new(),
            cuts: BTreeMap::new(),
            proved: BTreeSet::new(),
            moved: BTreeSet::new(),
            changes: BTreeMap::new(),
            claims: Claims::default(),
        }
    }

    /// docs/spec/storage/durability.md, Savepoint
    #[must_use]
    pub(crate) fn bare(&self) -> Self {
        let mut room = Self::new(self.me, self.scope.clone());
        room.log.clone_from(&self.log);
        room.removed.clone_from(&self.removed);
        room
    }

    #[must_use]
    pub fn resident(&self) -> usize {
        self.cells.len() + self.units.len()
    }

    #[must_use]
    pub const fn me(&self) -> Author {
        self.me
    }

    /// docs/spec/sync/keys.yaml, Slot; docs/spec/sync/peers.yaml, Forked
    pub fn restore(&mut self, author: Author, floor: u32) {
        self.me = author;
        self.own = Chain {
            turn: floor,
            prev: self.own.prev,
            digest: [0; 32],
            fenced: 0,
        };
        self.principals.clear();
        for (id, held) in &self.frames {
            if matches!(self.scope, Scope::Account { .. })
                || held.header.author.account == author.account
            {
                self.principals
                    .entry((held.header.writer, held.header.counter))
                    .or_insert(*id);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Forked
    pub(super) fn floor(&mut self, floor: u32) {
        self.own.turn = self.own.turn.max(floor);
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub const fn claims_mut(&mut self) -> &mut Claims {
        &mut self.claims
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn answer(&mut self, read: bool) {
        self.log.answer(read);
    }

    #[must_use]
    pub fn length(&self) -> u32 {
        self.log.length()
    }

    #[must_use]
    pub fn successions(&self) -> u32 {
        self.first().saturating_add(self.log.succeeded())
    }

    /// docs/spec/sync/keys.yaml, Succeeded
    pub fn root(&mut self, successions: u32) {
        self.log.root(successions);
    }

    pub(super) fn head(&self) -> ([u8; 32], Era) {
        self.log.head()
    }

    /// docs/spec/sync/peers.yaml, Room
    #[must_use]
    pub fn first(&self) -> u32 {
        self.log.first()
    }

    pub(super) fn occupied(&self) -> impl Iterator<Item = &CellKey> + '_ {
        self.cells.keys()
    }

    pub(super) fn row_cells<'a>(
        &'a self,
        table: u32,
        row: &'a RowKey,
    ) -> impl Iterator<Item = &'a CellKey> + 'a {
        self.cells
            .range(CellKey::first_of(table, row.clone())..)
            .map(|(cell, _)| cell)
            .take_while(move |cell| cell.unit.of_row(table, row))
    }

    pub(super) fn value(&self, author: Author, turn: u32, op: u32) -> Option<&value::Value> {
        self.frames
            .get(&FrameId::new(author, turn))
            .and_then(|held| held.values.get(usize::try_from(op).ok()?))
            .and_then(Option::as_ref)
    }

    /// docs/spec/sync/peers.yaml, Headed
    fn references(&self, era: Era) -> Vec<Reference> {
        let mut references: Vec<Reference> = self.own.prev.into_iter().collect();
        references.extend(self.tops.get(&era).and_then(|tops| tops.other(self.me)));
        references
    }

    /// docs/spec/sync/peers.yaml, Ranked
    #[must_use]
    pub fn next(&self) -> sequence::room::Rank {
        let (_, era) = self.head();
        sequence::room::Rank {
            era,
            depth: era.depth(&self.references(era)),
            author: self.me,
            turn: self.own.turn,
            op: 0,
        }
    }

    /// docs/spec/sync/peers.yaml, Headed
    pub fn compose(
        &mut self,
        (writes, motions, values): Composed,
        (body, whole): ([u8; 32], bool),
        principal: ([u8; 17], [u8; 32], u64),
        deletes: Vec<[u8; 32]>,
        (sign, landings): (&mut Sign<'_>, &mut dyn Snapshots),
    ) -> Frame {
        let (log, era) = self.head();
        let references = self.references(era);
        let mut header = Header {
            author: self.me,
            turn: self.own.turn,
            anchor: self.length(),
            log,
            era,
            body,
            writer: principal.0,
            commit: principal.1,
            counter: principal.2,
            chain: self.own.digest,
            whole,
            deletes,
            references,
            digest: [0; 32],
        };
        let (digest, signature) = sign(&header);
        header.digest = digest;
        self.own.turn = self.own.turn.saturating_add(1);
        self.own.prev = Some(header.reference());
        self.own.digest = header.chained();
        let frame = Frame {
            header,
            signature,
            writes,
            motions,
            values,
        };
        self.take(&frame, landings, false);
        self.owe(frame.header.author, frame.header.turn);
        frame
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn send(&mut self, author: Author, turn: u32) -> bool {
        if author != self.me || turn < self.own.fenced {
            return false;
        }
        self.own.fenced = self.own.turn;
        count(FENCES, 1);
        true
    }

    #[must_use]
    pub fn bodied(&self, author: Author, turn: u32) -> bool {
        self.frames
            .get(&FrameId::new(author, turn))
            .is_some_and(|held| held.stage.bodied())
    }

    pub(super) fn held(&self, author: Author, turn: u32) -> Option<Hold<'_>> {
        self.frames.get(&FrameId::new(author, turn)).map(|held| {
            (
                &held.header,
                &held.signature,
                held.stage.bodied().then_some(held.writes.as_slice()),
            )
        })
    }

    #[must_use]
    pub fn header(&self, author: Author, turn: u32) -> Option<(&Header, &[u8; 64])> {
        self.frames
            .get(&FrameId::new(author, turn))
            .map(|held| (&held.header, &held.signature))
    }

    pub(super) fn cited_frame(&self, digest: &[u8; 32]) -> Option<(FrameId, &Held)> {
        let id = self.cited.get(digest)?.frame?;
        Some((id, self.frames.get(&id)?))
    }

    /// docs/spec/sync/peers.yaml, Carried, Scope
    #[must_use]
    pub fn principal(&self, writer: &[u8; 17], counter: u64) -> Option<(&Header, &[u8; 64])> {
        self.principals
            .get(&(*writer, counter))
            .and_then(|id| self.header(id.author, id.turn))
            .filter(|(header, _)| self.principal_of(header.author))
    }

    /// docs/spec/sync/peers.yaml, Scope, Carried
    pub(super) fn principal_of(&self, author: Author) -> bool {
        matches!(self.scope, Scope::Account { .. }) || author.account == self.me.account
    }
}
