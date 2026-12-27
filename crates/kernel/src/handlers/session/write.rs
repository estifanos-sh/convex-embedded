//! docs/spec/runtime/dispatch.yaml, Port, Metered

use std::borrow::Cow;

use storage::{RunWrite, StorageError, TableDef, TablePlacement};
use value::{Reader, Tag, Value, Writer};

use super::read::{Aim, Target, mismatch};
use super::{
    Fault, Session, authored, invalid, page_fault, system, system_only, text, unsupported,
};
use crate::handlers::meter::Metric;
use crate::handlers::registry::Scope;
use crate::handlers::state::Decision;

/// docs/spec/runtime/dispatch.yaml, Port
pub(super) enum Change<'a> {
    Rewrite(&'a [u8], Rewrite),
    Delete,
}

/// docs/spec/runtime/dispatch.yaml, Port
pub(super) enum Rewrite {
    Patch { unset: Vec<String> },
    Replace,
}

impl Rewrite {
    fn words(&self) -> (&'static str, &'static str) {
        match self {
            Self::Patch { .. } => ("patch", "Update"),
            Self::Replace => ("replace", "Replace"),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn refused(&self, def: &TableDef, table: &str, fields: &Document<'_>) -> Fault {
        unsupported(&match self {
            Self::Patch { .. } => {
                let field = fields.fields.first().map_or_default(|(name, _)| *name);
                format!(
                    "Local functions cannot write replicated field {}.{field}.",
                    def.name
                )
            }
            Self::Replace => format!("Local functions cannot replace replicated table {table}."),
        })
    }

    /// docs/spec/sync/keys.yaml, Moved
    fn drops(&self, name: &String) -> bool {
        match self {
            Self::Patch { unset } => unset.contains(name),
            Self::Replace => true,
        }
    }

    /// docs/spec/sync/peers.yaml, Departed
    fn touches(&self, fields: &Document<'_>, name: &str) -> bool {
        match self {
            Self::Patch { unset } => {
                fields.fields.iter().any(|(field, _)| *field == name)
                    || unset.iter().any(|field| field == name)
            }
            Self::Replace => true,
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Metered
    fn write(
        self,
        def: &TableDef,
        id: &str,
        root: bool,
        fields: &Document<'_>,
    ) -> (RunWrite, bool) {
        let (table, id) = (def.name.clone(), id.to_owned());
        match self {
            Self::Patch { unset } => {
                let deferred = fields
                    .fields
                    .iter()
                    .map(|(name, _)| *name)
                    .chain(unset.iter().map(String::as_str))
                    .filter(|name| *name != "_creationTime")
                    .all(|name| def.merge_fields.iter().any(|merged| merged.field == name));
                let write = RunWrite::Patch {
                    table,
                    id,
                    unset,
                    root,
                };
                (write, deferred)
            }
            Self::Replace => (RunWrite::Replace { table, id, root }, false),
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Port
pub(crate) struct Document<'a> {
    bytes: &'a [u8],
    pub(crate) fields: Vec<(&'a str, &'a [u8])>,
    removed: bool,
}

impl<'a> Document<'a> {
    /// docs/spec/runtime/dispatch.yaml, Port
    fn object(method: &str, bytes: &'a [u8]) -> Result<Self, Fault> {
        if bytes.first() != Some(&Tag::OBJECT) {
            return Err(invalid(&format!(
                "Invalid argument `value` for `db.{method}`: Value must be an Object"
            )));
        }
        let mut input = Reader::new(bytes);
        let mut fields = Vec::new();
        let mut read = || -> Result<(), value::Refusal> {
            input.byte()?;
            for _ in 0..input.count()? {
                let name = input.text()?;
                fields.push((name, Value::span(&mut input)?));
            }
            input.finish()
        };
        read().map_err(|refusal| page_fault(&refusal))?;
        Ok(Self {
            bytes,
            fields,
            removed: false,
        })
    }

    fn remove(&mut self, name: &str) -> Option<&'a [u8]> {
        let at = self.fields.iter().position(|(held, _)| *held == name)?;
        self.removed = true;
        Some(self.fields.remove(at).1)
    }

    /// docs/spec/runtime/dispatch.yaml, Port
    fn encode(&self) -> Cow<'a, [u8]> {
        if !self.removed {
            return Cow::Borrowed(self.bytes);
        }
        let mut out = Writer::new();
        out.byte(Tag::OBJECT);
        out.count(self.fields.len());
        for (name, value) in &self.fields {
            out.str(name);
            out.raw(value);
        }
        Cow::Owned(out.finish())
    }
}

/// docs/spec/runtime/dispatch.yaml, Located
#[cold]
#[optimize(size)]
#[inline(never)]
fn nonexistent(verb: &str, id: &str) -> Fault {
    invalid(&format!("{verb} on nonexistent document ID {id}"))
}

impl Session<'_, '_> {
    /// docs/spec/runtime/dispatch.yaml, Reached
    fn device_refused(&self, def: &TableDef) -> bool {
        self.state.device() && def.placement == TablePlacement::Replicated
    }

    #[inline(never)]
    pub(super) fn insert(&mut self, argument: &Value, document: &[u8]) -> Result<Value, Fault> {
        let table = text(argument, "table").unwrap_or("");
        if system(table) {
            return Err(invalid("System tables (prefixed with `_`) are read-only."));
        }
        let document = self.reached(table, document)?;
        let mut fields = Document::object("insert", &document)?;
        let def = self.def(table)?;
        self.view(&def)?;
        if self.device_refused(&def) {
            return Err(unsupported(&format!(
                "Local functions cannot insert replicated table {table}."
            )));
        }
        if self.env.sealer.membership(&def.name) {
            self.owing(table, "an insert into", true)?;
        }
        let id = self
            .env
            .ids
            .fresh(self.env.store, table)
            .map_err(authored)?;
        Self::own(&mut fields, &id)?;
        self.sealed_writes(&def.name, &id, &fields)?;
        let write = RunWrite::Insert {
            table: def.name.clone(),
            id: id.clone(),
            root: self.root(),
        };
        let value = fields.encode();
        let written = self.stage(&def, &write, &value, false, false)?;
        let named = self
            .env
            .store
            .embedded()
            .named(&def.name)
            .map_err(authored)?;
        let seat = self.env.sealer.seat((&def.name, &id), &value);
        let meter = &mut self.state.meter;
        meter
            .inserted(&def.name, &id, written.written, named)
            .map_err(authored)?;
        if let Some(seat) = seat {
            meter.seated(seat);
        }
        meter
            .merged(&def.name, &id, written.written, &written.merged, false)
            .map_err(authored)?;
        Ok(Value::String(id))
    }

    /// docs/spec/runtime/dispatch.yaml, Located, Port
    #[inline(never)]
    pub(super) fn change(&mut self, change: Change<'_>, argument: &Value) -> Result<Value, Fault> {
        let (method, verb) = match &change {
            Change::Rewrite(_, rewrite) => rewrite.words(),
            Change::Delete => ("delete", "Delete"),
        };
        let aim = Aim::decode(argument, method, "a write names an id")?;
        let Some(table) = self.tabled(&aim)? else {
            return Err(self.deployment(&format!("non-replicated row {}", aim.id)));
        };
        if matches!(change, Change::Rewrite(_, Rewrite::Patch { .. })) && system(&table) {
            return Err(system_only());
        }
        let def = self.def(&table)?;
        if matches!(change, Change::Rewrite(..)) {
            self.view(&def)?;
        }
        let local = match self.target(&table, &def, aim.row)? {
            Target::Filed(filing) => Ok(filing.into_id()),
            Target::Stray(minted) => Err(mismatch(method, &table, minted)),
            Target::Unmapped => {
                self.foreign(method, aim.given, aim.row)?;
                self.withhold(&def.name, aim.id)?;
                return Err(nonexistent(verb, aim.id));
            }
        };
        match change {
            Change::Rewrite(value, rewrite) => self.rewrite(&def, &table, &local?, value, rewrite),
            Change::Delete => self.delete(&def, &table, local),
        }?;
        Ok(Value::Null)
    }

    fn rewrite(
        &mut self,
        def: &TableDef,
        table: &str,
        id: &str,
        value: &[u8],
        rewrite: Rewrite,
    ) -> Result<(), Fault> {
        let document = self.reached(table, value)?;
        let mut fields = Document::object(rewrite.words().0, &document)?;
        Self::own(&mut fields, id)?;
        if self.device_refused(def) {
            return Err(rewrite.refused(def, table, &fields));
        }
        self.state.meter.point(&def.name, id).map_err(authored)?;
        self.moving(def, id, &fields, &rewrite)?;
        self.audienced(def, id, &fields, &rewrite)?;
        self.sealed_writes(&def.name, id, &fields)?;
        let root = self.root();
        let (write, deferred) = rewrite.write(def, id, root, &fields);
        // docs/spec/fields/log.yaml, Snapshot
        let credited = self.state.meter.credit(&def.name, id);
        let written = self.stage(def, &write, &fields.encode(), deferred, credited)?;
        self.state
            .meter
            .rewritten(
                &def.name,
                id,
                written.written,
                &written.merged,
                deferred && !written.presence,
                !def.merge_fields.is_empty(),
            )
            .map_err(authored)
    }

    fn delete(
        &mut self,
        def: &TableDef,
        table: &str,
        local: Result<String, Fault>,
    ) -> Result<(), Fault> {
        if self.device_refused(def) {
            return Err(unsupported(&format!(
                "Local functions cannot delete replicated table {table}."
            )));
        }
        let id = local?;
        self.state.meter.point(&def.name, &id).map_err(authored)?;
        if self.env.sealer.membership(&def.name) {
            self.owing(table, "a delete from", false)?;
            self.removable(def, &id, None)?;
        }
        let write = RunWrite::Delete {
            table: def.name.clone(),
            id: id.clone(),
            root: self.root(),
        };
        self.stage(def, &write, &[], false, false)?;
        let audience = self.env.sealer.audience(&def.name);
        self.state
            .meter
            .deleted(&def.name, &id, def.merge_fields.len(), audience)
            .map_err(authored)
    }

    /// docs/spec/runtime/dispatch.yaml, Reached
    fn root(&self) -> bool {
        self.state
            .top()
            .is_none_or(|frame| frame.scope == Scope::Root)
    }

    /// docs/spec/sync/keys.yaml, Owed
    fn owing(&mut self, table: &str, write: &str, adds: bool) -> Result<(), Fault> {
        let Some(mutation) = self.writer() else {
            return Ok(());
        };
        mutation.members = true;
        if matches!(mutation.standing, Decision::Forwarded) {
            return Err(authored(StorageError::Unheld(format!(
                "{write} {table} while the deployment would decide the call"
            ))));
        }
        if !self
            .env
            .sealer
            .owable(self.env.store.embedded(), adds)
            .map_err(Box::new)?
        {
            self.state.waits(crate::handlers::Unready::Unlanded);
            return Err(authored(StorageError::Unheld(format!(
                "{write} {table} before this device holds its keys"
            ))));
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Generation
    fn removable(&mut self, def: &TableDef, id: &str, held: Option<&Value>) -> Result<(), Fault> {
        let row = (def.name.clone(), id.to_owned());
        if self
            .writer()
            .is_none_or(|mutation| mutation.removable.contains(&row))
        {
            return Ok(());
        }
        let read;
        let before = if let Some(held) = held {
            held
        } else {
            let Some(bytes) = self.written(def, id)? else {
                return Ok(());
            };
            read = Value::decode(&bytes).map_err(|refusal| page_fault(&refusal))?;
            &read
        };
        self.env
            .sealer
            .removable(self.env.store, &def.name, before)
            .map_err(Box::new)?;
        if let Some(mutation) = self.writer() {
            mutation.removable.insert(row);
        }
        Ok(())
    }

    /// docs/spec/sync/keys.yaml, Moved
    fn moving(
        &mut self,
        def: &TableDef,
        id: &str,
        fields: &Document<'_>,
        rewrite: &Rewrite,
    ) -> Result<(), Fault> {
        let Some(named) = self.env.sealer.named(&def.name) else {
            return Ok(());
        };
        if !self.writing() {
            return Ok(());
        }
        let Some(current) = self.written(def, id)? else {
            return Ok(());
        };
        let current = Value::decode(&current).map_err(|refusal| page_fault(&refusal))?;
        let moves = named.iter().any(|name| {
            let held = current.get(name);
            match fields.fields.iter().find(|(field, _)| *field == name) {
                Some((_, bytes)) => Value::decode(bytes).ok().as_ref() != held,
                None => held.is_some() && rewrite.drops(name),
            }
        });
        if !moves {
            return Ok(());
        }
        self.owing(&def.name, "a write to", true)?;
        self.removable(def, id, Some(&current))
    }

    /// docs/spec/sync/peers.yaml, Departed
    fn audienced(
        &mut self,
        def: &TableDef,
        id: &str,
        fields: &Document<'_>,
        rewrite: &Rewrite,
    ) -> Result<(), Fault> {
        if self.writer().is_none_or(|mutation| {
            mutation
                .staged
                .audienced
                .iter()
                .any(|(table, row, _, _)| *table == def.name && row == id)
        }) {
            return Ok(());
        }
        let Some(audience) = self.env.sealer.audienced(&def.name) else {
            return Ok(());
        };
        if !rewrite.touches(fields, audience) {
            return Ok(());
        }
        let Some(read) = self
            .env
            .store
            .writes()
            .run()
            .read(&def.name, id)
            .map_err(authored)?
        else {
            return Ok(());
        };
        let before = Value::decode(&read.row).map_err(|refusal| page_fault(&refusal))?;
        let root = self.root();
        if let Some(mutation) = self.writer() {
            mutation
                .staged
                .audienced
                .push((def.name.clone(), id.to_owned(), before, root));
        }
        Ok(())
    }

    /// docs/spec/storage/ids.md, Reached
    fn reached<'d>(&self, table: &str, document: &'d [u8]) -> Result<Cow<'d, [u8]>, Fault> {
        if document.first() != Some(&Tag::OBJECT) {
            return Ok(Cow::Borrowed(document));
        }
        let Some(walk) = self.table_walk(table)? else {
            return Ok(Cow::Borrowed(document));
        };
        Ok(walk
            .rewrite_encoded(document, &mut |tables, id| {
                crate::handlers::ids::reached(self.env.store, tables, id)
            })
            .map_err(authored)?
            .map_or(Cow::Borrowed(document), Cow::Owned))
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    fn own(fields: &mut Document<'_>, id: &str) -> Result<(), Fault> {
        let Some(named) = fields.remove("_id") else {
            return Ok(());
        };
        let named = Value::decode(named).map_err(|_| crate::handlers::unread())?;
        if named.as_str() == Some(id) {
            return Ok(());
        }
        Err(invalid(&format!(
            "Provided document ID \"{id}\" doesn't match '_id' field {named}"
        )))
    }

    /// docs/spec/runtime/dispatch.yaml, Port, Metered
    fn charged(
        &mut self,
        def: &TableDef,
        write: &RunWrite,
        value: &[u8],
        deferred: bool,
    ) -> Result<storage::RunWritten, Fault> {
        let reads = !matches!(write, RunWrite::Insert { .. });
        let cost = [(Metric::DocumentsWritten, 1), (Metric::DocumentsRead, 1)];
        let reserved = 1 + usize::from(reads && !deferred);
        self.state
            .meter
            .reserve(&cost[..reserved])
            .map_err(authored)?;
        let room = self.state.meter.room();
        let written = self
            .env
            .store
            .writes()
            .run()
            .write(
                write,
                storage::RunRoom {
                    read: room.read,
                    written: room.written,
                    audience: self.env.sealer.audienced(&def.name),
                },
                value,
            )
            .map_err(|failed| self.unwritten(write, failed))?;
        // docs/spec/fields/log.yaml, Snapshot
        if reads && written.read > 0 {
            self.state
                .meter
                .rows(&def.name, 1, written.read)
                .map_err(authored)?;
        }
        Ok(written)
    }

    /// docs/spec/runtime/dispatch.yaml, Port, Metered
    fn stage(
        &mut self,
        def: &TableDef,
        write: &RunWrite,
        value: &[u8],
        deferred: bool,
        credited: bool,
    ) -> Result<storage::RunWritten, Fault> {
        let written = self.charged(def, write, value, deferred);
        // docs/spec/fields/log.yaml, Snapshot
        if credited && !written.as_ref().is_ok_and(|written| written.read > 0) {
            self.state.meter.debit();
        }
        let written = written?;
        self.state.meter.write(written.written).map_err(authored)?;
        Ok(written)
    }
}
