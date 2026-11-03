//! `refusal`: `n` held pages, the store refusing the first's rows, and a write applied after they
//! answered: every watch answering unchanged past its commit releases the write, the refused one's
//! among them (docs/spec/sync/pages.yaml, Applied; docs/spec/queries/watches.yaml, `StoreRefused`).

use std::path::Path;

use remote::{Command, Input};

use super::driver::{entered, prepare, queue, report, store, Deployment, BASE};
use crate::fixture::device::schema;

const HOSTED: usize = 900_000;

/// Whether the write was released, and the entries still refused then.
fn released(dir: &Path, n: usize) -> Result<(bool, usize), String> {
    let (store, entropy) = store(dir, &format!("refusal-{n}"))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(store, entropy, n)?;
    deployment.foreign = Some(0);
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
    deployment.commit(&format!(
        r#"{{"outcome":"none","readyThrough":0,"rows":[{{"op":"put","table":"notes","rowId":"{hosted}","fields":{{"body":"x"}},"plainHash":"h"}}],"effects":{{"inserts":[{{"ordinal":0,"table":"notes","id":"{hosted}"}}],"schedules":[],"uploads":[],"revisions":[]}}}}"#
    ));
    deployment.drain()?;
    let holds = |deployment: &Deployment| {
        deployment
            .store
            .remote()
            .settled()
            .holds("notes", &hosted)
            .map_err(|error| error.to_string())
    };
    if !holds(&deployment)? {
        return Err("the applied write's row was released before any page answered".to_owned());
    }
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
    deployment.transition(deployment.version.0, &[]);
    deployment.transition(deployment.version.0, &unchanged);
    deployment.drain()?;
    let refused = deployment
        .pending
        .as_ref()
        .map_or(0, |pending| pending.refused);
    Ok((!holds(&deployment)?, refused))
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (small, refused) = released(dir, n)?;
    let (large, refused_m) = released(dir, 10 * n)?;
    let mut held = report(
        "refusal: the store refused a page's rows, the write released",
        "entries refused",
        n,
        i64::try_from(refused).unwrap_or(i64::MAX),
        i64::try_from(refused_m).unwrap_or(i64::MAX),
        "= 1",
        refused == 1 && refused_m == 1,
    );
    held &= report(
        "refusal: an applied write released once every page answered past it",
        "writes released",
        n,
        i64::from(small),
        i64::from(large),
        "= 1",
        small && large,
    );
    Ok(held)
}
