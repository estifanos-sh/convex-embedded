//! A pushed held record its settle has not folded (docs/spec/fields/sequencer.yaml, Lag): `n`
//! watched rows, each with its held body written, its chunk read answered so its record keys, and
//! every record pushed in one call, the call answered
//! applied with chunks whose status shows every record unfolded, as the deployment answers before
//! the settle renders the rows; then each field's open chunk read answered with every record
//! folded. Counted at `n` and `10n`: the settlements the driver reports owed once the push
//! answered, and once the folds landed. Two more runs have the fold refuse every record with a
//! marker (docs/spec/fields/log.yaml, Flipped): one whose marker lands while no status has shown
//! it folded, and one whose marker lands before the push's answer, the fold's chunks after; each
//! counts the settlements left owed and the `rejected` revisions kept.

use std::path::Path;

use remote::{Command, Input};

use super::behind::{FIRST, chunk_reads, router, started, typed};
use super::driver::{Deployment, report, timestamp, watching};

/// When the fold's marker refusing every record lands, if it does.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flip {
    None,
    /// After the push answered, no status having shown the records folded.
    After,
    /// Before the push's answer, the fold's chunks after it.
    Before,
}

/// The open markers read answered with one marker a field the push carried, flipping its record.
fn flipped(deployment: &Deployment) -> Vec<(u64, String)> {
    let request = deployment.requests.last().cloned().unwrap_or_default();
    let mut markers = Vec::new();
    for record in request["records"].as_array().into_iter().flatten() {
        for held in record["h"].as_array().into_iter().flatten() {
            let (Some(field), Some(counter)) = (held["field"].as_str(), held["counter"].as_f64())
            else {
                continue;
            };
            markers.push(format!(
                r#"{{"id":"m{}","field":"{field}","flipped":[{{"counter":{counter},"code":"EMBEDDED_REJECTED"}}]}}"#,
                markers.len()
            ));
        }
    }
    deployment
        .held
        .iter()
        .filter(|(_, read)| read["kind"] == "markers")
        .map(|(query, _)| (*query, format!(r#"{{"markers":[{}]}}"#, markers.join(","))))
        .collect()
}

/// The driver's settlements owed, as its last tick reported them.
fn settlements(deployment: &Deployment) -> usize {
    deployment
        .pending
        .as_ref()
        .map_or(0, |pending| pending.settlements)
}

/// Answers the push on the wire: each record applied, the chunks of each field it carried the
/// device's own with its writer's records from the call's first counter unfolded.
fn unfolded(deployment: &mut Deployment, at: &mut u64) -> Result<(), String> {
    let ids = std::mem::take(&mut deployment.pushes);
    if ids.is_empty() {
        return Err("no push went out once the chunk reads answered".to_owned());
    }
    let request = deployment.requests.last().cloned().unwrap_or_default();
    let carried = request.to_string();
    let records = request["records"].as_array().cloned().unwrap_or_default();
    let first = records
        .iter()
        .filter_map(|record| record["c"].as_i64())
        .min()
        .unwrap_or(0);
    let answers = records
        .iter()
        .map(|record| {
            format!(
                r#"{{"outcome":"none","readyThrough":{},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                record["c"].as_i64().unwrap_or(0)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut chunks = Vec::new();
    for (_, field, _) in chunk_reads(deployment) {
        if carried.contains(&field) {
            let router = router(deployment, &field)?;
            chunks.push(format!(
                r#"{{"field":"{field}","chunks":{}}}"#,
                started(&router, 1, None, "x").replace(
                    r#""status":null"#,
                    &format!(r#""status":{{"counter":{first}}}"#)
                )
            ));
        }
    }
    *at += 1;
    for id in ids {
        deployment.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{answers}],"room":8192,"chunks":[{}]}},"ts":"{}"}}"#,
            chunks.join(","),
            timestamp(*at)
        ));
    }
    deployment.drain()
}

/// Each open chunk read answered at control `control`, every record of the asking writer folded.
fn answered(deployment: &Deployment, control: u64) -> Result<Vec<(u64, String)>, String> {
    chunk_reads(deployment)
        .into_iter()
        .map(|(query, field, _)| {
            Ok((
                query,
                started(&router(deployment, &field)?, control, None, "x"),
            ))
        })
        .collect()
}

/// The settlements owed once the push answered unfolded, once each field's fold landed, and the
/// `rejected` revisions kept then.
fn lagged(dir: &Path, n: usize, flip: Flip) -> Result<(usize, usize, usize), String> {
    let name = match flip {
        Flip::None => "lagged",
        Flip::After => "lagged-after",
        Flip::Before => "lagged-before",
    };
    let mut deployment = watching(dir, &format!("{name}-{n}"), n, None)?;
    let mut at = deployment.version.1.max(FIRST) + 1;
    let quiet = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            (
                *query,
                format!(r#"{{"pageId":"{id}","removed":[],"changes":[],"files":[]}}"#),
            )
        })
        .collect::<Vec<_>>();
    deployment.transition_to(deployment.version.0, &quiet, at);
    deployment.drain()?;
    for row in 0..n {
        typed(&deployment, row)?;
    }
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    at += 1;
    let firsts = answered(&deployment, 1)?;
    deployment.transition_to(deployment.version.0, &firsts, at);
    deployment.drain()?;
    if flip == Flip::Before {
        let markers = flipped(&deployment);
        at += 1;
        deployment.transition_to(deployment.version.0, &markers, at);
        deployment.drain()?;
    }
    unfolded(&mut deployment, &mut at)?;
    let owed = settlements(&deployment);
    if flip == Flip::After {
        let markers = flipped(&deployment);
        at += 1;
        deployment.transition_to(deployment.version.0, &markers, at);
        deployment.drain()?;
        return Ok((owed, settlements(&deployment), deployment.revisions));
    }
    let folds = answered(&deployment, 2)?;
    at += 1;
    deployment.transition_to(deployment.version.0, &folds, at);
    deployment.drain()?;
    Ok((owed, settlements(&deployment), deployment.revisions))
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 10;
    let ((small, small_folded, small_kept), (large, large_folded, large_kept)) = (
        lagged(dir, n, Flip::None)?,
        lagged(dir, 10 * n, Flip::None)?,
    );
    let mut held = report(
        "held: a pushed record its settle has not folded",
        "settlements owed",
        n,
        count(small),
        count(large),
        "one a row",
        small == n && large == 10 * n,
    );
    held &= report(
        "held: a pushed record once its fold landed",
        "settlements owed",
        n,
        count(small_folded),
        count(large_folded),
        "0",
        small_folded == 0 && large_folded == 0,
    );
    // The revisions a push keeps of its own commits stand in every run alike: a refusal's are the
    // ones past them.
    for (flip, name) in [
        (
            Flip::After,
            "held: a pushed record the fold refused, no status showing it folded",
        ),
        (
            Flip::Before,
            "held: a pushed record the fold refused, its marker before its answer",
        ),
    ] {
        let ((_, small, small_refused), (_, large, large_refused)) =
            (lagged(dir, n, flip)?, lagged(dir, 10 * n, flip)?);
        let (small_kept, large_kept) = (
            small_refused.saturating_sub(small_kept),
            large_refused.saturating_sub(large_kept),
        );
        held &= report(
            name,
            "settlements owed",
            n,
            count(small),
            count(large),
            "0",
            small == 0 && large == 0,
        );
        held &= report(
            name,
            "rejected revisions past an unrefused push's",
            n,
            count(small_kept),
            count(large_kept),
            "one a row",
            small_kept == n && large_kept == 10 * n,
        );
    }
    Ok(held)
}

fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
