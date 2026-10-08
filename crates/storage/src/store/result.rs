use super::{OriginKind, Txn};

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
    if paths.is_empty() {
        return Ok(FxHashSet::default());
    }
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
    let text = std::str::from_utf8(paths).map_err(|error| decode(error.to_string()))?;
    let value = serde_json::from_str::<serde_json::Value>(text)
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

impl Txn<'_> {
    pub(super) fn result_read(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.result_read(&identity, key))
    }

    pub(crate) fn result_write(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        let stored = self.result_read(&entry.key)?;
        if let Some(stored) = &stored {
            if (stored.skeleton_hash.as_str(), stored.paths.as_slice())
                == (entry.skeleton_hash.as_str(), entry.paths.as_slice())
            {
                self.origin_remote_result_write(stored)?;
                return Ok(false);
            }
        }
        let before = result_disclosed_rows(stored.as_ref())?;
        let after = result_disclosed_rows_from_paths(&entry.paths)?;
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.result_write(&identity, entry);
            for member in before.difference(&after) {
                keys.result_member_write(&identity, member, &entry.key, false);
            }
            for member in after.difference(&before) {
                keys.result_member_write(&identity, member, &entry.key, true);
            }
            Ok(())
        })?;
        self.origin_remote_result_write(entry)?;
        Ok(true)
    }

    pub(crate) fn result_delete(&self, key: &str) -> Result<(), StorageError> {
        let disclosed = result_disclosed_rows(self.result_read(key)?.as_ref())?;
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.result_delete(&identity, key);
            for member in &disclosed {
                keys.result_member_write(&identity, member, key, false);
            }
            Ok(())
        })?;
        self.origin_delete(OriginKind::RemoteResult, key.as_bytes())
    }

    /// Whether a retained result other than `except` discloses `member`.
    pub(super) fn result_member_disclosed(
        &self,
        member: &RemoteMember,
        except: Option<&str>,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.result_member_disclosed(&identity, member, except))
    }
}
