//! The revisions a replicated mutation makes: each `rev.create`, `rev.retain` and `rev.restore` it
//! calls is held under the content address of the row it names, as every replica names it, and a
//! mutation the deployment replays carries those calls as checkpoints, so the deployment's run
//! holds each revision under the id the device gave it (docs/spec/mutations/nested.yaml, Staged).

use std::sync::Arc;

use storage::push::Checkpoint;
use storage::walk::Walk;
use storage::{Filing, StorageError};
use value::{Domain, Hasher, Hex, Object, Value};

use super::meter::Reference;
use super::session::{Fault, Session, fault, invalid, system, text, typed, unsupported};

pub(super) const CREATE: &str = "_component/embedded/rev:create";
pub(super) const RETAIN: &str = "_component/embedded/rev:retain";
pub(super) const RESTORE: &str = "_component/embedded/rev:restore";

/// One row as a revision holds it: its value, or its absence.
struct Row {
    table: String,
    id: String,
    deleted: bool,
    value: Option<Value>,
}

impl Row {
    /// The row the arguments of a `rev` function name; an empty table names no revision.
    fn of(fields: &Value) -> Self {
        let deleted = fields.get("deleted").and_then(Value::as_bool) == Some(true);
        Self {
            table: text(fields, "table").unwrap_or("").to_owned(),
            id: text(fields, "rowId").unwrap_or("").to_owned(),
            deleted,
            value: fields
                .get("value")
                .filter(|value| !deleted && matches!(value, Value::Object(_)))
                .cloned(),
        }
    }

    fn arguments(&self) -> Object {
        let mut out = Object::new();
        out.insert("table", Value::String(self.table.clone()));
        out.insert("rowId", Value::String(self.id.clone()));
        out.insert("deleted", Value::Boolean(self.deleted));
        if let Some(value) = &self.value {
            out.insert("value", value.clone());
        }
        out
    }
}

impl Session<'_, '_> {
    /// Decorates the arguments of a component `rev` mutation a replicated mutation calls: the
    /// revision's content address, and with a replay the checkpoint that names it.
    pub(super) fn revision_args(&mut self, name: &str, args: &mut Value) -> Result<(), Fault> {
        let operation = match name {
            CREATE => "create",
            RETAIN => "retain",
            _ => return Ok(()),
        };
        let expected = Row::of(args);
        if self.env.store.table(&expected.table).is_err() || system(&expected.table) {
            return Err(unsupported(&format!(
                "Replicated functions cannot access revisions for non-replicated table {}.",
                expected.table
            )));
        }
        if operation == "create" {
            let current = self.revision_current(&expected.table, &expected.id)?;
            if current.deleted != expected.deleted
                || (!expected.deleted && current.value != expected.value)
            {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "rev.create must match the document visible in the current transaction.",
                ));
            }
        }
        let mut references = self.state.meter.replaying().then(Vec::new);
        let (rev_id, moved) = self.revision_address(&expected, references.as_mut())?;
        if let Some(references) = &references {
            let kept = self.env.store.named(&expected.table).map_err(typed)?;
            self.state
                .meter
                .addressed(&expected.id, kept, moved, true, references)
                .map_err(typed)?;
        }
        let Value::Object(fields) = args else {
            return Ok(());
        };
        fields.insert("revId", Value::String(rev_id.clone()));
        let frame = self.state.frame();
        if let Some(replay) = &mut self.state.replay {
            replay.checkpoints.push(Checkpoint {
                frame,
                operation: operation.to_owned(),
                table: expected.table,
                row_id: expected.id,
                rev_id: Some(rev_id),
                revision: None,
            });
            let mut named = Object::new();
            named.insert("createdAt", Value::Float64(replay.created_at));
            named.insert("mutationId", Value::String(replay.mutation_id.clone()));
            fields.insert("replay", Value::Object(named));
        }
        Ok(())
    }

    /// The port's `revision` operation, the steps of a restore the shim runs between calls.
    #[inline(never)]
    pub(super) fn revision(&mut self, argument: &Value) -> Result<Value, Fault> {
        match text(argument, "step") {
            // The revision a restore targets was read: when it differs from the row it overwrites,
            // the row is retained first, and the retain is the call the shim runs next; when it
            // does not, a replay names that decision as a retain checkpoint of no address.
            Some("held") => {
                let table = text(argument, "table").unwrap_or("");
                let row_id = text(argument, "rowId").unwrap_or("");
                let displaced = self.revision_current(table, row_id)?;
                let target = Row::of(argument.get("held").unwrap_or(&Value::Null));
                if !target.table.is_empty()
                    && (target.deleted != displaced.deleted || target.value != displaced.value)
                {
                    let mut retain = displaced.arguments();
                    retain.insert("origin", Value::String("displaced".to_owned()));
                    return Ok(Value::Object(retain));
                }
                let frame = self.state.frame();
                if let Some(replay) = &mut self.state.replay {
                    replay.checkpoints.push(Checkpoint {
                        frame,
                        operation: "retain".to_owned(),
                        table: displaced.table,
                        row_id: displaced.id,
                        rev_id: None,
                        revision: None,
                    });
                }
                Ok(Value::Null)
            }
            // A refused write the deployment may never have held: a replay carries the revision,
            // its ids the ones this replica maps to, and the handler writes its values again.
            Some("refused") => {
                let revision = argument.get("revision").cloned().unwrap_or(Value::Null);
                let local = self.revision_local(revision)?;
                let table = text(&local, "table").unwrap_or("").to_owned();
                let frame = self.state.frame();
                if let Some(replay) = &mut self.state.replay {
                    replay.checkpoints.push(Checkpoint {
                        frame,
                        operation: "restore".to_owned(),
                        row_id: text(&local, "rowId").unwrap_or("").to_owned(),
                        table,
                        rev_id: None,
                        revision: Some(local.clone()),
                    });
                }
                Ok(local)
            }
            _ => Err(invalid("a revision step names its step")),
        }
    }

    /// Where `table`'s document validator types an id; `None` for a table the schema does not
    /// declare.
    fn table_walk(&self, table: &str) -> Result<Option<Arc<Walk>>, Fault> {
        match self.env.store.walk(table) {
            Ok(walk) => Ok(walk),
            Err(StorageError::InvalidIdent(_)) => Ok(None),
            Err(error) => Err(typed(error)),
        }
    }

    /// The row as the transaction sees it now: its value, or its absence.
    fn revision_current(&mut self, table: &str, row_id: &str) -> Result<Row, Fault> {
        let mut named = Object::new();
        named.insert("id", Value::String(row_id.to_owned()));
        let found = self.get(&Value::Object(named))?;
        let mut row = Row {
            table: table.to_owned(),
            id: row_id.to_owned(),
            deleted: true,
            value: None,
        };
        if let Value::Object(document) = found {
            let mut value = Object::new();
            for (name, field) in document.iter().filter(|(name, _)| !name.starts_with('_')) {
                value.insert(name.as_ref(), field.clone());
            }
            row.deleted = false;
            row.value = Some(Value::Object(value));
        }
        Ok(row)
    }

    /// The revision's content address: its row and each id in its values named by lineage id, so
    /// one state of one row has one id on the device and the deployment alike; with whether the
    /// row's lineage is another id, and each id its values hold of a table a collaborative value
    /// may name going to `references`, the ids the deployment's lookup reads. A row of a table no
    /// collaborative value names keeps no lineage past its insert's settlement, so it is named by
    /// the id it is filed under and looked up by none (docs/spec/fields/lineage.yaml, Filed).
    fn revision_address(
        &self,
        row: &Row,
        mut references: Option<&mut Vec<Reference>>,
    ) -> Result<(String, bool), Fault> {
        let mut value = row.value.clone();
        if let Some(value) = &mut value
            && let Some(walk) = self.table_walk(&row.table)?
        {
            walk.rewrite(value, &mut |tables, id| {
                let mut lineage = None;
                let decoded = value::RowId::decode(id);
                if let Some(row @ value::RowId::Hosted { .. }) = decoded {
                    for table in tables {
                        if !self.env.store.named(table)? {
                            continue;
                        }
                        let named = self.env.store.id().lineage(table, row)?;
                        if named != id {
                            lineage = Some(named);
                            break;
                        }
                    }
                }
                if let Some(references) = references.as_deref_mut()
                    && self.typed(tables, decoded)?.is_some_and(|kept| kept)
                {
                    references.push(Reference {
                        id: id.to_owned(),
                        moved: lineage.is_some(),
                    });
                }
                Ok(lineage)
            })
            .map_err(typed)?;
        }
        let lineage = match value::RowId::decode(&row.id) {
            Some(id) if self.env.store.named(&row.table).map_err(typed)? => {
                self.env.store.id().lineage(&row.table, id).map_err(typed)?
            }
            _ => row.id.clone(),
        };
        let moved = lineage != row.id;
        let mut hashed = Object::new();
        hashed.insert("table", Value::String(row.table.clone()));
        hashed.insert("row", Value::String(lineage));
        hashed.insert("deleted", Value::Boolean(row.deleted));
        hashed.insert(
            "value",
            if row.deleted {
                Value::Null
            } else {
                value.unwrap_or(Value::Null)
            },
        );
        let mut address = Hasher::new(Domain::REVISION);
        address.fixed(&Value::Object(hashed).encode());
        Ok((
            Hex::encode(&address.finish()[..])
                .chars()
                .take(32)
                .collect(),
            moved,
        ))
    }

    /// Whether a collaborative value may name the one table `id` names of the `tables` its
    /// position allows: the table a replica minted it for, else the one table allowed, else the
    /// table whose hosted ids it decodes as; `None` where it names none of them.
    fn typed(
        &self,
        tables: &[String],
        id: Option<value::RowId<'_>>,
    ) -> Result<Option<bool>, StorageError> {
        let table = match (id, tables) {
            (Some(value::RowId::Minted { table, .. }), _)
                if tables.iter().any(|held| held == table) =>
            {
                Some(table)
            }
            (_, [table]) => Some(table.as_str()),
            (Some(value::RowId::Hosted { number, .. }), _) => {
                let mut found = None;
                for table in tables {
                    if self.env.store.id().hosted().number(table)? == Some(number) {
                        found = Some(table.as_str());
                        break;
                    }
                }
                found
            }
            _ => None,
        };
        table.map(|table| self.env.store.named(table)).transpose()
    }

    /// The revision with each id its table's validator types mapped to this replica's local one.
    fn revision_local(&self, revision: Value) -> Result<Value, Fault> {
        let table = text(&revision, "table").unwrap_or("").to_owned();
        let (Some(Value::Object(_)), Some(walk)) =
            (revision.get("value"), self.table_walk(&table)?)
        else {
            return Ok(revision);
        };
        let mut local = revision;
        if let Value::Object(fields) = &mut local
            && let Some(value) = fields.get_mut("value")
        {
            walk.rewrite(value, &mut |tables, id| {
                let Some(row @ value::RowId::Hosted { .. }) = value::RowId::decode(id) else {
                    return Ok(None);
                };
                for table in tables {
                    match self.env.store.id().resolve(table, row)? {
                        Filing::Unbound { .. } => {}
                        filing => return Ok(Some(filing.into_id())),
                    }
                }
                Ok(None)
            })
            .map_err(typed)?;
        }
        Ok(local)
    }
}
