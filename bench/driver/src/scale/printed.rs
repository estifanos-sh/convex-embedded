//! `printed`: the console lines a push's answer carries for the records it replayed reach the
//! client that authored each record, untagged, as Convex's client prints a mutation's lines, and
//! a line no record's tag names (Convex's overflow notice) with the record whose line it follows
//! (docs/spec/sync/hosted.yaml, Logs).

use std::path::Path;
use std::process::ExitCode;

use remote::sync::Function;
use remote::{Command, Input, Route};
use storage::WIRE_RECORD_TAG;

use super::driver::TRACE;
use super::driver::{entered, prepare, queue, store, timestamp};
use crate::fixture::device::schema;

const RECORDS: usize = 2;

/// Convex's own line past a call tree's 256, which no record's tag names.
const OVERFLOW: &str = "[ERROR] Log overflow (maximum 256). Remaining log lines omitted.";

/// What the deployment's run of `seed` writes, tagged as `server/tagged.ts` tags it, beside the
/// lines Convex's client prints for it.
fn lines(seed: &str) -> [(String, String); 3] {
    let tag = format!("{WIRE_RECORD_TAG}{seed}");
    [
        (
            format!("[LOG] '{tag}' 'wrote' '{seed}'"),
            format!("[LOG] 'wrote' '{seed}'"),
        ),
        (
            format!("[INFO] '{tag}' {seed}: 1ms"),
            format!("[INFO] {seed}: 1ms"),
        ),
        (
            format!("[WARN] Timer ''{tag}' {seed}' does not exist"),
            format!("[WARN] Timer '{seed}' does not exist"),
        ),
    ]
}

/// The lines printed for their own record, untagged, and every line printed, of one push call
/// replaying [`RECORDS`] records whose answer carries each record's lines.
fn printed(dir: &Path) -> Result<(usize, usize), String> {
    let (store, entropy) = store(dir, "printed")?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(store, entropy, 1)?;
    deployment.drain()?;
    for at in 0..RECORDS {
        queue(&deployment.store, &format!("p{at}"), None).map_err(|error| error.to_string())?;
    }
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    let frames = deployment.sent();
    deployment.reply(&frames)?;
    let request = deployment
        .requests
        .last()
        .cloned()
        .ok_or("the record was not pushed")?;
    let records = request["records"].as_array().cloned().unwrap_or_default();
    let seeds = records
        .iter()
        .filter_map(|record| record["s"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    if seeds.len() != RECORDS {
        return Err(format!(
            "one call pushed {} of {RECORDS} records",
            seeds.len()
        ));
    }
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
    let carried = seeds
        .iter()
        .flat_map(|seed| lines(seed).map(|(tagged, _)| tagged))
        .chain(std::iter::once(OVERFLOW.to_owned()))
        .collect::<Vec<_>>();
    let carried = serde_json::to_string(&carried).map_err(|error| error.to_string())?;
    let printed_before = deployment.printed;
    for call in std::mem::take(&mut deployment.pushes) {
        deployment.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{call},"success":true,"result":{{"answers":[{answers}],"room":8192,{TRACE}}},"ts":"{}","logLines":{carried}}}"#,
            timestamp(deployment.version.1 + 1)
        ));
    }
    deployment.drain()?;
    let own = seeds
        .iter()
        .enumerate()
        .map(|(at, seed)| {
            let mut expected = lines(seed).map(|(_, plain)| plain).to_vec();
            if at + 1 == seeds.len() {
                expected.push(OVERFLOW.to_owned());
            }
            deployment
                .logged
                .iter()
                .filter(|(route, logged)| {
                    matches!(route, Route::Record { mutation, .. } if mutation == seed)
                        && logged.function == Function::Mutation
                        && logged.path == "notes:add"
                })
                .flat_map(|(_, logged)| logged.lines.iter())
                .filter(|line| expected.contains(line))
                .count()
        })
        .sum();
    Ok((own, deployment.printed - printed_before))
}

/// The gate over [`printed`], its line printed.
pub fn gate(dir: &Path) -> Result<bool, String> {
    let (own, every) = printed(dir)?;
    let owed = 3 * RECORDS + 1;
    let holds = own == owed && every == owed;
    println!(
        "{}",
        super::gate(
            "Logs",
            "printed: a replayed record's lines reach its author untagged",
            &format!("lines of {RECORDS} records' {owed} (printed in all: {every})"),
            (2, 2),
            (own, own),
            &format!("= {owed}"),
            holds,
        )
    );
    Ok(holds)
}

pub fn run() -> ExitCode {
    let dir = std::env::temp_dir().join(format!("remote-printed-{}", std::process::id()));
    let ran = gate(&dir);
    std::fs::remove_dir_all(&dir).ok();
    match ran {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            println!("printed: {error}");
            ExitCode::FAILURE
        }
    }
}
