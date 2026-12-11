//! A record answered `held` (docs/spec/fields/log.yaml, Hold, Owed): `n` watched rows, each with
//! its held body written, its chunk read answered so its record keys, and every record pushed in
//! one call, the call answered `held` at its first record, naming the first row, a bound `B` and a
//! backlog `b`. The device then writes once more and is asked to sync: it sends nothing while the
//! record waits, and watches the key `(row, B)` by `embedded:pull` `owed`, an answer naming no row
//! moving nothing. The key answered, the device sends the record again with every record after it,
//! stating `waited` (its counter and `b`), and the call is answered: every record applied
//! (`through`); the first refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, its backlog not smaller
//! than `b` (`through`); or the first refused `EMBEDDED_REJECTED`, as Convex's run meets a row the
//! application no longer holds (`gone`). Two more runs replace the driver while the record waits,
//! over the same store and over the store read from disk again: the wait is in memory, so the
//! driver sends the record at once, stating no `waited`, and is answered `held` again. Each counts
//! the calls sent while the record waited, the owed watches the driver opened, the records its
//! resend carried, the `rejected` revisions kept past an applied run's, the mutations left queued,
//! and the calls sent once every record was answered.

use std::path::Path;

use remote::{Command, Input};

use super::behind::{FIRST, answered, typed, written};
use super::driver::TRACE;
use super::driver::{Deployment, report, timestamp, watching};
use super::lagged::reopened;

/// The bound and backlog the `held` answer names.
const BOUND: u64 = 7;
const BACKLOG: u64 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    /// The key answered `through`, the resend applied.
    Applied,
    /// The key answered `through`, the resend refused `limitExceeded`.
    Shrunk,
    /// The key answered `gone`, the resend refused `rejected`.
    Gone,
    /// As `Applied`, the driver replaced over the same store while the record waited.
    Replaced,
    /// As `Applied`, the store closed without a close while the record waited and read from disk
    /// again.
    Crashed,
}

impl Case {
    const fn name(self) -> &'static str {
        match self {
            Self::Applied => "waited",
            Self::Shrunk => "waited-shrunk",
            Self::Gone => "waited-gone",
            Self::Replaced => "waited-replaced",
            Self::Crashed => "waited-crashed",
        }
    }

    const fn key(self) -> &'static str {
        match self {
            Self::Gone => "gone",
            Self::Applied | Self::Shrunk | Self::Replaced | Self::Crashed => "through",
        }
    }

    /// The first record's answer to its resend, none for applied.
    const fn refusal(self) -> Option<&'static str> {
        match self {
            Self::Shrunk => Some(
                r#""outcome":"limitExceeded","rows":[],"error":{"code":"EMBEDDED_INADMISSIBLE","refusal":"limitExceeded","reason":"its held rows' backlog did not shrink"}"#,
            ),
            Self::Gone => Some(
                r#""outcome":"rejected","rows":[],"error":{"code":"EMBEDDED_REJECTED","reason":"the row is gone"}"#,
            ),
            Self::Applied | Self::Replaced | Self::Crashed => None,
        }
    }
}

/// What one run counted.
struct Waited {
    /// Calls sent while the record waited, past the one answered `held`.
    sent: usize,
    /// Owed watches of the record's row key the driver opened.
    watches: usize,
    /// Calls a replaced driver sent at once, each stating no `waited`.
    restarted: usize,
    /// Records the resend carried, and whether it went first stating `waited` at `b`.
    resent: usize,
    stated: bool,
    revisions: usize,
    /// Mutations left queued once the resend was answered.
    left: usize,
    /// Calls sent once every record was answered.
    after: usize,
}

fn pull(deployment: &mut Deployment) -> Result<(), String> {
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    deployment.drain()
}

/// The counters of the last call's records, in order.
fn counters(deployment: &Deployment) -> Vec<i64> {
    deployment
        .requests
        .last()
        .and_then(|request| request["records"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|record| record["c"].as_i64())
        .collect()
}

/// Answers the call on the wire `held` at its first record, which names the first row.
fn held(deployment: &mut Deployment, at: &mut u64) -> Result<i64, String> {
    let ids = std::mem::take(&mut deployment.pushes);
    if ids.is_empty() {
        return Err("no push went out to be held".to_owned());
    }
    let first = counters(deployment)
        .first()
        .copied()
        .ok_or("the held call carried no record")?;
    *at += 1;
    for id in ids {
        deployment.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{{"outcome":"held","readyThrough":{},"rows":[],"wait":{{"table":"notes","rowId":"r0","ts":{BOUND},"seq":0,"backlog":{BACKLOG}}}}}],"room":8192,{TRACE},"chunks":[]}},"ts":"{}"}}"#,
            first - 1,
            timestamp(*at)
        ));
    }
    deployment.drain()?;
    Ok(first)
}

/// The owed watches open on the held row's key, by query.
fn keys(deployment: &Deployment) -> Vec<u64> {
    deployment
        .held
        .iter()
        .filter(|(_, read)| read["kind"] == "owed" && read["row"]["rowId"] == "r0")
        .map(|(query, _)| *query)
        .collect()
}

/// Answers the resend on the wire: its first record as `case` answers it, every other applied, and
/// no chunks, which land by each field's chunks read (docs/spec/fields/merge.yaml, Holds).
fn resent(deployment: &mut Deployment, at: &mut u64, case: Case) -> Result<(), String> {
    let ids = std::mem::take(&mut deployment.pushes);
    if ids.is_empty() {
        return Err("no push went out once the key was answered".to_owned());
    }
    let answers = counters(deployment)
        .iter()
        .enumerate()
        .map(|(place, counter)| match case.refusal().filter(|_| place == 0) {
            Some(refusal) => format!(r#"{{{refusal},"readyThrough":{counter}}}"#),
            None => format!(
                r#"{{"outcome":"none","readyThrough":{counter},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
            ),
        })
        .collect::<Vec<_>>()
        .join(",");
    *at += 1;
    for id in ids {
        deployment.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{id},"success":true,"result":{{"answers":[{answers}],"room":8192,{TRACE},"chunks":[]}},"ts":"{}"}}"#,
            timestamp(*at)
        ));
    }
    deployment.drain()
}

fn waited(dir: &Path, n: usize, case: Case) -> Result<Waited, String> {
    let name = format!("{}-{n}", case.name());
    let mut deployment = watching(dir, &name, n, None)?;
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
    pull(&mut deployment)?;
    at += 1;
    let firsts = answered(&deployment, 1)?;
    deployment.transition_to(deployment.version.0, &firsts, at);
    deployment.drain()?;
    let first = held(&mut deployment, &mut at)?;
    let calls = deployment.requests.len();
    written(&deployment, n.saturating_sub(1), "xyz", "waiting")?;
    pull(&mut deployment)?;
    let mut sent = deployment.requests.len() - calls;
    let mut watches = keys(&deployment).len();
    let mut restarted = 0;
    if matches!(case, Case::Replaced | Case::Crashed) {
        deployment = reopened(deployment, dir, &name, n, case == Case::Crashed)?;
        let request = deployment.requests.last().cloned().unwrap_or_default();
        if counters(&deployment).first() == Some(&first) && request.get("waited").is_none() {
            restarted += 1;
        }
        at = at.max(deployment.version.1) + 1;
        let firsts = answered(&deployment, 1)?;
        deployment.transition_to(deployment.version.0, &firsts, at);
        deployment.drain()?;
        if held(&mut deployment, &mut at)? != first {
            return Err("the replaced driver's call went first with another record".to_owned());
        }
        let calls = deployment.requests.len();
        pull(&mut deployment)?;
        sent += deployment.requests.len() - calls;
        watches += keys(&deployment).len();
    }
    let open = keys(&deployment);
    let unanswered = open
        .iter()
        .map(|query| (*query, r#"{"owed":[]}"#.to_owned()))
        .collect::<Vec<_>>();
    at += 1;
    deployment.transition_to(deployment.version.0, &unanswered, at);
    deployment.drain()?;
    sent += usize::from(!deployment.pushes.is_empty());
    let passed = open
        .iter()
        .map(|query| (*query, format!(r#"{{"owed":[],"row":"{}"}}"#, case.key())))
        .collect::<Vec<_>>();
    at += 1;
    deployment.transition_to(deployment.version.0, &passed, at);
    deployment.drain()?;
    let request = deployment.requests.last().cloned().unwrap_or_default();
    let stated = counters(&deployment).first() == Some(&first)
        && request["waited"]["counter"].as_i64() == Some(first)
        && request["waited"]["rows"].as_u64() == Some(BACKLOG);
    let mut resent_records = 0;
    let mut answering = case;
    while !deployment.pushes.is_empty() {
        resent_records += counters(&deployment).len();
        resent(&mut deployment, &mut at, answering)?;
        answering = Case::Applied;
        at += 1;
        deployment.transition_to(deployment.version.0, &[], at);
        deployment.drain()?;
    }
    pull(&mut deployment)?;
    let left = deployment
        .pending
        .as_ref()
        .map_or(usize::MAX, |pending| pending.mutations);
    let calls = deployment.requests.len();
    pull(&mut deployment)?;
    Ok(Waited {
        sent,
        watches,
        restarted,
        resent: resent_records,
        stated,
        revisions: deployment.revisions,
        left,
        after: deployment.requests.len() - calls,
    })
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 10;
    let (applied_small, applied_large) = (
        waited(dir, n, Case::Applied)?,
        waited(dir, 10 * n, Case::Applied)?,
    );
    let mut held = true;
    for case in [
        Case::Applied,
        Case::Shrunk,
        Case::Gone,
        Case::Replaced,
        Case::Crashed,
    ] {
        let (small, large) = if case == Case::Applied {
            (&applied_small, &applied_large)
        } else {
            (&waited(dir, n, case)?, &waited(dir, 10 * n, case)?)
        };
        let name = format!("held wait: {}", case.name());
        held &= report(
            &name,
            "calls sent while waiting",
            n,
            count(small.sent),
            count(large.sent),
            "0",
            small.sent == 0 && large.sent == 0,
        );
        let watches = if matches!(case, Case::Replaced | Case::Crashed) {
            2
        } else {
            1
        };
        held &= report(
            &name,
            "owed watches of the row key",
            n,
            count(small.watches),
            count(large.watches),
            "one a held answer",
            small.watches == watches && large.watches == watches,
        );
        if matches!(case, Case::Replaced | Case::Crashed) {
            held &= report(
                &name,
                "calls sent at once, stating no wait",
                n,
                count(small.restarted),
                count(large.restarted),
                "1",
                small.restarted == 1 && large.restarted == 1,
            );
        }
        held &= report(
            &name,
            "records resent, first stating its wait",
            n,
            count(small.resent),
            count(large.resent),
            "one a row, and the write while waiting",
            small.stated && large.stated && small.resent == n + 1 && large.resent == 10 * n + 1,
        );
        let kept = usize::from(case.refusal().is_some());
        let (small_kept, large_kept) = (
            small.revisions.saturating_sub(applied_small.revisions),
            large.revisions.saturating_sub(applied_large.revisions),
        );
        held &= report(
            &name,
            "rejected revisions past an applied resend's",
            n,
            count(small_kept),
            count(large_kept),
            if kept == 1 { "1" } else { "0" },
            small_kept == kept && large_kept == kept,
        );
        held &= report(
            &name,
            "mutations left queued, calls sent after",
            n,
            count(small.left + small.after),
            count(large.left + large.after),
            "0",
            small.left + small.after == 0 && large.left + large.after == 0,
        );
    }
    Ok(held)
}

fn count(value: usize) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}
