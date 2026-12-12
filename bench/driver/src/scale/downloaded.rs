//! A hosted file the device downloads (docs/spec/sync/remote.yaml, Downloaded): a page names a
//! row holding a file, so the driver asks its bytes once, a GET into a store stage.
//!
//! - `backoff`: a pull arrives while the GET is in flight, and the GET then fails. The failed walk
//!   waits for its retry (docs/spec/sync/remote.yaml, Retried); the pull it owed is that retry's
//!   walk, so no GET starts again before the retry fires, and one does once it fires.
//! - `retired`: the driver ends while a GET is in flight. Its stage is discarded with it, so the
//!   store holds no open stage the GET's late completion can never end (docs/spec/sync/remote.yaml,
//!   Tabled).

use std::path::Path;

use remote::{Command, Input};

use super::driver::{Deployment, watching};

const FILE: &str = "8f434346648f6b96df89dda901c5176b10a6d83961dd3c1ac88b59b2dc327aa4";

/// The page of `notes:list:0` holding the row `r0`, which holds the hosted file `storage`.
fn filed(storage: &str) -> String {
    format!(
        r#"{{"pageId":"pg0","removed":[],"changes":[[{{"table":"notes","rowId":"r0","fields":{{"body":"z","file":"{storage}"}},"files":["{storage}"]}}]],"files":[[{{"storageId":"{storage}","file":{{"sha256":"{FILE}","size":3,"contentType":"text/plain","creationTime":1,"url":"https://files/hosted"}}}}]],"result":{{"page":[null],"isDone":true,"continueCursor":"c"}},"resultRows":[{{"path":"/page/0","table":"notes","rowId":"r0"}}],"resultHash":"f"}}"#
    )
}

/// A deployment whose one watched page lands a row holding a hosted file, its GET asked.
fn asked(dir: &Path, name: &str) -> Result<(Deployment, u32), String> {
    let mut deployment = watching(dir, name, 1, None)?;
    let (query, _) = deployment
        .watching
        .first()
        .cloned()
        .ok_or("no page is watched")?;
    let storage = bench_trace::fixture::numbered_id(10_002, 1);
    deployment.transition(deployment.version.0, &[(query, filed(&storage))]);
    deployment.drain()?;
    let op = deployment
        .downloads
        .pop()
        .ok_or("the driver asked no GET of the page's file")?;
    Ok((deployment, op))
}

fn backoff(dir: &Path) -> Result<bool, String> {
    let (mut deployment, op) = asked(dir, "downloaded-backoff")?;
    deployment.input(Input::Call {
        call: 1,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()?;
    deployment.input(Input::Downloaded {
        op,
        result: Err("offline".to_owned()),
    });
    deployment.drain()?;
    let before = std::mem::take(&mut deployment.downloads).len();
    let clocked = deployment.clocked;
    deployment.retry();
    if deployment.clocked == clocked {
        return Err("the failed GET set no retry".to_owned());
    }
    deployment.drain()?;
    let after = deployment.downloads.len();
    let held = before == 0 && after == 1;
    println!(
        "{}",
        super::gate(
            "Downloaded",
            "a failed GET a pull arrived during waits for its retry, then asks again",
            "GETs asked before the retry fired, and after it",
            (0, 1),
            (before, after),
            "= 0, then 1",
            held
        )
    );
    Ok(held)
}

fn retired(dir: &Path) -> Result<bool, String> {
    let (mut deployment, op) = asked(dir, "downloaded-retired")?;
    let stage = deployment.stage(op).ok_or("the GET holds no stage")?;
    deployment.input(Input::Call {
        call: 1,
        command: Command::Close,
    });
    deployment.drain()?;
    let store = std::sync::Arc::clone(&deployment.store);
    drop(deployment.retire());
    let open = usize::from(store.stage().digest(stage).is_ok());
    let held = open == 0;
    println!(
        "{}",
        super::gate(
            "Tabled",
            "a driver that ended with a GET in flight leaves no stage open",
            "stages the store holds open after the driver retired",
            (0, 0),
            (open, open),
            "= 0",
            held
        )
    );
    Ok(held)
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let backoff = backoff(dir)?;
    let retired = retired(dir)?;
    Ok(backoff && retired)
}
