//! `rejected <pack> <socket> [dir]`: a write the deployment refuses on rows the same push inserted,
//! against the bench application's deployment in process (`heavy.rs`,
//! `packages/embedded/bench/oracle/socket.ts`). Offline, the device inserts `n` rows of a run
//! (`reads:insert`, body "mine") and rewrites each (`reads:bump`, body "edited"), while another
//! client commits `n` rows of the same run and numbers (`reads:bulk`, body "x"): online, the push
//! applies every insert and the deployment refuses every rewrite (its `.unique()` finds two rows).
//! Each refused rewrite's row goes back at once to the deployment's answer, "mine", on the device and
//! in its hosted watch, each rewrite kept as a `rejected` revision (docs/spec/sync/pages.yaml,
//! Rejected), at 1 and 10 rows.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreInput};
use storage::EmbeddedStore;
use value::{Object, Value};

use super::device::{Driven, now, request};
use super::heavy::Socket;

const RUN: &str = "r:rejected";
const REVISIONS: &str = "__e_revisions";

/// How many rows of an answer hold each body.
#[derive(Default, PartialEq, Eq)]
struct Bodies {
    mine: usize,
    edited: usize,
    x: usize,
}

impl Bodies {
    fn new(answer: Option<&Value>) -> Self {
        let mut bodies = Self::default();
        let Some(Value::Array(rows)) = answer else {
            return bodies;
        };
        for row in rows {
            let Value::Object(row) = row else { continue };
            match row.get("body") {
                Some(Value::String(body)) if body == "mine" => bodies.mine += 1,
                Some(Value::String(body)) if body == "edited" => bodies.edited += 1,
                Some(Value::String(body)) if body == "x" => bodies.x += 1,
                _ => {}
            }
        }
        bodies
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "mine": self.mine, "edited": self.edited, "x": self.x })
    }
}

/// The device's rows offline, the hosted watch's last answer, the push answers the deployment
/// refused a record in, and the revisions the store kept once the core closed.
struct Rolled {
    offline: Bodies,
    watched: Bodies,
    refused: usize,
    kept: u64,
}

fn object(entries: &[(&str, Value)]) -> Value {
    let mut object = Object::new();
    for (key, value) in entries {
        object.insert(*key, value.clone());
    }
    Value::Object(object)
}

fn row(n: u32, body: &str) -> Value {
    object(&[
        ("run", Value::String(RUN.to_owned())),
        ("n", Value::Float64(f64::from(n))),
        ("body", Value::String(body.to_owned())),
    ])
}

fn rolled(pack: &str, program: &str, dir: &Path, rows: u32) -> Result<Rolled, String> {
    let path = dir.join(format!("rejected-{rows}"));
    let mut driven = Driven::opened(pack, &path, true, &|_| Ok(()))?;
    let mut socket = Socket::open(program)?;
    let ran = (|| -> Result<Rolled, String> {
        socket.answer(&mut driven)?;
        driven.drive(vec![CoreInput::Network { online: false }])?;
        socket.answer(&mut driven)?;
        socket.write(
            "reads:bulk",
            &serde_json::json!({ "run": RUN, "from": 0, "count": rows }),
        )?;
        for n in 0..rows {
            driven
                .call(CallKind::Mutation, "reads:insert", &row(n, "mine"))?
                .ok_or("reads:insert did not settle")?;
        }
        for n in 0..rows {
            driven.call(CallKind::Mutation, "reads:bump", &row(n, "edited"))?;
        }
        let all = object(&[("run", Value::String(RUN.to_owned()))]);
        let offline = Bodies::new(driven.call(CallKind::Query, "reads:listed", &all)?.as_ref());
        socket.heard = Some(Vec::new());
        driven.drive(vec![CoreInput::Network { online: true }])?;
        socket.answer(&mut driven)?;
        driven.published = Some(Vec::new());
        driven.drive(vec![CoreInput::Watch {
            watch: 1,
            provider: 0,
            request: request(CallKind::Query, "reads:listed", &all),
            hosted: true,
        }])?;
        socket.answer(&mut driven)?;
        let mut watched = Bodies::default();
        for publication in driven.published.take().into_iter().flatten() {
            if let (true, Some(CoreAnswer::Returned { value })) =
                (publication.subscribers.contains(&1), publication.answer)
            {
                let value =
                    Value::decode(&value).map_err(|_| "an undecodable answer".to_owned())?;
                watched = Bodies::new(Some(&value));
            }
        }
        let refused = socket
            .heard
            .take()
            .into_iter()
            .flatten()
            .filter(|frame| frame.contains(r#""outcome":"rejected""#))
            .count();
        Ok(Rolled {
            offline,
            watched,
            refused,
            kept: 0,
        })
    })();
    socket.close();
    drop(driven);
    let mut rolled = ran?;
    rolled.kept = kept(pack, &path)?;
    Ok(rolled)
}

/// The revisions the store at `path` holds.
fn kept(pack: &str, path: &Path) -> Result<u64, String> {
    let failed = |error: storage::StorageError| error.to_string();
    let db = path.join("device.db").to_string_lossy().into_owned();
    let store = EmbeddedStore::open(
        &db,
        "",
        super::driver::SIGNED_OUT,
        [9; 32],
        crate::KEY,
        now(1),
    )
    .map_err(failed)?;
    let schema = super::device::schema(&super::device::place(pack, &path.join("laid"))?)?;
    store.migration().prepare(&schema).map_err(failed)?;
    Ok(u64::try_from(store.doc().count().read(REVISIONS).map_err(failed)?).unwrap_or(0))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(program)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale rejected <pack> <socket.mjs> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(2).map_or_else(
        || std::env::temp_dir().join("device-harness/rejected"),
        std::path::PathBuf::from,
    );
    let mut pass = true;
    for rows in [1, 10] {
        let outcome = rolled(pack, program, &dir, rows);
        let count = rows as usize;
        match outcome {
            Ok(rolled) => {
                // `reads:listed` takes 16 rows: by `n`, the other client's row then the device's.
                let listed = count.min(8);
                let watched = Bodies {
                    mine: listed,
                    edited: 0,
                    x: listed,
                };
                let rolled_back = rolled.watched == watched && rolled.kept == u64::from(rows);
                pass &= rolled_back;
                println!(
                    "gate {}",
                    serde_json::json!({
                        "gate": format!("{rows} rows the push inserted go back to the deployment's answer once their rewrite is refused"),
                        "offline": rolled.offline.json(),
                        "watched": rolled.watched.json(),
                        "refused": rolled.refused,
                        "kept": rolled.kept,
                        "pass": rolled_back,
                    })
                );
            }
            Err(error) => {
                pass = false;
                eprintln!("rejected {rows}: {error}");
            }
        }
    }
    std::fs::remove_dir_all(&dir).ok();
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
