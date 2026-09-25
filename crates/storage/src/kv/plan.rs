//! The plans written by hand for statements outside the SQL subset the engine reads. Each is
//! composed of statements inside it.

use turso_core::{Numeric, Value};

use super::exec::{Direction, Edge, Exec};
use super::sql::compare;
use crate::error::StorageError;
use crate::sql::documents::{Edges, Scan};
use crate::sql::{Built, Plan, PlanRef};

pub(crate) fn run(
    exec: &mut Exec<'_>,
    plan: PlanRef<'_>,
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
        PlanRef::Built(Built::Page(scan)) => {
            for row in documents(exec, scan, params)? {
                exec.emit(row);
            }
            Ok(())
        }
        PlanRef::Built(Built::Count(scan)) => {
            let count = documents(exec, scan, params)?.len();
            exec.emit(vec![Value::from_i64(
                i64::try_from(count).unwrap_or(i64::MAX),
            )]);
            Ok(())
        }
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
                &[hash.clone()],
            )?,
        };
        let full = page.len() == 256;
        for row in page {
            let Some(hash) = row.into_iter().next() else {
                continue;
            };
            let reachable = exec.sql(
                "SELECT 1 FROM __embedded_origin_payload_reachable WHERE hash = ?",
                &[hash.clone()],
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

/// How many of a field's pending effects a queued push carries that has waited past its bound:
/// parameters are the field's identity, table, row, field and epoch, then the bound and the
/// queue's watermark range.
/// The first page attempt, by subscription, whose page no receipt records.
fn unresolved_page_attempt(exec: &mut Exec<'_>, params: &[Value]) -> Result<(), StorageError> {
    let identity = param(params, 0)?;
    let attempts = exec.sql(
        "SELECT subscription, page_id, previous_page_id, opened_by, ready_to_repull FROM \
         __embedded_remote_page_attempts WHERE identity_key = ? ORDER BY subscription",
        &[identity.clone()],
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

/// A document scan: parameters are the identity, each bound's values, the cursor's order
/// values as the SQL binds them (the first once for the seek, then each twice but the last), and
/// the limit. A key that orders the documents as the scan asks reads just the page; a table with
/// no such key is read whole and sorted.
fn documents(
    exec: &mut Exec<'_>,
    scan: &Scan,
    params: &[Value],
) -> Result<Vec<Vec<Value>>, StorageError> {
    let shape = exec.table(&scan.table)?;
    let index = match &scan.index {
        None => None,
        Some(name) => {
            let name = exec.physical(name);
            Some(
                shape
                    .indexes
                    .iter()
                    .position(|held| held.name.eq_ignore_ascii_case(&name))
                    .ok_or_else(|| StorageError::Unsatisfiable(format!("no index {name}")))?,
            )
        }
    };
    let mut at = 0;
    let mut next = || {
        at += 1;
        param(params, at - 1)
    };
    let mut prefix = vec![next()?];
    let (mut lower, mut upper) = (None, None);
    for bound in &scan.bounds {
        match *bound {
            Edges::Equal => prefix.push(next()?),
            Edges::Range {
                lower: low,
                upper: high,
            } => {
                if let Some(inclusive) = low {
                    lower = Some((next()?, inclusive));
                }
                if let Some(inclusive) = high {
                    upper = Some((next()?, inclusive));
                }
            }
        }
    }
    let edge = |bound: Option<(Value, bool)>| match bound {
        None => Edge::Including(prefix.clone()),
        Some((value, inclusive)) => {
            let mut edge = prefix.clone();
            edge.push(value);
            if inclusive {
                Edge::Including(edge)
            } else {
                Edge::Excluding(edge)
            }
        }
    };
    let (mut low, mut high) = (edge(lower), edge(upper));
    let cursor = if scan.resume {
        next()?;
        let mut values = Vec::with_capacity(scan.columns.len());
        for column in 0..scan.columns.len() {
            values.push(next()?);
            if column + 1 < scan.columns.len() {
                next()?;
            }
        }
        Some(values)
    } else {
        None
    };
    let limit = match next() {
        Ok(Value::Numeric(Numeric::Integer(limit))) => usize::try_from(limit).unwrap_or(0),
        Ok(_) | Err(_) if scan.outputs.is_empty() => usize::MAX,
        _ => {
            return Err(StorageError::Unsatisfiable(
                "a page without a limit".to_owned(),
            ))
        }
    };
    let direction = if scan.descending {
        Direction::Desc
    } else {
        Direction::Asc
    };
    let ordered = index.is_some() || scan.columns.first().is_some_and(|column| column == "id");
    let rows = if ordered {
        if let Some(cursor) = &cursor {
            let key_columns = match index {
                Some(index) => shape.indexes[index].columns.len() - 1,
                None => shape.key.len() - 1,
            };
            let mut edge = vec![prefix[0].clone()];
            edge.extend(cursor.iter().take(key_columns).cloned());
            match direction {
                Direction::Asc => low = Edge::Excluding(edge),
                Direction::Desc => high = Edge::Excluding(edge),
            }
        }
        if scan.outputs.is_empty() {
            exec.scan_keys(&shape, index, &low, &high, direction, limit)?
        } else {
            exec.scan(&shape, index, &low, &high, direction, limit)?
        }
    } else {
        let order = scan
            .columns
            .iter()
            .map(|column| {
                shape.column(column).ok_or_else(|| {
                    StorageError::Unsatisfiable(format!("no column {column} on {}", shape.name))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let tuple = |row: &Vec<Value>| order.iter().map(|&at| row[at].clone()).collect::<Vec<_>>();
        let lexical = |a: &[Value], b: &[Value]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| compare(a, b))
                .find(|by| by.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        };
        let mut rows = exec.scan(&shape, None, &low, &high, Direction::Asc, usize::MAX)?;
        rows.sort_by(|a, b| lexical(&tuple(a), &tuple(b)));
        if direction == Direction::Desc {
            rows.reverse();
        }
        if let Some(cursor) = &cursor {
            rows.retain(|row| {
                let by = lexical(&tuple(row), cursor);
                match direction {
                    Direction::Asc => by.is_gt(),
                    Direction::Desc => by.is_lt(),
                }
            });
        }
        rows.truncate(limit);
        rows
    };
    if scan.outputs.is_empty() {
        return Ok(rows);
    }
    let outputs = scan
        .outputs
        .iter()
        .map(|column| {
            shape.column(column).ok_or_else(|| {
                StorageError::Unsatisfiable(format!("no column {column} on {}", shape.name))
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .map(|row| outputs.iter().map(|&at| row[at].clone()).collect())
        .collect())
}
