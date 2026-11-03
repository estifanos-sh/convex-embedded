//! `commits`: `n` held pages answering at a deployment time of today, and a write the deployment
//! commits 99 ns after it, closer than milliseconds in an `f64` tell apart: the write stays through
//! a transition between the two and leaves once every page answered at its commit
//! (docs/spec/sync/pages.yaml, Applied).

use std::path::Path;

use remote::{Command, Input};

use super::driver::{entered, prepare, queue, report, store, Deployment, BASE};
use crate::fixture::device::schema;

const HOSTED: usize = 900_001;
const FIRST: u64 = 1_762_000_000_000_000_000 / 1024 * 1024;
const APART: u64 = 99;

/// Whether the write stayed after the transition between the two commits, and whether it left
/// once the pages answered at its own.
fn released(dir: &Path, n: usize) -> Result<(bool, bool), String> {
    let (store, entropy) = store(dir, &format!("commits-{n}"))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(store, entropy, n)?;
    deployment.drain()?;
    let unchanged = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            (
                *query,
                format!(
                    r#"{{"pageId":"{id}","removed":[],"base":{BASE},"changes":[],"files":[]}}"#
                ),
            )
        })
        .collect::<Vec<_>>();
    deployment.transition_to(deployment.version.0, &unchanged, FIRST);
    deployment.drain()?;
    queue(&deployment.store, "pushed", None).map_err(|error| error.to_string())?;
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    if deployment.pushes.is_empty() {
        return Err("the driver sent no push".to_owned());
    }
    let hosted = super::store::convex_id(HOSTED);
    deployment.commit_at(
        &format!(
            r#"{{"outcome":"none","readyThrough":0,"rows":[{{"op":"put","table":"notes","rowId":"{hosted}","fields":{{"body":"x"}},"plainHash":"h"}}],"effects":{{"inserts":[{{"ordinal":0,"table":"notes","id":"{hosted}"}}],"schedules":[],"uploads":[],"revisions":[]}}}}"#
        ),
        FIRST + APART,
    );
    deployment.drain()?;
    let holds = |deployment: &Deployment| {
        deployment
            .store
            .remote()
            .settled()
            .holds("notes", &hosted)
            .map_err(|error| error.to_string())
    };
    deployment.transition_to(deployment.version.0, &[], FIRST + 1);
    deployment.drain()?;
    let kept = holds(&deployment)?;
    deployment.transition_to(deployment.version.0, &unchanged, FIRST + APART);
    deployment.drain()?;
    Ok((kept, !holds(&deployment)?))
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (kept, released_n) = released(dir, n)?;
    let (kept_m, released_m) = released(dir, 10 * n)?;
    let mut held = report(
        "commits: a write committed 99 ns after the pages answered stays held",
        "writes held",
        n,
        i64::from(kept),
        i64::from(kept_m),
        "= 1",
        kept && kept_m,
    );
    held &= report(
        "commits: the write released once every page answered at its commit",
        "writes released",
        n,
        i64::from(released_n),
        i64::from(released_m),
        "= 1",
        released_n && released_m,
    );
    Ok(held)
}
