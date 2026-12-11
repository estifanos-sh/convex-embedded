//! `batches`: the push calls of a fixed record stream beside `k` unrelated transitions, and a
//! record queued under a replay fence (docs/spec/sync/push.yaml, Serial).

use std::path::Path;

use remote::{Command, Input};

use super::driver::TRACE;
use super::driver::{entered, prepare, queue, report, store, timestamp};
use crate::fixture::device::schema;

const PAGES: usize = 4;
const RECORDS: usize = 12;
const EVERY: usize = 4;
const LOST: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const NONE: &str = r#"{"outcome":"none","readyThrough":0,"rows":[],"effects":{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}"#;

fn calls(dir: &Path, k: usize) -> Result<Vec<usize>, String> {
    let (store, entropy) = store(dir, &format!("batches-{k}"))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(store, entropy, PAGES)?;
    deployment.drain()?;
    let unchanged = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            (
                *query,
                format!(r#"{{"pageId":"{id}","removed":[],"changes":[],"files":[]}}"#),
            )
        })
        .collect::<Vec<_>>();
    let mut answered = 0;
    for at in 0..RECORDS {
        queue(&deployment.store, &format!("b{at}"), None).map_err(|error| error.to_string())?;
        deployment.input(Input::Call {
            call: 3,
            command: Command::Pull {
                local_progress: true,
            },
        });
        deployment.drain()?;
        for _ in 0..k {
            deployment.transition(deployment.version.0, &unchanged);
            deployment.drain()?;
        }
        if at % EVERY == EVERY - 1 {
            let at = deployment.version.1 + 1;
            for (request, carried) in std::mem::take(&mut deployment.pushes)
                .into_iter()
                .zip(deployment.carried[answered..].to_vec())
            {
                answered += 1;
                let answers = vec![NONE; carried].join(",");
                deployment.feed(&format!(
                    r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{answers}],"room":8192,{TRACE}}},"ts":"{}"}}"#,
                    timestamp(at)
                ));
            }
            deployment.drain()?;
        }
    }
    Ok(deployment.carried)
}

fn fenced(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let (store, entropy) = store(dir, &format!("batches-fenced-{n}"))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    store
        .remote()
        .page()
        .attempt()
        .write(&format!("page:{LOST}"), LOST)
        .map_err(|error| error.to_string())?;
    queue(&store, "f0", None).map_err(|error| error.to_string())?;
    let mut deployment = entered(store, entropy, n)?;
    deployment.drain()?;
    let lifted = deployment.carried.len();
    deployment.transition(deployment.version.0, &[]);
    deployment.drain()?;
    Ok((lifted, deployment.carried.len()))
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let k = 1;
    let quiet = calls(dir, 0)?;
    let busy = calls(dir, k)?;
    let busier = calls(dir, 10 * k)?;
    let shown = |carried: &[usize]| {
        carried
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",")
    };
    println!(
        "batches: records per call, k=0 [{}]; k={k} [{}]; k={} [{}]",
        shown(&quiet),
        shown(&busy),
        10 * k,
        shown(&busier)
    );
    let same = quiet.len() == busy.len() && busy.len() == busier.len();
    let (small, small_after) = fenced(dir, PAGES)?;
    let (large, large_after) = fenced(dir, 10 * PAGES)?;
    println!(
        "batches: fenced pushes at the lift {small}/{large}, after a transition {small_after}/{large_after}"
    );
    let lift = report(
        "batches: a record queued under a replay fence goes in the turn the fence lifts",
        "pushes at the lift",
        PAGES,
        i64::try_from(small).unwrap_or(i64::MAX),
        i64::try_from(large).unwrap_or(i64::MAX),
        "= 1",
        small == 1 && large == 1,
    );
    Ok(lift
        & report(
            "batches: push calls for a fixed record stream, k unrelated transitions between commits",
            "push calls",
            k,
            i64::try_from(busy.len()).unwrap_or(i64::MAX),
            i64::try_from(busier.len()).unwrap_or(i64::MAX),
            &format!("= {}", quiet.len()),
            same,
        ))
}
