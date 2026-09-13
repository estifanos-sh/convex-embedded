#[cfg(any(test, feature = "testkit"))]
use super::combine_rollback;
use super::{blob_at, lock, real_at, sql, text_at, text_value, EmbeddedStore, OriginKind, Value};

use rustc_hash::FxHashSet;

use crate::error::StorageError;
use crate::types::{RemoteMember, ResultEntry};

pub(super) fn result_disclosed_rows(
    result: Option<&ResultEntry>,
) -> Result<FxHashSet<RemoteMember>, StorageError> {
    let Some(entry) = result else {
        return Ok(FxHashSet::default());
    };
    result_disclosed_rows_from_paths(&entry.paths)
}

pub(super) fn result_disclosed_rows_from_paths(
    paths: &[u8],
) -> Result<FxHashSet<RemoteMember>, StorageError> {
    let decoded = result_paths_decode(paths)?;
    let mut owned = FxHashSet::default();
    for value in decoded.rows.iter().chain(decoded.members.iter()) {
        if let (Some(table), Some(server_document_id)) = (
            value.get("table").and_then(serde_json::Value::as_str),
            value.get("rowId").and_then(serde_json::Value::as_str),
        ) {
            owned.insert(RemoteMember {
                table: table.to_owned(),
                server_document_id: server_document_id.to_owned(),
            });
        }
    }
    Ok(owned)
}

struct ResultPaths {
    rows: Vec<serde_json::Value>,
    members: Vec<serde_json::Value>,
}

#[derive(serde::Serialize)]
struct ResultPathsWrite<'a> {
    rows: &'a [serde_json::Value],
    members: Vec<ResultPathsMember<'a>>,
}

#[derive(serde::Serialize)]
struct ResultPathsMember<'a> {
    table: &'a str,
    #[serde(rename = "rowId")]
    server_document_id: &'a str,
}

fn result_paths_decode(paths: &[u8]) -> Result<ResultPaths, StorageError> {
    let decode = |got: String| StorageError::Decode {
        expected: "retained result paths",
        index: 0,
        got,
    };
    let value = serde_json::from_slice::<serde_json::Value>(paths)
        .map_err(|error| decode(error.to_string()))?;
    match value {
        serde_json::Value::Array(rows) => Ok(ResultPaths {
            rows,
            members: Vec::new(),
        }),
        serde_json::Value::Object(mut fields) => {
            let mut array = |name: &str| match fields.remove(name) {
                Some(serde_json::Value::Array(values)) => Ok(values),
                None => Ok(Vec::new()),
                Some(_) => Err(decode(format!("non-array {name}"))),
            };
            let rows = array("rows")?;
            let members = array("members")?;
            Ok(ResultPaths { rows, members })
        }
        _ => Err(decode("non-array".to_owned())),
    }
}

pub(super) fn result_paths_encode(
    paths: &[u8],
    members: &[RemoteMember],
) -> Result<Vec<u8>, StorageError> {
    let rows = result_paths_decode(paths)?.rows;
    let mut members = members.to_vec();
    members.sort_by(|left, right| {
        (&left.table, &left.server_document_id).cmp(&(&right.table, &right.server_document_id))
    });
    let members = members
        .iter()
        .map(|member| ResultPathsMember {
            table: &member.table,
            server_document_id: &member.server_document_id,
        })
        .collect::<Vec<_>>();
    serde_json::to_vec(&ResultPathsWrite {
        rows: &rows,
        members,
    })
    .map_err(|error| StorageError::Decode {
        expected: "retained result paths",
        index: 0,
        got: error.to_string(),
    })
}

impl EmbeddedStore {
    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn result_write_in_page_for_test(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        match self.result_write_unlocked(entry) {
            Ok(written) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(written),
                Err(error) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    self.remote_subscription_state_cache_clear_unlocked();
                    Err(combine_rollback(error, rolled))
                }
            },
            Err(error) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                self.remote_subscription_state_cache_clear_unlocked();
                Err(combine_rollback(error, rolled))
            }
        }
    }

    pub fn result_read(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.result_read_unlocked(key)
    }

    pub(super) fn result_read_unlocked(
        &self,
        key: &str,
    ) -> Result<Option<ResultEntry>, StorageError> {
        self.driver.run_row(
            sql::projections::read_result(),
            vec![text_value(key.to_owned())],
            |row| {
                Ok(ResultEntry {
                    key: key.to_owned(),
                    function: text_at(row, 0)?,
                    args: text_at(row, 1)?,
                    schema_hash: text_at(row, 2)?,
                    module_hash: text_at(row, 3)?,
                    skeleton: blob_at(row, 4)?,
                    paths: blob_at(row, 5)?,
                    skeleton_hash: text_at(row, 6)?,
                    clock: real_at(row, 7)?,
                })
            },
        )
    }

    pub fn result_write(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.result_write_unlocked(entry))
    }

    pub(crate) fn result_write_unlocked(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let stored = self.driver.run_row(
            sql::projections::read_result_write_gate(),
            vec![text_value(entry.key.clone())],
            |row| Ok((text_at(row, 0)?, blob_at(row, 1)?)),
        )?;
        let stored_gate = stored
            .as_ref()
            .map(|(hash, paths)| (hash.as_str(), paths.as_slice()));
        if stored_gate == Some((entry.skeleton_hash.as_str(), entry.paths.as_slice())) {
            let stored = self.result_read_unlocked(&entry.key)?.ok_or_else(|| {
                StorageError::IncompatibleStore(format!(
                    "retained result {} vanished during its no-op write",
                    entry.key
                ))
            })?;
            self.origin_remote_result_write_unlocked(&stored)?;
            return Ok(false);
        }
        self.driver.execute(
            sql::projections::write_result(),
            vec![
                text_value(entry.key.clone()),
                text_value(entry.function.clone()),
                text_value(entry.args.clone()),
                text_value(self.identity_key.clone()),
                text_value(entry.schema_hash.clone()),
                text_value(entry.module_hash.clone()),
                Value::Blob(entry.skeleton.clone()),
                Value::Blob(entry.paths.clone()),
                text_value(entry.skeleton_hash.clone()),
                Value::from_f64(entry.clock),
            ],
        )?;
        self.origin_remote_result_write_unlocked(entry)?;
        Ok(true)
    }

    pub fn result_delete(&self, key: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.result_delete_unlocked(key))
    }

    pub(crate) fn result_delete_unlocked(&self, key: &str) -> Result<(), StorageError> {
        self.driver.execute(
            sql::projections::delete_result(),
            vec![text_value(key.to_owned())],
        )?;
        self.origin_delete_unlocked(OriginKind::RemoteResult, key.as_bytes())
    }

    pub fn result_stale_delete(
        &self,
        keep: &FxHashSet<String>,
        schema_hash: &str,
        module_hash: &str,
    ) -> Result<usize, StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut stale = Vec::new();
        self.driver.run_rows(
            sql::projections::result_stale_read(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                let key = text_at(row, 0)?;
                let entry_schema = text_at(row, 1)?;
                let entry_module = text_at(row, 2)?;
                if !keep.contains(&key)
                    || entry_schema != schema_hash
                    || entry_module != module_hash
                {
                    stale.push(key);
                }
                Ok(())
            },
        )?;
        self.transaction_unlocked(|| {
            for key in &stale {
                self.result_delete_unlocked(key)?;
            }
            Ok(())
        })?;
        Ok(stale.len())
    }

    pub(super) fn result_edges_read_unlocked(
        &self,
        replacing_result_key: Option<&str>,
    ) -> Result<FxHashSet<RemoteMember>, StorageError> {
        let mut edges = FxHashSet::default();
        self.driver.run_rows(
            sql::projections::read_result_paths(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                let key = text_at(row, 0)?;
                if replacing_result_key == Some(key.as_str()) {
                    return Ok(());
                }
                let paths = blob_at(row, 1)?;
                edges.extend(result_disclosed_rows_from_paths(&paths)?);
                Ok(())
            },
        )?;
        Ok(edges)
    }
}
