//! docs/spec/sync/peers.yaml, Lent, Landed; docs/spec/storage/ids.md, First

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use crate::error::StorageError;
use crate::keyspace::key::{Fields, Key};
use crate::keyspace::names::{ABSENT, Kind};
use crate::room::{CellKey, Effect, Keep, Render, RowKey, RowState, UnitKey, Write};
use crate::store::Txn;

type Read = BTreeMap<(String, String, String), Option<Vec<u8>>>;

/// docs/spec/storage/ids.md, First
pub struct Rowed<'r> {
    pub(in crate::store) filed: Cow<'r, str>,
    pub(in crate::store) document: Cow<'r, str>,
}

impl<'r> Rowed<'r> {
    /// docs/spec/storage/ids.md, First
    pub(in crate::store) const fn unread(row: &'r str) -> Self {
        Self {
            filed: Cow::Borrowed(row),
            document: Cow::Borrowed(row),
        }
    }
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
fn unwritable() -> StorageError {
    StorageError::Invariant(
        "a room's event keyed a cell in a store that writes nothing, or past a key's width"
            .to_owned(),
    )
}

impl<'o, 't> Facts<'o, 't> {
    pub(super) fn new(txn: &'o Txn<'t>, room: &'o str) -> Self {
        Self {
            txn,
            room,
            landings: RefCell::new(Read::new()),
            failed: RefCell::new(None),
            reads: Cell::new(0),
        }
    }

    pub(super) fn take_failure(&self) -> Option<StorageError> {
        self.failed.take()
    }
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

    /// docs/spec/sync/peers.yaml, Forked
    #[must_use]
    pub fn floor(&self) -> u32 {
        let done = self.txn.driver.keys(&mut |keys| keys.floor());
        self.held(done).unwrap_or(0)
    }

    /// docs/spec/storage/durability.md, Marker
    pub fn framed(&self) {
        let done = self.txn.driver.keys(&mut |keys| keys.sends_add().map(drop));
        self.held(done);
    }

    pub fn fail(&self, error: StorageError) {
        self.held::<()>(Err(error));
    }

    /// docs/spec/queries.yaml, Together; docs/spec/sync/peers.yaml, Placed;
    /// docs/spec/storage/ids.md, First
    pub(crate) fn paired(&self, pairs: &[crate::types::RemoteIdMap]) -> crate::types::Paired {
        if pairs.is_empty() {
            return crate::types::Paired::default();
        }
        let Some(mut filed) = self.held(self.txn.id_name(pairs)) else {
            return crate::types::Paired::default();
        };
        let rows: Vec<(String, String)> = pairs
            .iter()
            .map(|pair| (pair.table.clone(), pair.local_document_id.clone()))
            .chain(filed.moved())
            .collect();
        crate::types::Paired {
            rows,
            hosted: filed.hosted,
        }
    }

    /// docs/spec/queries.yaml, Together; docs/spec/storage/ids.md, First
    pub fn source(&self, digest: &[u8; 32], row: (&str, &str), landed: bool) {
        let identity = self.txn.identity_key.read();
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.sourced_write(&identity, digest, row, landed));
        self.held(done);
    }

    /// docs/spec/queries.yaml, Together; docs/spec/storage/ids.md, First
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
    pub(in crate::store) const fn name(&self) -> &str {
        self.room
    }

    #[must_use]
    pub fn reads(&self) -> u64 {
        self.reads.get()
    }

    pub(in crate::store) fn ordinal(&self, kind: Kind, name: &str, mint: bool) -> Option<u32> {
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
        self.unit_filed(table, &row, field, mint)
    }

    /// docs/spec/storage/ids.md, First
    #[must_use]
    pub(crate) fn unit_in(
        &self,
        table: &str,
        row: &Rowed<'_>,
        field: Option<&str>,
        mint: bool,
    ) -> Option<UnitKey> {
        self.unit_filed(table, &row.filed, field, mint)
    }

    fn unit_filed(
        &self,
        table: &str,
        row: &str,
        field: Option<&str>,
        mint: bool,
    ) -> Option<UnitKey> {
        let table = self.ordinal(Kind::Table, table, mint)?;
        let field = match field {
            Some(field) => Some(self.ordinal(Kind::Field, field, mint)?),
            None => None,
        };
        Some(UnitKey {
            table,
            row: row_key(row),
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

    /// docs/spec/storage/ids.md, First
    #[must_use]
    pub(crate) fn rowed<'r>(&self, table: &str, row: &'r str) -> Rowed<'r> {
        self.held(self.txn.rowed(table, row))
            .unwrap_or_else(|| Rowed::unread(row))
    }

    pub(in crate::store) fn located<'r>(
        row: &'r str,
        locus: Option<&crate::Locus<'_>>,
    ) -> Cow<'r, str> {
        match locus {
            Some(crate::Locus::Hosted(hosted)) => Cow::Owned(hosted.clone()),
            Some(crate::Locus::Minted { id, .. }) => Cow::Owned(id.clone().into_owned()),
            Some(crate::Locus::Unbound(_)) | None => Cow::Borrowed(row),
        }
    }

    #[must_use]
    pub fn cell(
        &self,
        (table, row, field): (&str, &str, &str),
        own: bool,
        mint: bool,
    ) -> Option<CellKey> {
        let row = self.filed(table, row);
        self.cell_filed((table, &row, field), own, mint)
    }

    /// docs/spec/storage/ids.md, First
    #[must_use]
    pub(crate) fn cell_in(
        &self,
        (table, row, field): (&str, &Rowed<'_>, &str),
        own: bool,
        mint: bool,
    ) -> Option<CellKey> {
        self.cell_filed((table, &row.filed, field), own, mint)
    }

    fn cell_filed(
        &self,
        (table, row, field): (&str, &str, &str),
        own: bool,
        mint: bool,
    ) -> Option<CellKey> {
        let unit = self.unit_filed(table, row, own.then_some(field), mint)?;
        let field = match (own, unit.field) {
            (true, Some(field)) => field,
            _ => self.ordinal(Kind::Field, field, mint)?,
        };
        Some(CellKey { unit, field })
    }

    /// docs/spec/storage/ids.md, Reached
    #[must_use]
    pub fn write(
        &self,
        (table, row, field): (&str, &str, &str),
        own: bool,
        effect: Effect,
    ) -> Option<Write> {
        let cell = self.cell((table, row, field), own, true)?;
        Some(Write { cell, effect })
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
        let locus = self.held(self.txn.id_resolve(table, id));
        Self::located(row, locus.as_ref())
    }

    /// docs/spec/sync/peers.yaml, Landed; docs/spec/storage/ids.md, First
    #[must_use]
    pub fn landing(&self, table: &str, row: &str, unit: &str) -> Option<Vec<u8>> {
        self.landing_of(table, self.document(table, row).into_owned(), unit)
    }

    /// docs/spec/sync/peers.yaml, Landed; docs/spec/storage/ids.md, First
    #[must_use]
    pub(crate) fn landing_in(&self, table: &str, row: &Rowed<'_>, unit: &str) -> Option<Vec<u8>> {
        self.landing_of(table, row.document.clone().into_owned(), unit)
    }

    fn landing_of(&self, table: &str, document: String, unit: &str) -> Option<Vec<u8>> {
        let key = (table.to_owned(), document, unit.to_owned());
        if let Some(held) = self.landings.borrow().get(&key) {
            return held.clone();
        }
        let entry = self.held(self.txn.origin_unit(table, &key.1, unit))?;
        self.reads.set(self.reads.get().saturating_add(1));
        self.landings.borrow_mut().insert(key, entry.clone());
        entry
    }

    /// docs/spec/sync/peers.yaml, Landed; docs/spec/storage/ids.md, First
    pub(crate) fn land_in(&self, (table, row, unit): (&str, &Rowed<'_>, &str), entry: Vec<u8>) {
        self.land_of((table, &row.document, unit), entry);
    }

    fn land_of(&self, (table, row, unit): (&str, &str, &str), entry: Vec<u8>) {
        let done = self
            .txn
            .origin_unit_write((table, row, unit), entry.clone());
        self.held(done);
        let identity = self.txn.identity_key.read();
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.room_rowed(&identity, self.room, (table, row), true));
        drop(identity);
        self.held(done);
        self.landings.borrow_mut().insert(
            (table.to_owned(), row.to_owned(), unit.to_owned()),
            Some(entry),
        );
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/storage/outbox.md, Kept
    pub fn keep(&self, keep: &Keep, me: sequence::room::Author) {
        if keep.is_empty() {
            return;
        }
        let identity = self.txn.identity_key.read();
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.room_keep(&identity, self.room, keep));
        self.held(done);
        let me = me.packed();
        let done = self.txn.driver.keys(&mut |keys| {
            for kept in keep.frames.iter().filter(|kept| kept.author == me) {
                let (table, id) = crate::outbox::framed_key((self.room, me, u64::from(kept.turn)));
                let key = (table.as_str(), id.as_str());
                let Some(record) = crate::keyspace::rooms::frame_record(kept) else {
                    keys.item_delete(&identity, key)?;
                    continue;
                };
                let mut item = crate::outbox::ItemRecord::new(&identity);
                item.framed(key, &record);
                keys.item_write(&identity, key, item.finish())?;
            }
            Ok(())
        });
        self.held(done);
    }

    /// docs/spec/sync/peers.yaml, Verdict
    #[must_use]
    pub fn verdicts(&self, author: sequence::room::Author, turn: u32) -> Vec<crate::room::Verdict> {
        let author = author.packed();
        let identity = self.txn.identity_key.read();
        let done = self
            .txn
            .driver
            .keys(&mut |keys| keys.room_verdicts(&identity, self.room, (author, turn)));
        drop(identity);
        self.held(done).unwrap_or_default()
    }

    #[must_use]
    pub fn states(&self, rows: &[(String, String)]) -> Option<Vec<Option<RowState>>> {
        self.held(self.txn.room_states(rows))
    }

    /// docs/spec/sync/peers.yaml, Committed
    #[must_use]
    pub fn render(
        &self,
        rows: &[Render],
    ) -> Option<(Vec<(String, String)>, crate::store::Rendered)> {
        if rows.is_empty() {
            return Some((Vec::new(), crate::store::Rendered::default()));
        }
        self.held(self.txn.room_render(self.room, rows))
    }
}

/// docs/spec/storage/ids.md, First
fn row_key(row: &str) -> RowKey {
    RowKey::new(&Key::default().packed(row).into_bytes())
}
