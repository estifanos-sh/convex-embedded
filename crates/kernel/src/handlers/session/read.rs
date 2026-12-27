//! docs/spec/runtime/dispatch.yaml, Located, Handed

use std::sync::Arc;

use runtime::Stands;
use storage::{Built, Locus, MergeFieldDef, RunWrite, StorageError, TableDef, TablePlacement};
use value::{Object, Reader, Tag, Value, Writer};

use super::{
    Fault, Replied, Session, authored, given, invalid, page_fault, strings, system, system_only,
    text,
};
use crate::handlers::state::{Buffer, Decision};

/// docs/spec/runtime/dispatch.yaml, Located
pub(super) struct Aim<'v> {
    pub(super) id: &'v str,
    pub(super) row: value::RowId<'v>,
    pub(super) given: Option<&'v str>,
}

type Visit<'a> = dyn FnMut(Option<usize>, &str, Option<&[u8]>) + 'a;

impl<'v> Aim<'v> {
    pub(super) fn decode(argument: &'v Value, method: &str, missing: &str) -> Result<Self, Fault> {
        let id = text(argument, "id").ok_or_else(|| invalid(missing))?;
        let row = value::RowId::decode(id).ok_or_else(|| undecodable(method, id))?;
        let given = given(argument, "table").and_then(Value::as_str);
        Ok(Self { id, row, given })
    }
}

/// docs/spec/runtime/dispatch.yaml, Located
pub(super) enum Target<'v> {
    Filed(Locus<'v>),
    Stray(&'v str),
    /// docs/spec/storage/ids.md, Unnamed
    Unmapped,
}

/// docs/spec/runtime/dispatch.yaml, Located
enum Located {
    /// docs/spec/runtime/dispatch.yaml, Located; docs/spec/storage/ids.md, Unlanded
    Row(Arc<TableDef>, String),
    /// docs/spec/runtime/dispatch.yaml, Located
    Answered(Vec<u8>),
}

/// docs/spec/runtime/dispatch.yaml, Located
#[cold]
#[optimize(size)]
#[inline(never)]
fn undecodable(method: &str, id: &str) -> Fault {
    let reason = value::Hosted::read(id)
        .err()
        .map_or_else(String::new, |reason| reason.to_string());
    invalid(&format!(
        "Invalid argument `id` for `db.{method}`: {reason}"
    ))
}

/// docs/spec/runtime/dispatch.yaml, Located
#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn mismatch(method: &str, table: &str, actual: &str) -> Fault {
    invalid(&format!(
        "Invalid argument `id` for `db.{method}`: expected to be an Id<\"{table}\">, got Id<\"{actual}\"> instead."
    ))
}

impl Session<'_, '_> {
    /// docs/spec/runtime/dispatch.yaml, Located
    pub(super) fn tabled(&self, aim: &Aim<'_>) -> Result<Option<String>, Fault> {
        match aim.given.or_else(|| aim.row.table()) {
            Some(table) => Ok(Some(table.to_owned())),
            None => self.env.store.ids().owner(aim.row).map_err(authored),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    pub(super) fn target<'v>(
        &self,
        table: &str,
        def: &TableDef,
        row: value::RowId<'v>,
    ) -> Result<Target<'v>, Fault> {
        let minted = match row {
            value::RowId::Minted { table: minted, .. } => {
                if minted != table && minted != def.name {
                    return Ok(Target::Stray(minted));
                }
                Some(minted)
            }
            value::RowId::Hosted { .. } => None,
        };
        let store = self.env.store;
        let filing = store
            .ids()
            .resolve(minted.unwrap_or(&def.name), row)
            .map_err(authored)?;
        Ok(match (minted, filing) {
            (None, Locus::Unbound { .. }) => Target::Unmapped,
            (_, filing) => Target::Filed(filing),
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    pub(super) fn foreign(
        &self,
        method: &str,
        named: Option<&str>,
        row: value::RowId<'_>,
    ) -> Result<(), Fault> {
        let Some(named) = named else {
            return Ok(());
        };
        match self.env.store.ids().owner(row).map_err(authored)? {
            Some(actual) if actual != named => Err(mismatch(method, named, &actual)),
            _ => Ok(()),
        }
    }

    pub(crate) fn get(&mut self, argument: &Value) -> Result<Value, Fault> {
        let row = match self.locate(argument)? {
            Located::Answered(row) => Some(row),
            Located::Row(def, local) => self.row_of(&def, &local)?,
        };
        row.map_or(Ok(Value::Null), |row| {
            Value::decode(&row).map_err(|refusal| page_fault(&refusal))
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    #[inline(never)]
    pub(super) fn got(&mut self, argument: &Value) -> Result<Replied, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("get");
        let (row, handed) = match self.locate(argument)? {
            Located::Answered(row) => (row, None),
            Located::Row(def, local) => match self.row_of(&def, &local)? {
                Some(row) => {
                    let mut handed = Buffer::default();
                    let end = row.len();
                    handed.replace(row, vec![end]);
                    Self::hand(&def, &mut handed)?;
                    self.place(&def.name, &handed)?;
                    let held = handed.handing();
                    (handed.bytes(), held)
                }
                None => (vec![Tag::NULL], None),
            },
        };
        Ok(Replied {
            value: Value::Object(Object::new()).encode(),
            row: Some(row),
            handed: handed.map(|handed| (handed, "row")),
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    fn locate(&mut self, argument: &Value) -> Result<Located, Fault> {
        let asked_system = argument.get("system").and_then(Value::as_bool) == Some(true);
        let method = if asked_system { "system.get" } else { "get" };
        let aim = Aim::decode(argument, method, "get names an id")?;
        if asked_system {
            return self.system_get(aim.given, aim.id).map(Located::Answered);
        }
        let null = || Located::Answered(vec![Tag::NULL]);
        let Some(table) = self.tabled(&aim)?.filter(|table| !table.is_empty()) else {
            // docs/spec/storage/ids.md, Unlanded
            if !self.writing() {
                self.state.reads.tracker.unnamed(vec![aim.id.to_owned()]);
                self.state.reads.tracker.paired(aim.id);
            }
            if matches!(aim.row, value::RowId::Hosted { .. }) {
                self.withhold("hosted", aim.id)?;
            }
            return Ok(null());
        };
        if system(&table) {
            return Err(system_only());
        }
        let def = self.def(&table)?;
        self.view(&def)?;
        self.state
            .meter
            .point(&def.name, aim.id)
            .map_err(authored)?;
        match self.target(&table, &def, aim.row)? {
            Target::Stray(minted) => Err(mismatch("get", &table, minted)),
            Target::Unmapped => {
                self.foreign("get", aim.given, aim.row)?;
                if !self.writing() {
                    self.state.reads.tracker.doc(&def.name, aim.id);
                    self.state.reads.tracker.paired(aim.id);
                }
                // docs/spec/mutations/online.yaml, Crossed
                self.state.reads.tracker.unvouched |= def.placement == TablePlacement::Replicated;
                self.withhold(&def.name, aim.id)?;
                Ok(null())
            }
            Target::Filed(filing) => {
                if matches!(filing, Locus::Unbound { .. }) {
                    self.state.reads.tracker.unnamed(vec![aim.id.to_owned()]);
                }
                Ok(Located::Row(def, filing.into_id()))
            }
        }
    }

    /// docs/spec/queries/watches.yaml, Named; docs/spec/mutations/online.yaml, Unheld
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn unstored(&mut self, table: &str, id: &str) -> Result<bool, Fault> {
        let store = self.env.store;
        if store.ids().unstored(table, id).map_err(authored)? {
            return Ok(true);
        }
        let Some(row @ value::RowId::Minted { .. }) = value::RowId::decode(id) else {
            return Ok(false);
        };
        if self.def(table)?.placement != TablePlacement::Replicated {
            return Ok(false);
        }
        let ids = store.ids();
        let filing = ids.resolve(table, row).map_err(authored)?;
        Ok(matches!(filing, Locus::Unbound { .. })
            && !ids.pending(table, filing.id()).map_err(authored)?
            && ids.foreign(id).map_err(authored)?
            && crate::handlers::ids::at(store, table, id, |doc| store.documents().row(doc))
                .map_err(authored)?
                .is_none())
    }

    /// docs/spec/runtime/dispatch.yaml, Located; docs/spec/queries/watches.yaml, Named; docs/spec/fields/disclosure.yaml, Withheld; docs/spec/mutations/online.yaml, Unheld
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn withhold(&mut self, table: &str, id: &str) -> Result<(), Fault> {
        self.state.reads.tracker.unreturned = true;
        let Some(mutation) = self.writer() else {
            return Ok(());
        };
        mutation.standing = Decision::Forwarded;
        Err(authored(StorageError::Unheld(format!("{table} row {id}"))))
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(super) fn unwritten(&mut self, write: &RunWrite, failed: StorageError) -> Fault {
        let (RunWrite::Patch { table, id, .. }
        | RunWrite::Replace { table, id, .. }
        | RunWrite::Delete { table, id, .. }) = write
        else {
            return authored(failed);
        };
        match self.unstored(table, id) {
            Ok(true) => self
                .withhold(table, id)
                .map_or_else(|fault| fault, |()| authored(failed)),
            _ => authored(failed),
        }
    }

    /// docs/spec/queries/watches.yaml, Named; docs/spec/mutations/online.yaml, Unheld
    fn missed(&mut self, table: &str, id: &str) -> Result<(), Fault> {
        if self.unstored(table, id)? {
            self.withhold(table, id)?;
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    fn row_of(&mut self, def: &Arc<TableDef>, id: &str) -> Result<Option<Vec<u8>>, Fault> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("get row_of");
        self.meet(def, false)?;
        let replicated = def.placement == TablePlacement::Replicated;
        if self.writing() {
            let read = self.written(def, id)?;
            if read.is_some() {
                self.state.reads.tracker.doc(&def.name, id);
            } else {
                // docs/spec/mutations/online.yaml, Crossed
                self.state.reads.tracker.unvouched |= replicated;
            }
            return Ok(read);
        }
        self.state.reads.tracker.doc(&def.name, id);
        let store = self.env.store;
        let stored =
            crate::handlers::ids::at(store, &def.name, id, |doc| store.documents().row(doc))
                .map_err(|error| self.unread(def, error))?;
        self.state.reads.tracker.read_point(stored.is_some(), id);
        let Some((row, fields)) = stored else {
            // docs/spec/mutations/online.yaml, Crossed
            self.state.reads.tracker.unvouched |= replicated;
            self.missed(&def.name, id)?;
            return Ok(None);
        };
        let size = storage::DocumentSize::sized(fields, self.hosted(def)?);
        self.state.meter.read(&def.name, size).map_err(authored)?;
        Ok(Some(row))
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    pub(super) fn written(&mut self, def: &TableDef, id: &str) -> Result<Option<Vec<u8>>, Fault> {
        let Some(read) = self
            .env
            .store
            .writes()
            .run()
            .read(&def.name, id)
            .map_err(authored)?
        else {
            self.missed(&def.name, id)?;
            return Ok(None);
        };
        self.state
            .meter
            .rows(&def.name, 1, read.size)
            .map_err(authored)?;
        Ok(Some(read.row))
    }

    #[inline(never)]
    pub(super) fn normalize(&mut self, argument: &Value) -> Result<Value, Fault> {
        let table = text(argument, "table").unwrap_or("");
        let id = text(argument, "id").unwrap_or("");
        let def = if system(table) {
            None
        } else {
            let def = self.def(table)?;
            self.view(&def)?;
            Some(def)
        };
        let name = def.as_ref().map_or(table, |def| def.name.as_str());
        Ok(match value::RowId::decode(id) {
            Some(row @ value::RowId::Minted { table: minted, .. })
                if minted == table || minted == name =>
            {
                let filing = self
                    .env
                    .store
                    .ids()
                    .resolve(minted, row)
                    .map_err(authored)?;
                // docs/spec/storage/ids.md, Normalize
                if def.is_none()
                    && matches!(filing, Locus::Unbound { .. })
                    && !self.minted_here(minted, id)
                {
                    Value::Null
                } else {
                    Value::String(filing.into_id())
                }
            }
            Some(row @ value::RowId::Hosted { number: held, .. }) => {
                let ids = self.env.store.ids();
                let number = ids.hosted_number(name).map_err(authored)?;
                let owner = match number {
                    Some(_) => None,
                    None => ids.owner(row).map_err(authored)?,
                };
                if number.is_some_and(|number| number != held)
                    || owner.is_some_and(|owner| owner != name)
                {
                    Value::Null
                } else {
                    Value::String(self.mapped(name, row)?.unwrap_or_else(|| id.to_owned()))
                }
            }
            _ => Value::Null,
        })
    }

    /// docs/spec/runtime/dispatch.yaml, Located
    fn minted_here(&self, table: &str, id: &str) -> bool {
        self.writing()
            && match table {
                "_storage" => self
                    .effects()
                    .is_some_and(|effects| effects.files.contains(id)),
                "_scheduled_functions" => self
                    .effects()
                    .is_some_and(|effects| effects.schedules.contains(id)),
                _ => self.env.store.writes().run().minted(table, id),
            }
    }

    /// docs/spec/runtime/dispatch.yaml, Handed; docs/spec/fields/disclosure.yaml, Absent
    pub(crate) fn hand(def: &TableDef, rows: &mut Buffer) -> Result<(), Fault> {
        rows.handed.stands.clear();
        rows.handed.roots.clear();
        if def.merge_fields.is_empty() || def.name.starts_with('_') {
            return Ok(());
        }
        let mut roots: Vec<&MergeFieldDef> = def.merge_fields.iter().collect();
        roots.sort_unstable_by(|left, right| left.field.cmp(&right.field));
        let width = roots.len();
        let count = rows.len();
        let mut stands = vec![Stands::Absent; count * width];
        for (row, stands) in rows.rows().zip(stands.chunks_mut(width)) {
            if row.first() != Some(&Tag::OBJECT) {
                continue;
            }
            Self::rooted(row, &roots, &mut |place, _, held| {
                if let Some(place) = place {
                    stands[place] = match (held, roots[place].optional) {
                        (Some(_), _) => Stands::Held,
                        (None, false) => Stands::Unbuilt,
                        (None, true) => Stands::Absent,
                    };
                }
            })
            .map_err(|refusal| page_fault(&refusal))?;
        }
        if stands.contains(&Stands::Unbuilt) {
            // docs/spec/runtime/dispatch.yaml, Handed
            let mut bytes = Vec::new();
            let mut ends = Vec::with_capacity(count);
            let mut body = Vec::new();
            for (row, stands) in rows.rows().zip(stands.chunks(width)) {
                if stands.contains(&Stands::Unbuilt) {
                    body.clear();
                    let mut fields = 0;
                    Self::rooted(row, &roots, &mut |place, name, held| {
                        let value = match held {
                            Some(value) => value,
                            None if place.is_some_and(|at| stands[at] == Stands::Unbuilt) => {
                                &[Tag::NULL]
                            }
                            None => return,
                        };
                        fields += 1;
                        Writer::varint(&mut body, name.len() as u64);
                        body.extend_from_slice(name.as_bytes());
                        body.extend_from_slice(value);
                    })
                    .map_err(|refusal| page_fault(&refusal))?;
                    bytes.push(Tag::OBJECT);
                    Writer::varint(&mut bytes, fields);
                    bytes.extend_from_slice(&body);
                } else {
                    bytes.extend_from_slice(row);
                }
                ends.push(bytes.len());
            }
            rows.replace(bytes, ends);
        }
        rows.handed.table.clone_from(&def.name);
        rows.handed.roots = roots
            .iter()
            .map(|root| runtime::Root {
                key: root.field.clone(),
                names: vec![root.field.clone()],
            })
            .collect();
        rows.handed.stands = stands;
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    fn rooted(
        row: &[u8],
        roots: &[&MergeFieldDef],
        visit: &mut Visit<'_>,
    ) -> Result<(), value::Refusal> {
        let mut input = Reader::new(row);
        input.byte()?;
        let mut roots = roots.iter().enumerate().peekable();
        for _ in 0..input.count()? {
            let name = input.text()?;
            let value = Value::span(&mut input)?;
            while let Some((place, root)) = roots.next_if(|(_, root)| root.field.as_str() < name) {
                visit(Some(place), &root.field, None);
            }
            let place = roots.next_if(|(_, root)| root.field == name);
            visit(place.map(|(place, _)| place), name, Some(value));
        }
        for (place, root) in roots {
            visit(Some(place), &root.field, None);
        }
        input.finish()
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    #[inline(never)]
    pub(super) fn built(&mut self, argument: &Value) -> Result<Value, Fault> {
        let table = text(argument, "table").unwrap_or("");
        let list = |name| {
            argument
                .get(name)
                .and_then(Value::as_array)
                .unwrap_or_default()
        };
        let rows: Vec<(String, f64)> = list("ids")
            .iter()
            .zip(list("times"))
            .filter_map(|(id, time)| match (id, time) {
                (Value::String(id), Value::Float64(time)) => Some((id.clone(), *time)),
                _ => None,
            })
            .collect();
        let fields = strings(argument, "fields");
        let root = fields.first().map_or_default(String::as_str);
        let builds = self
            .env
            .store
            .documents()
            .built(table, &rows, text(argument, "read"), root, &fields)
            .map_err(authored)?;
        self.state.reads.tracker.unnamed(builds.unnamed);
        let mut at = Vec::with_capacity(builds.built.len());
        let mut values = Vec::with_capacity(builds.built.len());
        let mut pending = Vec::new();
        for (index, built) in builds.built.into_iter().enumerate() {
            match built {
                Built::Held(value) => {
                    at.push(Value::Float64(index as f64));
                    values.push(value);
                }
                Built::Unheld => pending.push(Value::Float64(index as f64)),
                Built::Absent => {}
            }
        }
        let mut out = Object::new();
        out.insert("at", Value::Array(at));
        out.insert("values", Value::Array(values));
        out.insert("pending", Value::Array(pending));
        Ok(Value::Object(out))
    }

    /// docs/spec/runtime/dispatch.yaml, Handed
    #[inline(never)]
    pub(super) fn disclose(&mut self, argument: &Value) -> Value {
        if let (Some(table), Some(field)) = (text(argument, "table"), text(argument, "field")) {
            self.state.reads.tracker.read(table, field);
        }
        Value::Null
    }
}
