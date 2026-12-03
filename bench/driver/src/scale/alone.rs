//! `alone`: the push calls of a record stream once a call failed, untyped, by its socket closing,
//! or by the runs of one, every other or every record, or every call, against a deployment whose
//! transaction runs `n` records a call, cut as a real one cuts at the context bound
//! (docs/spec/sync/push.yaml, Untyped, Closed, Carried); and
//! a drain's failed calls when every call past `c` records fails, as Convex's user time ends one;
//! and that no answered failure puts a call on the reconnect clock (Principle 3).

use std::collections::BTreeSet;
use std::path::Path;

use remote::{Command, Input};
use serde_json::Value as Json;

use super::driver::{Deployment, entered, prepare, queue, report, store, timestamp};
use crate::fixture::device::schema;

/// The most records a call carries: its first and one past it for each context the push's room
/// holds (docs/spec/sync/push.yaml, Carried).
const CARRIES: usize = 1 + value::Limits::PUSH_CONTEXTS - value::Limits::SETTLE_CONTEXTS;

/// docs/spec/runtime/limits/transactions.yaml, Room: the records a call of a deployment whose
/// transaction runs `capacity` runs, cut at a record boundary once its contexts leave no room.
fn fit(capacity: usize) -> usize {
    capacity.min(CARRIES)
}

/// The calls that answer `records`, each running at most `fit` (docs/spec/sync/push.yaml, Carried).
const fn full(records: usize, fit: usize) -> usize {
    records.div_ceil(fit)
}

/// docs/spec/sync/push.yaml, Untyped: a failed call of `carried` records sends its records in calls
/// of half as many, and the largest answered since, no more than the deployment runs, bounds every
/// later call of the queue: the failed call and then `records` at that size.
fn untyped(carried: usize, records: usize, fit: usize) -> usize {
    1 + full(records, carried.div_ceil(2).min(fit))
}

/// docs/spec/sync/push.yaml, Closed: a closed call of `carried` records sends them from half as
/// many, each answer doubling the size, then the rest of `records` in full calls.
fn closed(carried: usize, records: usize, fit: usize) -> usize {
    let (mut size, mut sent, mut calls) = (carried.div_ceil(2), 0, 0);
    while sent < carried {
        sent += size.min(fit);
        size = size.saturating_mul(2).min(CARRIES);
        calls += 1;
    }
    1 + calls + full(records - carried, fit)
}

/// The plain and the failed run's calls of `times * n` records carried and `n` more queued once
/// the first call failed as `failing` says.
fn derived(failing: Failing, times: usize, n: usize) -> (usize, usize) {
    let (k, records) = (times * n, times * n + n);
    let (carried, fit) = (k.min(CARRIES), fit(n));
    let failed = match failing {
        Failing::Closed => closed(carried, records, fit),
        _ => untyped(carried, records, fit),
    };
    (full(records, fit), failed)
}

/// The bound, and whether the plain and failed calls at `n` and `10n` (`counts`) meet it.
fn derivation(failing: Failing, times: usize, n: usize, counts: [usize; 4]) -> (String, bool) {
    let (small, large) = (derived(failing, times, n), derived(failing, times, 10 * n));
    let rule = match failing {
        Failing::Closed => "1 + the c calls from ceil(c / 2) doubling + ceil((R - c) / f)",
        _ => "1 + ceil(R / min(ceil(c / 2), f))",
    };
    (
        format!(
            "= {rule}, c = min(k, {CARRIES}) carried, f = min(n, {CARRIES}) run, R = k + n: {} / {} (plain ceil(R / f) = {} / {})",
            small.1, large.1, small.0, large.0
        ),
        counts == [small.0, large.0, small.1, large.1],
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Failing {
    Nothing,
    Untyped,
    Closed,
    Record,
    Alternate,
    Every,
    Always,
}

impl Failing {
    const FAILED: [Self; 6] = [
        Self::Untyped,
        Self::Closed,
        Self::Record,
        Self::Alternate,
        Self::Every,
        Self::Always,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::Untyped => "untyped",
            Self::Closed => "closed",
            Self::Record => "record",
            Self::Alternate => "every other record",
            Self::Every => "every record",
            Self::Always => "every call",
        }
    }
}

struct Played {
    capacity: usize,
    fits: usize,
    failed: usize,
    closes: usize,
    closed: bool,
    culprits: BTreeSet<String>,
    calls: Vec<usize>,
    stubs: usize,
    always: bool,
}

impl Played {
    fn answer(&mut self, deployment: &mut Deployment, frame: &Json) -> bool {
        if frame["type"] != "Mutation" || frame["udfPath"] != "embedded:push" {
            return false;
        }
        let request = frame["requestId"].as_u64().unwrap_or(0);
        let empty = Vec::new();
        let records = frame["args"][0]["request"]["records"]
            .as_array()
            .unwrap_or(&empty);
        self.calls.push(records.len());
        if self.closes > 0 {
            self.closes -= 1;
            self.closed = true;
            return true;
        }
        let fit = fit(self.capacity);
        let ran = records.iter().take(fit).collect::<Vec<_>>();
        if self.always
            || ran.len() > self.fits
            || ran.iter().any(|record| {
                record.get("x").is_none()
                    && record["s"]
                        .as_str()
                        .is_some_and(|seed| self.culprits.contains(seed))
            })
        {
            deployment.feed(&format!(
                r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"Server Error"}}"#
            ));
            self.failed += 1;
            return true;
        }
        let answers = ran
            .iter()
            .map(|record| {
                let counter = record["c"].as_i64().unwrap_or(0);
                if record.get("x").is_some() {
                    self.stubs += 1;
                    format!(
                        r#"{{"outcome":"rejected","readyThrough":{counter},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"failed"}}}}"#
                    )
                } else {
                    format!(
                        r#"{{"outcome":"none","readyThrough":{counter},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#
                    )
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        let room = fit.saturating_sub(records.len());
        deployment.feed(&format!(
            r#"{{"type":"MutationResponse","requestId":{request},"success":true,"result":{{"answers":[{answers}],"room":{room}}},"ts":"{}"}}"#,
            timestamp(deployment.version.1 + 1)
        ));
        true
    }

    fn drain(&mut self, deployment: &mut Deployment) -> Result<(), String> {
        loop {
            let frames = deployment.sent();
            if frames.is_empty() {
                return Ok(());
            }
            let mut rest = Vec::new();
            for text in frames {
                let frame: Json = serde_json::from_str(&text).map_err(|error| error.to_string())?;
                if !self.answer(deployment, &frame) {
                    rest.push(text);
                }
            }
            deployment.reply(&rest)?;
            if std::mem::take(&mut self.closed) {
                deployment.reopen()?;
            }
        }
    }
}

fn queued(
    played: &mut Played,
    deployment: &mut Deployment,
    name: &str,
    n: usize,
) -> Result<(), String> {
    for at in 0..n {
        queue(&deployment.store, &format!("{name}{at}"), None)
            .map_err(|error| error.to_string())?;
    }
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    played.drain(deployment)
}

/// The records each push call carried, the stubs the deployment refused and the reconnect clock's
/// fires: `carried` queued and sent in one call, which fails as `failing` says, `n` more queued
/// once it failed, then every call answered.
fn calls(
    dir: &Path,
    n: usize,
    carried: usize,
    failing: Failing,
) -> Result<(Vec<usize>, usize, usize), String> {
    let (store, entropy) = store(dir, &format!("alone-{}-{n}-{carried}", failing.name()))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(store, entropy, 1)?;
    deployment.drain()?;
    let mut played = Played {
        capacity: n,
        fits: usize::MAX,
        failed: 0,
        closes: 0,
        closed: false,
        culprits: match failing {
            Failing::Record => BTreeSet::from([format!("a{}", n / 2)]),
            Failing::Alternate => (0..carried).step_by(2).map(|at| format!("a{at}")).collect(),
            Failing::Every => (0..carried).map(|at| format!("a{at}")).collect(),
            Failing::Nothing | Failing::Untyped | Failing::Closed | Failing::Always => {
                BTreeSet::new()
            }
        },
        calls: Vec::new(),
        stubs: 0,
        always: failing == Failing::Always,
    };
    for at in 0..carried {
        queue(&deployment.store, &format!("a{at}"), None).map_err(|error| error.to_string())?;
    }
    deployment.input(Input::Call {
        call: 3,
        command: Command::Pull {
            local_progress: true,
        },
    });
    if failing == Failing::Untyped {
        played.culprits.insert("a0".to_owned());
    }
    let frames = deployment.sent();
    if failing == Failing::Closed {
        played.calls.extend(frames.iter().filter_map(|text| {
            let frame: Json = serde_json::from_str(text).ok()?;
            (frame["udfPath"] == "embedded:push").then(|| {
                frame["args"][0]["request"]["records"]
                    .as_array()
                    .map(Vec::len)
            })?
        }));
        deployment.reopen()?;
    } else {
        for text in frames {
            let frame: Json = serde_json::from_str(&text).map_err(|error| error.to_string())?;
            if !played.answer(&mut deployment, &frame) {
                deployment.reply(&[text])?;
            }
        }
    }
    if failing == Failing::Untyped {
        played.culprits.clear();
    }
    queued(&mut played, &mut deployment, "b", n)?;
    deployment.retry();
    loop {
        played.drain(&mut deployment)?;
        let calls = played.calls.len();
        deployment.retry();
        played.drain(&mut deployment)?;
        if played.calls.len() == calls || played.calls.len() > (carried + n) * (carried + n) + 64 {
            return Ok((played.calls, played.stubs, deployment.clocked));
        }
    }
}

/// The failed and answered calls, and the reconnect clock's fires, of a drain whose calls past
/// `fits` fail, whose first `closes` calls close their socket, and whose other calls answer room.
fn drained(
    dir: &Path,
    records: usize,
    fits: usize,
    closes: usize,
) -> Result<(usize, usize, usize), String> {
    let (store, entropy) = store(dir, &format!("alone-drained-{records}-{fits}-{closes}"))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(store, entropy, 1)?;
    deployment.drain()?;
    let mut played = Played {
        capacity: value::Limits::ARRAY_ITEMS,
        fits,
        failed: 0,
        closes,
        closed: false,
        culprits: BTreeSet::new(),
        calls: Vec::new(),
        stubs: 0,
        always: false,
    };
    queued(&mut played, &mut deployment, "a", records)?;
    loop {
        let calls = played.calls.len();
        deployment.retry();
        played.drain(&mut deployment)?;
        if played.calls.len() == calls || played.calls.len() > records + 64 {
            return Ok((
                played.failed,
                played.calls.len() - played.failed - closes,
                deployment.clocked,
            ));
        }
    }
}

fn shown(carried: &[usize]) -> String {
    carried
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

pub fn run(dir: &Path) -> Result<bool, String> {
    let n = 8;
    let mut held = true;
    let log = |k: usize| usize::try_from(k.next_power_of_two().ilog2()).unwrap_or(usize::MAX);
    let sent = |calls: &[usize]| calls.iter().sum::<usize>();
    for times in [2, 4] {
        let (plain, _, _) = calls(dir, n, times * n, Failing::Nothing)?;
        let (plain_large, _, _) = calls(dir, 10 * n, times * 10 * n, Failing::Nothing)?;
        for failing in Failing::FAILED {
            let (failed, stubs, clocked) = calls(dir, n, times * n, failing)?;
            let (failed_large, stubs_large, clocked_large) =
                calls(dir, 10 * n, times * 10 * n, failing)?;
            println!(
                "alone ({}, {times}n carried): records per call, n={n} [{}] against [{}]; n={} [{}] against [{}]; stubs {stubs}/{stubs_large}",
                failing.name(),
                shown(&failed),
                shown(&plain),
                10 * n,
                shown(&failed_large),
                shown(&plain_large)
            );
            let within = |failed: &[usize], plain: &[usize], k: usize, f: usize| {
                failed.len() <= plain.len() + 2 * k + 2 * f + log(k)
                    && sent(failed) <= sent(plain) + 6 * k + f
            };
            let (bound, holds) = match failing {
                Failing::Always => (
                    "<= log2 k + 2, then none".to_owned(),
                    failed.len() <= log(times * n) + 2
                        && failed_large.len() <= log(times * 10 * n) + 2,
                ),
                Failing::Untyped | Failing::Closed | Failing::Nothing => derivation(
                    failing,
                    times,
                    n,
                    [
                        plain.len(),
                        plain_large.len(),
                        failed.len(),
                        failed_large.len(),
                    ],
                ),
                Failing::Record => (
                    "<= plain + 4 log2 k + 3, one stub".to_owned(),
                    failed.len() <= plain.len() + 4 * log(times * n) + 3
                        && failed_large.len() <= plain_large.len() + 4 * log(times * 10 * n) + 3
                        && stubs == 1
                        && stubs_large == 1,
                ),
                Failing::Alternate | Failing::Every => {
                    let f = |k: usize| match failing {
                        Failing::Alternate => k.div_ceil(2),
                        _ => k,
                    };
                    let (k, large) = (times * n, times * 10 * n);
                    (
                        "<= plain + 2k + 2f + log2 k, records <= plain + 6k + f, f stubs"
                            .to_owned(),
                        within(&failed, &plain, k, f(k))
                            && within(&failed_large, &plain_large, large, f(large))
                            && stubs == f(k)
                            && stubs_large == f(large),
                    )
                }
            };
            println!(
                "alone ({}, {times}n carried): records sent {} / {} against {} / {}",
                failing.name(),
                sent(&failed),
                sent(&failed_large),
                sent(&plain),
                sent(&plain_large)
            );
            held &= report(
                &format!(
                    "alone: push calls once a call of k = {times}n records, n of them run, failed by {}",
                    failing.name()
                ),
                "push calls",
                n,
                i64::try_from(failed.len()).unwrap_or(i64::MAX),
                i64::try_from(failed_large.len()).unwrap_or(i64::MAX),
                &bound,
                holds,
            ) & unclocked(
                &format!(
                    "alone: reconnect clock fires once a call of k = {times}n records failed by {}",
                    failing.name()
                ),
                n,
                (clocked, clocked_large),
                failing == Failing::Closed,
            );
        }
    }
    Ok(held & overlong(dir)?)
}

/// docs/spec/sync/push.yaml, Untyped, Closed
fn unclocked(gate: &str, n: usize, (clocked, clocked_large): (usize, usize), closed: bool) -> bool {
    let (bound, holds) = if closed {
        (
            ">= 1: a close reconnects on Convex's backoff",
            clocked >= 1 && clocked_large >= 1,
        )
    } else {
        (
            "= 0: the next call goes on the answer that failed one",
            clocked == 0 && clocked_large == 0,
        )
    };
    report(
        gate,
        "clock fires",
        n,
        i64::try_from(clocked).unwrap_or(i64::MAX),
        i64::try_from(clocked_large).unwrap_or(i64::MAX),
        bound,
        holds,
    )
}

fn overlong(dir: &Path) -> Result<bool, String> {
    let log = |k: usize| usize::try_from(k.next_power_of_two().ilog2()).unwrap_or(usize::MAX);
    let fits = 40;
    let records = 10_000;
    let (failed, answered, clocked) = drained(dir, records, fits, 0)?;
    let (failed_large, answered_large, clocked_large) = drained(dir, 10 * records, fits, 0)?;
    let halvings = log(CARRIES.div_ceil(fits));
    let calls = |records: usize| (2 * records).div_ceil(fits) + halvings;
    println!(
        "alone (calls past c = {fits} fail): failed / answered calls, {records} records {failed} / {answered}; {} records {failed_large} / {answered_large}",
        10 * records
    );
    let held = report(
        &format!("alone: failed push calls of a drain whose calls past c = {fits} records fail"),
        "failed calls",
        records,
        i64::try_from(failed).unwrap_or(i64::MAX),
        i64::try_from(failed_large).unwrap_or(i64::MAX),
        &format!("<= ceil(log2({CARRIES} / c)) = {halvings} at both sizes"),
        failed <= halvings && failed_large <= halvings,
    ) & report(
        &format!("alone: answered push calls of a drain whose calls past c = {fits} records fail"),
        "answered calls",
        records,
        i64::try_from(answered).unwrap_or(i64::MAX),
        i64::try_from(answered_large).unwrap_or(i64::MAX),
        &format!("<= ceil(2N / c) + ceil(log2({CARRIES} / c))"),
        answered <= calls(records) && answered_large <= calls(10 * records),
    ) & unclocked(
        &format!(
            "alone: reconnect clock fires of a drain whose calls past c = {fits} records fail"
        ),
        records,
        (clocked, clocked_large),
        false,
    );
    let closes = log(CARRIES) + 1;
    let (_, resumed, _) = drained(dir, records, usize::MAX, closes)?;
    let (_, resumed_large, _) = drained(dir, 10 * records, usize::MAX, closes)?;
    let batches = |records: usize| 2 * closes + records.div_ceil(CARRIES);
    println!(
        "alone ({closes} closes): answered calls, {records} records {resumed}; {} records {resumed_large}",
        10 * records
    );
    Ok(held
        & report(
            &format!("alone: answered push calls of a drain whose first {closes} calls close"),
            "answered calls",
            records,
            i64::try_from(resumed).unwrap_or(i64::MAX),
            i64::try_from(resumed_large).unwrap_or(i64::MAX),
            &format!("<= 2 (log2 {CARRIES} + 1) + ceil(N / {CARRIES})"),
            resumed <= batches(records) && resumed_large <= batches(10 * records),
        ))
}
