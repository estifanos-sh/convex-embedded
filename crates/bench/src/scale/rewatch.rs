//! `rewatch`: a store holding `n` pages opened again, the driver fed inputs as a host would and
//! a deployment played in process. Every held page is watched again on connect, as Convex's
//! client runs its query set again, and each watch answers in one transition. The store's
//! commits from the connect until every answer is taken up stay those of one page whatever `n`
//! is: an answer that changes nothing writes nothing, and one page that changed costs its own
//! write. Each count prints one `gate` line.
//!
//! `repacked`: the store is opened again under a pack whose hashes moved, so the app's watch reads
//! its retained result under another key than the held page filed it under. The page's watch
//! answers unchanged, which writes nothing, so the page is re-run and its result lands under the
//! key the watch reads.
//!
//! docs/spec/sync/pages.yaml, Unchanged

use std::path::Path;
use std::sync::Arc;

use remote::{Command, Input, RemoteScope, RemoteSubscription};
use storage::{EmbeddedStore, Value};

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

/// A store holding one page opened again under a pack whose hashes moved: whether the result its
/// watch reads landed, and the re-runs it took.
fn repacked(dir: &Path) -> Result<(bool, usize), String> {
    let seeded = watching(dir, "repacked", 1, None)?;
    let store = Arc::clone(&seeded.store);
    drop(seeded);
    let moved = "notes:list:0:repacked";
    let mut entropy = value::Entropy::new([9; 32]);
    let mut driver = open(
        Arc::clone(&store),
        value::Entropy::new(entropy.read()),
        remote::Operations::default(),
    )?;
    let hold = vec![RemoteSubscription {
        pull_fn: "notes:list".to_owned(),
        pull_args: Value::Object(std::iter::once(("n".to_owned(), Value::Float64(0.0))).collect()),
        result_cache_key: moved.to_owned(),
        cursor: None,
        end: None,
    }];
    for (call, command) in [
        (
            1,
            Command::Scope(RemoteScope {
                hold,
                release: Vec::new(),
            }),
        ),
        (
            2,
            Command::Pull {
                local_progress: false,
            },
        ),
    ] {
        driver.input(value::Time::ZERO, Input::Call { call, command });
    }
    let socket = connected(&driver.effects()).ok_or("the reopened driver asked for no socket")?;
    let mut deployment = Deployment::new(driver, Arc::clone(&store), socket);
    deployment.rerunning = true;
    deployment.input(Input::Connected {
        socket,
        result: Ok(()),
    });
    deployment.drain()?;
    let updates = deployment
        .watching
        .iter()
        .map(|(query, id)| {
            (
                *query,
                format!(
                    r#"{{"pageId":"{id}","removed":[],"base":{},"changes":[],"merge":[],"files":[]}}"#,
                    super::driver::BASE
                ),
            )
        })
        .collect::<Vec<_>>();
    let query_set = deployment.version.0;
    deployment.transition(query_set, &updates);
    deployment.drain()?;
    let landed = store
        .result()
        .read(moved)
        .map_err(|error| error.to_string())?
        .is_some();
    Ok((landed, deployment.reruns))
}

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 100;
    let (landed, reruns) = repacked(dir)?;
    println!(
        "{}",
        super::gate(
            "H4",
            "repacked: the watch's result lands",
            &format!("results under the moved key ({reruns} re-runs)"),
            (1, 1),
            (u8::from(landed), u8::from(landed)),
            "= 1",
            landed
        )
    );
    let mut held = landed;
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
