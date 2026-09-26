//! The plans written by hand for statements outside the SQL subset the engine reads. Each is
//! composed of statements inside it.

use crate::cell::{Numeric, Value};

use super::exec::Exec;
use crate::error::StorageError;
use crate::sql::{Plan, PlanRef};

pub(crate) fn run(
    exec: &mut Exec<'_>,
    plan: PlanRef,
    params: &[Value],
) -> Result<(), StorageError> {
    match plan {
        PlanRef::Raw => Err(StorageError::Unsatisfiable(
            "a statement read as SQL reached a hand plan".to_owned(),
        )),
        PlanRef::Plan(Plan::MaxCommitSeq) => max_commit_seq(exec, params),
        PlanRef::Plan(Plan::DirtyHeadFromProjection) => dirty_head_from_projection(exec, params),
        PlanRef::Plan(Plan::RekeyLocalFields) => rekey_local_fields(exec, params),
        PlanRef::Plan(Plan::DeleteOriginGenerationPage) => delete_page(
            exec,
            "SELECT generation, identity_key, kind, record_key FROM __embedded_origin WHERE \
             generation = ? LIMIT 512",
            params,
        ),
        PlanRef::Plan(Plan::DeleteOriginKindPage) => delete_page(
            exec,
            "SELECT generation, identity_key, kind, record_key FROM __embedded_origin WHERE \
             generation = ? AND kind = ? LIMIT 256",
            params,
        ),
        PlanRef::Plan(Plan::DeleteUnreachablePayloadPage) => {
            for hash in unreachable_payloads(exec, 512)? {
                exec.sql(
                    "DELETE FROM __embedded_origin_payload WHERE hash = ?",
                    &[hash],
                )?;
            }
            Ok(())
        }
        PlanRef::Plan(Plan::HasUnreachablePayload) => {
            if !unreachable_payloads(exec, 1)?.is_empty() {
                exec.emit(vec![Value::from_i64(1)]);
            }
            Ok(())
        }
        PlanRef::Plan(Plan::ReadUnresolvedPageAttempt) => unresolved_page_attempt(exec, params),
    }
}

fn param(params: &[Value], at: usize) -> Result<Value, StorageError> {
    params
        .get(at)
        .cloned()
        .ok_or_else(|| StorageError::Unsatisfiable("a plan is missing a parameter".to_owned()))
}

/// The highest commit sequence any record of the identity names.
fn max_commit_seq(exec: &mut Exec<'_>, params: &[Value]) -> Result<(), StorageError> {
    let identity = [param(params, 0)?];
    let mut high = 0;
    for sql in [
        "SELECT COALESCE(MAX(commit_seq), 0) FROM __embedded_commits WHERE identity_key = ?",
        "SELECT COALESCE(MAX(updated_commit_seq), 0) FROM __embedded_dirty_heads WHERE identity_key = ?",
        "SELECT COALESCE(MAX(commit_seq), 0) FROM __embedded_mutations WHERE identity_key = ?",
        "SELECT COALESCE(MAX(commit_seq), 0) FROM __embedded_remote WHERE identity_key = ? AND \
         watermark >= 'push_envelope:' AND watermark < 'push_envelope;'",
    ] {
        for row in exec.sql(sql, &identity)? {
            if let Some(Value::Numeric(Numeric::Integer(seq))) = row.first() {
                high = high.max(*seq);
            }
        }
    }
    exec.emit(vec![Value::from_i64(high)]);
    Ok(())
}

/// Copies a row's device fields to its new id, keeping any the new id already holds.
fn rekey_local_fields(exec: &mut Exec<'_>, params: &[Value]) -> Result<(), StorageError> {
    let fields = exec.sql(
        "SELECT identity_key, table_name, field, value_json, logical_clock FROM \
         __embedded_local_fields WHERE identity_key = ? AND table_name = ? AND document_id = ?",
        &[param(params, 1)?, param(params, 2)?, param(params, 3)?],
    )?;
    let id = param(params, 0)?;
    for field in fields {
        let [identity, table, name, json, clock] = <[Value; 5]>::try_from(field).map_err(|_| {
            StorageError::Unsatisfiable("a device field row of another shape".to_owned())
        })?;
        exec.sql(
            "INSERT OR IGNORE INTO __embedded_local_fields (identity_key, table_name, document_id, \
             field, value_json, logical_clock) VALUES (?, ?, ?, ?, ?, ?)",
            &[identity, table, id.clone(), name, json, clock],
        )?;
    }
    Ok(())
}

/// Deletes a page of origin records: the ones `select` names by primary key.
fn delete_page(exec: &mut Exec<'_>, select: &str, params: &[Value]) -> Result<(), StorageError> {
    for key in exec.sql(select, params)? {
        exec.sql(
            "DELETE FROM __embedded_origin WHERE generation = ? AND identity_key = ? AND kind = ? \
             AND record_key = ?",
            &key,
        )?;
    }
    Ok(())
}

/// Up to `limit` origin payloads, by hash, that the reachable set does not name.
fn unreachable_payloads(exec: &mut Exec<'_>, limit: usize) -> Result<Vec<Value>, StorageError> {
    let mut out = Vec::new();
    let mut after: Option<Value> = None;
    while out.len() < limit {
        let page = match &after {
            None => exec.sql("SELECT hash FROM __embedded_origin_payload LIMIT 256", &[])?,
            Some(hash) => exec.sql(
                "SELECT hash FROM __embedded_origin_payload WHERE hash > ? LIMIT 256",
                std::slice::from_ref(hash),
            )?,
        };
        let full = page.len() == 256;
        for row in page {
            let Some(hash) = row.into_iter().next() else {
                continue;
            };
            let reachable = exec.sql(
                "SELECT 1 FROM __embedded_origin_payload_reachable WHERE hash = ?",
                std::slice::from_ref(&hash),
            )?;
            if reachable.is_empty() && out.len() < limit {
                out.push(hash.clone());
            }
            after = Some(hash);
        }
        if !full {
            break;
        }
    }
    Ok(out)
}

/// The first page attempt, by subscription, whose page no receipt records.
fn unresolved_page_attempt(exec: &mut Exec<'_>, params: &[Value]) -> Result<(), StorageError> {
    let identity = param(params, 0)?;
    let attempts = exec.sql(
        "SELECT subscription, page_id, previous_page_id, opened_by, ready_to_repull FROM \
         __embedded_remote_page_attempts WHERE identity_key = ? ORDER BY subscription",
        std::slice::from_ref(&identity),
    )?;
    for attempt in attempts {
        let receipt = exec.sql(
            "SELECT page_id FROM __embedded_remote_page_receipts WHERE identity_key = ? AND \
             subscription = ?",
            &[identity.clone(), attempt[0].clone()],
        )?;
        let settled = receipt
            .first()
            .and_then(|row| row.first())
            .is_some_and(|page| !matches!(page, Value::Null) && *page == attempt[1]);
        if !settled {
            exec.emit(attempt);
            return Ok(());
        }
    }
    Ok(())
}

/// A dirty head carrying the server state of the row's projection, when it has one.
fn dirty_head_from_projection(exec: &mut Exec<'_>, params: &[Value]) -> Result<(), StorageError> {
    let projection = exec
        .sql(
            "SELECT server_document_id, server_base, rev_root_id, rev_node_id FROM \
             __embedded_projections WHERE identity_key = ? AND table_name = ? AND document_id = ?",
            &[param(params, 9)?, param(params, 10)?, param(params, 11)?],
        )?
        .into_iter()
        .next()
        .unwrap_or_else(|| vec![Value::Null; 4]);
    let mut row = params.get(..8).map(<[Value]>::to_vec).unwrap_or_default();
    row.extend(projection);
    row.push(param(params, 8)?);
    exec.sql(
        "INSERT INTO __embedded_dirty_heads (identity_key, table_name, document_id, operation, \
         first_commit_seq, updated_commit_seq, created_time_ms, updated_time_ms, \
         server_document_id, base_projection_hash, base_root_id, base_node_id, logical_clock) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) ON CONFLICT(identity_key, table_name, \
         document_id) DO UPDATE SET operation = excluded.operation, updated_commit_seq = \
         excluded.updated_commit_seq, updated_time_ms = excluded.updated_time_ms, \
         server_document_id = excluded.server_document_id, base_projection_hash = \
         excluded.base_projection_hash, base_root_id = excluded.base_root_id, base_node_id = \
         excluded.base_node_id, logical_clock = excluded.logical_clock",
        &row,
    )?;
    Ok(())
}
