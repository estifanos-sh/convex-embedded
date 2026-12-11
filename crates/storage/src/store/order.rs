//! Each seated room's order, held among the store's residents and lent to one event's transaction
//! at a time (docs/spec/sync/peers.yaml, Room, Ranked; docs/spec/storage/durability.md,
//! Savepoint): a room's takes, landings and renders run inside the store transaction of the event
//! that causes them ([`Event`]: its own, or the commit of the write a frame projects), number
//! their cells by `Names` ordinals minted in it, read the landings they need from it and keep the
//! records they changed in it. An event that fails is a savepoint of its transaction rolled back,
//! and drops the order, as does a transaction that rolls back after an event lent it, as a
//! rolled-back transaction drops the folds it touched: the order is never ahead of a store that
//! refused what moved it.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use super::Txn;
use crate::error::StorageError;
use crate::keyspace::key::{Fields, Key};
use crate::keyspace::names::{ABSENT, Kind};
use crate::room::{CellKey, Epoch, Keep, Render, Room, RowKey, RowState, UnitKey};

/// The landings one event read, by row and unit, each the entry the store keeps or none: what one
/// event reads of a row is read once.
type Read = BTreeMap<(String, String, String), Option<Vec<u8>>>;

/// The orders the store holds, by the handle each was seated under, and the handles lent since the
/// transaction under way began, which its rollback drops.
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

    /// docs/spec/storage/durability.md, Savepoint: the transaction rolled back to `to`, or whole:
    /// every order an event lent since is dropped.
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

    /// How many orders the store holds.
    pub(crate) fn len(&self) -> usize {
        self.held.len()
    }
}

/// One room's order lent to one event's transaction, and what the store holds beside it.
pub struct Order<'o, 't> {
    pub room: &'o mut Room,
    pub facts: Facts<'o, 't>,
}

/// What an event reads and writes of the store beside the room's order, in its transaction: cell
/// keys by `Names` ordinals, the landings the room keeps, the records the event changed and the
/// rows a render writes. A failure is held, the call answering nothing, and fails the event, so
/// the code the order runs stays one path.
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

    /// docs/spec/storage/durability.md, Marker: this end's own frame written in this transaction.
    pub fn framed(&self) {
        let done = self.txn.driver.keys(&mut |keys| keys.sends_add().map(drop));
        self.held(done);
    }

    /// `error` fails the event.
    pub fn fail(&self, error: StorageError) {
        self.held::<()>(Err(error));
    }

    /// Whether a call failed, which fails the event.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.failed.borrow().is_some()
    }

    #[must_use]
    pub const fn name(&self) -> &str {
        self.room
    }

    /// How many landings the event read from the store.
    #[must_use]
    pub fn reads(&self) -> u64 {
        self.reads.get()
    }

    /// `name`'s ordinal of `kind`, minted where `mint`; one past a key's width fails the event.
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

    /// The fold unit of the row `(table, row)`, its collaborative field `field` (none for the
    /// plain fields), its ordinals minted where `mint`, none where they are not.
    #[must_use]
    pub fn unit(&self, table: &str, row: &str, field: Option<&str>, mint: bool) -> Option<UnitKey> {
        let table = self.ordinal(Kind::Table, table, mint)?;
        let field = match field {
            Some(field) => Some(self.ordinal(Kind::Field, field, mint)?),
            None => None,
        };
        Some(UnitKey {
            table,
            row: RowKey::new(&Key::default().packed(row).into_bytes()),
            field,
        })
    }

    /// The cell `field` of the row `(table, row)` in `epoch`, of its collaborative field's own
    /// unit where `own`, its ordinals minted where `mint`, none where they are not.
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

    /// The row of `unit` by its table's name and the id its frames name it by, and its
    /// collaborative field's name, none for the plain fields.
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

    /// The name of the field `cell` is of.
    #[must_use]
    pub fn field(&self, cell: &CellKey) -> Option<String> {
        self.named(Kind::Field, cell.field)
    }

    /// docs/spec/sync/peers.yaml, Ranked
    #[must_use]
    pub fn landing(&self, table: &str, row: &str, unit: &str) -> Option<Vec<u8>> {
        let key = (table.to_owned(), row.to_owned(), unit.to_owned());
        if let Some(held) = self.landings.borrow().get(&key) {
            return held.clone();
        }
        let entry = self.held(self.txn.origin_unit(table, row, unit))?;
        self.reads.set(self.reads.get().saturating_add(1));
        self.landings.borrow_mut().insert(key, entry.clone());
        entry
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub fn land(&self, (table, row, unit): (&str, &str, &str), entry: Vec<u8>) {
        let done = self
            .txn
            .origin_unit_write((table, row, unit), entry.clone());
        self.held(done);
        self.landings.borrow_mut().insert(
            (table.to_owned(), row.to_owned(), unit.to_owned()),
            Some(entry),
        );
    }

    /// docs/spec/storage/durability.md, Marker: the frame records and facts the event changed,
    /// kept in its transaction.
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
    pub fn verdict(&self, author: sequence::room::Author, turn: u32) -> Option<[u8; 64]> {
        let author = (u64::from(author.account) << 32) | u64::from(author.device);
        let identity = self.txn.identity_key.read();
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.room_verdict(&identity, self.room, (author, turn)));
        drop(identity);
        self.held(done).flatten()
    }

    /// What the store holds of each row of `rows`, by table and whichever id names it.
    #[must_use]
    pub fn states(&self, rows: &[(String, String)]) -> Option<Vec<Option<RowState>>> {
        self.held(self.txn.room_states(rows))
    }

    /// docs/spec/sync/peers.yaml, Released: what the room shows at the cells of each row of
    /// `rows`, written into the rows the device's reads see in this transaction: the rows that
    /// moved, and the room records their held fields took and let go.
    #[must_use]
    pub fn render(&self, rows: &[Render]) -> Option<(Vec<(String, String)>, super::Rendered)> {
        if rows.is_empty() {
            return Some((Vec::new(), super::Rendered::default()));
        }
        self.held(self.txn.room_render(rows))
    }
}

/// docs/spec/storage/durability.md, Savepoint: one event's store transaction, its own or the
/// commit of the write whose frames it builds, which the room orders it touches are lent to, each
/// as a savepoint of it.
pub struct Event<'e, 't> {
    txn: &'e Txn<'t>,
}

impl<'e, 't> Event<'e, 't> {
    pub(super) const fn new(txn: &'e Txn<'t>) -> Self {
        Self { txn }
    }

    /// Whether the order under `handle` stands seated: an event that failed, or a transaction that
    /// rolled back after an event lent it, dropped it, and a dropped order is seated again
    /// ([`Self::reseat`]) before an event runs on it.
    #[must_use]
    pub fn seated(&self, handle: u64) -> bool {
        matches!(
            self.txn.store().rooms.lock().held.get(&handle),
            Some(Seat::Seated(_))
        )
    }

    /// Whether an event of the transaction under way lent the order under `handle` and held.
    #[must_use]
    pub fn lends(&self, handle: u64) -> bool {
        self.txn.store().rooms.lock().lent.contains(&handle)
    }

    /// `work` on the order seated under `handle`, the room `room`'s, as one savepoint of the
    /// event's transaction: a call of it that failed rolls the savepoint back and drops the order
    /// with what it moved.
    ///
    /// # Errors
    /// The failure of the work, or the store's.
    pub fn order<T>(
        &self,
        at: (u64, &str),
        work: impl FnOnce(&mut Order<'_, '_>) -> T,
    ) -> Result<T, StorageError> {
        self.lent(at, false, work)
    }

    /// docs/spec/storage/durability.md, Savepoint: `work` seating again the order under `handle`
    /// that an event dropped, given what no event moves of it, as one savepoint of the event's
    /// transaction: the room's records taken again; seated where it held, dropped still where not.
    ///
    /// # Errors
    /// The failure of the work, or the store's.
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

    /// docs/spec/sync/peers.yaml, Room: every frame record and fact kept of `room`, which a
    /// reseat takes again, read in the event's transaction; no landing.
    ///
    /// # Errors
    /// The store's.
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

    /// docs/spec/sync/peers.yaml, Room, Forked: the device left `room`: all the partition kept of
    /// it goes but the frame records of `me`, and the landed units of `rows`.
    ///
    /// # Errors
    /// The store's.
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

    /// docs/spec/sync/peers.yaml, Superseded: each queued push whose commit built a room frame,
    /// with the frames and claims it carries, read in the event's transaction.
    ///
    /// # Errors
    /// The store's.
    pub fn pushes(&self) -> Result<Vec<(String, Vec<crate::room::Pushed>)>, StorageError> {
        self.txn.queued_framed()
    }

    /// docs/spec/sync/peers.yaml, Effects: the queued push `mutation_id` as its commit wrote it,
    /// each image rebuilt whole, and `written`, what its run wrote, its ids named as the push's
    /// are; none for a push the queue does not hold.
    ///
    /// # Errors
    /// The store's.
    pub fn push(
        &self,
        mutation_id: &str,
        written: crate::types::Writes,
    ) -> Result<Option<(crate::push::Push, crate::types::Writes)>, StorageError> {
        let Some(push) = self.txn.queued_push(mutation_id)? else {
            return Ok(None);
        };
        Ok(Some((push, self.txn.queued_writes(written)?)))
    }

    /// The replica whose writer committed the commit sequence `commit_seq`.
    ///
    /// # Errors
    /// The store's.
    pub fn writer(&self, commit_seq: i64) -> Result<[u8; 16], StorageError> {
        Ok(self.txn.replica_record()?.writer_of(commit_seq))
    }

    /// docs/spec/sync/peers.yaml, Ranked: each of `held`'s records as a room frame spells it
    /// ([`crate::store::views::rooms::Rooms::held`]).
    ///
    /// # Errors
    /// The store's.
    pub fn held(
        &self,
        held: &[crate::push::HeldRow],
    ) -> Result<Vec<crate::room::Framed>, StorageError> {
        if held.is_empty() {
            return Ok(Vec::new());
        }
        self.txn.held_roomed(held)
    }

    /// docs/spec/sync/peers.yaml, Ranked: this device's own records `held` rank by the frame the
    /// room `room` built of them in this commit, `rank`, each field's view folded again at it;
    /// answers the rows whose views moved.
    ///
    /// # Errors
    /// The store's.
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

    /// docs/spec/sync/peers.yaml, Ranked: the room frames the commit of the push `mutation_id`
    /// built, which its push carries; its settle drops them.
    ///
    /// # Errors
    /// The store's.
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
    /// Runs `work` on the order under `handle`, the room `room`'s, seated, or dropped where
    /// `dropped`, lent out of the store's residents for the call and returned to them seated only
    /// where it and every store call it made held, dropped where not
    /// (docs/spec/storage/durability.md, Savepoint).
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

    /// Runs `read` on the order seated under `handle`, none where none is.
    pub(super) fn room_view<T>(&self, handle: u64, read: &mut dyn FnMut(&Room) -> T) -> Option<T> {
        match self.store().rooms.lock().held.get(&handle) {
            Some(Seat::Seated(room)) => Some(read(room)),
            Some(Seat::Dropped(_)) | None => None,
        }
    }
}
