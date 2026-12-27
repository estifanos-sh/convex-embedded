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
    state: Shown,
}

/// docs/spec/runtime/dispatch.yaml, Revised
#[derive(PartialEq)]
enum Shown {
    Deleted,
    Live(Option<Value>),
}

impl Row {
    /// docs/spec/runtime/dispatch.yaml, Revised
    fn of(fields: &Value) -> Self {
        let state = if fields.get("deleted").and_then(Value::as_bool) == Some(true) {
            Shown::Deleted
        } else {
            let value = fields.get("value");
            Shown::Live(
                value
                    .filter(|value| matches!(value, Value::Object(_)))
                    .cloned(),
            )
        };
        Self {
            table: text(fields, "table").unwrap_or("").to_owned(),
            id: text(fields, "rowId").unwrap_or("").to_owned(),
            state,
        }
    }

    fn value(&self) -> Option<&Value> {
        match &self.state {
            Shown::Deleted => None,
            Shown::Live(value) => value.as_ref(),
        }
    }

    fn deleted(&self) -> bool {
        matches!(self.state, Shown::Deleted)
    }

    fn displaced(self) -> Value {
        let deleted = self.deleted();
        let value = match self.state {
            Shown::Deleted => None,
            Shown::Live(value) => value,
        };
        let mut out = Object::from([
            ("table", Value::String(self.table)),
            ("rowId", Value::String(self.id)),
            ("deleted", Value::Boolean(deleted)),
            ("origin", Value::String("displaced".to_owned())),
        ]);
        out.extend(value.map(|value| ("value", value)));
        Value::Object(out)
    }
}

impl Session<'_, '_> {
    /// docs/spec/runtime/dispatch.yaml, Revised
    pub(super) fn revision_args(&mut self, name: &str, args: &mut Value) -> Result<(), Fault> {
        let (operation, created) = match name {
            CREATE => ("create", true),
            RETAIN => ("retain", false),
            _ => return Ok(()),
        };
        let expected = Row::of(args);
        let store = self.env.store;
        if store.embedded().table(&expected.table).is_err() || system(&expected.table) {
            return Err(unsupported(&value::Reach::replicated(
                &value::Reach::revisions(&expected.table),
            )));
        }
        if created && self.revision_current(&expected.table, &expected.id)?.state != expected.state
        {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "rev.create must match the document visible in the current transaction.",
            ));
        }
        let mut references = self.state.meter.replaying().then(Vec::new);
        let (rev_id, moved) = self.revision_address(&expected, references.as_mut())?;
        if let Some(references) = &references {
            let kept = store.embedded().named(&expected.table).map_err(authored)?;
            self.state
                .meter
                .addressed(&expected.id, kept, moved, true, references)
                .map_err(authored)?;
        }
        let def = store.embedded().table(&expected.table).map_err(authored)?;
        let Value::Object(fields) = args else {
            return Ok(());
        };
        fields.insert("revId", Value::String(rev_id.clone()));
        // docs/spec/mutations/revisions.yaml, Scope
        let scoped = expected.value().zip(def.scope.as_deref());
        if let Some(scope @ Value::String(_)) = scoped.and_then(|(value, name)| value.get(name)) {
            fields.insert("scope", scope.clone());
        }
        self.checkpoint(operation, expected.table, expected.id, Some(rev_id), None);
        if let Some(replay) = self.state.replay() {
            let named = Object::from([
                ("createdAt", Value::Float64(replay.created_at)),
                ("mutationId", Value::String(replay.mutation_id.clone())),
            ]);
            fields.insert("replay", Value::Object(named));
        }
        Ok(())
    }

    /// docs/spec/runtime/dispatch.yaml, Revised
    #[inline(never)]
    pub(super) fn revision(&mut self, argument: &Value) -> Result<Value, Fault> {
        match text(argument, "step") {
            Some("held") => self.revision_held(argument),
            Some("refused") => self.revision_refused(argument),
            _ => Err(invalid("a revision step names its step")),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Revised
    fn revision_held(&mut self, argument: &Value) -> Result<Value, Fault> {
        let table = text(argument, "table").unwrap_or("");
        let row_id = text(argument, "rowId").unwrap_or("");
        let displaced = self.revision_current(table, row_id)?;
        let target = Row::of(argument.get("held").unwrap_or(&Value::Null));
        if !target.table.is_empty() && target.state != displaced.state {
            return Ok(displaced.displaced());
        }
        self.checkpoint("retain", displaced.table, displaced.id, None, None);
        Ok(Value::Null)
    }

    /// docs/spec/runtime/dispatch.yaml, Revised
    fn revision_refused(&mut self, argument: &Value) -> Result<Value, Fault> {
        let mut revision = argument.get("revision").cloned().unwrap_or(Value::Null);
        // docs/spec/mutations/revisions.yaml, Replayed
        if let Value::Object(fields) = &mut revision {
            fields.remove("call");
        }
        let local = self.revision_local(revision)?;
        // docs/spec/mutations/revisions.yaml, Own, Replayed
        if storage::devices_own(text(&local, "revId")) {
            let table = text(&local, "table").unwrap_or("").to_owned();
            let row_id = text(&local, "rowId").unwrap_or("").to_owned();
            self.checkpoint("restore", table, row_id, None, Some(local.clone()));
        }
        Ok(local)
    }

    /// docs/spec/runtime/dispatch.yaml, Revised
    fn checkpoint(
        &mut self,
        operation: &str,
        table: String,
        row_id: String,
        rev_id: Option<String>,
        revision: Option<Value>,
    ) {
        let frame = self.state.frame();
        if let Some(replay) = self.state.replay_mut() {
            replay.checkpoints.push(Checkpoint {
                frame,
                operation: operation.to_owned(),
                table,
                row_id,
                rev_id,
                revision,
            });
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
        let named = Object::from([("id", Value::String(row_id.to_owned()))]);
        let state = match self.get(&Value::Object(named))? {
            Value::Object(document) => {
                let value: Object = document
                    .iter()
                    .filter(|(name, _)| !name.starts_with('_'))
                    .map(|(name, field)| (name, field.clone()))
                    .collect();
                Shown::Live(Some(Value::Object(value)))
            }
            _ => Shown::Deleted,
        };
        Ok(Row {
            table: table.to_owned(),
            id: row_id.to_owned(),
            state,
        })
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
        let kept = carried || self.env.store.embedded().named(table)?;
        Ok(match (kept, id) {
            (true, value::RowId::Hosted { .. }) => Some(self.env.store.ids().lineage(table, id)?),
            (false, value::RowId::Minted { .. }) => self
                .env
                .store
                .ids()
                .mapping(table, id)?
                .and_then(|mapping| mapping.convex_id().map(str::to_owned)),
            (true, value::RowId::Minted { .. }) | (false, value::RowId::Hosted { .. }) => None,
        })
    }

    /// docs/spec/fields/lineage.yaml, Filed
    fn revision_address(
        &self,
        row: &Row,
        mut references: Option<&mut Vec<Reference>>,
    ) -> Result<(String, bool), Fault> {
        let mut value = row.value().cloned();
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
        let filed = match value::RowId::decode(&row.id) {
            Some(id) => self
                .revision_lineage(&row.table, id, row.deleted())
                .map_err(authored)?,
            None => None,
        };
        let lineage = filed.unwrap_or_else(|| row.id.clone());
        let moved = lineage != row.id;
        let hashed = Object::from([
            ("table", Value::String(row.table.clone())),
            ("row", Value::String(lineage)),
            ("deleted", Value::Boolean(row.deleted())),
            ("value", value.unwrap_or(Value::Null)),
        ]);
        let mut address = Hasher::new(Domain::REVISION);
        address.fixed(&Value::Object(hashed).encode());
        let mut rev_id = Hex::encode(&address.finish()[..]);
        rev_id.truncate(32);
        Ok((rev_id, moved))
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
                    if self.env.store.ids().hosted_number(table)? == Some(number) {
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
