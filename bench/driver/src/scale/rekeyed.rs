//! `rekeyed`: keys loaded afresh over a session that holds their reads (docs/spec/sync/keys.yaml,
//! Held). The core's keys want `n` keyring reads (`_embedded/keyrings:find` of `n` audiences),
//! each answered once; then keys loaded afresh, as an install's or a partition's do, want the same
//! reads. Counted are the answers each set of keys is handed: keys that were never handed an answer
//! wait on it for good, so the reloaded keys are handed every held read's answer again.

use std::collections::BTreeMap;
use std::path::Path;

use value::{Object, Value};

use super::driver::{Deployment, report, watching};

fn reads(n: usize) -> BTreeMap<String, remote::KeyringRead> {
    (0..n)
        .map(|at| {
            let mut name = Object::new();
            name.insert("table", Value::String("spaces".to_owned()));
            name.insert("row", Value::String(format!("s{at}")));
            let mut args = Object::new();
            args.insert("name", Value::Object(name));
            (
                format!("find:spaces:s{at}"),
                remote::KeyringRead {
                    path: "_embedded/keyrings:find".to_owned(),
                    args,
                },
            )
        })
        .collect()
}

fn read(deployment: &mut Deployment) -> Result<usize, String> {
    deployment.drain()?;
    Ok(deployment
        .keyring_answers()
        .iter()
        .filter(|answer| matches!(answer, remote::KeyringAnswer::Read { result: Ok(_), .. }))
        .count())
}

/// The answers the first keys and then the keys loaded afresh were handed, at `n` reads.
fn handed(dir: &Path, n: usize) -> Result<(usize, usize), String> {
    let mut deployment = watching(dir, &format!("rekeyed-{n}"), 1, None)?;
    deployment.keyrings(reads(n), true);
    let first = read(&mut deployment)?;
    deployment.keyrings(reads(n), true);
    let reloaded = read(&mut deployment)?;
    Ok((first, reloaded))
}

/// The answers an append handed to a driver that already ended is given
/// (docs/spec/sync/remote.yaml, Ended).
fn ended(dir: &Path) -> Result<usize, String> {
    let mut deployment = watching(dir, "rekeyed-ended", 1, None)?;
    deployment.end();
    drop(deployment.keyring_answers());
    deployment.append(vec![remote::KeyringAppend {
        id: 1,
        path: "_embedded/keyrings:append",
        args: Object::new(),
        carried: None,
    }]);
    Ok(deployment
        .keyring_answers()
        .iter()
        .filter(|answer| matches!(answer, remote::KeyringAnswer::Unanswered { id: 1 }))
        .count())
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 10;
    let (first, reloaded) = handed(dir, n)?;
    let (first_m, reloaded_m) = handed(dir, 10 * n)?;
    let count = |count: usize| i64::try_from(count).unwrap_or(i64::MAX);
    let mut holds = report(
        "rekeyed: keys handed each held read's answer once",
        "answers",
        n,
        count(first),
        count(first_m),
        "= reads",
        first == n && first_m == 10 * n,
    );
    holds &= report(
        "rekeyed: keys loaded afresh handed each held read's answer again",
        "answers",
        n,
        count(reloaded),
        count(reloaded_m),
        "= reads",
        reloaded == n && reloaded_m == 10 * n,
    );
    let unanswered = ended(dir)?;
    holds &= report(
        "rekeyed: an append handed to an ended driver answered unanswered",
        "answers",
        1,
        count(unanswered),
        count(unanswered),
        "= 1",
        unanswered == 1,
    );
    Ok(holds)
}
