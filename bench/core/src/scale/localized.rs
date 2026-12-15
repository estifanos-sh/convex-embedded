//! `localized`: a hosted watch's retained answer naming `n` hosted ids whose rows the device holds
//! under no id, played against a deployment the gate answers for; the watch reads a row the device
//! never holds, so each run of it keeps the deployment's answer and walks the ids it names. Those
//! rows then land under their own hosted ids `B` at a time, each landing a page of another watch
//! whose result names none of them. A row landing under its own id leaves the answer's binding as
//! it was, so only a filed pair runs the answer again (docs/spec/runtime/dispatch.yaml, Localized):
//! the answer's reruns stay none and the hosted ids it walks a landed row stay none, never `n / B`
//! a row.

use std::path::Path;

use binding::{CallKind, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{Driven, request, watch_args};

/// The rows one landing's page carries.
const B: u32 = 10;

/// The run of the watch whose answer names every row.
const NAMED: &str = "a";

/// What the landings of an answer's `n` rows cost it: the reruns of the answer, and the hosted ids
/// it walked a landed row.
pub(super) struct Landed {
    pub(super) reruns: u64,
    pub(super) walked: u64,
}

/// The `reads` row the named watch reads, which the device never holds, so each run of it misses
/// and keeps the deployment's answer (docs/spec/queries/watches.yaml, Holds).
fn missed() -> String {
    bench_trace::fixture::numbered_id(10_002, 0)
}

fn hosted(at: u32) -> String {
    super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX))
}

/// The deployment's side: the named watch's answer names rows `1..=rows` in its `refs` and its page
/// carries row 0, so the store learns the table's number first; landing watch `k`'s page carries
/// `B` of those rows and answers a result naming none of them.
struct Played {
    socket: u32,
    version: u64,
    rows: u32,
}

impl Played {
    fn row(id: &str, run: &str, n: u32) -> (String, String) {
        (
            format!(r#"{{"table":"watch","rowId":"{id}"}}"#),
            format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{n},"run":"{run}","n":{n},"body":"{n}:x"}}}}"#
            ),
        )
    }

    fn page(&self, args: &serde_json::Value) -> String {
        let run = args["run"].as_str().unwrap_or(NAMED);
        let (members, changes, result) = if run == NAMED {
            let (member, change) = Self::row(&hosted(0), NAMED, 0);
            let refs: Vec<String> = (1..=self.rows)
                .map(|at| format!(r#""{}""#, hosted(at)))
                .collect();
            let result = format!(
                r#"{{"_id":"{}","run":"{NAMED}","detail":null,"refs":[{}]}}"#,
                missed(),
                refs.join(",")
            );
            (vec![member], vec![change], result)
        } else {
            let k = run
                .strip_prefix('k')
                .and_then(|k| k.parse::<u32>().ok())
                .unwrap_or_default();
            let (members, changes): (Vec<String>, Vec<String>) = (1 + k * B..=(k + 1) * B)
                .map(|at| Self::row(&hosted(at), run, at))
                .unzip();
            (members, changes, String::new())
        };
        format!(
            r#"{{"members":[[{}]],"changes":[[{}]],"files":[],"result":[{result}],"resultRows":[],"resultHash":"{run}"}}"#,
            members.join(","),
            changes.join(",")
        )
    }

    fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        if frame["type"].as_str() != Some("ModifyQuerySet") {
            return Ok(None);
        }
        let new = frame["newVersion"].as_u64().unwrap_or(0);
        let mut updates = Vec::new();
        for add in frame["modifications"].as_array().into_iter().flatten() {
            if add["type"] != "Add" {
                continue;
            }
            let query = add["queryId"].as_u64().unwrap_or(0);
            let request = &add["args"][0]["request"];
            let value = match request["kind"].as_str() {
                Some("identity") => super::driver::signed_out(),
                Some("contract") => "null".to_owned(),
                Some("open") => format!(
                    r#"{{"pages":[{}],"spans":[{{"at":0}}]}}"#,
                    self.page(&request["args"])
                ),
                Some("resolve") => format!(
                    r#"{{"named":[{}]}}"#,
                    vec!["null"; request["rows"].as_array().map_or(0, Vec::len)].join(",")
                ),
                kind => return Err(format!("the device asked a {kind:?} read")),
            };
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
            ));
        }
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{new},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            frame["baseVersion"].as_u64().unwrap_or(0),
            super::driver::timestamp(self.version),
            super::driver::timestamp(self.version + 1),
            updates.join(",")
        );
        self.version += 1;
        Ok(Some(text))
    }

    fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.socket = socket;
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        if let Some(text) = self.reply(&message)? {
                            replies.push(CoreInput::Frame {
                                socket: self.socket,
                                text: text.into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if replies.is_empty() {
                return Ok(());
            }
            driven.drive(replies)?;
        }
    }
}

fn entries(totals: &[(&'static str, [u64; 3])], phase: &str) -> u64 {
    totals
        .iter()
        .filter(|(label, _)| *label == phase)
        .map(|(_, [entries, _, _])| entries)
        .sum()
}

/// The landings of `rows` rows `B` at a time, each a watch's page, beside the watch naming them
/// all when `named`: the retained answers' runs over the landings, and the hosted ids they walked.
fn landings(pack: &str, dir: &Path, rows: u32, named: bool) -> Result<(u64, u64), String> {
    let label = if named { "named" } else { "alone" };
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("localized-{label}-{rows}")),
        true,
        &|_| Ok(()),
    )?;
    let mut played = Played {
        socket: 0,
        version: 0,
        rows,
    };
    if named {
        let mut args = Object::new();
        args.insert("id", Value::String(missed()));
        bench_trace::phases::clear();
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "reads:view", &Value::Object(args)),
            hosted: true,
        }])?;
        played.answer(&mut driven)?;
        let walked = entries(&bench_trace::phases::take(), "retained id");
        if walked < u64::from(rows) {
            return Err(format!(
                "the named answer walked {walked} hosted ids of the {rows} it names"
            ));
        }
    }
    bench_trace::phases::clear();
    for k in 0..rows / B {
        driven.drive(vec![CoreInput::Watch {
            watch: 2 + k,
            provider: 0,
            request: request(
                CallKind::Query,
                "watch:window",
                &watch_args(&format!("k{k}"), &[("lo", 0.0), ("hi", f64::from(B))]),
            ),
            hosted: true,
        }])?;
        played.answer(&mut driven)?;
    }
    let totals = bench_trace::phases::take();
    Ok((
        entries(&totals, "retained localize"),
        entries(&totals, "retained id"),
    ))
}

/// [`Landed`] at `rows` rows: the answers' runs past those of the same landings with no answer
/// naming the rows, and the hosted ids walked a landed row.
pub(super) fn landed(pack: &str, dir: &Path, rows: u32) -> Result<Landed, String> {
    let (runs, walked) = landings(pack, dir, rows, true)?;
    let (alone, _) = landings(pack, dir, rows, false)?;
    Ok(Landed {
        reruns: runs.saturating_sub(alone),
        walked: walked / u64::from(rows),
    })
}
