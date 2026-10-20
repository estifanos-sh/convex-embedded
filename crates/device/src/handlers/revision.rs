//! The revisions a replicated mutation makes: each `rev.create`, `rev.retain` and `rev.restore` it
//! calls is held under the content address of the row it names, as every replica names it, and a
//! mutation the deployment replays carries those calls as checkpoints, so the deployment's run
//! holds each revision under the id the device gave it (`docs/laws/settlement.md`, Revisions).

use storage::push::Checkpoint;
use storage::walk::Walk;
use storage::{IdMappingContent, StorageError};
use value::{Domain, Hasher, Hex, Object, Value};

use super::ids;
use super::session::{fault, invalid, system, text, typed, unsupported, Fault, Session};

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

/// The JSON pointer's position in `value`, when it holds one.
fn pointer<'v>(value: &'v Value, path: &str) -> Option<&'v Value> {
    let mut at = value;
    for segment in path.split('/').skip(1) {
        let name = segment.replace("~1", "/").replace("~0", "~");
        at = match at {
            Value::Object(fields) => fields.get(&name)?,
            Value::Array(items) => items.get(name.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(at)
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
        let rev_id = self.revision_address(&expected)?;
        let Value::Object(fields) = args else {
            return Ok(());
        };
        fields.insert("revId", Value::String(rev_id.clone()));
        if let Some(replay) = &mut self.state.replay {
            let ordinal = replay.checkpoints.len();
            replay.checkpoints.push(Checkpoint {
                operation: operation.to_owned(),
                table: expected.table,
                row_id: expected.id,
                rev_id: Some(rev_id),
                revision: None,
                id_paths: Vec::new(),
            });
            let mut named = Object::new();
            named.insert("createdAt", Value::Float64(replay.created_at));
            named.insert("mutationId", Value::String(replay.mutation_id.clone()));
            #[expect(clippy::cast_precision_loss, reason = "an ordinal is a count of calls")]
            named.insert("ordinal", Value::Float64(ordinal as f64));
            fields.insert("replay", Value::Object(named));
        }
        Ok(())
    }

    /// The port's `revision` operation, the steps of a restore the shim runs between calls.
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
                if let Some(replay) = &mut self.state.replay {
                    replay.checkpoints.push(Checkpoint {
                        operation: "retain".to_owned(),
                        table: displaced.table,
                        row_id: displaced.id,
                        rev_id: None,
                        revision: None,
                        id_paths: Vec::new(),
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
                let id_paths = self.revision_paths(&table, &local);
                if let Some(replay) = &mut self.state.replay {
                    replay.checkpoints.push(Checkpoint {
                        operation: "restore".to_owned(),
                        row_id: text(&local, "rowId").unwrap_or("").to_owned(),
                        table,
                        rev_id: None,
                        revision: Some(local.clone()),
                        id_paths,
                    });
                }
                Ok(local)
            }
            _ => Err(invalid("a revision step names its step")),
        }
    }

    /// The id every replica names a row by, its lineage id: a row pulled from the deployment under
    /// the id a pull gives it by its hosted id, any other by the id this replica holds it under.
    pub(super) fn lineage_of(&self, table: &str, id: &str) -> Result<String, StorageError> {
        if ids::owner(id) != Some(table) {
            return Ok(id.to_owned());
        }
        let mapping = self.env.store.id().read(table, id)?;
        Ok(match mapping.map(|held| held.mapping) {
            Some(IdMappingContent::Mapped { convex_id })
                if storage::remote_doc_id_encode(table, &convex_id) == id =>
            {
                convex_id
            }
            _ => id.to_owned(),
        })
    }

    /// Where `table`'s document validator types an id.
    fn table_walk(&self, table: &str) -> Option<Walk> {
        let def = self.env.store.table(table).ok()?;
        Walk::compile(&def.document.as_ref()?.value().ok()?)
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
    /// one state of one row has one id on the device and the deployment alike.
    fn revision_address(&self, row: &Row) -> Result<String, Fault> {
        let mut value = row.value.clone();
        if let Some(value) = &mut value {
            if let Some(walk) = self.table_walk(&row.table) {
                walk.rewrite(value, &mut |tables, id| {
                    ids::owner(id)
                        .filter(|table| tables.iter().any(|held| held == table))
                        .map(|table| self.lineage_of(table, id))
                        .transpose()
                })
                .map_err(typed)?;
            }
        }
        let mut hashed = Object::new();
        hashed.insert("table", Value::String(row.table.clone()));
        hashed.insert(
            "row",
            Value::String(self.lineage_of(&row.table, &row.id).map_err(typed)?),
        );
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
        Ok(Hex::encode(&address.finish()[..])
            .chars()
            .take(32)
            .collect())
    }

    /// The revision with each id its table's validator types mapped to this replica's local one.
    fn revision_local(&self, revision: Value) -> Result<Value, Fault> {
        let table = text(&revision, "table").unwrap_or("").to_owned();
        let (Some(Value::Object(_)), Some(walk)) = (revision.get("value"), self.table_walk(&table))
        else {
            return Ok(revision);
        };
        let mut local = revision;
        if let Value::Object(fields) = &mut local {
            if let Some(value) = fields.get_mut("value") {
                walk.rewrite(value, &mut |tables, id| {
                    if ids::owner(id).is_some() {
                        return Ok(None);
                    }
                    tables
                        .iter()
                        .find_map(|table| {
                            self.env
                                .store
                                .id()
                                .hosted()
                                .read(table, id)
                                .map(|found| found.map(|mapping| mapping.local_id))
                                .transpose()
                        })
                        .transpose()
                })
                .map_err(typed)?;
            }
        }
        Ok(local)
    }

    /// Where the revision's value names a local id, which a push maps to its hosted one.
    fn revision_paths(&self, table: &str, revision: &Value) -> Vec<String> {
        let (Some(walk), Some(value)) = (self.table_walk(table), revision.get("value")) else {
            return Vec::new();
        };
        let mut paths = Vec::new();
        walk.references(value, "", &mut paths);
        paths
            .into_iter()
            .filter(|path| {
                pointer(value, path)
                    .and_then(Value::as_str)
                    .is_some_and(|id| ids::owner(id).is_some())
            })
            .map(|path| format!("/value{path}"))
            .collect()
    }
}
