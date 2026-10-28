//! `rewatch`: a store holding `n` pages opened again, the driver fed inputs as a host would and
//! a deployment played in process. Every held page is watched again on connect, as Convex's
//! client runs its query set again, and each watch answers in one transition. The store's
//! commits from the connect until every answer is taken up stay those of one page whatever `n`
//! is: an answer that changes nothing writes nothing, and one page that changed costs its own
//! write. Each count prints one `gate` line.
//!
//! docs/spec/sync/pages.yaml, Unchanged

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input};
use storage::EmbeddedStore;

use super::driver::{connected, open, watching, Deployment};

/// What a reopened store's first run cost: the store's commits and the bytes its files grew by,
/// and the driver's allocations and bytes allocated.
struct Rewatched {
    commits: u64,
    written: u64,
    blocks: u64,
    allocated: u64,
}

fn commits(store: &EmbeddedStore) -> Result<u64, String> {
    store
        .maintenance()
        .commits()
        .map_err(|error| error.to_string())
}

/// The first run of a reopened store holding `n` pages, the first `changed` of whose answers carry
/// a row.
fn rewatched(dir: &Path, n: usize, changed: usize) -> Result<Rewatched, String> {
    let name = format!("rewatch-{n}-{changed}");
    let path = dir.join(&name).join("store").to_string_lossy().into_owned();
    let seeded = watching(dir, &name, n, None)?;
    let store = Arc::clone(&seeded.store);
    drop(seeded);
    let mut entropy = value::Entropy::new([7; 32]);
    let mut driver = open(
        Arc::clone(&store),
        value::Entropy::new(entropy.read()),
        remote::Operations::default(),
    )?;
    driver.input(
        value::Time::ZERO,
        Input::Call {
            call: 1,
            command: Command::Pull {
                local_progress: false,
            },
        },
    );
    let socket = connected(&driver.effects()).ok_or("the reopened driver asked for no socket")?;
    let before = (commits(&store)?, super::store::files(&path));
    let mut deployment = Deployment::new(driver, Arc::clone(&store), socket);
    deployment.input(Input::Connected {
        socket,
        result: Ok(()),
    });
    deployment.drain()?;
    if deployment.watching.len() != n {
        return Err(format!(
            "{} of {n} held pages are watched again",
            deployment.watching.len()
        ));
    }
    let updates = deployment
        .watching
        .iter()
        .enumerate()
        .map(|(index, (query, id))| {
            let at = id.trim_start_matches("pg").parse::<usize>().unwrap_or(0);
            let answer = if index < changed {
                Deployment::page(Some(id), at, "c", "changed")
            } else {
                format!(
                    r#"{{"pageId":"{id}","removed":[],"base":{},"changes":[],"merge":[],"files":[]}}"#,
                    super::driver::BASE
                )
            };
            (*query, answer)
        })
        .collect::<Vec<_>>();
    let query_set = deployment.version.0;
    deployment.transition(query_set, &updates);
    deployment.drain()?;
    if deployment.acks != changed {
        return Err(format!(
            "{} of {changed} changed pages were acknowledged",
            deployment.acks
        ));
    }
    Ok(Rewatched {
        commits: commits(&store)? - before.0,
        written: super::store::files(&path).saturating_sub(before.1),
        blocks: deployment.blocks,
        allocated: deployment.allocated,
    })
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let mut held = true;
    for (changed, name) in [(0, "rewatch: unchanged"), (1, "rewatch: one changed")] {
        let (small, large) = (
            rewatched(dir, n, changed)?,
            rewatched(dir, 10 * n, changed)?,
        );
        held &= super::driver::report(
            name,
            "commits",
            n,
            i64::try_from(small.commits).unwrap_or(i64::MAX),
            i64::try_from(large.commits).unwrap_or(i64::MAX),
            "equal",
            small.commits == large.commits,
        );
        println!(
            "rewatch: {changed} changed of {n} pages: {} allocations, {} bytes, {} bytes written; of {}: {} allocations, {} bytes, {} bytes written",
            small.blocks,
            small.allocated,
            small.written,
            10 * n,
            large.blocks,
            large.allocated,
            large.written
        );
    }
    Ok(held)
}
