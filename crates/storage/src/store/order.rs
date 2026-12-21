//! docs/spec/sync/peers.yaml, Room, Ranked; docs/spec/storage/durability.md, Savepoint

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use super::Txn;
use crate::error::StorageError;
use crate::keyspace::key::{Fields, Key};
use crate::keyspace::names::{ABSENT, Kind};
use crate::room::{
    CellKey, Effect, Epoch, Keep, Render, Room, RowKey, RowState, Signed, UnitKey, Write,
};

type Read = BTreeMap<(String, String, String), Option<Vec<u8>>>;

#[derive(Default)]
pub(crate) struct Orders {
    held: BTreeMap<u64, Seat>,
    next: u64,
    lent: Vec<u64>,
}

/// docs/spec/sync/peers.yaml, Seat
enum Seat {
    Seated(Room),
    Dropped(Room),
}

impl Orders {
    pub(crate) fn seated(&self, handle: u64) -> bool {
        matches!(self.held.get(&handle), Some(Seat::Seated(_)))
    }

    pub(super) fn seat(&mut self, room: Room) -> u64 {
        let handle = self.next;
        self.next = self.next.wrapping_add(1);
        self.held.insert(handle, Seat::Seated(room));
        handle
    }

    pub(super) fn close(&mut self, handle: u64) {
        self.held.remove(&handle);
    }

    pub(super) const fn mark(&self) -> usize {
        self.lent.len()
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub(super) fn undo(&mut self, to: usize) {
        for handle in self.lent.drain(to.min(self.lent.len())..) {
            if let Some(seat) = self.held.get_mut(&handle)
                && let Seat::Seated(room) = seat
            {
                *seat = Seat::Dropped(room.bare());
            }
        }
    }

    pub(super) fn committed(&mut self) {
        self.lent.clear();
    }

    pub(crate) fn me(&self, handle: u64) -> Option<sequence::room::Author> {
        match self.held.get(&handle)? {
            Seat::Seated(room) | Seat::Dropped(room) => Some(room.me()),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.held.len()
    }
}

pub struct Order<'o, 't> {
    pub room: &'o mut Room,
    pub facts: Facts<'o, 't>,
}

pub struct Facts<'o, 't> {
    txn: &'o Txn<'t>,
    room: &'o str,
    landings: RefCell<Read>,
    failed: RefCell<Option<StorageError>>,
    reads: Cell<u64>,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unseated() -> StorageError {
    StorageError::Invariant("a room's event lent an order the store does not hold so".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unwritable() -> StorageError {
    StorageError::Invariant(
        "a room's event keyed a cell in a store that writes nothing, or past a key's width"
            .to_owned(),
    )
}

impl Facts<'_, '_> {
    fn held<T>(&self, done: Result<T, StorageError>) -> Option<T> {
        match done {
            Ok(value) => Some(value),
            Err(error) => {
                self.failed.borrow_mut().get_or_insert(error);
                None
            }
        }
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn framed(&self) {
        let done = self.txn.driver.keys(&mut |keys| keys.sends_add().map(drop));
        self.held(done);
    }

    pub fn fail(&self, error: StorageError) {
        self.held::<()>(Err(error));
    }

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/sync/peers.yaml, Placed;
    /// docs/spec/storage/ids.md, First
    pub(crate) fn paired(&self, pairs: &[crate::types::RemoteIdMap]) -> crate::types::Paired {
        if pairs.is_empty() {
            return crate::types::Paired::default();
        }
        let Some(filed) = self.held(self.txn.id_name(pairs)) else {
            return crate::types::Paired::default();
        };
        let mut rows: Vec<(String, String)> = pairs
            .iter()
            .map(|pair| (pair.table.clone(), pair.local_document_id.clone()))
            .collect();
        rows.extend(
            filed
                .commit
                .into_iter()
                .flat_map(|commit| commit.rows)
                .map(|row| (row.table, row.document_id)),
        );
        crate::types::Paired {
            rows,
            hosted: filed.hosted,
        }
    }

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/storage/ids.md, First
    pub fn source(&self, digest: &[u8; 32], row: (&str, &str), landed: bool) {
        let identity = self.txn.identity_key.read();
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.sourced_write(&identity, digest, row, landed));
        self.held(done);
    }

    /// docs/spec/sync/pages.yaml, Echo; docs/spec/storage/ids.md, First
    #[must_use]
    pub fn sourced(&self, digest: &[u8; 32]) -> Vec<(String, String)> {
        let identity = self.txn.identity_key.read();
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.sourced(&identity, digest));
        self.held(done).unwrap_or_default()
    }

    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed.borrow().is_some()
    }

    #[must_use]
    pub const fn name(&self) -> &str {
        self.room
    }

    #[must_use]
    pub fn reads(&self) -> u64 {
        self.reads.get()
    }

    fn ordinal(&self, kind: Kind, name: &str, mint: bool) -> Option<u32> {
        let done = self.txn.driver.keys(&mut |keys| {
            let ordinal = if mint {
                match keys.ordinal(kind, name)? {
                    ABSENT => return Err(unwritable()),
                    ordinal => ordinal,
                }
            } else {
                let Some(ordinal) = keys.name(kind, name)? else {
                    return Ok(None);
                };
                ordinal
            };
            u32::try_from(ordinal).map(Some).map_err(|_| unwritable())
        });
        self.held(done).flatten()
    }

    fn named(&self, kind: Kind, ordinal: u32) -> Option<String> {
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.named(kind, u64::from(ordinal)));
        self.held(done)
    }

    #[must_use]
    pub fn unit(&self, table: &str, row: &str, field: Option<&str>, mint: bool) -> Option<UnitKey> {
        let row = self.filed(table, row);
        let table = self.ordinal(Kind::Table, table, mint)?;
        let field = match field {
            Some(field) => Some(self.ordinal(Kind::Field, field, mint)?),
            None => None,
        };
        Some(UnitKey {
            table,
            row: row_key(&row),
            field,
        })
    }

    /// docs/spec/storage/ids.md, First; docs/spec/sync/peers.yaml, Placed
    #[must_use]
    pub fn filed<'r>(&self, table: &str, row: &'r str) -> Cow<'r, str> {
        let Some(value::RowId::Hosted { .. }) = value::RowId::decode(row) else {
            return Cow::Borrowed(row);
        };
        match self.held(self.txn.pair_read(table, row)).flatten() {
            Some(minted) => Cow::Owned(minted),
            None => Cow::Borrowed(row),
        }
    }

    /// docs/spec/storage/ids.md, First, Settled
    #[must_use]
    pub fn wired<'r>(&self, table: &str, row: &'r str) -> Cow<'r, str> {
        let Some(id @ value::RowId::Minted { .. }) = value::RowId::decode(row) else {
            return Cow::Borrowed(row);
        };
        match self.held(self.txn.id_resolve(table, id)) {
            Some(
                crate::Locus::Hosted(hosted)
                | crate::Locus::Minted {
                    hosted: Some(hosted),
                    ..
                },
            ) => Cow::Owned(hosted),
            Some(crate::Locus::Minted { hosted: None, .. } | crate::Locus::Unbound(_)) | None => {
                Cow::Borrowed(row)
            }
        }
    }

    #[must_use]
    pub fn cell(
        &self,
        (table, row, field): (&str, &str, &str),
        own: bool,
        epoch: Option<Epoch>,
        mint: bool,
    ) -> Option<CellKey> {
        let unit = self.unit(table, row, own.then_some(field), mint)?;
        let field = match (own, unit.field) {
            (true, Some(field)) => field,
            _ => self.ordinal(Kind::Field, field, mint)?,
        };
        Some(CellKey {
            unit,
            field,
            epoch: epoch.map(std::sync::Arc::new),
        })
    }

    /// docs/spec/storage/ids.md, Reached
    #[must_use]
    pub fn write(
        &self,
        (table, row, field): (&str, &str, &str),
        own: bool,
        epoch: Option<Epoch>,
        effect: Effect,
    ) -> Option<Write> {
        let cell = self.cell((table, row, field), own, epoch, true)?;
        let spelling = if cell.unit.row == row_key(row) {
            Signed::Filed
        } else {
            Signed::Hosted
        };
        Some(Write {
            cell,
            effect,
            spelling,
        })
    }

    #[must_use]
    pub fn spell(&self, unit: &UnitKey) -> Option<(String, String, Option<String>)> {
        let table = self.named(Kind::Table, unit.table)?;
        let row = self.held(Fields::new(unit.row.bytes(), 0).packed())?;
        let field = match unit.field {
            Some(field) => Some(self.named(Kind::Field, field)?),
            None => None,
        };
        Some((table, row, field))
    }

    #[must_use]
    pub fn field(&self, cell: &CellKey) -> Option<String> {
        self.named(Kind::Field, cell.field)
    }

    /// docs/spec/storage/ids.md, First
    #[must_use]
    pub fn document<'r>(&self, table: &str, row: &'r str) -> Cow<'r, str> {
        let Some(id) = value::RowId::decode(row) else {
            return Cow::Borrowed(row);
        };
        match self.held(self.txn.id_resolve(table, id)) {
            Some(crate::Locus::Hosted(hosted)) => Cow::Owned(hosted),
            Some(crate::Locus::Minted { id, .. }) => Cow::Owned(id.into_owned()),
            Some(crate::Locus::Unbound(_)) | None => Cow::Borrowed(row),
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked; docs/spec/storage/ids.md, First
    #[must_use]
    pub fn landing(&self, table: &str, row: &str, unit: &str) -> Option<Vec<u8>> {
        let key = (
            table.to_owned(),
            self.document(table, row).into_owned(),
            unit.to_owned(),
        );
        if let Some(held) = self.landings.borrow().get(&key) {
            return held.clone();
        }
        let entry = self.held(self.txn.origin_unit(table, &key.1, unit))?;
        self.reads.set(self.reads.get().saturating_add(1));
        self.landings.borrow_mut().insert(key, entry.clone());
        entry
    }

    /// docs/spec/sync/peers.yaml, Ranked; docs/spec/storage/ids.md, First
    pub fn land(&self, (table, row, unit): (&str, &str, &str), entry: Vec<u8>) {
        let row = self.document(table, row);
        let done = self
            .txn
            .origin_unit_write((table, &row, unit), entry.clone());
        self.held(done);
        self.landings.borrow_mut().insert(
            (table.to_owned(), row.into_owned(), unit.to_owned()),
            Some(entry),
        );
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn keep(&self, keep: &Keep) {
        if keep.is_empty() {
            return;
        }
        let identity = self.txn.identity_key.read();
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.room_keep(&identity, self.room, keep));
        self.held(done);
    }

    /// docs/spec/sync/peers.yaml, Released
    #[must_use]
    pub fn verdict(
        &self,
        author: sequence::room::Author,
        turn: u32,
    ) -> Option<crate::room::Verdict> {
        let author = (u64::from(author.account) << 32) | u64::from(author.device);
        let identity = self.txn.identity_key.read();
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.room_verdict(&identity, self.room, (author, turn)));
        drop(identity);
        self.held(done).flatten()
    }

    #[must_use]
    pub fn states(&self, rows: &[(String, String)]) -> Option<Vec<Option<RowState>>> {
        self.held(self.txn.room_states(rows))
    }

    /// docs/spec/sync/peers.yaml, Released
    #[must_use]
    pub fn render(&self, rows: &[Render]) -> Option<(Vec<(String, String)>, super::Rendered)> {
        if rows.is_empty() {
            return Some((Vec::new(), super::Rendered::default()));
        }
        self.held(self.txn.room_render(rows))
    }
}

/// docs/spec/storage/durability.md, Savepoint
pub struct Event<'e, 't> {
    txn: &'e Txn<'t>,
    stood: Option<&'e Stood>,
}

/// docs/spec/sync/peers.yaml, Projected, Departed
#[derive(Default)]
pub(super) struct Stood {
    deleted: BTreeMap<String, BTreeMap<String, value::Value>>,
    moved: BTreeMap<String, BTreeMap<String, value::Value>>,
}

impl Stood {
    pub(super) fn keep(
        &mut self,
        txn: &Txn<'_>,
        deleted: bool,
        (table, id): (&str, &str),
    ) -> Result<(), StorageError> {
        let Some(image) = txn.doc_image(table, id)? else {
            return Ok(());
        };
        // docs/spec/storage/ids.md, First
        let wired = match value::RowId::decode(id) {
            Some(minted @ value::RowId::Minted { .. }) => match txn.id_resolve(table, minted)? {
                crate::Locus::Hosted(hosted)
                | crate::Locus::Minted {
                    hosted: Some(hosted),
                    ..
                } => hosted,
                crate::Locus::Minted { hosted: None, .. } | crate::Locus::Unbound(_) => {
                    id.to_owned()
                }
            },
            _ => id.to_owned(),
        };
        let rows = if deleted {
            &mut self.deleted
        } else {
            &mut self.moved
        };
        rows.entry(table.to_owned())
            .or_default()
            .insert(wired, image);
        Ok(())
    }
}

impl<'e, 't> Event<'e, 't> {
    pub(super) const fn new(txn: &'e Txn<'t>) -> Self {
        Self { txn, stood: None }
    }

    pub(super) const fn stood(txn: &'e Txn<'t>, stood: &'e Stood) -> Self {
        Self {
            txn,
            stood: Some(stood),
        }
    }

    /// docs/spec/storage/ids.md, Decoded
    pub fn resolve<'a>(
        &self,
        table: &str,
        id: value::RowId<'a>,
    ) -> Result<crate::types::Locus<'a>, StorageError> {
        self.txn.id_resolve(table, id)
    }

    /// docs/spec/sync/peers.yaml, Projected
    #[must_use]
    pub fn deleted(&self, table: &str, row: &str) -> Option<&'e value::Value> {
        self.stood?.deleted.get(table)?.get(row)
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn moved(&self, table: &str, row: &str) -> Option<&'e value::Value> {
        self.stood?.moved.get(table)?.get(row)
    }

    #[must_use]
    pub fn seated(&self, handle: u64) -> bool {
        matches!(
            self.txn.store().rooms.lock().held.get(&handle),
            Some(Seat::Seated(_))
        )
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn departed(&self, handle: u64) -> bool {
        matches!(
            self.txn.store().rooms.lock().held.get(&handle),
            Some(Seat::Seated(room)) if room.departing()
        )
    }

    #[must_use]
    pub fn lends(&self, handle: u64) -> bool {
        self.txn.store().rooms.lock().lent.contains(&handle)
    }

    pub fn order<T>(
        &self,
        at: (u64, &str),
        work: impl FnOnce(&mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        self.lent(at, false, work)
    }

    /// docs/spec/storage/durability.md, Savepoint
    pub fn reseat<T>(
        &self,
        at: (u64, &str),
        work: impl FnOnce(&mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        self.lent(at, true, work)
    }

    fn lent<T>(
        &self,
        at: (u64, &str),
        dropped: bool,
        work: impl FnOnce(&mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        let mut work = Some(work);
        let mut done = None;
        self.order_run(at, dropped, &mut |order| {
            done = work.take().map(|work| work(order));
        })?;
        done.ok_or_else(unrun)
    }

    #[inline(never)]
    fn order_run(
        &self,
        at: (u64, &str),
        dropped: bool,
        work: &mut dyn FnMut(&mut Order<'_, '_>),
    ) -> Result<(), StorageError> {
        let mut failed = None;
        self.txn
            .unit(|| match self.txn.room_order(at, dropped, work) {
                Ok(()) => Ok(Some(())),
                Err(error) => {
                    failed = Some(error);
                    Ok(None)
                }
            })?;
        failed.map_or(Ok(()), Err)
    }

    /// docs/spec/sync/peers.yaml, Room
    pub fn stored(&self, room: &str) -> Result<crate::room::Stored, StorageError> {
        let identity = self.txn.identity_key.read();
        self.txn
            .driver
            .keys(&mut |keys| keys.room_read(&identity, room))
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn landed(&self, table: &str, id: &str, holds: bool) -> Result<bool, StorageError> {
        self.txn.room_landed(table, id, holds)
    }

    /// docs/spec/sync/peers.yaml, Room, Forked
    pub fn clear(
        &self,
        room: &str,
        me: sequence::room::Author,
        rows: &[(String, String)],
    ) -> Result<(), StorageError> {
        let author = (u64::from(me.account) << 32) | u64::from(me.device);
        let identity = self.txn.identity_key.read();
        self.txn
            .driver
            .keys(&mut |keys| keys.room_clear_but(&identity, room, author))?;
        drop(identity);
        for (table, row) in rows {
            self.txn.origin_units_drop(table, row)?;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released
    pub fn unswitch(&self) -> Result<Vec<(String, String)>, StorageError> {
        self.txn.room_rows()
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn pushes(&self) -> Result<Vec<(String, Vec<crate::room::Pushed>)>, StorageError> {
        self.txn.queued_framed()
    }

    /// docs/spec/sync/peers.yaml, Effects
    pub fn push(
        &self,
        mutation_id: &str,
        mut written: crate::types::Writes,
    ) -> Result<Option<(crate::push::Push, crate::types::Writes)>, StorageError> {
        let Some(mut push) = self.txn.queued_push(mutation_id)? else {
            return Ok(None);
        };
        // docs/spec/storage/ids.md, First
        let hosted = |table: &str, id: &mut String| -> Result<(), StorageError> {
            if value::Minted::decode(id).is_none() {
                return Ok(());
            }
            if let Some(hosted) = self
                .txn
                .id_read(table, id)?
                .and_then(|mapping| mapping.convex_id().map(str::to_owned))
            {
                *id = hosted;
            }
            Ok(())
        };
        for image in push
            .after_images
            .iter_mut()
            .chain(written.images.iter_mut())
        {
            match image {
                crate::push::Image::Value {
                    table,
                    row_id,
                    value,
                    ..
                } => {
                    self.txn.hosted_bind(table, value)?;
                    hosted(table, row_id)?;
                }
                crate::push::Image::Deleted { table, row_id } => hosted(table, row_id)?,
            }
        }
        for insert in &mut push.inserts {
            hosted(&insert.table, &mut insert.local_id)?;
        }
        for row in &mut push.fields {
            hosted(&row.table, &mut row.row_id)?;
        }
        for row in &mut push.held {
            hosted(&row.table, &mut row.row_id)?;
        }
        Ok(Some((push, written)))
    }

    pub fn writer(&self, commit_seq: i64) -> Result<[u8; 16], StorageError> {
        Ok(self.txn.replica_record()?.writer_of(commit_seq))
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn held(
        &self,
        held: &[crate::push::HeldRow],
    ) -> Result<Vec<crate::room::Framed>, StorageError> {
        if held.is_empty() {
            return Ok(Vec::new());
        }
        self.txn.held_roomed(held)
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn ranked(
        &self,
        held: &[crate::push::HeldRow],
        room: &str,
        rank: sequence::room::Rank,
    ) -> Result<Vec<(String, String)>, StorageError> {
        if held.is_empty() {
            return Ok(Vec::new());
        }
        let roomed = (sequence::chunk::rank::Rank::roomed(room), rank);
        self.txn.held_room_ranked(held, roomed)
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn framed(
        &self,
        mutation_id: &str,
        frames: Vec<crate::room::Pushed>,
    ) -> Result<(), StorageError> {
        if frames.is_empty() {
            return Ok(());
        }
        let origin = crate::types::Origin::PushFrames(frames);
        self.txn.origin_record_put(mutation_id.as_bytes(), &origin)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unrun() -> StorageError {
    StorageError::Invariant("a room's event ran no work".to_owned())
}

impl Txn<'_> {
    /// docs/spec/storage/durability.md, Savepoint
    fn room_order(
        &self,
        (handle, room): (u64, &str),
        dropped: bool,
        work: &mut dyn FnMut(&mut Order<'_, '_>),
    ) -> Result<(), StorageError> {
        let mut lent = {
            let mut orders = self.store().rooms.lock();
            match (orders.held.remove(&handle), dropped) {
                (Some(Seat::Seated(room)), false) | (Some(Seat::Dropped(room)), true) => room,
                (Some(seat), _) => {
                    orders.held.insert(handle, seat);
                    return Err(unseated());
                }
                (None, _) => return Err(unseated()),
            }
        };
        let facts = Facts {
            txn: self,
            room,
            landings: RefCell::new(Read::new()),
            failed: RefCell::new(None),
            reads: Cell::new(0),
        };
        let mut order = Order {
            room: &mut lent,
            facts,
        };
        work(&mut order);
        let failed = order.facts.failed.take();
        let mut orders = self.store().rooms.lock();
        if let Some(error) = failed {
            orders.held.insert(handle, Seat::Dropped(lent.bare()));
            return Err(error);
        }
        orders.held.insert(handle, Seat::Seated(lent));
        orders.lent.push(handle);
        Ok(())
    }

    pub(super) fn room_view<T>(&self, handle: u64, read: &mut dyn FnMut(&Room) -> T) -> Option<T> {
        match self.store().rooms.lock().held.get(&handle) {
            Some(Seat::Seated(room)) => Some(read(room)),
            Some(Seat::Dropped(_)) | None => None,
        }
    }
}

/// docs/spec/storage/ids.md, First
fn row_key(row: &str) -> RowKey {
    RowKey::new(&Key::default().packed(row).into_bytes())
}
