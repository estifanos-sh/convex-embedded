//! A pushed held record its settle has not folded (docs/spec/fields/sequencer.yaml, Lag): `n`
//! watched rows, each with its held body written, its chunk read answered so its record keys, and
//! every record pushed in one call, the call answered
//! applied with chunks whose status shows every record unfolded, as the deployment answers before
//! the settle renders the rows; then each field's open chunk read answered with every record
//! folded. Counted at `n` and `10n`: the settlements the driver reports owed once the push
//! answered, and once the folds landed.

use std::path::Path;

use remote::{Command, Input};
use sequence::chunk::router::Router;

use super::behind::{FIRST, chunk_reads, digest, router, started, typed};
use super::driver::{Deployment, report, timestamp, watching};

/// The driver's settlements owed, as its last tick reported them.
fn settlements(deployment: &Deployment) -> usize {
    deployment
        .pending
        .as_ref()
        .map_or(0, |pending| pending.settlements)
}

/// [`started`] over the body `x`, naming the seed its field was born from.
fn seeded(router: &Router, control: u64) -> String {
    started(router, control, None, "x").replacen(
        r#","row":"#,
        &format!(r#","seed":"{:032x}","row":"#, digest("x")),
        1,
    )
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
                seeded(&router, 1).replace(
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
        .map(|(query, field, _)| Ok((query, seeded(&router(deployment, &field)?, control))))
        .collect()
}

/// The settlements owed once the push answered unfolded, and once each field's fold landed.
fn lagged(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let mut deployment = watching(dir, &format!("lagged-{n}"), n, None)?;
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
    unfolded(&mut deployment, &mut at)?;
    let owed = settlements(&deployment);
    let folds = answered(&deployment, 2)?;
    at += 1;
    deployment.transition_to(deployment.version.0, &folds, at);
    deployment.drain()?;
    Ok((owed, settlements(&deployment)))
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 10;
    let ((small, small_folded), (large, large_folded)) = (lagged(dir, n)?, lagged(dir, 10 * n)?);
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
    Ok(held)
}

fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
