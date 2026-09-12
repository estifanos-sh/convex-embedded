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
