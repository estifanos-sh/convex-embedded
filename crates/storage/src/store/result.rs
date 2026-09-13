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

/// Every row a retained entry owns: the rows its skeleton splices back by address, plus the page
/// membership its skeleton may reference without addressing.
///
/// A row the server matched whole is spliced by address and so appears in `rows`. A row the handler
/// reshaped is inlined into the skeleton instead — its hosted `_id` is carried there and nothing
/// addresses it — so `rows` alone leaves it unowned and a later membership snapshot reclaims the
/// projection the entry still names. Membership is the shipped set, so owning it discloses nothing
/// the page did not already disclose.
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

/// The two encodings of a retained entry's `paths` blob.
struct ResultPaths {
    rows: Vec<serde_json::Value>,
    members: Vec<serde_json::Value>,
}

/// Field order is declared rather than left to `serde_json`, whose object ordering follows a cargo
/// feature that the durable bytes — compared against the stored blob and hashed into a carried
/// cursor — must not depend on.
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

/// A bare array is an entry written before ownership covered projected rows: it recorded only the
/// rows the server matched whole, and that stays its complete owned set until the next pull page
/// rewrites it. [`EmbeddedStore::result_write_unlocked`] compares the stored blob as well as the
/// skeleton hash, so that rewrite happens on the next page even when the skeleton is unchanged.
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

/// Re-encode a retained entry's `paths` blob so it owns `members` alongside the rows it addresses.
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
    /// Test-only: write a retained-result entry inside an explicit transaction, mirroring the
    /// pull-page envelope S3 will call `result_write_unlocked` within, so rollback and the
    /// atomic-ride property can be exercised (with [`crate::testkit::fail_next_commit`]).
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

    /// Point-read one retained authored-result entry by its `ResultKey` hash. The key is global,
    /// so no partition filter is required.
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

    /// Write (`doc_write`) one retained authored-result entry, returning `true` iff a durable write
    /// occurred: the zero-write fast path skips when the stored `skeleton_hash` already
    /// equals the incoming one. The unlocked variant lets S3 call it inside the pull-page transaction.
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
        // The runtime hashes only the skeleton and the addressed rows, so an entry whose ownership
        // widened without changing either would otherwise keep the blob it was written with.
        let stored_gate = stored
            .as_ref()
            .map(|(hash, paths)| (hash.as_str(), paths.as_slice()));
        if stored_gate == Some((entry.skeleton_hash.as_str(), entry.paths.as_slice())) {
            // `skeleton_hash` is the runtime's durable no-op key. Preserve the complete stored
            // value in both planes: the incoming entry may carry different bytes or a newer clock
            // even though this write is intentionally skipped.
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

    /// Delete one retained authored-result entry by key.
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

    /// Delete the identity's retained-result entries, returning the count deleted: an entry goes
    /// if its key is absent from the live-watch `keep` set (edge-orphan) OR its runtime identity no
    /// longer matches the current `schema_hash`/`module_hash` (release rotation).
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

    /// Rows disclosed by other retained authored results. Result disclosures are durable ownership
    /// edges just like subscription membership: one subscription can observe a deletion before a
    /// point-result subscription receives its corresponding `null` result. Read the union once per
    /// membership page so releasing many rows does not rescan every retained result for every row.
    /// Ignore the result currently being replaced because its incoming paths are represented by
    /// `retained`; otherwise its stale stored paths would keep the row alive forever.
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
