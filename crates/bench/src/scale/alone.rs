//! `alone`: the push calls of a record stream once a call failed, untyped, by its socket closing,
//! or by one record's run, against a deployment whose transaction runs `n` records a call
//! (docs/spec/sync/push.yaml, Untyped, Closed, Carried).

use std::path::Path;

use remote::{Command, Input};
use serde_json::Value as Json;

use super::driver::{entered, prepare, queue, report, store, timestamp, Deployment};
use crate::fixture::device::schema;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Failing {
    Nothing,
    Untyped,
    Closed,
    Record,
}

impl Failing {
    const fn name(self) -> &'static str {
        match self {
            Self::Nothing => "nothing",
            Self::Untyped => "untyped",
            Self::Closed => "closed",
            Self::Record => "record",
        }
    }
}

struct Played {
    capacity: usize,
    culprit: String,
    calls: Vec<usize>,
    stubs: usize,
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
        let ran = records.iter().take(self.capacity).collect::<Vec<_>>();
        if ran.iter().any(|record| {
            record.get("failed").is_none()
                && record["randomSeed"].as_str() == Some(self.culprit.as_str())
        }) {
            deployment.feed(&format!(
                r#"{{"type":"MutationResponse","requestId":{request},"success":false,"result":"Server Error"}}"#
            ));
            return true;
        }
        let answers = ran
            .iter()
            .map(|record| {
                let counter = record["counter"].as_i64().unwrap_or(0);
                if record.get("failed").is_some() {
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
        let room = self.capacity.saturating_sub(records.len());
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

/// The records each push call carried and the stubs the deployment refused: `carried` queued and
/// sent in one call, which fails as `failing` says, `n` more queued while the lane waits for the
/// clock, then every call answered.
fn calls(
    dir: &Path,
    n: usize,
    carried: usize,
    failing: Failing,
) -> Result<(Vec<usize>, usize), String> {
    let (store, entropy) = store(dir, &format!("alone-{}-{n}-{carried}", failing.name()))?;
    prepare(&store, &schema()).map_err(|error| error.to_string())?;
    let mut deployment = entered(store, entropy, 1)?;
    deployment.drain()?;
    let mut played = Played {
        capacity: n,
        culprit: match failing {
            Failing::Record => format!("a{}", n / 2),
            Failing::Nothing | Failing::Untyped | Failing::Closed => String::new(),
        },
        calls: Vec::new(),
        stubs: 0,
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
        "a0".clone_into(&mut played.culprit);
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
        played.culprit.clear();
    }
    queued(&mut played, &mut deployment, "b", n)?;
    deployment.retry();
    loop {
        played.drain(&mut deployment)?;
        let calls = played.calls.len();
        deployment.retry();
        played.drain(&mut deployment)?;
        if played.calls.len() == calls {
            return Ok((played.calls, played.stubs));
        }
        if played.calls.len() > 2 * (carried + n) + 2 {
            return Err(format!(
                "alone ({}): the stream did not drain in {} calls",
                failing.name(),
                played.calls.len()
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

pub(super) fn run(dir: &Path) -> Result<bool, String> {
    let n = 8;
    let mut held = true;
    for times in [2, 4] {
        let (plain, _) = calls(dir, n, times * n, Failing::Nothing)?;
        let (plain_large, _) = calls(dir, 10 * n, times * 10 * n, Failing::Nothing)?;
        for failing in [Failing::Untyped, Failing::Closed, Failing::Record] {
            let (failed, stubs) = calls(dir, n, times * n, failing)?;
            let (failed_large, stubs_large) = calls(dir, 10 * n, times * 10 * n, failing)?;
            println!(
                "alone ({}, {times}n carried): records per call, n={n} [{}] against [{}]; n={} [{}] against [{}]; stubs {stubs}/{stubs_large}",
                failing.name(),
                shown(&failed),
                shown(&plain),
                10 * n,
                shown(&failed_large),
                shown(&plain_large)
            );
            let log =
                |k: usize| usize::try_from(k.next_power_of_two().ilog2()).unwrap_or(usize::MAX);
            let (bound, holds) = match failing {
                Failing::Record => (
                    "<= plain + 2 log2 k + 1, one stub",
                    failed.len() <= plain.len() + 2 * log(times * n) + 1
                        && failed_large.len() <= plain_large.len() + 2 * log(times * 10 * n) + 1
                        && stubs == 1
                        && stubs_large == 1,
                ),
                Failing::Nothing | Failing::Untyped | Failing::Closed => (
                    "= plain + 1",
                    failed.len() == plain.len() + 1 && failed_large.len() == plain_large.len() + 1,
                ),
            };
            held &= report(
                &format!(
                    "alone: push calls once a call of k = {times}n records, n of them run, failed by {}",
                    failing.name()
                ),
                "push calls",
                n,
                i64::try_from(failed.len()).unwrap_or(i64::MAX),
                i64::try_from(failed_large.len()).unwrap_or(i64::MAX),
                bound,
                holds,
            );
        }
    }
    Ok(held)
}
