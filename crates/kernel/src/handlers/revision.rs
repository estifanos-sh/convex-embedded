//! docs/spec/mutations/nested.yaml, Staged

use std::sync::Arc;

use storage::StorageError;
use storage::push::Checkpoint;
use storage::walk::Walk;
use value::{Domain, Hasher, Hex, Object, Value};

use super::meter::Reference;
use super::session::{Fault, Session, authored, fault, invalid, system, text, unsupported};

pub(super) const CREATE: &str = "_component/embedded/rev:create";
pub(super) const RETAIN: &str = "_component/embedded/rev:retain";
pub(super) const RESTORE: &str = "_component/embedded/rev:restore";

/// docs/spec/runtime/dispatch.yaml, Revised
struct Row {
    table: String,
    id: String,
    deleted: bool,
    value: Option<Value>,
}

impl Row {
    /// docs/spec/runtime/dispatch.yaml, Revised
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
    /// docs/spec/runtime/dispatch.yaml, Revised
    pub(super) fn revision_args(&mut self, name: &str, args: &mut Value) -> Result<(), Fault> {
        let operation = match name {
            CREATE => "create",
            RETAIN => "retain",
            _ => return Ok(()),
        };
        let expected = Row::of(args);
        if self.env.store.embedded().table(&expected.table).is_err() || system(&expected.table) {
            return Err(unsupported(&value::Reach::replicated(
                &value::Reach::revisions(&expected.table),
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
            let kept = self
                .env
                .store
                .embedded()
                .named(&expected.table)
                .map_err(authored)?;
            self.state
                .meter
                .addressed(&expected.id, kept, moved, true, references)
                .map_err(authored)?;
        }
        let def = self
            .env
            .store
            .embedded()
            .table(&expected.table)
            .map_err(authored)?;
        let Value::Object(fields) = args else {
            return Ok(());
        };
        fields.insert("revId", Value::String(rev_id.clone()));
        // docs/spec/mutations/revisions.yaml, Scope
        let scoped = expected.value.as_ref().zip(def.scope.as_deref());
        if let Some(scope @ Value::String(_)) = scoped.and_then(|(value, name)| value.get(name)) {
            fields.insert("scope", scope.clone());
        }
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

    /// docs/spec/runtime/dispatch.yaml, Revised
    #[inline(never)]
    pub(super) fn revision(&mut self, argument: &Value) -> Result<Value, Fault> {
        match text(argument, "step") {
            // docs/spec/runtime/dispatch.yaml, Revised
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
            // docs/spec/runtime/dispatch.yaml, Revised
            Some("refused") => {
                let mut revision = argument.get("revision").cloned().unwrap_or(Value::Null);
                // docs/spec/mutations/revisions.yaml, Replayed
                if let Value::Object(fields) = &mut revision {
                    fields.remove("call");
                }
                let local = self.revision_local(revision)?;
                // docs/spec/mutations/revisions.yaml, Own, Replayed
                if !storage::devices_own(text(&local, "revId")) {
                    return Ok(local);
                }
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

    /// docs/spec/runtime/dispatch.yaml, Revised
    pub(super) fn table_walk(&self, table: &str) -> Result<Option<Arc<Walk>>, Fault> {
        match self.env.store.embedded().walk(table) {
            Ok(walk) => Ok(walk),
            Err(StorageError::InvalidIdent(_)) => Ok(None),
            Err(error) => Err(authored(error)),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Revised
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

    /// docs/spec/mutations/revisions.yaml, Content
    fn revision_lineage(
        &self,
        table: &str,
        id: value::RowId<'_>,
        deleted: bool,
    ) -> Result<Option<String>, StorageError> {
        // docs/spec/storage/ids.md, Files
        let carried = !deleted && !table.starts_with('_');
        if carried || self.env.store.embedded().named(table)? {
            return match id {
                value::RowId::Hosted { .. } => self.env.store.id().lineage(table, id).map(Some),
                value::RowId::Minted { .. } => Ok(None),
            };
        }
        Ok(match id {
            value::RowId::Minted { .. } => self
                .env
                .store
                .id()
                .mapping(table, id)?
                .and_then(|mapping| mapping.convex_id().map(str::to_owned)),
            value::RowId::Hosted { .. } => None,
        })
    }

    /// docs/spec/fields/lineage.yaml, Filed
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
                let decoded = value::RowId::decode(id);
                let mut lineage = None;
                if let Some(row) = decoded {
                    for table in tables {
                        if let Some(named) = self.revision_lineage(table, row, false)?
                            && named != id
                        {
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
            .map_err(authored)?;
        }
        let lineage = match value::RowId::decode(&row.id) {
            Some(id) => self
                .revision_lineage(&row.table, id, row.deleted)
                .map_err(authored)?
                .unwrap_or_else(|| row.id.clone()),
            None => row.id.clone(),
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

    /// docs/spec/runtime/dispatch.yaml, Revised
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
        table
            .map(|table| self.env.store.embedded().named(table))
            .transpose()
    }

    /// docs/spec/runtime/dispatch.yaml, Revised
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
                super::ids::reached(self.env.store, tables, id)
            })
            .map_err(authored)?;
        }
        Ok(local)
    }
}
